//! Behavioral integration tests for the shared Genesis suite TUI platform contract
//! (shared TUI report and sanitization contract).
//!
//! Covers all four suite invariants with explicit negative controls:
//! 1. Untrusted OSC/C1 text sanitization before width fitting + zero-alloc clean fast path.
//! 2. `ReportTheme::genesis_dark()` / `genesis_light()` WCAG AA (`>= 4.5:1`) contrast & SVG/ASCII output.
//! 3. `InputPump` probe filtering, `LONE_ESC_DELAY` disambiguation, and 5-viewport layout/SVG bounds.
//! 4. Four-zone `ProjectionFrame`, `M0`–`M3` media identity stability, and sensitive-field redaction.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use cellblit::buffer::{
    OptimizedBuffer, SplitConstraint, SplitDirection, fit_sanitized_text_to_width,
    fit_text_to_width, split_rect,
};
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::input::{Event, InputPump, KeyCode, LONE_ESC_DELAY};
use cellblit::projection::{
    ActionDescriptor, ActionId, AppDescribe, DisplayMode, MediaClass, MediaFallbackDescriptor,
    MediaTier, ProjectedNode, ProjectionError, ProjectionFrame, SemanticNodeId, SideEffectClass,
    TargetBinding, ZONE_FOOTER_CONSOLE, ZONE_HEADER_STATUS, ZONE_NAV_TREE, ZONE_STAGE_VIEWPORT,
};
use cellblit::renderer::Rect;
use cellblit::report::{
    ReportItem, ReportTheme, ResultCard, Severity, SeverityCount, Verdict, cells_to_svg,
};
use cellblit::style::Style;
use cellblit::terminal::{Capabilities, CapabilityQueryState, ColorSupport};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn linear_channel(v: f32) -> f64 {
    let c = f64::from(v.clamp(0.0, 1.0));
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: Rgba) -> f64 {
    0.0722_f64.mul_add(
        linear_channel(color.b),
        0.7152_f64.mul_add(linear_channel(color.g), 0.2126 * linear_channel(color.r)),
    )
}

fn contrast_ratio(fg: Rgba, bg: Rgba) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn t1_sanitized_text_fitter_strips_osc_and_c1_with_zero_alloc_clean_fast_path() {
    // Reproduces the mixed OSC title truncation case before sanitization.
    let mixed_osc = "A\x1b]0;evil\x07BC";

    // Negative control: raw fit_text_to_width does not strip OSC payloads,
    // retaining the raw ESC byte and counting `]` as a visible column.
    let (raw_fitted, _) = fit_text_to_width(mixed_osc, 3, true);
    assert_eq!(raw_fitted.as_ref(), "A\x1b]…");

    // Sanitized fitter strips OSC before measuring columns.
    let (clean_fitted, clean_width) = fit_sanitized_text_to_width(mixed_osc, 3, true);
    assert_eq!(clean_fitted.as_ref(), "ABC");
    assert_eq!(clean_width, 3);

    // 8-bit C1 CSI and OSC payloads are stripped before column fitting.
    let (c1_csi, c1_csi_w) = fit_sanitized_text_to_width("X\u{009b}31mYZ", 3, true);
    assert_eq!(c1_csi.as_ref(), "XYZ");
    assert_eq!(c1_csi_w, 3);

    let (c1_osc, c1_osc_w) = fit_sanitized_text_to_width("M\u{009d}0;bad\u{009c}N", 4, true);
    assert_eq!(c1_osc.as_ref(), "MN");
    assert_eq!(c1_osc_w, 2);

    // Zero-allocation fast path: clean UTF-8 without C0/DEL/C1 borrows directly.
    let clean_input = "Genesis Scanner · 日本語";
    let (borrowed, borrowed_w) = fit_sanitized_text_to_width(clean_input, 40, true);
    assert!(
        matches!(borrowed, Cow::Borrowed(_)),
        "clean text without control bytes must borrow without heap allocation"
    );
    assert_eq!(borrowed.as_ptr(), clean_input.as_ptr());
    assert_eq!(borrowed_w, 24);

    // Buffer drawing helper writes sanitized cells cleanly.
    let mut buf = OptimizedBuffer::new(6, 1);
    let drawn = buf.draw_text_fitted_sanitized(0, 0, mixed_osc, 3, true, Style::NONE);
    assert_eq!(drawn, 3);
    assert_eq!(
        buf.get(0, 0).map(|c| c.content),
        Some(CellContent::Char('A'))
    );
    assert_eq!(
        buf.get(1, 0).map(|c| c.content),
        Some(CellContent::Char('B'))
    );
    assert_eq!(
        buf.get(2, 0).map(|c| c.content),
        Some(CellContent::Char('C'))
    );
}

#[test]
fn t2_report_theme_genesis_dark_and_light_meet_wcag_aa_contrast() {
    // Negative controls: verify the WCAG helper detects known sub-4.5:1 Flexoki pairs.
    assert!(
        contrast_ratio(
            Rgba::from_rgb_hex(0xD1_4D_41),
            Rgba::from_rgb_hex(0x10_0F_0F)
        ) < 4.5,
        "Flexoki red-400 on #100F0F is 4.42:1 and must be flagged below 4.5:1"
    );
    assert!(
        contrast_ratio(
            Rgba::from_rgb_hex(0x66_80_0B),
            Rgba::from_rgb_hex(0xFF_FC_F0)
        ) < 4.5,
        "Flexoki green-600 on #FFFCF0 is 4.39:1 and must be flagged below 4.5:1"
    );
    assert!(
        contrast_ratio(
            Rgba::from_rgb_hex(0xAD_83_01),
            Rgba::from_rgb_hex(0xFF_FC_F0)
        ) < 4.5,
        "Flexoki yellow-600 on #FFFCF0 is 3.39:1 and must be flagged below 4.5:1"
    );

    let dark = ReportTheme::genesis_dark();
    let light = ReportTheme::genesis_light();
    assert_eq!(dark.background, Some(Rgba::from_rgb_hex(0x10_0F_0F)));
    assert_eq!(light.background, Some(Rgba::from_rgb_hex(0xFF_FC_F0)));

    let mut checked_text_roles = 0usize;
    let mut checked_borders = 0usize;
    for (label, theme) in [("genesis_dark", dark), ("genesis_light", light)] {
        let Some(bg) = theme.background else {
            assert!(
                theme.background.is_some(),
                "{label} must declare an explicit background"
            );
            continue;
        };
        let border_ratio = contrast_ratio(theme.border, bg);
        assert!(
            border_ratio >= 3.0,
            "{label} border contrast {border_ratio:.2} must be >= 3.0:1"
        );
        checked_borders += 1;

        let text_roles = [
            ("text", theme.text),
            ("dim", theme.dim),
            ("pass", theme.pass),
            ("fail", theme.fail),
            ("warn", theme.warn),
            ("running", theme.running),
            ("severity.critical", theme.severity[0]),
            ("severity.high", theme.severity[1]),
            ("severity.medium", theme.severity[2]),
            ("severity.low", theme.severity[3]),
            ("severity.info", theme.severity[4]),
        ];
        for (role_name, fg) in text_roles {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "{label} {role_name} contrast {ratio:.2} must meet WCAG AA >= 4.5:1"
            );
            checked_text_roles += 1;
        }
    }
    assert_eq!(checked_borders, 2);
    assert_eq!(checked_text_roles, 22);

    // Verify ResultCard renders cleanly in both dark SVG and light ASCII text modes.
    let card = ResultCard {
        title: "suite check .".to_owned(),
        verdict: Verdict::Pass,
        counts: vec![
            SeverityCount {
                severity: Severity::Critical,
                count: 0,
                baseline: Some(0),
            },
            SeverityCount {
                severity: Severity::High,
                count: 1,
                baseline: Some(2),
            },
            SeverityCount {
                severity: Severity::Medium,
                count: 3,
                baseline: Some(3),
            },
            SeverityCount {
                severity: Severity::Low,
                count: 2,
                baseline: Some(2),
            },
            SeverityCount {
                severity: Severity::Info,
                count: 4,
                baseline: Some(4),
            },
        ],
        series: vec![12, 10, 10],
        top: vec![ReportItem {
            severity: Severity::High,
            location: "src/lib.rs:1".to_owned(),
            message: "sample finding".to_owned(),
        }],
    };
    let dark_svg = card.to_svg(72, 9, 18, &dark);
    assert!(dark_svg.starts_with("<svg ") && dark_svg.trim_end().ends_with("</svg>"));
    assert!(dark_svg.contains("#100f0f") || dark_svg.contains("#100F0F"));

    let ascii_light = light.with_ascii();
    assert!(ascii_light.ascii);
    let light_text = card.to_text(72, &ascii_light);
    assert!(light_text.is_ascii());
    assert!(light_text.contains("PASS"));
}

#[test]
fn t3_input_pump_handles_resize_and_lone_esc_with_probe_filtering() {
    let mut pump = InputPump::new_private();
    let mut filter = CapabilityQueryState::default();

    // DA1 reply interleaved with a trailing lone ESC: DA1 must be stripped,
    // and ESC must wait for LONE_ESC_DELAY.
    let immediate = pump.ingest_filtered(b"\x1b[?62;1;2;6;22c\x1b", &mut filter);
    assert!(
        immediate.is_empty(),
        "DA1 probe reply must be filtered and lone ESC must not emit immediately: {immediate:?}"
    );

    // Flush the pending ESC held by CapabilityQueryState into InputPump,
    // matching InputPump::poll on an idle tick.
    let flushed = pump.flush_pending(&mut filter);
    assert!(
        flushed.is_empty(),
        "flushed lone ESC must remain buffered until LONE_ESC_DELAY"
    );

    // Negative control: before LONE_ESC_DELAY elapses, no Esc event is emitted.
    let start = Instant::now();
    let early = pump.release_lone_escape_at(start, false);
    assert!(early.is_empty(), "ESC must wait for LONE_ESC_DELAY");

    // Positive: once LONE_ESC_DELAY passes, Esc is released cleanly.
    let released =
        pump.release_lone_escape_at(start + LONE_ESC_DELAY + Duration::from_millis(5), false);
    assert_eq!(released.len(), 1);
    assert!(matches!(
        released.first().map(|ev| &ev.event),
        Some(Event::Key(key)) if key.code == KeyCode::Esc
    ));

    // All 5 canonical suite viewports split cleanly into 4 zones and export valid SVG.
    let viewports: [(u32, u32); 5] = [(32, 9), (40, 12), (80, 24), (84, 44), (114, 36)];
    let mut checked_viewports = 0usize;
    for (cols, rows) in viewports {
        let areas = split_rect(
            Rect::new(0, 0, cols, rows),
            SplitDirection::Vertical,
            &[
                SplitConstraint::Length(1),
                SplitConstraint::Length(1),
                SplitConstraint::Min(1),
                SplitConstraint::Length(1),
            ],
        );
        assert_eq!(areas.len(), 4);
        let total_height: u32 = areas.iter().map(|r| r.height).sum();
        assert_eq!(total_height, rows);

        let mut buf = OptimizedBuffer::new(cols, rows);
        let header_w = buf.draw_text_fitted_sanitized(
            0,
            0,
            "Genesis  Suite  \x1b]0;drop\x07OK",
            cols,
            true,
            Style::NONE,
        );
        assert!(header_w > 0 && header_w <= cols);

        let svg = cells_to_svg(&buf, 8, 16);
        assert!(svg.starts_with("<svg ") && svg.trim_end().ends_with("</svg>"));
        assert!(!svg.contains('\x1b') && !svg.contains('\x07'));
        checked_viewports += 1;
    }
    assert_eq!(checked_viewports, 5);
}

#[test]
fn t4_projection_four_zones_media_tiers_and_untrusted_text_sanitization() -> TestResult {
    let inspect_action = ActionId::new("app.suite.waveform.inspect")?;
    let actions = vec![ActionDescriptor::new(
        inspect_action.clone(),
        SideEffectClass::ReadOnly,
        "Inspect\x1b]0;evil\x07 waveform",
        true,
    )];
    assert_eq!(actions[0].description, "Inspect waveform");

    let zone_ids = [
        SemanticNodeId::new(ZONE_HEADER_STATUS)?,
        SemanticNodeId::new(ZONE_NAV_TREE)?,
        SemanticNodeId::new(ZONE_STAGE_VIEWPORT)?,
        SemanticNodeId::new(ZONE_FOOTER_CONSOLE)?,
    ];
    let waveform_id = SemanticNodeId::new("node:suite.waveform")?;

    let binding = TargetBinding {
        workspace_id: "ws-suite".to_owned(),
        dock_anchor: "dock-main".to_owned(),
        pane_id: "pane-1".to_owned(),
        host_job_id: "workstation-1:job-1".to_owned(),
        view_id: "view-1".to_owned(),
        state_rev: 1,
        layout_rev: 1,
        frame_rev: 1,
    };

    // Negative control: omitting zone:footer.console must fail closed.
    let incomplete_describe = AppDescribe::new(
        "suite-tool",
        MediaTier::M3PlainSerial,
        actions.clone(),
        vec!["elapsed_ms".to_owned()],
        vec!["sensitive".to_owned()],
    )?;
    let incomplete_nodes = vec![
        ProjectedNode::zone_root(
            zone_ids[0].clone(),
            "Header",
            Rect::new(0, 0, 80, 1),
            vec![],
        ),
        ProjectedNode::zone_root(zone_ids[1].clone(), "Nav", Rect::new(0, 1, 80, 1), vec![]),
        ProjectedNode::zone_root(
            zone_ids[2].clone(),
            "Stage",
            Rect::new(0, 2, 80, 21),
            vec![],
        ),
    ];
    assert!(matches!(
        ProjectionFrame::try_new(
            binding.clone(),
            DisplayMode::CalmDefault,
            incomplete_describe,
            incomplete_nodes,
            vec![],
            None,
        ),
        Err(ProjectionError::MissingZoneRoot(ZONE_FOOTER_CONSOLE))
    ));

    // Verify M0-M3 negotiation and invariant SemanticNodeId / ActionId / redaction across all 4 tiers.
    let mut caps_m0 = Capabilities::default();
    caps_m0.color = ColorSupport::TrueColor;
    caps_m0.kitty_graphics = true;

    let mut caps_m1 = Capabilities::default();
    caps_m1.color = ColorSupport::TrueColor;
    caps_m1.sixel = true;

    let mut caps_m2 = Capabilities::default();
    caps_m2.color = ColorSupport::TrueColor;

    let mut caps_m3 = Capabilities::default();
    caps_m3.color = ColorSupport::None;

    let tier_cases = [
        (caps_m0, true, false, MediaTier::M0Kitty),
        (caps_m1, true, false, MediaTier::M1Sixel),
        (caps_m2, false, false, MediaTier::M2CellSubPixel),
        (caps_m3, false, false, MediaTier::M3PlainSerial),
    ];

    let mut checked_tiers = 0usize;
    for (caps, has_px, force_plain, expected_tier) in tier_cases {
        let negotiated = MediaTier::negotiate(&caps, has_px, force_plain);
        assert_eq!(negotiated, expected_tier);

        let describe = AppDescribe::new(
            "suite-tool",
            negotiated,
            actions.clone(),
            vec!["elapsed_ms".to_owned(), "duration_ms".to_owned()],
            vec!["sensitive".to_owned()],
        )?;
        let fallback = MediaFallbackDescriptor::chart(
            vec![
                ("elapsed_ms".to_owned(), "1250".to_owned()),
                ("duration_ms".to_owned(), "5000".to_owned()),
            ],
            "Waveform\x1b[31m preview",
        );
        let media = negotiated.project_media(
            waveform_id.clone(),
            Some(inspect_action.clone()),
            Rect::new(0, 2, 80, 20),
            MediaClass::ChartWaveform,
            fallback,
        );
        let nodes = vec![
            ProjectedNode::zone_root(
                zone_ids[0].clone(),
                "Header",
                Rect::new(0, 0, 80, 1),
                vec![],
            ),
            ProjectedNode::zone_root(zone_ids[1].clone(), "Nav", Rect::new(0, 1, 80, 1), vec![]),
            ProjectedNode::zone_root(
                zone_ids[2].clone(),
                "Stage",
                Rect::new(0, 2, 80, 21),
                vec![],
            ),
            ProjectedNode::zone_root(
                zone_ids[3].clone(),
                "Footer",
                Rect::new(0, 23, 80, 1),
                vec![],
            ),
            ProjectedNode::new(
                waveform_id.clone(),
                Some(zone_ids[2].clone()),
                zone_ids[2].clone(),
                "img",
                "Waveform",
                Rect::new(0, 2, 80, 20),
            )
            .with_actions(vec![inspect_action.clone()])
            .with_media(media)
            .with_focused(true),
            ProjectedNode::new(
                SemanticNodeId::new("node:suite.token")?,
                Some(zone_ids[3].clone()),
                zone_ids[3].clone(),
                "textbox",
                "Secret Token",
                Rect::new(0, 23, 20, 1),
            )
            .with_sensitive(true)
            .with_text_value("secret-lease-token"),
        ];

        let frame = ProjectionFrame::try_new(
            binding.clone(),
            DisplayMode::CalmDefault,
            describe,
            nodes,
            vec![],
            None,
        )?;
        let obs = frame.observe();
        assert_eq!(obs.media_tier, expected_tier);
        assert_eq!(obs.active_focus.as_ref(), Some(&waveform_id));
        assert_eq!(obs.redacted_fields_count, 1);
        let wave_node = obs.nodes.iter().find(|n| n.id == waveform_id);
        assert!(wave_node.is_some());
        if let Some(node) = wave_node {
            assert_eq!(node.action_ids, vec![inspect_action.clone()]);
            assert_eq!(
                node.media.as_ref().map(|m| m.fallback.alt_text()),
                Some("Waveform preview")
            );
        }
        let secret_node = obs
            .nodes
            .iter()
            .find(|n| n.id.as_str() == "node:suite.token");
        assert!(
            secret_node.is_some(),
            "sensitive node must remain present with its text redacted"
        );
        assert_eq!(secret_node.and_then(|n| n.text_value.as_ref()), None);
        checked_tiers += 1;
    }
    assert_eq!(checked_tiers, 4);
    Ok(())
}

use std::time::{Duration, Instant};

#[cfg(unix)]
use super::super::io;
use super::super::{
    CAPABILITY_PROBE_EXPECTED, ColorScheme, ExpectedReply, MODIFY_OTHER_KEYS_OFF,
    MODIFY_OTHER_KEYS_ON, Reported, Terminal, TerminalResponse, query_constants, sequences,
};
use super::lifecycle::{
    Probe, ProbeWriter, cleanup_events, lock_handler_state, position_of, probe,
};

use std::sync::{Arc, Mutex};

type CapabilitiesTestResult = Result<(), Box<dyn std::error::Error>>;

// arming reports `Unsupported` instead of `InvalidInput`.
#[cfg(unix)]
#[test]
fn test_terminate_handler_requires_raw_mode() {
    let _guard = lock_handler_state();
    // The handler restores the settings saved when raw mode was entered.
    // Installing it without them would leave a handler that intercepts the
    // signal and restores nothing — worse than the default disposition,
    // which at least dies promptly.
    let mut terminal = Terminal::new(Vec::new());
    let error = terminal
        .install_terminate_handler()
        .expect_err("arming without saved settings must fail");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

// ============================================================
// modifyOtherKeys (upstream #1184 / PR #1220)
// ============================================================

#[test]
fn test_modify_other_keys_requests_level_two() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    // Level 1 reports ctrl+g and ctrl+shift+g identically, so tmux users
    // lose every ctrl+shift binding. Level 2 encodes them distinctly.
    assert_eq!(MODIFY_OTHER_KEYS_ON, "\x1b[>4;2m");
    assert_ne!(
        MODIFY_OTHER_KEYS_ON, "\x1b[>4;1m",
        "level 1 cannot disambiguate ctrl+shift"
    );
    assert_eq!(MODIFY_OTHER_KEYS_OFF, "\x1b[>4m");

    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.enable_modify_other_keys()?;
        assert!(terminal.modify_other_keys_enabled());
        terminal.disable_modify_other_keys()?;
        assert!(!terminal.modify_other_keys_enabled());
    }
    let written = String::from_utf8_lossy(&output);
    assert!(written.starts_with(&format!("{MODIFY_OTHER_KEYS_ON}{MODIFY_OTHER_KEYS_OFF}")));
    Ok(())
}

// ============================================================
// Capability query lifecycle (upstream #1034, PR #1213, PR #1228)
// ============================================================

#[test]
fn request_palette_asks_for_default_colors_first_and_is_bounded() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    let defaults = format!(
        "{}{}",
        query_constants::DEFAULT_FOREGROUND_COLOR,
        query_constants::DEFAULT_BACKGROUND_COLOR,
    );
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.request_palette(2)?;
    assert_eq!(
        String::from_utf8_lossy(&probe(&shared).output.clone()),
        defaults,
        "the palette waits for a default color (upstream PR #2262)"
    );
    terminal.feed_capability_input(b"\x1b]11;#000000\x07");
    assert_eq!(
        String::from_utf8_lossy(&probe(&shared).output.clone()),
        format!(
            "{defaults}{}{}{}",
            query_constants::palette_color(0),
            query_constants::palette_color(1),
            query_constants::CURSOR_COLOR,
        )
    );

    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.request_palette(u16::MAX)?;
    terminal.feed_capability_input(b"\x1b]10;#ffffff\x07");
    let output = probe(&shared).output.clone();
    assert_eq!(
        String::from_utf8_lossy(&output).matches("\x1b]4;").count(),
        256,
        "palette queries must be capped at the terminal's 256 entries"
    );
    Ok(())
}

#[test]
fn request_theme_mode_writes_only_default_color_queries() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.request_theme_mode()?;
    let output = probe(&shared).output.clone();
    let written = String::from_utf8_lossy(&output);
    assert_eq!(
        written,
        format!(
            "{}{}",
            query_constants::DEFAULT_FOREGROUND_COLOR,
            query_constants::DEFAULT_BACKGROUND_COLOR,
        )
    );
    assert!(
        !written.contains("\x1b]4;"),
        "theme mode query must not request indexed palette entries"
    );
    Ok(())
}

#[test]
fn scan_returns_typed_palette_replies_in_wire_order_and_keeps_keys() {
    let _guard = lock_handler_state();
    let mut terminal = Terminal::new(Vec::new());
    let scanned = terminal.scan_capability_input(
        b"a\x1b]4;2;rgb:1111/2222/3333\x1b\\\x1b]11;#ffffff\x07\x1b[?997;1nb",
    );

    assert_eq!(scanned.passthrough, b"ab");
    assert!(matches!(
        scanned.responses.as_slice(),
        [
            TerminalResponse::PaletteColor { index: 2, .. },
            TerminalResponse::Color { index: 11, .. },
            TerminalResponse::ColorSchemeChange { dark: true }
        ]
    ));
    assert_eq!(
        terminal.color_scheme(),
        ColorScheme::Dark,
        "responses must update terminal state before scan returns"
    );
}

#[test]
fn scan_reports_a_palette_reply_completed_by_a_later_read() {
    let _guard = lock_handler_state();
    let mut terminal = Terminal::new(Vec::new());
    let first = terminal.scan_capability_input(b"\x1b]4;7;rgb:1111/22");
    assert!(
        first.passthrough.is_empty(),
        "expected empty, got {:?}",
        first.passthrough
    );
    assert!(
        first.responses.is_empty(),
        "expected empty, got {:?}",
        first.responses
    );

    let second = terminal.scan_capability_input(b"22/3333\x1b\\z");
    assert_eq!(second.passthrough, b"z");
    assert_eq!(
        second.responses,
        vec![TerminalResponse::PaletteColor {
            index: 7,
            red: 0x1111,
            green: 0x2222,
            blue: 0x3333,
        }]
    );
}

#[test]
fn background_color_reports_infer_theme_mode_at_the_upstream_threshold() {
    let _guard = lock_handler_state();
    let mut terminal = Terminal::new(Vec::new());
    terminal.feed_capability_input(b"\x1b]11;#808080\x1b\\");
    assert_eq!(terminal.color_scheme(), ColorScheme::Dark);

    terminal.feed_capability_input(b"\x1b]11;#818181\x1b\\");
    assert_eq!(terminal.color_scheme(), ColorScheme::Light);
    assert!(
        terminal.take_capabilities_changed(),
        "a changed inferred theme must request a repaint"
    );
}

#[test]
fn test_probe_replies_never_reach_the_application() {
    let _guard = lock_handler_state();
    // Upstream #1034: the replies the startup probe provokes appeared as
    // application input and, after teardown, as shell commands
    // (`zsh: command not found: 924t`).
    let mut terminal = Terminal::new(Vec::new());
    // Run as outside tmux even if the test shell is in tmux, where DA1 is ignored.
    terminal.capabilities_mut().tmux = false;
    let passthrough =
        terminal.feed_capability_input(b"\x1b[?62;4c\x1b]11;rgb:0000/0000/0000\x07hello");

    assert_eq!(
        passthrough, b"hello",
        "only real input may reach the application"
    );
    assert!(
        terminal.capabilities().sixel,
        "the consumed DA1 reply must still update capabilities"
    );
}

#[test]
fn test_capability_change_is_reported_once() {
    let _guard = lock_handler_state();
    // PR #877: the reply lands after the first frame is on screen, so
    // cells already drawn are missing the feature until something else
    // redraws them. The caller needs to know a repaint is owed — and
    // needs it reported once, not on every later frame.
    let mut terminal = Terminal::new(Vec::new());
    assert!(!terminal.take_capabilities_changed());

    terminal.feed_capability_input(b"\x1bP>|kitty(0.26.5)\x1b\\");
    assert!(
        terminal.take_capabilities_changed(),
        "a reply that enables features must ask for a repaint"
    );
    assert!(
        !terminal.take_capabilities_changed(),
        "the request must not repeat once it has been taken"
    );

    // A reply that confirms what is already known changes nothing and must
    // not cost a full repaint.
    terminal.feed_capability_input(b"\x1bP>|kitty(0.26.5)\x1b\\");
    assert!(!terminal.take_capabilities_changed());
}

#[test]
fn test_parse_response_reports_a_capability_change() {
    let _guard = lock_handler_state();
    // A caller that drives replies through parse_response instead of
    // feed_capability_input owes the same repaint: without it the frames
    // already on screen keep the features the terminal did not have yet.
    let mut terminal = Terminal::new(Vec::new());
    assert!(!terminal.take_capabilities_changed());

    terminal.parse_response(b"\x1bP>|kitty(0.26.5)\x1b\\");
    assert!(
        terminal.capabilities().hyperlinks,
        "the reply must still update capabilities"
    );
    assert!(
        terminal.take_capabilities_changed(),
        "parse_response must ask for a repaint when features appear"
    );
    assert!(!terminal.take_capabilities_changed());

    // A reply that confirms what is already known costs no repaint.
    terminal.parse_response(b"\x1bP>|kitty(0.26.5)\x1b\\");
    assert!(!terminal.take_capabilities_changed());
}

#[test]
fn test_parse_response_reports_a_colour_scheme_flip() {
    let _guard = lock_handler_state();
    // `Capabilities::color_scheme` mirrors `color_scheme()`, so every
    // flip changes capabilities, not only the first notice — a theme
    // switch restyles cells the frame diff considers unchanged, so it
    // owes a repaint of its own.
    let mut terminal = Terminal::new(Vec::new());

    terminal.parse_response(b"\x1b[?997;1n");
    assert_eq!(terminal.color_scheme(), ColorScheme::Dark);
    assert!(terminal.take_capabilities_changed());

    terminal.parse_response(b"\x1b[?997;2n");
    assert_eq!(terminal.color_scheme(), ColorScheme::Light);
    assert!(
        terminal.take_capabilities_changed(),
        "a theme switch owes a repaint"
    );

    terminal.parse_response(b"\x1b[?997;2n");
    assert!(
        !terminal.take_capabilities_changed(),
        "a repeated notice for the current scheme changes nothing"
    );
}

#[test]
fn test_graphics_limits_recorded_from_xtsmgraphics_reply() {
    let _guard = lock_handler_state();
    // The limits decide whether an image can be sent at all, so they have
    // to survive the same path every other probe reply takes: consumed
    // from the input stream, never handed to the application.
    let mut terminal = Terminal::new(Vec::new());
    // Run as outside tmux even when the test shell is in it: under tmux the
    // XTSMGRAPHICS replies are ignored.
    terminal.capabilities_mut().tmux = false;
    assert_eq!(terminal.capabilities().sixel_max_geometry, None);

    let passthrough = terminal.feed_capability_input(b"\x1b[?1;0;256S\x1b[?2;0;800;480Sx");

    assert_eq!(passthrough, b"x");
    assert_eq!(
        terminal.capabilities().sixel_color_registers,
        Some(256),
        "the reported register count must reach the capability record"
    );
    assert_eq!(
        terminal.capabilities().sixel_max_geometry,
        Some((800, 480)),
        "the reported geometry must reach the capability record"
    );
}

#[test]
fn test_failed_graphics_query_leaves_limits_unknown() {
    let _guard = lock_handler_state();
    // A terminal that answers "request failed" has reported no limit. If
    // that were recorded as a limit, a caller would size images against a
    // number the terminal never gave.
    let mut terminal = Terminal::new(Vec::new());
    let passthrough = terminal.feed_capability_input(b"\x1b[?2;3S\x1b[?1;1;0Sz");

    assert_eq!(
        passthrough, b"z",
        "failed replies must be consumed rather than leaked to application input"
    );
    assert_eq!(terminal.capabilities().sixel_max_geometry, None);
    assert_eq!(terminal.capabilities().sixel_color_registers, None);
    assert!(!terminal.take_capabilities_changed());
}

#[test]
fn test_requery_respects_the_cooldown() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    // PR #1228: without a bound, a terminal whose reply provokes the next
    // notification drives an endless query loop.
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.query_capabilities()?;
    let after_initial = probe(&shared).output.len();
    assert!(
        after_initial > 0,
        "initial capability query must emit probes"
    );
    assert!(
        !terminal.request_capability_requery()?,
        "an immediate re-query must be refused"
    );
    assert_eq!(
        probe(&shared).output.len(),
        after_initial,
        "a refused re-query must write no additional probe bytes"
    );
    Ok(())
}

// ============================================================
// Bounded profile integration (deterministic-clock tests using the
// pub(crate) _at helpers).
// ============================================================

#[test]
fn profile_window_correlates_replies_within_deadline() {
    let _guard = lock_handler_state();
    let start = Instant::now();
    let mut terminal = Terminal::new(Vec::new());
    terminal.open_probe_for_test(CAPABILITY_PROBE_EXPECTED, start + Duration::from_secs(2));
    let _ = terminal.feed_capability_input_at(b"\x1b[?62;4;6c", start + Duration::from_millis(10));
    assert_eq!(
        terminal.profile().sixel_supported.as_value(),
        Some(&true),
        "a reply inside the window must populate the profile"
    );
}

#[test]
fn profile_window_does_not_correlate_replies_after_deadline() {
    let _guard = lock_handler_state();
    // Late replies are still consumed by the scanner (no leak) but are
    // not attributed to the closed window.
    let start = Instant::now();
    let mut terminal = Terminal::new(Vec::new());
    terminal.open_probe_for_test(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_millis(100),
    );
    let passthrough = terminal
        .feed_capability_input_at(b"\x1b[?2;0;800;480Sx", start + Duration::from_millis(500));
    assert_eq!(
        passthrough, b"x",
        "the late reply must be consumed, not leaked"
    );
    assert_eq!(
        terminal.profile().max_image_geometry,
        Reported::Unknown,
        "a reply after the deadline must not be attributed"
    );
}

#[test]
fn profile_window_clears_field_on_duplicate_reply() {
    let _guard = lock_handler_state();
    let start = Instant::now();
    let mut terminal = Terminal::new(Vec::new());
    terminal.open_probe_for_test(&[ExpectedReply::PixelSize], start + Duration::from_secs(2));
    let _ = terminal.feed_capability_input_at(b"\x1b[4;480;800t", start);
    assert_eq!(terminal.profile().pixel_width.as_value(), Some(&800));
    // Conflicting duplicate: field clears to Unknown.
    let _ = terminal.feed_capability_input_at(b"\x1b[4;600;1000t", start);
    assert_eq!(terminal.profile().pixel_width, Reported::Unknown);
}

#[test]
fn profile_text_cell_geometry_assignment_invalidates_pixel_only_on_change() {
    let _guard = lock_handler_state();
    let mut terminal = Terminal::new(Vec::new());
    // Initial assignment: pixel geometry was Unknown, stays Unknown.
    terminal.profile_set_text_cell_geometry(80, 24);
    assert_eq!(
        terminal.profile().text_columns.as_value().copied(),
        Some(80)
    );
    // Stage a pixel reply directly on the profile.
    terminal.profile.pixel_width = Reported::Reported(800);
    terminal.profile.pixel_height = Reported::Reported(480);
    // Same-size re-assignment preserves the staged pixel reply.
    terminal.profile_set_text_cell_geometry(80, 24);
    assert_eq!(terminal.profile().pixel_width.as_value(), Some(&800));
    // Real change invalidates.
    terminal.profile_set_text_cell_geometry(100, 30);
    assert_eq!(terminal.profile().pixel_width, Reported::Unknown);
}

#[test]
fn profile_expired_active_probe_is_cleared_when_responses_arrive() {
    let _guard = lock_handler_state();
    // F7 residual: once the window has expired, applying responses
    // clears the active probe so subsequent reads on the same Terminal
    // do not keep a stale window around. The reply is still consumed
    // by the scanner (the caller already scanned it off the input), so
    // it cannot leak to the application — it simply does not confirm
    // a profile field, and the probe field becomes `None`.
    let start = Instant::now();
    let mut terminal = Terminal::new(Vec::new());
    terminal.open_probe_for_test(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_millis(100),
    );
    assert!(terminal.active_probe_is_open(start));
    // Apply a reply well after the deadline.
    let after = start + Duration::from_millis(500);
    assert!(!terminal.active_probe_is_open(after));
    let passthrough = terminal.feed_capability_input_at(b"\x1b[?2;0;800;480Sx", after);
    assert_eq!(passthrough, b"x", "the late reply is consumed, not leaked");
    assert_eq!(
        terminal.profile().max_image_geometry,
        Reported::Unknown,
        "no attribution to the closed window"
    );
    // The probe field is cleared: a second call returns no probe.
    // Re-apply at a fresh instant and confirm no panic, no attribution.
    let later = start + Duration::from_millis(600);
    let _ = terminal.feed_capability_input_at(b"\x1b[?2;0;800;480S", later);
    assert_eq!(terminal.profile().max_image_geometry, Reported::Unknown);
}

// ============================================================
// Focus reporting (upstream #402)
// ============================================================

#[test]
fn test_enable_focus_reporting_emits_decset_1004() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    // The parser decodes ESC [ I and ESC [ O already; without this mode
    // set, no terminal ever sends them, so the events never fire.
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.enable_focus_reporting()?;
        assert!(terminal.focus_reporting_enabled());
        terminal.disable_focus_reporting()?;
        assert!(!terminal.focus_reporting_enabled());
    }
    let written = String::from_utf8_lossy(&output);
    assert!(
        written.starts_with(&format!("{}{}", sequences::FOCUS_ON, sequences::FOCUS_OFF)),
        "enable then disable must emit 1004h then 1004l: {written:?}"
    );
    assert_eq!(written.matches(sequences::FOCUS_ON).count(), 1);
    assert_eq!(written.matches(sequences::FOCUS_OFF).count(), 1);
    Ok(())
}

#[test]
fn test_focus_reporting_toggles_are_idempotent() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    // Re-sending a mode the terminal is already in wastes bytes, and the
    // guard is what lets cleanup and Drop both run without repeating it.
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.enable_focus_reporting()?;
        terminal.enable_focus_reporting()?;
        terminal.disable_focus_reporting()?;
        terminal.disable_focus_reporting()?;
    }
    let written = String::from_utf8_lossy(&output);
    assert_eq!(
        written.matches(sequences::FOCUS_ON).count(),
        1,
        "1004h must be emitted once: {written:?}"
    );
    assert_eq!(
        written.matches(sequences::FOCUS_OFF).count(),
        1,
        "1004l must be emitted once: {written:?}"
    );
    Ok(())
}

#[test]
fn test_cleanup_disables_focus_reporting_before_flushing() -> CapabilitiesTestResult {
    let _guard = lock_handler_state();
    // Same teardown leak as upstream #904 for mouse: a focus report that
    // arrives after cooked mode returns is echoed at the shell prompt as
    // stray text. The disable must be written and flushed while echo is
    // still off, and before the screen is handed back.
    let events = cleanup_events();
    let focus_off = position_of(&events, sequences::FOCUS_OFF);
    let alt_off = position_of(&events, sequences::ALT_SCREEN_OFF);
    assert_eq!(events[focus_off], format!("write:{}", sequences::FOCUS_OFF));
    assert_eq!(
        events[alt_off],
        format!("write:{}", sequences::ALT_SCREEN_OFF)
    );
    assert!(
        focus_off < alt_off,
        "focus reporting must be disabled before the alternate screen is left: {events:?}"
    );
    let last_flush = events
        .iter()
        .rposition(|event| event == "flush")
        .ok_or("cleanup must flush")?;
    assert_eq!(events[last_flush], "flush");
    assert!(
        focus_off < last_flush,
        "the focus disable must reach the terminal before raw mode is restored: {events:?}"
    );
    Ok(())
}

// ============================================================
// Color-scheme updates (upstream #513)

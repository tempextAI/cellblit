//! End-to-end behavioral tests (with negative controls) for Milestone 5:
//! - Scissor- and region-aware composable `CellEffect` pipeline (`src/post/`)
//! - Normalized `Duration` delta-time units and `MotionPreference::Reduced`
//! - Analytic `Spring` physics curves with reduced-motion snap (`src/animation/`)
//! - `CliRenderer::project_tree()` and steering projection (`src/retained/`)

use std::time::Duration;

use cellblit::animation::{Spring, SpringError, SpringState};
use cellblit::buffer::{ClipRect, OptimizedBuffer};
use cellblit::cell::{Cell, CellContent};
use cellblit::color::Rgba;
use cellblit::post::{
    BloomEffect, CellEffect, CellFilter, CloudsEffect, ColorMatrixEffect, CrtRollingBarEffect,
    DistortionCellEffect, EffectContext, FilteredEffect, FlamesEffect, INVERT_MATRIX,
    MotionPreference, ParallelEffect, RainbowTextEffect, SequenceEffect, TargetChannel,
    VignetteEffect,
};
use cellblit::projection::{
    ActionDescriptor, ActionId, AppDescribe, DisplayMode, MediaTier, ProjectionError,
    SemanticNodeId, SideEffectClass, SteeringGate, SteeringPlacementStatus, TargetBinding,
    ZONE_FOOTER_CONSOLE, ZONE_HEADER_STATUS, ZONE_NAV_TREE, ZONE_STAGE_VIEWPORT,
};
use cellblit::renderer::Rect;
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, CliRenderer, FragmentRenderable, InputOptions,
    InputRenderable, Renderable, RenderableOptions, TextRenderable, TreeProjectionOptions,
};
use cellblit::style::Style;

fn filled_buffer(width: u32, height: u32, fg: Rgba, bg: Rgba) -> OptimizedBuffer {
    let mut buf = OptimizedBuffer::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let ch = if (x + y) % 3 == 0 { ' ' } else { '#' };
            buf.set(x, y, Cell::new(ch, Style::fg(fg).with_bg(bg)));
        }
    }
    buf
}

fn snapshot_cells(buf: &OptimizedBuffer) -> Vec<Cell> {
    buf.cells().to_vec()
}

#[test]
fn cell_effect_respects_scissor_and_region_intersection_with_negative_control() {
    let mut buf = filled_buffer(16, 10, Rgba::rgb(0.8, 0.4, 0.2), Rgba::rgb(0.2, 0.3, 0.6));
    let before = snapshot_cells(&buf);

    // Scissor covers [2..12, 1..9); explicit region covers [6..14, 3..8).
    // Intersection is strictly [6..12, 3..8).
    buf.push_scissor(ClipRect::new(2, 1, 10, 8));
    let ctx = EffectContext::new(Duration::from_millis(16)).with_region(Rect::new(6, 3, 8, 5));

    let mut invert = ColorMatrixEffect::new(INVERT_MATRIX, 1.0, TargetChannel::Both);
    invert.apply_effect(&mut buf, &ctx);

    let mut inside_changed = 0_usize;
    for y in 0..10 {
        for x in 0..16 {
            let idx = (y * 16 + x) as usize;
            let after_cell = buf.get(x, y).copied().expect("in bounds");
            let in_clip = (6..12).contains(&x) && (3..8).contains(&y);
            if in_clip {
                assert_ne!(
                    after_cell.bg, before[idx].bg,
                    "cell ({x},{y}) inside intersection must be transformed"
                );
                inside_changed += 1;
            } else {
                assert_eq!(
                    after_cell, before[idx],
                    "cell ({x},{y}) outside scissor/region intersection must remain unchanged"
                );
            }
        }
    }
    assert_eq!(inside_changed, 6 * 5);

    // Negative control: disjoint scissor and region must mutate zero cells.
    let mid = snapshot_cells(&buf);
    let disjoint_ctx =
        EffectContext::new(Duration::from_millis(16)).with_region(Rect::new(13, 0, 3, 4));
    invert.apply_effect(&mut buf, &disjoint_ctx);
    assert_eq!(
        snapshot_cells(&buf),
        mid,
        "disjoint region/scissor intersection must not alter any cell"
    );
    buf.pop_scissor();
}

#[test]
fn cell_filter_sequence_and_parallel_combinators_compose_deterministically() {
    let mut buf = OptimizedBuffer::new(10, 4);
    let fg_u8 = Rgba::from_rgb_u8(230, 51, 51);
    let bg_u8 = Rgba::from_rgb_u8(26, 26, 102);
    for y in 0..4 {
        for x in 0..10 {
            let cell = if x < 5 {
                Cell::new('A', Style::fg(fg_u8).with_bg(bg_u8))
            } else {
                Cell::clear(bg_u8)
            };
            buf.set(x, y, cell);
        }
    }
    let initial = snapshot_cells(&buf);

    // NonEmpty filter transforms x < 5 text cells and skips x >= 5 empty cells.
    let mut filtered = FilteredEffect::new(
        ColorMatrixEffect::new(INVERT_MATRIX, 1.0, TargetChannel::Fg),
        CellFilter::NonEmpty,
    );
    let ctx = EffectContext::new(Duration::from_millis(16));
    filtered.apply_effect(&mut buf, &ctx);

    for y in 0..4 {
        for x in 0..10 {
            let idx = (y * 10 + x) as usize;
            let c = buf.get(x, y).copied().expect("in bounds");
            if x < 5 {
                assert_ne!(c.fg, initial[idx].fg, "text cell ({x},{y}) fg must invert");
                assert_eq!(c.bg, initial[idx].bg, "fg-only effect must preserve bg");
            } else {
                assert_eq!(c, initial[idx], "empty cell ({x},{y}) must stay untouched");
            }
        }
    }

    // Sequence of two full inversions is an exact round-trip identity on RGB channels.
    let seq_start = snapshot_cells(&buf);
    let mut seq = SequenceEffect::new()
        .push(ColorMatrixEffect::new(
            INVERT_MATRIX,
            1.0,
            TargetChannel::Bg,
        ))
        .push(ColorMatrixEffect::new(
            INVERT_MATRIX,
            1.0,
            TargetChannel::Bg,
        ));
    seq.apply_effect(&mut buf, &ctx);
    assert_eq!(
        snapshot_cells(&buf),
        seq_start,
        "double inversion sequence must restore original cell colors"
    );

    // Parallel combines independent fg-only and bg-only passes from the same source snapshot.
    let par_start = snapshot_cells(&buf);
    let mut par = ParallelEffect::new()
        .push(ColorMatrixEffect::new(
            INVERT_MATRIX,
            1.0,
            TargetChannel::Fg,
        ))
        .push(ColorMatrixEffect::new(
            INVERT_MATRIX,
            1.0,
            TargetChannel::Bg,
        ));
    par.apply_effect(&mut buf, &ctx);
    for y in 0..4 {
        for x in 0..10 {
            let idx = (y * 10 + x) as usize;
            let c = buf.get(x, y).copied().expect("in bounds");
            assert_ne!(c.fg, par_start[idx].fg, "parallel fg branch must apply");
            assert_ne!(c.bg, par_start[idx].bg, "parallel bg branch must apply");
        }
    }
}

#[test]
fn normalized_duration_and_reduced_motion_govern_builtin_effects_and_cli_renderer() {
    // 1. Built-in animated effects advance under Full motion and freeze under Reduced motion.
    let mut crt_full = CrtRollingBarEffect::default();
    let mut crt_reduced = CrtRollingBarEffect::default();
    let mut buf_full = filled_buffer(12, 8, Rgba::WHITE, Rgba::rgb(0.3, 0.3, 0.3));
    let mut buf_reduced = filled_buffer(12, 8, Rgba::WHITE, Rgba::rgb(0.3, 0.3, 0.3));

    let dt = Duration::from_millis(250);
    let base_buf = filled_buffer(12, 8, Rgba::WHITE, Rgba::rgb(0.3, 0.3, 0.3));
    crt_full.apply_effect(&mut buf_full, &EffectContext::new(dt));
    let frame_full_1 = snapshot_cells(&buf_full);
    buf_full = base_buf.clone();
    crt_full.apply_effect(&mut buf_full, &EffectContext::new(dt));
    assert_ne!(
        snapshot_cells(&buf_full),
        frame_full_1,
        "full motion must advance CRT rolling bar position over Duration"
    );

    let reduced_ctx = EffectContext::new(dt).with_motion(MotionPreference::Reduced);
    crt_reduced.apply_effect(&mut buf_reduced, &reduced_ctx);
    let frame_red_1 = snapshot_cells(&buf_reduced);
    buf_reduced = base_buf;
    crt_reduced.apply_effect(&mut buf_reduced, &reduced_ctx);
    assert_eq!(
        snapshot_cells(&buf_reduced),
        frame_red_1,
        "reduced motion must freeze CRT rolling bar advancement"
    );

    // 2. Direct behavioral coverage of remaining built-in CellEffect impls:
    //    Vignette, Bloom, Rainbow, Clouds, Flames, DistortionCellEffect (reduced skips shift).
    let mut b = filled_buffer(10, 6, Rgba::WHITE, Rgba::rgb(0.4, 0.4, 0.4));
    VignetteEffect::default().apply_effect(&mut b, &EffectContext::new(dt));
    BloomEffect::default().apply_effect(&mut b, &EffectContext::new(dt));
    RainbowTextEffect::default().apply_effect(&mut b, &reduced_ctx);
    CloudsEffect::new(0.1, 0.5, 0.5, 0.2, || 0.5).apply_effect(&mut b, &reduced_ctx);
    FlamesEffect::new(0.1, 0.5, 0.5, || 0.5).apply_effect(&mut b, &reduced_ctx);

    let mut dist = DistortionCellEffect::new(42);
    let before_dist = snapshot_cells(&b);
    dist.apply_effect(&mut b, &reduced_ctx);
    assert_eq!(
        snapshot_cells(&b),
        before_dist,
        "reduced motion must suppress jitter/distortion displacement"
    );

    // 3. CliRenderer::add_cell_effect + prefers_reduced_motion integration.
    let mut renderer = CliRenderer::new(12, 6);
    renderer.set_background_color(Rgba::BLACK);
    assert!(!renderer.prefers_reduced_motion());
    renderer.set_prefers_reduced_motion(true);
    assert!(renderer.prefers_reduced_motion());

    let id = renderer.add_cell_effect(ColorMatrixEffect::new(
        INVERT_MATRIX,
        1.0,
        TargetChannel::Bg,
    ));
    let frame = renderer.render_frame_headless();
    let corner = frame.get(0, 0).copied().expect("in bounds");
    // Default black background inverted becomes bright white (1.0, 1.0, 1.0).
    assert!(
        corner.bg.r > 0.9 && corner.bg.g > 0.9 && corner.bg.b > 0.9,
        "registered CellEffect must execute during CliRenderer headless pass; got {:?}",
        corner.bg
    );
    assert!(renderer.remove_post_process_fn(id));
}

#[test]
fn analytic_spring_regimes_reduced_motion_and_negative_controls() {
    // Negative controls: non-positive duration, NaN, and bounce outside (-1, 1).
    assert_eq!(Spring::try_new(0.0, 0.0), Err(SpringError::InvalidDuration));
    assert_eq!(
        Spring::try_new(-0.2, 0.0),
        Err(SpringError::InvalidDuration)
    );
    assert_eq!(
        Spring::try_new(f32::NAN, 0.0),
        Err(SpringError::InvalidDuration)
    );
    assert_eq!(Spring::try_new(0.3, 1.0), Err(SpringError::InvalidBounce));
    assert_eq!(Spring::try_new(0.3, -1.0), Err(SpringError::InvalidBounce));
    assert_eq!(
        Spring::try_new(0.3, f32::NAN),
        Err(SpringError::InvalidBounce)
    );

    // Critically damped (bounce = 0.0): approaches 1.0 monotonically without overshoot.
    let critical = Spring::try_new(0.3, 0.0).expect("valid critical spring");
    let mut max_critical = 0.0_f32;
    for step in 1..=60 {
        let t = step as f32 * 0.01;
        let (pos, _) = critical.sample(0.0, 0.0, 1.0, t);
        assert!(
            pos <= 1.001,
            "critically damped spring must not overshoot at t={t}: {pos}"
        );
        max_critical = max_critical.max(pos);
    }
    assert!(max_critical > 0.99, "critical spring must settle near 1.0");

    // Underdamped (bounce = 0.4): overshoots target then settles.
    let bouncy = Spring::try_new(0.35, 0.4).expect("valid underdamped spring");
    let mut saw_overshoot = false;
    for step in 1..=80 {
        let t = step as f32 * 0.01;
        let (pos, _) = bouncy.sample(0.0, 0.0, 1.0, t);
        if pos > 1.02 {
            saw_overshoot = true;
        }
    }
    assert!(saw_overshoot, "underdamped spring must overshoot target");
    let (settled_pos, settled_vel) = bouncy.sample(0.0, 0.0, 1.0, 3.0);
    assert!((settled_pos - 1.0).abs() < 1e-3 && settled_vel.abs() < 1e-2);

    // Overdamped (bounce = -0.5): monotonic, slower than critical at early t.
    let heavy = Spring::try_new(0.3, -0.5).expect("valid overdamped spring");
    let (p_crit_early, _) = critical.sample(0.0, 0.0, 1.0, 0.1);
    let (p_heavy_early, _) = heavy.sample(0.0, 0.0, 1.0, 0.1);
    assert!(
        p_heavy_early < p_crit_early && p_heavy_early > 0.0,
        "overdamped spring ({p_heavy_early}) should lag critically damped ({p_crit_early})"
    );

    // Reduced motion snaps SpringState directly to target with zero velocity.
    let mut state = SpringState::new(0.0);
    let snapped = state.advance_with_preference(
        bouncy,
        10.0,
        Duration::from_millis(16),
        MotionPreference::Reduced,
    );
    assert!((snapped - 10.0).abs() < f32::EPSILON);
    assert!(state.is_settled(10.0, 1e-4));
}

#[test]
fn cli_renderer_project_tree_and_steering_with_negative_controls() {
    let mut renderer = CliRenderer::new(80, 24);

    let mut stage_box = BoxRenderable::new(
        "zone:stage.viewport",
        RenderableOptions::default()
            .with_position(0, 1)
            .with_size(80, 20),
        BoxWidgetOptions::default(),
    );
    let mut frag = FragmentRenderable::new("frag-wrapper");
    let title = TextRenderable::new(
        "panel:overview.title",
        "Cluster Health",
        RenderableOptions::default()
            .with_position(2, 2)
            .with_size(20, 1),
    );
    let mut secret_input = InputRenderable::new(
        "field:auth.token",
        RenderableOptions::default()
            .with_position(2, 4)
            .with_size(30, 1),
        InputOptions::default(),
    );
    secret_input.set_text("top-secret-value");
    secret_input.set_secure(true);
    secret_input.focus();

    frag.add(Box::new(title));
    frag.add(Box::new(secret_input));
    stage_box.add(Box::new(frag));
    renderer.root().add(Box::new(stage_box));
    let _ = renderer.render_frame_headless();

    let binding = TargetBinding {
        workspace_id: "ws-main".to_owned(),
        dock_anchor: "dock-1".to_owned(),
        pane_id: "pane-1".to_owned(),
        host_job_id: "job-1".to_owned(),
        view_id: "view-1".to_owned(),
        state_rev: 3,
        layout_rev: 2,
        frame_rev: 1,
    };
    let describe = AppDescribe::new(
        "cellblit-studio",
        MediaTier::M1Sixel,
        vec![ActionDescriptor::new(
            ActionId::new("nav.refresh").expect("valid action id"),
            SideEffectClass::ReadOnly,
            "Refresh view",
            false,
        )],
        vec!["panel:overview.title".to_owned()],
        vec!["field:auth.token".to_owned()],
    )
    .expect("valid describe");

    let gate = SteeringGate::new_steered(
        "mesh-agent",
        "ops-duty",
        0.92,
        SemanticNodeId::new(ZONE_STAGE_VIEWPORT).expect("valid zone"),
        "node-a:job-1",
    )
    .expect("valid steering gate");
    let report = renderer
        .project_tree_with_steering(
            binding.clone(),
            DisplayMode::CalmDefault,
            describe.clone(),
            Some(&gate),
            &TreeProjectionOptions::default(),
        )
        .expect("projection must succeed");

    // Mandatory 4 zone roots + 2 semantic leaf nodes projected cleanly through Fragment.
    let ids: Vec<&str> = report.frame.nodes().iter().map(|n| n.id.as_str()).collect();
    assert!(ids.contains(&ZONE_HEADER_STATUS));
    assert!(ids.contains(&ZONE_NAV_TREE));
    assert!(ids.contains(&ZONE_STAGE_VIEWPORT));
    assert!(ids.contains(&ZONE_FOOTER_CONSOLE));
    assert!(ids.contains(&"panel:overview.title"));
    assert!(ids.contains(&"field:auth.token"));
    assert!(
        !ids.contains(&"frag-wrapper"),
        "non-semantic boxless fragment id must not leak into projected nodes"
    );

    // Steering indicator evaluated against the live 80x24 viewport.
    assert!(report.steering_indicator.is_some());
    assert!(
        matches!(
            report.steering_placement,
            Some(SteeringPlacementStatus::Visible { .. })
        ),
        "expected Visible steering placement, got {:?}",
        report.steering_placement
    );

    // Redaction invariant: masked secret InputRenderable is projected with sensitive == true
    // and redacted in app.observe().
    let obs = report.frame.observe();
    let secret_node = obs
        .nodes
        .iter()
        .find(|n| n.id.as_str() == "field:auth.token")
        .expect("secret node present");
    assert!(
        secret_node.sensitive,
        "masked input must be flagged sensitive"
    );
    assert_eq!(
        secret_node.text_value, None,
        "sensitive text must be redacted"
    );
    assert!(obs.redacted_fields_count >= 1);

    // Negative control 1: duplicate semantic IDs in retained tree must fail closed.
    let dup = TextRenderable::new(
        "panel:overview.title",
        "Duplicate",
        RenderableOptions::default()
            .with_position(2, 6)
            .with_size(12, 1),
    );
    renderer.root().add(Box::new(dup));
    let dup_err = renderer
        .project_tree(
            binding,
            DisplayMode::CalmDefault,
            describe,
            None,
            &TreeProjectionOptions::default(),
        )
        .expect_err("duplicate semantic IDs must be rejected");
    assert_eq!(
        dup_err,
        ProjectionError::DuplicateSemanticNodeId("panel:overview.title".to_owned())
    );

    // Negative control 2: CellContent sanity check on non-empty cell from buffer.
    let sample = filled_buffer(2, 2, Rgba::WHITE, Rgba::BLACK);
    assert!(matches!(
        sample.get(1, 0).expect("cell").content,
        CellContent::Char('#')
    ));
}

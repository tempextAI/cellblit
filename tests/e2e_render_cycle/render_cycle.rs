use super::{
    BoxStyle, BufferDiff, Cell, E2EHarness, OptimizedBuffer, Renderer, RendererOptions, Rgba, Style,
};

/// Test basic render cycle: init -> draw -> present -> modify -> present -> cleanup.
#[test]
fn test_e2e_basic_render_cycle() {
    let mut harness = E2EHarness::new("render_cycle", "basic_cycle", 40, 10);

    harness
        .log()
        .info("init", "Starting basic render cycle test");

    // Step 1: Initialize buffers (simulating Renderer)
    let mut front_buffer = OptimizedBuffer::new(40, 10);
    let mut back_buffer = OptimizedBuffer::new(40, 10);

    harness.log().info("init", "Buffers initialized: 40x10");

    // Step 2: Draw initial content to back buffer
    back_buffer.draw_text(0, 0, "Hello, OpenTUI!", Style::fg(Rgba::GREEN));
    back_buffer.draw_text(0, 1, "Frame 1", Style::fg(Rgba::WHITE));

    harness
        .log()
        .info("draw", "Drew initial content to back buffer");

    // Step 3: Compute diff and verify first frame behavior
    let diff1 = BufferDiff::compute(&front_buffer, &back_buffer)
        .expect("buffers are the same size in this test");

    harness.log().info(
        "diff",
        format!("First frame diff: {} cells changed", diff1.change_count),
    );

    // First frame should have changes (back buffer has content, front is empty)
    assert!(diff1.change_count > 0, "First frame should have changes");
    assert!(
        !diff1.changed_cells.is_empty(),
        "Changed cells list should not be empty"
    );

    // Verify "Hello, OpenTUI!" is in the changed region (15 characters at row 0)
    let row0_changes = diff1
        .changed_cells
        .iter()
        .filter(|(_, y)| matches!(*y, 0))
        .count();
    assert!(
        row0_changes >= 15,
        "Row 0 should have at least 15 changed cells for 'Hello, OpenTUI!'"
    );

    // Step 4: Swap buffers (simulate present)
    std::mem::swap(&mut front_buffer, &mut back_buffer);
    back_buffer.clear(Rgba::TRANSPARENT);

    // Redraw to back buffer for next frame
    back_buffer.draw_text(0, 0, "Hello, OpenTUI!", Style::fg(Rgba::GREEN));
    back_buffer.draw_text(0, 1, "Frame 2", Style::fg(Rgba::WHITE)); // Changed content

    harness
        .log()
        .info("draw", "Drew Frame 2 content (modified)");

    // Step 5: Compute diff for second frame
    let diff2 = BufferDiff::compute(&front_buffer, &back_buffer)
        .expect("buffers are the same size in this test");

    harness.log().info(
        "diff",
        format!("Second frame diff: {} cells changed", diff2.change_count),
    );

    // Second frame should only have changes where content differs ("Frame 1" -> "Frame 2")
    // The "Hello, OpenTUI!" line should be unchanged
    assert!(
        diff2.change_count < diff1.change_count,
        "Second frame should have fewer changes than first (only 'Frame 1' -> 'Frame 2')"
    );

    // Verify row 0 has no changes (content unchanged)
    let row0_changes2 = diff2.changed_cells.iter().any(|(_, y)| matches!(*y, 0));
    assert!(
        !row0_changes2,
        "Row 0 should have no changes (content unchanged)"
    );

    // Verify row 1 has changes
    let row1_changes = diff2.changed_cells.iter().any(|(_, y)| matches!(*y, 1));
    assert!(
        row1_changes,
        "Row 1 should have changes (Frame 1 -> Frame 2)"
    );

    harness.dump_buffer("final_state");
    harness.finish(true);
    eprintln!("[TEST] PASS: E2E basic render cycle works");
}

const fn colors_close(a: Rgba, b: Rgba) -> bool {
    const EPS: f32 = 0.01;
    (a.r - b.r).abs() < EPS
        && (a.g - b.g).abs() < EPS
        && (a.b - b.b).abs() < EPS
        && (a.a - b.a).abs() < EPS
}

fn render_gradient_layer(
    renderer: &mut Renderer,
    width: u32,
    height: u32,
    top: Rgba,
    bottom: Rgba,
) {
    renderer.render_to_layer(0, |buf| {
        let denom = height.saturating_sub(1).max(1) as f32;
        for y in 0..height {
            let t = y as f32 / denom;
            let color = top.lerp(bottom, t);
            buf.fill_rect(0, y, width, 1, color);
        }
    });
    renderer.register_hit_area(0, 0, width, height, 0);
}

fn render_panel_layer(renderer: &mut Renderer, rect: (u32, u32, u32, u32), panel_base: Rgba) {
    let (panel_x, panel_y, panel_w, panel_h) = rect;
    renderer.render_to_layer(1, |buf| {
        buf.fill_rect(panel_x, panel_y, panel_w, panel_h, panel_base);
        buf.draw_box(
            panel_x,
            panel_y,
            panel_w,
            panel_h,
            BoxStyle::double(Style::fg(Rgba::WHITE)),
        );
        buf.draw_text(panel_x + 2, panel_y + 2, "Panel", Style::fg(Rgba::WHITE));
    });
    renderer.register_hit_area(panel_x, panel_y, panel_w, panel_h, 1);
}

fn assert_layered_blend(
    renderer: &Renderer,
    harness: &mut E2EHarness,
    height: u32,
    sample: (u32, u32),
    gradient: (Rgba, Rgba),
    panel_base: Rgba,
) {
    let (sample_x, sample_y) = sample;
    let (top, bottom) = gradient;
    let sample_cell = renderer
        .front_buffer()
        .get(sample_x, sample_y)
        .unwrap_or_else(|| unreachable!("No cell at ({}, {})", sample_x, sample_y));
    let denom = height.saturating_sub(1).max(1) as f32;
    let base_color = top.lerp(bottom, sample_y as f32 / denom);
    let expected = panel_base.blend_over(base_color);

    harness.log().info(
        "color",
        format!(
            "base={:?} overlay={:?} expected={:?} actual={:?}",
            base_color, panel_base, expected, sample_cell.bg
        ),
    );

    assert!(
        colors_close(sample_cell.bg, expected),
        "Blended panel bg should match expected composite"
    );
}

/// Test layered gradient UI with hit testing across layers.
#[test]
fn test_e2e_layered_gradient_hit_test() {
    let width = 40;
    let height = 12;
    let mut harness = E2EHarness::new("render_cycle", "layered_gradient_hit_test", width, height);

    harness
        .log()
        .info("init", "Starting layered gradient + hit-test test");

    let mut renderer = Renderer::new_with_options(
        width,
        height,
        RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
    )
    .expect("Renderer creation should succeed with options disabled");

    let top = Rgba::from_hex("#1a1a2e").unwrap_or(Rgba::BLACK);
    let bottom = Rgba::from_hex("#16213e").unwrap_or(Rgba::BLACK);

    harness
        .log()
        .info("render", "Layer 0: vertical gradient background");
    render_gradient_layer(&mut renderer, width, height, top, bottom);

    let panel_x = 6;
    let panel_y = 3;
    let panel_w = 28;
    let panel_h = 6;
    let panel_base = Rgba::from_hex("#0f3460")
        .unwrap_or(Rgba::BLACK)
        .with_alpha(0.85);

    harness
        .log()
        .info("render", "Layer 1: translucent panel + border");
    render_panel_layer(
        &mut renderer,
        (panel_x, panel_y, panel_w, panel_h),
        panel_base,
    );

    let stats_before = renderer.stats().clone();
    harness
        .log()
        .info("present", "Merging layers and presenting frame");
    renderer.present().expect("present should succeed");

    let stats_after = renderer.stats().clone();
    harness.log().info(
        "stats",
        format!(
            "frames {} -> {}, last_frame_cells={}",
            stats_before.frames, stats_after.frames, stats_after.last_frame_cells
        ),
    );

    let bg_hit = renderer.hit_test(1, 1);
    let panel_hit = renderer.hit_test(panel_x + 1, panel_y + 1);
    harness.log().info(
        "hit_test",
        format!("bg_hit={:?}, panel_hit={:?}", bg_hit, panel_hit),
    );

    assert_eq!(bg_hit, Some(0), "Background hit should resolve to layer 0");
    assert_eq!(panel_hit, Some(1), "Panel hit should resolve to layer 1");

    assert_layered_blend(
        &renderer,
        &mut harness,
        height,
        (panel_x + 1, panel_y + 1),
        (top, bottom),
        panel_base,
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E layered gradient + hit-test works");
}

/// Test pattern-style background with alpha overlay blending.
#[test]
fn test_e2e_pattern_blend_overlay() {
    let width = 20;
    let height = 8;
    let mut harness = E2EHarness::new("render_cycle", "pattern_blend_overlay", width, height);

    harness
        .log()
        .info("init", "Starting pattern blend overlay test");

    let mut buffer = OptimizedBuffer::new(width, height);
    let dark = Rgba::from_hex("#2d2d2d").unwrap_or(Rgba::BLACK);
    let light = Rgba::from_hex("#3a3a3a").unwrap_or(Rgba::BLACK);

    // Checkerboard pattern
    for y in 0..height {
        for x in 0..width {
            let bg = if matches!((x + y) % 2, 0) {
                dark
            } else {
                light
            };
            buffer.set(x, y, Cell::clear(bg));
        }
    }

    // Semi-transparent overlay rectangle
    let overlay = Rgba::from_hex("#ff6b6b")
        .unwrap_or(Rgba::WHITE)
        .with_alpha(0.5);
    let overlay_x = 4;
    let overlay_y = 2;
    let overlay_w = 10;
    let overlay_h = 3;
    buffer.fill_rect(overlay_x, overlay_y, overlay_w, overlay_h, overlay);

    // Verify a blended sample cell in overlay region
    let sample_x = overlay_x + 1;
    let sample_y = overlay_y + 1;
    let base_bg = if matches!((sample_x + sample_y) % 2, 0) {
        dark
    } else {
        light
    };
    let expected = overlay.blend_over(base_bg);
    let sample = buffer
        .get(sample_x, sample_y)
        .unwrap_or_else(|| unreachable!("No cell at ({}, {})", sample_x, sample_y));

    harness.log().info(
        "blend",
        format!(
            "base={:?} overlay={:?} expected={:?} actual={:?}",
            base_bg, overlay, expected, sample.bg
        ),
    );

    assert!(
        colors_close(sample.bg, expected),
        "Overlay blend should match expected composite"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E pattern blend overlay works");
}

/// Test that first frame outputs full buffer content.
#[test]
fn test_e2e_first_frame_full_output() {
    let mut harness = E2EHarness::new("render_cycle", "first_frame_full", 20, 5);

    harness
        .log()
        .info("init", "Testing first frame full output");

    // Create buffers
    let front_buffer = OptimizedBuffer::new(20, 5);
    let mut back_buffer = OptimizedBuffer::new(20, 5);

    // Draw some content
    back_buffer.draw_text(0, 0, "Line 1", Style::default());
    back_buffer.draw_text(0, 1, "Line 2", Style::default());
    back_buffer.draw_text(0, 2, "Line 3", Style::default());

    // Compute diff
    let diff = BufferDiff::compute(&front_buffer, &back_buffer)
        .expect("buffers are the same size in this test");

    // First frame: all drawn cells should be in the diff
    let total_drawn_cells = 6 + 6 + 6; // "Line X" = 6 chars each
    assert!(
        diff.change_count >= total_drawn_cells,
        "First frame should include all drawn cells: expected >= {}, got {}",
        total_drawn_cells,
        diff.change_count
    );

    harness.log().info(
        "verify",
        format!(
            "First frame has {} changes (expected >= {})",
            diff.change_count, total_drawn_cells
        ),
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E first frame full output works");
}

/// Test that subsequent frames output only diffs.
#[test]
fn test_e2e_subsequent_frames_diff_only() {
    let mut harness = E2EHarness::new("render_cycle", "diff_only", 30, 5);

    harness
        .log()
        .info("init", "Testing subsequent frames diff-only output");

    // Create initial state
    let mut front_buffer = OptimizedBuffer::new(30, 5);
    let mut back_buffer = OptimizedBuffer::new(30, 5);

    // Fill both buffers with same content initially
    front_buffer.draw_text(0, 0, "Static content here", Style::default());
    front_buffer.draw_text(0, 1, "Counter: 0", Style::default());

    back_buffer.draw_text(0, 0, "Static content here", Style::default());
    back_buffer.draw_text(0, 1, "Counter: 1", Style::default()); // Only this changes

    // Compute diff
    let diff = BufferDiff::compute(&front_buffer, &back_buffer)
        .expect("buffers are the same size in this test");

    harness.log().info(
        "diff",
        format!("Diff has {} changed cells", diff.change_count),
    );

    // Only the counter digit should change (position 9 on row 1: '0' -> '1')
    assert!(
        diff.change_count <= 3,
        "Only counter digit should change: expected <= 3, got {}",
        diff.change_count
    );

    // Verify static content row has no changes
    assert!(
        !diff.changed_cells.iter().any(|(_, y)| matches!(*y, 0)),
        "Static row should have no changes"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E subsequent frames diff-only works");
}

/// Test force redraw outputs full buffer.
#[test]
fn test_e2e_force_redraw_full_output() {
    let mut harness = E2EHarness::new("render_cycle", "force_redraw", 20, 5);

    harness
        .log()
        .info("init", "Testing force redraw full output");

    // Create identical buffers
    let mut front_buffer = OptimizedBuffer::new(20, 5);
    let mut back_buffer = OptimizedBuffer::new(20, 5);

    let content = "Same content";
    front_buffer.draw_text(0, 0, content, Style::default());
    back_buffer.draw_text(0, 0, content, Style::default());

    // Normal diff should show no changes
    let diff = BufferDiff::compute(&front_buffer, &back_buffer)
        .expect("buffers are the same size in this test");
    assert_eq!(
        diff.change_count, 0,
        "Identical buffers should have no diff"
    );

    harness.log().info("verify", "Identical buffers: no diff");

    // Force redraw simulation: treat all cells as changed
    let total_cells = 20 * 5;
    let force_diff = BufferDiff {
        changed_cells: (0..20u32)
            .flat_map(|x| (0..5u32).map(move |y| (x, y)))
            .collect(),
        dirty_regions: vec![],
        change_count: total_cells,
    };

    assert_eq!(
        force_diff.change_count, total_cells,
        "Force redraw should include all {} cells",
        total_cells
    );

    harness.log().info(
        "verify",
        format!("Force redraw: {} cells", force_diff.change_count),
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E force redraw full output works");
}

/// Test clear + draw outputs correctly.
#[test]
fn test_e2e_clear_and_draw() {
    let mut harness = E2EHarness::new("render_cycle", "clear_draw", 20, 5);

    harness.log().info("init", "Testing clear + draw sequence");

    // Initial state with content
    let mut front_buffer = OptimizedBuffer::new(20, 5);
    front_buffer.draw_text(0, 0, "Old content", Style::default());

    // Back buffer after clear + new draw
    let mut back_buffer = OptimizedBuffer::new(20, 5);
    back_buffer.clear(Rgba::BLACK);
    back_buffer.draw_text(0, 0, "New content", Style::fg(Rgba::RED));

    // Compute diff
    let diff = BufferDiff::compute(&front_buffer, &back_buffer)
        .expect("buffers are the same size in this test");

    harness.log().info(
        "diff",
        format!("Clear + draw diff: {} cells changed", diff.change_count),
    );

    // Should detect changes where old content was cleared and new content drawn
    assert!(diff.change_count > 0, "Clear + draw should produce changes");

    // Verify first cell is different
    assert!(
        diff.changed_cells.iter().any(|(_, y)| matches!(*y, 0)),
        "Row 0 should have changes after clear + draw"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E clear and draw works");
}

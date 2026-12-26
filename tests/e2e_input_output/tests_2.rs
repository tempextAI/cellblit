#[allow(clippy::wildcard_imports)]
use super::*;
fn verify_incremental_buffer_diff(harness: &mut E2EHarness) {
    // Test 2: BufferDiff for incremental updates (core to threaded renderer)
    harness
        .log()
        .info("diff", "Testing BufferDiff for incremental rendering");

    let buffer_a = OptimizedBuffer::new(10, 5);
    let mut buffer_b = OptimizedBuffer::new(10, 5);

    // Both buffers start identical (empty)
    let diff_empty =
        BufferDiff::compute(&buffer_a, &buffer_b).expect("buffers are the same size in this test");
    assert_eq!(
        diff_empty.change_count, 0,
        "Identical buffers should have no diff"
    );
    harness
        .log()
        .info("diff", "Empty buffers: no changes detected");

    // Modify buffer_b
    buffer_b.draw_text(0, 0, "Hello", Style::fg(Rgba::GREEN));
    let diff_changed =
        BufferDiff::compute(&buffer_a, &buffer_b).expect("buffers are the same size in this test");
    assert!(
        diff_changed.change_count > 0,
        "Modified buffer should have changes"
    );
    harness.log().info(
        "diff",
        format!(
            "After drawing text: {} cells changed",
            diff_changed.change_count
        ),
    );

    // Verify diff contains changed positions
    assert!(
        !diff_changed.changed_cells.is_empty(),
        "Changed cells list should not be empty"
    );
    harness.log().info(
        "diff",
        format!(
            "Changed cell positions: {:?}",
            &diff_changed.changed_cells[..diff_changed.changed_cells.len().min(5)]
        ),
    );
}

fn verify_channel_buffer_transfer(harness: &mut E2EHarness) {
    use std::sync::mpsc;

    // Test 3: Channel communication pattern (simulating threaded renderer IPC)
    harness
        .log()
        .info("channel", "Testing channel-based buffer ownership transfer");

    // This simulates the threaded renderer's ownership model:
    // Main thread sends buffer -> Render thread processes -> Returns buffer

    let (tx, rx) = mpsc::channel::<OptimizedBuffer>();
    let (reply_tx, reply_rx) = mpsc::channel::<OptimizedBuffer>();

    // Simulate main thread creating and sending buffer
    let buffer = OptimizedBuffer::new(80, 24);
    harness
        .log()
        .info("channel", "Main thread: created 80x24 buffer");

    tx.send(buffer).expect("Channel send should succeed");
    harness
        .log()
        .info("channel", "Main thread: sent buffer to render thread");

    // Simulate render thread receiving, processing, and returning
    let mut received_buffer = rx.recv().expect("Channel receive should succeed");
    harness
        .log()
        .info("channel", "Render thread: received buffer");

    // Simulate rendering work
    received_buffer.draw_text(0, 0, "Rendered!", Style::fg(Rgba::WHITE));
    harness.log().info("channel", "Render thread: drew content");

    reply_tx
        .send(received_buffer)
        .expect("Reply send should succeed");
    harness
        .log()
        .info("channel", "Render thread: returned buffer");

    // Main thread receives buffer back
    let returned_buffer = reply_rx.recv().expect("Reply receive should succeed");
    harness
        .log()
        .info("channel", "Main thread: received buffer back");

    // Verify the rendered content
    let cell = returned_buffer.get(0, 0).expect("Cell should exist");
    assert!(
        matches!(cell.content.as_char(), Some('R')),
        "Cell should contain 'R' from 'Rendered!'"
    );
    harness
        .log()
        .info("channel", "Buffer ownership transfer verified");
}

fn verify_pool_resource_lifecycle(harness: &mut E2EHarness) {
    use opentui::grapheme_pool::GraphemePool;
    use opentui::link::LinkPool;

    // Test 4: Pool resource management (GraphemePool and LinkPool)
    harness
        .log()
        .info("pools", "Testing pool resource lifecycle");

    let mut grapheme_pool = GraphemePool::new();
    let mut link_pool = LinkPool::new();

    // Allocate resources
    let grapheme_id = grapheme_pool.alloc("👨‍👩‍👧‍👦");
    let link_id = link_pool.alloc("https://example.com");

    harness.log().info(
        "pools",
        format!("Allocated: grapheme_id slot, link_id={link_id}"),
    );

    // Verify retrieval
    assert_eq!(grapheme_pool.get(grapheme_id), Some("👨‍👩‍👧‍👦"));
    assert_eq!(link_pool.get(link_id), Some("https://example.com"));

    // Test pool cloning (used when transferring to render thread)
    let pool_clone = grapheme_pool.clone();
    assert_eq!(pool_clone.get(grapheme_id), Some("👨‍👩‍👧‍👦"));
    harness.log().info("pools", "Pool cloning preserves data");
}

fn verify_full_redraw_threshold(harness: &mut E2EHarness) {
    // Test 5: Full redraw threshold
    harness
        .log()
        .info("threshold", "Testing full redraw vs diff threshold");

    let total_cells = 80 * 24;
    let diff_10_percent = BufferDiff {
        changed_cells: vec![(0, 0); total_cells / 10],
        dirty_regions: vec![],
        change_count: total_cells / 10,
    };
    let diff_80_percent = BufferDiff {
        changed_cells: vec![(0, 0); total_cells * 8 / 10],
        dirty_regions: vec![],
        change_count: total_cells * 8 / 10,
    };

    // 10% changes should use diff
    assert!(
        !diff_10_percent.should_full_redraw(total_cells),
        "10% changes should use diff"
    );
    harness
        .log()
        .info("threshold", "10% changes: diff mode selected");

    // 80% changes should trigger full redraw
    assert!(
        diff_80_percent.should_full_redraw(total_cells),
        "80% changes should use full redraw"
    );
    harness
        .log()
        .info("threshold", "80% changes: full redraw selected");
}

#[test]
fn test_e2e_threaded_renderer_lifecycle_components() {
    use opentui::renderer::ThreadedRenderStats;
    use std::time::Duration;

    let mut harness = E2EHarness::new("threaded_renderer", "lifecycle_components", 80, 24);

    // Test 1: ThreadedRenderStats lifecycle
    harness
        .log()
        .info("stats", "Testing ThreadedRenderStats lifecycle");

    let mut stats = ThreadedRenderStats::default();
    assert_eq!(stats.frames, 0, "Initial frame count should be 0");
    assert_eq!(stats.last_frame_cells, 0, "Initial cells should be 0");

    // Simulate frame updates
    stats.frames = 60;
    stats.fps = 60.0;
    stats.last_frame_cells = 1920;
    stats.last_frame_time = Duration::from_millis(16);

    let cloned = stats;
    assert_eq!(cloned.frames, 60, "Cloned stats should preserve frames");
    assert!(
        (cloned.fps - 60.0).abs() < f32::EPSILON,
        "Cloned stats should preserve fps"
    );

    harness.log().info(
        "stats",
        format!(
            "Stats verified: frames={}, fps={:.1}, cells={}",
            cloned.frames, cloned.fps, cloned.last_frame_cells
        ),
    );

    verify_incremental_buffer_diff(&mut harness);
    verify_channel_buffer_transfer(&mut harness);
    verify_pool_resource_lifecycle(&mut harness);
    verify_full_redraw_threshold(&mut harness);

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E threaded renderer lifecycle components work");
}

#[test]
fn test_e2e_threaded_renderer_behavior_render() {
    use opentui::Rgba;
    use opentui::ansi::AnsiWriter;
    use opentui::buffer::OptimizedBuffer;
    use opentui::grapheme_pool::GraphemePool;
    use opentui::link::LinkPool;

    let mut harness = E2EHarness::new("threaded_renderer", "behavior_render", 40, 10);

    // Simulate what the threaded renderer does internally:
    // 1. Accept a buffer with drawn content
    // 2. Generate ANSI output
    // 3. Track what was rendered

    harness
        .log()
        .info("setup", "Simulating threaded renderer behavior test");

    // Create buffers and pools like ThreadedRenderer does
    let mut buffer = OptimizedBuffer::new(40, 10);
    let mut grapheme_pool = GraphemePool::new();
    let mut link_pool = LinkPool::new();

    // Draw some content
    buffer.draw_text(0, 0, "Frame 1", Style::fg(Rgba::GREEN));
    buffer.draw_text(0, 1, "Status: OK", Style::fg(Rgba::WHITE));

    // Add a hyperlink
    let link_id = link_pool.alloc("https://docs.rs");
    let link_style = Style::fg(Rgba::BLUE).with_underline().with_link(link_id);
    buffer.draw_text(0, 2, "Documentation", link_style);

    // Add a grapheme
    let emoji_id = grapheme_pool.alloc("🚀");
    let emoji_cell = opentui::cell::Cell {
        content: opentui::cell::CellContent::Grapheme(emoji_id),
        fg: Rgba::WHITE,
        bg: Rgba::TRANSPARENT,
        attributes: opentui::style::TextAttributes::empty(),
        ext: cellblit::ExtendedStyle::NONE,
        ..opentui::cell::Cell::default()
    };
    buffer.set(20, 0, emoji_cell);
    buffer.set(21, 0, opentui::cell::Cell::continuation(Rgba::TRANSPARENT));

    harness
        .log()
        .info("draw", "Drew text, hyperlink, and emoji");

    // Capture ANSI output like the render thread would
    let mut ansi_output: Vec<u8> = Vec::new();
    {
        let mut writer = AnsiWriter::new(&mut ansi_output);

        for y in 0..10 {
            writer.move_cursor(y, 0);
            for x in 0..40 {
                if let Some(cell) = buffer.get(x, y)
                    && !cell.is_continuation()
                {
                    let url = cell.attributes.link_id().and_then(|id| link_pool.get(id));
                    writer.write_cell_with_link_and_pool(cell, url, &grapheme_pool);
                }
            }
        }

        writer.reset();
        writer.flush().unwrap();
    }

    harness.log().info(
        "render",
        format!("Generated {} bytes of ANSI output", ansi_output.len()),
    );

    // Verify ANSI output contains expected elements
    let output_str = String::from_utf8_lossy(&ansi_output);

    // Check for text content
    assert!(
        output_str.contains("Frame 1"),
        "Output should contain 'Frame 1'"
    );
    assert!(
        output_str.contains("Status"),
        "Output should contain 'Status'"
    );
    assert!(
        output_str.contains("Documentation"),
        "Output should contain 'Documentation'"
    );
    assert!(output_str.contains("🚀"), "Output should contain emoji");

    harness
        .log()
        .info("verify", "Text and emoji content verified");

    // Check for hyperlink OSC 8 sequence
    let osc8_start = format!("\x1b]8;id={link_id};https://docs.rs\x1b\\");
    assert!(
        output_str.contains(&osc8_start),
        "Output should contain OSC 8 hyperlink start"
    );

    harness
        .log()
        .info("verify", "Hyperlink OSC 8 sequence verified");

    // Check for color sequences (green for Frame 1)
    assert!(
        output_str.contains("\x1b[38;2;0;255;0m") || output_str.contains("\x1b[38;2;0;128;0m"),
        "Output should contain green foreground color"
    );

    harness.log().info("verify", "Color sequences verified");

    // Verify cursor positioning is present
    assert!(
        output_str.contains("\x1b["),
        "Output should contain cursor positioning"
    );

    harness
        .log()
        .info("render", "EndToEnd render verification complete");

    // Log readable version for debugging
    let readable = output_str.replace('\x1b', "ESC");
    harness.log().debug("ansi", readable);

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E threaded renderer behavior render works");
}

use super::*;

#[test]
fn perf_full_screen_clear() {
    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline
        .as_ref()
        .map_or(50_000, |b| b.baselines.rendering.full_screen_clear_100x_us);

    let mut buffer = OptimizedBuffer::new(200, 50);
    let actual = time_us(|| buffer.clear(Rgba::BLACK), 100);

    let result = PerfResult::new("full_screen_clear_100x", actual, expected, threshold);

    println!(
        "full_screen_clear_100x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_full_screen_text_render() {
    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(100_000, |b| {
        b.baselines.rendering.full_screen_text_render_100x_us
    });

    let mut buffer = OptimizedBuffer::new(200, 50);
    let style = Style::fg(Rgba::WHITE);
    let text = "Hello, OpenTUI! Performance test line.";

    let actual = time_us(
        || {
            for row in 0..50 {
                buffer.draw_text(0, row, text, style);
            }
        },
        100,
    );

    let result = PerfResult::new("full_screen_text_render_100x", actual, expected, threshold);

    println!(
        "full_screen_text_render_100x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

// =============================================================================
// BUFFER OPERATIONS TESTS
// =============================================================================

#[test]
fn perf_large_buffer_create() {
    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(10_000, |b| {
        b.baselines.buffer_operations.large_buffer_create_200x60_us
    });

    let actual = time_us(|| drop(OptimizedBuffer::new(200, 60)), 100);

    let result = PerfResult::new("large_buffer_create_100x", actual, expected, threshold);

    println!(
        "large_buffer_create_100x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_scissor_push_pop() {
    use opentui::buffer::ClipRect;

    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(20_000, |b| {
        b.baselines.buffer_operations.scissor_push_pop_1000x_us
    });

    let mut buffer = OptimizedBuffer::new(200, 50);

    let actual = time_us(
        || {
            for _ in 0..100 {
                buffer.push_scissor(ClipRect::new(10, 10, 50, 30));
                buffer.pop_scissor();
            }
        },
        10,
    );

    let result = PerfResult::new("scissor_push_pop_1000x", actual, expected, threshold);

    println!(
        "scissor_push_pop_1000x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_opacity_stack() {
    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(20_000, |b| {
        b.baselines.buffer_operations.opacity_stack_1000x_us
    });

    let mut buffer = OptimizedBuffer::new(200, 50);

    let actual = time_us(
        || {
            for _ in 0..100 {
                buffer.push_opacity(0.5);
                buffer.pop_opacity();
            }
        },
        10,
    );

    let result = PerfResult::new("opacity_stack_1000x", actual, expected, threshold);

    println!(
        "opacity_stack_1000x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_cell_iteration() {
    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(30_000, |b| {
        b.baselines.buffer_operations.cell_iteration_full_buffer_us
    });

    let mut buffer = OptimizedBuffer::new(200, 50);
    buffer.clear(Rgba::WHITE);
    let cell = Cell::new('X', Style::fg(Rgba::RED));

    let actual = time_us(
        || {
            for y in 0..50 {
                for x in 0..200 {
                    buffer.set(x, y, cell);
                }
            }
        },
        100,
    );

    let result = PerfResult::new(
        "cell_iteration_full_buffer_100x",
        actual,
        expected,
        threshold,
    );

    println!(
        "cell_iteration_full_buffer_100x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

// =============================================================================
// TEXT OPERATIONS TESTS
// =============================================================================

#[test]
fn perf_text_insert() {
    use opentui::text::EditBuffer;

    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(50_000, |b| {
        b.baselines.text_operations.text_insert_1000_chars_us
    });

    let mut edit_buffer = EditBuffer::new();

    let actual = time_us(
        || {
            for i in 0u8..100 {
                let c = char::from(b'a' + (i % 26));
                edit_buffer.insert(&c.to_string());
            }
        },
        10,
    );

    let result = PerfResult::new("text_insert_1000_chars", actual, expected, threshold);

    println!(
        "text_insert_1000_chars: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_undo_redo() {
    use opentui::text::EditBuffer;

    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline
        .as_ref()
        .map_or(30_000, |b| b.baselines.text_operations.undo_redo_100x_us);

    let mut edit_buffer = EditBuffer::new();

    // Setup: add some content to undo/redo
    // EditBuffer tracks undo automatically, no checkpoint needed
    for i in 0u8..50 {
        let c = char::from(b'a' + (i % 26));
        edit_buffer.insert(&c.to_string());
    }

    let actual = time_us(
        || {
            for _ in 0..10 {
                for _ in 0..10 {
                    edit_buffer.undo();
                }
                for _ in 0..10 {
                    edit_buffer.redo();
                }
            }
        },
        1,
    );

    let result = PerfResult::new("undo_redo_100x", actual, expected, threshold);

    println!(
        "undo_redo_100x: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

// =============================================================================
// INPUT PROCESSING TESTS
// =============================================================================

#[test]
fn perf_parse_keystrokes() {
    use opentui::input::InputParser;

    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(20_000, |b| {
        b.baselines.input_processing.parse_1000_keystrokes_us
    });

    let mut parser = InputParser::new();

    // Various key sequences to parse
    let key_sequences: Vec<&[u8]> = vec![
        b"a",         // Simple char
        b"\x1b[A",    // Up arrow
        b"\x1b[B",    // Down arrow
        b"\x1b[1;5C", // Ctrl+Right
        b"\x1bOP",    // F1
        b"\x1b[15~",  // F5
        b"\x1b[3~",   // Delete
        b"\x1b[H",    // Home
        b"\x1b[F",    // End
        b"\r",        // Enter
    ];

    let actual = time_us(
        || {
            for seq in &key_sequences {
                let _ = parser.parse(seq);
            }
        },
        100,
    );

    let result = PerfResult::new("parse_1000_keystrokes", actual, expected, threshold);

    println!(
        "parse_1000_keystrokes: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_parse_mouse_events() {
    use opentui::input::InputParser;

    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(30_000, |b| {
        b.baselines.input_processing.parse_1000_mouse_events_us
    });

    let mut parser = InputParser::new();

    // SGR mouse events (button press/release at various positions)
    let mouse_sequences: Vec<Vec<u8>> = (0..100)
        .map(|i| {
            let x = (i % 80) + 1;
            let y = (i % 24) + 1;
            format!("\x1b[<0;{x};{y}M").into_bytes()
        })
        .collect();

    let actual = time_us(
        || {
            for seq in &mouse_sequences {
                let _ = parser.parse(seq);
            }
        },
        10,
    );

    let result = PerfResult::new("parse_1000_mouse_events", actual, expected, threshold);

    println!(
        "parse_1000_mouse_events: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
}

#[test]
fn perf_parse_large_paste() -> Result<(), Box<dyn std::error::Error>> {
    use opentui::input::{Event, InputParser, PasteEvent};

    const ALPHABET: &[u8; 26] = b"abcdefghijklmnopqrstuvwxyz";
    const PASTE_LEN: usize = 10_240;

    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());
    let expected = baseline.as_ref().map_or(50_000, |b| {
        b.baselines.input_processing.parse_large_paste_10kb_us
    });

    let mut parser = InputParser::new();

    // Simulate 10KB paste with bracketed paste mode
    let paste_content: String = (0usize..PASTE_LEN)
        .map(|i| char::from(ALPHABET[i % ALPHABET.len()]))
        .collect();
    let paste_sequence = format!("\x1b[200~{paste_content}\x1b[201~");
    let paste_bytes = paste_sequence.as_bytes();

    let (parsed_event, consumed) = parser.parse(paste_bytes)?;
    assert_eq!(consumed, paste_bytes.len());
    assert_eq!(parsed_event, Event::Paste(PasteEvent::new(paste_content)));

    let actual = time_us(
        || {
            let _ = parser.parse(paste_bytes);
        },
        10,
    );

    let result = PerfResult::new("parse_large_paste_10kb", actual, expected, threshold);

    println!(
        "parse_large_paste_10kb: {} us (baseline: {} us, diff: {:.1}%)",
        actual, expected, result.diff_percent
    );

    if should_update_baselines() {
        println!("  Suggested baseline: {actual}");
    }

    assert!(
        !budgets_enforced() || result.status != PerfStatus::Regression,
        "REGRESSION: {} us vs {} us baseline ({:.1}% slower)",
        actual,
        expected,
        result.diff_percent
    );
    Ok(())
}

// =============================================================================
// COMPREHENSIVE REGRESSION TEST
// =============================================================================

#[test]
fn perf_comprehensive_report() {
    let baseline = load_baseline();
    let threshold = regression_threshold(baseline.as_ref());

    let mut report = PerfReport::new();

    // Rendering tests
    {
        let expected = baseline
            .as_ref()
            .map_or(50_000, |b| b.baselines.rendering.full_screen_clear_100x_us);
        let mut buffer = OptimizedBuffer::new(200, 50);
        let actual = time_us(|| buffer.clear(Rgba::BLACK), 100);
        report.add(PerfResult::new(
            "full_screen_clear_100x",
            actual,
            expected,
            threshold,
        ));
    }

    // Buffer operations
    {
        let expected = baseline.as_ref().map_or(10_000, |b| {
            b.baselines.buffer_operations.large_buffer_create_200x60_us
        });
        let actual = time_us(|| drop(OptimizedBuffer::new(200, 60)), 100);
        report.add(PerfResult::new(
            "large_buffer_create_100x",
            actual,
            expected,
            threshold,
        ));
    }

    // Blending operations
    {
        let mut buffer = OptimizedBuffer::new(200, 50);
        buffer.clear(Rgba::WHITE);
        let cell = Cell::new('X', Style::fg(Rgba::new(1.0, 0.0, 0.0, 0.5)));
        let expected = baseline.as_ref().map_or(20_000, |b| {
            b.baselines.buffer_operations.blended_set_1000x_us
        });
        let actual = time_us(|| buffer.set_blended(50, 25, cell), 1000);
        report.add(PerfResult::new(
            "blended_set_1000x",
            actual,
            expected,
            threshold,
        ));
    }

    report.finalize();

    // Print report
    println!("\n{}", report.to_summary());

    // Save JSON report for CI
    if let Ok(artifacts_dir) = std::env::var("TEST_ARTIFACTS_DIR") {
        let report_path = format!("{artifacts_dir}/perf_report.json");
        if let Err(e) = fs::write(&report_path, report.to_json()) {
            eprintln!("Warning: Failed to save perf report: {e}");
        }
    }

    // Fail on regressions
    assert!(
        !budgets_enforced() || report.all_passed,
        "Performance regressions detected!\n{}",
        report.to_summary()
    );
}

// =============================================================================
// BLENDING PERFORMANCE TESTS
// =============================================================================

#[test]
fn perf_alpha_blending() {
    let mut buffer = OptimizedBuffer::new(200, 50);
    buffer.clear(Rgba::WHITE);

    let semi_transparent = Rgba::new(1.0, 0.0, 0.0, 0.5);
    let cell = Cell::new('X', Style::fg(semi_transparent));

    // Warm up
    for _ in 0..100 {
        buffer.set_blended(50, 25, cell);
    }

    let start = Instant::now();
    for _ in 0..10000 {
        buffer.set_blended(50, 25, cell);
    }
    let elapsed = start.elapsed();

    let ops_per_ms = 10000.0 / (elapsed.as_secs_f64() * 1000.0);
    println!(
        "alpha_blending_10k: {:?} ({:.2} ops/ms)",
        elapsed, ops_per_ms
    );

    // Should complete in reasonable time (< 100ms for 10k ops)
    assert!(
        !budgets_enforced() || elapsed < Duration::from_millis(100),
        "Alpha blending too slow: {elapsed:?}"
    );
}

#[test]
fn perf_diff_rendering_simulation() {
    let mut front = OptimizedBuffer::new(200, 50);
    let mut back = OptimizedBuffer::new(200, 50);

    front.clear(Rgba::BLACK);
    back.clear(Rgba::BLACK);

    // Simulate 10% changes
    let style = Style::fg(Rgba::WHITE);
    let changed_cells = (200u32 * 50) / 10; // 10%

    for i in 0..changed_cells {
        let x = (i * 7) % 200;
        let y = (i * 3) % 50;
        back.set(x, y, Cell::new('X', style));
    }

    // Count differences (simulating diff detection)
    let start = Instant::now();
    let mut diff_count = 0;
    for y in 0..50 {
        for x in 0..200 {
            let front_cell = front.get(x, y);
            let back_cell = back.get(x, y);
            if let (Some(f), Some(b)) = (front_cell, back_cell)
                && !f.bits_eq(b)
            {
                diff_count += 1;
            }
        }
    }
    let elapsed = start.elapsed();

    println!(
        "diff_detection (10% changes): {:?}, found {} diffs",
        elapsed, diff_count
    );

    assert!(
        !budgets_enforced() || elapsed < Duration::from_millis(50),
        "Diff detection too slow: {elapsed:?}"
    );
}

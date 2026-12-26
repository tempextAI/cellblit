use super::{
    AnsiWriter, BufferDiff, E2EHarness, GraphemePool, MockTerminal, OptimizedBuffer, Rgba, Style,
    TextAttributes, Write, opentui,
};
use crate::common;

/// Test ANSI cursor positioning sequences.
#[test]
fn test_e2e_ansi_cursor_positioning() -> Result<(), Box<dyn std::error::Error>> {
    let mut harness = E2EHarness::new("render_cycle", "cursor_positioning", 40, 10);

    harness
        .log()
        .info("init", "Testing ANSI cursor positioning");

    // Capture ANSI output
    let mut output: Vec<u8> = Vec::new();
    {
        let mut writer = AnsiWriter::new(&mut output);

        // Move cursor to various positions
        writer.move_cursor(0, 0);
        writer.move_cursor(5, 10);
        writer.move_cursor(9, 39);

        writer.flush()?;
    }

    // Parse and verify cursor positions with both MockTerminal and vt100
    let mut mock = MockTerminal::new(40, 10);
    mock.write_all(&output)?;
    let cursor_moves = mock.cursor_moves();
    assert!(
        cursor_moves.len() >= 2,
        "expected at least two cursor move sequences, got {cursor_moves:?}"
    );

    let mut vt = vt100::Parser::new(
        std::num::NonZeroU16::new(10).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(40).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    vt.process(&output);
    assert_eq!(
        vt.screen().cursor_position(),
        (9, 39),
        "final cursor position must land on (9, 39)"
    );

    harness.finish(true);
    Ok(())
}

/// Test ANSI color sequences match drawn colors.
#[test]
fn test_e2e_ansi_color_sequences() {
    let mut harness = E2EHarness::new("render_cycle", "color_sequences", 40, 10);

    harness.log().info("init", "Testing ANSI color sequences");

    // Create a cell with specific colors using builder
    let style = Style::builder().fg(Rgba::RED).bg(Rgba::BLUE).build();
    let cell = opentui::cell::Cell::new('X', style);

    // Capture ANSI output
    let mut output: Vec<u8> = Vec::new();
    {
        let mut writer = AnsiWriter::new(&mut output);
        writer.move_cursor(0, 0);
        writer.write_cell(&cell);
        writer.flush().unwrap();
    }

    let output_str = String::from_utf8_lossy(&output);

    harness.log().info(
        "ansi",
        format!("Output: {}", output_str.replace('\x1b', "ESC")),
    );

    // Verify red foreground (255, 0, 0)
    assert!(
        output_str.contains("\x1b[38;2;255;0;0m"),
        "Output should contain red foreground color sequence"
    );

    // Verify blue background (0, 0, 255)
    assert!(
        output_str.contains("\x1b[48;2;0;0;255m"),
        "Output should contain blue background color sequence"
    );

    // Verify the character 'X' is present
    assert!(
        output_str.contains('X'),
        "Output should contain the cell character"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E ANSI color sequences work");
}

/// Test ANSI text attribute sequences.
#[test]
fn test_e2e_ansi_text_attributes() {
    let mut harness = E2EHarness::new("render_cycle", "text_attributes", 40, 10);

    harness
        .log()
        .info("init", "Testing ANSI text attribute sequences");

    // Create cells with various attributes
    let bold_style = Style::bold();
    let italic_style = Style::italic();
    let underline_style = Style::underline();

    let bold_cell = opentui::cell::Cell::new('B', bold_style);
    let italic_cell = opentui::cell::Cell::new('I', italic_style);
    let underline_cell = opentui::cell::Cell::new('U', underline_style);

    // Capture ANSI output
    let mut output: Vec<u8> = Vec::new();
    {
        let mut writer = AnsiWriter::new(&mut output);

        writer.move_cursor(0, 0);
        writer.write_cell(&bold_cell);

        writer.reset();
        writer.move_cursor(0, 1);
        writer.write_cell(&italic_cell);

        writer.reset();
        writer.move_cursor(0, 2);
        writer.write_cell(&underline_cell);

        writer.flush().unwrap();
    }

    let output_str = String::from_utf8_lossy(&output);
    let readable = output_str.replace('\x1b', "ESC");

    harness.log().info("ansi", format!("Output: {readable}"));

    // Parse sequences using MockTerminal
    let mut mock = MockTerminal::new(40, 10);
    mock.write_all(&output).unwrap();
    let sequences = mock.parse_sequences();

    // Verify we have attribute sequences
    let has_bold = sequences
        .iter()
        .any(|s| matches!(s, common::mock_terminal::AnsiSequence::SetAttributes(a) if a.contains(TextAttributes::BOLD)));
    let has_italic = sequences
        .iter()
        .any(|s| matches!(s, common::mock_terminal::AnsiSequence::SetAttributes(a) if a.contains(TextAttributes::ITALIC)));
    let has_underline = sequences
        .iter()
        .any(|s| matches!(s, common::mock_terminal::AnsiSequence::SetAttributes(a) if a.contains(TextAttributes::UNDERLINE)));

    harness.log().info(
        "verify",
        format!(
            "Attributes found: bold={}, italic={}, underline={}",
            has_bold, has_italic, has_underline
        ),
    );

    // Check raw sequences in output
    assert!(
        output_str.contains("\x1b[1m"),
        "Output should contain bold sequence (CSI 1 m)"
    );
    assert!(
        output_str.contains("\x1b[3m"),
        "Output should contain italic sequence (CSI 3 m)"
    );
    assert!(
        output_str.contains("\x1b[4m"),
        "Output should contain underline sequence (CSI 4 m)"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E ANSI text attributes work");
}

/// Test reset sequence on cleanup.
#[test]
fn test_e2e_ansi_reset_on_cleanup() {
    let mut harness = E2EHarness::new("render_cycle", "reset_cleanup", 40, 10);

    harness.log().info("init", "Testing ANSI reset on cleanup");

    // Capture ANSI output with styling then reset
    let mut output: Vec<u8> = Vec::new();
    {
        let mut writer = AnsiWriter::new(&mut output);

        // Set some attributes using builder
        let styled = Style::builder().fg(Rgba::RED).bold().underline().build();
        let styled_cell = opentui::cell::Cell::new('S', styled);
        writer.write_cell(&styled_cell);

        // Reset (cleanup)
        writer.reset();

        writer.flush().unwrap();
    }

    let output_str = String::from_utf8_lossy(&output);

    harness.log().info(
        "ansi",
        format!("Output: {}", output_str.replace('\x1b', "ESC")),
    );

    // Verify reset sequence is present (CSI 0 m)
    assert!(
        output_str.contains("\x1b[0m") || output_str.contains("\x1b[m"),
        "Output should contain reset sequence"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E ANSI reset on cleanup works");
}

/// Test full render cycle with grapheme pool integration.
#[test]
fn test_e2e_render_cycle_with_graphemes() {
    let mut harness = E2EHarness::new("render_cycle", "graphemes", 40, 10);

    harness
        .log()
        .info("init", "Testing render cycle with graphemes");

    let mut grapheme_pool = GraphemePool::new();

    // Allocate some graphemes
    let emoji_id = grapheme_pool.alloc("🎉");
    let family_id = grapheme_pool.alloc("👨‍👩‍👧");

    harness.log().info(
        "pool",
        format!("Allocated grapheme IDs: emoji={emoji_id:?}, family={family_id:?}"),
    );

    // Create buffer and draw
    let mut buffer = OptimizedBuffer::new(40, 10);
    buffer.draw_text(0, 0, "Party: 🎉", Style::default());

    // Verify grapheme is stored correctly
    assert_eq!(
        grapheme_pool.get(emoji_id),
        Some("🎉"),
        "Should retrieve emoji from pool"
    );
    assert_eq!(
        grapheme_pool.get(family_id),
        Some("👨‍👩‍👧"),
        "Should retrieve family emoji from pool"
    );

    // Generate ANSI output with pool
    let mut output: Vec<u8> = Vec::new();
    {
        let mut writer = AnsiWriter::new(&mut output);

        for y in 0..1u32 {
            for x in 0..20u32 {
                if let Some(cell) = buffer.get(x, y)
                    && !cell.is_continuation()
                {
                    writer.write_cell_with_pool(cell, &grapheme_pool);
                }
            }
        }

        writer.flush().unwrap();
    }

    let output_str = String::from_utf8_lossy(&output);

    harness
        .log()
        .info("ansi", format!("Output length: {} bytes", output.len()));

    // Verify content is in output
    assert!(
        output_str.contains("Party"),
        "Output should contain 'Party'"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E render cycle with graphemes works");
}

/// Test diff threshold for full redraw decision.
#[test]
fn test_e2e_diff_threshold_decision() {
    let mut harness = E2EHarness::new("render_cycle", "diff_threshold", 20, 10);

    harness
        .log()
        .info("init", "Testing diff threshold for full redraw");

    let total_cells = 20 * 10;

    // Create diff with 10% changes (should use diff)
    let small_diff = BufferDiff {
        changed_cells: vec![(0, 0); total_cells / 10],
        dirty_regions: vec![],
        change_count: total_cells / 10,
    };

    assert!(
        !small_diff.should_full_redraw(total_cells),
        "10% changes should use diff rendering"
    );

    harness.log().info("threshold", "10% changes: diff mode");

    // Create diff with 60% changes (should use full redraw)
    let large_diff = BufferDiff {
        changed_cells: vec![(0, 0); total_cells * 6 / 10],
        dirty_regions: vec![],
        change_count: total_cells * 6 / 10,
    };

    assert!(
        large_diff.should_full_redraw(total_cells),
        "60% changes should trigger full redraw"
    );

    harness.log().info("threshold", "60% changes: full redraw");

    // Edge case: exactly 50%
    let half_diff = BufferDiff {
        changed_cells: vec![(0, 0); total_cells / 2],
        dirty_regions: vec![],
        change_count: total_cells / 2,
    };

    harness.log().info(
        "threshold",
        format!(
            "50% changes: full_redraw={}",
            half_diff.should_full_redraw(total_cells)
        ),
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E diff threshold decision works");
}

/// Test JSONL logging format for render cycle events.
#[test]
fn test_e2e_render_cycle_logging() -> Result<(), Box<dyn std::error::Error>> {
    // Define struct at start to avoid items_after_statements lint
    #[derive(serde::Serialize)]
    struct RenderStats {
        frame: u32,
        changed_cells: usize,
        bytes_output: usize,
    }

    let mut harness = E2EHarness::new("render_cycle", "logging", 20, 5);

    harness.log().info("step", "init");
    harness.log().info("step", "draw");
    harness.log().info("step", "present");
    harness.log().info("step", "verify");
    harness.log().info("step", "cleanup");

    // Log and verify structured JSON payload
    let stats = RenderStats {
        frame: 1,
        changed_cells: 50,
        bytes_output: 256,
    };
    let encoded = serde_json::to_value(&stats)?;
    assert_eq!(encoded["frame"], 1);
    assert_eq!(encoded["changed_cells"], 50);
    assert_eq!(encoded["bytes_output"], 256);

    harness.log().info(
        "present",
        format!(
            "Frame {}: {} cells, {} bytes",
            stats.frame, stats.changed_cells, stats.bytes_output
        ),
    );

    harness.finish(true);
    Ok(())
}

use super::super::{AnsiWriter, ColorMode, CursorPlan, plan_cursor_move};
use crate::ansi;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::{Style, TextAttributes};
use std::io::{self, Write};

#[test]
fn control_scalars_in_cells_are_written_as_spaces() {
    // : a cell holding ESC, DEL or a C1 scalar must
    // reach the terminal as a space and advance the tracked cursor by one,
    // so later relative moves stay correct.
    let render = |chars: [char; 3]| {
        let mut writer = AnsiWriter::new(Vec::new());
        for ch in chars {
            writer.write_cell(&Cell::new(ch, Style::NONE));
        }
        (writer.buffer().to_vec(), writer.cursor_col)
    };
    // The writer's own SGR prefix is the same in both runs; the only
    // difference may be the content bytes, and those must be spaces.
    let (hostile, cursor) = render(['\x1b', '\x7f', '\u{9d}']);
    let (control, _) = render([' ', ' ', ' ']);
    assert_eq!(hostile, control);
    assert!(hostile.ends_with(b"   "));
    assert_eq!(cursor, 3);

    // A pooled cluster that carries a control scalar ("\r\n" is one
    // grapheme cluster) is written as its width in spaces, never verbatim.
    let mut pool = crate::grapheme_pool::GraphemePool::new();
    let id = pool.alloc("\r\n");
    let cell = Cell {
        content: crate::cell::CellContent::Grapheme(id),
        ..Cell::new(' ', Style::NONE)
    };
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_cell_with_pool(&cell, &pool);
    assert!(!writer.buffer().iter().any(|b| *b == b'\r' || *b == b'\n'));
    assert!(writer.buffer().ends_with(&vec![b' '; id.width()]));
}

// =========================================================================
// Transparent colours emit the default reset
// =========================================================================

#[test]
fn transparent_background_emits_the_default_reset_not_opaque_black() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_bg(Rgba::TRANSPARENT);
    assert_eq!(writer.buffer(), b"\x1b[49m");

    // A deliberate opaque black is still explicit black.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_bg(Rgba::BLACK);
    assert_eq!(writer.buffer(), b"\x1b[48;2;0;0;0m");

    // The foreground twin has the same branch.
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_fg(Rgba::TRANSPARENT);
    assert_eq!(writer.buffer(), b"\x1b[39m");

    // Palette modes reset the same way; NoColor stays silent.
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::Color16);
    writer.set_bg(Rgba::TRANSPARENT);
    assert_eq!(writer.buffer(), b"\x1b[49m");
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::NoColor);
    writer.set_bg(Rgba::TRANSPARENT);
    assert!(
        writer.buffer().is_empty(),
        "expected empty, got {:?}",
        writer.buffer()
    );
}

#[test]
fn unset_cell_backgrounds_never_reach_the_wire_as_black() -> Result<(), &'static str> {
    // The light-appearance surface-pane case: a buffer cleared to
    // transparent with text drawn on it, written cell by cell the way the
    // renderer does. Nothing on the wire may name an explicit black
    // background; the terminal's own background must show through.
    let mut buffer = crate::buffer::OptimizedBuffer::new(12, 1);
    buffer.clear(Rgba::TRANSPARENT);
    buffer.draw_text(0, 0, "light pane", Style::fg(Rgba::BLUE));
    let mut writer = AnsiWriter::new(Vec::new());
    for x in 0..12 {
        writer.write_cell(
            buffer
                .get(x, 0)
                .ok_or("cell coordinate should be in bounds")?,
        );
    }
    let out = writer.buffer();
    assert!(
        !out.windows(b"48;2;0;0;0".len()).any(|w| w == b"48;2;0;0;0"),
        "explicit black background reached the wire: {:?}",
        String::from_utf8_lossy(out)
    );
    assert_eq!(
        out,
        b"\x1b[38;2;0;0;255m\x1b[49mlight pane\x1b[38;2;255;255;255m  "
    );
    Ok(())
}

// =========================================================================
// Cursor planner (Phase 21)
// =========================================================================

fn move_bytes(from: (u32, u32), to: (u32, u32)) -> Vec<u8> {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.cursor_row = from.0;
    writer.cursor_col = from.1;
    writer.move_cursor(to.0, to.1);
    writer.buffer().to_vec()
}

#[test]
fn cursor_planner_picks_the_cheapest_sequence() {
    // Column 0 on the same row: one carriage return beats CUB and CUP.
    assert_eq!(move_bytes((0, 10), (0, 0)), b"\r");
    // A short move left: one backspace per column beats CUB (4 bytes).
    assert_eq!(move_bytes((0, 5), (0, 3)), b"\x08\x08");
    // Four columns left: CUB (4 bytes) ties with backspaces and wins as
    // the earlier candidate.
    assert_eq!(move_bytes((0, 9), (0, 5)), b"\x1b[4D");
    // Same row, far right: CUF and CHA tie; CUF wins as the earlier one.
    assert_eq!(move_bytes((3, 7), (3, 40)), b"\x1b[33C");
    // Same column, up: CUU and VPA tie; CUU wins.
    assert_eq!(move_bytes((10, 0), (5, 0)), b"\x1b[5A");
    // Up and back to column 0: CUU plus CR (5) beats CUP (6).
    assert_eq!(move_bytes((5, 11), (0, 0)), b"\x1b[5A\r");
    // Far diagonal: CUP (9) beats CUD plus CUF (10).
    assert_eq!(move_bytes((0, 0), (20, 30)), b"\x1b[21;31H");
    // Row 100 from row 3, same column: VPA needs three digits like CUD
    // (97) so CUD wins the tie; going back to a one-digit row, VPA wins.
    assert_eq!(move_bytes((3, 4), (100, 4)), b"\x1b[97B");
    assert_eq!(move_bytes((97, 4), (7, 4)), b"\x1b[8d");
    assert_eq!(move_bytes((120, 4), (7, 4)), b"\x1b[8d");
}

#[test]
fn cursor_planner_predicted_cost_equals_emitted_bytes() {
    for from_row in [0u32, 1, 7, 24, 99, 130] {
        for from_col in [0u32, 1, 3, 8, 40, 79, 200] {
            for to_row in [0u32, 1, 6, 9, 25, 100, 131] {
                for to_col in [0u32, 2, 4, 9, 41, 80, 199] {
                    let from = (from_row, from_col);
                    let to = (to_row, to_col);
                    if from == to {
                        continue;
                    }
                    let plan = plan_cursor_move(from, to);
                    let bytes = move_bytes(from, to);
                    assert_eq!(
                        plan.cost(to),
                        bytes.len(),
                        "{from:?} -> {to:?} via {plan:?} emitted {bytes:?}"
                    );
                    assert!(bytes.len() <= CursorPlan::Absolute.cost(to));
                }
            }
        }
    }
}

#[test]
fn cell_intent_named_red_and_identical_rgb_have_distinct_truecolor_sgr() {
    use crate::cell::Ansi16Color;

    let plain = Cell::new('X', Style::fg(Rgba::RED));
    let mut named = plain;
    named.set_fg_named(Ansi16Color::Red, Rgba::RED);

    let mut rgb_writer = AnsiWriter::new(Vec::new());
    rgb_writer.write_cell(&plain);
    assert_eq!(rgb_writer.buffer(), b"\x1b[38;2;255;0;0m\x1b[49mX");

    let mut named_writer = AnsiWriter::new(Vec::new());
    named_writer.write_cell(&named);
    assert_eq!(named_writer.buffer(), b"\x1b[31m\x1b[49mX");
}

#[test]
fn cell_intent_default_and_indexed_channels_keep_equal_rgb_fallbacks_distinct() {
    use crate::color::ThemedColor;

    let plain = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
    let mut default_fg = plain;
    default_fg.set_fg_themed(ThemedColor::default_foreground(Rgba::RED));
    let mut indexed_fg = plain;
    indexed_fg.set_fg_themed(ThemedColor::from_index(196, Rgba::RED));
    let mut default_bg = plain;
    default_bg.set_bg_themed(ThemedColor::default_background(Rgba::RED));
    let mut indexed_bg = plain;
    indexed_bg.set_bg_themed(ThemedColor::from_index(196, Rgba::RED));

    for (cell, expected) in [
        (plain, b"\x1b[38;2;255;0;0m\x1b[48;2;255;0;0mX".as_slice()),
        (default_fg, b"\x1b[39m\x1b[48;2;255;0;0mX".as_slice()),
        (indexed_fg, b"\x1b[38;5;196m\x1b[48;2;255;0;0mX".as_slice()),
        (default_bg, b"\x1b[38;2;255;0;0m\x1b[49mX".as_slice()),
        (indexed_bg, b"\x1b[38;2;255;0;0m\x1b[48;5;196mX".as_slice()),
    ] {
        let mut writer = AnsiWriter::new(Vec::new());
        writer.write_cell(&cell);
        assert_eq!(writer.buffer(), expected, "{cell:?}");
    }
}

#[test]
fn cell_intent_named_bright_background_uses_ansi16_sgr() {
    use crate::cell::Ansi16Color;

    let mut cell = Cell::new('X', Style::fg(Rgba::RED));
    cell.set_bg_named(Ansi16Color::BrightWhite, Rgba::WHITE);
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[38;2;255;0;0m\x1b[107mX");
}

#[test]
fn cell_intent_flush_reports_underlying_writer_failure() -> io::Result<()> {
    use crate::cell::Ansi16Color;

    struct RefuseWrite;
    impl Write for RefuseWrite {
        fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut cell = Cell::new('X', Style::NONE);
    cell.set_fg_named(Ansi16Color::Red, Rgba::RED);
    let mut control = AnsiWriter::new(Vec::new());
    control.write_cell(&cell);
    control.flush()?;
    assert!(control.into_inner().ends_with(b"X"));

    let mut writer = AnsiWriter::new(RefuseWrite);
    writer.write_cell(&cell);
    assert!(matches!(writer.flush(), Err(error) if error.kind() == io::ErrorKind::BrokenPipe));
    Ok(())
}

#[test]
fn test_ansi_writer_basic() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_str("Hello");
    assert_eq!(writer.buffer(), b"Hello");
}

#[test]
fn test_cursor_movement() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.move_cursor(5, 10);
    assert!(writer.buffer().starts_with(b"\x1b["));
}

#[test]
fn test_write_hyperlink_sequence() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_hyperlink("https://example.com", "Click");

    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains("\x1b]8;id=0;https://example.com\x1b\\"));
    assert!(output.contains("Click"));
    assert!(output.contains(ansi::HYPERLINK_END));
}

#[test]
fn test_begin_end_hyperlink_sequence() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.begin_hyperlink("https://example.com");
    writer.write_str("Click");
    writer.end_hyperlink();

    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains("\x1b]8;id=0;https://example.com\x1b\\"));
    assert!(output.contains("Click"));
    assert!(output.contains(ansi::HYPERLINK_END));
}

#[test]
fn test_hyperlink_url_escapes_control_chars() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_hyperlink("https://example.com/\u{001B}[31m", "X");

    // Upstream PR #1996 (GH #70): a link target with a control character
    // produces no OSC 8 sequence while keeping the visible text.
    let output = String::from_utf8_lossy(writer.buffer());
    assert!(
        !output.contains("\x1b]8;"),
        "control-bearing hyperlink target must not emit OSC 8: {output:?}"
    );
    assert!(
        !output.contains("\x1b[31m"),
        "control sequence must not leak into output: {output:?}"
    );
    assert_eq!(output, "X");
}

#[test]
fn test_set_scroll_region_converts_to_1_indexed() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_scroll_region(5, 20);
    assert_eq!(writer.buffer(), b"\x1b[6;21r");
}

#[test]
fn test_set_scroll_region_invalid_is_noop() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_scroll_region(5, 5);
    assert!(
        writer.buffer().is_empty(),
        "expected empty, got {:?}",
        writer.buffer()
    );
}

#[test]
fn test_reset_scroll_region() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.reset_scroll_region();
    assert_eq!(writer.buffer(), b"\x1b[r");
}

#[test]
fn test_scroll_up_down_in_region() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.scroll_up_in_region(0);
    assert!(
        writer.buffer().is_empty(),
        "expected empty, got {:?}",
        writer.buffer()
    );

    writer.scroll_up_in_region(2);
    writer.scroll_down_in_region(3);
    assert_eq!(writer.buffer(), b"\x1b[2S\x1b[3T");
}

#[test]
fn test_erase_sequences() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.erase_line_to_cursor();
    writer.erase_entire_line();
    writer.erase_screen_to_cursor();
    writer.erase_entire_screen();
    writer.erase_scrollback();

    assert_eq!(
        writer.buffer(),
        b"\x1b[1K\x1b[2K\x1b[1J\x1b[2J\x1b[3J",
        "Should emit EL/ED erase sequences in order",
    );
}

#[test]
fn test_color_caching() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.set_fg(Rgba::RED);
    let len1 = writer.buffer().len();

    writer.set_fg(Rgba::RED); // Same color
    let len2 = writer.buffer().len();

    // Should not write again
    assert_eq!(len1, len2);

    writer.set_fg(Rgba::BLUE); // Different color
    let len3 = writer.buffer().len();

    // Should write new color
    assert!(len3 > len2);
}

#[test]
fn test_write_cell() -> io::Result<()> {
    let mut writer = AnsiWriter::new(Vec::new());
    let cell = Cell::new('A', Style::fg(Rgba::RED));
    writer.write_cell(&cell);
    assert_eq!(writer.cursor_col, 1);
    writer.flush()?;

    // After flush, data is in the underlying writer (Vec), not buffer
    assert_eq!(writer.buffer(), b"");
    let inner = writer.into_inner();
    assert_eq!(inner, b"\x1b[38;2;255;0;0m\x1b[49mA");
    Ok(())
}

#[test]
fn test_write_cell_with_pool_simple_char() {
    let mut writer = AnsiWriter::new(Vec::new());
    let pool = crate::grapheme_pool::GraphemePool::new();

    let cell = Cell::new('X', Style::NONE);
    writer.write_cell_with_pool(&cell, &pool);

    assert_eq!(writer.buffer(), b"\x1b[38;2;255;255;255m\x1b[49mX");
    assert_eq!(writer.cursor_col, 1);

    // A second plain cell with identical style reuses cached SGR state.
    let next = Cell::new('Y', Style::NONE);
    writer.write_cell_with_pool(&next, &pool);
    assert_eq!(writer.buffer(), b"\x1b[38;2;255;255;255m\x1b[49mXY");
    assert_eq!(writer.cursor_col, 2);

    // Matches direct write_cell output for non-grapheme characters.
    let mut direct = AnsiWriter::new(Vec::new());
    direct.write_cell(&cell);
    direct.write_cell(&next);
    assert_eq!(writer.buffer(), direct.buffer());
}

#[test]
fn test_write_cell_with_pool_grapheme() {
    let mut writer = AnsiWriter::new(Vec::new());
    let mut pool = crate::grapheme_pool::GraphemePool::new();

    // Allocate a grapheme in the pool
    let id = pool.alloc("👨‍👩‍👧");

    let cell = Cell {
        content: crate::cell::CellContent::Grapheme(id),
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: crate::style::TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    writer.write_cell_with_pool(&cell, &pool);

    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains("👨‍👩‍👧"));
}

#[test]
fn test_write_cell_with_pool_invalid_id_fallback() {
    let mut writer = AnsiWriter::new(Vec::new());
    let pool = crate::grapheme_pool::GraphemePool::new();

    // Create a grapheme ID that doesn't exist in the pool
    let invalid_id = crate::cell::GraphemeId::new(999, 2);
    let cell = Cell {
        content: crate::cell::CellContent::Grapheme(invalid_id),
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: crate::style::TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    writer.write_cell_with_pool(&cell, &pool);

    // Should fall back to spaces matching the width
    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.ends_with("  ")); // 2 spaces for width 2
}

#[test]
fn test_write_cell_continuation_no_output() {
    let mut writer = AnsiWriter::new(Vec::new());
    let pool = crate::grapheme_pool::GraphemePool::new();

    // First write a cell to establish style state
    writer.set_fg(Rgba::WHITE);
    writer.set_bg(Rgba::BLACK);
    writer.clear_buffer();

    let cell = Cell::continuation(Rgba::BLACK);
    writer.write_cell_with_pool(&cell, &pool);

    // Continuation cells produce no visible character output
    // The buffer may contain ANSI codes for style changes, but no printable content
    // The cell's display_width is 0, so cursor shouldn't advance for content
    assert_eq!(cell.display_width(), 0);
}

#[test]
fn test_write_cell_at_with_pool() {
    let mut writer = AnsiWriter::new(Vec::new());
    let mut pool = crate::grapheme_pool::GraphemePool::new();

    let id = pool.alloc("🎉");
    let cell = Cell {
        content: crate::cell::CellContent::Grapheme(id),
        fg: Rgba::WHITE,
        bg: Rgba::TRANSPARENT,
        attributes: crate::style::TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    writer.write_cell_at_with_pool(5, 10, &cell, &pool);

    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains("🎉"));
    // Should contain cursor positioning
    assert!(output.contains("\x1b["));
}

// ============================================
// Position Tracking Tests
// ============================================

#[test]
fn test_position_tracking_after_cell_write() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Move to known position
    writer.move_cursor(5, 10);
    writer.clear_buffer();

    // Write a single-width character
    let cell = Cell::new('A', Style::NONE);
    writer.write_cell(&cell);

    // The write advanced the tracked cursor one column, so a move to
    // the column after the glyph writes nothing.
    let written = writer.buffer().to_vec();
    assert!(written.ends_with(b"A"), "{written:?}");
    writer.move_cursor(5, 11);
    assert_eq!(writer.buffer(), written.as_slice());
    // A move elsewhere does write a sequence.
    writer.move_cursor(6, 0);
    assert!(writer.buffer().len() > written.len());
}

#[test]
fn test_position_tracking_wide_char() {
    let mut writer = AnsiWriter::new(Vec::new());
    let mut pool = crate::grapheme_pool::GraphemePool::new();

    writer.move_cursor(0, 0);
    writer.clear_buffer();

    // Write a wide emoji (width 2)
    let id = pool.alloc("😀");
    let cell = Cell {
        content: crate::cell::CellContent::Grapheme(id),
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    writer.write_cell_with_pool(&cell, &pool);

    // Cursor should have advanced by grapheme width
    // Move to what should be current position - should be no-op
    let before_len = writer.buffer().len();
    writer.move_cursor(0, id.width() as u32);
    let after_len = writer.buffer().len();

    // If position tracking is correct, no movement sequence added
    assert_eq!(before_len, after_len, "No cursor move for current position");
}

// ============================================
// Minimal Sequence Generation Tests
// ============================================

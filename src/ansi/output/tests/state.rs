use super::super::{AnsiWriter, ColorMode};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::style::{Style, TextAttributes};

#[test]
fn cell_intent_cache_tracks_channels_independently_with_identical_fallbacks() {
    use crate::cell::Ansi16Color;
    use crate::color::ThemedColor;

    let mut cell = Cell::new('X', Style::NONE);
    cell.set_fg_named(Ansi16Color::Red, Rgba::RED);
    cell.set_bg_named(Ansi16Color::Blue, Rgba::BLUE);
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[31m\x1b[44mX");

    writer.clear_buffer();
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"X");

    writer.clear_buffer();
    cell.set_fg_themed(ThemedColor::plain(Rgba::RED));
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[38;2;255;0;0mX");

    writer.clear_buffer();
    cell.set_bg_themed(ThemedColor::from_index(4, Rgba::BLUE));
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[48;5;4mX");

    writer.clear_buffer();
    cell.set_fg_themed(ThemedColor::default_foreground(Rgba::RED));
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[39mX");

    writer.clear_buffer();
    cell.set_bg_themed(ThemedColor::default_background(Rgba::BLUE));
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[49mX");

    writer.clear_buffer();
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"X");
}

#[test]
fn cell_intent_respects_colour_tiers_and_mode_changes() {
    use crate::cell::Ansi16Color;
    use crate::color::ThemedColor;

    let mut cell = Cell::new('X', Style::NONE);
    cell.set_fg_named(Ansi16Color::Red, Rgba::RED);
    cell.set_bg_themed(ThemedColor::from_index(196, Rgba::RED));
    for (mode, expected) in [
        (ColorMode::TrueColor, b"\x1b[31m\x1b[48;5;196mX".as_slice()),
        (ColorMode::Color256, b"\x1b[31m\x1b[48;5;196mX".as_slice()),
        (ColorMode::Color16, b"\x1b[31m\x1b[101mX".as_slice()),
        (ColorMode::NoColor, b"X".as_slice()),
    ] {
        let mut writer = AnsiWriter::with_color_mode(Vec::new(), mode);
        writer.write_cell(&cell);
        assert_eq!(writer.buffer(), expected, "{mode:?}");
    }
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::NoColor);
    writer.write_cell(&cell);
    writer.clear_buffer();
    writer.set_color_mode(ColorMode::TrueColor);
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[31m\x1b[48;5;196mX");
}

#[test]
fn cell_intent_pool_writers_and_reset_keep_colour_and_grapheme() {
    use crate::cell::{Ansi16Color, CellContent};
    use crate::color::ThemedColor;

    let mut pool = GraphemePool::new();
    let mut cell = Cell::new('X', Style::NONE);
    cell.content = CellContent::Grapheme(pool.intern("e\u{301}"));
    cell.set_fg_named(Ansi16Color::Green, Rgba::GREEN);
    cell.set_bg_themed(ThemedColor::default_background(Rgba::RED));
    let expected = "\x1b[32m\x1b[49me\u{301}".as_bytes();
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_cell_with_link_and_pool(&cell, None, &pool);
    assert_eq!(writer.buffer(), expected);
    writer.reset();
    writer.clear_buffer();
    writer.write_cell_with_pool_and_link(&cell, &pool, None);
    assert_eq!(writer.buffer(), expected);
    writer.reset_state();
    writer.clear_buffer();
    writer.write_cell_with_pool(&cell, &pool);
    assert_eq!(writer.buffer(), expected);
}

#[test]
fn cell_intent_color16_uses_ansi16_for_low_indices_whatever_the_fallback() {
    use crate::color::ThemedColor;

    let mut cell = Cell::new('X', Style::NONE);
    cell.set_fg_themed(ThemedColor::from_index(1, Rgba::BLUE));
    cell.set_bg_themed(ThemedColor::from_index(9, Rgba::BLUE));
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::Color16);
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[31m\x1b[101mX");

    // Above 15 a 16-colour terminal cannot address the index: the fallback
    // colour is quantized as before.
    cell.set_fg_themed(ThemedColor::from_index(200, Rgba::RED));
    writer.clear_buffer();
    writer.write_cell(&cell);
    assert_eq!(writer.buffer(), b"\x1b[91mX");
}

#[test]
fn underline_index_is_written_as_indexed_sgr58_and_differs_from_its_rgb() {
    use crate::style::{ExtendedStyle, UnderlineStyle};

    let mut cell = Cell::new('X', Style::NONE);
    cell.ext = ExtendedStyle::underline(UnderlineStyle::Curly).with_underline_index(4);
    assert_eq!(cell.ext.underline_index(), Some(4));
    let mut writer = AnsiWriter::new(Vec::new());
    writer.set_styled_underlines(true);
    writer.write_cell(&cell);
    let indexed = writer.buffer().to_vec();
    assert!(
        indexed.windows(8).any(|w| w == b"\x1b[58;5;4"),
        "{}",
        String::from_utf8_lossy(&indexed)
    );
    // The same colour given as RGB is a different instruction.
    let rgb = Rgba::from_256_color(4);
    cell.ext = cell.ext.with_underline_color(rgb);
    assert_eq!(cell.ext.underline_index(), None);
    writer.clear_buffer();
    writer.write_cell(&cell);
    assert!(String::from_utf8_lossy(writer.buffer()).contains("\x1b[58;2;"));
    cell.ext = cell.ext.without_underline_color();
    assert_eq!(
        (cell.ext.underline_index(), cell.ext.underline_rgb()),
        (None, None)
    );
}

#[test]
fn cell_intent_transparent_and_default_colours_share_one_default_write() {
    let mut legacy = Cell::new('a', Style::NONE);
    legacy.fg = Rgba::TRANSPARENT;
    legacy.bg = Rgba::TRANSPARENT;
    let mut themed = Cell::new('b', Style::NONE);
    themed.set_fg_themed(crate::color::ThemedColor::default_foreground(Rgba::WHITE));
    themed.set_bg_themed(crate::color::ThemedColor::default_background(Rgba::BLACK));
    let mut writer = AnsiWriter::new(Vec::new());
    for cell in [&legacy, &themed, &legacy, &themed] {
        writer.write_cell(cell);
    }
    assert_eq!(writer.buffer(), b"\x1b[39m\x1b[49mabab");
}

#[test]
fn intensity_transition_restores_the_retained_bold_or_dim_in_terminal_state() {
    for retained in [TextAttributes::BOLD, TextAttributes::DIM] {
        let mut writer = AnsiWriter::new(Vec::new());
        let mut cell = Cell::new('A', Style::NONE);
        cell.attributes = TextAttributes::BOLD | TextAttributes::DIM;
        writer.write_cell(&cell);
        cell.content = crate::cell::CellContent::Char('B');
        cell.attributes = retained;
        writer.write_cell(&cell);
        assert!(writer.flush().is_ok());
        let mut terminal = vt100::Parser::new(
            std::num::NonZeroU16::new(1).unwrap_or(std::num::NonZeroU16::MIN),
            std::num::NonZeroU16::new(2).unwrap_or(std::num::NonZeroU16::MIN),
            0,
        );
        terminal.process(&writer.into_inner());
        let observed = terminal
            .screen()
            .cell(0, 1)
            .map(|cell| (cell.contents(), cell.bold(), cell.dim()));
        assert_eq!(
            observed,
            Some((
                "B",
                retained == TextAttributes::BOLD,
                retained == TextAttributes::DIM
            )),
            "{retained:?}"
        );
    }
}

#[test]
fn test_minimal_fg_sequence_generation() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Set initial fg color
    writer.set_fg(Rgba::RED);
    let initial_len = writer.buffer().len();
    assert!(initial_len > 0, "Should write fg sequence");

    // Set same color again - should not write
    writer.set_fg(Rgba::RED);
    let after_same = writer.buffer().len();
    assert_eq!(
        initial_len, after_same,
        "Same fg color should not emit sequence"
    );

    // Set different color - should write
    writer.set_fg(Rgba::BLUE);
    let after_diff = writer.buffer().len();
    assert!(
        after_diff > initial_len,
        "Different fg should emit sequence"
    );
}

// ============================================
// Movement Optimization Tests
// ============================================

#[test]
fn test_movement_optimization_relative_vs_absolute() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Move to initial position
    writer.move_cursor(10, 10);
    writer.clear_buffer();

    // Small relative move should use relative sequences
    writer.move_cursor(10, 11); // +1 column
    let rel_output = writer.buffer().len();

    writer.clear_buffer();
    writer.reset_state();

    // Large absolute move from origin
    writer.move_cursor(10, 11);
    let abs_output = writer.buffer().len();

    // Relative should be smaller for small moves
    // ESC[1C (4 bytes) vs ESC[11;12H (8+ bytes)
    assert!(rel_output < abs_output, "Relative move should be shorter");
}

#[test]
fn test_no_movement_when_at_position() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.move_cursor(5, 5);
    let initial = writer.buffer().to_vec();
    assert!(!initial.is_empty(), "initial cursor move emits sequence");
    writer.clear_buffer();

    // Move to same position should produce no output
    writer.move_cursor(5, 5);
    assert_eq!(writer.buffer(), b"", "No move to current position");

    // Moving to a different column emits a sequence again
    writer.move_cursor(5, 6);
    assert_ne!(writer.buffer(), b"");
    assert!(writer.buffer().starts_with(b"\x1b["));
}

// ============================================
// State Reset Tests
// ============================================

#[test]
fn test_reset_state() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Set up some state
    writer.set_fg(Rgba::RED);
    writer.set_bg(Rgba::BLUE);
    writer.set_attributes(TextAttributes::BOLD);
    writer.move_cursor(10, 20);

    // Reset state tracking (not emitting reset sequence)
    writer.reset_state();
    writer.clear_buffer();

    // Now setting colors should emit sequences again
    writer.set_fg(Rgba::RED);
    assert!(
        !writer.buffer().is_empty(),
        "After reset, fg emits sequence"
    );
}

#[test]
fn test_reset_emits_sequence() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.set_fg(Rgba::RED);
    let red_seq = writer.buffer().to_vec();
    writer.clear_buffer();

    writer.reset();

    assert_eq!(writer.buffer(), b"\x1b[0m", "Reset emits SGR 0");
    assert_ne!(writer.buffer(), red_seq.as_slice());
}

#[test]
fn test_reset_clears_color_state() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.set_fg(Rgba::RED);
    let first_red = writer.buffer().to_vec();
    assert_eq!(first_red, b"\x1b[38;2;255;0;0m");

    writer.clear_buffer();
    writer.set_fg(Rgba::RED);
    assert_eq!(writer.buffer(), b"", "duplicate color is suppressed");

    writer.reset();
    writer.clear_buffer();

    // After reset, setting the same color must emit its full SGR sequence again.
    writer.set_fg(Rgba::RED);
    assert_eq!(
        writer.buffer(),
        first_red.as_slice(),
        "After reset, color is re-emitted"
    );
}

// ============================================
// Attribute Delta Encoding Tests
// ============================================

#[test]
fn test_attribute_removal_generates_reset() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Set bold
    writer.set_attributes(TextAttributes::BOLD);
    let bold_seq = writer.buffer().to_vec();
    assert_eq!(bold_seq, b"\x1b[1m");
    writer.clear_buffer();

    // Remove bold (set empty)
    writer.set_attributes(TextAttributes::empty());

    // Should emit reset code for bold (SGR 22)
    assert_eq!(writer.buffer(), b"\x1b[22m", "Bold removal uses SGR 22");
    assert_ne!(writer.buffer(), bold_seq.as_slice());
}

#[test]
fn test_attribute_partial_removal() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Set bold + italic
    writer.set_attributes(TextAttributes::BOLD | TextAttributes::ITALIC);
    writer.clear_buffer();

    // Remove only italic, keep bold
    writer.set_attributes(TextAttributes::BOLD);

    // Should emit reset for italic (SGR 23) but not bold
    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains("23"), "Italic removal uses SGR 23");
    assert!(!output.contains("22"), "Bold should not be reset");
}

#[test]
fn test_attribute_addition_only() {
    let mut writer = AnsiWriter::new(Vec::new());

    // Start with bold
    writer.set_attributes(TextAttributes::BOLD);
    writer.clear_buffer();

    // Add italic (keep bold)
    writer.set_attributes(TextAttributes::BOLD | TextAttributes::ITALIC);

    // Should only emit italic (SGR 3), not bold again
    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains('3'), "Should add italic");
    // Should not re-emit bold since it's already set
    assert_eq!(output.matches('1').count(), 0, "Should not re-emit bold");
}

// ============================================
// Link State Tracking Tests
// ============================================

#[test]
fn test_link_end() {
    let mut writer = AnsiWriter::new(Vec::new());

    writer.set_link(Some(1), Some("https://example.com"));
    let open_seq = writer.buffer().to_vec();
    assert!(String::from_utf8_lossy(&open_seq).contains("https://example.com"));
    writer.clear_buffer();

    // End link
    writer.set_link(None, None);
    assert_eq!(writer.buffer(), b"\x1b]8;;\x1b\\", "Link end sequence");
    assert_ne!(writer.buffer(), open_seq.as_slice());

    // Repeating link end with no active link emits nothing
    writer.clear_buffer();
    writer.set_link(None, None);
    assert_eq!(writer.buffer(), b"");
}

// ============================================
// Hyperlink Capability Gating Tests
// ============================================

use super::super::cursor::digits;
use super::super::{AnsiWriter, ColorMode};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::TextAttributes;

#[test]
fn test_color_mode_setting() {
    let writer = AnsiWriter::new(Vec::new());
    assert_eq!(
        writer.color_mode(),
        ColorMode::TrueColor,
        "Default is TrueColor"
    );

    let writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::Color256);
    assert_eq!(writer.color_mode(), ColorMode::Color256);
}

#[test]
fn test_color_mode_affects_output() {
    // A color that is not one of the 16 named entries, so each mode shows
    // its own encoding rather than the themeable-palette shortcut.
    let color = Rgba::new(0.5, 0.25, 0.75, 1.0);

    // TrueColor mode
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::TrueColor);
    writer.set_fg(color);
    let tc_output = String::from_utf8_lossy(writer.buffer()).to_string();
    assert!(tc_output.contains("38;2;"), "TrueColor uses 38;2;R;G;B");

    // 256-color mode
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::Color256);
    writer.set_fg(color);
    let c256_output = String::from_utf8_lossy(writer.buffer()).to_string();
    assert!(c256_output.contains("38;5;"), "256-color uses 38;5;N");

    // No color mode
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::NoColor);
    writer.set_fg(Rgba::RED);
    assert!(writer.buffer().is_empty(), "NoColor emits nothing");
}

/// The exact bytes each color tier emits for one non-palette color.
///
/// (98, 60, 130) is a purple that sits off both the 6x6x6 cube and the
/// gray ramp, so the 256-color index is a real nearest-match decision and
/// not an identity.
#[test]
fn color_tiers_emit_their_own_byte_encodings() {
    let color = Rgba::from_rgb_u8(98, 60, 130);
    let expected_256 = color.to_256_color();
    let expected_16 = color.to_16_color();

    let emit = |mode| {
        let mut writer = AnsiWriter::with_color_mode(Vec::new(), mode);
        writer.set_fg(color);
        writer.set_bg(color);
        writer.buffer().to_vec()
    };

    assert_eq!(
        emit(ColorMode::TrueColor),
        b"\x1b[38;2;98;60;130m\x1b[48;2;98;60;130m".to_vec()
    );
    assert_eq!(
        emit(ColorMode::Color256),
        format!("\x1b[38;5;{expected_256}m\x1b[48;5;{expected_256}m").into_bytes()
    );
    assert_eq!(
        emit(ColorMode::Color16),
        format!("\x1b[{}m\x1b[{}m", 30 + expected_16, 40 + expected_16).into_bytes(),
        "ANSI-16 uses SGR 30-37 / 40-47 for the non-bright half"
    );
    let no_color = emit(ColorMode::NoColor);
    assert!(no_color.is_empty(), "expected empty, got {no_color:?}");
}

/// Below truecolor a named color goes out as SGR 30-37/90-97, so the
/// user's terminal theme decides how it looks (upstream #852) instead of
/// our fixed RGB approximation.
#[test]
fn named_colors_use_the_themeable_sgr_below_truecolor() {
    let bright_black = Rgba::from_16_color(8);

    // Rgba::RED is (255, 0, 0), palette index 9 — bright red, SGR 91.
    // Index 1 is the darker maroon.
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::Color256);
    writer.set_fg(Rgba::RED);
    writer.set_bg(Rgba::from_16_color(1));
    assert_eq!(
        String::from_utf8_lossy(writer.buffer()),
        "\x1b[91m\x1b[41m",
        "256-color mode keeps exact palette matches themeable"
    );

    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::Color16);
    writer.set_fg(bright_black);
    assert_eq!(String::from_utf8_lossy(writer.buffer()), "\x1b[90m");

    // Truecolor terminals render the exact color, so no substitution.
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::TrueColor);
    writer.set_fg(Rgba::RED);
    assert_eq!(
        String::from_utf8_lossy(writer.buffer()),
        "\x1b[38;2;255;0;0m"
    );
}

// ============================================
// Flush and Buffer Tests
// ============================================

#[test]
fn test_flush_transfers_to_writer() -> std::io::Result<()> {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_str("Hello");
    assert_eq!(writer.buffer(), b"Hello");

    writer.flush()?;
    assert_eq!(writer.buffer(), b"", "Buffer cleared after flush");

    let inner = writer.into_inner();
    assert_eq!(&inner[..], b"Hello", "Data transferred to writer");
    Ok(())
}

#[test]
fn test_clear_buffer_without_flush() -> std::io::Result<()> {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_str("Test data");
    assert_eq!(writer.buffer(), b"Test data");
    writer.clear_buffer();

    assert_eq!(writer.buffer(), b"", "Buffer cleared");

    writer.flush()?;
    let cleared_inner = writer.into_inner();
    assert_eq!(
        cleared_inner.as_slice(),
        b"",
        "Nothing written since buffer was cleared"
    );

    // Differential control: flushing without clearing transfers the buffered bytes.
    let mut control = AnsiWriter::new(Vec::new());
    control.write_str("Test data");
    control.flush()?;
    let control_inner = control.into_inner();
    assert_eq!(control_inner.as_slice(), b"Test data");
    assert_ne!(cleared_inner, control_inner);
    Ok(())
}

// ============================================
// Write Raw Tests
// ============================================

#[test]
fn test_write_raw() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_raw(b"\x1b[2J");
    assert_eq!(writer.buffer(), b"\x1b[2J");
}

#[test]
fn test_write_str() {
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_str("Hello, World!");
    assert_eq!(writer.buffer(), b"Hello, World!");
}

// ============================================
// Edge Case Tests
// ============================================

#[test]
fn test_digits_function() {
    assert_eq!(digits(0), 1);
    assert_eq!(digits(9), 1);
    assert_eq!(digits(10), 2);
    assert_eq!(digits(99), 2);
    assert_eq!(digits(100), 3);
    assert_eq!(digits(999), 3);
    assert_eq!(digits(1000), 4);
    assert_eq!(digits(u32::MAX), 10);
}

#[test]
fn test_empty_cell_output() {
    let mut writer = AnsiWriter::new(Vec::new());
    let cell = Cell::clear(Rgba::BLACK);
    writer.write_cell(&cell);

    // Empty cell sets fg (white) and bg (black) then emits a single space.
    let first_output = String::from_utf8_lossy(writer.buffer()).into_owned();
    assert_eq!(
        first_output, "\x1b[38;2;255;255;255m\x1b[48;2;0;0;0m ",
        "Empty cell should emit truecolor fg/bg and render as a trailing space"
    );

    // A second identical empty cell reuses cached colors and appends only one space.
    writer.write_cell(&cell);
    let second_output = String::from_utf8_lossy(writer.buffer()).into_owned();
    assert_eq!(
        second_output, "\x1b[38;2;255;255;255m\x1b[48;2;0;0;0m  ",
        "Repeated empty cell should reuse color state and append one space"
    );
    assert_ne!(first_output, second_output);
}

#[test]
fn test_cell_with_all_attributes() {
    let mut writer = AnsiWriter::new(Vec::new());

    let mut attrs = TextAttributes::empty();
    attrs |= TextAttributes::BOLD;
    attrs |= TextAttributes::ITALIC;
    attrs |= TextAttributes::UNDERLINE;
    attrs |= TextAttributes::STRIKETHROUGH;

    let cell = Cell {
        content: crate::cell::CellContent::Char('X'),
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: attrs,
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    writer.write_cell(&cell);

    let output = String::from_utf8_lossy(writer.buffer());
    assert!(output.contains('X'), "Character rendered");
    // Should have attribute codes
    assert!(output.contains('1'), "Bold");
    assert!(output.contains('3'), "Italic");
    assert!(output.contains('4'), "Underline");
    assert!(output.contains('9'), "Strikethrough");
}

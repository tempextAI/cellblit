//! Optional conversion from `anstyle::Style` and `anstyle::Color` into `cellblit::Style`.

use crate::color::Rgba;
use crate::style::{Style, TextAttributes};

fn ansi16_rgba(index: u8) -> Rgba {
    match index {
        0 => Rgba::from_rgb_u8(0x00, 0x00, 0x00),
        1 => Rgba::from_rgb_u8(0xCD, 0x31, 0x31),
        2 => Rgba::from_rgb_u8(0x0D, 0xBC, 0x79),
        3 => Rgba::from_rgb_u8(0xE5, 0xE5, 0x10),
        4 => Rgba::from_rgb_u8(0x24, 0x72, 0xC8),
        5 => Rgba::from_rgb_u8(0xBC, 0x3F, 0xBC),
        6 => Rgba::from_rgb_u8(0x11, 0xA8, 0xCD),
        7 => Rgba::from_rgb_u8(0xE5, 0xE5, 0xE5),
        8 => Rgba::from_rgb_u8(0x66, 0x66, 0x66),
        9 => Rgba::from_rgb_u8(0xF1, 0x4C, 0x4C),
        10 => Rgba::from_rgb_u8(0x23, 0xD1, 0x8B),
        11 => Rgba::from_rgb_u8(0xF5, 0xF5, 0x43),
        12 => Rgba::from_rgb_u8(0x3B, 0x8E, 0xEA),
        13 => Rgba::from_rgb_u8(0xD6, 0x70, 0xD6),
        14 => Rgba::from_rgb_u8(0x29, 0xB8, 0xDB),
        _ => Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF),
    }
}

fn ansi256_rgba(index: u8) -> Rgba {
    if index < 16 {
        return ansi16_rgba(index);
    }
    if index >= 232 {
        let gray = 8_u8.saturating_add((index - 232).saturating_mul(10));
        return Rgba::from_rgb_u8(gray, gray, gray);
    }
    let offset = index - 16;
    let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
    let r = level(offset / 36);
    let g = level((offset % 36) / 6);
    let b = level(offset % 6);
    Rgba::from_rgb_u8(r, g, b)
}

/// Convert an `anstyle::Color` into an [`Rgba`] color.
#[must_use]
pub fn color_from_anstyle(color: anstyle::Color) -> Rgba {
    match color {
        anstyle::Color::Ansi(ansi) => ansi16_rgba(match ansi {
            anstyle::AnsiColor::Black => 0,
            anstyle::AnsiColor::Red => 1,
            anstyle::AnsiColor::Green => 2,
            anstyle::AnsiColor::Yellow => 3,
            anstyle::AnsiColor::Blue => 4,
            anstyle::AnsiColor::Magenta => 5,
            anstyle::AnsiColor::Cyan => 6,
            anstyle::AnsiColor::White => 7,
            anstyle::AnsiColor::BrightBlack => 8,
            anstyle::AnsiColor::BrightRed => 9,
            anstyle::AnsiColor::BrightGreen => 10,
            anstyle::AnsiColor::BrightYellow => 11,
            anstyle::AnsiColor::BrightBlue => 12,
            anstyle::AnsiColor::BrightMagenta => 13,
            anstyle::AnsiColor::BrightCyan => 14,
            anstyle::AnsiColor::BrightWhite => 15,
        }),
        anstyle::Color::Ansi256(c) => ansi256_rgba(c.0),
        anstyle::Color::Rgb(rgb) => Rgba::from_rgb_u8(rgb.0, rgb.1, rgb.2),
    }
}

/// Convert an `anstyle::Style` into a [`Style`].
#[must_use]
pub fn style_from_anstyle(style: anstyle::Style) -> Style {
    let effects = style.get_effects();
    let mut attributes = TextAttributes::empty();
    if effects.contains(anstyle::Effects::BOLD) {
        attributes |= TextAttributes::BOLD;
    }
    if effects.contains(anstyle::Effects::DIMMED) {
        attributes |= TextAttributes::DIM;
    }
    if effects.contains(anstyle::Effects::ITALIC) {
        attributes |= TextAttributes::ITALIC;
    }
    if effects.contains(anstyle::Effects::UNDERLINE)
        || effects.contains(anstyle::Effects::DOUBLE_UNDERLINE)
        || effects.contains(anstyle::Effects::CURLY_UNDERLINE)
        || effects.contains(anstyle::Effects::DOTTED_UNDERLINE)
        || effects.contains(anstyle::Effects::DASHED_UNDERLINE)
    {
        attributes |= TextAttributes::UNDERLINE;
    }
    if effects.contains(anstyle::Effects::BLINK) {
        attributes |= TextAttributes::BLINK;
    }
    if effects.contains(anstyle::Effects::INVERT) {
        attributes |= TextAttributes::INVERSE;
    }
    if effects.contains(anstyle::Effects::HIDDEN) {
        attributes |= TextAttributes::HIDDEN;
    }
    if effects.contains(anstyle::Effects::STRIKETHROUGH) {
        attributes |= TextAttributes::STRIKETHROUGH;
    }

    Style {
        fg: style.get_fg_color().map(color_from_anstyle),
        bg: style.get_bg_color().map(color_from_anstyle),
        attributes,
    }
}

impl From<anstyle::Style> for Style {
    fn from(value: anstyle::Style) -> Self {
        style_from_anstyle(value)
    }
}

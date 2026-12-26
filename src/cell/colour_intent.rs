//! Per-cell terminal colour intent, separate from the resolved RGBA fallback.

use crate::color::{ColorIntent, ThemedColor};

/// One of the terminal's 16 named palette colours.
///
/// The enum restricts named colours to indices 0 through 15.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Ansi16Color {
    /// Palette index 0.
    Black = 0,
    /// Palette index 1.
    Red = 1,
    /// Palette index 2.
    Green = 2,
    /// Palette index 3.
    Yellow = 3,
    /// Palette index 4.
    Blue = 4,
    /// Palette index 5.
    Magenta = 5,
    /// Palette index 6.
    Cyan = 6,
    /// Palette index 7.
    White = 7,
    /// Palette index 8.
    BrightBlack = 8,
    /// Palette index 9.
    BrightRed = 9,
    /// Palette index 10.
    BrightGreen = 10,
    /// Palette index 11.
    BrightYellow = 11,
    /// Palette index 12.
    BrightBlue = 12,
    /// Palette index 13.
    BrightMagenta = 13,
    /// Palette index 14.
    BrightCyan = 14,
    /// Palette index 15.
    BrightWhite = 15,
}

impl Ansi16Color {
    /// The terminal palette index, always in 0 through 15.
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }
}

/// How a cell's foreground or background addresses a terminal colour.
///
/// The cell's RGBA field remains the fallback for compositing and colour
/// conversion. This enum does not extend the public theme [`ColorIntent`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CellColorIntent {
    /// Use the resolved RGBA colour and the writer's colour mode.
    #[default]
    Rgba,
    /// Use a named ANSI16 colour, independent of its RGBA fallback.
    Named(Ansi16Color),
    /// Use an explicit terminal palette index.
    Indexed(u8),
    /// Use the terminal's default foreground or background.
    Default,
}

impl From<ThemedColor> for CellColorIntent {
    fn from(color: ThemedColor) -> Self {
        match color.intent() {
            None => Self::Rgba,
            Some(ColorIntent::Indexed(index)) => Self::Indexed(index),
            Some(ColorIntent::Default) => Self::Default,
        }
    }
}

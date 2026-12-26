use super::{DiffMark, Rgba};
impl DiffMark {
    /// The one-column gutter glyph for this mark.
    #[must_use]
    pub const fn glyph(self) -> char {
        match self {
            Self::Added => '+',
            Self::Removed => '-',
            Self::Modified => '~',
        }
    }

    /// Foreground color for the gutter glyph.
    #[must_use]
    pub fn color(self) -> Rgba {
        match self {
            Self::Added => Rgba::from_rgb_u8(0x22, 0xC5, 0x5E),
            Self::Removed => Rgba::from_rgb_u8(0xEF, 0x44, 0x44),
            Self::Modified => Rgba::from_rgb_u8(0xF5, 0x9E, 0x0B),
        }
    }

    /// Background tint applied across the marked line.
    #[must_use]
    pub fn line_bg(self) -> Rgba {
        match self {
            Self::Added => Rgba::from_rgb_u8(0x1A, 0x4D, 0x1A),
            Self::Removed => Rgba::from_rgb_u8(0x4D, 0x1A, 0x1A),
            Self::Modified => Rgba::from_rgb_u8(0x4D, 0x3A, 0x1A),
        }
    }
}

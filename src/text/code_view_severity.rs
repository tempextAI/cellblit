use super::{Rgba, Severity};
impl Severity {
    /// The one-column gutter glyph for this severity.
    #[must_use]
    pub const fn glyph(self) -> char {
        match self {
            Self::Error => 'x',
            Self::Warning => '!',
            Self::Hint => '*',
        }
    }

    /// Color used for both the gutter glyph and the content underline.
    #[must_use]
    pub fn color(self) -> Rgba {
        match self {
            Self::Error => Rgba::from_rgb_u8(0xEF, 0x44, 0x44),
            Self::Warning => Rgba::from_rgb_u8(0xF5, 0x9E, 0x0B),
            Self::Hint => Rgba::from_rgb_u8(0x3B, 0x82, 0xF6),
        }
    }
}

use super::{RgbTriplet, Rgba};
use std::fmt;

/// Upstream OpenTUI's `RangeError` from `normalizeIndexedColorIndex`: an
/// indexed color outside `0..=255`.
///
/// The message matches upstream's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct IndexedColorRangeError {
    /// The rejected index.
    pub index: i64,
}

impl fmt::Display for IndexedColorRangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let index = self.index;
        write!(
            f,
            "Indexed color must be an integer in the range 0..255, got {index}"
        )
    }
}

impl std::error::Error for IndexedColorRangeError {}

/// Upstream OpenTUI's `normalizeIndexedColorIndex`: `index` as a palette index.
///
/// Upstream also rejects a fractional, NaN, or infinite JavaScript number. An
/// `i64` cannot hold these, so the range is the only check.
///
/// # Errors
///
/// Returns [`IndexedColorRangeError`] when `index` is below 0 or above 255.
pub fn normalize_indexed_color_index(index: i64) -> Result<u8, IndexedColorRangeError> {
    u8::try_from(index).map_err(|_| IndexedColorRangeError { index })
}

/// Upstream OpenTUI's `ansi256IndexToRgb`: the standard 256-color palette
/// value of `index` as an 8-bit triple.
///
/// Indices 0 to 15 are the ANSI colors, 16 to 231 are the 6x6x6 cube, and 232
/// to 255 are the gray ramp. The values are the ones
/// [`Rgba::from_256_color`] gives.
///
/// # Errors
///
/// Returns [`IndexedColorRangeError`] when `index` is below 0 or above 255.
pub fn ansi256_index_to_rgb(index: i64) -> Result<RgbTriplet, IndexedColorRangeError> {
    normalize_indexed_color_index(index).map(|index| Rgba::from_256_color(index).to_rgb_u8())
}

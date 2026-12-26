//! QR code generation and terminal rendering.
//!
//! Generates QR codes from text input and renders them as terminal cells
//! using Unicode block characters for high-density output.

use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::Style;
use std::fmt;

/// Why a QR code could not be built from the caller's data.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenderError {
    /// The data does not fit in any QR code version.
    ///
    /// A QR code holds a few kilobytes at most, so a long URL or a block of
    /// user-supplied text can exceed it.
    DataTooLong {
        /// Length of the rejected data, in bytes.
        len: usize,
    },
    /// The QR encoder rejected the data for some other reason.
    Unencodable {
        /// What the encoder reported.
        reason: &'static str,
    },
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DataTooLong { len } => {
                write!(f, "{len} bytes of data do not fit in a QR code")
            }
            Self::Unencodable { reason } => write!(f, "data cannot be encoded: {reason}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Build a QR code, reporting failure instead of panicking.
///
/// `QrCode::new` fails on data the caller supplies, so it must not be
/// unwrapped: under the release profile (`panic = "abort"`) that would abort
/// the process with the terminal still in raw mode.
fn encode(data: &str) -> Result<qrcode::QrCode, RenderError> {
    qrcode::QrCode::new(data.as_bytes()).map_err(|error| match error {
        qrcode::types::QrError::DataTooLong => RenderError::DataTooLong { len: data.len() },
        qrcode::types::QrError::InvalidVersion => RenderError::Unencodable {
            reason: "invalid version",
        },
        qrcode::types::QrError::UnsupportedCharacterSet => RenderError::Unencodable {
            reason: "unsupported character set",
        },
        qrcode::types::QrError::InvalidEciDesignator => RenderError::Unencodable {
            reason: "invalid ECI designator",
        },
        qrcode::types::QrError::InvalidCharacter => RenderError::Unencodable {
            reason: "invalid character",
        },
    })
}

/// Width of the light border kept around every rendered code, in modules.
///
/// ISO/IEC 18004 asks for a quiet zone four modules wide on all four sides of
/// a QR code, free of other marks, so that a scanner does not take what is
/// drawn next to the code (text, a border, a dark terminal background) as part
/// of the symbol. Upstream opentui's `QRCodeRenderable` uses the same minimum.
const QUIET_ZONE: u32 = 4;

/// The encoded code plus a quiet zone of [`QUIET_ZONE`] light modules on every
/// side, addressed by module coordinates that include the quiet zone.
struct PaddedCode {
    code: qrcode::QrCode,
    /// Modules across the code itself, without the quiet zone.
    size: u32,
}

impl PaddedCode {
    fn new(data: &str) -> Result<Self, RenderError> {
        let code = encode(data)?;
        // A QR code is at most 177 modules across, so this cannot truncate.
        let size = code.width() as u32;
        Ok(Self { code, size })
    }

    /// Modules across the code including the quiet zone on both sides.
    fn span(&self) -> u32 {
        self.size + 2 * QUIET_ZONE
    }

    /// Whether module `(x, y)` is dark. The quiet zone, and any coordinate
    /// past the far edge, reads as light.
    fn is_dark(&self, x: u32, y: u32) -> bool {
        match (x.checked_sub(QUIET_ZONE), y.checked_sub(QUIET_ZONE)) {
            (Some(mx), Some(my)) if mx < self.size && my < self.size => {
                self.code[(mx as usize, my as usize)] == qrcode::Color::Dark
            }
            _ => false,
        }
    }
}

/// Renders a QR code into terminal cells using half-block characters.
///
/// Uses Unicode UPPER HALF BLOCK (▀) and LOWER HALF BLOCK (▄) to achieve
/// 2 rows per character, enabling compact QR code display.
///
/// Each cell holds one module column and two module rows. A cell whose upper
/// and lower modules are both light keeps the `light` background, a cell whose
/// modules are both dark gets the `dark` background, and a cell with one dark
/// module draws ▀ (upper dark) or ▄ (lower dark) in `dark` on `light`.
///
/// The code has a quiet zone of four light modules on every side. A QR code
/// `n` modules across (`n` is always odd) gives `n + 8` columns and
/// `(n + 9) / 2` rows: the module rows, quiet zone included, are an odd
/// count, so the lower half of the last row is one more light module and the
/// bottom quiet zone is five modules deep.
///
/// Returns a vector of cells (row-major) and the dimensions (columns, rows).
///
/// # Errors
///
/// Returns [`RenderError::DataTooLong`] when `data` exceeds the capacity of a
/// QR code, which is a few kilobytes.
pub fn render_qrcode(
    data: &str,
    dark: Rgba,
    light: Rgba,
) -> Result<(Vec<Cell>, u32, u32), RenderError> {
    let code = PaddedCode::new(data)?;
    let total_width = code.span();
    // Half-block rendering: two module rows per cell row.
    let total_height = code.span().div_ceil(2);
    let mut cells = vec![Cell::clear(light); (total_width * total_height) as usize];

    for row in 0..total_height {
        for x in 0..total_width {
            // Cell row `row` shows module row 2*row in its upper half and
            // module row 2*row + 1 in its lower half.
            let upper = code.is_dark(x, row * 2);
            let lower = code.is_dark(x, row * 2 + 1);
            let cell = match (upper, lower) {
                (false, false) => continue,
                (true, true) => Cell::new(' ', Style::bg(dark)),
                (true, false) => Cell::new('\u{2580}', Style::fg(dark).with_bg(light)),
                (false, true) => Cell::new('\u{2584}', Style::fg(dark).with_bg(light)),
            };
            cells[(row * total_width + x) as usize] = cell;
        }
    }

    Ok((cells, total_width, total_height))
}

/// Renders a QR code using quarter-block characters for 4x density.
///
/// Uses Unicode quadrant block characters (▖▗▘▙▚▛▜▝▞▟) to pack
/// 4 QR modules (2×2) into each terminal cell. Achieves 4x density
/// over full-block mode and 2x over half-block mode. Smallest output
/// but requires good terminal font rendering.
///
/// Quadrant mapping (2×2 modules → one cell):
///   ┌───┬───┐
///   │ 0 │ 1 │  ← top row modules
///   ├───┼───┤
///   │ 2 │ 3 │  ← bottom row modules
///   └───┴───┘
///
/// The code has a quiet zone of four light modules on every side. A QR code
/// `n` modules across (`n` is always odd) gives a square `(n + 9) / 2` cells
/// on a side: the modules across, quiet zone included, are an odd count, so
/// the last cell column and row each carry one more light module and the
/// right and bottom quiet zones are five modules deep.
///
/// # Errors
///
/// Returns [`RenderError::DataTooLong`] when `data` exceeds the capacity of a
/// QR code, which is a few kilobytes.
pub fn render_qrcode_quarterblock(
    data: &str,
    dark: Rgba,
    light: Rgba,
) -> Result<(Vec<Cell>, u32, u32), RenderError> {
    let code = PaddedCode::new(data)?;

    // Quarter-block packs 2×2 modules per cell
    let total_width = code.span().div_ceil(2);
    let total_height = total_width;
    let mut cells = vec![Cell::clear(light); (total_width * total_height) as usize];

    // Only cells that cover at least one module of the code itself get a
    // glyph; cells wholly inside the quiet zone keep the cleared background.
    let first = QUIET_ZONE / 2;
    let end = (QUIET_ZONE + code.size).div_ceil(2);

    for cy in first..end {
        for cx in first..end {
            // Read the 2×2 block of modules this cell covers.
            let (mx, my) = (cx * 2, cy * 2);
            let m0 = code.is_dark(mx, my);
            let m1 = code.is_dark(mx + 1, my);
            let m2 = code.is_dark(mx, my + 1);
            let m3 = code.is_dark(mx + 1, my + 1);

            // Map 4 bits (m3 m2 m1 m0) to Unicode quadrant block
            let quadrant = (m0 as u8) | ((m1 as u8) << 1) | ((m2 as u8) << 2) | ((m3 as u8) << 3);

            let ch = match quadrant {
                // 0b0000 all light → ' '
                0b0001 => '\u{2598}', // ▘ quadrant upper left
                0b0010 => '\u{259D}', // ▝ quadrant upper right
                0b0011 => '\u{2580}', // ▀ upper half block
                0b0100 => '\u{2596}', // ▖ quadrant lower left
                0b0101 => '\u{258C}', // ▌ left half block
                0b0110 => '\u{259E}', // ▞ quadrant upper right + lower left
                0b0111 => '\u{259B}', // ▛ quadrant upper left + upper right + lower left
                0b1000 => '\u{2597}', // ▗ quadrant lower right
                0b1001 => '\u{259A}', // ▚ quadrant upper left + lower right
                0b1010 => '\u{2590}', // ▐ right half block
                0b1011 => '\u{259C}', // ▜ quadrant upper left + upper right + lower right
                0b1100 => '\u{2584}', // ▄ lower half block
                0b1101 => '\u{2599}', // ▙ quadrant upper left + lower left + lower right
                0b1110 => '\u{259F}', // ▟ quadrant upper right + lower left + lower right
                0b1111 => '\u{2588}', // █ full block
                _ => ' ',
            };

            let idx = (cy * total_width + cx) as usize;
            // The quadrants the glyph leaves unpainted are light modules, so
            // they need the light background rather than the terminal's own.
            cells[idx] = Cell::new(ch, Style::fg(dark).with_bg(light));
        }
    }

    Ok((cells, total_width, total_height))
}

/// Renders a QR code using full-block characters (█) for maximum density.
///
/// Each QR module maps to a single terminal cell. Larger but sharper.
///
/// The code has a quiet zone of four light modules on every side, so a QR
/// code `n` modules across gives a square `n + 8` cells on a side.
///
/// # Errors
///
/// Returns [`RenderError::DataTooLong`] when `data` exceeds the capacity of a
/// QR code, which is a few kilobytes.
pub fn render_qrcode_fullblock(
    data: &str,
    dark: Rgba,
    light: Rgba,
) -> Result<(Vec<Cell>, u32, u32), RenderError> {
    let code = PaddedCode::new(data)?;

    let total_width = code.span();
    let total_height = code.span();
    let mut cells = vec![Cell::clear(light); (total_width * total_height) as usize];

    for y in 0..total_height {
        for x in 0..total_width {
            if code.is_dark(x, y) {
                cells[(y * total_width + x) as usize] = Cell::new('\u{2588}', Style::fg(dark));
            }
        }
    }

    Ok((cells, total_width, total_height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qrcode_generates_non_empty() -> Result<(), RenderError> {
        let (cells, w, h) = render_qrcode("hello", Rgba::BLACK, Rgba::WHITE)?;
        assert_eq!(w, 29);
        assert_eq!(h, 15);
        assert_eq!(cells.len(), (w * h) as usize);
        assert_eq!(cells[0].bg, Rgba::WHITE);
        assert!(
            cells
                .iter()
                .any(|cell| cell.bg == Rgba::BLACK || cell.fg == Rgba::BLACK),
            "encoded QR code must draw dark modules"
        );
        Ok(())
    }

    #[test]
    fn test_qrcode_fullblock_generates() -> Result<(), RenderError> {
        let (cells, w, h) = render_qrcode_fullblock("genesis", Rgba::BLACK, Rgba::WHITE)?;
        assert_eq!(w, h);
        assert_eq!(w, 29);
        assert_eq!(cells.len(), (w * h) as usize);
        assert_eq!(cells[0].bg, Rgba::WHITE);
        assert!(
            cells
                .iter()
                .any(|cell| cell.content.as_char() == Some('\u{2588}') && cell.fg == Rgba::BLACK),
            "fullblock QR code must draw dark full-block cells"
        );
        Ok(())
    }

    #[test]
    fn test_qrcode_different_data_different_output() -> Result<(), RenderError> {
        let (cells1, w1, h1) = render_qrcode("hello", Rgba::BLACK, Rgba::WHITE)?;
        let (cells2, w2, h2) = render_qrcode("world", Rgba::BLACK, Rgba::WHITE)?;
        let (cells1_again, _, _) = render_qrcode("hello", Rgba::BLACK, Rgba::WHITE)?;
        assert_eq!((w1, h1), (w2, h2));
        assert_eq!(cells1.len(), (w1 * h1) as usize);
        assert_eq!(cells1, cells1_again);
        assert_ne!(cells1, cells2);
        Ok(())
    }

    #[test]
    fn test_oversized_data_is_reported_not_a_panic() {
        // A QR code holds a few kilobytes, so a long URL or a block of
        // user-supplied text exceeds it. These functions take caller data, and
        // the release profile aborts on panic, so an over-capacity input has
        // to come back as an error with the terminal still usable — every
        // entry point, since a caller reaches the encoder through any of them.
        let too_long = "x".repeat(8192);

        assert_eq!(
            render_qrcode(&too_long, Rgba::BLACK, Rgba::WHITE),
            Err(RenderError::DataTooLong { len: 8192 })
        );
        assert_eq!(
            render_qrcode_fullblock(&too_long, Rgba::BLACK, Rgba::WHITE),
            Err(RenderError::DataTooLong { len: 8192 })
        );
        assert_eq!(
            render_qrcode_quarterblock(&too_long, Rgba::BLACK, Rgba::WHITE),
            Err(RenderError::DataTooLong { len: 8192 })
        );
    }

    #[test]
    fn encode_and_padded_code_reject_oversized_data() {
        let too_long = "x".repeat(8192);
        assert!(matches!(
            encode(&too_long),
            Err(RenderError::DataTooLong { len: 8192 })
        ));
        assert_eq!(
            PaddedCode::new(&too_long).map(|_| ()),
            Err(RenderError::DataTooLong { len: 8192 })
        );
    }

    #[test]
    fn test_qrcode_quarterblock_generates() -> Result<(), RenderError> {
        let (cells, w, h) = render_qrcode_quarterblock("genesis", Rgba::BLACK, Rgba::WHITE)?;
        let (_, fw, fh) = render_qrcode_fullblock("genesis", Rgba::BLACK, Rgba::WHITE)?;
        assert_eq!(w, h);
        assert_eq!(w, fw.div_ceil(2));
        assert_eq!(h, fh.div_ceil(2));
        assert_eq!(cells.len(), (w * h) as usize);
        assert_eq!(cells[0].bg, Rgba::WHITE);
        assert!(
            w < fw,
            "quarter-block width {w} should be less than full-block {fw}"
        );
        assert!(
            h < fh,
            "quarter-block height {h} should be less than full-block {fh}"
        );
        Ok(())
    }
}

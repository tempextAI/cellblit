//! Terminal colour record, palette normalization, and palette signature.
//!
//! Upstream parity: `lib/terminal-palette.ts` at the stable pin `da5507e1`.
//! The file is unchanged at the reviewed head `32d67005`. This module carries
//! the synchronous part of that file:
//!
//! - [`TerminalColors`] is upstream `TerminalColors` (`:24-35`).
//! - [`NormalizedTerminalPalette`] is upstream `NormalizedTerminalPalette`
//!   (`:48-52`).
//! - [`normalize_terminal_palette`] is upstream `normalizeTerminalPalette`
//!   (`:415-430`).
//! - [`build_terminal_palette_signature`] is upstream
//!   `buildTerminalPaletteSignature` (`:432-441`).
//!
//! The upstream detector (`TerminalPalette`, `createTerminalPalette`, and their
//! option and callback types) reads stdin with a timeout. That conflicts with
//! the rule that the application owns its input stream. The detector is
//! therefore a written exception that belongs to the TypeScript compatibility layer
//!. The Rust path is driven by the caller:
//!
//! 1. [`Terminal::request_palette`](super::Terminal::request_palette) writes
//!    the OSC 10 and OSC 11 queries, and the OSC 4 and OSC 12 queries once
//!    the terminal has reported a default color (upstream PR #2262).
//! 2. The application passes its input reads through
//!    [`Terminal::scan_capability_input`](super::Terminal::scan_capability_input).
//! 3. [`TerminalColors::apply_response`] adds each typed reply to the record.

use super::TerminalResponse;
use crate::color::{self, Rgba};

/// Number of entries in a normalized palette: the full 256-colour index space.
const NORMALIZED_PALETTE_SIZE: usize = 256;

/// Default foreground when the terminal reported none.
///
/// Upstream: `DEFAULT_FOREGROUND_RGB` (`lib/RGBA.ts:5`), opaque white.
const DEFAULT_FOREGROUND_FALLBACK: Rgba = Rgba::from_rgb_u8(255, 255, 255);

/// Default background when the terminal reported none.
///
/// Upstream: `DEFAULT_BACKGROUND_RGB` (`lib/RGBA.ts:6`), opaque black.
const DEFAULT_BACKGROUND_FALLBACK: Rgba = Rgba::from_rgb_u8(0, 0, 0);

/// The colours a terminal reports: its indexed palette and nine special
/// colours.
///
/// Upstream: `TerminalColors` (`lib/terminal-palette.ts:24-35`). The Rust form
/// differs in these ways:
///
/// - Each upstream `Hex` value (`"#rrggbb"` or `null`) is an `Option<Rgba>`.
///   [`rgb_to_hex`](crate::color::rgb_to_hex) gives the string form.
/// - The struct is `#[non_exhaustive]`. Start from
///   [`with_palette_size`](Self::with_palette_size) or [`Default`] and assign
///   the public fields.
///
/// [`color::TerminalColors`] is the older renderer-side record. It holds three
/// of these fields. The `From` conversions move between the two records.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TerminalColors {
    /// Indexed palette entries, lowest index first. `None` means that the
    /// terminal did not report the entry.
    pub palette: Vec<Option<Rgba>>,
    /// Default foreground (OSC 10).
    pub default_foreground: Option<Rgba>,
    /// Default background (OSC 11).
    pub default_background: Option<Rgba>,
    /// Text cursor colour (OSC 12).
    pub cursor_color: Option<Rgba>,
    /// Mouse pointer foreground (OSC 13).
    pub mouse_foreground: Option<Rgba>,
    /// Mouse pointer background (OSC 14).
    pub mouse_background: Option<Rgba>,
    /// Tektronix foreground (OSC 15).
    pub tek_foreground: Option<Rgba>,
    /// Tektronix background (OSC 16).
    pub tek_background: Option<Rgba>,
    /// Highlight background (OSC 17).
    pub highlight_background: Option<Rgba>,
    /// Highlight foreground (OSC 19).
    pub highlight_foreground: Option<Rgba>,
}

impl TerminalColors {
    /// A record with `size` unreported palette entries and no special colours.
    ///
    /// Upstream `detect` returns this record when the terminal answers no
    /// query. Pass the `size` that was given to
    /// [`Terminal::request_palette`](super::Terminal::request_palette).
    #[must_use]
    pub fn with_palette_size(size: u16) -> Self {
        Self {
            palette: vec![None; usize::from(size)],
            ..Self::default()
        }
    }

    /// Build a record of `size` palette entries from typed terminal replies.
    ///
    /// Each reply goes through [`apply_response`](Self::apply_response) in
    /// order.
    #[must_use]
    pub fn from_responses<'a, I>(size: u16, responses: I) -> Self
    where
        I: IntoIterator<Item = &'a TerminalResponse>,
    {
        let mut colors = Self::with_palette_size(size);
        for response in responses {
            colors.apply_response(response);
        }
        colors
    }

    /// Add one typed terminal reply to the record.
    ///
    /// Returns `true` when the reply set a field. A later reply for the same
    /// field replaces an earlier one, as upstream does.
    ///
    /// - [`TerminalResponse::PaletteColor`] sets the palette entry at its
    ///   index. An index outside the palette is ignored, as upstream ignores
    ///   replies for indices that it did not query.
    /// - [`TerminalResponse::Color`] sets the special colour that its OSC
    ///   number names: 10 through 17, and 19.
    /// - Other replies are ignored.
    ///
    /// [`Terminal::request_palette`](super::Terminal::request_palette) asks
    /// only for OSC 4, 10, 11, and 12. The upstream detector also sends OSC 13
    /// through 19, and that detector is the written exception. The five fields
    /// from OSC 13 through 19 therefore stay `None` unless the caller sets
    /// them.
    ///
    /// The scanner reports each channel scaled to 16 bits. This method rounds
    /// it to the nearest 8-bit value. The result equals upstream for channels
    /// of 1, 2, or 4 hex digits and for `#rrggbb` replies. For 15 of the 4096
    /// three-digit channel values, the result is one step lower than upstream,
    /// because the 16-bit form does not keep the digit count.
    pub fn apply_response(&mut self, response: &TerminalResponse) -> bool {
        let (slot, red, green, blue) = match *response {
            TerminalResponse::PaletteColor {
                index,
                red,
                green,
                blue,
            } => (self.palette.get_mut(usize::from(index)), red, green, blue),
            TerminalResponse::Color {
                index,
                red,
                green,
                blue,
            } => (self.special_color_mut(index), red, green, blue),
            _ => return false,
        };
        let Some(slot) = slot else {
            return false;
        };
        *slot = Some(Rgba::from_rgb_u8(
            channel_to_u8(red),
            channel_to_u8(green),
            channel_to_u8(blue),
        ));
        true
    }

    /// The special colour field that an OSC colour number names.
    const fn special_color_mut(&mut self, osc: u16) -> Option<&mut Option<Rgba>> {
        match osc {
            10 => Some(&mut self.default_foreground),
            11 => Some(&mut self.default_background),
            12 => Some(&mut self.cursor_color),
            13 => Some(&mut self.mouse_foreground),
            14 => Some(&mut self.mouse_background),
            15 => Some(&mut self.tek_foreground),
            16 => Some(&mut self.tek_background),
            17 => Some(&mut self.highlight_background),
            19 => Some(&mut self.highlight_foreground),
            _ => None,
        }
    }
}

impl From<&TerminalColors> for color::TerminalColors {
    /// Keep the palette and the default colours. The other six special
    /// colours have no field in the renderer-side record.
    fn from(colors: &TerminalColors) -> Self {
        Self {
            palette: colors.palette.clone(),
            default_background: colors.default_background,
            default_foreground: colors.default_foreground,
        }
    }
}

impl From<color::TerminalColors> for TerminalColors {
    /// Take the palette and the default colours. The other six special
    /// colours are `None`.
    fn from(colors: color::TerminalColors) -> Self {
        Self {
            palette: colors.palette,
            default_foreground: colors.default_foreground,
            default_background: colors.default_background,
            ..Self::default()
        }
    }
}

/// A complete palette: all 256 indexed colours and both default colours.
///
/// Upstream: `NormalizedTerminalPalette` (`lib/terminal-palette.ts:48-52`).
/// The Rust form holds the palette in a fixed array of 256 entries.
/// [`normalize_terminal_palette`] makes this value.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NormalizedTerminalPalette {
    /// Indexed colours 0 through 255.
    pub palette: [Rgba; NORMALIZED_PALETTE_SIZE],
    /// Default foreground.
    pub default_foreground: Rgba,
    /// Default background.
    pub default_background: Rgba,
}

/// Fill every unreported colour of `colors` with its standard value.
///
/// Upstream: `normalizeTerminalPalette` (`lib/terminal-palette.ts:415-430`).
///
/// - Palette entry `i` is the reported colour, or the standard 256-colour
///   value [`Rgba::from_256_color`] when the entry is absent.
/// - The default foreground falls back to opaque white.
/// - The default background falls back to opaque black.
/// - `None` gives the fallback value for every colour.
///
/// Upstream stores each colour as a hex string and parses it again here, so
/// every channel has 8 bits. This function rounds each reported colour to 8
/// bits per channel for the same result.
#[must_use]
pub fn normalize_terminal_palette(colors: Option<&TerminalColors>) -> NormalizedTerminalPalette {
    NormalizedTerminalPalette {
        palette: std::array::from_fn(|index| {
            colors
                .and_then(|colors| colors.palette.get(index).copied().flatten())
                .map_or_else(
                    // `from_fn` gives indices below 256, so the conversion
                    // never fails.
                    || Rgba::from_256_color(u8::try_from(index).unwrap_or(u8::MAX)),
                    quantize,
                )
        }),
        default_foreground: colors
            .and_then(|colors| colors.default_foreground)
            .map_or(DEFAULT_FOREGROUND_FALLBACK, quantize),
        default_background: colors
            .and_then(|colors| colors.default_background)
            .map_or(DEFAULT_BACKGROUND_FALLBACK, quantize),
    }
}

/// A string that identifies the normalized palette of `colors`.
///
/// Upstream: `buildTerminalPaletteSignature`
/// (`lib/terminal-palette.ts:432-441`). The string has the same bytes as
/// upstream. Each colour is `r,g,b,a` in decimal 8-bit values. The 256
/// palette colours are joined with `;`. Then `|`, the default foreground, `|`,
/// and the default background follow. Two records give the same signature
/// exactly when [`normalize_terminal_palette`] gives the same colours for
/// both. The six special colours from OSC 12 through 19 do not change it.
#[must_use]
pub fn build_terminal_palette_signature(colors: Option<&TerminalColors>) -> String {
    let normalized = normalize_terminal_palette(colors);
    // 258 colours, each at most "255,255,255,255" plus one separator.
    let mut signature = String::with_capacity((NORMALIZED_PALETTE_SIZE + 2) * 16);
    for (position, color) in normalized.palette.iter().enumerate() {
        if position > 0 {
            signature.push(';');
        }
        push_ints(&mut signature, *color);
    }
    signature.push('|');
    push_ints(&mut signature, normalized.default_foreground);
    signature.push('|');
    push_ints(&mut signature, normalized.default_background);
    signature
}

/// Append `color` as `r,g,b,a` in decimal 8-bit values (upstream `toInts`).
fn push_ints(out: &mut String, color: Rgba) {
    let (red, green, blue, alpha) = color.to_rgba_u8();
    push_decimal(out, red);
    out.push(',');
    push_decimal(out, green);
    out.push(',');
    push_decimal(out, blue);
    out.push(',');
    push_decimal(out, alpha);
}

/// Append `value` in decimal without leading zeros.
fn push_decimal(out: &mut String, value: u8) {
    if value >= 100 {
        out.push(char::from(b'0' + value / 100));
    }
    if value >= 10 {
        out.push(char::from(b'0' + value / 10 % 10));
    }
    out.push(char::from(b'0' + value % 10));
}

/// Round `color` to 8 bits per channel, as a hex string round trip does.
fn quantize(color: Rgba) -> Rgba {
    let (red, green, blue, alpha) = color.to_rgba_u8();
    Rgba::from_rgba_u8(red, green, blue, alpha)
}

/// Round a 16-bit reply channel to the nearest 8-bit value.
const fn channel_to_u8(value: u16) -> u8 {
    // The largest result is (65535 * 255 + 32767) / 65535 = 255, so the cast
    // never truncates. No exact tie occurs, because 65535 is odd.
    ((value as u32 * 255 + 0x7FFF) / 0xFFFF) as u8
}

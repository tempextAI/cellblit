//! ASCII-font measurement, drawing, selection, and a retained renderable.
//!
//! Port of upstream `lib/ascii.font.ts`, the `ASCIIFontSelectionHelper` of
//! `lib/selection.ts`, and `renderables/ASCIIFont.ts` (anomalyco/opentui
//! `da5507e1`). [`measure_text`], [`get_character_positions`],
//! [`coordinate_to_character_index`] and [`render_font_to_frame_buffer`]
//! follow the upstream functions step by step; [`AsciiFontSelectionHelper`]
//! and [`AsciiFontRenderable`] are in their own files.
//!
//! # Glyphs: a written exception
//!
//! Upstream draws with seven cfonts glyph tables (`lib/fonts/*.json`). cfonts
//! is licensed GPL-3.0-or-later, and project licensing policy keeps GPL-3 material
//! out of this crate, so none of those tables is carried here. In their place
//! is one original 5x7 bitmap font, the font of `examples/35_ascii_font.rs`
//! with nine more glyphs, drawn at two sizes:
//!
//! | Name | Font | Cells per glyph | Upstream rows |
//! | --- | --- | --- | --- |
//! | `tiny` | small: 2x2 pixels per quadrant-block cell | 3 x 4 | 2 |
//! | `block` | large: one `█` cell per pixel | 5 x 7 | 6 |
//! | `shade` | large | 5 x 7 | 8 |
//! | `slick` | large | 5 x 7 | 6 |
//! | `huge` | large | 5 x 7 | 11 |
//! | `grid` | large | 5 x 7 | 6 |
//! | `pallet` | large | 5 x 7 | 6 |
//!
//! Both sizes define the 57 characters that every upstream font defines: the
//! space, `! " # $ % & ' ( ) + , - . / : ; = ? @ _`, the digits, and the
//! capital letters. So the characters that fall back to the space width are
//! the same as upstream's. These differences follow from the substitute data:
//!
//! - Glyph shapes, widths, and heights differ. Every glyph, the space
//!   included, is 3 cells wide in the small font and 5 cells wide in the large
//!   font. Upstream glyph widths vary within each font.
//! - The letter spacing is 1 cell, as in all seven upstream fonts.
//! - The fonts have one color plane. Every drawn cell takes the first color,
//!   so a second color is never drawn. Upstream draws a second color in every
//!   font except `tiny`.
//! - A space, and the blank cells of a glyph, draw nothing. Upstream's
//!   `grid`, `pallet`, `shade`, and `slick` spaces draw filled cells in the
//!   second color.
//! - [`AsciiFontDefinition::name`] is `small` or `large`, where each upstream
//!   table carries its own name.
//! - Each upstream table also has `version`, `homepage`, `buffer`, and
//!   `letterspace` fields. [`AsciiFontDefinition`] does not carry them,
//!   because upstream's functions never read them.
//!
//! # Rust-form differences
//!
//! - Character indexes count `char`s (Unicode scalar values), where upstream
//!   counts UTF-16 code units. They differ only for a character outside the
//!   Basic Multilingual Plane, which is one index here and two upstream.
//! - Such a character never has a glyph. It advances by two space widths, as
//!   its two code units do upstream, so widths and positions are the same.
//! - Inside such a character, [`coordinate_to_character_index`] returns the
//!   nearer of its two boundaries. Upstream can return the index between its
//!   two code units.
//! - A letter is matched as upstream's `toUpperCase` matches it: through
//!   [`char::to_uppercase`], and only when that gives one character. So `ı`
//!   draws `I`, and `ß`, whose upper case is `SS`, has no glyph.
//! - Widths and positions are `u32` and saturate at `u32::MAX`. Coordinates
//!   are `i32`.
//! - Font names are [`AsciiFontName`] values, so the upstream "font not found"
//!   warning and its zero result cannot occur.
//! - The functions live in this module, not at the crate root. The types are
//!   re-exported from [`retained`](crate::retained).

mod glyphs;
mod renderable;
mod selection;

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::Style;

use glyphs::{Bitmap, GLYPHS, Plane};

pub use renderable::{AsciiFontOptions, AsciiFontRenderable};
pub use selection::AsciiFontSelectionHelper;

/// The colors [`render_font_to_frame_buffer`] draws with when none are
/// given: opaque white, as upstream.
const DEFAULT_COLORS: &[Rgba] = &[Rgba::WHITE];

/// Upstream `ASCIIFontName`: `"tiny" | "block" | "shade" | "slick" | "huge"
/// | "grid" | "pallet"`.
///
/// Each name selects an original font that stands in for the upstream table
/// of that name; see the [module documentation](self) for the mapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AsciiFontName {
    /// `tiny`, upstream's default font. Draws the small font.
    #[default]
    Tiny,
    /// `block`. Draws the large font.
    Block,
    /// `shade`. Draws the large font.
    Shade,
    /// `slick`. Draws the large font.
    Slick,
    /// `huge`. Draws the large font.
    Huge,
    /// `grid`. Draws the large font.
    Grid,
    /// `pallet`. Draws the large font.
    Pallet,
}

impl AsciiFontName {
    /// Every font name, in upstream's `fonts` order.
    pub const ALL: &'static [Self] = &[
        Self::Tiny,
        Self::Block,
        Self::Shade,
        Self::Slick,
        Self::Huge,
        Self::Grid,
        Self::Pallet,
    ];

    /// The upstream name, such as `"tiny"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tiny => "tiny",
            Self::Block => "block",
            Self::Shade => "shade",
            Self::Slick => "slick",
            Self::Huge => "huge",
            Self::Grid => "grid",
            Self::Pallet => "pallet",
        }
    }

    /// The font for an upstream name, or `None` for any other string. The
    /// match is exact, as upstream's object keys are.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|font| font.as_str() == name)
    }

    /// The font definition this name draws.
    #[must_use]
    pub fn definition(self) -> &'static AsciiFontDefinition {
        match self {
            Self::Tiny => &SMALL,
            Self::Block | Self::Shade | Self::Slick | Self::Huge | Self::Grid | Self::Pallet => {
                &LARGE
            }
        }
    }
}

impl fmt::Display for AsciiFontName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One font: the Rust counterpart of an entry of upstream's `fonts`.
///
/// Upstream entries are the cfonts JSON tables. These are original fonts; see
/// the [module documentation](self).
#[derive(Debug, PartialEq, Eq)]
pub struct AsciiFontDefinition {
    name: &'static str,
    plane: Plane,
    letterspace_size: u32,
    colors: u32,
    glyphs: &'static [(char, Bitmap)],
}

/// The small font, drawn for `tiny`.
static SMALL: AsciiFontDefinition = AsciiFontDefinition {
    name: "small",
    plane: Plane::Quadrant,
    letterspace_size: 1,
    colors: 1,
    glyphs: &GLYPHS,
};

/// The large font, drawn for every other name.
static LARGE: AsciiFontDefinition = AsciiFontDefinition {
    name: "large",
    plane: Plane::Pixel,
    letterspace_size: 1,
    colors: 1,
    glyphs: &GLYPHS,
};

/// Every font name with the definition it draws, in upstream's order.
static FONTS: [(AsciiFontName, &AsciiFontDefinition); 7] = [
    (AsciiFontName::Tiny, &SMALL),
    (AsciiFontName::Block, &LARGE),
    (AsciiFontName::Shade, &LARGE),
    (AsciiFontName::Slick, &LARGE),
    (AsciiFontName::Huge, &LARGE),
    (AsciiFontName::Grid, &LARGE),
    (AsciiFontName::Pallet, &LARGE),
];

impl AsciiFontDefinition {
    /// The font's own name: `small` or `large`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Rows in every glyph: upstream `lines`.
    #[must_use]
    pub const fn lines(&self) -> u32 {
        self.plane.rows()
    }

    /// Blank cells after each glyph but the last: upstream
    /// `letterspace_size`.
    #[must_use]
    pub const fn letterspace_size(&self) -> u32 {
        self.letterspace_size
    }

    /// Color planes in the font: upstream `colors`. 1 for both original
    /// fonts.
    #[must_use]
    pub const fn colors(&self) -> u32 {
        self.colors
    }

    /// Every character the font has a glyph for, in code point order: the
    /// keys of upstream `chars`.
    pub fn chars(&self) -> impl Iterator<Item = char> + 'static {
        self.glyphs.iter().map(|&(ch, _)| ch)
    }

    /// The rows of the glyph stored for exactly `ch`, top first, with a space
    /// for each blank cell: upstream `chars[ch]` without color tags. There is
    /// no case mapping here, so a lowercase letter returns `None`.
    #[must_use]
    pub fn glyph_lines(&self, ch: char) -> Option<Vec<String>> {
        let bitmap = glyphs::bitmap(self.glyphs, ch)?;
        let lines = (0..self.lines())
            .map(|row| {
                (0..self.glyph_width())
                    .map(|col| self.plane.cell(bitmap, col, row))
                    .collect::<String>()
            })
            .collect();
        Some(lines)
    }

    /// Cells across every glyph, the space included.
    const fn glyph_width(&self) -> u32 {
        self.plane.columns()
    }

    /// The advance of a character without a glyph: the space glyph's width,
    /// as upstream measures it.
    const fn space_width(&self) -> u32 {
        self.plane.columns()
    }
}

/// Every font name with the definition it draws: upstream `fonts`.
#[must_use]
pub fn fonts() -> &'static [(AsciiFontName, &'static AsciiFontDefinition)] {
    &FONTS
}

/// A width and height in cells: the `{ width, height }` that upstream's
/// measuring and drawing functions return.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AsciiFontSize {
    /// Width in cells.
    pub width: u32,
    /// Height in cells: the font's line count.
    pub height: u32,
}

/// The glyph `ch` draws in `definition`: upstream upper-cases the character
/// and looks the result up, so a character whose upper case is more than one
/// character has no glyph.
fn glyph_for(definition: &AsciiFontDefinition, ch: char) -> Option<Bitmap> {
    let mut upper = ch.to_uppercase();
    let first = upper.next()?;
    if upper.next().is_some() {
        return None;
    }
    glyphs::bitmap(definition.glyphs, first)
}

/// UTF-16 code units in `ch`: upstream steps through these.
fn utf16_units(ch: char) -> u64 {
    u64::try_from(ch.len_utf16()).unwrap_or(2)
}

/// Saturate a cell count at `u32::MAX`.
fn cells(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Upstream `measureText`: the width and height of `text` drawn in `font`.
///
/// Each character with a glyph adds the glyph width, and letter spacing
/// unless it is the last character. A character without a glyph adds the
/// space width and no letter spacing.
#[must_use]
pub fn measure_text(text: &str, font: AsciiFontName) -> AsciiFontSize {
    let definition = font.definition();
    let mut chars = text.chars().peekable();
    let mut width = 0u64;
    while let Some(ch) = chars.next() {
        if glyph_for(definition, ch).is_none() {
            width += utf16_units(ch) * u64::from(definition.space_width());
            continue;
        }
        width += u64::from(definition.glyph_width());
        if chars.peek().is_some() {
            width += u64::from(definition.letterspace_size());
        }
    }
    AsciiFontSize {
        width: cells(width),
        height: definition.lines(),
    }
}

/// Upstream `getCharacterPositions`: the column where each character of
/// `text` starts, then the column after the last one.
///
/// The result has one entry more than `text` has characters and starts at 0.
/// Unlike [`measure_text`], every character but the last adds letter spacing,
/// a character without a glyph included, as upstream.
#[must_use]
pub fn get_character_positions(text: &str, font: AsciiFontName) -> Vec<u32> {
    let definition = font.definition();
    let total_units = u64::try_from(text.encode_utf16().count()).unwrap_or(u64::MAX);
    let mut positions = Vec::with_capacity(text.chars().count() + 1);
    positions.push(0);
    let mut x = 0u64;
    let mut unit = 0u64;
    for ch in text.chars() {
        let (width, units) = if glyph_for(definition, ch).is_some() {
            (definition.glyph_width(), 1)
        } else {
            (definition.space_width(), utf16_units(ch))
        };
        // Upstream steps through UTF-16 code units; a character outside the
        // Basic Multilingual Plane is two units without a glyph.
        for _ in 0..units {
            x += u64::from(width);
            if unit + 1 < total_units {
                x += u64::from(definition.letterspace_size());
            }
            unit += 1;
        }
        positions.push(cells(x));
    }
    positions
}

/// Upstream `coordinateToCharacterIndex`: the character boundary nearest to
/// column `x` of `text` drawn in `font`.
///
/// A column left of the text gives 0, and one at or past its end gives the
/// character count. Inside a character's span, a column before the span's
/// midpoint gives that character's index and any other the next one.
#[must_use]
pub fn coordinate_to_character_index(x: i32, text: &str, font: AsciiFontName) -> usize {
    if x < 0 {
        return 0;
    }
    let positions = get_character_positions(text, font);
    let x = i64::from(x);
    for (index, span) in positions.windows(2).enumerate() {
        let &[current, next] = span else {
            continue;
        };
        let (current, next) = (i64::from(current), i64::from(next));
        if x >= current && x < next {
            // `x < current + (next - current) / 2`, without the fraction.
            return if 2 * x < current + next {
                index
            } else {
                index + 1
            };
        }
    }
    if positions.last().is_some_and(|&last| x >= i64::from(last)) {
        return text.chars().count();
    }
    0
}

/// Options for [`render_font_to_frame_buffer`]: upstream's
/// `{ text, x, y, color, backgroundColor, font }`.
///
/// `#[non_exhaustive]`: start from [`RenderFontOptions::new`] and set the rest
/// with the `with_*` methods or by assigning the public fields.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct RenderFontOptions<'a> {
    /// The text to draw.
    pub text: &'a str,
    /// Column of the first glyph's left edge. Default 0.
    pub x: i32,
    /// Row of the glyphs' top edge. Default 0.
    pub y: i32,
    /// Glyph colors, one per color plane. Default opaque white. An empty
    /// list draws in the default.
    pub color: &'a [Rgba],
    /// Background of each drawn cell. Default opaque black, as upstream.
    pub background_color: Rgba,
    /// The font. Default [`AsciiFontName::Tiny`].
    pub font: AsciiFontName,
}

impl<'a> RenderFontOptions<'a> {
    /// Options that draw `text` with every other option at upstream's
    /// default.
    #[must_use]
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            x: 0,
            y: 0,
            color: DEFAULT_COLORS,
            background_color: Rgba::BLACK,
            font: AsciiFontName::Tiny,
        }
    }

    /// Set the top-left corner of the text.
    #[must_use]
    pub const fn with_position(mut self, x: i32, y: i32) -> Self {
        self.x = x;
        self.y = y;
        self
    }

    /// Set the glyph colors.
    #[must_use]
    pub const fn with_color(mut self, color: &'a [Rgba]) -> Self {
        self.color = color;
        self
    }

    /// Set the background of each drawn cell.
    #[must_use]
    pub const fn with_background_color(mut self, background_color: Rgba) -> Self {
        self.background_color = background_color;
        self
    }

    /// Set the font.
    #[must_use]
    pub const fn with_font(mut self, font: AsciiFontName) -> Self {
        self.font = font;
        self
    }
}

/// Upstream `renderFontToFrameBuffer`: draw `options.text` into `buffer` and
/// return the width drawn and the font height.
///
/// The rules are upstream's:
///
/// - When the font's rows do not all fit (`y < 0`, or `y` plus the line count
///   past the buffer's height), nothing is drawn and the width is 0.
/// - A character without a glyph advances by the space width, with no letter
///   spacing after it, and draws nothing.
/// - Drawing stops at the first glyph that starts at or past the right edge.
///   A glyph wholly left of column 0 is skipped with its letter spacing.
/// - A glyph that crosses an edge is clipped cell by cell, and blank glyph
///   cells keep what is under them.
/// - Each drawn cell is alpha-blended over the buffer
///   ([`OptimizedBuffer::set_blended`]), with the glyph color as foreground
///   and `background_color` as background.
///
/// The returned width runs from `x` to where drawing stopped, so it counts
/// the characters without a glyph that follow the right edge, as upstream's
/// does.
pub fn render_font_to_frame_buffer(
    buffer: &mut OptimizedBuffer,
    options: &RenderFontOptions<'_>,
) -> AsciiFontSize {
    let definition = options.font.definition();
    let lines = definition.lines();
    let width = i64::from(buffer.width());
    let height = i64::from(buffer.height());
    let top = i64::from(options.y);
    if top < 0 || top + i64::from(lines) > height {
        return AsciiFontSize {
            width: 0,
            height: lines,
        };
    }
    // One color plane: every drawn cell takes the first color.
    let fg = options.color.first().copied().unwrap_or(Rgba::WHITE);
    let style = Style::fg(fg).with_bg(options.background_color);
    let glyph_width = i64::from(definition.glyph_width());
    let letterspace = i64::from(definition.letterspace_size());
    let start = i64::from(options.x);
    let mut x = start;
    let mut chars = options.text.chars().peekable();
    while let Some(ch) = chars.next() {
        let Some(bitmap) = glyph_for(definition, ch) else {
            let units = i64::try_from(utf16_units(ch)).unwrap_or(2);
            x += units * i64::from(definition.space_width());
            continue;
        };
        if x >= width {
            break;
        }
        if x + glyph_width < 0 {
            x += glyph_width + letterspace;
            continue;
        }
        draw_glyph(buffer, definition, bitmap, (x, top), style);
        x += glyph_width;
        if chars.peek().is_some() {
            x += letterspace;
        }
    }
    AsciiFontSize {
        width: cells(u64::try_from(x - start).unwrap_or(0)),
        height: lines,
    }
}

/// Draw one glyph with its top-left cell at `origin`, clipped to the buffer.
/// The loops are bounded by the glyph size.
fn draw_glyph(
    buffer: &mut OptimizedBuffer,
    definition: &AsciiFontDefinition,
    bitmap: Bitmap,
    origin: (i64, i64),
    style: Style,
) {
    let (left, top) = origin;
    for row in 0..definition.lines() {
        let Ok(y) = u32::try_from(top + i64::from(row)) else {
            continue;
        };
        if y >= buffer.height() {
            break;
        }
        for col in 0..definition.glyph_width() {
            let Ok(x) = u32::try_from(left + i64::from(col)) else {
                continue;
            };
            if x >= buffer.width() {
                break;
            }
            let ch = definition.plane.cell(bitmap, col, row);
            if ch != ' ' {
                buffer.set_blended(x, y, Cell::new(ch, style));
            }
        }
    }
}

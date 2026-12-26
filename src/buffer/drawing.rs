//! Text and box drawing operations.

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellContent};
use crate::color::Rgba;
use crate::grapheme_pool::{self, GraphemePool};
use crate::style::{Style, TextAttributes};

/// Most columns that one buffered grapheme cell span can describe.
///
/// C04 upstream commit `152435f3` raises the native span from four to 16
/// cells. Wider clusters preserve their layout width but draw as blanks.
const MAX_CLUSTER_SPAN_COLUMNS: usize = 16;

/// Classify one grapheme cluster without touching any pool.
///
/// Returns the single codepoint (if the cluster is one `char`) and the
/// cluster's display width. Multi-codepoint clusters return `None` and must be
/// interned only when they will actually be written (upstream PR #1006:
/// clipped draws must not leak pool references).
fn classify_cluster(grapheme: &str) -> (Option<char>, usize) {
    if crate::unicode::has_active_width_profile() {
        let width = crate::unicode::display_width(grapheme);
        if grapheme.len() == 1 {
            let character = grapheme.as_bytes()[0] as char;
            if (' '..='~').contains(&character) && width == 1 {
                return (Some(character), width);
            }
        }
        return (None, width);
    }

    if grapheme.len() == 1 {
        let ch = grapheme.as_bytes()[0] as char;
        // `display_width_char` applies a `set_width_override` entry before
        // its ASCII fast path, so an overridden ASCII character takes the
        // width `text_width` measures.
        let width = if (' '..='~').contains(&ch) {
            crate::unicode::display_width_char(ch)
        } else {
            0
        };
        (Some(ch), width)
    } else if let Some(ch) = crate::unicode::sole_char(grapheme) {
        (Some(ch), crate::unicode::display_width_char(ch))
    } else {
        (None, crate::unicode::display_width(grapheme))
    }
}

/// Place one grapheme cluster at (col, row), clip-aware.
///
/// A wide cluster that cannot render all of its cells (buffer edge or scissor
/// edge) is drawn as blanks instead of a torn head, and pooled clusters are
/// interned only when the head cell will actually be written, so clipped
/// draws cannot leak pool references (upstream PR #1006 / PR #791).
/// Columns a tab takes in [`draw_text`]: two spaces, as upstream `drawText`
/// draws it (buffer-api contract at `5f6f286c`). A control character other
/// than a tab still takes no cells.
const TAB_COLUMNS: u32 = 2;

/// Draw a tab at `col` as [`TAB_COLUMNS`] spaces and return the next column.
fn place_tab(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    col: u32,
    row: u32,
    fg: Rgba,
    bg: Rgba,
    attrs: TextAttributes,
) -> u32 {
    for offset in 0..TAB_COLUMNS {
        let Some(target_col) = col.checked_add(offset) else {
            break;
        };
        place_cluster(
            buffer,
            pool.as_deref_mut(),
            target_col,
            row,
            " ",
            Some(' '),
            1,
            fg,
            bg,
            attrs,
        );
    }
    col.saturating_add(TAB_COLUMNS)
}

fn place_cluster(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    col: u32,
    row: u32,
    grapheme: &str,
    single: Option<char>,
    width: usize,
    fg: Rgba,
    bg: Rgba,
    attrs: TextAttributes,
) {
    // Width-profile overrides can widen one scalar past 16 cells. They do
    // not use a pooled multi-codepoint cluster, so preserve that extension.
    if width > MAX_CLUSTER_SPAN_COLUMNS && grapheme.chars().nth(1).is_some() {
        place_blank_span(buffer, pool, col, row, width, fg, bg, attrs);
        return;
    }

    let columns = cluster_columns(width);
    let head_visible = buffer.is_visible(col, row);
    let span_ok = head_visible
        && (1..columns).all(|i| {
            col.checked_add(i)
                .is_some_and(|c| buffer.is_visible(c, row))
        });

    if columns > 1 && !span_ok {
        // Clipped wide cluster: blank the visible cells instead of writing a
        // glyph that would paint across the clip edge.
        place_blank_span(buffer, pool, col, row, width, fg, bg, attrs);
        return;
    }

    if !head_visible {
        // Nothing will be written; skip interning entirely.
        return;
    }

    let content = if let Some(character) = single {
        CellContent::Char(character)
    } else if buffer.set_blended_drops_glyph(fg, bg) {
        // `set_blended` drops this glyph, so the stored cells are the same
        // either way; skip interning so no reference is taken for it.
        CellContent::Empty
    } else {
        let id = if crate::unicode::has_active_width_profile() {
            pool.as_deref_mut().map_or_else(
                || grapheme_pool::try_intern_default_with_width(grapheme, width),
                |pool| pool.try_intern_with_width(grapheme, width),
            )
        } else {
            Some(pool.as_deref_mut().map_or_else(
                || grapheme_pool::intern_default(grapheme),
                |pool| pool.intern(grapheme),
            ))
        };
        let Some(id) = id else {
            place_blank_span(buffer, pool, col, row, width.max(1), fg, bg, attrs);
            return;
        };
        CellContent::Grapheme(id)
    };
    let cell = Cell {
        content,
        fg,
        bg,
        attributes: attrs,
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };
    match pool.as_deref_mut() {
        Some(p) => buffer.set_blended_with_pool(p, col, row, cell),
        None => buffer.set_blended(col, row, cell),
    }

    // Add continuation cells for wide characters. `span_ok` proved every
    // column of the span visible, so this loop stays within the buffer width.
    for i in 1..columns {
        let Some(continuation_col) = col.checked_add(i) else {
            break;
        };
        let cont = Cell::continuation(bg);
        match pool.as_deref_mut() {
            Some(p) => buffer.set_blended_with_pool(p, continuation_col, row, cont),
            None => buffer.set_blended(continuation_col, row, cont),
        }
    }
}

/// The width a `set_width_override` entry gives the printable ASCII character
/// `ch`, when that width is not 1. `overrides` is
/// `crate::unicode::has_width_overrides()`, read once per call by the ASCII
/// fast paths. Those paths place such a character through `place_cluster`,
/// as the grapheme path does, so it draws as wide as `text_width` measures it.
fn ascii_override_width(overrides: bool, ch: char) -> Option<usize> {
    if !overrides {
        return None;
    }
    crate::unicode::get_width_override(ch).filter(|&width| width != 1)
}

/// Columns a cluster of `width` occupies, saturated to the `u32` coordinate
/// range. A character-width override can be any `usize`; a plain `as u32`
/// would wrap a width such as `2^32 + 2` to 2.
pub fn cluster_columns(width: usize) -> u32 {
    u32::try_from(width).unwrap_or(u32::MAX)
}

/// Blank the columns of a clipped span that lie inside the buffer.
///
/// Columns at or past the buffer's right edge are never visible, so the loop
/// stops there. The work is bounded by the buffer width rather than by
/// `width`, which a character-width override can set to any `usize`.
#[allow(clippy::too_many_arguments)]
fn place_blank_span(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    col: u32,
    row: u32,
    width: usize,
    fg: Rgba,
    bg: Rgba,
    attrs: TextAttributes,
) {
    let blank = Cell {
        content: CellContent::Char(' '),
        fg,
        bg,
        attributes: attrs,
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };
    let end = col
        .saturating_add(cluster_columns(width))
        .min(buffer.width());
    for blank_col in col..end {
        match pool.as_deref_mut() {
            Some(pool) => buffer.set_blended_with_pool(pool, blank_col, row, blank),
            None => buffer.set_blended(blank_col, row, blank),
        }
    }
}

/// Box drawing style with corner and edge characters.
#[derive(Clone, Debug)]
pub struct BoxStyle {
    /// Character at the top-left corner, where the top and left sides meet.
    pub top_left: char,
    /// Character at the top-right corner, where the top and right sides meet.
    pub top_right: char,
    /// Character at the bottom-left corner, where the bottom and left sides meet.
    pub bottom_left: char,
    /// Character at the bottom-right corner, where the bottom and right sides meet.
    pub bottom_right: char,
    /// Character repeated along the top and bottom sides.
    pub horizontal: char,
    /// Character repeated along the left and right sides.
    pub vertical: char,
    /// Colors and attributes of every border character. A title uses its
    /// foreground and attributes unless the caller gives a title color.
    pub style: Style,
}

/// Optional box characters. `None` leaves the corresponding cell unchanged.
///
/// Corners are used only where a horizontal and vertical side meet. An isolated
/// vertical side uses `vertical` across its full height, including its endpoints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxBorderGlyphs {
    /// Character at the top-left corner, or `None` to leave that cell unchanged.
    pub top_left: Option<char>,
    /// Character at the top-right corner, or `None` to leave that cell unchanged.
    pub top_right: Option<char>,
    /// Character at the bottom-left corner, or `None` to leave that cell unchanged.
    pub bottom_left: Option<char>,
    /// Character at the bottom-right corner, or `None` to leave that cell
    /// unchanged.
    pub bottom_right: Option<char>,
    /// Character along the top and bottom sides, or `None` to leave those cells
    /// unchanged.
    pub horizontal: Option<char>,
    /// Character along the left and right sides, or `None` to leave those cells
    /// unchanged.
    pub vertical: Option<char>,
}

impl BoxBorderGlyphs {
    /// Overlay this set over `base`, field by field, like [`Option::or`].
    ///
    /// A character set here wins; an absent one falls back to `base`. Callers
    /// that override only some characters keep the rest of a preset instead of
    /// erasing them.
    #[must_use]
    pub fn or(self, base: Self) -> Self {
        Self {
            top_left: self.top_left.or(base.top_left),
            top_right: self.top_right.or(base.top_right),
            bottom_left: self.bottom_left.or(base.bottom_left),
            bottom_right: self.bottom_right.or(base.bottom_right),
            horizontal: self.horizontal.or(base.horizontal),
            vertical: self.vertical.or(base.vertical),
        }
    }
}

impl From<&BoxStyle> for BoxBorderGlyphs {
    fn from(style: &BoxStyle) -> Self {
        Self {
            top_left: Some(style.top_left),
            top_right: Some(style.top_right),
            bottom_left: Some(style.bottom_left),
            bottom_right: Some(style.bottom_right),
            horizontal: Some(style.horizontal),
            vertical: Some(style.vertical),
        }
    }
}

/// Take the first character of each corner and edge string, as upstream's
/// `customBorderChars` takes each field's first code point.
///
/// An empty string gives `None`, which falls back to the preset. A box draws
/// no junctions, so `top_t`, `bottom_t`, `left_t`, `right_t` and `cross` are
/// not used.
impl From<&crate::buffer::BorderCharacters> for BoxBorderGlyphs {
    fn from(chars: &crate::buffer::BorderCharacters) -> Self {
        let first = |value: &str| value.chars().next();
        Self {
            top_left: first(&chars.top_left),
            top_right: first(&chars.top_right),
            bottom_left: first(&chars.bottom_left),
            bottom_right: first(&chars.bottom_right),
            horizontal: first(&chars.horizontal),
            vertical: first(&chars.vertical),
        }
    }
}

/// Box side visibility.
#[derive(Clone, Copy, Debug)]
pub struct BoxSides {
    /// Whether the top side is drawn; the default is `true`.
    pub top: bool,
    /// Whether the right side is drawn; the default is `true`.
    pub right: bool,
    /// Whether the bottom side is drawn; the default is `true`.
    pub bottom: bool,
    /// Whether the left side is drawn; the default is `true`.
    pub left: bool,
}

impl Default for BoxSides {
    fn default() -> Self {
        Self {
            top: true,
            right: true,
            bottom: true,
            left: true,
        }
    }
}

/// Title alignment for boxed titles.
#[derive(Clone, Copy, Debug, Default)]
pub enum TitleAlign {
    /// The title starts at the third column of the top side. This is the default.
    #[default]
    Left,
    /// The title is centered on the top side; an odd leftover column goes to the
    /// right of it.
    Center,
    /// The title ends at the third column from the right end of the top side.
    Right,
}

/// Extended box drawing options.
#[derive(Clone, Debug)]
pub struct BoxOptions {
    /// Border characters and the style they are drawn with.
    pub style: BoxStyle,
    /// Which of the four sides are drawn.
    pub sides: BoxSides,
    /// Background color for the cells inside the border, or `None` to leave them
    /// unchanged. The fill applies only when the box is at least 3 columns wide
    /// and 3 rows high.
    pub fill: Option<Rgba>,
    /// Text drawn on the top side, or `None` for no title. Tabs become two spaces
    /// and other control characters are dropped. The title is drawn only when the
    /// top side is on and the box is at least four columns wider than the title.
    pub title: Option<String>,
    /// Position of the title on the top side.
    pub title_align: TitleAlign,
}

impl BoxOptions {
    /// Create options that draw all four sides with `style`, with no fill, no
    /// title and a title alignment of [`TitleAlign::Left`].
    #[must_use]
    pub fn new(style: BoxStyle) -> Self {
        Self {
            style,
            sides: BoxSides::default(),
            fill: None,
            title: None,
            title_align: TitleAlign::Left,
        }
    }
}

impl BoxStyle {
    /// Single-line box drawing characters.
    #[must_use]
    pub fn single(style: Style) -> Self {
        Self {
            top_left: '┌',
            top_right: '┐',
            bottom_left: '└',
            bottom_right: '┘',
            horizontal: '─',
            vertical: '│',
            style,
        }
    }

    /// Double-line box drawing characters.
    #[must_use]
    pub fn double(style: Style) -> Self {
        Self {
            top_left: '╔',
            top_right: '╗',
            bottom_left: '╚',
            bottom_right: '╝',
            horizontal: '═',
            vertical: '║',
            style,
        }
    }

    /// Rounded corner box drawing characters.
    #[must_use]
    pub fn rounded(style: Style) -> Self {
        Self {
            top_left: '╭',
            top_right: '╮',
            bottom_left: '╰',
            bottom_right: '╯',
            horizontal: '─',
            vertical: '│',
            style,
        }
    }

    /// Heavy (bold) box drawing characters.
    #[must_use]
    pub fn heavy(style: Style) -> Self {
        Self {
            top_left: '┏',
            top_right: '┓',
            bottom_left: '┗',
            bottom_right: '┛',
            horizontal: '━',
            vertical: '┃',
            style,
        }
    }

    /// ASCII box drawing characters (works in all terminals).
    #[must_use]
    pub fn ascii(style: Style) -> Self {
        Self {
            top_left: '+',
            top_right: '+',
            bottom_left: '+',
            bottom_right: '+',
            horizontal: '-',
            vertical: '|',
            style,
        }
    }
}

impl Default for BoxStyle {
    fn default() -> Self {
        Self::single(Style::NONE)
    }
}

/// Draw text at position, handling grapheme clusters and wide characters.
///
/// Newlines (`\n`) advance to the next row, resetting to the starting X column.
/// Carriage returns (`\r`) reset to the starting X column without advancing rows.
/// A tab draws as two spaces, as upstream does; any other control character
/// takes no cells.
///
/// Multi-codepoint graphemes are safe by default and remain recoverable during
/// presentation without requiring callers to opt into a separate API.
#[path = "drawing_text.rs"]
mod text;
pub use text::*;

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;

//! Text buffer view with viewport and wrapping.
//!
//! # Grapheme Handling
//!
//! When rendering text that may contain multi-codepoint graphemes (emoji, ZWJ sequences,
//! combining characters), use [`TextBufferView::render_to_with_pool`] to preserve the
//! grapheme content. The simpler [`TextBufferView::render_to`] method creates placeholder
//! cells that preserve display width but lose the actual grapheme string.
//!
//! See the method documentation for details on when to use each variant.

// Closures with method references are more readable in context
#![allow(clippy::redundant_closure_for_method_calls)]
// if-let-else is clearer than map_or_else for mutable pool reborrowing
#![allow(clippy::option_if_let_else)]

use crate::buffer::{Align, OptimizedBuffer};
use crate::cell::{Cell, CellContent, GraphemeId};
use crate::color::Rgba;
use crate::style::Style;
use crate::text::{SelectionBehavior, TextBuffer};
use crate::unicode::{WidthMethod, display_width_char_with_method, display_width_with_method};
use std::cell::RefCell;

/// Text wrapping mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrapMode {
    /// No wrapping - lines extend beyond viewport.
    #[default]
    None,
    /// Wrap at character boundaries.
    Char,
    /// Wrap at word boundaries.
    Word,
}

/// Hanging indentation applied to soft-wrapped continuation lines
/// (`anomalyco/opentui` PR #1346).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WrapIndent {
    /// Continuation lines begin at column 0 (default).
    #[default]
    None,
    /// Continuation lines inherit the logical line's leading whitespace width
    /// (VS Code `wrappingIndent: "same"`).
    Same,
}

/// How a selection treats its maximum character offset.
///
/// Unlike upstream OpenTUI, this crate defaults to [`Boundary`](Self::Boundary)
/// to preserve its existing half-open selection behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionOccupancy {
    /// Select the half-open range `[min, max)`.
    #[default]
    Boundary,
    /// Also select the grapheme under the maximum endpoint.
    Cell,
}

/// Viewport configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewport {
    /// Left column in cells. The view draws at the destination given to
    /// `render_to` and does not read this value.
    pub x: u32,
    /// Top row in cells. The view draws at the destination given to
    /// `render_to` and does not read this value.
    pub y: u32,
    /// Width in cells: the wrap width when no override is set, the span for
    /// alignment padding, and the right clip edge.
    pub width: u32,
    /// Height in rows: the number of visual lines drawn from the scroll row.
    pub height: u32,
}

impl Viewport {
    /// Create a new viewport.
    #[must_use]
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Selection range.
#[derive(Clone, Copy, Debug, Default)]
pub struct Selection {
    /// Character offset where the selection starts; it may be greater than
    /// `end`, and [`normalized`](Self::normalized) orders the two.
    pub start: usize,
    /// Character offset where the selection ends; the range is half-open.
    pub end: usize,
    /// Style applied to each selected cell.
    pub style: Style,
}

impl Selection {
    /// Create a new selection.
    #[must_use]
    pub fn new(start: usize, end: usize, style: Style) -> Self {
        Self { start, end, style }
    }

    /// Check if empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Get normalized (start <= end) selection.
    #[must_use]
    pub fn normalized(&self) -> Self {
        if self.start <= self.end {
            *self
        } else {
            Self {
                start: self.end,
                end: self.start,
                style: self.style,
            }
        }
    }

    /// Check if position is within selection.
    #[must_use]
    pub fn contains(&self, pos: usize) -> bool {
        let norm = self.normalized();
        pos >= norm.start && pos < norm.end
    }
}

/// Local (viewport) selection based on screen coordinates.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalSelection {
    /// Column in cells, relative to the left edge of the drawn view, where
    /// the selection began.
    pub anchor_x: u32,
    /// Row relative to the top visible row of the view where the selection
    /// began.
    pub anchor_y: u32,
    /// Column in cells, relative to the left edge of the drawn view, where
    /// the selection now ends; the rectangle includes this column.
    pub focus_x: u32,
    /// Row relative to the top visible row of the view where the selection
    /// now ends; the rectangle includes this row.
    pub focus_y: u32,
    /// Style applied to each cell inside the rectangle.
    pub style: Style,
}

impl LocalSelection {
    /// Create a new local selection.
    #[must_use]
    pub fn new(anchor_x: u32, anchor_y: u32, focus_x: u32, focus_y: u32, style: Style) -> Self {
        Self {
            anchor_x,
            anchor_y,
            focus_x,
            focus_y,
            style,
        }
    }

    /// Normalize selection rectangle.
    #[must_use]
    pub fn normalized(&self) -> (u32, u32, u32, u32) {
        let min_x = self.anchor_x.min(self.focus_x);
        let max_x = self.anchor_x.max(self.focus_x);
        let min_y = self.anchor_y.min(self.focus_y);
        let max_y = self.anchor_y.max(self.focus_y);
        (min_x, min_y, max_x, max_y)
    }
}

/// View into a text buffer with viewport and rendering options.
pub struct TextBufferView<'a> {
    buffer: &'a TextBuffer,
    viewport: Viewport,
    wrap_mode: WrapMode,
    wrap_indent: WrapIndent,
    first_line_indent: i32,
    preserve_wrap_whitespace: bool,
    wrap_width: Option<u32>,
    scroll_x: u32,
    scroll_y: u32,
    text_align: Align,
    selection_occupancy: SelectionOccupancy,
    selection: Option<Selection>,
    local_selection: Option<LocalSelection>,
    tab_indicator: Option<char>,
    tab_indicator_color: Rgba,
    truncate: bool,
    line_cache: RefCell<LineCache>,
}

#[derive(Clone, Debug)]
pub struct VirtualLine {
    pub(crate) source_line: usize,
    pub(crate) byte_start: usize,
    pub(crate) byte_end: usize,
    pub(crate) width: usize,
    pub(crate) is_wrap: bool,
    pub(crate) pad_cols: usize,
}

impl VirtualLine {
    /// Total painted width including soft-wrap continuation indentation.
    pub(crate) const fn painted_width(&self) -> usize {
        self.pad_cols.saturating_add(self.width)
    }
}

/// Cached line layout information for wrapped text.
#[derive(Clone, Debug, Default)]
pub struct LineInfo {
    /// Byte offset where each virtual line starts.
    pub starts: Vec<usize>,
    /// Byte offset where each virtual line ends (exclusive).
    pub ends: Vec<usize>,
    /// Display width of each virtual line.
    pub widths: Vec<usize>,
    /// Source line index for each virtual line.
    pub sources: Vec<usize>,
    /// Whether the line is a wrapped continuation.
    pub wraps: Vec<bool>,
    /// Maximum line width across all virtual lines.
    pub max_width: usize,
}

impl LineInfo {
    /// Get the number of virtual lines.
    #[must_use]
    pub fn virtual_line_count(&self) -> usize {
        self.starts.len()
    }

    /// Map a source (logical) line to its first virtual line index.
    ///
    /// Requires `self.sources` to be sorted non-decreasingly, as produced by
    /// [`TextBufferView::line_info`]. Returns the index of the first virtual
    /// line that corresponds to the given source line, or `None` if absent.
    #[must_use]
    pub fn source_to_virtual(&self, source_line: usize) -> Option<usize> {
        let idx = self.sources.partition_point(|&s| s < source_line);
        (self.sources.get(idx).copied() == Some(source_line)).then_some(idx)
    }

    /// Map a virtual line index to its source (logical) line.
    ///
    /// Returns the source line index for the given virtual line,
    /// or `None` if the virtual line index is out of bounds.
    #[must_use]
    pub fn virtual_to_source(&self, virtual_line: usize) -> Option<usize> {
        self.sources.get(virtual_line).copied()
    }

    /// Get the byte range for a virtual line.
    ///
    /// Returns `(byte_start, byte_end)` for the given virtual line index,
    /// or `None` if the index is out of bounds.
    #[must_use]
    pub fn virtual_line_byte_range(&self, virtual_line: usize) -> Option<(usize, usize)> {
        let start = *self.starts.get(virtual_line)?;
        let end = *self.ends.get(virtual_line)?;
        Some((start, end))
    }

    /// Get the display width of a virtual line.
    #[must_use]
    pub fn virtual_line_width(&self, virtual_line: usize) -> Option<usize> {
        self.widths.get(virtual_line).copied()
    }

    /// Check if a virtual line is a wrapped continuation.
    #[must_use]
    pub fn is_continuation(&self, virtual_line: usize) -> Option<bool> {
        self.wraps.get(virtual_line).copied()
    }

    /// Count virtual lines for a given source line.
    #[must_use]
    pub fn virtual_lines_for_source(&self, source_line: usize) -> usize {
        let start = self.sources.partition_point(|&s| s < source_line);
        let end = self.sources.partition_point(|&s| s <= source_line);
        end - start
    }

    /// Get the maximum source line index.
    #[must_use]
    pub fn max_source_line(&self) -> Option<usize> {
        self.sources.last().copied()
    }
}

/// Measurement result for a given viewport size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextMeasure {
    /// Number of visual lines after wrapping at the measured width.
    pub line_count: usize,
    /// Width in cells of the widest visual line.
    pub max_width: usize,
}

/// Upstream `MeasureResult` record (`zig.ts:2366`) using `u32` counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeasureResult {
    /// Number of visual lines after wrapping at the measured width.
    pub line_count: u32,
    /// Width in cells of the widest visual line.
    pub max_width: u32,
}

impl MeasureResult {
    /// Create a measurement result from `u32` counts.
    #[must_use]
    pub const fn new(line_count: u32, max_width: u32) -> Self {
        Self {
            line_count,
            max_width,
        }
    }

    /// Convert a [`TextMeasure`] into a `u32` [`MeasureResult`], saturating on overflow.
    #[must_use]
    pub fn from_text_measure(measure: TextMeasure) -> Self {
        Self::from(measure)
    }

    /// Derive a [`MeasureResult`] from a [`LineInfo`] layout record.
    #[must_use]
    pub fn from_line_info(info: &LineInfo) -> Self {
        Self::from(info)
    }
}

impl From<TextMeasure> for MeasureResult {
    fn from(measure: TextMeasure) -> Self {
        Self {
            line_count: u32::try_from(measure.line_count).unwrap_or(u32::MAX),
            max_width: u32::try_from(measure.max_width).unwrap_or(u32::MAX),
        }
    }
}

impl From<&LineInfo> for MeasureResult {
    fn from(info: &LineInfo) -> Self {
        Self {
            line_count: u32::try_from(info.virtual_line_count()).unwrap_or(u32::MAX),
            max_width: u32::try_from(info.max_width).unwrap_or(u32::MAX),
        }
    }
}

impl From<MeasureResult> for TextMeasure {
    fn from(result: MeasureResult) -> Self {
        Self {
            line_count: result.line_count as usize,
            max_width: result.max_width as usize,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineCacheKey {
    wrap_mode: WrapMode,
    wrap_indent: WrapIndent,
    first_line_indent: i32,
    preserve_wrap_whitespace: bool,
    wrap_width_override: Option<u32>,
    viewport_width: u32,
    tab_width: u8,
    width_method: crate::unicode::WidthMethod,
    buffer_revision: u64,
}

#[derive(Clone, Debug)]
struct LineCache {
    key: Option<LineCacheKey>,
    virtual_lines: Vec<VirtualLine>,
    info: LineInfo,
}

impl LineCache {
    fn cold() -> Self {
        Self {
            key: None,
            virtual_lines: Vec::new(),
            info: LineInfo::default(),
        }
    }
}

/// A [`TextBufferView`] layout cache carried between frames.
///
/// Opaque: the only things to do with one are hand it to
/// [`TextBufferView::with_line_cache`] and get it back from
/// [`TextBufferView::take_line_cache`]. An empty one (the default) is a cold
/// start.
#[derive(Clone, Debug, Default)]
pub struct ViewLineCache(Option<LineCache>);

impl ViewLineCache {
    /// Whether a layout is held; false for a cold cache.
    #[must_use]
    pub fn is_warm(&self) -> bool {
        self.0.is_some()
    }

    /// Viewport width of the held layout; `None` for a cold cache.
    pub(crate) fn layout_width(&self) -> Option<u32> {
        self.0
            .as_ref()
            .and_then(|cache| cache.key.map(|key| key.viewport_width))
    }
}

fn ascii_printable_width(line: &str) -> Option<usize> {
    // A width profile or a `set_width_override` entry can give a printable
    // ASCII character a width other than 1. The callers then measure through
    // `display_width_with_method`, which applies both, as drawing does.
    if crate::unicode::has_active_char_overrides() {
        return None;
    }
    if line.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
        Some(line.len())
    } else {
        None
    }
}

/// Display width of an unwrapped line, with each tab expanded to the next tab
/// stop as `render_virtual_line` draws it. `display_width_with_method` counts
/// a tab as one column, which would make the alignment pad of a tabbed line
/// too large and push its last cells past the viewport. Upstream counts a tab
/// as a fixed `tab_width`; this renderer draws to the next stop, and the pad
/// must match what is drawn.
pub fn unwrapped_line_width(line: &str, method: WidthMethod, tab_width: usize) -> usize {
    unwrapped_line_width_for(line, method, tab_width, false)
}

/// [`unwrapped_line_width`], with each control as wide as its notation when
/// `notation` is set, as an editor draws it.
pub fn unwrapped_line_width_for(
    line: &str,
    method: WidthMethod,
    tab_width: usize,
    notation: bool,
) -> usize {
    line_width_from_col(line, 0, method, tab_width, notation)
}

/// Display width of `line` when placed starting at display column `start_col`,
/// expanding each tab to the next multiple of `tab_width.max(1)`.
pub fn line_width_from_col(
    line: &str,
    start_col: usize,
    method: WidthMethod,
    tab_width: usize,
    notation: bool,
) -> usize {
    let has_notation = notation
        && line
            .chars()
            .any(|ch| crate::unicode::control_notation_width(ch) > 0);
    if !line.contains('\t') && !has_notation {
        return display_width_with_method(line, method);
    }
    let tab_width = tab_width.max(1);
    let mut col = start_col;
    let mut width = 0usize;
    for grapheme in crate::unicode::graphemes_with_method(line, method) {
        let grapheme_width = if grapheme == "\t" {
            tab_width - col % tab_width
        } else {
            cluster_width(grapheme, method, notation)
        };
        // A width override can make a grapheme any `usize` wide.
        col = col.saturating_add(grapheme_width);
        width = width.saturating_add(grapheme_width);
    }
    width
}

/// The single control in `grapheme` that has a notation, when `notation` is
/// set; `None` for any other cluster.
pub fn notation_control(grapheme: &str, notation: bool) -> Option<char> {
    if !notation {
        return None;
    }
    let mut chars = grapheme.chars();
    let ch = chars.next()?;
    (chars.next().is_none() && crate::unicode::control_notation_width(ch) > 0).then_some(ch)
}

/// Display width of one grapheme cluster. With `notation` set, a control is
/// as wide as its caret or hex notation, so cursor movement, wrapping and
/// drawing agree on its cells.
pub fn cluster_width(grapheme: &str, method: WidthMethod, notation: bool) -> usize {
    match notation_control(grapheme, notation) {
        Some(ch) => crate::unicode::control_notation_width(ch),
        None => display_width_with_method(grapheme, method),
    }
}

/// The end of a selection under [`SelectionOccupancy::Cell`]: the character
/// offset just past the grapheme that holds `endpoint`, or `endpoint` itself
/// at the end of the text.
pub fn cell_selection_end(buffer: &TextBuffer, endpoint: usize) -> usize {
    let rope = buffer.rope();
    let endpoint = endpoint.min(rope.len_chars());
    if endpoint == rope.len_chars() {
        return endpoint;
    }

    let line_index = rope.char_to_line(endpoint);
    let line_start = rope.line_to_char(line_index);
    let line_start_byte = rope.char_to_byte(line_start);
    let endpoint_byte = rope.char_to_byte(endpoint).saturating_sub(line_start_byte);
    let Some(line) = rope.line(line_index) else {
        return endpoint;
    };
    let line = line.to_string();
    crate::unicode::grapheme_indices_with_method(&line, buffer.width_method())
        .find_map(|(start, grapheme)| {
            let end = start + grapheme.len();
            (endpoint_byte >= start && endpoint_byte < end)
                .then(|| rope.byte_to_char(line_start_byte + end))
        })
        .unwrap_or(endpoint)
}

mod view_layout;
mod view_rendering;

#[path = "view_selection.rs"]
mod selection_queries;

#[cfg(test)]
mod tests;

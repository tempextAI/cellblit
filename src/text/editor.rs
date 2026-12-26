//! Editor view with visual cursor and selection rendering.

// if-let-else is clearer than map_or for complex logic
#![allow(clippy::option_if_let_else)]

use std::cell::{Cell, RefCell};

use crate::buffer::{Align, OptimizedBuffer};
use crate::color::Rgba;
use crate::highlight::theme::Theme;
use crate::highlight::tokenizer::TokenizerRegistry;
use crate::style::Style;
use crate::text::view::{
    LocalSelection, Selection, SelectionOccupancy, ViewLineCache, Viewport, VirtualLine,
    cell_selection_end,
};
use crate::text::{
    EditBuffer, Extmark, ExtmarkSet, SelectionBehavior, TextBufferView, WrapIndent, WrapMode,
};

/// Cursor style for rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    /// Block cursor.
    #[default]
    Block,
    /// Underline cursor.
    Underline,
    /// Vertical bar cursor.
    Bar,
}

/// Visual cursor information in wrapped view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisualCursor {
    /// Visual (wrapped) line of the cursor, counted from the first line of
    /// the document.
    pub visual_row: u32,
    /// Column in cells within the visual line, with tabs expanded and
    /// alignment padding included; the gutter is not counted.
    pub visual_col: u32,
    /// Source line of the cursor (0-indexed).
    pub logical_row: u32,
    /// Column in characters from the start of the source line (0-indexed).
    pub logical_col: u32,
    /// Character offset of the cursor in the buffer.
    pub offset: u32,
}

/// Editor view wrapping an EditBuffer with visual rendering.
pub struct EditorView {
    edit_buffer: EditBuffer,
    cursor_style: Style,
    cursor_shape: CursorShape,
    selection_style: Style,
    wrap_mode: WrapMode,
    wrap_indent: WrapIndent,
    first_line_indent: i32,
    text_align: Align,
    selection_occupancy: SelectionOccupancy,
    scroll_x: Cell<u32>,
    scroll_y: Cell<u32>,
    /// A cursor move or edit made a scroll due. A layout read or frame settles it once.
    follow_pending: Cell<bool>,
    line_numbers: bool,
    line_number_style: Style,
    viewport: Option<Viewport>,
    scroll_margin: f32,
    selection_follow_cursor: bool,
    selection: Option<Selection>,
    local_selection: Option<LocalSelection>,
    local_selection_endpoints: Option<(usize, usize)>,
    local_selection_behavior: SelectionBehavior,
    /// The text view's layout cache, kept across frames so rendering costs
    /// the viewport rather than the document.
    line_cache: RefCell<ViewLineCache>,
    /// The character and color drawn in the first cell of each tab, if any.
    tab_indicator: Option<(char, Rgba)>,
}

mod configuration;
mod navigation;
mod rendering;
mod scrolling;
mod selection;
mod virtual_lines;

impl Default for EditorView {
    fn default() -> Self {
        Self::empty()
    }
}

#[path = "editor_viewport.rs"]
mod viewport_queries;

#[path = "editor_selection.rs"]
mod selection_queries;

#[cfg(test)]
mod tests;

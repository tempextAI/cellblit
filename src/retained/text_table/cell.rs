//! One cell of a [`TextTableRenderable`](super::TextTableRenderable): its
//! text buffer and its part of the selection.
//!
//! Upstream gives each cell a `TextBuffer` and a `TextBufferView`
//! (`TextTableCellState` in `renderables/TextTable.ts`). Here a cell owns a
//! [`TextBuffer`] and builds a [`TextBufferView`] on demand, configured as
//! upstream's `applyLayoutToViews` configures the cell's view.

use crate::buffer::{Align, OptimizedBuffer};
use crate::color::Rgba;
use crate::retained::base::Renderable;
use crate::retained::renderer::links::with_active_link_pool;
use crate::style::{Style, TextAttributes};
use crate::text::{
    SelectionBehavior, SelectionOccupancy, StyledChunk, TextBuffer, TextBufferView, WrapMode,
};

use super::TextTableCellContent;
use crate::text::TextChunk;

/// The default colors and attributes of every cell, upstream's
/// `setDefaultFg`, `setDefaultBg`, and `setDefaultAttributes`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CellDefaults {
    pub(super) fg: Rgba,
    pub(super) bg: Rgba,
    pub(super) attributes: TextAttributes,
}

/// A cell's content box size, wrap mode, and horizontal alignment.
#[derive(Clone, Copy, Debug)]
pub(super) struct CellView {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) wrap_mode: WrapMode,
    pub(super) text_align: Align,
}

fn styled_chunk(chunk: &TextChunk, defaults: CellDefaults) -> StyledChunk<'_> {
    StyledChunk::new(
        &chunk.text,
        Style {
            fg: Some(chunk.fg.unwrap_or(defaults.fg)),
            bg: Some(chunk.bg.unwrap_or(defaults.bg)),
            attributes: chunk.attributes.unwrap_or(defaults.attributes),
        },
    )
}

/// One table cell.
#[derive(Debug)]
pub(super) struct TableCell {
    buffer: TextBuffer,
    /// Upstream `selection_anchor_offset`: where the last selection started,
    /// kept so a later update moves only the focus.
    anchor: Option<usize>,
    /// The selected character range, start before end.
    range: Option<(usize, usize)>,
}

impl TableCell {
    /// Upstream `createCell`: a cell showing `content`. `None` and an empty
    /// chunk list both show nothing.
    pub(super) fn new(content: &TextTableCellContent, defaults: CellDefaults) -> Self {
        let mut cell = Self {
            buffer: TextBuffer::new(),
            anchor: None,
            range: None,
        };
        cell.set_content(content, defaults);
        cell
    }

    /// Update the cell's width method so its text re-measures (GH #83).
    pub(super) fn set_width_method(&mut self, method: crate::unicode::WidthMethod) {
        self.buffer.set_width_method(method);
    }
}

impl super::TextTableRenderable {
    pub(super) fn sync_width_method(&mut self, method: crate::unicode::WidthMethod) {
        if self.width_method == method {
            return;
        }
        self.width_method = method;
        for row in &mut self.cells {
            for cell in row {
                cell.set_width_method(method);
            }
        }
        self.layout_cache.get_mut().valid = false;
        self.invalidate_cell_cache();
        self.mark_dirty();
    }
}

impl TableCell {
    /// Replace the cell's text, keeping its selection state.
    pub(super) fn set_content(&mut self, content: &TextTableCellContent, defaults: CellDefaults) {
        let chunks: Vec<_> = content
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|chunk| styled_chunk(chunk, defaults))
            .collect();
        self.buffer.set_styled_text(&chunks);
    }

    /// The widest line of the cell without wrapping: upstream's
    /// `measureForDimensions(0, ...)` `widthColsMax`.
    pub(super) fn natural_width(&self) -> u32 {
        let measure = TextBufferView::new(&self.buffer)
            .wrap_mode(WrapMode::None)
            .measure_for_dimensions(0, 0);
        u32::try_from(measure.max_width).unwrap_or(u32::MAX)
    }

    /// The number of lines the cell takes at `width` columns: upstream's
    /// `measureForDimensions(width, ...)` `lineCount`.
    pub(super) fn line_count(&self, width: u32, wrap_mode: WrapMode) -> u32 {
        let measure = TextBufferView::new(&self.buffer)
            .wrap_mode(wrap_mode)
            .measure_for_dimensions(width, 0);
        u32::try_from(measure.line_count).unwrap_or(u32::MAX)
    }

    /// The cell's view: its content box as the viewport, wrapped at the
    /// box width unless wrapping is off.
    fn layout_view(buffer: &TextBuffer, geometry: CellView) -> TextBufferView<'_> {
        let view = TextBufferView::new(buffer)
            .viewport(0, 0, geometry.width, geometry.height)
            .wrap_mode(geometry.wrap_mode)
            .text_align(geometry.text_align);
        if geometry.wrap_mode == WrapMode::None {
            view
        } else {
            view.wrap_width(geometry.width)
        }
    }

    /// The view that maps cell positions to character offsets. Cell
    /// occupancy includes the character under the far end, as upstream's
    /// selection does.
    fn selection_view(&self, geometry: CellView) -> TextBufferView<'_> {
        Self::layout_view(&self.buffer, geometry).selection_occupancy(SelectionOccupancy::Cell)
    }

    /// The view that draws the cell, with its selection in
    /// `selection_style`. The stored range already includes the character
    /// under the far end, so this view keeps the default occupancy.
    fn draw_view<'a>(
        &self,
        buffer: &'a TextBuffer,
        geometry: CellView,
        selection_style: Style,
    ) -> TextBufferView<'a> {
        let mut view = Self::layout_view(buffer, geometry);
        if let Some((start, end)) = self.range {
            view.set_selection(start, end, selection_style);
        }
        view
    }

    /// Resolve URLs only for paint. Measurement and selection use the
    /// original text buffer and do not allocate links.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        target: &mut OptimizedBuffer,
        origin: (i32, i32),
        geometry: CellView,
        selection_style: Style,
        chunks: &[TextChunk],
        defaults: CellDefaults,
        width_method: crate::unicode::WidthMethod,
    ) {
        let linked = if chunks.iter().any(|chunk| chunk.link.is_some()) {
            with_active_link_pool(|pool| {
                let pool = pool?;
                let mut any_link = false;
                let styled: Vec<_> = chunks
                    .iter()
                    .map(|chunk| {
                        let mut styled = styled_chunk(chunk, defaults);
                        if let Some(id) = chunk
                            .link
                            .as_ref()
                            .and_then(|link| pool.try_intern_cell_link(&link.url))
                        {
                            styled.style = styled.style.with_link(id);
                            any_link = true;
                        }
                        styled
                    })
                    .collect();
                any_link.then(|| {
                    let mut buffer = TextBuffer::new();
                    buffer.set_width_method(width_method);
                    buffer.set_styled_text(&styled);
                    buffer
                })
            })
        } else {
            None
        };
        self.draw_view(
            linked.as_ref().unwrap_or(&self.buffer),
            geometry,
            selection_style,
        )
        .render_to(target, origin.0, origin.1);
    }

    /// Upstream `setLocalSelection`: select from `anchor` to `focus`, both
    /// relative to the cell's content box. Both points above the text, or
    /// both below it, clear the selection.
    pub(super) fn set_local_selection(
        &mut self,
        anchor: (i32, i32),
        focus: (i32, i32),
        behavior: SelectionBehavior,
        geometry: CellView,
    ) {
        let view = self.selection_view(geometry);
        let endpoints = view.local_selection_endpoints(anchor, focus);
        let range =
            endpoints.and_then(|(start, end)| view.selection_range_for(start, end, behavior));
        self.anchor = endpoints.map(|(start, _)| start);
        self.range = range;
    }

    /// Upstream `updateLocalSelection`: move the focus of the selection this
    /// cell already holds, or start one when it holds none.
    pub(super) fn update_local_selection(
        &mut self,
        anchor: (i32, i32),
        focus: (i32, i32),
        behavior: SelectionBehavior,
        geometry: CellView,
    ) {
        let Some(start) = self.anchor else {
            self.set_local_selection(anchor, focus, behavior, geometry);
            return;
        };
        let view = self.selection_view(geometry);
        let Some(end) = view.local_selection_offset(focus.0, focus.1) else {
            return;
        };
        self.range = view.selection_range_for(start, end, behavior);
    }

    /// Upstream `resetLocalSelection`.
    pub(super) fn reset_selection(&mut self) {
        self.anchor = None;
        self.range = None;
    }

    /// The selected character range when it is not empty: upstream's
    /// `getSelection`.
    pub(super) fn selection(&self) -> Option<(usize, usize)> {
        self.range.filter(|&(start, end)| start < end)
    }

    /// The selected text, or `None` when nothing is selected.
    pub(super) fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        let end = end.min(self.buffer.len_chars());
        if start >= end {
            return None;
        }
        Some(self.buffer.rope().slice(start..end).to_string())
    }
}

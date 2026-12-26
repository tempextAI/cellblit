//! Renderer-level selection on [`CodeRenderable`].
//!
//! Upstream `CodeRenderable` inherits selection from `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts` of `anomalyco/opentui`). Here a
//! cell maps to a char offset in the content: the column is the local x less
//! the gutter width, counted by display width over the line's graphemes, and
//! the row is the local y plus the scroll offset. The focus cell is not part
//! of the range, as with [`TextRenderable`](crate::retained::TextRenderable).
//!
//! Selection is supported for unwrapped, unconcealed code only. While a wrap
//! mode is set or concealed lines are dropped, no selection starts and any
//! selection is cleared. Word and line behaviour select cell to cell.

use unicode_segmentation::UnicodeSegmentation;

use super::CodeRenderable;
use crate::buffer::OptimizedBuffer;
use crate::retained::base::Renderable;
use crate::retained::selection::LocalSelectionBounds;
use crate::retained::text_buffer::TextBufferRenderable;
use crate::style::TextAttributes;
use crate::text::{CodeView, SelectionBehavior, SelectionOccupancy, TextBuffer, WrapMode};

#[cfg(test)]
#[path = "code_selection_tests.rs"]
mod tests;

/// The selectable flag, the anchor offset, the selected char range, and the
/// last local selection bounds reapplied after content changes (upstream PR #2081).
#[derive(Debug, Clone, Default)]
pub(super) struct CodeSelection {
    selectable: bool,
    anchor: Option<usize>,
    range: Option<(usize, usize)>,
    last_bounds: Option<LocalSelectionBounds>,
    reselect: bool,
}

impl CodeSelection {
    pub(super) const fn selectable(&self) -> bool {
        self.selectable
    }

    pub(super) const fn set_selectable(&mut self, selectable: bool) {
        self.selectable = selectable;
    }

    pub(super) const fn range(&self) -> Option<(usize, usize)> {
        self.range
    }

    pub(super) const fn has_selection(&self) -> bool {
        self.range.is_some()
    }

    /// Drop the selection. Returns whether one was there.
    fn take(&mut self) -> bool {
        self.anchor = None;
        self.last_bounds = None;
        self.reselect = false;
        self.range.take().is_some()
    }
}

/// The char offset of the cell at `column` in `line`.
fn column_offset(view: &CodeView, line: &str, column: i64) -> usize {
    let mut width = 0_u32;
    let mut chars = 0_usize;
    for grapheme in line.graphemes(true) {
        if i64::from(width) >= column {
            break;
        }
        width = view.unwrapped_column_after(width, grapheme);
        chars = chars.saturating_add(grapheme.chars().count());
    }
    chars
}

/// The display column of each char boundary in `line`: a `(chars, column)`
/// pair per grapheme start, then one for the line end.
fn grapheme_columns(view: &CodeView, line: &str) -> Vec<(usize, u32)> {
    let mut columns = Vec::with_capacity(line.len().saturating_add(1));
    let mut chars = 0_usize;
    let mut width = 0_u32;
    for grapheme in line.graphemes(true) {
        columns.push((chars, width));
        chars = chars.saturating_add(grapheme.chars().count());
        width = view.unwrapped_column_after(width, grapheme);
    }
    columns.push((chars, width));
    columns
}

impl CodeRenderable {
    /// Whether the drawn rows match the content lines one to one.
    fn selection_supported(&self) -> bool {
        self.selection_supported_in(&self.view.borrow())
    }

    /// [`selection_supported`](Self::selection_supported) with the view
    /// already borrowed, as it is while drawing.
    fn selection_supported_in(&self, view: &CodeView) -> bool {
        view.wrap_mode() == WrapMode::None && self.rendered_line_sources.is_none()
    }

    /// The char offset of the local cell `(local_x, local_y)` using an
    /// already-borrowed [`CodeView`].
    fn selection_offset_in(&self, view: &CodeView, local_x: i32, local_y: i32) -> usize {
        self.with_effective_width_method(|| {
            let gutter = view.gutter_width();
            let content_w = view.viewport().width.saturating_sub(gutter);
            let row = i64::from(local_y) + i64::from(view.scroll_offset());
            let mut offset = 0_usize;
            for (index, line) in self.content.split('\n').enumerate() {
                if i64::try_from(index).unwrap_or(i64::MAX) == row.max(0) {
                    let align_pad = view.align_padding_for_text(line, content_w);
                    let column = i64::from(local_x) - i64::from(gutter) - i64::from(align_pad)
                        + i64::from(view.scroll_x());
                    return offset.saturating_add(column_offset(view, line, column.max(0)));
                }
                offset = offset
                    .saturating_add(line.chars().count())
                    .saturating_add(1);
            }
            self.content.chars().count()
        })
    }

    /// Expand `(anchor, focus)` according to `behavior`. `Cell` stays an exact
    /// half-open char range; `Word` and `Line` match [`TextRenderable`](crate::retained::TextRenderable).
    fn selection_range_for_behavior(
        &self,
        anchor: usize,
        focus: usize,
        behavior: SelectionBehavior,
    ) -> Option<(usize, usize)> {
        match behavior {
            SelectionBehavior::Cell => {
                let (start, end) = (anchor.min(focus), anchor.max(focus));
                (start < end).then_some((start, end))
            }
            SelectionBehavior::Word | SelectionBehavior::Line => {
                if self.content.is_empty() {
                    return None;
                }
                let buf = TextBuffer::with_text(&self.content);
                crate::text::TextBufferView::new(&buf)
                    .selection_occupancy(SelectionOccupancy::Cell)
                    .selection_range_for(anchor, focus, behavior)
            }
        }
    }

    pub(super) fn code_should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        if !self.selection.borrow().selectable() || !self.selection_supported() {
            return false;
        }
        let view = self.view.borrow();
        let viewport = view.viewport();
        let gutter = i64::from(view.gutter_width());
        let (x, y) = (i64::from(local_x), i64::from(local_y));
        x >= gutter && x < i64::from(viewport.width) && y >= 0 && y < i64::from(viewport.height)
    }

    fn apply_selection_in(
        &self,
        view: &CodeView,
        selection: LocalSelectionBounds,
        force_start: bool,
    ) -> bool {
        if self.content.is_empty() {
            let mut state = self.selection.borrow_mut();
            let changed = state.range.is_some();
            state.anchor = None;
            state.range = None;
            return changed;
        }
        let line_count = i64::try_from(self.content.split('\n').count()).unwrap_or(i64::MAX);
        let scroll = i64::from(view.scroll_offset());
        let anchor_row = i64::from(selection.anchor_y) + scroll;
        let focus_row = i64::from(selection.focus_y) + scroll;
        if (anchor_row < 0 && focus_row < 0)
            || (anchor_row >= line_count && focus_row >= line_count)
        {
            let mut state = self.selection.borrow_mut();
            let changed = state.range.is_some();
            state.anchor = None;
            state.range = None;
            return changed;
        }
        let anchor = {
            let state = self.selection.borrow();
            match state.anchor {
                Some(anchor) if !force_start && !selection.is_start => anchor,
                _ => self.selection_offset_in(view, selection.anchor_x, selection.anchor_y),
            }
        };
        let focus = self.selection_offset_in(view, selection.focus_x, selection.focus_y);
        let range = self.selection_range_for_behavior(anchor, focus, selection.behavior);
        let mut state = self.selection.borrow_mut();
        let changed = state.range != range;
        state.anchor = Some(anchor);
        state.range = range;
        changed
    }

    pub(super) fn code_on_selection_changed(
        &mut self,
        selection: Option<&LocalSelectionBounds>,
    ) -> bool {
        let selection = selection.filter(|_| self.selection_supported());
        let Some(selection) = selection else {
            let dropped = self.selection.borrow_mut().take();
            if dropped {
                self.mark_dirty();
            }
            return false;
        };
        {
            let mut state = self.selection.borrow_mut();
            state.last_bounds = Some(*selection);
            state.reselect = false;
        }
        let changed = {
            let view = self.view.borrow();
            self.apply_selection_in(&view, *selection, false)
        };
        if changed {
            self.mark_dirty();
        }
        self.code_selection_text().is_some()
    }

    /// Reapply the last local selection after content changed (upstream PR #2081),
    /// and schedule one more pass after the next draw settles viewport/scroll.
    pub(super) fn reapply_selection_after_content_change(&self) {
        let bounds = self.selection.borrow().last_bounds;
        let Some(bounds) = bounds else {
            return;
        };
        if !self.selection_supported() {
            let mut state = self.selection.borrow_mut();
            state.anchor = None;
            state.range = None;
            state.reselect = false;
            return;
        }
        let view = self.view.borrow();
        self.apply_selection_in(&view, bounds, true);
        self.selection.borrow_mut().reselect = true;
    }

    /// Finish a pending post-content-change selection reapplication once
    /// `draw_view` has updated the viewport and clamped scroll offsets.
    pub(super) fn finish_pending_reselect(&self, view: &CodeView) {
        let bounds = {
            let mut state = self.selection.borrow_mut();
            if !state.reselect {
                return;
            }
            state.reselect = false;
            state.last_bounds
        };
        if let Some(bounds) = bounds
            && self.selection_supported_in(view)
        {
            self.apply_selection_in(view, bounds, true);
        }
    }

    pub(super) fn code_selection_text(&self) -> Option<String> {
        let (start, end) = self.selection.borrow().range()?;
        if start >= end {
            return None;
        }
        Some(self.content.chars().skip(start).take(end - start).collect())
    }

    pub(super) fn code_clear_selection(&mut self) {
        if self.selection.borrow_mut().take() {
            self.mark_dirty();
        }
    }

    /// Paint the selected code cells of the drawn rows. The gutter is not
    /// painted.
    pub(super) fn draw_selection(&self, view: &CodeView, buffer: &mut OptimizedBuffer) {
        let Some((start, end)) = self.selection.borrow().range() else {
            return;
        };
        if start >= end || !self.selection_supported_in(view) {
            return;
        }
        let bg = TextBufferRenderable::selection_bg(self).or(self.inherited_selection_bg);
        let fg = TextBufferRenderable::selection_fg(self).or(self.inherited_selection_fg);
        let viewport = view.viewport();
        let gutter = view.gutter_width();
        let content_w = viewport.width.saturating_sub(gutter);
        let scroll_x = view.scroll_x();
        let first_row = usize::try_from(view.scroll_offset()).unwrap_or(usize::MAX);
        let rows = usize::try_from(viewport.height).unwrap_or(usize::MAX);
        let mut line_start = 0_usize;
        for (index, line) in self.content.split('\n').enumerate() {
            let line_chars = line.chars().count();
            let row = index.checked_sub(first_row).filter(|row| *row < rows);
            if let Some(row) = row
                && start < line_start + line_chars
                && end > line_start
            {
                let y = viewport.y + u32::try_from(row).unwrap_or(u32::MAX);
                let align_pad = view.align_padding_for_text(line, content_w);
                for pair in grapheme_columns(view, line).windows(2) {
                    let ((chars, column), (_, next)) = (pair[0], pair[1]);
                    let offset = line_start + chars;
                    if offset < start || offset >= end {
                        continue;
                    }
                    for cell_x in column..next {
                        // Cells scrolled off the left edge are not drawn.
                        let Some(visible) = cell_x.saturating_add(align_pad).checked_sub(scroll_x)
                        else {
                            continue;
                        };
                        if gutter + visible >= viewport.width {
                            break;
                        }
                        if let Some(cell) = buffer.get_mut(viewport.x + gutter + visible, y) {
                            if let Some(bg) = bg {
                                cell.bg = bg;
                                cell.bg_intent = crate::cell::CellColorIntent::Rgba;
                                if let Some(fg) = fg {
                                    cell.fg = fg;
                                    cell.fg_intent = crate::cell::CellColorIntent::Rgba;
                                }
                            } else {
                                cell.attributes |= TextAttributes::INVERSE;
                            }
                        }
                    }
                }
            }
            line_start = line_start.saturating_add(line_chars).saturating_add(1);
        }
    }
}

//! Viewport, line layout and measurement queries on [`EditorView`], and the
//! upstream offset names on [`Viewport`].
//!
//! Upstream `EditorView.getViewport`, `getLineInfo` and
//! `measureForDimensions`, and `Viewport.offsetX` and `offsetY`.

use super::EditorView;
use crate::text::{EditCursorFlags, LineInfo, TextMeasure, Viewport, WrapMode};

impl Viewport {
    /// Create a viewport using upstream's offset parameter names (`offsetX`,
    /// `offsetY`, `width`, `height`).
    #[must_use]
    pub const fn from_offsets(offset_x: u32, offset_y: u32, width: u32, height: u32) -> Self {
        Self {
            x: offset_x,
            y: offset_y,
            width,
            height,
        }
    }

    /// Return a copy of this viewport with updated `width` and `height`.
    #[must_use]
    pub const fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Return `(width, height)` in cells.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The horizontal offset, upstream `offsetX`; the same value as the
    /// public `x` field.
    #[must_use]
    pub const fn offset_x(&self) -> u32 {
        self.x
    }

    /// The vertical offset, upstream `offsetY`; the same value as the public
    /// `y` field.
    #[must_use]
    pub const fn offset_y(&self) -> u32 {
        self.y
    }
}

impl EditorView {
    /// Update only the stored viewport's width and height while preserving its
    /// offsets, matching upstream `EditorView.setViewportSize`.
    ///
    /// When no viewport has been set yet, creates one anchored at the current
    /// scroll offsets.
    pub fn set_viewport_size(&mut self, width: u32, height: u32) {
        self.settle_stored_viewport();
        let updated = self.viewport.map_or_else(
            || Viewport::new(self.scroll_x.get(), self.scroll_y.get(), width, height),
            |vp| vp.with_size(width, height),
        );
        self.viewport = Some(updated);
        self.follow_pending.set(true);
    }

    /// Set the viewport rectangle and scroll offsets, optionally moving the
    /// cursor inside the visible viewport to match upstream
    /// `EditorView.setViewport(x, y, width, height, moveCursor)`.
    ///
    /// - Sets the stored viewport to `viewport` and updates the editor's scroll
    ///   offsets to `(viewport.offset_x(), viewport.offset_y())`.
    /// - Clears any deferred cursor-follow scroll so this explicit placement is
    ///   preserved on subsequent reads and renders.
    /// - When `move_cursor` is `true`, moves the cursor into the visible
    ///   viewport bounds (vertically via [`make_cursor_visible`](Self::make_cursor_visible)
    ///   and horizontally when unwrapped) if it fell outside; when `false`, the
    ///   cursor stays where it is.
    pub fn set_viewport_with_cursor_move(&mut self, viewport: Viewport, move_cursor: bool) {
        self.viewport = Some(viewport);
        self.scroll_x.set(viewport.offset_x());
        self.scroll_y.set(viewport.offset_y());
        self.follow_pending.set(false);
        if !move_cursor {
            return;
        }
        self.make_cursor_visible(viewport.width, viewport.height);
        if self.wrap_mode == WrapMode::None
            && viewport.width > 0
            && viewport.height > 0
            && !self.edit_buffer.buffer().is_empty()
        {
            self.clamp_cursor_horizontally_to_viewport(viewport.width, viewport.height);
        }
    }

    /// Keep the cursor inside the horizontal viewport span `[scroll_x, scroll_x + text_width)`
    /// in unwrapped mode without changing the viewport scroll offsets.
    fn clamp_cursor_horizontally_to_viewport(&mut self, viewport_width: u32, viewport_height: u32) {
        let text_width = viewport_width.saturating_sub(self.gutter_width());
        if text_width == 0 {
            return;
        }
        let cursor = self.edit_buffer.cursor();
        let byte_offset = self.edit_buffer.buffer().rope().char_to_byte(cursor.offset);
        let left = self.scroll_x.get() as usize;
        let right = left.saturating_add(text_width as usize);
        let target_offset = self.with_virtual_lines(text_width, viewport_height, |vlines| {
            if vlines.is_empty() {
                return None;
            }
            let vline_idx = Self::find_vline_index(vlines, byte_offset);
            let vline = &vlines[vline_idx];
            let current_col = self.visual_col_in_vline(vline, cursor.offset);
            if current_col >= left && current_col < right {
                return None;
            }
            let target_col = if current_col < left {
                left
            } else {
                right.saturating_sub(1)
            };
            Some(self.offset_at_cell_in_vline(vline, target_col))
        });
        let Some(target_offset) = target_offset else {
            return;
        };
        if self.selected_range().is_some() {
            self.edit_buffer.set_cursor_by_offset_raw(target_offset);
        } else {
            self.edit_buffer
                .set_cursor_by_offset_with_flags(target_offset, EditCursorFlags::KEEP_OUTSIDE);
        }
    }
    /// The viewport set by [`set_viewport`](Self::set_viewport), or `None`
    /// before one is set. Upstream `getViewport`.
    #[must_use]
    pub fn viewport(&self) -> Option<Viewport> {
        self.settle_stored_viewport();
        self.viewport
    }

    /// Line layout of the text for a viewport of the given size, with the
    /// editor's wrap mode. Upstream `getLineInfo`.
    ///
    /// With line numbers on, the text wraps at the width left after the
    /// gutter, as [`render_to`](Self::render_to) and
    /// [`virtual_line_count`](Self::virtual_line_count) do.
    #[must_use]
    pub fn line_info(&self, viewport_width: u32, viewport_height: u32) -> LineInfo {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        let text_width = viewport_width.saturating_sub(self.gutter_width());
        self.with_cached_view(
            text_width,
            viewport_height,
            crate::text::TextBufferView::line_info,
        )
    }

    /// Line count and widest line of the text for the given size, with the
    /// editor's wrap mode. Upstream `measureForDimensions`.
    ///
    /// With line numbers on, the text wraps at the width left after the
    /// gutter, and the widest line excludes the gutter.
    #[must_use]
    pub fn measure_for_dimensions(&self, width: u32, height: u32) -> TextMeasure {
        self.settle_deferred_scroll(width, height);
        let text_width = width.saturating_sub(self.gutter_width());
        self.with_cached_view(text_width, height, |view| {
            view.measure_for_dimensions(text_width, height)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::text::{EditBuffer, EditorView, WrapMode};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn editor(text: &str, wrap: WrapMode) -> EditorView {
        let mut view = EditorView::new(EditBuffer::with_text(text));
        view.set_wrap_mode(wrap);
        view
    }

    #[test]
    fn viewport_is_none_until_set_then_reports_offsets_and_size() -> TestResult {
        assert!(EditorView::empty().viewport().is_none());

        let mut view = EditorView::empty();
        view.set_viewport(2, 3, 10, 4);
        let viewport = view.viewport().ok_or("viewport not stored")?;
        assert_eq!(viewport.width, 10);
        assert_eq!(viewport.height, 4);
        assert_eq!(viewport.offset_x(), 2);
        assert_eq!(viewport.offset_y(), 3);
        Ok(())
    }

    #[test]
    fn line_info_wraps_by_char_at_the_given_width() -> TestResult {
        let info = editor("abcdefgh", WrapMode::Char).line_info(3, 10);
        assert_eq!(info.virtual_line_count(), 3);
        assert_eq!(info.starts, vec![0, 3, 6]);
        assert_eq!(info.widths, vec![3, 3, 2]);
        assert_eq!(info.wraps, vec![false, true, true]);
        Ok(())
    }

    #[test]
    fn line_info_without_wrap_keeps_one_line() -> TestResult {
        let info = editor("abcdefgh", WrapMode::None).line_info(3, 10);
        assert_eq!(info.virtual_line_count(), 1);
        assert_eq!(info.widths, vec![8]);
        assert_eq!(info.sources, vec![0]);
        assert_eq!(info.max_width, 8);
        Ok(())
    }

    #[test]
    fn measure_for_dimensions_counts_lines_and_widest_line() -> TestResult {
        let wrapped = editor("abcdefgh", WrapMode::Char).measure_for_dimensions(3, 10);
        assert_eq!(wrapped.line_count, 3);
        assert_eq!(wrapped.max_width, 3);

        let unwrapped = editor("abcdefgh", WrapMode::None).measure_for_dimensions(3, 10);
        assert_eq!(unwrapped.line_count, 1);
        assert_eq!(unwrapped.max_width, 8);
        Ok(())
    }

    #[test]
    fn set_viewport_with_cursor_move_clamps_cursor_when_requested_and_leaves_it_when_false()
    -> TestResult {
        use crate::text::Viewport;

        let lines: Vec<String> = (0..12).map(|i| format!("line-{i:02}-abcdefghij")).collect();
        let text = lines.join("\n");
        let mut view = editor(&text, WrapMode::None);
        view.set_scroll_margin(0.0);

        // Negative control: move_cursor = false updates viewport and scroll without moving cursor.
        let shifted = Viewport::from_offsets(4, 5, 6, 4);
        view.set_viewport_with_cursor_move(shifted, false);
        assert_eq!(view.viewport(), Some(shifted));
        assert_eq!(view.scroll(), (4, 5));
        assert_eq!(view.edit_buffer().cursor().row, 0);
        assert_eq!(view.edit_buffer().cursor().col, 0);

        // move_cursor = true moves cursor both vertically into [5, 9) and horizontally into [4, 10).
        view.set_viewport_with_cursor_move(shifted, true);
        let cursor = view.edit_buffer().cursor();
        assert_eq!(cursor.row, 5);
        assert_eq!(cursor.col, 4);

        // Negative control: when cursor is already inside the viewport, move_cursor = true is a no-op.
        view.set_viewport_with_cursor_move(Viewport::from_offsets(2, 4, 8, 4), true);
        assert_eq!(view.edit_buffer().cursor(), cursor);

        // Moving viewport left of the cursor pulls the cursor back inside [0, 3).
        view.set_viewport_with_cursor_move(Viewport::from_offsets(0, 5, 3, 4), true);
        assert_eq!(view.edit_buffer().cursor().row, 5);
        assert_eq!(view.edit_buffer().cursor().col, 2);
        Ok(())
    }

    #[test]
    fn set_viewport_size_preserves_offsets_and_viewport_helpers_match() -> TestResult {
        use crate::text::Viewport;

        let mut view = EditorView::empty();
        view.set_viewport_size(12, 5);
        assert_eq!(view.viewport(), Some(Viewport::from_offsets(0, 0, 12, 5)));

        view.set_viewport(3, 4, 12, 5);
        view.set_viewport_size(20, 8);
        let vp = view.viewport().ok_or("viewport missing after resize")?;
        assert_eq!(vp.offset_x(), 3);
        assert_eq!(vp.offset_y(), 4);
        assert_eq!(vp.size(), (20, 8));
        Ok(())
    }
}

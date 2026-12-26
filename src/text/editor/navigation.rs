use super::{Align, EditorView, VisualCursor, WrapMode};

impl EditorView {
    /// Get the start of the current visual line.
    ///
    /// In wrapped mode, returns the start of the current wrapped segment.
    /// In non-wrapped mode, returns the start of the logical line.
    #[must_use]
    pub fn get_visual_sol(&self, viewport_width: u32, viewport_height: u32) -> usize {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        if self.wrap_mode == WrapMode::None {
            let cursor = self.edit_buffer.cursor();
            return self.edit_buffer.buffer().rope().line_to_char(cursor.row);
        }

        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        let cursor = self.edit_buffer.cursor();
        let byte_offset = self.edit_buffer.buffer().rope().char_to_byte(cursor.offset);

        let byte_start = self.with_virtual_lines(text_width, viewport_height, |vlines| {
            let idx = Self::find_vline_index(vlines, byte_offset);
            vlines.get(idx).map(|vline| vline.byte_start)
        });
        if let Some(byte_start) = byte_start {
            return self.edit_buffer.buffer().rope().byte_to_char(byte_start);
        }

        cursor.offset
    }

    /// Get the end of the current visual line.
    ///
    /// In wrapped mode, returns the end of the current wrapped segment.
    /// In non-wrapped mode, returns the end of the logical line (before newline).
    #[must_use]
    pub fn get_visual_eol(&self, viewport_width: u32, viewport_height: u32) -> usize {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        if self.wrap_mode == WrapMode::None {
            return self.edit_buffer.get_eol();
        }

        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        let cursor = self.edit_buffer.cursor();
        let byte_offset = self.edit_buffer.buffer().rope().char_to_byte(cursor.offset);

        let byte_end = self.with_virtual_lines(text_width, viewport_height, |vlines| {
            let idx = Self::find_vline_index(vlines, byte_offset);
            let vline = vlines.get(idx)?;
            if let Some(next) = vlines.get(idx + 1)
                && next.source_line == vline.source_line
            {
                Some(next.byte_start.max(vline.byte_end))
            } else {
                Some(vline.byte_end)
            }
        });
        if let Some(byte_end) = byte_end {
            return self.edit_buffer.buffer().rope().byte_to_char(byte_end);
        }

        cursor.offset
    }

    /// Move cursor to start of visual line.
    pub fn move_to_visual_sol(&mut self, viewport_width: u32, viewport_height: u32) {
        let sol = self.get_visual_sol(viewport_width, viewport_height);
        if self.selected_range().is_some() {
            self.edit_buffer.set_cursor_by_offset_raw(sol);
        } else {
            self.edit_buffer
                .set_cursor_by_offset_with_flags(sol, crate::text::EditCursorFlags::KEEP_OUTSIDE);
        }
        self.follow_pending.set(true);
    }

    /// Move cursor to end of visual line.
    pub fn move_to_visual_eol(&mut self, viewport_width: u32, viewport_height: u32) {
        let eol = self.get_visual_eol(viewport_width, viewport_height);
        if self.selected_range().is_some() {
            self.edit_buffer.set_cursor_by_offset_raw(eol);
        } else {
            self.edit_buffer
                .set_cursor_by_offset_with_flags(eol, crate::text::EditCursorFlags::KEEP_OUTSIDE);
        }
        self.follow_pending.set(true);
    }

    /// The number of virtual lines for a given viewport size.
    ///
    /// This counts the rows after wrapping, as upstream's
    /// `getVirtualLineCount` does.
    #[must_use]
    pub fn virtual_line_count(&self, viewport_width: u32, viewport_height: u32) -> usize {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        self.with_cached_view(text_width, viewport_height, |view| {
            view.virtual_line_count()
        })
    }

    /// Get visual cursor info for a given viewport size.
    #[must_use]
    pub fn visual_cursor(&self, viewport_width: u32, viewport_height: u32) -> VisualCursor {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        let cursor = self.edit_buffer.cursor();
        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        // Width-aware in both wrap modes.
        let (visual_row, visual_col) = self.with_cached_view(text_width, viewport_height, |view| {
            view.visual_position_for_offset(cursor.offset)
        });

        VisualCursor {
            visual_row,
            visual_col,
            logical_row: cursor.row as u32,
            logical_col: cursor.col as u32,
            offset: cursor.offset as u32,
        }
    }

    /// Map a screen cell to a character offset in the buffer.
    ///
    /// This is the inverse of the offset-to-visual-position mapping used to
    /// draw the cursor, and it is what turns a mouse position into something
    /// the buffer understands.
    ///
    /// `cell_x` and `cell_y` are relative to the top-left corner of the view,
    /// so when line numbers are on the gutter occupies the first
    /// [`gutter_width`](Self::gutter_width) columns. Scroll position is
    /// applied, so the caller passes the cell it sees on screen.
    ///
    /// Edge cases:
    ///
    /// - A cell inside the line-number gutter returns `None`; there is no text
    ///   there, and the caller usually wants to act on the line rather than
    ///   place a cursor.
    /// - A cell past the end of a line returns the end of that line, before
    ///   the newline.
    /// - A cell below the last line returns a position on the last line.
    /// - A cell on the second column of a wide (CJK) grapheme returns the
    ///   start of that grapheme, never an offset that would split it.
    #[must_use]
    pub fn offset_at_cell(
        &self,
        cell_x: u32,
        cell_y: u32,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<usize> {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        let gutter_width = self.gutter_width();
        if cell_x < gutter_width {
            return None;
        }

        let text_width = viewport_width.saturating_sub(gutter_width);
        // A wrapped view has no horizontal scroll (see `scroll_to_cursor`), so
        // the screen column is the visual column there.
        let scroll_x = if self.wrap_mode == WrapMode::None {
            self.scroll_x.get()
        } else {
            0
        };
        // The scroll position can sit near `u32::MAX` (a width override can
        // push `scroll_x` that far), so the absolute position saturates
        // instead of overflowing.
        let visual_row = cell_y.saturating_add(self.scroll_y.get()) as usize;

        Some(
            self.with_virtual_lines(text_width, viewport_height, |vlines| {
                if vlines.is_empty() {
                    return 0;
                }
                let vline_idx = visual_row.min(vlines.len() - 1);
                let vline = &vlines[vline_idx];
                let align_pad = self.line_alignment_pad(vline.painted_width(), text_width);
                let indent_pad = u32::try_from(vline.pad_cols).unwrap_or(u32::MAX);
                let target_col = (cell_x - gutter_width)
                    .saturating_add(scroll_x)
                    .saturating_sub(align_pad)
                    .saturating_sub(indent_pad) as usize;
                self.offset_at_cell_in_vline(vline, target_col)
            }),
        )
    }

    pub(super) fn line_alignment_pad(&self, line_width: usize, viewport_width: u32) -> u32 {
        let line_width = u32::try_from(line_width).unwrap_or(u32::MAX);
        let spare = viewport_width.saturating_sub(line_width);
        match self.text_align {
            Align::Start => 0,
            Align::Center => spare / 2,
            Align::End => spare,
        }
    }

    /// Calculate gutter width for line numbers.
    #[must_use]
    pub fn gutter_width(&self) -> u32 {
        if !self.line_numbers {
            return 0;
        }

        let line_count = self.edit_buffer.buffer().len_lines().max(1);
        let digits = line_count.ilog10() + 1;
        digits + 2 // digit count + padding
    }
}

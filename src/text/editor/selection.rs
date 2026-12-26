use super::{
    EditorView, Extmark, ExtmarkSet, Selection, SelectionBehavior, SelectionOccupancy,
    cell_selection_end,
};

impl EditorView {
    /// Set a coordinate selection and expand it according to `behavior`.
    pub fn set_local_selection_with_behavior(
        &mut self,
        anchor: (i32, i32),
        focus: (i32, i32),
        behavior: SelectionBehavior,
        viewport_width: u32,
        viewport_height: u32,
    ) -> bool {
        let Some((anchor_offset, focus_offset)) =
            self.local_selection_endpoints(anchor, focus, viewport_width, viewport_height)
        else {
            let had_selection = self.selection.is_some();
            self.clear_selection();
            return had_selection;
        };
        let Some((start, end)) = self.selection_range_for(anchor_offset, focus_offset, behavior)
        else {
            let had_selection = self.selection.is_some();
            self.clear_selection();
            return had_selection;
        };
        let changed = self.local_selection_behavior != behavior
            || self
                .selection
                .is_none_or(|selection| selection.start != start || selection.end != end);
        self.local_selection_endpoints = Some((anchor_offset, focus_offset));
        self.local_selection_behavior = behavior;
        self.selection = Some(Selection::new(start, end, self.selection_style));
        self.edit_buffer.set_cursor_by_offset_raw(focus_offset);
        if start == end {
            self.edit_buffer.keep_cursor_outside(0);
        }
        self.follow_pending.set(true);
        changed
    }

    /// Update only the focus of an existing coordinate selection.
    pub fn update_local_selection_focus(
        &mut self,
        focus: (i32, i32),
        behavior: SelectionBehavior,
        viewport_width: u32,
        viewport_height: u32,
    ) -> bool {
        let Some((anchor, _)) = self.local_selection_endpoints else {
            return self.set_local_selection_with_behavior(
                focus,
                focus,
                behavior,
                viewport_width,
                viewport_height,
            );
        };
        let Some(focus_offset) =
            self.local_selection_offset(focus.0, focus.1, viewport_width, viewport_height)
        else {
            return false;
        };
        let Some((start, end)) = self.selection_range_for(anchor, focus_offset, behavior) else {
            return false;
        };
        let changed = self
            .selection
            .is_none_or(|selection| selection.start != start || selection.end != end);
        self.local_selection_endpoints = Some((anchor, focus_offset));
        self.local_selection_behavior = behavior;
        self.selection = Some(Selection::new(start, end, self.selection_style));
        self.edit_buffer.set_cursor_by_offset_raw(focus_offset);
        if start == end {
            self.edit_buffer.keep_cursor_outside(0);
        }
        self.follow_pending.set(true);
        changed
    }

    /// Start a new selection at current cursor position.
    pub fn start_selection(&mut self) {
        let offset = self.edit_buffer.cursor().offset;
        self.local_selection_endpoints = None;
        self.selection = Some(Selection::new(offset, offset, self.selection_style));
    }

    /// Extend selection to current cursor position.
    ///
    /// If no selection exists, starts a new selection at the cursor.
    pub fn extend_selection_to_cursor(&mut self) {
        self.local_selection_endpoints = None;
        if let Some(sel) = &mut self.selection {
            sel.end = self.edit_buffer.cursor().offset;
        } else {
            self.start_selection();
        }
    }

    /// Get the selected text, if any.
    ///
    /// Returns the text between selection start and end, regardless of direction.
    /// Returns `None` if there is no selection or if the selection is empty.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.effective_selection(self.selection?);
        let (start, end) = (sel.start.min(sel.end), sel.start.max(sel.end));
        if start == end {
            return None; // Empty selection
        }
        Some(
            self.edit_buffer
                .buffer()
                .rope()
                .slice(start..end)
                .to_string(),
        )
    }

    /// The selected character range, normalized and expanded as
    /// [`selected_text`](Self::selected_text) reads it, or `None` when
    /// nothing is selected.
    #[must_use]
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        let sel = self.effective_selection(self.selection?);
        let (start, end) = (sel.start.min(sel.end), sel.start.max(sel.end));
        (start != end).then_some((start, end))
    }

    pub(super) fn effective_selection(&self, selection: Selection) -> Selection {
        let mut selection = selection.normalized();
        if selection.is_empty()
            || self.local_selection_endpoints.is_some()
            || self.selection_occupancy == SelectionOccupancy::Boundary
        {
            return selection;
        }

        selection.end = cell_selection_end(self.edit_buffer.buffer(), selection.end);
        selection
    }

    /// Select the word at a character offset (the double-click action).
    ///
    /// Sets the selection to the word and moves the cursor to its end, so a
    /// following shift-click or typed replacement behaves as it would after a
    /// drag selection. Returns the selected range, or `None` when the offset is
    /// not on a word, in which case the selection is left alone.
    pub fn select_word_at_offset(&mut self, offset: usize) -> Option<(usize, usize)> {
        let (start, end) = self.edit_buffer.word_range_at(offset)?;
        self.set_selection(start, end);
        self.edit_buffer.set_cursor_by_offset_raw(end);
        self.follow_pending.set(true);
        Some((start, end))
    }

    /// Select the line at a character offset (the triple-click action).
    ///
    /// The line terminator is excluded; see
    /// [`EditBuffer::line_range_at`](crate::text::EditBuffer::line_range_at).
    pub fn select_line_at_offset(&mut self, offset: usize) -> (usize, usize) {
        let (start, end) = self.edit_buffer.line_range_at(offset);
        self.set_selection(start, end);
        self.edit_buffer.set_cursor_by_offset_raw(end);
        self.follow_pending.set(true);
        (start, end)
    }

    /// Select the word under a screen cell.
    ///
    /// Returns `None` when the cell is in the line-number gutter or does not
    /// land on a word. See [`Self::offset_at_cell`] for how the cell is mapped.
    pub fn select_word_at_cell(
        &mut self,
        cell_x: u32,
        cell_y: u32,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<(usize, usize)> {
        let offset = self.offset_at_cell(cell_x, cell_y, viewport_width, viewport_height)?;
        self.select_word_at_offset(offset)
    }

    /// Select the line under a screen cell.
    ///
    /// Returns `None` when the cell is in the line-number gutter.
    pub fn select_line_at_cell(
        &mut self,
        cell_x: u32,
        cell_y: u32,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<(usize, usize)> {
        let offset = self.offset_at_cell(cell_x, cell_y, viewport_width, viewport_height)?;
        Some(self.select_line_at_offset(offset))
    }

    /// Return the extmark covering a character offset, or `None`.
    ///
    /// Extmark columns are uninterpreted integers, so this lookup has to pick
    /// a unit: it reads them as character columns within their logical line,
    /// which is the unit [`Self::offset_at_cell`] produces. Marks anchored in
    /// byte or display columns will not line up.
    ///
    /// Overlapping marks resolve by [`ExtmarkSet::mark_at`], and a mark with a
    /// zero span covers nothing.
    #[must_use]
    pub fn extmark_at_offset<'m>(
        &self,
        marks: &'m ExtmarkSet,
        offset: usize,
    ) -> Option<&'m Extmark> {
        let rope = self.edit_buffer.buffer().rope();
        let offset = offset.min(rope.len_chars());
        let line = rope.char_to_line(offset);
        marks.mark_at(line, offset - rope.line_to_char(line))
    }

    /// Return the extmark under a screen cell, or `None`.
    ///
    /// This is the click lookup: it maps the cell to a text offset with
    /// [`Self::offset_at_cell`], so a click in the line-number gutter finds
    /// nothing, a click past the end of a line looks at the line end, and a
    /// click on the second column of a wide grapheme looks at that grapheme's
    /// start. The mark set is the caller's, because drawing extmarks is the
    /// caller's job too.
    #[must_use]
    pub fn extmark_at_cell<'m>(
        &self,
        marks: &'m ExtmarkSet,
        cell_x: u32,
        cell_y: u32,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<&'m Extmark> {
        let offset = self.offset_at_cell(cell_x, cell_y, viewport_width, viewport_height)?;
        self.extmark_at_offset(marks, offset)
    }
}

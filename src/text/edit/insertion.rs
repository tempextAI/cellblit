use super::{Cursor, EditBuffer, EditCursorFlags, EditOp};

impl EditBuffer {
    /// Insert text at cursor.
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)). Inserting `""` changes nothing and reports
    /// nothing.
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        // Typing at a line start lands after leading zero-width text so a
        // letter does not join a leading combining mark or ZWJ; an insert that
        // introduces a line break stays before it so the moved line keeps its
        // leading zero-width text (upstream PR #2193).
        let offset = if text.contains(['\n', '\r']) {
            self.cursor.offset
        } else {
            self.cursor.offset + self.line_start_zero_width_len(self.cursor.offset)
        };
        if !self.marks.is_empty() {
            self.history.snapshot_marks_if_new_group(&self.marks);
        }
        let inserted_chars = text.chars().count();
        self.buffer.rope_mut().insert(offset, text);
        let line_delta = text.bytes().filter(|&b| b == b'\n').count();
        let start_row = self.cursor.row;
        self.buffer.mark_lines_spliced(start_row, 0, line_delta);
        self.history.push(EditOp::Insert {
            offset,
            text: text.to_string(),
        });
        if !self.marks.is_empty() {
            self.adjust_marks_after_insert(offset, inserted_chars);
        }

        self.cursor.offset = offset + inserted_chars;
        self.update_cursor_position();
        self.edited();
    }

    /// Delete the grapheme before the cursor, or the entire virtual (atomic)
    /// extmark ending at the cursor (GH #80 / upstream PRs #2094, #2104, #2113).
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)); at the start of the text it changes
    /// nothing and reports nothing.
    pub fn delete_backward(&mut self) {
        self.delete_backward_with_flags(EditCursorFlags::ATOMIC);
    }

    /// Delete the grapheme before the cursor with explicit atomic-mark `flags`.
    pub fn delete_backward_with_flags(&mut self, flags: EditCursorFlags) {
        if self.cursor.offset == 0 {
            return;
        }
        if flags.contains(EditCursorFlags::ATOMIC)
            && !self.marks.is_empty()
            && let Some((_, start, end)) = self.virtual_mark_ending_at(self.cursor.offset)
        {
            self.delete_range_offsets(start, end);
            return;
        }

        if !self.marks.is_empty() {
            self.history.snapshot_marks_if_new_group(&self.marks);
        }
        let (start, end) = self.grapheme_range_at(self.cursor.offset - 1);
        let deleted = self.buffer.rope().slice(start..end).to_string();

        let removed_newlines = deleted.bytes().filter(|&b| b == b'\n').count();
        self.buffer.rope_mut().remove(start..end);
        if removed_newlines > 0 {
            let start_row = self.cursor.row.saturating_sub(removed_newlines);
            self.buffer
                .mark_lines_spliced(start_row, removed_newlines, 0);
        } else {
            self.buffer
                .mark_dirty(self.cursor.row.saturating_sub(1), self.cursor.row + 1); // might affect prev line
        }
        self.history.push(EditOp::Delete {
            offset: start,
            text: deleted,
        });
        if !self.marks.is_empty() {
            self.adjust_marks_after_deletion(start, end - start);
        }

        self.cursor.offset = start;
        self.update_cursor_position();
        self.edited();
    }

    /// Delete the grapheme at the cursor, or the entire virtual (atomic)
    /// extmark starting at the cursor (GH #80 / upstream PRs #2094, #2104, #2113).
    ///
    /// At a line start, a zero-width prefix goes with the next grapheme (see
    /// [`move_right`](Self::move_right)); a line break is never taken with it.
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)); at the end of the text it changes
    /// nothing and reports nothing.
    pub fn delete_forward(&mut self) {
        self.delete_forward_with_flags(EditCursorFlags::ATOMIC);
    }

    /// Delete the grapheme at the cursor with explicit atomic-mark `flags`.
    pub fn delete_forward_with_flags(&mut self, flags: EditCursorFlags) {
        if self.cursor.offset >= self.buffer.len_chars() {
            return;
        }
        if flags.contains(EditCursorFlags::ATOMIC)
            && !self.marks.is_empty()
            && let Some((_, start, end)) = self.virtual_mark_starting_at(self.cursor.offset)
        {
            self.delete_range_offsets(start, end);
            return;
        }

        if !self.marks.is_empty() {
            self.history.snapshot_marks_if_new_group(&self.marks);
        }
        let (start, end) = self.grapheme_range_at(self.cursor.offset);
        let end = match self.line_start_prefix_len(start) {
            0 => end,
            prefix => self.grapheme_range_at(start + prefix).1,
        };
        let deleted = self.buffer.rope().slice(start..end).to_string();

        let removed_newlines = deleted.bytes().filter(|&b| b == b'\n').count();
        self.buffer.rope_mut().remove(start..end);
        self.cursor.offset = start;
        let start_row = self.cursor.row;
        if removed_newlines > 0 {
            self.buffer
                .mark_lines_spliced(start_row, removed_newlines, 0);
        } else {
            self.buffer
                .mark_dirty(start_row, start_row.saturating_add(1));
        }
        self.history.push(EditOp::Delete {
            offset: self.cursor.offset,
            text: deleted,
        });
        if !self.marks.is_empty() {
            self.adjust_marks_after_deletion(start, end - start);
        }

        self.update_cursor_position();
        self.edited();
    }

    /// Delete a range between two cursors.
    pub fn delete_range(&mut self, start: Cursor, end: Cursor) {
        let start_offset = start.offset.min(end.offset);
        let end_offset = start.offset.max(end.offset);
        self.delete_range_offsets(start_offset, end_offset);
    }

    /// Delete a range between character offsets.
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)); an empty range changes nothing and
    /// reports nothing. [`delete_range`](Self::delete_range),
    /// [`delete_line`](Self::delete_line), the word deletes and
    /// [`delete_range_by_coords`](Self::delete_range_by_coords) report through
    /// this method.
    pub fn delete_range_offsets(&mut self, start: usize, end: usize) {
        if start >= end || start >= self.buffer.len_chars() {
            return;
        }
        let end = end.min(self.buffer.len_chars());
        if !self.marks.is_empty() {
            self.history.snapshot_marks_if_new_group(&self.marks);
        }
        let (start_row, end_row, deleted) = {
            let rope = self.buffer.rope();
            let start_row = rope.char_to_line(start);
            let end_row = rope.char_to_line(end.saturating_sub(1));
            let deleted = rope.slice(start..end).to_string();
            (start_row, end_row, deleted)
        };
        let removed_newlines = deleted.bytes().filter(|&b| b == b'\n').count();
        self.buffer.rope_mut().remove(start..end);

        if removed_newlines > 0 {
            self.buffer
                .mark_lines_spliced(start_row, removed_newlines, 0);
        } else {
            self.buffer.mark_dirty(start_row, end_row.saturating_add(1));
        }

        self.history.push(EditOp::Delete {
            offset: start,
            text: deleted,
        });
        if !self.marks.is_empty() {
            self.adjust_marks_after_deletion(start, end - start);
        }
        self.cursor.offset = start;
        self.update_cursor_position();
        self.edited();
    }
}

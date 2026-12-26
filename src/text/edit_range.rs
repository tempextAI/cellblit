//! Range reads and range edits of an [`EditBuffer`] by character offsets and
//! by line and column positions, as upstream's `edit-buffer.ts` has them.

use super::EditBuffer;

impl EditBuffer {
    /// The text between two character offsets, as upstream's `getTextRange`.
    ///
    /// It is empty when `start` is not before `end`. An `end` past the text
    /// stops at the end of the text.
    #[must_use]
    pub fn text_range(&self, start: usize, end: usize) -> String {
        let end = end.min(self.buffer.len_chars());
        if start >= end {
            return String::new();
        }
        self.buffer.rope().slice(start..end).to_string()
    }

    /// The text between two line and column positions, as upstream's
    /// `getTextRangeByCoords`. Columns count characters. A line past the last
    /// one gives the last line, and a column past a line's end gives that end.
    #[must_use]
    pub fn text_range_by_coords(
        &self,
        start_row: usize,
        start_col: usize,
        end_row: usize,
        end_col: usize,
    ) -> String {
        self.text_range(
            self.offset_at(start_row, start_col),
            self.offset_at(end_row, end_col),
        )
    }

    /// The character offset of a line and column position. Columns count
    /// characters. A line past the last one gives the last line, and a column
    /// past the line's end, before its line break, gives that end.
    #[must_use]
    pub(crate) fn offset_at(&self, row: usize, col: usize) -> usize {
        let rope = self.buffer.rope();
        let row = row.min(rope.len_lines().saturating_sub(1));
        let line_start = rope.line_to_char(row);
        let mut line_len = rope.line(row).map_or(0, |line| line.len_chars());
        if let Some(line) = rope.line(row) {
            if line_len > 0 && line.char(line_len - 1) == '\n' {
                line_len -= 1;
            }
            if line_len > 0 && line.char(line_len - 1) == '\r' {
                line_len -= 1;
            }
        }
        line_start + col.min(line_len)
    }

    /// Delete between two line and column positions, as upstream's
    /// `deleteRange`. The positions may come in either order. The cursor goes
    /// to the start of the range.
    pub fn delete_range_by_coords(
        &mut self,
        start_row: usize,
        start_col: usize,
        end_row: usize,
        end_col: usize,
    ) {
        let a = self.offset_at(start_row, start_col);
        let b = self.offset_at(end_row, end_col);
        self.delete_range_offsets(a.min(b), a.max(b));
    }

    /// Replace the whole text as one undo step, as upstream's `replaceText`.
    /// Unlike [`replace_text`](Self::replace_text), the undo history stays.
    /// The cursor goes to the start.
    ///
    /// Reports the cursor and then the content once, for the whole
    /// replacement.
    pub(crate) fn replace_text_undoable(&mut self, text: &str) {
        let was_held = self.events.hold();
        self.commit();
        let len = self.buffer.len_chars();
        self.delete_range_offsets(0, len);
        self.set_cursor_by_offset_raw(0);
        if !text.is_empty() {
            self.insert(text);
        }
        self.commit();
        self.set_cursor_by_offset_raw(0);
        self.events.release(was_held);
        self.edited();
    }
}

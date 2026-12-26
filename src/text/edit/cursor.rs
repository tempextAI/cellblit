use super::{
    Cursor, CursorPosition, EditBuffer, EditCursorFlags, HighlightedBuffer, History, TextBuffer,
    editor_text, events,
};

impl EditBuffer {
    /// Create a new empty edit buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an edit buffer with initial text.
    #[must_use]
    pub fn with_text(text: &str) -> Self {
        Self {
            buffer: editor_text(TextBuffer::with_text(text)),
            cursor: Cursor::start(),
            history: History::new(),
            marks: Vec::new(),
            next_mark_id: 1,
            owns_mark_highlights: false,
            vertical_goal: None,
            events: events::EditEvents::default(),
        }
    }

    /// Create an edit buffer with a custom maximum undo history depth.
    ///
    /// The default is 1000 undo groups. Set a lower value for memory-constrained
    /// environments or a higher value for documents that need extensive undo history.
    #[must_use]
    pub fn with_max_history_depth(max_depth: usize) -> Self {
        Self {
            buffer: editor_text(TextBuffer::new()),
            cursor: Cursor::start(),
            history: History::with_max_depth(max_depth),
            marks: Vec::new(),
            next_mark_id: 1,
            owns_mark_highlights: false,
            vertical_goal: None,
            events: events::EditEvents::default(),
        }
    }

    /// Set the maximum undo history depth.
    ///
    /// If the current history exceeds the new depth, oldest entries will be
    /// pruned on the next commit.
    pub fn set_max_history_depth(&mut self, max_depth: usize) {
        self.history.max_depth = max_depth;
    }

    /// Get the current maximum undo history depth.
    #[must_use]
    pub fn max_history_depth(&self) -> usize {
        self.history.max_depth
    }

    /// Get the underlying text buffer.
    #[must_use]
    pub fn buffer(&self) -> &TextBuffer {
        self.buffer.buffer()
    }

    /// Get the full text content.
    #[must_use]
    pub fn text(&self) -> String {
        self.buffer.buffer().to_string()
    }

    /// Replace the entire text, resetting cursor and history.
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)) on every call, even when the new text
    /// equals the old one.
    pub fn set_text(&mut self, text: &str) {
        self.buffer.set_text(text);
        self.cursor = Cursor::start();
        self.history.clear();
        if !self.marks.is_empty() || self.owns_mark_highlights {
            self.marks.clear();
            self.sync_mark_highlights();
        }
        self.update_cursor_position();
        self.edited();
    }

    /// Get mutable access to the text buffer.
    pub fn buffer_mut(&mut self) -> &mut TextBuffer {
        self.buffer.buffer_mut()
    }

    /// Get the highlighted buffer.
    #[must_use]
    pub fn highlighted_buffer(&self) -> &HighlightedBuffer {
        &self.buffer
    }

    /// Get mutable access to the highlighted buffer.
    pub fn highlighted_buffer_mut(&mut self) -> &mut HighlightedBuffer {
        &mut self.buffer
    }

    /// Get the current cursor position.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// Set the cursor position.
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn set_cursor(&mut self, cursor: Cursor) {
        let before = self.cursor;
        self.cursor = cursor;
        self.clamp_cursor();
        self.cursor_moved_from(before);
    }

    /// Set the cursor by character offset.
    ///
    /// When the buffer owns virtual (atomic) extmarks, entering a virtual mark
    /// from outside jumps to its far side (`EditCursorFlags::CURSOR_OFFSET_ATOMIC`,
    /// upstream PR #2113). Use [`set_cursor_by_offset_with_flags`](Self::set_cursor_by_offset_with_flags)
    /// to override that rule.
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn set_cursor_by_offset(&mut self, offset: usize) {
        self.set_cursor_by_offset_with_flags(offset, EditCursorFlags::CURSOR_OFFSET_ATOMIC);
    }

    pub(super) fn set_cursor_by_offset_silent(&mut self, offset: usize) {
        self.cursor.offset = offset.min(self.buffer.len_chars());
        self.update_cursor_position();
    }

    pub(crate) fn set_cursor_by_offset_raw(&mut self, offset: usize) {
        let before = self.cursor;
        self.set_cursor_by_offset_silent(offset);
        self.cursor_moved_from(before);
    }

    /// Get cursor position info.
    #[must_use]
    pub fn get_cursor_position(&self) -> CursorPosition {
        CursorPosition {
            row: self.cursor.row,
            col: self.cursor.col,
            offset: self.cursor.offset,
        }
    }

    /// Move cursor left.
    ///
    /// When the buffer owns virtual (atomic) extmarks, moving left from a
    /// virtual mark's end steps before its start (`EditCursorFlags::ATOMIC`,
    /// upstream PRs #2050, #2113).
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn move_left(&mut self) {
        self.move_left_with_flags(EditCursorFlags::ATOMIC);
    }

    pub(super) fn move_left_offset_only(&mut self) {
        if self.cursor.offset > 0 {
            let mut target = self.grapheme_range_at(self.cursor.offset - 1).0;
            // A zero-width line prefix is not a stop of its own (see
            // `move_right`).
            let line_start = self.line_start_of(target);
            if target > line_start
                && self.zero_width_prefix_len_at(line_start) >= target - line_start
            {
                target = line_start;
            }
            self.cursor.offset = target;
            self.update_cursor_position();
        }
    }

    pub(crate) fn move_left_raw(&mut self) {
        let before = self.cursor;
        self.move_left_offset_only();
        self.cursor_moved_from(before);
    }

    /// Move cursor right.
    ///
    /// At a line start, a zero-width prefix (U+200B, U+FEFF, U+2060, a lone
    /// U+200D, a combining mark with no base) is stepped over together with
    /// the next grapheme, as upstream does since 64fd506e (#1681). Upstream
    /// also applies the rule at the start of each inserted piece of text; the
    /// rope has no such boundary, so only line starts count here.
    ///
    /// When the buffer owns virtual (atomic) extmarks, moving right across a
    /// virtual mark's start jumps to its outer end (`EditCursorFlags::ATOMIC`,
    /// upstream PRs #2050, #2113).
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn move_right(&mut self) {
        self.move_right_with_flags(EditCursorFlags::ATOMIC);
    }

    pub(super) fn move_right_offset_only(&mut self) {
        if self.cursor.offset < self.buffer.len_chars() {
            let from = self.cursor.offset + self.line_start_prefix_len(self.cursor.offset);
            self.cursor.offset = self.grapheme_range_at(from).1;
            self.update_cursor_position();
        }
    }

    pub(crate) fn move_right_raw(&mut self) {
        let before = self.cursor;
        self.move_right_offset_only();
        self.cursor_moved_from(before);
    }

    /// Move cursor up.
    ///
    /// The cursor keeps its display column and lands on the start of the
    /// grapheme under it, as upstream does since 07225659 (#1596).
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)). Upstream does
    /// not show whether its buffer-level vertical move reports; this one
    /// does. The visual moves of [`EditorView`](crate::text::EditorView) set
    /// the cursor of its buffer through this type, so they report here too
    /// when that buffer has a callback, although upstream's view writes the
    /// cursor without the edit-buffer event.
    pub fn move_up(&mut self) {
        let before = self.cursor;
        if self.cursor.row > 0 {
            self.move_to_row(self.cursor.row - 1);
            if self.has_virtual_marks() {
                self.leave_virtual_mark_silent(None);
            }
        }
        self.cursor_moved_from(before);
    }

    pub(crate) fn move_up_raw(&mut self) {
        let before = self.cursor;
        if self.cursor.row > 0 {
            self.move_to_row(self.cursor.row - 1);
        }
        self.cursor_moved_from(before);
    }

    /// Move cursor down.
    ///
    /// The cursor keeps its display column and lands on the start of the
    /// grapheme under it, as upstream does since 07225659 (#1596).
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)). Upstream does
    /// not show whether its buffer-level vertical move reports; this one
    /// does. The visual moves of [`EditorView`](crate::text::EditorView) set
    /// the cursor of its buffer through this type, so they report here too
    /// when that buffer has a callback, although upstream's view writes the
    /// cursor without the edit-buffer event.
    pub fn move_down(&mut self) {
        let before = self.cursor;
        if self.cursor.row + 1 < self.buffer.len_lines() {
            self.move_to_row(self.cursor.row + 1);
            if self.has_virtual_marks() {
                self.leave_virtual_mark_silent(Some(before.offset));
            }
        }
        self.cursor_moved_from(before);
    }

    pub(crate) fn move_down_raw(&mut self) {
        let before = self.cursor;
        if self.cursor.row + 1 < self.buffer.len_lines() {
            self.move_to_row(self.cursor.row + 1);
        }
        self.cursor_moved_from(before);
    }

    /// The display column the last vertical move aimed for, while the cursor
    /// has not moved since.
    pub(crate) fn vertical_goal_column(&self) -> Option<usize> {
        self.vertical_goal
            .filter(|(offset, _)| *offset == self.cursor.offset)
            .map(|(_, column)| column)
    }

    /// Record `column` as the goal of the vertical move that just placed the
    /// cursor.
    pub(crate) fn set_vertical_goal(&mut self, column: usize) {
        self.vertical_goal = Some((self.cursor.offset, column));
    }

    pub(super) fn move_to_row(&mut self, row: usize) {
        let goal = self
            .vertical_goal_column()
            .unwrap_or_else(|| self.display_column_in_line(self.cursor.offset));
        self.cursor.offset = self.offset_at_display_column(row, goal);
        self.update_cursor_position();
        self.set_vertical_goal(goal);
    }

    /// Display width of `grapheme` starting at display column `column`; a tab
    /// reaches the next tab stop, as the view draws it.
    pub(super) fn grapheme_columns(&self, grapheme: &str, column: usize) -> usize {
        if grapheme == "\t" {
            let tab_width = usize::from(self.buffer().tab_width().max(1));
            tab_width - column % tab_width
        } else {
            crate::text::view::cluster_width(
                grapheme,
                self.buffer().width_method(),
                self.buffer().control_notation(),
            )
        }
    }

    /// The display column of `offset` within its logical line.
    pub(super) fn display_column_in_line(&self, offset: usize) -> usize {
        let rope = self.buffer.rope();
        let row = rope.inner().char_to_line(offset.min(rope.len_chars()));
        let line_start = rope.line_to_char(row);
        let text = rope.slice(line_start..offset.max(line_start)).to_string();
        let method = self.buffer().width_method();
        crate::unicode::graphemes_with_method(&text, method).fold(0usize, |column, grapheme| {
            column.saturating_add(self.grapheme_columns(grapheme, column))
        })
    }

    /// The offset in logical line `row` of the grapheme covering display
    /// column `goal`, at its start, or the line's end when the line is
    /// shorter.
    pub(super) fn offset_at_display_column(&self, row: usize, goal: usize) -> usize {
        let rope = self.buffer.rope();
        let line_start = rope.line_to_char(row);
        let Some(line) = rope.line(row) else {
            return line_start;
        };
        let text = line.to_string();
        let content = text.trim_end_matches(['\n', '\r']);
        let method = self.buffer().width_method();
        let mut column = 0usize;
        let mut offset = line_start;
        for grapheme in crate::unicode::graphemes_with_method(content, method) {
            let next = column.saturating_add(self.grapheme_columns(grapheme, column));
            if goal < next {
                return offset;
            }
            column = next;
            offset += grapheme.chars().count();
        }
        offset
    }

    /// Move cursor to start of line.
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn move_to_line_start(&mut self) {
        let before = self.cursor;
        self.cursor.col = 0;
        self.update_cursor_from_row_col();
        self.cursor_moved_from(before);
    }

    /// Move cursor to end of line.
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn move_to_line_end(&mut self) {
        let before = self.cursor;
        if let Some(line) = self.buffer.line(self.cursor.row) {
            self.cursor.col = line.trim_end_matches(['\r', '\n']).chars().count();
            self.update_cursor_from_row_col();
        }
        self.cursor_moved_from(before);
    }

    /// Move to specific row and display column, landing after any zero-width
    /// characters at that column boundary (upstream PR #2185).
    ///
    /// At `column == 0`, this intentionally lands after any leading zero-width
    /// characters on the row; use [`move_to_line_start`](Self::move_to_line_start)
    /// or [`set_cursor_by_offset`](Self::set_cursor_by_offset) to position at
    /// character offset 0 before leading zero-width marks.
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn set_cursor_by_display_column(&mut self, row: usize, column: usize) {
        let row = row.min(self.buffer.len_lines().saturating_sub(1));
        let offset = self.offset_at_display_column(row, column);
        self.set_cursor_by_offset_with_flags(offset, EditCursorFlags::KEEP_OUTSIDE);
    }

    /// Move to specific row and column.
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn move_to(&mut self, row: usize, col: usize) {
        let before = self.cursor;
        self.cursor.row = row.min(self.buffer.len_lines().saturating_sub(1));
        self.cursor.col = col;
        self.update_cursor_from_row_col();
        self.cursor_moved_from(before);
    }

    /// Jump to a specific line (start of line).
    ///
    /// Reports the cursor when the cursor ends somewhere else (see
    /// [`set_on_cursor_change`](Self::set_on_cursor_change)).
    pub fn goto_line(&mut self, row: usize) {
        let before = self.cursor;
        let row = row.min(self.buffer.len_lines().saturating_sub(1));
        self.cursor.row = row;
        self.cursor.col = 0;
        self.update_cursor_from_row_col();
        self.cursor_moved_from(before);
    }
}

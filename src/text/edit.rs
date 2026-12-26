//! Editable text buffer with cursor and undo/redo.
//!
//! This module provides [`EditBuffer`], which wraps a [`TextBuffer`] with
//! editing capabilities including cursor movement, text insertion/deletion,
//! and undo/redo history.
//!
//! # Examples
//!
//! ```
//! use cellblit::EditBuffer;
//!
//! let mut buf = EditBuffer::with_text("Hello World");
//!
//! // Move cursor to end of line and delete backward
//! buf.move_to_line_end();
//! buf.delete_backward(); // Removes 'd'
//! buf.commit(); // Create undo checkpoint
//! assert_eq!(buf.text(), "Hello Worl");
//!
//! // Undo restores deleted text
//! buf.undo();
//! assert_eq!(buf.text(), "Hello World");
//! ```

// Iterator patterns are clearer in their current form
#![allow(clippy::while_let_on_iterator)]
// if-let-else is clearer than map_or for complex logic
#![allow(clippy::option_if_let_else)]

use crate::highlight::HighlightedBuffer;
use crate::text::TextBuffer;
use crate::text::extmark_control::EditExtmark;

/// Cursor position in the buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    /// Character offset in the buffer.
    pub offset: usize,
    /// Line number (0-indexed).
    pub row: usize,
    /// Column number (0-indexed).
    pub col: usize,
}

impl Cursor {
    /// Create a new cursor at position.
    #[must_use]
    pub fn new(offset: usize, row: usize, col: usize) -> Self {
        Self { offset, row, col }
    }

    /// Create a cursor at the beginning.
    #[must_use]
    pub fn start() -> Self {
        Self::default()
    }
}

/// Cursor position info with offset and visual column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorPosition {
    /// Line number (0-indexed).
    pub row: usize,
    /// Column in characters from the start of the line (0-indexed).
    pub col: usize,
    /// Character offset in the buffer.
    pub offset: usize,
}

/// Logical cursor coordinates with `u32` fields, matching upstream
/// `LogicalCursor` (`zig.ts:2360`) and mirroring [`VisualCursor`](crate::text::VisualCursor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogicalCursor {
    /// Line number (0-indexed).
    pub row: u32,
    /// Column in characters from the start of the line (0-indexed).
    pub col: u32,
    /// Character offset in the buffer.
    pub offset: u32,
}

impl LogicalCursor {
    /// Create a logical cursor from `u32` coordinates.
    #[must_use]
    pub const fn new(row: u32, col: u32, offset: u32) -> Self {
        Self { row, col, offset }
    }

    /// Read the current logical cursor from an [`EditBuffer`].
    #[must_use]
    pub fn from_edit_buffer(buffer: &EditBuffer) -> Self {
        Self::from(buffer.get_cursor_position())
    }
}

impl From<Cursor> for LogicalCursor {
    fn from(cursor: Cursor) -> Self {
        Self {
            row: u32::try_from(cursor.row).unwrap_or(u32::MAX),
            col: u32::try_from(cursor.col).unwrap_or(u32::MAX),
            offset: u32::try_from(cursor.offset).unwrap_or(u32::MAX),
        }
    }
}

impl From<CursorPosition> for LogicalCursor {
    fn from(pos: CursorPosition) -> Self {
        Self {
            row: u32::try_from(pos.row).unwrap_or(u32::MAX),
            col: u32::try_from(pos.col).unwrap_or(u32::MAX),
            offset: u32::try_from(pos.offset).unwrap_or(u32::MAX),
        }
    }
}

impl From<LogicalCursor> for Cursor {
    fn from(cursor: LogicalCursor) -> Self {
        Self {
            offset: cursor.offset as usize,
            row: cursor.row as usize,
            col: cursor.col as usize,
        }
    }
}

impl From<LogicalCursor> for CursorPosition {
    fn from(cursor: LogicalCursor) -> Self {
        Self {
            row: cursor.row as usize,
            col: cursor.col as usize,
            offset: cursor.offset as usize,
        }
    }
}

/// True for characters that belong to a word.
///
/// The single definition behind word movement, word deletion, and double-click
/// word selection, so all three agree. `is_alphanumeric` accepts Han, kana, and
/// Hangul, so CJK text forms words; `_` is included so `foo_bar` is one word.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

mod history;
use history::{EditOp, History};

/// Text buffer with editing operations, cursor, and undo/redo.
///
/// `EditBuffer` is the primary type for text editing. It tracks cursor
/// position, maintains undo/redo history, and provides operations for:
///
/// - **Cursor movement**: Lines, words, characters, document bounds
/// - **Text editing**: Insert, delete, backspace with cursor tracking
/// - **Line operations**: Duplicate, move, delete lines
/// - **History**: Grouped undo/redo with configurable depth limit
///
/// # History Management
///
/// Edit operations are grouped automatically. Call [`commit`](Self::commit)
/// to force a group boundary (e.g., after a pause in typing). The history depth
/// is bounded (default 1000 groups) to limit memory usage.
pub struct EditBuffer {
    buffer: HighlightedBuffer,
    cursor: Cursor,
    history: History,
    /// Offset-based extmarks owned directly by this edit buffer, maintained in
    /// `(start, id)` order (GH #80 / upstream PRs #2094, #2104).
    marks: Vec<EditExtmark>,
    /// Next monotonic extmark ID (starts at 1, never reused).
    next_mark_id: u64,
    /// Whether the last mark highlight sync added highlights under
    /// `MARK_HIGHLIGHT_REF`.
    owns_mark_highlights: bool,
    /// The display column the last vertical move aimed for, and the offset
    /// that move left the cursor at. The next vertical move keeps the column
    /// only while the cursor still sits at that offset, so any other move or
    /// edit drops it.
    vertical_goal: Option<(usize, usize)>,
    /// The cursor and content callbacks.
    events: events::EditEvents,
}

impl Default for EditBuffer {
    fn default() -> Self {
        Self {
            buffer: editor_text(TextBuffer::new()),
            cursor: Cursor::default(),
            history: History::default(),
            marks: Vec::new(),
            next_mark_id: 1,
            owns_mark_highlights: false,
            vertical_goal: None,
            events: events::EditEvents::default(),
        }
    }
}

/// Wrap `buffer` for editing. An editor shows controls as caret or hex
/// notation, as upstream does for every `EditBuffer` (542275a3), so the
/// cursor can stop on a control and Backspace removes what the user sees.
fn editor_text(mut buffer: TextBuffer) -> HighlightedBuffer {
    buffer.set_control_notation(true);
    HighlightedBuffer::new(buffer)
}

impl EditBuffer {
    /// Update the width method for this buffer while preserving cursor,
    /// selection, extmarks, styled runs, and undo history (GH #83).
    pub fn set_width_method(&mut self, method: crate::unicode::WidthMethod) {
        if self.buffer.buffer().width_method() != method {
            self.buffer.buffer_mut().set_width_method(method);
            self.vertical_goal = None;
        }
    }

    /// Set whether this edit buffer follows the active renderer session's width method.
    pub fn set_follow_session_width(&mut self, follow: bool) {
        self.buffer.buffer_mut().set_follow_session_width(follow);
    }

    /// Whether this edit buffer follows the active renderer session's width method.
    #[must_use]
    pub fn follows_session_width(&self) -> bool {
        self.buffer.buffer().follows_session_width()
    }

    /// Delete the current line (including trailing newline if present).
    pub fn delete_line(&mut self) {
        let line_start = self.buffer.rope().line_to_char(self.cursor.row);
        if let Some(line) = self.buffer.rope().line(self.cursor.row) {
            let line_chars = line.len_chars();
            let line_end = line_start + line_chars;
            self.delete_range_offsets(line_start, line_end);
        }
    }

    /// Duplicate the current line (insert copy below).
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)).
    pub fn duplicate_line(&mut self) {
        let line_start = self.buffer.rope().line_to_char(self.cursor.row);
        if let Some(line) = self.buffer.rope().line(self.cursor.row) {
            let line_text = line.to_string();
            // Insert at the end of the current line
            let insert_pos = line_start + line.len_chars();

            // Build the text to insert:
            // - If original line has newline: insert the line as-is (already ends with \n)
            // - If original line has no newline (last line): prepend \n, don't append
            let text_to_insert = if line_text.ends_with('\n') {
                line_text.clone()
            } else {
                format!("\n{line_text}")
            };

            if !self.marks.is_empty() {
                self.history.snapshot_marks_if_new_group(&self.marks);
            }
            let inserted_chars = text_to_insert.chars().count();
            self.buffer.rope_mut().insert(insert_pos, &text_to_insert);
            self.buffer.mark_lines_spliced(self.cursor.row, 0, 1);

            self.history.push(EditOp::Insert {
                offset: insert_pos,
                text: text_to_insert,
            });
            if !self.marks.is_empty() {
                self.adjust_marks_after_insert(insert_pos, inserted_chars);
            }
            // Move cursor to the duplicated line
            self.cursor.row += 1;
            self.update_cursor_from_row_col();
            self.edited();
        }
    }

    /// Move the current line up (swap with the line above).
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)) once for the whole swap; at the top
    /// it changes nothing and reports nothing.
    pub fn move_line_up(&mut self) {
        if self.cursor.row == 0 {
            return;
        }

        let target_row = self.cursor.row - 1;
        let target_col = self.cursor.col;
        let current_line_start = self.buffer.rope().line_to_char(self.cursor.row);
        let prev_line_start = self.buffer.rope().line_to_char(target_row);

        if let (Some(current_line), Some(prev_line)) = (
            self.buffer.rope().line(self.cursor.row),
            self.buffer.rope().line(target_row),
        ) {
            let current_text = current_line.to_string();
            let prev_text = prev_line.to_string();

            // Delete from start of previous line to end of current line
            let end_pos = current_line_start + current_line.len_chars();
            let was_held = self.events.hold();
            self.delete_range_offsets(prev_line_start, end_pos);
            self.events.release(was_held);

            // Insert current line first, then previous line
            let new_text = if current_text.ends_with('\n') {
                format!("{current_text}{prev_text}")
            } else if prev_text.ends_with('\n') {
                format!("{current_text}\n{}", prev_text.trim_end_matches('\n'))
            } else {
                format!("{current_text}\n{prev_text}")
            };

            let inserted_chars = new_text.chars().count();
            self.buffer.rope_mut().insert(prev_line_start, &new_text);
            self.buffer.mark_dirty(target_row, target_row + 2);

            self.history.push(EditOp::Insert {
                offset: prev_line_start,
                text: new_text,
            });
            if !self.marks.is_empty() {
                self.adjust_marks_after_insert(prev_line_start, inserted_chars);
            }

            // Update cursor to the new position (one row up, same column)
            self.cursor.row = target_row;
            self.cursor.col = target_col;
            self.update_cursor_from_row_col();
            self.edited();
        }
    }

    /// Move the current line down (swap with the line below).
    ///
    /// Reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change)) once for the whole swap; at the bottom
    /// it changes nothing and reports nothing.
    pub fn move_line_down(&mut self) {
        let total_lines = self.buffer.len_lines();
        if self.cursor.row >= total_lines.saturating_sub(1) {
            return;
        }

        let target_row = self.cursor.row + 1;
        let target_col = self.cursor.col;
        let current_line_start = self.buffer.rope().line_to_char(self.cursor.row);
        let next_line_start = self.buffer.rope().line_to_char(target_row);

        if let (Some(current_line), Some(next_line)) = (
            self.buffer.rope().line(self.cursor.row),
            self.buffer.rope().line(target_row),
        ) {
            let current_text = current_line.to_string();
            let next_text = next_line.to_string();

            // Delete from start of current line to end of next line
            let end_pos = next_line_start + next_line.len_chars();

            let was_held = self.events.hold();
            self.delete_range_offsets(current_line_start, end_pos);
            self.events.release(was_held);

            // Insert next line first, then current line
            let new_text = if next_text.ends_with('\n') {
                format!("{next_text}{current_text}")
            } else if current_text.ends_with('\n') {
                format!("{next_text}\n{}", current_text.trim_end_matches('\n'))
            } else {
                format!("{next_text}\n{current_text}")
            };

            let inserted_chars = new_text.chars().count();
            self.buffer.rope_mut().insert(current_line_start, &new_text);
            self.buffer.mark_dirty(self.cursor.row, self.cursor.row + 2);

            self.history.push(EditOp::Insert {
                offset: current_line_start,
                text: new_text,
            });
            if !self.marks.is_empty() {
                self.adjust_marks_after_insert(current_line_start, inserted_chars);
            }

            // Update cursor to the new position (one row down, same column)
            self.cursor.row = target_row;
            self.cursor.col = target_col;
            self.update_cursor_from_row_col();
            self.edited();
        }
    }

    /// Replace the entire text as one undoable edit step, preserving undo history.
    ///
    /// Unlike [`set_text`](Self::set_text), which clears undo history, this
    /// commits any pending edit group, replaces the full text in a single undo
    /// group, and moves the cursor to the start. Reports the cursor and then
    /// the content once for the whole replacement (see
    /// [`set_on_content_change`](Self::set_on_content_change)).
    pub fn replace_text(&mut self, text: &str) {
        self.replace_text_undoable(text);
    }

    /// Get the next word boundary (character offset).
    #[must_use]
    pub fn get_next_word_boundary(&self) -> usize {
        let text = self.buffer.to_string();
        let mut chars = text.chars().enumerate().skip(self.cursor.offset);
        let mut in_word = false;
        let mut last_idx = self.cursor.offset;

        while let Some((idx, ch)) = chars.next() {
            let word_char = is_word_char(ch);
            if in_word && !word_char {
                return idx;
            }
            if !in_word && word_char {
                in_word = true;
            }
            last_idx = idx + 1;
        }
        last_idx
    }

    /// Get the previous word boundary (character offset).
    #[must_use]
    pub fn get_prev_word_boundary(&self) -> usize {
        let text = self.buffer.to_string();
        let chars: Vec<char> = text.chars().collect();
        if self.cursor.offset == 0 {
            return 0;
        }
        let mut idx = self.cursor.offset.min(chars.len());

        // Skip any non-word characters first
        while idx > 0 {
            let ch = chars[idx - 1];
            if is_word_char(ch) {
                break;
            }
            idx -= 1;
        }
        // Then skip word characters
        while idx > 0 {
            let ch = chars[idx - 1];
            if !is_word_char(ch) {
                break;
            }
            idx -= 1;
        }
        idx
    }

    /// Get the range of the word containing a character offset.
    ///
    /// Returns the half-open character range `[start, end)` of the word, or
    /// `None` when the offset is not on a word character. A double click on a
    /// space, on punctuation, or past the end of a line therefore selects
    /// nothing instead of guessing at a neighbouring word.
    ///
    /// The word rule is the crate's existing one — alphanumeric characters
    /// plus `_` — so this agrees with [`Self::get_next_word_boundary`] and
    /// [`Self::move_word_right`]. `is_alphanumeric` covers Han, kana, and
    /// Hangul, so a CJK run is one word; punctuation, including CJK
    /// punctuation, is a boundary.
    #[must_use]
    pub fn word_range_at(&self, offset: usize) -> Option<(usize, usize)> {
        let text = self.buffer.to_string();
        let chars: Vec<char> = text.chars().collect();
        if offset >= chars.len() || !is_word_char(chars[offset]) {
            return None;
        }

        let mut start = offset;
        while start > 0 && is_word_char(chars[start - 1]) {
            start -= 1;
        }
        let mut end = offset + 1;
        while end < chars.len() && is_word_char(chars[end]) {
            end += 1;
        }
        Some((start, end))
    }

    /// Get the range of the line containing a character offset.
    ///
    /// Returns the half-open character range `[start, end)` of the line with
    /// its terminator excluded, so replacing the selection does not join the
    /// line with the next one. The last line has no terminator and ends at the
    /// end of the buffer. An offset past the end of the buffer is clamped.
    #[must_use]
    pub fn line_range_at(&self, offset: usize) -> (usize, usize) {
        let rope = self.buffer.rope();
        let total = rope.len_chars();
        let offset = offset.min(total);
        let row = rope.char_to_line(offset);
        let start = rope.line_to_char(row);

        let Some(line) = rope.line(row) else {
            return (total, total);
        };

        let mut len = line.len_chars();
        if len > 0 && line.char(len - 1) == '\n' {
            len -= 1;
        }
        if len > 0 && line.char(len - 1) == '\r' {
            len -= 1;
        }
        (start, start + len)
    }

    /// Move cursor to the next word boundary.
    ///
    /// Reports as [`set_cursor_by_offset`](Self::set_cursor_by_offset) does.
    pub fn move_word_right(&mut self) {
        let boundary = self.get_next_word_boundary();
        self.set_cursor_by_offset(boundary);
    }

    /// Move cursor to the previous word boundary.
    ///
    /// Reports as [`set_cursor_by_offset`](Self::set_cursor_by_offset) does.
    pub fn move_word_left(&mut self) {
        let boundary = self.get_prev_word_boundary();
        self.set_cursor_by_offset(boundary);
    }

    /// Delete from cursor to the next word boundary.
    pub fn delete_word_forward(&mut self) {
        let end = self.get_next_word_boundary();
        if end > self.cursor.offset {
            self.delete_range_offsets(self.cursor.offset, end);
        }
    }

    /// Delete from cursor to the previous word boundary.
    pub fn delete_word_backward(&mut self) {
        let start = self.get_prev_word_boundary();
        if start < self.cursor.offset {
            self.delete_range_offsets(start, self.cursor.offset);
        }
    }

    /// Get end of line offset for current line.
    #[must_use]
    pub fn get_eol(&self) -> usize {
        self.line_range_at(self.cursor.offset).1
    }

    /// Undo the last edit.
    ///
    /// When it returns `true` it reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change));
    /// with nothing to undo it reports nothing.
    pub fn undo(&mut self) -> bool {
        let Some(mut entry) = self.history.pop_undo() else {
            return false;
        };

        entry.marks_after = (!self.marks.is_empty()).then(|| self.marks.clone());
        for op in entry.ops.iter().rev() {
            self.apply_op(&op.invert());
        }
        self.marks = entry.marks_before.clone().unwrap_or_default();
        self.sync_mark_highlights();
        self.history.push_redo(entry);
        self.edited();

        true
    }

    /// Redo the last undone edit.
    ///
    /// When it returns `true` it reports the cursor and then the content (see
    /// [`set_on_content_change`](Self::set_on_content_change));
    /// with nothing to redo it reports nothing.
    pub fn redo(&mut self) -> bool {
        let Some(mut entry) = self.history.pop_redo() else {
            return false;
        };

        entry.marks_before = (!self.marks.is_empty()).then(|| self.marks.clone());
        for op in &entry.ops {
            self.apply_op(op);
        }
        self.marks = entry.marks_after.clone().unwrap_or_default();
        self.sync_mark_highlights();
        self.history.undo_stack.push_back(entry);
        self.edited();

        true
    }

    /// Check if undo is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Check if redo is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Commit current edits as an undo group.
    pub fn commit(&mut self) {
        self.history.commit();
    }

    /// Clear the undo/redo history.
    ///
    /// This removes all undo and redo entries. Useful when loading new content
    /// where previous history is no longer relevant.
    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    fn apply_op(&mut self, op: &EditOp) {
        match op {
            EditOp::Insert { offset, text } => {
                self.buffer.rope_mut().insert(*offset, text);

                let row = self.buffer.rope().char_to_line(*offset);
                let line_delta = text.bytes().filter(|&b| b == b'\n').count();
                self.buffer.mark_lines_spliced(row, 0, line_delta);

                self.cursor.offset = offset + text.chars().count();
            }
            EditOp::Delete { offset, text } => {
                let end = offset + text.chars().count();
                let (start_row, end_row) = {
                    let rope = self.buffer.rope();
                    let start_row = rope.char_to_line(*offset);
                    let end_row = rope.char_to_line(end.saturating_sub(1));
                    (start_row, end_row)
                };
                let removed_newlines = text.bytes().filter(|&b| b == b'\n').count();
                self.buffer.rope_mut().remove(*offset..end);
                if removed_newlines > 0 {
                    self.buffer
                        .mark_lines_spliced(start_row, removed_newlines, 0);
                } else {
                    self.buffer.mark_dirty(start_row, end_row.saturating_add(1));
                }

                self.cursor.offset = *offset;
            }
        }
        self.update_cursor_position();
    }

    /// The character offset of the start of the line that holds `offset`.
    fn line_start_of(&self, offset: usize) -> usize {
        let rope = self.buffer.rope();
        rope.line_to_char(rope.char_to_line(offset.min(rope.len_chars())))
    }

    /// The length of the zero-width prefix of the line starting at
    /// `line_start`.
    fn zero_width_prefix_len_at(&self, line_start: usize) -> usize {
        crate::text::selection::zero_width_prefix_len(self.buffer(), line_start)
    }

    /// The length of the zero-width prefix when `offset` is a line start, else 0.
    fn line_start_prefix_len(&self, offset: usize) -> usize {
        if offset == self.line_start_of(offset) {
            self.zero_width_prefix_len_at(offset)
        } else {
            0
        }
    }

    /// Leading zero-width character count at a line start (even when no visible
    /// character follows on the same line), else 0 (upstream PR #2193).
    fn line_start_zero_width_len(&self, offset: usize) -> usize {
        if offset == self.line_start_of(offset) {
            crate::text::selection::line_leading_zero_width_len(self.buffer(), offset)
        } else {
            0
        }
    }

    /// Character offsets of the grapheme containing `offset`.
    fn grapheme_range_at(&self, offset: usize) -> (usize, usize) {
        let total = self.buffer.len_chars();
        if offset >= total {
            return (total, total);
        }
        (
            self.grapheme_boundary(offset + 1, false),
            self.grapheme_boundary(offset, true),
        )
    }

    /// Find an adjacent boundary without copying or scanning the whole line.
    fn grapheme_boundary(&self, offset: usize, forward: bool) -> usize {
        use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

        let rope = self.buffer.rope().inner();
        let byte = rope.char_to_byte(offset);
        let mut cursor = GraphemeCursor::new(byte, rope.len_bytes(), true);
        let initial = if forward {
            byte
        } else {
            byte.saturating_sub(1)
        };
        let Some((mut chunk, mut chunk_start, _, _)) = rope.get_chunk_at_byte(initial) else {
            return offset;
        };
        loop {
            let result = if forward {
                cursor.next_boundary(chunk, chunk_start)
            } else {
                cursor.prev_boundary(chunk, chunk_start)
            };
            let next_byte = match result {
                Ok(Some(boundary)) => return rope.byte_to_char(boundary),
                Ok(None) => return if forward { rope.len_chars() } else { 0 },
                Err(GraphemeIncomplete::NextChunk) => chunk_start + chunk.len(),
                Err(GraphemeIncomplete::PrevChunk) => chunk_start.saturating_sub(1),
                Err(GraphemeIncomplete::PreContext(end)) => {
                    let Some((context, start, _, _)) =
                        rope.get_chunk_at_byte(end.saturating_sub(1))
                    else {
                        return offset;
                    };
                    let Some(context) = context.get(..end - start) else {
                        return offset;
                    };
                    cursor.provide_context(context, start);
                    continue;
                }
                Err(GraphemeIncomplete::InvalidOffset) => return offset,
            };
            let Some((next, start, _, _)) = rope.get_chunk_at_byte(next_byte) else {
                return offset;
            };
            chunk = next;
            chunk_start = start;
        }
    }

    fn update_cursor_position(&mut self) {
        let rope = self.buffer.rope();
        self.cursor.row = rope
            .inner()
            .char_to_line(self.cursor.offset.min(rope.len_chars()));
        let line_start = rope.line_to_char(self.cursor.row);
        self.cursor.col = self.cursor.offset.saturating_sub(line_start);
    }

    fn update_cursor_from_row_col(&mut self) {
        let rope = self.buffer.rope();
        let line_start = rope.line_to_char(self.cursor.row);

        if let Some(line) = rope.line(self.cursor.row) {
            let mut line_len = line.len_chars();
            if line_len > 0 && line.char(line_len - 1) == '\n' {
                line_len -= 1;
            }
            if line_len > 0 && line.char(line_len - 1) == '\r' {
                line_len -= 1;
            }
            self.cursor.col = self.cursor.col.min(line_len);
        }

        self.cursor.offset = line_start + self.cursor.col;
    }

    fn clamp_cursor(&mut self) {
        self.cursor.offset = self.cursor.offset.min(self.buffer.len_chars());
        self.update_cursor_position();
    }
}

#[path = "edit/cursor.rs"]
mod cursor;
mod insertion;
#[path = "edit/marks.rs"]
mod marks;
mod measure;
#[path = "edit_range.rs"]
mod range;

#[path = "edit_events.rs"]
mod events;

#[path = "edit_position.rs"]
mod position;

pub use events::{EditContentCallback, EditCursorCallback};
pub use marks::EditCursorFlags;
pub use measure::measure_edit_text;

#[cfg(test)]
mod tests;

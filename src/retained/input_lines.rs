//! Line and buffer operations of the editor core, for the shared editor
//! trait. Each one mirrors a member of upstream's `EditBufferRenderable`. None
//! of them marks the renderable dirty; the caller does.

use super::EditorCore;

impl EditorCore {
    /// The text revision, to compare around an edit.
    pub(in crate::retained) fn text_revision(&self) -> u64 {
        self.revision()
    }

    /// Clear the selection and put the cursor at the start of `line`, as
    /// upstream's `gotoLine`. A line past the last one gives the end of the
    /// text, as upstream's `gotoBufferEnd` relies on. Reports the cursor.
    /// Returns whether the cursor or the selection changed.
    pub(in crate::retained) fn goto_line(&mut self, line: usize) -> bool {
        let before = self.cursor_and_selection();
        let end = self.char_count();
        let editor = self.editor.get_mut();
        editor.clear_selection();
        if line >= editor.edit_buffer().buffer().len_lines() {
            editor.edit_buffer_mut().set_cursor_by_offset(end);
        } else {
            editor.edit_buffer_mut().goto_line(line);
        }
        self.report_cursor();
        self.cursor_and_selection() != before
    }

    /// Move to the start or the end of the text, as upstream's
    /// `gotoBufferHome` and `gotoBufferEnd`. A selection collapses to that
    /// edge instead. Reports the cursor.
    pub(in crate::retained) fn goto_buffer(&mut self, to_start: bool) -> bool {
        if self.collapse_selection(to_start) {
            return true;
        }
        let before = self.cursor_offset();
        let target = if to_start { 0 } else { self.char_count() };
        self.editor
            .get_mut()
            .edit_buffer_mut()
            .set_cursor_by_offset(target);
        self.report_cursor();
        self.cursor_offset() != before
    }

    /// Delete from the start of the line to the cursor, as upstream's
    /// `deleteToLineStart`. At column 0 of a later line it deletes the line
    /// break before the cursor. Returns whether the text changed.
    pub(in crate::retained) fn delete_to_line_start(&mut self) -> bool {
        let revision = self.revision();
        let cursor = self.logical_cursor();
        let buffer = self.editor.get_mut().edit_buffer_mut();
        if cursor.col > 0 {
            buffer.delete_range_offsets(cursor.offset - cursor.col, cursor.offset);
        } else if cursor.row > 0 {
            buffer.delete_backward();
        }
        self.report_edit_since(revision);
        self.revision() != revision
    }

    /// Delete from the cursor to the end of the line, as upstream's
    /// `deleteToLineEnd`. Returns whether the text changed.
    pub(in crate::retained) fn delete_to_line_end(&mut self) -> bool {
        let revision = self.revision();
        let buffer = self.editor.get_mut().edit_buffer_mut();
        let (cursor, eol) = (buffer.cursor().offset, buffer.get_eol());
        if eol > cursor {
            buffer.delete_range_offsets(cursor, eol);
        }
        self.report_edit_since(revision);
        self.revision() != revision
    }

    /// Delete the cursor's line, as upstream's `deleteLine`. Clears the
    /// selection. Returns whether the text changed.
    pub(in crate::retained) fn delete_line(&mut self) -> bool {
        let revision = self.revision();
        let editor = self.editor.get_mut();
        editor.clear_selection();
        editor.edit_buffer_mut().delete_line();
        self.report_edit_since(revision);
        self.revision() != revision
    }

    /// Insert a line break at the cursor, as upstream's `newLine`. Clears the
    /// selection without deleting the selected text. Returns `true`.
    pub(in crate::retained) fn new_line(&mut self) -> bool {
        let editor = self.editor.get_mut();
        editor.clear_selection();
        editor.edit_buffer_mut().insert("\n");
        self.report_edit();
        true
    }

    /// Delete the selected text, as upstream's `deleteSelection`. Returns
    /// whether there was a selection.
    pub(in crate::retained) fn delete_selection_for_trait(&mut self) -> bool {
        self.delete_selection()
    }
}

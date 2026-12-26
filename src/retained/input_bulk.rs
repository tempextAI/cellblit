//! Undo, redo, bulk edits and range reads of the editor core, for the shared
//! editor trait. Each one mirrors a member of upstream's
//! `EditBufferRenderable`. None of them marks the renderable dirty; the caller
//! does.

use super::{EditorCore, single_line};

impl EditorCore {
    /// Undo, or with `redo` redo, one edit group, as upstream's `undo` and
    /// `redo`. Clears the selection. Reports the edit only if the text
    /// changed. Returns `true`, as upstream does.
    pub(in crate::retained) fn history_step(&mut self, redo: bool) -> bool {
        let revision = self.revision();
        let editor = self.editor.get_mut();
        editor.clear_selection();
        let buffer = editor.edit_buffer_mut();
        if redo {
            buffer.redo();
        } else {
            buffer.undo();
        }
        self.report_edit_since(revision);
        true
    }

    /// Replace all the text as one undo step, as upstream's `replaceText`.
    /// With `one_line`, line breaks are removed first. Clears the selection
    /// and reports the cursor and then the content.
    pub(in crate::retained) fn replace_text(&mut self, text: &str, one_line: bool) {
        let text = if one_line {
            single_line(text)
        } else {
            text.to_owned()
        };
        let editor = self.editor.get_mut();
        editor.clear_selection();
        editor.edit_buffer_mut().replace_text_undoable(&text);
        self.report_edit();
    }

    /// Delete all the text as one undo step, as upstream's `clear`, and clear
    /// the text highlights. Reports the edit only if the text changed.
    pub(in crate::retained) fn clear(&mut self) {
        let revision = self.revision();
        let editor = self.editor.get_mut();
        editor.clear_selection();
        if !editor.edit_buffer().buffer().is_empty() {
            editor.edit_buffer_mut().replace_text_undoable("");
        }
        self.report_edit_since(revision);
        self.editor
            .get_mut()
            .edit_buffer_mut()
            .buffer_mut()
            .clear_highlights();
    }

    /// Delete between two line and column positions, as upstream's
    /// `deleteRange`. Reports the edit only if the text changed.
    pub(in crate::retained) fn delete_range(&mut self, start: (usize, usize), end: (usize, usize)) {
        let revision = self.revision();
        self.editor
            .get_mut()
            .edit_buffer_mut()
            .delete_range_by_coords(start.0, start.1, end.0, end.1);
        self.report_edit_since(revision);
    }

    /// The text between two character offsets, as upstream's `getTextRange`.
    pub(in crate::retained) fn text_range(&self, start: usize, end: usize) -> String {
        self.editor.borrow().edit_buffer().text_range(start, end)
    }

    /// The text between two line and column positions, as upstream's
    /// `getTextRangeByCoords`.
    pub(in crate::retained) fn text_range_by_coords(
        &self,
        start: (usize, usize),
        end: (usize, usize),
    ) -> String {
        self.editor
            .borrow()
            .edit_buffer()
            .text_range_by_coords(start.0, start.1, end.0, end.1)
    }
}

//! Logical-line moves and selecting moves of the editor core, for the shared
//! editor trait. Each one mirrors a member of upstream's
//! `EditBufferRenderable` (`src/renderables/EditBufferRenderable.ts` of
//! `anomalyco/opentui`) with or without `{ select: true }`. None of them marks
//! the renderable dirty; the caller does.
//!
//! A selecting move keeps the selection anchor as [`EditorCore::select_step`]
//! does: with no selection it starts one at the cursor, and with a selection
//! it keeps the anchor and extends the selection to the new cursor.

use super::{EditorCore, TextareaRenderable};
use crate::retained::base::Renderable;
use crate::text::EditorView;

/// Move to the start of the logical line, as upstream's `gotoLineHome`. At
/// column 0 of a later line, move to the end of the line before.
fn logical_line_home(editor: &mut EditorView) {
    let buffer = editor.edit_buffer_mut();
    let cursor = buffer.get_cursor_position();
    if cursor.col == 0 && cursor.row > 0 {
        buffer.move_to(cursor.row - 1, 0);
        buffer.move_to_line_end();
    } else {
        buffer.move_to_line_start();
    }
}

/// Move to the end of the logical line, as upstream's `gotoLineEnd`. At the
/// end of a line that is not the last, move to the start of the next line.
fn logical_line_end(editor: &mut EditorView) {
    let buffer = editor.edit_buffer_mut();
    let cursor = buffer.get_cursor_position();
    let lines = buffer.buffer().len_lines();
    buffer.move_to_line_end();
    let at_end = buffer.get_cursor_position().col == cursor.col;
    if at_end && cursor.row + 1 < lines {
        buffer.move_to(cursor.row + 1, 0);
    }
}

impl EditorCore {
    /// Move to the start or the end of the logical line, as upstream's
    /// `gotoLineHome` and `gotoLineEnd`. Without `select`, a selection
    /// collapses to that edge instead, as upstream does. Reports the cursor,
    /// also when the cursor stays. Returns whether the cursor or the
    /// selection changed.
    pub(in crate::retained) fn goto_logical_line(&mut self, to_start: bool, select: bool) -> bool {
        let step = if to_start {
            logical_line_home
        } else {
            logical_line_end
        };
        if select {
            let changed = self.select_step(step);
            self.report_cursor();
            return changed;
        }
        if self.collapse_selection(to_start) {
            return true;
        }
        let before = self.cursor_offset();
        step(self.editor.get_mut());
        self.report_cursor();
        self.cursor_offset() != before
    }

    /// Move one word forward or backward and extend the selection to it, as
    /// upstream's `moveWordForward` and `moveWordBackward` with
    /// `{ select: true }`. Reports the cursor, also when the cursor stays.
    pub(in crate::retained) fn move_word_select(&mut self, forward: bool) -> bool {
        let changed = self.select_step(|editor| {
            let buffer = editor.edit_buffer_mut();
            if forward {
                buffer.move_word_right();
            } else {
                buffer.move_word_left();
            }
        });
        self.report_cursor();
        changed
    }

    /// Move to the start or the end of the text and extend the selection to
    /// it, as upstream's `gotoBufferHome` and `gotoBufferEnd` with
    /// `{ select: true }`. Reports the cursor, also when the cursor stays.
    pub(in crate::retained) fn goto_buffer_select(&mut self, to_start: bool) -> bool {
        let target = if to_start { 0 } else { self.char_count() };
        let changed = self.select_step(|editor| {
            editor.edit_buffer_mut().set_cursor_by_offset_raw(target);
        });
        self.report_cursor();
        changed
    }
}

impl TextareaRenderable {
    /// Move to the start or the end of the visual line and extend the
    /// selection to it, as upstream's `gotoVisualLineHome` and
    /// `gotoVisualLineEnd` with `{ select: true }`. Reports the cursor, also
    /// when the cursor stays. A view with no width or height keeps the cursor
    /// and the selection and returns `false`, as `goto_line_start` does.
    /// Marks the renderable dirty on a change.
    pub(in crate::retained) fn goto_visual_line_select(&mut self, to_start: bool) -> bool {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            self.core.report_cursor();
            return false;
        }
        let changed = self.core.select_step(|editor| {
            if to_start {
                editor.move_to_visual_sol(width, height);
            } else {
                editor.move_to_visual_eol(width, height);
            }
        });
        self.core.report_cursor();
        if changed {
            self.mark_dirty();
        }
        changed
    }
}

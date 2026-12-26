//! Delete edits forwarded by [`ExtmarksController`], with the marks moved
//! or removed by the delete rule.
//!
//! Counterpart of the upstream deletion wrappers (`deleteCharBackward`,
//! `deleteChar`, `deleteRange`, `deleteLine`), the `deleteSelectedText`
//! wrapper and the public `adjustExtmarksAfterDeletion` in
//! `lib/extmarks.ts`.

use super::ExtmarksController;
use crate::text::EditCursorFlags;

impl ExtmarksController {
    /// Move or remove the marks as if `length` chars had been deleted at the
    /// char offset `offset`. The text does not change.
    ///
    /// Kept for SemVer minor compatibility after native [`EditBuffer`](crate::text::EditBuffer)
    /// mark ownership (GH #80 / upstream PR #2104), where edits adjust marks
    /// automatically.
    pub fn adjust_after_deletion(&mut self, offset: usize, length: usize) {
        self.view
            .edit_buffer_mut()
            .adjust_marks_after_deletion(offset, length);
    }

    /// Delete the grapheme before the cursor and move the marks.
    ///
    /// At the end of a virtual mark without a selection, the whole mark and its
    /// text are deleted atomically as one undo step. With a non-empty selection
    /// the virtual-mark rule does not apply, as upstream.
    pub fn delete_char_backward(&mut self) {
        let flags = if self.has_selection() {
            EditCursorFlags::empty()
        } else {
            EditCursorFlags::ATOMIC
        };
        let buffer = self.view.edit_buffer_mut();
        if buffer.cursor().offset == 0 {
            return;
        }
        buffer.delete_backward_with_flags(flags);
        buffer.commit();
    }

    /// Delete the grapheme at the cursor and move the marks.
    ///
    /// At the start of a virtual mark without a selection, the whole mark and
    /// its text are deleted atomically as one undo step. With a non-empty
    /// selection the virtual-mark rule does not apply, as upstream.
    pub fn delete_char(&mut self) {
        let flags = if self.has_selection() {
            EditCursorFlags::empty()
        } else {
            EditCursorFlags::ATOMIC
        };
        let buffer = self.view.edit_buffer_mut();
        if buffer.cursor().offset >= buffer.buffer().len_chars() {
            return;
        }
        buffer.delete_forward_with_flags(flags);
        buffer.commit();
    }

    /// Delete the chars from offset `start` up to, not including, `end`, and
    /// move the marks.
    pub fn delete_range(&mut self, start: usize, end: usize) {
        let buffer = self.view.edit_buffer_mut();
        let total = buffer.buffer().len_chars();
        if start >= end || start >= total {
            return;
        }
        buffer.delete_range_offsets(start, end);
        buffer.commit();
    }

    /// Delete the cursor's line, with its newline when it has one, and move
    /// the marks.
    pub fn delete_line(&mut self) {
        let buffer = self.view.edit_buffer_mut();
        let before = buffer.buffer().len_chars();
        buffer.delete_line();
        if buffer.buffer().len_chars() < before {
            buffer.commit();
        }
    }

    /// Delete the selected text and move the marks.
    pub fn delete_selected_text(&mut self) {
        let before = self.view.edit_buffer().buffer().len_chars();
        self.view.delete_selected_text();
        let buffer = self.view.edit_buffer_mut();
        if buffer.buffer().len_chars() < before {
            buffer.commit();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::text::{
        EditBuffer, EditorView, ExtmarkId, ExtmarkOptions, ExtmarksController,
        create_extmarks_controller,
    };
    use std::error::Error;

    const ALPHABET: &str = "abcdefghijklmnop";

    fn controller(text: &str) -> ExtmarksController {
        create_extmarks_controller(EditorView::new(EditBuffer::with_text(text)))
    }

    fn range(marks: &ExtmarksController, id: ExtmarkId) -> Result<(usize, usize), String> {
        marks
            .get(id)
            .map(|mark| (mark.start, mark.end))
            .ok_or_else(|| format!("mark {} missing", id.raw()))
    }

    fn text(marks: &ExtmarksController) -> String {
        marks.view().edit_buffer().text()
    }

    #[test]
    fn delete_range_moves_a_mark_start_shifts_later_marks_and_keeps_earlier_ones()
    -> Result<(), Box<dyn Error>> {
        let mut marks = controller(ALPHABET);
        let across_end = marks.create(ExtmarkOptions::new(5, 10));
        let after = marks.create(ExtmarkOptions::new(10, 12));
        let before = marks.create(ExtmarkOptions::new(1, 3));
        marks.delete_range(3, 7);
        assert_eq!(range(&marks, across_end)?, (3, 6));
        assert_eq!(range(&marks, after)?, (6, 8));
        assert_eq!(range(&marks, before)?, (1, 3));
        assert_eq!(text(&marks), "abchijklmnop");
        Ok(())
    }

    #[test]
    fn delete_range_inside_a_mark_shrinks_it_and_removes_a_covered_mark()
    -> Result<(), Box<dyn Error>> {
        let mut marks = controller(ALPHABET);
        let outer = marks.create(ExtmarkOptions::new(2, 8));
        let covered = marks.create(ExtmarkOptions::new(4, 6));
        marks.delete_range(4, 6);
        assert_eq!(range(&marks, outer)?, (2, 6));
        assert!(marks.get(covered).is_none());
        assert_eq!(marks.get_all().len(), 1);
        assert_eq!(text(&marks), "abcdghijklmnop");
        Ok(())
    }

    #[test]
    fn delete_range_over_a_mark_end_moves_the_end_to_the_range_start() -> Result<(), Box<dyn Error>>
    {
        let mut marks = controller(ALPHABET);
        let mark = marks.create(ExtmarkOptions::new(2, 8));
        marks.delete_range(5, 12);
        assert_eq!(range(&marks, mark)?, (2, 5));
        assert_eq!(marks.get_all().len(), 1);
        assert_eq!(text(&marks), "abcdemnop");
        Ok(())
    }

    #[test]
    fn delete_range_keeps_removes_and_shifts_zero_width_marks() -> Result<(), Box<dyn Error>> {
        let mut marks = controller(ALPHABET);
        let at_start = marks.create(ExtmarkOptions::new(3, 3));
        let inside = marks.create(ExtmarkOptions::new(4, 4));
        let at_end = marks.create(ExtmarkOptions::new(5, 5));
        marks.delete_range(3, 5);
        assert_eq!(range(&marks, at_start)?, (3, 3));
        assert!(marks.get(inside).is_none());
        assert_eq!(range(&marks, at_end)?, (3, 3));
        assert_eq!(text(&marks), "abcfghijklmnop");
        Ok(())
    }

    #[test]
    fn delete_char_backward_and_delete_char_shrink_a_mark_over_the_cursor()
    -> Result<(), Box<dyn Error>> {
        let mut marks = controller("abcdefghij");
        let mark = marks.create(ExtmarkOptions::new(3, 6));
        marks.set_cursor_by_offset(4);
        marks.delete_char_backward();
        assert_eq!(range(&marks, mark)?, (3, 5));
        assert_eq!(text(&marks), "abcefghij");
        assert_eq!(marks.view().edit_buffer().cursor().offset, 3);

        let mut marks = controller("abcdefghij");
        let mark = marks.create(ExtmarkOptions::new(3, 6));
        marks.set_cursor_by_offset(3);
        marks.delete_char();
        assert_eq!(range(&marks, mark)?, (3, 5));
        assert_eq!(text(&marks), "abcefghij");
        Ok(())
    }

    #[test]
    fn adjust_after_deletion_applies_each_delete_rule_and_keeps_the_text()
    -> Result<(), Box<dyn Error>> {
        let mut marks = controller(ALPHABET);
        let before = marks.create(ExtmarkOptions::new(1, 4));
        let after = marks.create(ExtmarkOptions::new(8, 10));
        let inside = marks.create(ExtmarkOptions::new(5, 7));
        let spanning = marks.create(ExtmarkOptions::new(2, 10));
        let end_inside = marks.create(ExtmarkOptions::new(2, 6));
        let start_inside = marks.create(ExtmarkOptions::new(6, 12));
        marks.adjust_after_deletion(4, 4);
        // Range [4,8). Rule 1: (1,4) ends at 4, stays. Rule 2: (8,10) - 4.
        assert_eq!(range(&marks, before)?, (1, 4));
        assert_eq!(range(&marks, after)?, (4, 6));
        // Rule 3: (5,7) lies inside [4,8), removed; 5 of 6 marks remain.
        assert!(marks.get(inside).is_none());
        assert_eq!(marks.get_all().len(), 5);
        // Rule 4: (2,10) end - 4. Rule 5: (2,6) end to 4. Rule 6: (6,12) to (4,8).
        assert_eq!(range(&marks, spanning)?, (2, 6));
        assert_eq!(range(&marks, end_inside)?, (2, 4));
        assert_eq!(range(&marks, start_inside)?, (4, 8));
        // The method moves marks only; the text stays as it was.
        assert_eq!(text(&marks), ALPHABET);
        Ok(())
    }

    #[test]
    fn delete_selected_text_deletes_from_the_lower_selection_end_and_moves_marks()
    -> Result<(), Box<dyn Error>> {
        let mut view = EditorView::new(EditBuffer::with_text("abcdefghij"));
        view.set_selection(7, 3);
        let mut marks = create_extmarks_controller(view);
        let before = marks.create(ExtmarkOptions::new(0, 2));
        let spanning = marks.create(ExtmarkOptions::new(1, 9));
        let inside = marks.create(ExtmarkOptions::new(4, 6));
        let after = marks.create(ExtmarkOptions::new(8, 10));
        // A reversed selection 7..3 reads back as the range (3,7).
        assert_eq!(marks.view().selected_range(), Some((3, 7)));
        marks.delete_selected_text();
        // Chars 3..7 "defg" go; the selection is cleared.
        assert_eq!(text(&marks), "abchij");
        assert_eq!(marks.view().selected_range(), None);
        // Delete at 3, length 4: (0,2) stays, (1,9) to (1,5), (8,10) to (4,6).
        assert_eq!(range(&marks, before)?, (0, 2));
        assert_eq!(range(&marks, spanning)?, (1, 5));
        assert_eq!(range(&marks, after)?, (4, 6));
        // (4,6) lies inside [3,7), removed.
        assert!(marks.get(inside).is_none());
        Ok(())
    }

    #[test]
    fn delete_line_removes_marks_on_the_line_and_shifts_later_ones() -> Result<(), Box<dyn Error>> {
        let mut marks = controller("ab\ncd\nef");
        let on_line = marks.create(ExtmarkOptions::new(3, 5));
        let below = marks.create(ExtmarkOptions::new(6, 8));
        marks.set_cursor_by_offset(4);
        marks.delete_line();
        assert!(marks.get(on_line).is_none());
        assert_eq!(range(&marks, below)?, (3, 5));
        assert_eq!(text(&marks), "ab\nef");
        Ok(())
    }
}

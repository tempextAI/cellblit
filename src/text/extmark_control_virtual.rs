//! Cursor moves and deletes forwarded by [`ExtmarksController`] that treat
//! a virtual mark as one unit, delegating directly to
//! [`EditBuffer`](crate::text::EditBuffer) (GH #80 / upstream PRs #2094,
//! #2104, #2113).

use super::ExtmarksController;
use crate::text::EditCursorFlags;

impl ExtmarksController {
    /// Move the cursor one grapheme left, over a whole virtual mark when the
    /// cursor is at its end.
    pub fn move_cursor_left(&mut self) {
        let flags = if self.has_selection() {
            EditCursorFlags::empty()
        } else {
            EditCursorFlags::ATOMIC
        };
        self.view.edit_buffer_mut().move_left_with_flags(flags);
    }

    /// Move the cursor one grapheme right, over a whole virtual mark when
    /// the cursor is at or just before its start.
    pub fn move_cursor_right(&mut self) {
        let flags = if self.has_selection() {
            EditCursorFlags::empty()
        } else {
            EditCursorFlags::ATOMIC
        };
        self.view.edit_buffer_mut().move_right_with_flags(flags);
    }

    /// Move the cursor up one visual line, as
    /// [`EditorView::move_up_visual`](crate::text::EditorView::move_up_visual)
    /// does for the same viewport size, then out of any virtual mark it
    /// lands in.
    pub fn move_up_visual(&mut self, viewport_width: u32, viewport_height: u32) {
        self.view.move_up_visual(viewport_width, viewport_height);
    }

    /// Move the cursor down one visual line, as
    /// [`EditorView::move_down_visual`](crate::text::EditorView::move_down_visual)
    /// does for the same viewport size, then out of any virtual mark it
    /// lands in.
    pub fn move_down_visual(&mut self, viewport_width: u32, viewport_height: u32) {
        self.view.move_down_visual(viewport_width, viewport_height);
    }

    /// Snap a cursor that a click, drag, wheel scroll, or offset setter left
    /// strictly inside one or more (possibly overlapping) virtual extmarks to
    /// the outer boundary of those marks (upstream PR #2064).
    pub fn keep_cursor_outside(&mut self, direction: i32) {
        if self.has_selection() {
            return;
        }
        self.view.edit_buffer_mut().keep_cursor_outside(direction);
    }

    /// Move the cursor to `offset`, skipping any virtual mark entered from its
    /// outside (upstream PR #2050 / #2064 / #2113).
    pub(super) fn set_cursor_by_offset_virtual(&mut self, offset: usize) {
        let flags = if self.has_selection() {
            EditCursorFlags::empty()
        } else {
            EditCursorFlags::CURSOR_OFFSET_ATOMIC
        };
        self.view
            .edit_buffer_mut()
            .set_cursor_by_offset_with_flags(offset, flags);
    }
}

#[cfg(test)]
mod tests {
    use crate::text::{
        EditBuffer, EditorView, ExtmarkId, ExtmarkOptions, ExtmarksController,
        create_extmarks_controller,
    };
    use std::error::Error;

    /// A controller over `text` with the cursor at `cursor` and no marks.
    fn controller_at(text: &str, cursor: usize) -> ExtmarksController {
        let mut buffer = EditBuffer::with_text(text);
        buffer.set_cursor_by_offset(cursor);
        create_extmarks_controller(EditorView::new(buffer))
    }

    /// Text `say @bob hi` with the cursor at `cursor`, then V virtual
    /// `[4,8)` and W plain `[9,11)`.
    fn say_bob(cursor: usize) -> (ExtmarksController, ExtmarkId, ExtmarkId) {
        let mut marks = controller_at("say @bob hi", cursor);
        let v = marks.create(ExtmarkOptions::new(4, 8).virtual_mark(true));
        let w = marks.create(ExtmarkOptions::new(9, 11));
        (marks, v, w)
    }

    fn cursor(marks: &ExtmarksController) -> usize {
        marks.view().edit_buffer().cursor().offset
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
    fn move_cursor_right_jumps_over_a_virtual_mark() -> Result<(), Box<dyn Error>> {
        let (mut marks, _, _) = say_bob(4);
        marks.move_cursor_right();
        assert_eq!(cursor(&marks), 8);
        marks.set_cursor_by_offset(3);
        assert_eq!(cursor(&marks), 3);
        marks.move_cursor_right();
        assert_eq!(cursor(&marks), 8);
        // W is not virtual, so the cursor steps into it one char.
        marks.move_cursor_right();
        assert_eq!(cursor(&marks), 9);
        Ok(())
    }

    #[test]
    fn move_cursor_left_from_a_virtual_mark_end_goes_before_its_start() -> Result<(), Box<dyn Error>>
    {
        let (mut marks, _, _) = say_bob(8);
        marks.move_cursor_left();
        assert_eq!(cursor(&marks), 3);
        // W is not virtual, so the cursor steps into it one char.
        marks.set_cursor_by_offset(11);
        assert_eq!(cursor(&marks), 11);
        marks.move_cursor_left();
        assert_eq!(cursor(&marks), 10);
        Ok(())
    }

    #[test]
    fn set_cursor_by_offset_into_a_virtual_mark_goes_to_its_far_side() -> Result<(), Box<dyn Error>>
    {
        let (mut marks, _, _) = say_bob(2);
        marks.set_cursor_by_offset(6);
        assert_eq!(cursor(&marks), 8);
        marks.set_cursor_by_offset(10);
        assert_eq!(cursor(&marks), 10);
        marks.set_cursor_by_offset(6);
        assert_eq!(cursor(&marks), 3);
        // W is not virtual, so an offset inside it is kept.
        marks.set_cursor_by_offset(11);
        marks.set_cursor_by_offset(10);
        assert_eq!(cursor(&marks), 10);
        Ok(())
    }

    #[test]
    fn delete_char_backward_at_a_virtual_mark_end_deletes_the_whole_mark()
    -> Result<(), Box<dyn Error>> {
        let (mut marks, v, w) = say_bob(8);
        marks.delete_char_backward();
        assert_eq!(text(&marks), "say  hi");
        assert!(marks.get(v).is_none());
        assert_eq!(range(&marks, w)?, (5, 7));
        assert_eq!(cursor(&marks), 4);
        // At the end of the plain mark W only one char goes.
        marks.set_cursor_by_offset(7);
        marks.delete_char_backward();
        assert_eq!(text(&marks), "say  h");
        assert_eq!(range(&marks, w)?, (5, 6));
        Ok(())
    }

    #[test]
    fn delete_char_at_a_virtual_mark_start_deletes_the_whole_mark() -> Result<(), Box<dyn Error>> {
        let (mut marks, v, w) = say_bob(4);
        marks.delete_char();
        assert_eq!(text(&marks), "say  hi");
        assert!(marks.get(v).is_none());
        assert_eq!(range(&marks, w)?, (5, 7));
        assert_eq!(cursor(&marks), 4);
        // At the start of the plain mark W only one char goes.
        marks.set_cursor_by_offset(5);
        marks.delete_char();
        assert_eq!(text(&marks), "say  i");
        assert_eq!(range(&marks, w)?, (5, 6));
        Ok(())
    }

    #[test]
    fn move_down_then_up_visual_keeps_the_column_and_leaves_virtual_marks()
    -> Result<(), Box<dyn Error>> {
        // "ab\ncd\nef": line starts 0, 3, 6; line 1 column 1 is offset 4.
        let mut marks = controller_at("ab\ncd\nef", 4);
        marks.move_down_visual(80, 24);
        // Down keeps column 1: line 2 column 1 is offset 7.
        assert_eq!(cursor(&marks), 7);
        marks.move_up_visual(80, 24);
        // Up keeps column 1: line 1 column 1 is offset 4 again.
        assert_eq!(cursor(&marks), 4);

        marks.create(ExtmarkOptions::new(3, 4).virtual_mark(true));
        marks.create(ExtmarkOptions::new(4, 6).virtual_mark(true));
        marks.set_cursor_by_offset(7);
        marks.move_up_visual(80, 24);
        // Up lands on 4 in [4,6), nearer its start, so move_before steps past
        // the adjacent virtual mark [3,4) to offset 2 (upstream PR #2050).
        assert_eq!(cursor(&marks), 2);
        marks.set_cursor_by_offset(2);
        marks.move_down_visual(80, 24);
        // Down from column 2 lands on 5 in [4,6); not nearer the start: end 6.
        assert_eq!(cursor(&marks), 6);
        Ok(())
    }

    #[test]
    fn move_cursor_left_over_a_virtual_mark_at_zero_stops_at_zero() -> Result<(), Box<dyn Error>> {
        let mut marks = controller_at("abcdef", 3);
        marks.create(ExtmarkOptions::new(0, 3).virtual_mark(true));
        marks.create(ExtmarkOptions::new(3, 5));
        marks.move_cursor_left();
        assert_eq!(cursor(&marks), 0);
        marks.move_cursor_left();
        assert_eq!(cursor(&marks), 0);
        // The plain mark `[3,5)` is not skipped.
        marks.set_cursor_by_offset(5);
        marks.move_cursor_left();
        assert_eq!(cursor(&marks), 4);
        Ok(())
    }
}

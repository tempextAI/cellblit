//! Insert edits forwarded by [`ExtmarksController`], with the marks moved
//! by the insert rule.
//!
//! Counterpart of the upstream insertion wrappers (`insertText`,
//! `insertChar`, `newLine`, `setText`, `replaceText`, `clear`) and the plain
//! part of `setCursorByOffset` in `lib/extmarks.ts`.

use super::ExtmarksController;

impl ExtmarksController {
    /// Move the cursor to the char offset `offset`, clamped to the text
    /// length, but never into a virtual mark.
    ///
    /// As upstream: a forward move into a virtual mark from at or before its
    /// start goes to the mark's end; a backward move from at or after a
    /// virtual mark's end to an offset inside it goes to the offset before
    /// the mark's start, 0 at the least (upstream gives -1 for a mark at
    /// offset 0). With a non-empty selection the cursor goes to `offset`.
    pub fn set_cursor_by_offset(&mut self, offset: usize) {
        self.set_cursor_by_offset_virtual(offset);
    }

    /// Insert `text` at the cursor and move the marks.
    ///
    /// The edit is committed as one undo step. An empty `text` changes
    /// nothing and does not reach the buffer, so it adds no undo step.
    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let buffer = self.view.edit_buffer_mut();
        buffer.insert(text);
        buffer.commit();
    }

    /// Insert `ch` at the cursor and move the marks, as
    /// [`ExtmarksController::insert_text`] does.
    pub fn insert_char(&mut self, ch: char) {
        let mut encoded = [0_u8; 4];
        self.insert_text(ch.encode_utf8(&mut encoded));
    }

    /// Insert a newline at the cursor and move the marks by one char, as
    /// upstream `newLine` does. The edit is committed as one undo step.
    pub fn new_line(&mut self) {
        let buffer = self.view.edit_buffer_mut();
        buffer.insert("\n");
        buffer.commit();
    }

    /// Remove every mark, then replace the whole text with `text`.
    ///
    /// The buffer resets the cursor to 0 and clears its undo history.
    pub fn set_text(&mut self, text: &str) {
        self.view.edit_buffer_mut().set_text(text);
    }

    /// Remove every mark, then replace the whole text with `text`.
    pub fn replace_text(&mut self, text: &str) {
        self.view.edit_buffer_mut().replace_text(text);
    }

    /// Remove every mark and every char of text. Counterpart of the upstream
    /// buffer `clear`; same as `set_text("")`.
    pub fn clear_text(&mut self) {
        self.set_text("");
    }
}

#[cfg(test)]
mod tests {
    use crate::text::{
        EditBuffer, EditorView, ExtmarkId, ExtmarkOptions, ExtmarksController,
        create_extmarks_controller,
    };
    use std::error::Error;

    /// Marks A `[6,11)`, B `[0,5)` and C `[2,4)` over `hello world`.
    struct Setup {
        marks: ExtmarksController,
        a: ExtmarkId,
        b: ExtmarkId,
        c: ExtmarkId,
    }

    fn setup() -> Setup {
        let view = EditorView::new(EditBuffer::with_text("hello world"));
        let mut marks = create_extmarks_controller(view);
        let a = marks.create(ExtmarkOptions::new(6, 11));
        let b = marks.create(ExtmarkOptions::new(0, 5));
        let c = marks.create(ExtmarkOptions::new(2, 4));
        Setup { marks, a, b, c }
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
    fn insert_at_a_mark_start_pushes_the_whole_mark() -> Result<(), Box<dyn Error>> {
        let Setup { mut marks, a, b, c } = setup();
        marks.set_cursor_by_offset(6);
        marks.insert_text("XX");
        assert_eq!(range(&marks, a)?, (8, 13));
        assert_eq!(range(&marks, b)?, (0, 5));
        assert_eq!(range(&marks, c)?, (2, 4));
        assert_eq!(text(&marks), "hello XXworld");
        Ok(())
    }

    #[test]
    fn insert_at_a_mark_end_does_not_grow_it() -> Result<(), Box<dyn Error>> {
        let Setup { mut marks, a, b, c } = setup();
        marks.set_cursor_by_offset(5);
        marks.insert_text("!");
        assert_eq!(range(&marks, a)?, (7, 12));
        assert_eq!(range(&marks, b)?, (0, 5));
        assert_eq!(range(&marks, c)?, (2, 4));
        assert_eq!(text(&marks), "hello! world");
        Ok(())
    }

    #[test]
    fn insert_inside_marks_grows_their_ends() -> Result<(), Box<dyn Error>> {
        let Setup { mut marks, a, b, c } = setup();
        marks.set_cursor_by_offset(3);
        marks.insert_text("ab");
        assert_eq!(range(&marks, a)?, (8, 13));
        assert_eq!(range(&marks, b)?, (0, 7));
        assert_eq!(range(&marks, c)?, (2, 6));
        assert_eq!(text(&marks), "helablo world");
        Ok(())
    }

    #[test]
    fn insert_char_at_zero_pushes_every_mark() -> Result<(), Box<dyn Error>> {
        let Setup { mut marks, a, b, c } = setup();
        marks.set_cursor_by_offset(0);
        marks.insert_char('Z');
        assert_eq!(range(&marks, a)?, (7, 12));
        assert_eq!(range(&marks, b)?, (1, 6));
        assert_eq!(range(&marks, c)?, (3, 5));
        assert_eq!(text(&marks), "Zhello world");
        Ok(())
    }

    #[test]
    fn new_line_moves_marks_by_one_and_empty_insert_moves_none() -> Result<(), Box<dyn Error>> {
        let Setup { mut marks, a, b, c } = setup();
        marks.set_cursor_by_offset(5);
        marks.new_line();
        assert_eq!(range(&marks, a)?, (7, 12));
        assert_eq!(range(&marks, b)?, (0, 5));
        assert_eq!(range(&marks, c)?, (2, 4));
        assert_eq!(text(&marks), "hello\n world");
        marks.set_cursor_by_offset(3);
        marks.insert_text("");
        assert_eq!(range(&marks, a)?, (7, 12));
        assert_eq!(range(&marks, b)?, (0, 5));
        assert_eq!(range(&marks, c)?, (2, 4));
        assert_eq!(text(&marks), "hello\n world");
        Ok(())
    }

    #[test]
    fn set_replace_and_clear_text_remove_every_mark() -> Result<(), Box<dyn Error>> {
        let Setup { mut marks, .. } = setup();
        marks.set_text("xyz");
        assert!(
            marks.get_all().is_empty(),
            "expected empty, got {:?}",
            marks.get_all()
        );
        assert_eq!(text(&marks), "xyz");
        marks.create(ExtmarkOptions::new(0, 2));
        marks.replace_text("abc");
        assert!(
            marks.get_all().is_empty(),
            "expected empty, got {:?}",
            marks.get_all()
        );
        assert_eq!(text(&marks), "abc");
        marks.create(ExtmarkOptions::new(0, 1));
        marks.clear_text();
        assert!(
            marks.get_all().is_empty(),
            "expected empty, got {:?}",
            marks.get_all()
        );
        assert_eq!(text(&marks), "");
        Ok(())
    }
}

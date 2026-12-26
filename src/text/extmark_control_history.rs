//! Undo and redo through [`ExtmarksController`], with the marks restored
//! from bounded snapshots.
//!
//! Counterpart of the upstream `undo` and `redo` wrappers in
//! `lib/extmarks.ts` and of `ExtmarksHistory` in `lib/extmarks-history.ts`.

use super::ExtmarksController;

impl ExtmarksController {
    /// Undo the last edit and restore the marks owned by the underlying
    /// [`EditBuffer`](crate::text::EditBuffer) (upstream PRs #2094, #2104).
    ///
    /// Deleted marks return with their original IDs, ranges, types, and
    /// metadata. Monotonic IDs are never reused for newly created marks.
    pub fn undo(&mut self) -> bool {
        self.view.edit_buffer_mut().undo()
    }

    /// Redo the last undone edit and restore the marks from after it.
    pub fn redo(&mut self) -> bool {
        self.view.edit_buffer_mut().redo()
    }

    /// Whether [`ExtmarksController::undo`] has an edit to undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.view.edit_buffer().can_undo()
    }

    /// Whether [`ExtmarksController::redo`] has an edit to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.view.edit_buffer().can_redo()
    }
}

#[cfg(test)]
mod tests {
    use crate::text::{
        EditBuffer, EditorView, ExtmarkId, ExtmarkOptions, ExtmarksController,
        create_extmarks_controller,
    };
    use std::error::Error;

    fn controller(buffer: EditBuffer) -> ExtmarksController {
        create_extmarks_controller(EditorView::new(buffer))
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
    fn undo_and_redo_restore_the_text_and_the_moved_mark() -> Result<(), Box<dyn Error>> {
        let mut marks = controller(EditBuffer::with_text("hello"));
        let id = marks.create(ExtmarkOptions::new(0, 5));
        marks.set_cursor_by_offset(0);
        marks.insert_text("XX");
        assert_eq!(range(&marks, id)?, (2, 7));
        assert!(marks.undo());
        assert_eq!(text(&marks), "hello");
        assert_eq!(range(&marks, id)?, (0, 5));
        assert!(marks.redo());
        assert_eq!(text(&marks), "XXhello");
        assert_eq!(range(&marks, id)?, (2, 7));
        Ok(())
    }

    #[test]
    fn undo_does_not_reuse_extmark_ids() -> Result<(), Box<dyn Error>> {
        let mut marks = controller(EditBuffer::with_text("abc"));
        marks.set_cursor_by_offset(0);
        marks.insert_text("x");
        let first = marks.create(ExtmarkOptions::new(0, 1));
        assert_eq!(first.raw(), 1);
        assert!(marks.undo());
        assert_eq!(text(&marks), "abc");
        assert!(
            marks.get_all().is_empty(),
            "expected empty, got {:?}",
            marks.get_all()
        );
        let next = marks.create(ExtmarkOptions::new(1, 2));
        assert_eq!(next.raw(), 2);
        assert_eq!(range(&marks, next)?, (1, 2));
        Ok(())
    }

    #[test]
    fn undo_brings_back_a_removed_mark_with_its_type_and_metadata() -> Result<(), Box<dyn Error>> {
        let mut marks = controller(EditBuffer::with_text("abcdef"));
        let id = marks.create(ExtmarkOptions::new(2, 4).metadata("note"));
        marks.delete_range(1, 5);
        assert_eq!(text(&marks), "af");
        assert!(marks.get(id).is_none());
        assert!(
            marks.get_all_for_type_id(0).is_empty(),
            "expected empty, got {:?}",
            marks.get_all_for_type_id(0)
        );
        assert!(marks.undo());
        assert_eq!(text(&marks), "abcdef");
        assert_eq!(range(&marks, id)?, (2, 4));
        let typed: Vec<u64> = marks
            .get_all_for_type_id(0)
            .iter()
            .map(|mark| mark.id.raw())
            .collect();
        assert_eq!(typed, vec![1]);
        assert_eq!(marks.metadata_for(id), Some("note"));
        Ok(())
    }

    #[test]
    fn a_new_edit_after_undo_clears_the_redo_snapshots() -> Result<(), Box<dyn Error>> {
        let mut marks = controller(EditBuffer::with_text("ab"));
        let id = marks.create(ExtmarkOptions::new(0, 2));
        marks.set_cursor_by_offset(0);
        marks.insert_text("x");
        assert!(marks.undo());
        assert_eq!(range(&marks, id)?, (0, 2));
        assert!(marks.can_redo());
        marks.set_cursor_by_offset(0);
        marks.insert_text("y");
        assert_eq!(text(&marks), "yab");
        assert!(!marks.can_redo());
        assert!(!marks.redo());
        assert_eq!(text(&marks), "yab");
        assert_eq!(range(&marks, id)?, (1, 3));
        Ok(())
    }

    #[test]
    fn snapshots_stop_at_the_buffer_history_depth() -> Result<(), Box<dyn Error>> {
        let mut buffer = EditBuffer::with_text("z");
        buffer.set_max_history_depth(2);
        let mut marks = controller(buffer);
        let id = marks.create(ExtmarkOptions::new(0, 1));
        for ch in ['a', 'b', 'c'] {
            marks.set_cursor_by_offset(0);
            marks.insert_char(ch);
        }
        assert_eq!(text(&marks), "cbaz");
        assert_eq!(range(&marks, id)?, (3, 4));
        assert!(marks.undo());
        assert_eq!(text(&marks), "baz");
        assert_eq!(range(&marks, id)?, (2, 3));
        assert!(marks.undo());
        assert_eq!(text(&marks), "az");
        assert_eq!(range(&marks, id)?, (1, 2));
        assert!(!marks.undo());
        assert_eq!(text(&marks), "az");
        assert_eq!(range(&marks, id)?, (1, 2));
        assert!(!marks.can_undo());
        Ok(())
    }

    #[test]
    fn a_backspace_at_offset_zero_adds_no_snapshot() -> Result<(), Box<dyn Error>> {
        let mut marks = controller(EditBuffer::with_text("ab"));
        let id = marks.create(ExtmarkOptions::new(0, 1));
        marks.set_cursor_by_offset(0);
        marks.delete_char_backward();
        assert_eq!(text(&marks), "ab");
        assert!(!marks.can_undo());
        marks.insert_text("x");
        assert_eq!(range(&marks, id)?, (1, 2));
        assert!(marks.can_undo());
        assert!(marks.undo());
        assert_eq!(text(&marks), "ab");
        assert_eq!(range(&marks, id)?, (0, 1));
        assert!(!marks.can_undo());
        Ok(())
    }
}

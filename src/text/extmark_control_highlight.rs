//! Highlight tests verifying [`ExtmarksController`] delegates styled-mark
//! highlight synchronization to [`EditBuffer`](crate::text::EditBuffer).

#[cfg(test)]
const HIGHLIGHT_REF: u16 = u16::MAX;

#[cfg(test)]
mod tests {
    use super::HIGHLIGHT_REF;
    use crate::Style;
    use crate::highlight::SyntaxStyleRegistry;
    use crate::text::{
        EditBuffer, EditorView, ExtmarkId, ExtmarkOptions, ExtmarksController,
        create_extmarks_controller,
    };
    use std::error::Error;
    use std::sync::Arc;

    /// A controller over `text` whose buffer has a style registry, and the
    /// id of the one style in it.
    fn styled(text: &str) -> (ExtmarksController, u32) {
        let mut registry = SyntaxStyleRegistry::new();
        let style_id = registry.register("mark", Style::bold());
        let mut buffer = EditBuffer::with_text(text);
        buffer.buffer_mut().set_syntax_styles(Arc::new(registry));
        (
            create_extmarks_controller(EditorView::new(buffer)),
            style_id,
        )
    }

    /// Each highlight on `line` as `(start, end, style id, reference)`.
    fn highlights(marks: &ExtmarksController, line: usize) -> Vec<(usize, usize, u32, u16)> {
        marks
            .view()
            .edit_buffer()
            .buffer()
            .line_highlights(line)
            .iter()
            .map(|hl| (hl.start, hl.end, hl.style_id, hl.hl_ref.unwrap_or(0)))
            .collect()
    }

    fn range(marks: &ExtmarksController, id: ExtmarkId) -> Result<(usize, usize), String> {
        marks
            .get(id)
            .map(|mark| (mark.start, mark.end))
            .ok_or_else(|| format!("mark {} missing", id.raw()))
    }

    #[test]
    fn a_styled_mark_adds_a_highlight_with_its_style_and_priority() -> Result<(), Box<dyn Error>> {
        let (mut marks, style) = styled("hello\nworld");
        let id = marks.create(ExtmarkOptions::new(2, 5).style_id(style).priority(3));
        let line = marks.view().edit_buffer().buffer().line_highlights(0);
        assert_eq!(line.len(), 1);
        let first = line.first().ok_or("no highlight on line 0")?;
        assert_eq!((first.start, first.end), (2, 5));
        assert_eq!(first.style_id, style);
        assert_eq!(first.priority, Some(3));
        assert!(
            highlights(&marks, 1).is_empty(),
            "expected empty, got {:?}",
            highlights(&marks, 1)
        );
        assert_eq!(marks.get(id).and_then(|mark| mark.style_id), Some(style));
        Ok(())
    }

    #[test]
    fn a_mark_over_a_newline_adds_one_highlight_per_line() -> Result<(), Box<dyn Error>> {
        let (mut marks, style) = styled("hello\nworld");
        marks.create(ExtmarkOptions::new(3, 8).style_id(style));
        assert_eq!(highlights(&marks, 0), vec![(3, 5, style, HIGHLIGHT_REF)]);
        assert_eq!(highlights(&marks, 1), vec![(0, 2, style, HIGHLIGHT_REF)]);
        assert!(
            highlights(&marks, 2).is_empty(),
            "expected empty, got {:?}",
            highlights(&marks, 2)
        );
        Ok(())
    }

    #[test]
    fn an_insert_moves_the_highlight_with_the_mark() -> Result<(), Box<dyn Error>> {
        let (mut marks, style) = styled("hello\nworld");
        let id = marks.create(ExtmarkOptions::new(3, 8).style_id(style));
        marks.set_cursor_by_offset(0);
        marks.insert_text("XX");
        assert_eq!(range(&marks, id)?, (5, 10));
        assert_eq!(marks.view().edit_buffer().text(), "XXhello\nworld");
        assert_eq!(highlights(&marks, 0), vec![(5, 7, style, HIGHLIGHT_REF)]);
        assert_eq!(highlights(&marks, 1), vec![(0, 2, style, HIGHLIGHT_REF)]);
        Ok(())
    }

    #[test]
    fn only_styled_marks_add_highlights_and_delete_removes_them() -> Result<(), Box<dyn Error>> {
        let (mut marks, style) = styled("hello\nworld");
        marks.create(ExtmarkOptions::new(0, 3).priority(4));
        assert!(
            highlights(&marks, 0).is_empty(),
            "expected empty, got {:?}",
            highlights(&marks, 0)
        );
        let id = marks.create(ExtmarkOptions::new(1, 4).style_id(style));
        assert_eq!(highlights(&marks, 0), vec![(1, 4, style, HIGHLIGHT_REF)]);
        assert!(marks.delete(id));
        assert!(
            highlights(&marks, 0).is_empty(),
            "expected empty, got {:?}",
            highlights(&marks, 0)
        );
        assert_eq!(marks.get_all().len(), 1);
        Ok(())
    }

    #[test]
    fn style_id_option_is_stored_on_the_mark_and_sets_its_highlight_style()
    -> Result<(), Box<dyn Error>> {
        let (mut marks, style) = styled("hello\nworld");
        let options = ExtmarkOptions::new(6, 9).style_id(style);
        // style_id stores Some(id) and leaves the other options at default.
        assert_eq!(options.style_id, Some(style));
        assert_eq!((options.start, options.end, options.priority), (6, 9, 0));
        let id = marks.create(options);
        // create copies the style id onto the stored mark.
        assert_eq!(marks.get(id).and_then(|mark| mark.style_id), Some(style));
        // Offsets 6..9 are "wor", columns 0..3 of line 1; line 0 gets none.
        assert!(
            highlights(&marks, 0).is_empty(),
            "expected empty, got {:?}",
            highlights(&marks, 0)
        );
        assert_eq!(highlights(&marks, 1), vec![(0, 3, style, HIGHLIGHT_REF)]);
        Ok(())
    }

    #[test]
    fn create_and_clear_keep_highlights_with_another_reference() -> Result<(), Box<dyn Error>> {
        let mut registry = SyntaxStyleRegistry::new();
        let style = registry.register("mark", Style::bold());
        let mut buffer = EditBuffer::with_text("hello\nworld");
        let text = buffer.buffer_mut();
        text.set_syntax_styles(Arc::new(registry));
        text.add_highlight_with_style_id(0, 0, 5, style, 7, Some(9));
        let mut marks = create_extmarks_controller(EditorView::new(buffer));
        marks.create(ExtmarkOptions::new(1, 3).style_id(style));
        assert_eq!(
            highlights(&marks, 0),
            vec![(0, 5, style, 9), (1, 3, style, HIGHLIGHT_REF)]
        );
        marks.clear();
        assert_eq!(highlights(&marks, 0), vec![(0, 5, style, 9)]);
        assert!(
            marks.get_all().is_empty(),
            "expected empty, got {:?}",
            marks.get_all()
        );
        Ok(())
    }
}

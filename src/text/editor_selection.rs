//! Selection queries on [`EditorView`].
//!
//! Upstream `EditorView.hasSelection` and `updateSelection`. Upstream
//! `getSelection` is [`EditorView::selected_range`].

use super::EditorView;

impl EditorView {
    /// Whether a non-empty range is selected. Upstream `hasSelection`, which
    /// is `getSelection() !== null`: true exactly when
    /// [`selected_range`](Self::selected_range) returns `Some`.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.selected_range().is_some()
    }

    /// Move the end of the current selection to the character offset `end`,
    /// keeping its start and style. Upstream `updateSelection`.
    ///
    /// The result is an offset selection, as after
    /// [`set_selection`](Self::set_selection): coordinate endpoints from a
    /// local selection are dropped. A selection started empty with
    /// [`start_selection`](Self::start_selection) is extended.
    ///
    /// Written choice: with no selection this does nothing; the upstream
    /// rule for that case is native and not shown. Upstream also takes
    /// optional colors; this method keeps the selection style.
    pub fn update_selection(&mut self, end: usize) {
        if let Some(selection) = &mut self.selection {
            selection.end = end;
            self.local_selection_endpoints = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::text::{EditBuffer, EditorView};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn update_selection_extends_to_the_whole_text() -> TestResult {
        let mut view = EditorView::new(EditBuffer::with_text("hello world"));
        view.set_selection(0, 5);
        view.update_selection(11);

        assert!(view.has_selection());
        let text = view.selected_text().ok_or("no selected text")?;
        assert_eq!(text, "hello world");
        let range = view.selected_range().ok_or("no selected range")?;
        assert_eq!(range, (0, 11));
        Ok(())
    }

    #[test]
    fn update_selection_without_a_selection_does_nothing() -> TestResult {
        let mut view = EditorView::new(EditBuffer::with_text("hello world"));
        assert!(!view.has_selection());

        view.update_selection(4);
        assert!(!view.has_selection());
        assert!(view.selected_range().is_none());
        assert!(view.selected_text().is_none());
        Ok(())
    }
}

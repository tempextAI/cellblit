//! Selection queries on [`TextBufferView`].
//!
//! Upstream `TextBufferView.hasSelection`, `getSelection` and
//! `updateSelection`. The view stays a borrowing builder; these methods read
//! and change the selection it already holds.

use super::TextBufferView;

impl TextBufferView<'_> {
    /// Whether a non-empty range is selected. Upstream `hasSelection`, which
    /// is `getSelection() !== null`: true exactly when
    /// [`selection`](Self::selection) returns `Some`.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    /// The selected character range, normalized and expanded as
    /// [`selected_text`](Self::selected_text) reads it, or `None` when
    /// nothing or an empty range is selected. Upstream `getSelection`.
    #[must_use]
    pub fn selection(&self) -> Option<(usize, usize)> {
        let selection = self.effective_selection()?;
        (!selection.is_empty()).then_some((selection.start, selection.end))
    }

    /// Move the end of the current selection to the character offset `end`,
    /// keeping its start and style. Upstream `updateSelection`.
    ///
    /// Written choice: with no selection this does nothing; the upstream
    /// rule for that case is native and not shown. Upstream also takes
    /// optional colors; this method keeps the style given to
    /// [`set_selection`](Self::set_selection).
    pub fn update_selection(&mut self, end: usize) {
        if let Some(selection) = &mut self.selection {
            selection.end = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::style::Style;
    use crate::text::{TextBuffer, TextBufferView};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn has_selection_follows_set_and_clear() -> TestResult {
        let buffer = TextBuffer::with_text("hello world");
        let mut view = TextBufferView::new(&buffer);
        assert!(!view.has_selection());

        view.set_selection(1, 3, Style::NONE);
        assert!(view.has_selection());
        let range = view.selection().ok_or("no selection after set_selection")?;
        assert_eq!(range, (1, 3));

        view.clear_selection();
        assert!(!view.has_selection());
        assert!(view.selection().is_none());
        Ok(())
    }

    #[test]
    fn update_selection_moves_the_end_and_keeps_the_start() -> TestResult {
        let buffer = TextBuffer::with_text("hello world");
        let mut view = TextBufferView::new(&buffer);
        view.set_selection(1, 3, Style::NONE);
        view.update_selection(5);

        assert!(view.has_selection());
        let range = view
            .selection()
            .ok_or("no selection after update_selection")?;
        assert_eq!(range, (1, 5));
        let text = view.selected_text().ok_or("no selected text")?;
        assert_eq!(text, "ello");
        Ok(())
    }
}

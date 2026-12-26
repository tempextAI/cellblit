//! The `onHighlight` callback on [`CodeRenderable`].
//!
//! Port of upstream `CodeRenderable.onHighlight` (`renderables/Code.ts`,
//! `startHighlight`). After each highlight pass the callback runs once with
//! the highlights and a [`HighlightContext`]. `Some` replaces the highlights;
//! `None` keeps them. The pass runs only when a filetype is set and the
//! content is not empty, and the callback runs even when the list is empty.
//!
//! The highlights feed the chunk builder in `code_on_chunks.rs`.

use std::fmt;

use super::CodeRenderable;
use crate::retained::base::Renderable;
use crate::retained::code_highlight::{
    HighlightContext, OnHighlightCallback, SimpleHighlight, line_start_offsets,
    tokens_to_highlights,
};

/// Holds the optional highlight callback.
///
/// A boxed closure has no `Debug`, and [`CodeRenderable`] derives it, so this
/// wrapper prints only whether a callback is set.
#[derive(Default)]
pub(super) struct OnHighlightSlot(Option<OnHighlightCallback>);

impl fmt::Debug for OnHighlightSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = if self.0.is_some() { "Some(..)" } else { "None" };
        f.debug_tuple("OnHighlightSlot").field(&shown).finish()
    }
}

impl CodeRenderable {
    /// Set or remove the highlight callback, upstream's `onHighlight` setter.
    ///
    /// As upstream does, setting it starts a new highlight pass, so the
    /// callback runs at once when a filetype is set and the content is not
    /// empty.
    pub fn set_on_highlight(&mut self, callback: Option<OnHighlightCallback>) {
        self.on_highlight.0 = callback;
        self.refresh_highlights();
        self.mark_dirty();
    }

    /// Whether a highlight callback is set.
    ///
    /// Upstream's `onHighlight` getter returns the function itself. A boxed
    /// `FnMut` cannot be handed back usefully through `&self`, so this answers
    /// only whether one is set.
    #[must_use]
    pub fn has_on_highlight(&self) -> bool {
        self.on_highlight.0.is_some()
    }

    /// The highlights from the last pass, after the highlight callback.
    ///
    /// Empty when no filetype is set or the content is empty. Ranges are byte
    /// offsets into [`content`](Self::content).
    #[must_use]
    pub fn highlights(&self) -> &[SimpleHighlight] {
        &self.highlights
    }

    /// Rebuild the highlights and run the highlight callback, then rebuild
    /// the chunks that are drawn and run the chunk callback.
    pub(super) fn refresh_highlights(&mut self) {
        self.build_highlights();
        self.refresh_chunks();
    }

    /// Rebuild the highlights from the view's tokens and run the callback.
    fn build_highlights(&mut self) {
        self.highlights.clear();
        let Some(filetype) = self.filetype.as_deref() else {
            return;
        };
        if self.content.is_empty() {
            return;
        }
        let view = self.view.borrow();
        let highlights =
            tokens_to_highlights(view.line_tokens(), &line_start_offsets(&self.content));
        let Some(callback) = self.on_highlight.0.as_mut() else {
            self.highlights = highlights;
            return;
        };
        let context = HighlightContext {
            content: &self.content,
            filetype,
            syntax_style: view.theme(),
        };
        self.highlights = callback(&highlights, &context).unwrap_or(highlights);
    }
}

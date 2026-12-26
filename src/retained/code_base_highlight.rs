//! The `baseHighlight` setting on [`CodeRenderable`].
//!
//! Port of upstream `CodeRenderable.baseHighlight` (`renderables/Code.ts`).
//! While a base group is set, the renderable draws from styled chunks built
//! by [`highlights_to_text_chunks`](crate::retained::highlights_to_text_chunks)
//! instead of from the view's tokens.

use super::CodeRenderable;
use crate::retained::base::Renderable;

impl CodeRenderable {
    /// Set or clear the base highlight group, upstream's `baseHighlight`
    /// setter.
    ///
    /// The base group styles text that no highlight covers, and every
    /// highlighted run starts from its style. A new value marks the
    /// renderable dirty and rebuilds the drawn chunks, as upstream
    /// invalidates its highlights; an unchanged value does nothing.
    pub fn set_base_highlight(&mut self, group: Option<String>) {
        if self.base_highlight != group {
            self.base_highlight = group;
            self.refresh_chunks();
            self.mark_dirty();
        }
    }

    /// The base highlight group, upstream's `baseHighlight` getter.
    #[must_use]
    pub fn base_highlight(&self) -> Option<&str> {
        self.base_highlight.as_deref()
    }
}

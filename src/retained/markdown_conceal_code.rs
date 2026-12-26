//! Upstream `concealCode` on the retained markdown renderable.

use crate::retained::Renderable;
use crate::retained::markdown::MarkdownRenderable;

impl MarkdownRenderable {
    /// Whether code-block syntax markers are to be concealed (upstream
    /// `concealCode`). Default false, as upstream. Carried, not applied; see
    /// [`set_conceal_code`](Self::set_conceal_code).
    #[must_use]
    pub const fn conceal_code(&self) -> bool {
        self.conceal_code
    }

    /// Set whether code-block syntax markers are to be concealed (upstream
    /// `concealCode`). Marks the renderable dirty only when the value
    /// changes, as upstream's setter marks its style dirty only on a change.
    ///
    /// Upstream passes `concealCode` as the `conceal` option of every
    /// `CodeRenderable` it creates for a fenced code block (`Markdown.ts`
    /// :1131) and sets it on an existing code-block renderable when the block
    /// updates (`Markdown.ts` :1198). This crate carries the flag only: it
    /// does not forward it to hosted `CodeRenderable` children, which keep
    /// the renderable's [`conceal`](Self::conceal) flag, and drawing does not
    /// change. A render-node hook reads it through
    /// [`RenderNodeContext::conceal_code`](super::RenderNodeContext::conceal_code).
    pub fn set_conceal_code(&mut self, conceal_code: bool) {
        if self.conceal_code != conceal_code {
            self.conceal_code = conceal_code;
            self.mark_dirty();
        }
    }
}

//! Cache clearing, style refresh and live table options on the retained
//! markdown renderable.
//!
//! Upstream `MarkdownRenderable` (`src/renderables/Markdown.ts` of
//! `anomalyco/opentui`) has `clearCache`, which drops the parse state and the
//! block states and rebuilds the blocks, `refreshStyles`, which re-renders the
//! blocks with the current style, and a `tableOptions` setter that applies the
//! new options to every hosted table (`applyTableOptionsToBlocks`).
//!
//! A hosted child copies the style, the flags and the table options when it
//! is built. [`MarkdownRenderable::set_style`] drops hosted children so the
//! next lifecycle pass rebuilds them through the render-node callback. A
//! hosted child is a boxed `Renderable` with no downcast, so rebuilding it
//! replaces upstream's in-place setters.

use super::MarkdownRenderable;
use crate::retained::Renderable;

impl MarkdownRenderable {
    /// Drop every hosted child, the cached block states, the shared layout
    /// cache, and any kept streaming rows, so the next pass rebuilds them
    /// fresh, and redraw. Upstream `clearCache`.
    pub fn clear_cache(&mut self) {
        self.invalidate_look();
        self.invalidate_parsed(false);
        self.drop_hosted_children();
        self.mark_dirty();
    }

    /// Rebuild the hosted children and cached layout with the current style and
    /// flags, and redraw. Upstream `refreshStyles`.
    ///
    /// Every hosted child is rebuilt on the next lifecycle pass and gets a
    /// new handle. [`set_style`](Self::set_style) already does this for a
    /// style change.
    pub fn refresh_styles(&mut self) {
        self.invalidate_look();
        self.drop_hosted_children();
        self.mark_dirty();
    }

    /// Drop every hosted child and block state. The next pass rebuilds them,
    /// through the render-node hook when one is set.
    pub(super) fn drop_hosted_children(&mut self) {
        self.clear_hosted_blocks();
        self.reconciled_render_node = None;
    }

    /// Drop the hosted table children so the next pass rebuilds them with the
    /// current table options. Other hosted blocks keep their children. Only
    /// block-children mode with no render-node hook hosts tables; otherwise
    /// this does nothing.
    pub(super) fn drop_hosted_tables(&mut self) {
        if !self.block_children || self.render_node.is_some() {
            return;
        }
        let handles: Vec<_> = self
            .blocks
            .iter_mut()
            .filter(|block| block.table_cells.is_some())
            .filter_map(|block| block.hosted.take().map(|hosted| hosted.handle))
            .collect();
        for handle in handles {
            self.destroy_hosted(handle);
        }
        self.reconciled_key = None;
    }
}

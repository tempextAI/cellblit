//! The `onChunks` callback and drawing from chunks on [`CodeRenderable`].
//!
//! Port of upstream `CodeRenderable.onChunks` (`renderables/Code.ts`,
//! `startHighlight`). After the highlights are built, styled chunks are built
//! from them with
//! [`highlights_to_text_chunks_with_conceal`](crate::retained::highlights_to_text_chunks_with_conceal),
//! with conceal on when [`CodeRenderable::conceal`] is true.
//! Source ranges are collected only when a chunk callback is set. The
//! callback runs once per pass with the chunks and a [`ChunkRenderContext`];
//! `Some` replaces the chunks and `None` keeps them.
//!
//! Written difference from upstream: upstream always draws its chunks. Here
//! the chunks are drawn only while a chunk callback or a base highlight is
//! set, or while conceal is on and a current highlight conceals (it has
//! `meta.conceal` or `meta.conceal_lines` set, or its group is `conceal` or
//! starts with `conceal.`). Otherwise the view's tokens are drawn as before,
//! so existing output does not change. The tokenizers in this crate never
//! produce a concealing highlight, so only a highlight callback can reach
//! conceal. As for highlights, the pass runs only when a
//! filetype is set and the content is not empty.

use std::fmt;

use super::CodeRenderable;
use super::conceal_lines::conceal_lines_source_map;
use crate::retained::base::Renderable;
use crate::retained::code_chunks::highlights_to_text_chunks_with_conceal;
use crate::retained::code_highlight::SimpleHighlight;
use crate::retained::code_highlight::{ChunkRenderContext, OnChunksCallback};
use crate::text::split_chunk_lines;

/// Holds the optional chunk callback.
///
/// A boxed closure has no `Debug`, and [`CodeRenderable`] derives it, so this
/// wrapper prints only whether a callback is set.
#[derive(Default)]
pub(super) struct OnChunksSlot(Option<OnChunksCallback>);

impl fmt::Debug for OnChunksSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = if self.0.is_some() { "Some(..)" } else { "None" };
        f.debug_tuple("OnChunksSlot").field(&shown).finish()
    }
}

impl CodeRenderable {
    /// Set or remove the chunk callback, upstream's `onChunks` setter.
    ///
    /// As upstream does, setting it starts a new pass, so the callback runs
    /// at once when a filetype is set and the content is not empty. While a
    /// callback is set, the renderable draws the chunks it returns.
    pub fn set_on_chunks(&mut self, callback: Option<OnChunksCallback>) {
        self.on_chunks.0 = callback;
        self.refresh_chunks();
        self.mark_dirty();
    }

    /// Whether a chunk callback is set.
    ///
    /// Upstream's `onChunks` getter returns the function itself. A boxed
    /// `FnMut` cannot be handed back usefully through `&self`, so this answers
    /// only whether one is set.
    #[must_use]
    pub fn has_on_chunks(&self) -> bool {
        self.on_chunks.0.is_some()
    }

    /// Rebuild the drawn chunks from the current highlights and run the
    /// chunk callback. Leaves token drawing in place when no chunk callback
    /// and no base highlight is set and nothing is concealed.
    pub(super) fn refresh_chunks(&mut self) {
        self.chunk_lines = None;
        self.rendered_line_sources = None;
        self.sync_rendered_rows();
        self.streaming_preview.showing = false;
        let Some(filetype) = self.filetype.as_deref() else {
            return;
        };
        let conceals = self.conceal && self.highlights.iter().any(conceals_text);
        if self.content.is_empty()
            || (self.on_chunks.0.is_none() && self.base_highlight.is_none() && !conceals)
        {
            return;
        }
        let view = self.view.borrow();
        let theme = view.theme();
        let mut ranges = self.on_chunks.0.is_some().then(Vec::new);
        let chunks = highlights_to_text_chunks_with_conceal(
            &self.content,
            &self.highlights,
            theme,
            self.base_highlight.as_deref(),
            self.conceal,
            ranges.as_mut(),
        );
        // A chunk callback can rewrite the text, so the map is built only
        // without one, as upstream does.
        if self.on_chunks.0.is_none() {
            self.rendered_line_sources =
                conceal_lines_source_map(&self.content, &self.highlights, self.conceal);
        }
        let chunks = match self.on_chunks.0.as_mut() {
            Some(callback) => {
                let context = ChunkRenderContext {
                    content: &self.content,
                    filetype,
                    syntax_style: theme,
                    highlights: &self.highlights,
                    source_ranges: ranges.as_deref(),
                };
                callback(&chunks, &context).unwrap_or(chunks)
            }
            None => chunks,
        };
        self.chunk_lines = Some(split_chunk_lines(&chunks));
        drop(view);
        self.sync_rendered_rows();
    }
}

/// Whether a highlight changes the text when conceal is on: it has
/// `meta.conceal` or `meta.conceal_lines` set, or its group is `conceal` or
/// starts with `conceal.`.
fn conceals_text(highlight: &SimpleHighlight) -> bool {
    highlight
        .meta
        .as_ref()
        .is_some_and(|meta| meta.conceal.is_some() || meta.conceal_lines.is_some())
        || highlight.group == "conceal"
        || highlight.group.starts_with("conceal.")
}

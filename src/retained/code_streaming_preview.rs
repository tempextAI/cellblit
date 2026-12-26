//! The initial styled text and the streaming preview of [`CodeRenderable`].
//!
//! Port of upstream `initialStyledText` and `updateStreamingPreview` on
//! `CodeRenderable` (`src/renderables/Code.ts` of `anomalyco/opentui`).
//! Upstream highlights in a worker, so it draws the initial styled text as a
//! placeholder until the highlight pass answers. This crate highlights
//! synchronously, so there is no wait to fill.
//!
//! Written differences from upstream:
//!
//! - [`initial_styled_text`](CodeRenderable::initial_styled_text) is carried,
//!   not applied, for the same reason `draw_unstyled_text` is: content is
//!   styled before [`set_content`](CodeRenderable::set_content) returns, so
//!   setting the styled text never changes what is drawn.
//! - [`update_streaming_preview`](CodeRenderable::update_streaming_preview)
//!   sets the content without running the highlight pass, because the
//!   synchronous pass would replace the preview before it could be drawn. The
//!   highlights are cleared and the preview draws until the next pass:
//!   `set_content` (even with the same text), `append_content`,
//!   `set_filetype`, `set_theme`, `set_on_highlight`, `set_on_chunks` or
//!   `set_base_highlight`. As upstream's pass does, that pass always replaces
//!   the preview, even when it changes nothing else.

use super::CodeRenderable;
use crate::retained::base::Renderable;
use crate::text::{StyledText, split_chunk_lines};

/// The upstream streaming state kept on a [`CodeRenderable`].
#[derive(Debug, Default)]
pub(super) struct StreamingPreview {
    /// Upstream's `initialStyledText`.
    pub(super) initial_styled_text: Option<StyledText>,
    /// Whether the drawn chunks are a preview that no highlight pass has
    /// replaced yet. While it is set, `set_content` runs the pass even for
    /// unchanged text.
    pub(super) showing: bool,
}

impl CodeRenderable {
    /// The initial styled text (upstream `initialStyledText`), if one is set.
    #[must_use]
    pub fn initial_styled_text(&self) -> Option<&StyledText> {
        self.streaming_preview.initial_styled_text.as_ref()
    }

    /// Set the initial styled text (upstream `initialStyledText`).
    ///
    /// Carried, not applied: highlighting is synchronous, so the styled text
    /// is never needed as a placeholder and setting it does not change what
    /// is drawn. Upstream shows it at once only while a highlight pass is
    /// running, which never happens here.
    pub fn set_initial_styled_text(&mut self, styled: Option<StyledText>) {
        self.streaming_preview.initial_styled_text = styled;
    }

    /// Set the content and draw `styled` in its place until the next
    /// highlight pass (upstream `updateStreamingPreview`).
    ///
    /// The styled text is kept as the
    /// [`initial_styled_text`](CodeRenderable::initial_styled_text). The
    /// highlight pass does not run here, and the highlights are cleared; the
    /// next pass replaces the preview with the highlighted content.
    pub fn update_streaming_preview(&mut self, content: impl Into<String>, styled: StyledText) {
        self.content = content.into();
        self.view.borrow_mut().set_content(&self.content);
        self.highlights.clear();
        self.chunk_lines = Some(split_chunk_lines(&styled.chunks));
        // The preview is new text; a map built for an earlier concealed pass
        // would renumber its rows.
        self.rendered_line_sources = None;
        self.sync_rendered_rows();
        self.reapply_selection_after_content_change();
        self.streaming_preview.initial_styled_text = Some(styled);
        self.streaming_preview.showing = true;
        self.mark_dirty();
    }
}

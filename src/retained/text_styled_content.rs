//! The styled content of [`TextRenderable`].
//!
//! Port of the `StyledText` side of upstream `content` and `chunks` on
//! `TextRenderable` (`src/renderables/Text.ts` of `anomalyco/opentui`).
//! [`TextRenderable::content`] keeps returning plain text, so this is a second
//! getter rather than a changed return type.

use super::TextRenderable;
use crate::text::StyledText;

impl TextRenderable {
    /// Return the stored styled content, as upstream's `content` getter does;
    /// its `chunks` field is upstream's `chunks` getter.
    ///
    /// Content set with [`set_content`](Self::set_content) or built with
    /// [`new`](Self::new) is one unstyled chunk. Content from
    /// [`TextOptions::default`](crate::retained::TextOptions) has zero chunks,
    /// where upstream's default empty string gives one empty chunk.
    #[must_use]
    pub fn styled_content(&self) -> &StyledText {
        &self.styled_content
    }
}

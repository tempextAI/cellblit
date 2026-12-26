//! Highlight access of the editor core, for the shared editor trait. Each
//! method mirrors a highlight method of upstream's `EditBufferRenderable`,
//! which forwards to the edit buffer. None of them marks the renderable
//! dirty; the caller does. None of them reports an edit.

use super::EditorCore;
use crate::highlight::SyntaxStyleRegistry;
use crate::text::{Highlight, TextBuffer};
use std::sync::Arc;

impl EditorCore {
    /// The text buffer that the editor draws.
    pub(in crate::retained) fn text_buffer_mut(&mut self) -> &mut TextBuffer {
        self.editor.get_mut().edit_buffer_mut().buffer_mut()
    }

    /// Upstream `addHighlight`: character columns on one line. An absent
    /// priority is `0`.
    pub(in crate::retained) fn add_highlight(&mut self, line: usize, highlight: Highlight) {
        let Highlight {
            start,
            end,
            style_id,
            priority,
            hl_ref,
        } = highlight;
        self.text_buffer_mut().add_highlight_with_style_id(
            line,
            start,
            end,
            style_id,
            priority.unwrap_or(0),
            hl_ref,
        );
    }

    /// Upstream `addHighlightByCharRange`: character offsets into the whole
    /// buffer. An absent priority is `0`.
    pub(in crate::retained) fn add_highlight_by_char_range(&mut self, highlight: Highlight) {
        let Highlight {
            start,
            end,
            style_id,
            priority,
            hl_ref,
        } = highlight;
        self.text_buffer_mut()
            .add_highlight_by_char_range_with_style_id(
                start,
                end,
                style_id,
                priority.unwrap_or(0),
                hl_ref,
            );
    }

    /// Upstream `getLineHighlights`.
    pub(in crate::retained) fn line_highlights(&self, line: usize) -> Vec<Highlight> {
        self.editor
            .borrow()
            .edit_buffer()
            .buffer()
            .line_highlights(line)
    }

    /// Upstream `syntaxStyle`.
    pub(in crate::retained) fn syntax_style(&self) -> Option<Arc<SyntaxStyleRegistry>> {
        self.editor
            .borrow()
            .edit_buffer()
            .buffer()
            .syntax_styles()
            .cloned()
    }
}

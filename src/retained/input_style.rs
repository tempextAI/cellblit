//! Style getters and setters of the editor core, for the shared editor trait.
//! Each one mirrors a style accessor of upstream's `EditBufferRenderable`.
//! None of them marks the renderable dirty; the caller does. None of them
//! reports an edit.

use super::EditorCore;
use crate::color::Rgba;
use crate::style::{Style, TextAttributes};

impl EditorCore {
    /// The default style of the text buffer, which the editor draws for text
    /// that has no style of its own.
    fn default_text_style(&self) -> Style {
        self.editor.borrow().edit_buffer().buffer().default_style()
    }

    /// Change the default style of the text buffer, as upstream's
    /// `setDefaultFg` and `setDefaultAttributes` do.
    fn update_default_text_style(&mut self, change: impl FnOnce(&mut Style)) {
        let buffer = self.editor.get_mut().edit_buffer_mut().buffer_mut();
        let mut style = buffer.default_style();
        change(&mut style);
        buffer.set_default_style(style);
    }

    /// Upstream `textColor`.
    pub(in crate::retained) fn text_color(&self) -> Option<Rgba> {
        self.default_text_style().fg
    }

    /// Upstream `textColor` setter. `None` goes back to the foreground of the
    /// edit buffer's theme, which is what a new editor draws.
    pub(in crate::retained) fn set_text_color(&mut self, color: Option<Rgba>) {
        let theme_fg = self
            .editor
            .borrow()
            .edit_buffer()
            .highlighted_buffer()
            .theme()
            .default_style()
            .fg;
        self.update_default_text_style(|style| style.fg = color.or(theme_fg));
    }

    /// Upstream `attributes`.
    pub(in crate::retained) fn attributes(&self) -> TextAttributes {
        self.default_text_style().attributes
    }

    /// Upstream `attributes` setter.
    pub(in crate::retained) fn set_attributes(&mut self, attributes: TextAttributes) {
        self.update_default_text_style(|style| style.attributes = attributes);
    }

    /// Upstream `backgroundColor`: the fill behind the editor.
    pub(in crate::retained) const fn background_color(&self) -> Option<Rgba> {
        self.background_color
    }

    /// Upstream `backgroundColor` setter.
    pub(in crate::retained) const fn set_background_color(&mut self, color: Option<Rgba>) {
        self.background_color = color;
    }

    /// Upstream `selectionFg`.
    pub(in crate::retained) const fn selection_fg(&self) -> Option<Rgba> {
        self.selection_fg
    }

    /// Upstream `selectionFg` setter.
    pub(in crate::retained) const fn set_selection_fg(&mut self, color: Option<Rgba>) {
        self.selection_fg = color;
    }
}

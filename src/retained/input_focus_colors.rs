//! The focused colors of [`TextareaRenderable`].
//!
//! Port of upstream `focusedBackgroundColor` and `focusedTextColor` on
//! `TextareaRenderable` (`src/renderables/Textarea.ts` of
//! `anomalyco/opentui`). The colors are used only when the text area draws
//! while focused. `background_color` and `text_color` keep returning and
//! setting the unfocused colors, as upstream's getters and setters do.
//!
//! As upstream's `updateColors` does, the focused text color is put in the
//! text buffer's default style when the state changes (`focus`, `blur`, and
//! the two text color setters), not on each draw, so a focused text area
//! does not lay its text out again on every frame. While it is there, the
//! unfocused text color is kept in a private field.
//!
//! Written difference from upstream: the fallback of an unset focused color
//! is resolved when it is used, not fixed in the constructor. A text area
//! with no focused colors draws the same cells focused or not, including a
//! background set after `new`.

use super::TextareaRenderable;
use crate::color::Rgba;
use crate::retained::Renderable;
use crate::style::Style;

impl TextareaRenderable {
    /// The fill drawn behind the text area while it is focused (upstream
    /// `focusedBackgroundColor`). `None` means the background color is drawn
    /// while focused too.
    #[must_use]
    pub const fn focused_background_color(&self) -> Option<Rgba> {
        self.focused_background_color
    }

    /// Set the fill drawn behind the text area while it is focused. `None`
    /// draws the background color while focused. The background color and
    /// its getter are not changed.
    pub fn set_focused_background_color(&mut self, color: Option<Rgba>) {
        if self.focused_background_color != color {
            self.focused_background_color = color;
            self.mark_dirty();
        }
    }

    /// The text color drawn while the text area is focused (upstream
    /// `focusedTextColor`). `None` means the text color is drawn while
    /// focused too.
    #[must_use]
    pub const fn focused_text_color(&self) -> Option<Rgba> {
        self.focused_text_color
    }

    /// Set the text color drawn while the text area is focused. `None` draws
    /// the text color while focused. The text color and its getter are not
    /// changed.
    pub fn set_focused_text_color(&mut self, color: Option<Rgba>) {
        if self.focused_text_color != color {
            let unfocused = self.unfocused_text_color();
            self.focused_text_color = color;
            self.apply_text_color(unfocused);
            self.mark_dirty();
        }
    }

    /// The fill to draw now: the focused background while focused, if set,
    /// else the background color.
    pub(in crate::retained) fn drawn_background_color(&self) -> Option<Rgba> {
        let background = self.core.background_color;
        if self.core.focused {
            self.focused_background_color.or(background)
        } else {
            background
        }
    }

    /// Whether the focused text color is in the text buffer's default style
    /// now: focused, with a focused text color set.
    const fn focused_text_applied(&self) -> bool {
        self.core.focused && self.focused_text_color.is_some()
    }

    /// The text color drawn while not focused, which the text color getter
    /// returns.
    pub(in crate::retained) fn unfocused_text_color(&self) -> Option<Rgba> {
        if self.focused_text_applied() {
            self.unfocused_text_color
        } else {
            self.core.text_color()
        }
    }

    /// Set the text color drawn while not focused. `None` goes back to the
    /// foreground of the edit buffer's theme. While the focused text color is
    /// applied, it stays in the default style.
    pub(in crate::retained) fn set_unfocused_text_color(&mut self, color: Option<Rgba>) {
        self.core.set_text_color(color);
        let unfocused = self.core.text_color();
        self.apply_text_color(unfocused);
    }

    /// Focus or blur, and put the text color of the new state in the
    /// default style.
    pub(in crate::retained) fn set_focused_state(&mut self, focused: bool) {
        let unfocused = self.unfocused_text_color();
        self.core.focused = focused;
        self.apply_text_color(unfocused);
    }

    /// Keep `unfocused` as the unfocused text color, and put the text color
    /// to draw in the current state in the text buffer's default style. The
    /// style is written only when its foreground changes, since each write
    /// makes the editor lay its text out again.
    fn apply_text_color(&mut self, unfocused: Option<Rgba>) {
        self.unfocused_text_color = unfocused;
        let drawn = if self.focused_text_applied() {
            self.focused_text_color
        } else {
            unfocused
        };
        let buffer = self.core.text_buffer_mut();
        let style = buffer.default_style();
        if style.fg != drawn {
            buffer.set_default_style(Style { fg: drawn, ..style });
        }
    }
}

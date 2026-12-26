//! Cursor, scroll and tab indicator settings of the editor core, for the
//! shared editor trait. Each one mirrors an accessor of upstream's
//! `EditBufferRenderable`: `showCursor`, `cursorStyle`, `scrollMargin`,
//! `scrollSpeed`, `tabIndicator` and `tabIndicatorColor`. None of them marks
//! the renderable dirty; the caller does. None of them reports an edit.

use super::EditorCore;
use crate::color::Rgba;
use crate::style::{Style, TextAttributes};
use crate::terminal::CursorStyle;

/// The cursor and scroll settings that the editor view does not keep itself.
/// The scroll margin lives in the editor view, which reads it when it
/// scrolls to the cursor.
#[derive(Clone, Copy, Debug)]
pub(in crate::retained) struct DrawSettings {
    show_cursor: bool,
    cursor_style: CursorStyle,
    scroll_speed: f32,
    tab_indicator: Option<char>,
    tab_indicator_color: Option<Rgba>,
}

impl Default for DrawSettings {
    /// Upstream's defaults: the cursor is shown as a block, and the scroll
    /// speed is 16.
    fn default() -> Self {
        Self {
            show_cursor: true,
            cursor_style: CursorStyle::Block,
            scroll_speed: 16.0,
            tab_indicator: None,
            tab_indicator_color: None,
        }
    }
}

impl EditorCore {
    /// Whether the caret is drawn: the editor has focus and the cursor is
    /// shown (upstream `renderCursor` returns early otherwise).
    pub(in crate::retained) const fn caret_visible(&self) -> bool {
        self.focused && self.draw.show_cursor
    }

    /// The style a caret cell is drawn in, given the surrounding text style.
    ///
    /// When the caret is not visible, the text style comes back, which is how
    /// the caret is hidden: the cell is drawn like every other cell. A block
    /// or bar caret fills the cell with the cursor color. An underline caret
    /// keeps the text background and underlines the glyph in the cursor
    /// color.
    pub(in crate::retained) fn caret_style(&self, text: Style) -> Style {
        if !self.caret_visible() {
            return text;
        }
        let cursor = self.cursor_color.unwrap_or(Rgba::WHITE);
        match self.draw.cursor_style {
            CursorStyle::Underline => Style {
                fg: Some(cursor),
                bg: text.bg,
                attributes: text.attributes | TextAttributes::UNDERLINE,
            },
            // A cell cannot hold a thin bar beside its glyph, so the bar is
            // drawn as the block is.
            CursorStyle::Block | CursorStyle::Bar => Style {
                fg: text.bg.or(Some(Rgba::BLACK)),
                bg: Some(cursor),
                attributes: text.attributes,
            },
        }
    }

    /// Upstream `showCursor`.
    pub(in crate::retained) const fn show_cursor(&self) -> bool {
        self.draw.show_cursor
    }

    /// Upstream `showCursor` setter.
    pub(in crate::retained) const fn set_show_cursor(&mut self, show: bool) {
        self.draw.show_cursor = show;
    }

    /// Upstream `cursorStyle`.
    pub(in crate::retained) const fn cursor_style(&self) -> CursorStyle {
        self.draw.cursor_style
    }

    /// Upstream `cursorStyle` setter.
    pub(in crate::retained) const fn set_cursor_style(&mut self, style: CursorStyle) {
        self.draw.cursor_style = style;
    }

    /// Upstream `scrollMargin`: the fraction of the viewport kept between the
    /// cursor and the edge it moves toward.
    pub(in crate::retained) fn scroll_margin(&self) -> f32 {
        self.editor.borrow().scroll_margin()
    }

    /// Upstream `scrollMargin` setter. The editor view holds the value
    /// between 0 and 0.5.
    pub(in crate::retained) fn set_scroll_margin(&mut self, margin: f32) {
        self.editor.get_mut().set_scroll_margin(margin);
    }

    /// Upstream `scrollSpeed`.
    pub(in crate::retained) const fn scroll_speed(&self) -> f32 {
        self.draw.scroll_speed
    }

    /// Upstream `scrollSpeed` setter, which keeps the value at 0 or above.
    pub(in crate::retained) const fn set_scroll_speed(&mut self, speed: f32) {
        self.draw.scroll_speed = speed.max(0.0);
    }

    /// Upstream `tabIndicator`.
    pub(in crate::retained) const fn tab_indicator(&self) -> Option<char> {
        self.draw.tab_indicator
    }

    /// Upstream `tabIndicator` setter. Returns whether the value changed.
    pub(in crate::retained) fn set_tab_indicator(&mut self, indicator: Option<char>) -> bool {
        let changed = self.draw.tab_indicator != indicator;
        self.draw.tab_indicator = indicator;
        changed
    }

    /// Upstream `tabIndicatorColor`.
    pub(in crate::retained) const fn tab_indicator_color(&self) -> Option<Rgba> {
        self.draw.tab_indicator_color
    }

    /// Upstream `tabIndicatorColor` setter. Returns whether the value changed.
    pub(in crate::retained) fn set_tab_indicator_color(&mut self, color: Option<Rgba>) -> bool {
        let changed = self.draw.tab_indicator_color != color;
        self.draw.tab_indicator_color = color;
        changed
    }

    /// The tab indicator the editor view draws, given the surrounding text
    /// style: the indicator color, else the default foreground, else white,
    /// as `TextRenderable` draws it.
    pub(in crate::retained) fn tab_indicator_for(&self, text: Style) -> Option<(char, Rgba)> {
        let color = self.draw.tab_indicator_color.or(text.fg);
        self.draw
            .tab_indicator
            .map(|ch| (ch, color.unwrap_or(Rgba::WHITE)))
    }
}

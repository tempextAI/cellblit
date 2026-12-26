//! The tab indicator and truncation of a [`CodeView`] row.
//!
//! Upstream's text buffer view (`src/renderables/TextBufferRenderable.ts`
//! of `anomalyco/opentui`) draws the tab indicator in the first cell of
//! each tab, in the indicator colour over the text's background, and, when
//! truncation is on and the wrap mode is none, an ellipsis in the last
//! column of a line wider than the view.
//!
//! By default, unwrapped rows use two columns per tab and wrapped rows use
//! four-column stops. An explicit tab width uses stops relative to the first
//! text cell, independent of indentation, alignment and horizontal scroll.
//!
//! Sideways scroll follows the same view: while the wrap mode is none, the
//! text is drawn shifted left by the offset and clipped to the code area,
//! and the gutter stays put. The offset is at most the widest line's drawn
//! width minus the code-area width, and is 0 while a wrap mode is set. A
//! character cut by the left edge, such as the right half of a wide
//! character, draws as blank cells. With an offset, truncation puts the
//! ellipsis in the last column when the line goes on past the visible
//! right edge. With no indicator, truncation off and offset 0, nothing here
//! changes the rows.

use super::CodeView;
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::style::Style;
use crate::text::WrapMode;

/// Columns a tab takes in [`OptimizedBuffer::draw_text`].
const DRAWN_TAB_COLUMNS: u32 = 2;

/// The caller's tab indicator, truncation and sideways offset.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RowLayout {
    tab_indicator: Option<(char, Rgba)>,
    truncate: bool,
    /// The requested offset in cells; [`CodeView::scroll_x`] clamps it.
    scroll_x: u32,
}

impl CodeView {
    /// Draw `indicator` in its colour in the first cell of each tab, and,
    /// when `truncate` is set, an ellipsis in the last column of a line
    /// wider than the code area. Truncation applies to unwrapped rows only.
    pub(crate) fn set_row_layout(&mut self, indicator: Option<(char, Rgba)>, truncate: bool) {
        self.row_layout.tab_indicator = indicator;
        self.row_layout.truncate = truncate;
    }

    /// The tab indicator and its colour, if one is set.
    pub(super) const fn tab_indicator(&self) -> Option<(char, Rgba)> {
        self.row_layout.tab_indicator
    }

    /// Ask for a sideways offset of `scroll_x` cells. The offset in force,
    /// [`scroll_x`](Self::scroll_x), is clamped to
    /// [`max_scroll_x`](Self::max_scroll_x) when it is read, so a later
    /// resize or content change cannot leave it out of range.
    pub(crate) fn set_scroll_x(&mut self, scroll_x: u32) {
        self.row_layout.scroll_x = scroll_x;
    }

    /// The sideways offset in force, in cells: 0 while a wrap mode is set.
    pub(crate) fn scroll_x(&self) -> u32 {
        self.row_layout.scroll_x.min(self.max_scroll_x())
    }

    /// Positive first-line indent applied to unwrapped rows (0 when <= 0).
    pub(super) fn unwrapped_first_line_indent(&self) -> u32 {
        let width = self.viewport().width.saturating_sub(self.gutter_width());
        let indent = self.first_line_indent.cast_unsigned();
        if indent < width && self.first_line_indent > 0 {
            indent
        } else {
            0
        }
    }

    /// Advance from a row-relative column, including any preceding styled runs.
    pub(crate) fn unwrapped_column_after(&self, start: u32, text: &str) -> u32 {
        let Some(tab) = self.tab_width else {
            return start.saturating_add(drawn_width(text));
        };
        let tab = u32::from(tab.max(1));
        let mut col = start;
        for (i, part) in text.split('\t').enumerate() {
            if i > 0 {
                col = col.saturating_add(tab - col % tab);
            }
            col = super::helpers::advance(col, part);
        }
        col
    }

    /// The widest line's drawn width minus the code-area width, at least
    /// 0, and 0 while a wrap mode is set.
    pub(crate) fn max_scroll_x(&self) -> u32 {
        if self.wrap_mode != WrapMode::None {
            return 0;
        }
        let vp = self.scroll.viewport();
        let content_w = vp.width - self.gutter_width().min(vp.width);
        let indent = self.unwrapped_first_line_indent();
        let widest = self
            .lines
            .iter()
            .map(|line| indent.saturating_add(self.unwrapped_column_after(0, line)))
            .max()
            .unwrap_or(0);
        widest.saturating_sub(content_w)
    }

    /// Draw `text`, whose first cell is at column `x` of the unshifted row,
    /// as [`OptimizedBuffer::draw_text`] does, shifted left by the sideways
    /// offset, then the tab indicator over the first cell of each tab.
    /// Characters left of the code area are skipped, and one cut by its
    /// left edge draws as blank cells. Returns the width the text takes in
    /// the unshifted row, tabs included.
    pub(super) fn draw_code_text(
        &self,
        buffer: &mut OptimizedBuffer,
        (row_origin, x): (u32, u32),
        y: u32,
        text: &str,
        style: Style,
    ) -> u32 {
        let scroll = self.scroll_x();
        if scroll == 0 {
            return self.draw_unshifted(buffer, x, x.saturating_sub(row_origin), y, text, style);
        }
        let vp = self.scroll.viewport();
        let left = vp.x.saturating_add(self.gutter_width().min(vp.width));
        let edge = left.saturating_add(scroll);
        let mut col = x;
        let mut encoded = [0_u8; 4];
        for (index, ch) in text.char_indices() {
            if col >= edge
                && let Some(rest) = text.get(index..)
            {
                let rest_width = self.draw_unshifted(
                    buffer,
                    col - scroll,
                    col.saturating_sub(row_origin),
                    y,
                    rest,
                    style,
                );
                return col.saturating_sub(x).saturating_add(rest_width);
            }
            let advance = if ch == '\t'
                && let Some(tab) = self.tab_width
            {
                let tab = u32::from(tab.max(1));
                tab - col.saturating_sub(row_origin) % tab
            } else {
                cell_width(ch, &mut encoded)
            };
            let next = col.saturating_add(advance);
            // The cells of a character cut by the left edge draw blank,
            // so half a wide character never shows.
            for blank in edge..next {
                buffer.draw_text(blank - scroll, y, " ", style);
            }
            col = next;
        }
        col.saturating_sub(x)
    }

    /// Draw `text` at `x` as [`OptimizedBuffer::draw_text`] does, then the
    /// tab indicator over the first cell of each tab. Returns the width the
    /// text took, tabs included.
    fn draw_unshifted(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        start: u32,
        y: u32,
        text: &str,
        style: Style,
    ) -> u32 {
        if let Some(tab_width) = self.tab_width {
            let tab = u32::from(tab_width.max(1));
            let mut col = x;
            let mut encoded = [0_u8; 4];
            for (i, part) in text.split('\t').enumerate() {
                if i > 0 {
                    if let Some((indicator, color)) = self.row_layout.tab_indicator {
                        buffer.draw_text(
                            col,
                            y,
                            indicator.encode_utf8(&mut encoded),
                            style.with_fg(color),
                        );
                    }
                    let used = start.saturating_add(col.saturating_sub(x));
                    col = col.saturating_add(tab - used % tab);
                }
                if !part.is_empty() {
                    buffer.draw_text(col, y, part, style);
                    let w = u32::try_from(crate::unicode::display_width(part)).unwrap_or(u32::MAX);
                    col = col.saturating_add(w);
                }
            }
            return col.saturating_sub(x);
        }
        buffer.draw_text(x, y, text, style);
        let Some((indicator, color)) = self.row_layout.tab_indicator else {
            return drawn_width(text);
        };
        let mut col = x;
        let mut encoded = [0_u8; 4];
        for ch in text.chars() {
            if ch == '\t' {
                buffer.draw_text(
                    col,
                    y,
                    indicator.encode_utf8(&mut encoded),
                    style.with_fg(color),
                );
                col = col.saturating_add(DRAWN_TAB_COLUMNS);
            } else {
                col = col.saturating_add(cell_width(ch, &mut encoded));
            }
        }
        col.saturating_sub(x)
    }

    /// Draw the ellipsis in the last column of the code area when
    /// truncation is on and the drawn line, `line_width` columns wide in
    /// the unshifted row, goes on past the visible right edge: with offset
    /// 0, when it is wider than `content_w`.
    pub(super) fn draw_truncation(
        &self,
        buffer: &mut OptimizedBuffer,
        (content_x, content_w): (u32, u32),
        y: u32,
        line_width: u32,
    ) {
        let visible = line_width.saturating_sub(self.scroll_x());
        if !self.row_layout.truncate || content_w == 0 || visible <= content_w {
            return;
        }
        let x = content_x.saturating_add(content_w - 1);
        buffer.draw_text(x, y, "…", self.base_style());
    }
}

/// Columns `ch` takes in [`OptimizedBuffer::draw_text`].
fn cell_width(ch: char, encoded: &mut [u8; 4]) -> u32 {
    if ch == '\t' {
        return DRAWN_TAB_COLUMNS;
    }
    let width = crate::unicode::display_width(ch.encode_utf8(encoded));
    u32::try_from(width).unwrap_or(u32::MAX)
}

/// Width of `text` as [`OptimizedBuffer::draw_text`] lays it out: display
/// width plus two columns for each tab.
fn drawn_width(text: &str) -> u32 {
    let tabs = text.bytes().filter(|&b| b == b'\t').count();
    let width = crate::unicode::display_width(text).saturating_add(tabs.saturating_mul(2));
    u32::try_from(width).unwrap_or(u32::MAX)
}

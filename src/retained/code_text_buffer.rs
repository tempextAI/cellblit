//! [`TextBufferRenderable`] for [`CodeRenderable`].
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`) extends `TextBufferRenderable` and overrides only
//! `lineInfo`, `getLineSources` and `wrapMode`; every other member of the
//! base draws there.
//!
//! Here the wrap mode, the line counts, vertical scrolling and the text
//! read back through the code view and draw as before. While concealed
//! lines are dropped (see `code_conceal_lines.rs`), the line counts and the
//! scroll range follow the drawn rows, as upstream lays out the rendered
//! text.
//!
//! The default foreground, background and attributes draw, as upstream's
//! text buffer view does (`src/renderables/TextBufferRenderable.ts` of
//! `anomalyco/opentui`). The foreground colours text that has no foreground
//! of its own: syntax-styled tokens and styled chunks keep theirs. When `bg`
//! is `None` (the default), the code area stays transparent so underlying
//! buffer cells and line tints show through; setting `bg` fills the code area
//! with that colour, and callers may pass `theme.background()` to opt into
//! the theme background. The attributes are added to every text cell. The
//! gutter keeps its theme colours. Resetting `fg` returns to the theme
//! foreground, resetting `bg` returns to transparent, and a later
//! [`set_theme`](CodeRenderable::set_theme) keeps what was set.
//!
//! Selection draws (see `code_selection.rs`): with
//! [`set_selectable`](TextBufferRenderable::set_selectable) on, a renderer
//! drag selects a char range of the content, and the selected code cells
//! draw in the selection colours, or inverse when none are set.
//!
//! The tab indicator and truncation draw on unwrapped rows (piece 13c,
//! `code_view_layout.rs`). The indicator takes the first cell of each tab,
//! in the indicator colour, else the default foreground, else white, as
//! [`TextRenderable`](crate::retained::TextRenderable) picks it. An
//! unwrapped tab keeps the two columns it already took; wrapped rows run
//! tabs to 4-column stops and show the indicator in the first cell of
//! each. Truncation puts an ellipsis in the last column of a line that
//! goes on past the visible right edge; with wrapping it has no effect, as
//! upstream.
//!
//! Sideways scroll: while the wrap mode is none,
//! [`set_scroll_x`](TextBufferRenderable::set_scroll_x) shifts the code
//! text left by that many cells, clipped to the code area, and the gutter
//! stays put. Diagnostic underlines and the tab indicator move with the
//! text. [`max_scroll_x`](TextBufferRenderable::max_scroll_x) is the
//! widest line minus the code-area width, and the offset is clamped to it.
//! While a wrap mode is set both are 0. A wide character cut by the left
//! edge draws as blank cells.
//!
//! Text alignment draws on unwrapped rows: [`Align::Center`] centers each
//! row within the code area and [`Align::End`] right-aligns it.

use super::CodeRenderable;
use crate::buffer::Align;
use crate::color::Rgba;
use crate::retained::text_buffer::TextBufferRenderable;
use crate::style::TextAttributes;
use crate::text::WrapMode;
use crate::unicode::display_width;

/// Text-buffer members that [`CodeRenderable`] stores and forwards to the code
/// view for drawing.
#[derive(Debug, Clone, Default)]
pub(super) struct CarriedTextBufferState {
    pub(super) fg: Option<Rgba>,
    pub(super) bg: Option<Rgba>,
    pub(super) attributes: TextAttributes,
    pub(super) selection_bg: Option<Rgba>,
    pub(super) selection_fg: Option<Rgba>,
    pub(super) text_align: Align,
    pub(super) tab_indicator: Option<char>,
    pub(super) tab_indicator_color: Option<Rgba>,
    pub(super) truncate: bool,
}

impl CodeRenderable {
    /// Hand the stored colours and attributes to the view, which draws them.
    fn sync_base_overrides(&mut self) {
        let state = &self.text_buffer;
        let (fg, bg, attributes) = (state.fg, state.bg, state.attributes);
        self.view_mut().set_base_overrides(fg, bg, attributes);
        self.sync_row_layout();
    }

    /// Hand the tab indicator, in the indicator colour, else the default
    /// foreground, else white (as [`TextRenderable`](crate::retained::TextRenderable)
    /// picks it), truncation, and horizontal text alignment to the view.
    fn sync_row_layout(&mut self) {
        let state = &self.text_buffer;
        let color = state
            .tab_indicator_color
            .or(state.fg)
            .unwrap_or(Rgba::WHITE);
        let indicator = state.tab_indicator.map(|ch| (ch, color));
        let truncate = state.truncate;
        let text_align = state.text_align;
        let mut view = self.view_mut();
        view.set_row_layout(indicator, truncate);
        view.set_text_align(text_align);
    }
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl TextBufferRenderable for CodeRenderable {
    /// `None` while the theme picks the text colour.
    fn fg(&self) -> Option<Rgba> {
        self.text_buffer.fg
    }

    /// Text without a foreground of its own draws in `fg`; tokens keep
    /// their theme colours.
    fn set_fg(&mut self, fg: Rgba) {
        self.text_buffer.fg = Some(fg);
        self.sync_base_overrides();
    }

    fn reset_fg(&mut self) {
        self.text_buffer.fg = None;
        self.sync_base_overrides();
    }

    /// `None` while the code area stays transparent.
    fn bg(&self) -> Option<Rgba> {
        self.text_buffer.bg
    }

    /// The code area fills with `bg`; the gutter keeps its theme colour.
    fn set_bg(&mut self, bg: Rgba) {
        self.text_buffer.bg = Some(bg);
        self.sync_base_overrides();
    }

    /// Return the code area to transparent.
    fn reset_bg(&mut self) {
        self.text_buffer.bg = None;
        self.sync_base_overrides();
    }

    fn attributes(&self) -> TextAttributes {
        self.text_buffer.attributes
    }

    /// Added to the attributes of every text cell.
    fn set_attributes(&mut self, attributes: TextAttributes) {
        self.text_buffer.attributes = attributes;
        self.sync_base_overrides();
    }

    /// Drawn behind selected code cells. With `None`, selected cells draw
    /// inverse.
    fn selection_bg(&self) -> Option<Rgba> {
        self.text_buffer.selection_bg
    }

    /// Drawn behind selected code cells. With `None`, selected cells draw
    /// inverse.
    fn set_selection_bg(&mut self, color: Option<Rgba>) {
        self.text_buffer.selection_bg = color;
    }

    /// Drawn on selected code cells, only while a selection background is
    /// set.
    fn selection_fg(&self) -> Option<Rgba> {
        self.text_buffer.selection_fg
    }

    /// Drawn on selected code cells, only while a selection background is
    /// set.
    fn set_selection_fg(&mut self, color: Option<Rgba>) {
        self.text_buffer.selection_fg = color;
    }

    /// Sets [`Renderable::selectable`](crate::retained::Renderable::selectable).
    fn set_selectable(&mut self, selectable: bool) {
        let mut selection = self.selection.borrow_mut();
        if selection.selectable() != selectable {
            selection.set_selectable(selectable);
            drop(selection);
            crate::retained::base::Renderable::mark_dirty(self);
        }
    }

    fn wrap_mode(&self) -> WrapMode {
        Self::wrap_mode(self)
    }

    fn set_wrap_mode(&mut self, wrap_mode: WrapMode) {
        Self::set_wrap_mode(self, wrap_mode);
    }

    /// Horizontal alignment drawn on unwrapped rows inside the code area.
    fn text_align(&self) -> Align {
        self.text_buffer.text_align
    }

    /// Set horizontal alignment drawn on unwrapped rows inside the code area.
    fn set_text_align(&mut self, text_align: Align) {
        if self.text_buffer.text_align != text_align {
            self.text_buffer.text_align = text_align;
            self.view_mut().set_text_align(text_align);
        }
    }

    /// Drawn in the first cell of each tab on unwrapped rows.
    fn tab_indicator(&self) -> Option<char> {
        self.text_buffer.tab_indicator
    }

    /// Drawn in the first cell of each tab on unwrapped rows.
    fn set_tab_indicator(&mut self, indicator: Option<char>) {
        self.text_buffer.tab_indicator = indicator;
        self.sync_row_layout();
    }

    /// The indicator colour; unset falls back to the default foreground,
    /// then white.
    fn tab_indicator_color(&self) -> Option<Rgba> {
        self.text_buffer.tab_indicator_color
    }

    /// The indicator colour; unset falls back to the default foreground,
    /// then white.
    fn set_tab_indicator_color(&mut self, color: Option<Rgba>) {
        self.text_buffer.tab_indicator_color = color;
        self.sync_row_layout();
    }

    /// While the wrap mode is none, a line wider than the code area ends in
    /// an ellipsis in its last column. With wrapping it has no effect, as
    /// upstream's text buffer view truncates only unwrapped lines.
    fn truncate(&self) -> bool {
        self.text_buffer.truncate
    }

    /// See [`truncate`](TextBufferRenderable::truncate). Turning it on
    /// scrolls back to column 0, as upstream.
    fn set_truncate(&mut self, truncate: bool) {
        if truncate && !self.text_buffer.truncate {
            self.view_mut().set_scroll_x(0);
        }
        self.text_buffer.truncate = truncate;
        self.sync_row_layout();
    }

    /// The rendered line count, as upstream counts the lines of its text
    /// buffer, which holds the rendered text: the drawn rows while concealed
    /// lines are dropped, the source line count otherwise.
    fn line_count(&self) -> usize {
        self.mapped_line_count()
            .unwrap_or_else(|| Self::line_count(self))
    }

    /// Rows at the current viewport width: wrapped rows while a wrap mode is
    /// set, otherwise the drawn rows. Both follow the rendered lines, which
    /// are fewer than the source lines while concealed lines are dropped.
    fn virtual_line_count(&self) -> usize {
        self.view.borrow().visual_row_count()
    }

    /// The sideways offset in cells: the text is drawn shifted left by it
    /// while the gutter stays put. Always 0 while a wrap mode is set.
    fn scroll_x(&self) -> u32 {
        self.view.borrow().scroll_x()
    }

    /// Clamped to [`max_scroll_x`](TextBufferRenderable::max_scroll_x)
    /// when read, so a resize or new content keeps it in range.
    fn set_scroll_x(&mut self, scroll_x: u32) {
        self.view_mut().set_scroll_x(scroll_x);
    }

    fn scroll_y(&self) -> u32 {
        self.scroll_offset()
    }

    fn set_scroll_y(&mut self, scroll_y: u32) {
        self.set_scroll_offset(scroll_y);
    }

    /// The widest line in display columns.
    fn scroll_width(&self) -> u32 {
        self.with_effective_width_method(|| {
            to_u32(self.content.lines().map(display_width).max().unwrap_or(0))
        })
    }

    fn scroll_height(&self) -> u32 {
        to_u32(TextBufferRenderable::virtual_line_count(self))
    }

    /// The widest line's drawn width (a tab counts two columns, as it is
    /// drawn) minus the code-area width at the last layout, at least 0;
    /// 0 while a wrap mode is set.
    fn max_scroll_x(&self) -> u32 {
        self.view.borrow().max_scroll_x()
    }

    fn max_scroll_y(&self) -> u32 {
        self.view.borrow().max_scroll_offset()
    }

    /// Line breaks fold to `\n`, as
    /// [`TextRenderable`](crate::retained::TextRenderable) does.
    fn plain_text(&self) -> String {
        if self.content.contains('\r') {
            self.content.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            self.content.clone()
        }
    }

    /// The sum of the line widths in display columns, as
    /// [`TextRenderable`](crate::retained::TextRenderable) counts.
    fn text_length(&self) -> usize {
        self.with_effective_width_method(|| {
            self.content
                .lines()
                .map(display_width)
                .fold(0, usize::saturating_add)
        })
    }

    /// The selected char range of the content; see `code_selection.rs`.
    fn selection(&self) -> Option<(usize, usize)> {
        self.selection.borrow().range()
    }
}

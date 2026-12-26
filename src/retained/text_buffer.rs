//! The shared text-buffer renderable contract.
//!
//! Upstream `TextRenderable` and `CodeRenderable` extend one abstract base,
//! `TextBufferRenderable`. At the stable pin `da5507e1`, the class is at
//! `renderables/TextBufferRenderable.ts:24`, and its options record,
//! `TextBufferOptions`, is at `:11-22`. At the reviewed head `32d67005`, they
//! are at `:25` and `:11-23`. The base owns the default colors and
//! attributes, the selection colors, wrapping, the tab indicator, truncation,
//! scrolling, and the measured line counts.
//!
//! This module is that base in Rust form: the [`TextBufferRenderable`] trait
//! and the [`TextBufferOptions`] record. [`TextRenderable`] and
//! [`CodeRenderable`](crate::retained::CodeRenderable) implement the
//! trait. The trait documentation lists the Rust form and the written
//! exceptions.

use crate::buffer::Align;
use crate::color::Rgba;
use crate::retained::base::Renderable;
use crate::retained::text::{TextRenderable, cells_u32};
use crate::style::TextAttributes;
use crate::text::{TextBufferView, WrapMode};

/// Options that every text-buffer renderable shares.
///
/// Mirrors upstream `TextBufferOptions` without the inherited
/// `RenderableOptions`. Position and size stay in each concrete options
/// record, for example [`TextOptions::renderable`](crate::retained::TextOptions::renderable).
///
/// The record is `#[non_exhaustive]`. Start from [`TextBufferOptions::default`]
/// and assign fields:
///
/// ```text
/// use cellblit::retained::{
///     TextBufferOptions, TextBufferRenderable, TextOptions, TextRenderable,
/// };
///
/// let mut options = TextBufferOptions::default();
/// options.tab_indicator = Some('→');
/// options.truncate = true;
///
/// let mut text = TextRenderable::with_options("t", TextOptions::default());
/// text.apply_text_buffer_options(&options);
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextBufferOptions {
    /// Foreground for text that has none. Default: `None`, the renderer
    /// default.
    pub fg: Option<Rgba>,
    /// Background for text that has none. Default: `None`, transparent.
    pub bg: Option<Rgba>,
    /// Selection background. Default: `None`, which draws a selection inverted.
    pub selection_bg: Option<Rgba>,
    /// Selection foreground, used with [`selection_bg`](Self::selection_bg).
    /// Default: `None`.
    pub selection_fg: Option<Rgba>,
    /// Whether a mouse drag can select the text. Default: true.
    pub selectable: bool,
    /// Attributes for text that has none. Default: empty.
    pub attributes: TextAttributes,
    /// Line wrapping. Default: [`WrapMode::Word`], as upstream.
    pub wrap_mode: WrapMode,
    /// Horizontal alignment of each rendered line. Default: [`Align::Start`].
    ///
    /// Reviewed head only: upstream adds `textAlign` at `32d67005`. The stable
    /// pin `da5507e1` has no alignment option.
    pub text_align: Align,
    /// Character drawn in the first cell of each tab. Default: `None`.
    pub tab_indicator: Option<char>,
    /// Tab indicator color. Default: `None`.
    ///
    /// Written exception: with `None`, the indicator uses the default
    /// foreground, then white. Upstream uses the foreground of the cell under
    /// the tab. See [`TextBufferRenderable`].
    pub tab_indicator_color: Option<Rgba>,
    /// Whether a line wider than the viewport ends in an ellipsis when the text
    /// does not wrap. Default: false.
    pub truncate: bool,
}

impl Default for TextBufferOptions {
    fn default() -> Self {
        Self {
            fg: None,
            bg: None,
            selection_bg: None,
            selection_fg: None,
            selectable: true,
            attributes: TextAttributes::empty(),
            wrap_mode: WrapMode::Word,
            text_align: Align::Start,
            tab_indicator: None,
            tab_indicator_color: None,
            truncate: false,
        }
    }
}

mod sealed {
    /// Limits [`TextBufferRenderable`](super::TextBufferRenderable) to types in
    /// this crate.
    pub trait Sealed {}
}

/// The shared contract of renderables that draw a text buffer.
///
/// Mirrors the upstream abstract class `TextBufferRenderable`. The trait is
/// object safe, so `Box<dyn TextBufferRenderable>` works.
///
/// The trait is sealed: only types in this crate implement it. A later
/// upstream addition, for example `lineInfo`, can then
/// join the trait without breaking an outside implementation. Removing the
/// seal later is an additive change.
///
/// Scroll offsets clamp when the renderable has an explicit size. With an
/// automatic size, the clamp waits for the next draw, and the wrapped line
/// count uses the width of the last draw. Upstream always has a laid-out
/// size, so it clamps and measures at once.
///
/// # Rust form
///
/// - Each upstream property is a getter method and a setter method.
/// - Assigning `undefined` to `fg` or `bg` is [`reset_fg`](Self::reset_fg)
///   or [`reset_bg`](Self::reset_bg). The other optional values take `None`.
/// - Colors are [`Rgba`] values, not CSS strings. Attributes are
///   [`TextAttributes`] flags, not a number.
/// - `None` for `fg` or `bg` means the renderer default. Upstream stores the
///   default as white and transparent.
/// - A tab indicator is a `char`. Upstream also accepts a code point number;
///   use `char::from_u32` for that form.
/// - Upstream `selectable`, `hasSelection`, `getSelectedText`,
///   `shouldStartSelection`, and `onSelectionChanged` are the selection hooks
///   on [`Renderable`].
/// - Mouse-wheel scrolling is [`Renderable::on_mouse_default`].
/// - Upstream `lineInfo` is not a member of this trait. Both renderables
///   that implement the trait also implement
///   [`LineInfoProvider`](crate::text::LineInfoProvider), which carries it.
///
/// # Written exceptions
///
/// These differences from upstream `da5507e1` are deliberate.
///
/// - Tab indicator color. With no indicator color, upstream draws the
///   indicator in the foreground of the cell under the tab
///   (`zig/buffer.zig:1627` at `da5507e1`). This crate draws it in the
///   default foreground, or white when there is none. The two agree for text
///   whose chunks have no foreground of their own. The text view takes one
///   indicator color, and the text view under `src/text/` is outside this
///   change.
/// - Clearing the tab indicator.
///   [`set_tab_indicator(None)`](Self::set_tab_indicator) removes the
///   indicator, and
///   [`set_tab_indicator_color(None)`](Self::set_tab_indicator_color) removes
///   the indicator color. Upstream skips the view update when the value is
///   `undefined` (`renderables/TextBufferRenderable.ts:299-322` at
///   `da5507e1`), so it keeps drawing the last indicator and color. This
///   crate does not copy that defect.
/// - Selection offsets. [`selection`](Self::selection) reports character
///   offsets. Upstream `getSelection` reports cell offsets, which differ when
///   the text before an offset holds wide or multi-character graphemes.
///   The retained text-buffer contract assigns
///   selection state and exact TypeScript signatures to the TypeScript
///   compatibility layer, so that layer converts the offsets.
pub trait TextBufferRenderable: Renderable + sealed::Sealed {
    /// Upstream `fg`. `None` is the renderer default.
    fn fg(&self) -> Option<Rgba>;

    /// Set the foreground for text that has none.
    fn set_fg(&mut self, fg: Rgba);

    /// Return the foreground to the renderer default. Upstream `fg = undefined`.
    fn reset_fg(&mut self);

    /// Upstream `bg`. `None` is transparent.
    fn bg(&self) -> Option<Rgba>;

    /// Set the background for text that has none.
    fn set_bg(&mut self, bg: Rgba);

    /// Return the background to transparent. Upstream `bg = undefined`.
    fn reset_bg(&mut self);

    /// Upstream `attributes`: the attributes for text that has none.
    fn attributes(&self) -> TextAttributes;

    /// Replace the attributes for text that has none.
    fn set_attributes(&mut self, attributes: TextAttributes);

    /// Upstream `selectionBg`.
    fn selection_bg(&self) -> Option<Rgba>;

    /// Set the selection background. `None` draws a selection inverted.
    fn set_selection_bg(&mut self, color: Option<Rgba>);

    /// Upstream `selectionFg`.
    fn selection_fg(&self) -> Option<Rgba>;

    /// Set the selection foreground.
    fn set_selection_fg(&mut self, color: Option<Rgba>);

    /// Set upstream `selectable`. The getter is [`Renderable::selectable`].
    fn set_selectable(&mut self, selectable: bool);

    /// Upstream `wrapMode`.
    ///
    /// Text built with [`TextRenderable::new`] reports the stored mode,
    /// [`WrapMode::Word`], but draws without wrapping while it stays on the
    /// legacy draw path. The alignment and scroll setters and
    /// [`TextRenderable::set_styled_content`] move it to the styled draw path,
    /// which wraps by the stored mode. [`set_truncate`](Self::set_truncate)
    /// and [`set_tab_indicator`](Self::set_tab_indicator) set
    /// [`WrapMode::None`] when they move it, so the text stays unwrapped.
    fn wrap_mode(&self) -> WrapMode;

    /// Set the line wrapping mode.
    fn set_wrap_mode(&mut self, wrap_mode: WrapMode);

    /// Upstream `textAlign`. Reviewed head only (`32d67005`).
    fn text_align(&self) -> Align;

    /// Set the alignment of each rendered line. Reviewed head only
    /// (`32d67005`).
    fn set_text_align(&mut self, text_align: Align);

    /// Upstream `tabIndicator`.
    fn tab_indicator(&self) -> Option<char>;

    /// Set the character drawn in the first cell of each tab.
    ///
    /// Written exception: `None` removes the indicator. Upstream keeps drawing
    /// the last indicator after `tabIndicator = undefined`.
    ///
    /// On text built with [`TextRenderable::new`], `Some` moves the text to
    /// the styled draw path with [`WrapMode::None`], so the lines stay
    /// unwrapped. On that path, a line ends at the width of the renderable.
    fn set_tab_indicator(&mut self, indicator: Option<char>);

    /// Upstream `tabIndicatorColor`.
    fn tab_indicator_color(&self) -> Option<Rgba>;

    /// Set the tab indicator color.
    ///
    /// Written exceptions: `None` removes the color, where upstream keeps
    /// drawing the last color after `tabIndicatorColor = undefined`. With no
    /// color, the indicator uses the default foreground, then white, where
    /// upstream uses the foreground of the cell under the tab.
    fn set_tab_indicator_color(&mut self, color: Option<Rgba>);

    /// Upstream `truncate`.
    fn truncate(&self) -> bool;

    /// Set whether a line wider than the viewport ends in an ellipsis when the
    /// text does not wrap. Turning it on scrolls back to column 0, as
    /// upstream.
    ///
    /// On text built with [`TextRenderable::new`], `true` moves the text to
    /// the styled draw path with [`WrapMode::None`], so the lines stay
    /// unwrapped and the ellipsis shows. A later `false` does not move the
    /// text back. It stays on the styled path with [`WrapMode::None`], so a
    /// line wider than an explicit width is cut at that width, where the
    /// legacy draw ran past it.
    fn set_truncate(&mut self, truncate: bool);

    /// Upstream `lineCount`: the number of logical lines. Empty text has one.
    fn line_count(&self) -> usize;

    /// Upstream `virtualLineCount`: the number of lines after wrapping.
    fn virtual_line_count(&self) -> usize;

    /// Upstream `scrollX`, in cells.
    fn scroll_x(&self) -> u32;

    /// Set the horizontal scroll offset in cells.
    fn set_scroll_x(&mut self, scroll_x: u32);

    /// Upstream `scrollY`, in virtual lines.
    fn scroll_y(&self) -> u32;

    /// Set the vertical scroll offset in virtual lines.
    fn set_scroll_y(&mut self, scroll_y: u32);

    /// Upstream `scrollWidth`: the width in cells of the widest unwrapped
    /// line, also when the text wraps.
    fn scroll_width(&self) -> u32;

    /// Upstream `scrollHeight`: the number of virtual lines.
    fn scroll_height(&self) -> u32;

    /// Upstream `maxScrollX`. Zero until the width is known.
    fn max_scroll_x(&self) -> u32;

    /// Upstream `maxScrollY`. Zero until the width and height are known.
    fn max_scroll_y(&self) -> u32;

    /// Upstream `plainText`: the content without styling.
    ///
    /// As upstream, each `\r\n` and each lone `\r` becomes `\n`.
    /// [`TextRenderable::content`] keeps the line breaks as given.
    fn plain_text(&self) -> String;

    /// Upstream `textLength`: the summed cell width of every line, without
    /// line breaks.
    fn text_length(&self) -> usize;

    /// Upstream `getSelection`: the selected range as character offsets.
    /// `None` when nothing or an empty range is selected.
    ///
    /// Written exception: upstream reports cell offsets. See the trait
    /// documentation.
    fn selection(&self) -> Option<(usize, usize)>;

    /// Read every shared option into one record.
    fn text_buffer_options(&self) -> TextBufferOptions {
        TextBufferOptions {
            fg: self.fg(),
            bg: self.bg(),
            selection_bg: self.selection_bg(),
            selection_fg: self.selection_fg(),
            selectable: self.selectable(),
            attributes: self.attributes(),
            wrap_mode: self.wrap_mode(),
            text_align: self.text_align(),
            tab_indicator: self.tab_indicator(),
            tab_indicator_color: self.tab_indicator_color(),
            truncate: self.truncate(),
        }
    }

    /// Apply every shared option, as the upstream constructor does.
    ///
    /// Every field applies, including defaults. To change some options only,
    /// start from [`text_buffer_options`](Self::text_buffer_options).
    ///
    /// The wrap mode applies before the tab indicator and truncation. Text
    /// built with [`TextRenderable::new`] therefore moves to the styled draw
    /// path and wraps by `options.wrap_mode`, which is [`WrapMode::Word`] by
    /// default. A read-modify-apply re-wraps such text too: while the text is
    /// on the legacy path, `text_buffer_options` reports [`WrapMode::Word`],
    /// so applying that record wraps the lines, and with `truncate` set no
    /// ellipsis shows. Set `wrap_mode` to [`WrapMode::None`] in the record
    /// first to keep the lines unwrapped.
    fn apply_text_buffer_options(&mut self, options: &TextBufferOptions) {
        match options.fg {
            Some(fg) => self.set_fg(fg),
            None => self.reset_fg(),
        }
        match options.bg {
            Some(bg) => self.set_bg(bg),
            None => self.reset_bg(),
        }
        self.set_selection_bg(options.selection_bg);
        self.set_selection_fg(options.selection_fg);
        self.set_selectable(options.selectable);
        self.set_attributes(options.attributes);
        self.set_wrap_mode(options.wrap_mode);
        self.set_text_align(options.text_align);
        self.set_tab_indicator(options.tab_indicator);
        self.set_tab_indicator_color(options.tab_indicator_color);
        self.set_truncate(options.truncate);
    }
}

/// Set both default colors; rebuild and dirty only on a change.
fn set_default_colors(text: &mut TextRenderable, fg: Option<Rgba>, bg: Option<Rgba>) {
    if text.state.fg == fg && text.state.bg == bg {
        return;
    }
    text.state.fg = fg;
    text.state.bg = bg;
    text.rebuild_text_buffer();
    text.mark_dirty();
}

impl TextRenderable {
    /// Move legacy text to the styled draw path without wrapping, so its
    /// lines keep their visible layout. Styled text is left as it is.
    fn leave_legacy_unwrapped(&mut self) {
        if self.legacy_rendering {
            Self::set_wrap_mode(self, WrapMode::None);
        }
    }

    /// Line layout at the width of the last draw, or the explicit width.
    fn measured_line_info(&self) -> crate::text::LineInfo {
        let (width, _) = self.selection_size();
        TextBufferView::new(&self.text_buffer)
            .viewport(0, 0, width, 0)
            .wrap_mode(self.effective_wrap_mode())
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .line_info()
    }
}

impl sealed::Sealed for TextRenderable {}
impl sealed::Sealed for crate::retained::CodeRenderable {}

impl TextBufferRenderable for TextRenderable {
    fn fg(&self) -> Option<Rgba> {
        self.state.fg
    }

    fn set_fg(&mut self, fg: Rgba) {
        Self::set_fg(self, fg);
    }

    fn reset_fg(&mut self) {
        set_default_colors(self, None, self.state.bg);
    }

    fn bg(&self) -> Option<Rgba> {
        self.state.bg
    }

    fn set_bg(&mut self, bg: Rgba) {
        set_default_colors(self, self.state.fg, Some(bg));
    }

    fn reset_bg(&mut self) {
        set_default_colors(self, self.state.fg, None);
    }

    /// The default attributes merged with the legacy text-style flags of
    /// [`RenderableOptions`](crate::retained::RenderableOptions).
    fn attributes(&self) -> TextAttributes {
        self.default_style().attributes
    }

    /// Replace the default attributes and clear the legacy text-style flags.
    fn set_attributes(&mut self, attributes: TextAttributes) {
        if TextBufferRenderable::attributes(self) == attributes
            && self.default_attributes == attributes
        {
            return;
        }
        let state = &mut self.state;
        state.bold = false;
        state.italic = false;
        state.underline = false;
        state.strikethrough = false;
        state.dim = false;
        state.blink = false;
        self.default_attributes = attributes;
        self.rebuild_text_buffer();
        self.mark_dirty();
    }

    fn selection_bg(&self) -> Option<Rgba> {
        self.selection_bg
    }

    fn set_selection_bg(&mut self, color: Option<Rgba>) {
        self.set_selection_colors(color, self.selection_fg);
    }

    fn selection_fg(&self) -> Option<Rgba> {
        self.selection_fg
    }

    fn set_selection_fg(&mut self, color: Option<Rgba>) {
        self.set_selection_colors(self.selection_bg, color);
    }

    fn set_selectable(&mut self, selectable: bool) {
        Self::set_selectable(self, selectable);
    }

    fn wrap_mode(&self) -> WrapMode {
        Self::wrap_mode(self)
    }

    fn set_wrap_mode(&mut self, wrap_mode: WrapMode) {
        Self::set_wrap_mode(self, wrap_mode);
    }

    fn text_align(&self) -> Align {
        Self::text_align(self)
    }

    fn set_text_align(&mut self, text_align: Align) {
        Self::set_text_align(self, text_align);
    }

    fn tab_indicator(&self) -> Option<char> {
        self.tab_indicator
    }

    /// The legacy draw path has no tab indicator, so setting one moves legacy
    /// text to the styled path without wrapping.
    fn set_tab_indicator(&mut self, indicator: Option<char>) {
        if self.tab_indicator == indicator {
            return;
        }
        if indicator.is_some() {
            self.leave_legacy_unwrapped();
        }
        self.tab_indicator = indicator;
        self.mark_dirty();
    }

    fn tab_indicator_color(&self) -> Option<Rgba> {
        self.tab_indicator_color
    }

    fn set_tab_indicator_color(&mut self, color: Option<Rgba>) {
        if self.tab_indicator_color != color {
            self.tab_indicator_color = color;
            self.mark_dirty();
        }
    }

    fn truncate(&self) -> bool {
        self.truncate
    }

    /// The legacy draw path does not truncate, so enabling truncation moves
    /// legacy text to the styled path without wrapping. Enabling it also
    /// scrolls back to column 0, as upstream.
    fn set_truncate(&mut self, truncate: bool) {
        if self.truncate == truncate {
            return;
        }
        if truncate {
            self.leave_legacy_unwrapped();
            Self::set_scroll_x(self, 0);
        }
        self.truncate = truncate;
        self.mark_dirty();
    }

    fn line_count(&self) -> usize {
        self.text_buffer.len_lines()
    }

    fn virtual_line_count(&self) -> usize {
        self.measured_line_info().virtual_line_count()
    }

    fn scroll_x(&self) -> u32 {
        Self::scroll_x(self)
    }

    fn set_scroll_x(&mut self, scroll_x: u32) {
        Self::set_scroll_x(self, scroll_x);
    }

    fn scroll_y(&self) -> u32 {
        Self::scroll_y(self)
    }

    fn set_scroll_y(&mut self, scroll_y: u32) {
        Self::set_scroll_y(self, scroll_y);
    }

    fn scroll_width(&self) -> u32 {
        cells_u32(self.logical_max_width())
    }

    fn scroll_height(&self) -> u32 {
        cells_u32(TextBufferRenderable::virtual_line_count(self))
    }

    fn max_scroll_x(&self) -> u32 {
        Self::max_scroll_x(self)
    }

    fn max_scroll_y(&self) -> u32 {
        Self::max_scroll_y(self)
    }

    /// Upstream splits lines at `\n`, `\r\n`, and `\r` (`zig/utf8.zig:51-55`
    /// at `da5507e1`) and joins them with `\n` (`zig/text-buffer.zig:647-689`).
    fn plain_text(&self) -> String {
        if self.content.contains('\r') {
            self.content.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            self.content.clone()
        }
    }

    fn text_length(&self) -> usize {
        TextBufferView::new(&self.text_buffer)
            .line_info()
            .widths
            .iter()
            .fold(0, |total, width| total.saturating_add(*width))
    }

    fn selection(&self) -> Option<(usize, usize)> {
        self.selection_range.filter(|(start, end)| start < end)
    }
}

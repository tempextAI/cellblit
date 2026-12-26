//! `CodeRenderable` — syntax-highlighted source as a node in the retained tree.
//!
//! The crate already views code: [`CodeView`] holds the lines, tokenizes them,
//! draws a gutter with line numbers and change marks, and scrolls. What it
//! lacks is a place in the tree — no position, no dirty flag, no box of its
//! own — so it has to be driven by hand next to widgets that are not.
//!
//! This is the wrapper. It owns a [`CodeView`], keeps the view's viewport in
//! step with the renderable's box, and re-tokenizes when the content or the
//! language changes.
//!
//! # Highlighting is synchronous
//!
//! Upstream highlights through a tree-sitter worker, so its `CodeRenderable`
//! is built around waiting: it draws unstyled text first, swaps in styled text
//! when the worker answers, and exposes `isHighlighting` and a promise so
//! callers can wait for the swap. This crate tokenizes in-process with
//! [`TokenizerRegistry`], so there is nothing to wait for — content is styled
//! before [`set_content`](CodeRenderable::set_content) returns.
//!
//! The upstream options that exist only to manage that wait
//! (`draw_unstyled_text` and `initial_styled_text`) are carried rather than
//! applied, and [`is_highlighting`](CodeRenderable::is_highlighting) always
//! answers false. They are kept so a port against the upstream surface keeps
//! compiling and can read its own intent back. The streaming preview draws
//! styled text until the next highlight pass (`code_streaming_preview.rs`).
//!
//! # Highlights, chunks and conceal
//!
//! Each highlight pass turns the tokens into highlights and calls the
//! highlight callback (`code_on_highlight.rs`). Styled chunks are built from
//! the highlights with conceal applied, and the chunk callback can replace
//! them (`code_on_chunks.rs`, `code_base_highlight.rs`). A highlight that
//! conceals a whole line drops it, and a rendered-to-source line map keeps
//! each drawn row's line number, mark and tint (`code_conceal_lines.rs`). The
//! line counts, the scroll range and the line info follow the drawn rows
//! (`code_line_info.rs`). Offsets are bytes, where upstream counts UTF-16
//! code units.
//!
//! # Lines are truncated unless a wrap mode is set
//!
//! By default [`CodeView`] clips a long line at the viewport edge instead of
//! wrapping it, because a code viewer that reflows loses the column alignment
//! that makes code readable. Upstream's default is word wrap. So by default
//! [`measure`](CodeRenderable::measure) is the line count, and it does not
//! depend on the width. With [`set_wrap_mode`](CodeRenderable::set_wrap_mode)
//! lines wrap at the box width less the gutter, and drawing, scrolling and
//! `measure` count the wrapped rows (`code_wrap.rs`).
//!
//! # The text-buffer contract
//!
//! `CodeRenderable` implements
//! [`TextBufferRenderable`]
//! (`code_text_buffer.rs`). The default foreground, explicit background (with
//! transparent default when `bg` is `None`), attributes, tab indicator,
//! truncation, sideways scroll, mouse-wheel scrolling, and unwrapped text
//! alignment draw. Selection draws on unwrapped, unconcealed code only
//! (`code_selection.rs`).

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use crate::buffer::{Align, OptimizedBuffer};
use crate::color::Rgba;
use crate::highlight::{Theme, TokenizerRegistry};
use crate::input::KeyModifiers;
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, draw_at_signed_origin, options_to_state,
    reach_to_frame_edge, rect_from_box,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType, ScrollDirection};
use crate::retained::selection::LocalSelectionBounds;
use crate::retained::text_buffer::TextBufferRenderable;
use crate::style::TextAttributes;
use crate::text::{CodeView, DiffMark, StyledText, WrapMode};

#[path = "code_base_highlight.rs"]
mod base_highlight;
#[path = "code_conceal_lines.rs"]
mod conceal_lines;
#[path = "code_line_info.rs"]
mod line_info;
#[path = "code_on_chunks.rs"]
mod on_chunks;
#[path = "code_on_highlight.rs"]
mod on_highlight;
#[path = "code_selection.rs"]
mod selection;
#[path = "code_streaming_preview.rs"]
mod streaming_preview;
#[path = "code_text_buffer.rs"]
mod text_buffer_impl;
#[path = "code_wrap.rs"]
mod wrap;
use on_chunks::OnChunksSlot;
use on_highlight::OnHighlightSlot;

use crate::retained::code_highlight::SimpleHighlight;

/// The built-in tokenizers, built once and shared by every code renderable.
///
/// Building the registry per renderable would repeat every language
/// registration for every block on screen, and the registry never changes once
/// built.
fn builtin_tokenizers() -> &'static TokenizerRegistry {
    static REGISTRY: OnceLock<TokenizerRegistry> = OnceLock::new();
    REGISTRY.get_or_init(TokenizerRegistry::with_builtins)
}

/// How a [`CodeRenderable`] is built.
///
/// Mirrors upstream `CodeOptions` (including the inherited `TextBufferOptions`
/// fields). Upstream's `syntaxStyle` is a tree-sitter theme; this crate colors
/// tokens with [`Theme`], so [`theme`](Self::theme) stands in for it.
/// Upstream's `treeSitterClient` has no counterpart here. A closure is neither
/// `Clone` nor `Debug`, so upstream's `onHighlight` and `onChunks` callbacks
/// stay on the renderable via [`CodeRenderable::set_on_highlight`] and
/// [`CodeRenderable::set_on_chunks`].
#[derive(Clone, Debug)]
pub struct CodeOptions {
    /// The source text. Upstream default: empty.
    pub content: String,
    /// The language to tokenize as — a name, an extension, or a fenced-code
    /// info string such as `rs,ignore`. `None` leaves the content plain, which
    /// is upstream's no-filetype fallback.
    pub filetype: Option<String>,
    /// Token colors and the gutter, background, and plain-text colors.
    pub theme: Theme,
    /// Whether the gutter shows line numbers. Upstream default: true.
    pub show_line_numbers: bool,
    /// The number shown for the first line, so an excerpt keeps its position
    /// in the original file. Default 1.
    pub first_line_number: usize,
    /// Whether concealable syntax is hidden.
    ///
    /// Applied to concealing highlights (conceal metadata or a `conceal`
    /// group) that a highlight callback returns. This crate's tokenizers
    /// produce none, so without a callback the drawn text does not change.
    /// Upstream default: true.
    pub conceal: bool,
    /// Whether unstyled text is drawn before highlights arrive.
    ///
    /// Carried, not applied: highlighting here is synchronous, so there is no
    /// interval in which text is unstyled. Upstream default: true.
    pub draw_unstyled_text: bool,
    /// Whether more content is still expected. See
    /// [`CodeRenderable::append_content`]. Upstream default: false.
    pub streaming: bool,
    /// Base highlight group applied to text without a more specific highlight
    /// (upstream `baseHighlight`). Default: `None`.
    pub base_highlight: Option<String>,
    /// Initial styled text carried for upstream parity
    /// (upstream `initialStyledText`). Default: `None`.
    pub initial_styled_text: Option<StyledText>,
    /// Default foreground color for text that has none. Default: `None`, which
    /// falls back to the active theme foreground.
    pub fg: Option<Rgba>,
    /// Code-area background color. Default: `None` (transparent, matching
    /// upstream `TextBufferRenderable`). Pass `Some(theme.background())` to
    /// paint the theme background.
    pub bg: Option<Rgba>,
    /// Default text attributes added to every code cell. Default: empty.
    pub attributes: TextAttributes,
    /// Selection background color. Default: `None` (draws inverse).
    pub selection_bg: Option<Rgba>,
    /// Selection foreground color, used with [`selection_bg`](Self::selection_bg).
    /// Default: `None`.
    pub selection_fg: Option<Rgba>,
    /// Whether a mouse drag may select code cells. Default: false.
    pub selectable: bool,
    /// Line wrapping mode. Default: [`WrapMode::None`].
    pub wrap_mode: WrapMode,
    /// Horizontal alignment for unwrapped lines inside the code area.
    /// Default: [`Align::Start`].
    pub text_align: Align,
    /// Character drawn in the first cell of each tab. Default: `None`.
    pub tab_indicator: Option<char>,
    /// Color for [`tab_indicator`](Self::tab_indicator). Default: `None`
    /// (falls back to `fg`, then white).
    pub tab_indicator_color: Option<Rgba>,
    /// Whether unwrapped lines wider than the code area end in an ellipsis.
    /// Default: false.
    pub truncate: bool,
    /// Position, size, and visibility in the tree.
    pub renderable: RenderableOptions,
}

impl Default for CodeOptions {
    fn default() -> Self {
        Self {
            content: String::new(),
            filetype: None,
            theme: Theme::default(),
            show_line_numbers: true,
            first_line_number: 1,
            conceal: true,
            draw_unstyled_text: true,
            streaming: false,
            base_highlight: None,
            initial_styled_text: None,
            fg: None,
            bg: None,
            attributes: TextAttributes::empty(),
            selection_bg: None,
            selection_fg: None,
            selectable: false,
            wrap_mode: WrapMode::None,
            text_align: Align::Start,
            tab_indicator: None,
            tab_indicator_color: None,
            truncate: false,
            renderable: RenderableOptions::default(),
        }
    }
}

/// Syntax-highlighted source positioned in the retained tree.
#[derive(Debug)]
pub struct CodeRenderable {
    /// Tree state: position, size, visibility, children, dirty flag.
    pub state: RenderableState,
    content: String,
    filetype: Option<String>,
    conceal: bool,
    draw_unstyled_text: bool,
    streaming: bool,
    /// The view. Behind a `RefCell` because drawing has to put the current box
    /// into the view's viewport, and [`Renderable::render`] takes `&self`.
    view: RefCell<CodeView>,
    /// A viewport chosen by a container instead of derived from this
    /// renderable's own box. See [`set_viewport`](CodeRenderable::set_viewport).
    viewport_override: Cell<Option<Rect>>,
    /// The highlight callback, upstream's `onHighlight`.
    on_highlight: OnHighlightSlot,
    /// Highlights from the last pass, after the highlight callback.
    highlights: Vec<SimpleHighlight>,
    /// The base highlight group, upstream's `baseHighlight`.
    base_highlight: Option<String>,
    /// The chunk callback, upstream's `onChunks`.
    on_chunks: OnChunksSlot,
    /// Styled lines drawn in place of the view's tokens; `None` draws tokens.
    chunk_lines: Option<Vec<Vec<crate::text::TextChunk>>>,
    /// Source line of each line of `chunk_lines` when conceal dropped lines.
    rendered_line_sources: Option<Vec<usize>>,
    /// Upstream's `initialStyledText` and whether a streaming preview shows.
    streaming_preview: streaming_preview::StreamingPreview,
    /// Text-buffer members stored and forwarded to the view.
    text_buffer: text_buffer_impl::CarriedTextBufferState,
    /// The selectable flag and the selected char range.
    selection: RefCell<selection::CodeSelection>,
    /// Session width method propagated by the retained renderer (GH #83).
    width_method: Option<crate::unicode::WidthMethod>,
    /// Shared syntax theme handle when set via [`set_shared_theme`](Self::set_shared_theme).
    shared_theme: Option<std::sync::Arc<Theme>>,
    /// Renderer default selection colors inherited on each lifecycle pass (upstream PRs #2196, #2198).
    inherited_selection_bg: Option<crate::color::Rgba>,
    inherited_selection_fg: Option<crate::color::Rgba>,
    /// Whether unrecognized non-plain filetypes fall back to `UniversalTokenizer`.
    universal_fallback: bool,
}

impl CodeRenderable {
    /// Build a code renderable, tokenizing the content if a language is given.
    #[must_use]
    pub fn new(id: impl Into<String>, options: CodeOptions) -> Self {
        let CodeOptions {
            content,
            filetype,
            theme,
            show_line_numbers,
            first_line_number,
            conceal,
            draw_unstyled_text,
            streaming,
            base_highlight,
            initial_styled_text,
            fg,
            bg,
            attributes,
            selection_bg,
            selection_fg,
            selectable,
            wrap_mode,
            text_align,
            tab_indicator,
            tab_indicator_color,
            truncate,
            renderable,
        } = options;

        let mut state = options_to_state(renderable);
        state.id = id.into();

        let mut view = CodeView::new(&content, Rect::new(0, 0, 0, 0));
        view.set_theme(theme);
        view.set_show_line_numbers(show_line_numbers);
        view.set_first_line_number(first_line_number);
        view.set_wrap_mode(wrap_mode);
        view.set_base_overrides(fg, bg, attributes);
        let tab_color = tab_indicator_color.or(fg).unwrap_or(Rgba::WHITE);
        view.set_row_layout(tab_indicator.map(|ch| (ch, tab_color)), truncate);
        view.set_text_align(text_align);

        let mut selection = selection::CodeSelection::default();
        selection.set_selectable(selectable);

        let mut renderable = Self {
            state,
            content,
            filetype,
            conceal,
            draw_unstyled_text,
            streaming,
            view: RefCell::new(view),
            viewport_override: Cell::new(None),
            on_highlight: OnHighlightSlot::default(),
            highlights: Vec::new(),
            base_highlight,
            on_chunks: OnChunksSlot::default(),
            chunk_lines: None,
            rendered_line_sources: None,
            streaming_preview: streaming_preview::StreamingPreview {
                initial_styled_text,
                showing: false,
            },
            text_buffer: text_buffer_impl::CarriedTextBufferState {
                fg,
                bg,
                attributes,
                selection_bg,
                selection_fg,
                text_align,
                tab_indicator,
                tab_indicator_color,
                truncate,
            },
            selection: RefCell::new(selection),
            width_method: None,
            shared_theme: None,
            inherited_selection_bg: None,
            inherited_selection_fg: None,
            universal_fallback: false,
        };
        renderable.rehighlight();
        renderable
    }

    /// Build a code renderable from source text and a language.
    #[must_use]
    pub fn from_content(
        id: impl Into<String>,
        content: impl Into<String>,
        filetype: Option<&str>,
        renderable: RenderableOptions,
    ) -> Self {
        Self::new(
            id,
            CodeOptions {
                content: content.into(),
                filetype: filetype.map(str::to_owned),
                renderable,
                ..CodeOptions::default()
            },
        )
    }

    /// The source text.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Replace the source text and re-tokenize. A no-op if the text is
    /// unchanged, so a caller may set it every frame without paying for it.
    pub fn set_content(&mut self, content: impl Into<String>) {
        let content = content.into();
        if self.content == content && !self.streaming_preview.showing {
            return;
        }
        self.content = content;
        self.view.borrow_mut().set_content(&self.content);
        self.rehighlight();
        self.reapply_selection_after_content_change();
        self.mark_dirty();
    }

    /// Append to the source text, for code that arrives a chunk at a time.
    ///
    /// The whole buffer is re-tokenized, because a chunk can change how the
    /// text before it is read — an opening block comment or raw-string
    /// delimiter arriving late restyles everything after it.
    pub fn append_content(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        self.content.push_str(chunk);
        self.view.borrow_mut().set_content(&self.content);
        self.rehighlight();
        self.reapply_selection_after_content_change();
        self.mark_dirty();
    }

    /// Empty the source text.
    pub fn clear_content(&mut self) {
        if self.content.is_empty() {
            return;
        }
        self.content.clear();
        self.view.borrow_mut().set_content("");
        self.highlights.clear();
        self.refresh_chunks();
        self.reapply_selection_after_content_change();
        self.mark_dirty();
    }

    /// The language, if one is set.
    #[must_use]
    pub fn filetype(&self) -> Option<&str> {
        self.filetype.as_deref()
    }

    /// Set the language and re-tokenize. `None` returns the content to plain
    /// text.
    pub fn set_filetype(&mut self, filetype: Option<&str>) {
        if self.filetype.as_deref() == filetype {
            return;
        }
        self.filetype = filetype.map(str::to_owned);
        // Clear the old tokens before re-tokenizing: an unknown language must
        // leave plain text behind, not the previous language's colors.
        self.view.borrow_mut().set_content(&self.content);
        self.rehighlight();
        self.mark_dirty();
    }

    /// Whether the language is one the crate can tokenize.
    ///
    /// False for both no language and an unrecognized one — in either case the
    /// content draws plain, which is the same thing to look at.
    #[must_use]
    pub fn has_tokenizer(&self) -> bool {
        self.filetype.as_ref().is_some_and(|filetype| {
            if self.universal_fallback {
                builtin_tokenizers()
                    .for_fence_info_or_auto_shared(filetype)
                    .is_some()
            } else {
                builtin_tokenizers()
                    .for_fence_info_shared(filetype)
                    .is_some()
            }
        })
    }

    /// Whether unrecognized non-plain filetypes fall back to the universal
    /// lexical tokenizer (`auto`). Default: `false`.
    #[must_use]
    pub const fn universal_fallback(&self) -> bool {
        self.universal_fallback
    }

    /// Enable or disable universal lexical fallback highlighting (`auto`) for
    /// unrecognized non-plain filetypes and re-highlight immediately.
    pub fn set_universal_fallback(&mut self, enabled: bool) {
        if self.universal_fallback == enabled {
            return;
        }
        self.universal_fallback = enabled;
        self.view.borrow_mut().set_content(&self.content);
        self.rehighlight();
        self.mark_dirty();
    }

    /// Replace the color theme. Tokens keep their kinds; only their colors
    /// change, so no re-tokenizing is needed.
    pub fn set_theme(&mut self, theme: Theme) {
        self.shared_theme = None;
        self.view.borrow_mut().set_theme(theme);
        // Upstream re-runs the highlight pass on a style change, so the
        // highlight callback sees the new theme.
        self.refresh_highlights();
        self.mark_dirty();
    }

    /// Share a syntax highlighting [`Theme`] without duplicating its palette
    /// storage (upstream PR #2190).
    pub fn set_shared_theme(&mut self, theme: impl Into<std::sync::Arc<Theme>>) {
        let arc = theme.into();
        self.view.borrow_mut().set_theme((*arc).clone());
        self.shared_theme = Some(arc);
        self.refresh_highlights();
        self.mark_dirty();
    }

    /// Return a shared handle to this widget's active [`Theme`].
    #[must_use]
    pub fn shared_theme(&self) -> std::sync::Arc<Theme> {
        self.shared_theme.as_ref().map_or_else(
            || std::sync::Arc::new(self.view.borrow().theme().clone()),
            std::sync::Arc::clone,
        )
    }

    /// Whether the gutter shows line numbers.
    #[must_use]
    pub fn show_line_numbers(&self) -> bool {
        self.view.borrow().show_line_numbers()
    }

    /// Set whether the gutter shows line numbers.
    pub fn set_show_line_numbers(&mut self, show: bool) {
        self.view.borrow_mut().set_show_line_numbers(show);
        self.mark_dirty();
    }

    /// Set the number shown for the first line.
    pub fn set_first_line_number(&mut self, first: usize) {
        self.view.borrow_mut().set_first_line_number(first);
        self.mark_dirty();
    }

    /// Mark a line as added, removed, or changed in the gutter.
    pub fn set_mark(&mut self, line: usize, mark: DiffMark) {
        self.view.borrow_mut().set_mark(line, mark);
        self.mark_dirty();
    }

    /// Clear one line's change mark.
    pub fn clear_mark(&mut self, line: usize) {
        self.view.borrow_mut().clear_mark(line);
        self.mark_dirty();
    }

    /// Clear every change mark.
    pub fn clear_marks(&mut self) {
        self.view.borrow_mut().clear_marks();
        self.mark_dirty();
    }

    /// Highlight one line as the current one.
    pub fn set_current_line(&mut self, line: Option<usize>) {
        self.view.borrow_mut().set_current_line(line);
        self.mark_dirty();
    }

    /// Whether concealable syntax is hidden; see [`CodeOptions::conceal`].
    #[must_use]
    pub const fn conceal(&self) -> bool {
        self.conceal
    }

    /// Set whether concealable syntax is hidden.
    ///
    /// When the flag changes, highlights and drawn chunks rebuild immediately
    /// and the renderable is marked dirty so the next render reflects the new
    /// state. An unchanged value does nothing.
    pub fn set_conceal(&mut self, conceal: bool) {
        if self.conceal == conceal {
            return;
        }
        self.conceal = conceal;
        self.refresh_highlights();
        self.mark_dirty();
    }

    /// Whether unstyled text is drawn before highlights arrive. Carried, not
    /// applied; see [`CodeOptions::draw_unstyled_text`].
    #[must_use]
    pub const fn draw_unstyled_text(&self) -> bool {
        self.draw_unstyled_text
    }

    /// Set whether unstyled text is drawn first. Carried, not applied.
    pub const fn set_draw_unstyled_text(&mut self, draw_unstyled_text: bool) {
        self.draw_unstyled_text = draw_unstyled_text;
    }

    /// Whether more content is still expected.
    #[must_use]
    pub const fn is_streaming(&self) -> bool {
        self.streaming
    }

    /// Set whether more content is still expected.
    pub const fn set_streaming(&mut self, streaming: bool) {
        self.streaming = streaming;
    }

    /// Whether a highlight pass is in flight.
    ///
    /// Always false: tokenizing here is synchronous and finishes before the
    /// call that triggered it returns. Kept so a port against upstream's
    /// surface still compiles.
    #[must_use]
    pub const fn is_highlighting(&self) -> bool {
        false
    }

    /// How many lines the source has.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.view.borrow().line_count()
    }

    /// How many rows the source needs in a box `width` cells wide.
    ///
    /// With [`WrapMode::None`], the default, this
    /// is the line count: a long line is truncated at the viewport edge, so
    /// the row count does not depend on the width. With another
    /// [`wrap_mode`](CodeRenderable::wrap_mode) it is the wrapped row count
    /// when the lines wrap at `width` less the gutter, as upstream measures
    /// at the node width. The signature matches
    /// [`MarkdownRenderable::measure`](crate::retained::MarkdownRenderable::measure),
    /// so a caller sizing a scrollback snapshot can treat the two alike.
    #[must_use]
    pub fn measure(&self, width: u32) -> u32 {
        self.measure_rows(width)
    }

    /// The index of the first visible line.
    #[must_use]
    pub fn scroll_offset(&self) -> u32 {
        self.view.borrow().scroll_offset()
    }

    /// Set the index of the first visible line, clamped to the content.
    pub fn set_scroll_offset(&mut self, offset: u32) {
        self.view.borrow_mut().set_scroll_offset(offset);
        self.mark_dirty();
    }

    /// Scroll by a signed line delta, saturating at both ends.
    pub fn scroll_by(&mut self, delta: i64) {
        self.view.borrow_mut().scroll_by(delta);
        self.mark_dirty();
    }

    /// The half-open range of lines currently visible.
    #[must_use]
    pub fn visible_range(&self) -> (u32, u32) {
        self.view.borrow().visible_range()
    }

    /// Borrow the underlying view, for the gutter, diagnostic, and scroll
    /// controls this wrapper does not re-export.
    #[must_use]
    pub fn view(&self) -> std::cell::Ref<'_, CodeView> {
        self.view.borrow()
    }

    /// Mutably borrow the underlying view. The renderable is marked dirty,
    /// because the caller is about to change what it draws.
    pub fn view_mut(&mut self) -> std::cell::RefMut<'_, CodeView> {
        self.state.dirty = true;
        self.view.borrow_mut()
    }

    /// Draw into `viewport` instead of the box this renderable's own position
    /// and size describe.
    ///
    /// Takes `&self` because a container places its children while rendering,
    /// and [`Renderable::render`] hands out only a shared borrow. A container
    /// that owns a code view rather than holding it as a tree child — the diff
    /// view owns two — uses this to put each column where it decided the
    /// column goes.
    pub fn set_viewport(&self, viewport: Rect) {
        self.viewport_override.set(Some(viewport));
    }

    /// Return to deriving the viewport from this renderable's own box.
    pub fn clear_viewport_override(&self) {
        self.viewport_override.set(None);
    }

    /// Tokenize the content with the current language, if it names one the
    /// crate knows, then rebuild the highlights and run the highlight
    /// callback.
    fn rehighlight(&mut self) {
        if let Some(filetype) = self.filetype.as_deref() {
            let mut view = self.view.borrow_mut();
            if self.universal_fallback {
                view.highlight_fence_or_auto(builtin_tokenizers(), filetype);
            } else {
                view.highlight_fence(builtin_tokenizers(), filetype);
            }
        }
        self.refresh_highlights();
    }

    /// The width and height this renderable draws in inside `buffer`.
    fn size_in(&self, buffer: &OptimizedBuffer) -> (u32, u32) {
        let width = self
            .state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(buffer.width(), self.state.left));
        let height = self
            .state
            .height
            .unwrap_or_else(|| reach_to_frame_edge(buffer.height(), self.state.top));
        (width, height)
    }

    pub(super) fn with_effective_width_method<T>(&self, f: impl FnOnce() -> T) -> T {
        if let Some(method) = self.width_method {
            crate::unicode::with_width_method(method, f)
        } else {
            f()
        }
    }

    /// Draw the view into `viewport`, a box inside `buffer`.
    fn draw_view(&self, buffer: &mut OptimizedBuffer, viewport: Rect) {
        self.with_effective_width_method(|| {
            let mut view = self.view.borrow_mut();
            // The box can move or resize between frames, and the view clamps its
            // scroll offset to the viewport, so the viewport is pushed every frame
            // rather than only on an explicit resize.
            if view.viewport() != viewport {
                view.set_viewport(viewport);
            }
            self.finish_pending_reselect(&view);
            self.draw_lines(&view, buffer);
            self.draw_selection(&view, buffer);
        });
    }
}

impl Renderable for CodeRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn measured_height(&self, width: u32) -> Option<u32> {
        Some(self.measure(self.state.width.unwrap_or(width)))
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        rect_from_box(
            self.state.left,
            self.state.top,
            self.state
                .width
                .unwrap_or_else(|| reach_to_frame_edge(frame_width, self.state.left)),
            self.state
                .height
                .unwrap_or_else(|| reach_to_frame_edge(frame_height, self.state.top)),
        )
    }

    fn selectable(&self) -> bool {
        self.selection.borrow().selectable()
    }

    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        self.code_should_start_selection(local_x, local_y)
    }

    fn on_selection_changed(&mut self, selection: Option<&LocalSelectionBounds>) -> bool {
        self.code_on_selection_changed(selection)
    }

    fn selection_text(&self) -> Option<String> {
        self.code_selection_text()
    }

    fn has_selection(&self) -> bool {
        self.selection.borrow().has_selection()
    }

    fn clear_selection(&mut self) {
        self.code_clear_selection();
    }

    fn on_width_method_changed(&mut self, method: crate::unicode::WidthMethod) {
        if self.width_method != Some(method) {
            self.width_method = Some(method);
            self.view.get_mut().set_width_method(method);
            self.mark_dirty();
        }
    }

    fn on_lifecycle_pass_with_context(
        &mut self,
        _pass: crate::retained::base::LifecyclePass,
        ctx: &mut RenderContext,
    ) {
        let bg = ctx.selection_bg();
        let fg = ctx.selection_fg();
        if self.inherited_selection_bg != bg || self.inherited_selection_fg != fg {
            self.inherited_selection_bg = bg;
            self.inherited_selection_fg = fg;
            if self.has_selection() {
                self.mark_dirty();
            }
        }
    }

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
        if event.kind != RenderableMouseEventType::Scroll {
            return;
        }
        let Some(scroll) = event.scroll else {
            return;
        };
        // One wheel step moves only the innermost scroller that can move:
        // skip a step a node inside took, and take it only when the offset
        // moved (upstream 6fff9169).
        if event.scroll_taker().is_some() {
            return;
        }
        let shift = event.modifiers.contains(KeyModifiers::SHIFT);
        let before = (
            TextBufferRenderable::scroll_y(self),
            TextBufferRenderable::scroll_x(self),
        );
        let can_scroll_x =
            self.wrap_mode() == WrapMode::None && !TextBufferRenderable::truncate(self);
        match scroll.direction.turned_by_shift(shift) {
            ScrollDirection::Up => {
                let target = before.0.saturating_sub(scroll.delta);
                if target != before.0 {
                    TextBufferRenderable::set_scroll_y(self, target);
                }
            }
            ScrollDirection::Down => {
                let max_y = TextBufferRenderable::max_scroll_y(self);
                let target = before.0.saturating_add(scroll.delta).min(max_y);
                if target != before.0 {
                    TextBufferRenderable::set_scroll_y(self, target);
                }
            }
            ScrollDirection::Left if can_scroll_x => {
                let target = before.1.saturating_sub(scroll.delta);
                if target != before.1 {
                    TextBufferRenderable::set_scroll_x(self, target);
                }
            }
            ScrollDirection::Right if can_scroll_x => {
                let max_x = TextBufferRenderable::max_scroll_x(self);
                let target = before.1.saturating_add(scroll.delta).min(max_x);
                if target != before.1 {
                    TextBufferRenderable::set_scroll_x(self, target);
                }
            }
            ScrollDirection::Left | ScrollDirection::Right => {}
        }
        if (
            TextBufferRenderable::scroll_y(self),
            TextBufferRenderable::scroll_x(self),
        ) != before
        {
            event.take_scroll();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if let Some(viewport) = self.viewport_override.get() {
            if !viewport.is_empty() {
                self.draw_view(buffer, viewport);
            }
            return;
        }
        let (width, height) = self.size_in(buffer);
        if width == 0 || height == 0 {
            return;
        }
        draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            width,
            height,
            |buffer, x, y| self.draw_view(buffer, Rect::new(x, y, width, height)),
        );
    }
}

#[cfg(test)]
#[path = "code_tests.rs"]
mod tests;

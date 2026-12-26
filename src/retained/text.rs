//! TextRenderable — renders styled text at a position.

use std::cell::{Cell, RefCell};

use crate::buffer::Align;
use crate::color::Rgba;
use crate::retained::base::{Renderable, RenderableOptions, RenderableState, options_to_state};
use crate::retained::selection::LocalSelectionBounds;
use crate::retained::text_node::{RootTextNodeRenderable, TextNodeChild, TextNodeStyle};
use crate::style::{Style, TextAttributes};
use crate::text::{
    SelectionBehavior, StyledChunk, StyledText, TextBuffer, TextBufferView, TextChunk,
    ViewLineCache, WrapIndent, WrapMode,
};

#[path = "text_line_info.rs"]
mod line_info;
#[path = "text_links.rs"]
mod links;
mod render;
#[path = "text_styled_content.rs"]
mod styled_content;

#[cfg(test)]
mod tests;

/// Options for a styled [`TextRenderable`].
#[derive(Clone, Debug)]
pub struct TextOptions {
    /// Styled content. Default: empty.
    pub content: StyledText,
    /// Foreground used when a chunk omits its foreground.
    pub fg: Option<Rgba>,
    /// Background used when a chunk omits its background.
    pub bg: Option<Rgba>,
    /// Attributes used when a chunk omits its attributes.
    pub attributes: TextAttributes,
    /// Selection background color. Default: `None`, which draws a selection
    /// inverted.
    pub selection_bg: Option<Rgba>,
    /// Selection foreground color, used with [`selection_bg`](Self::selection_bg).
    /// Default: `None`.
    pub selection_fg: Option<Rgba>,
    /// Whether future selection handling may select this text. Default: true.
    pub selectable: bool,
    /// Line wrapping mode. Default: word wrapping, as upstream.
    pub wrap_mode: WrapMode,
    /// Horizontal alignment applied to each rendered line. Default: start.
    pub text_align: Align,
    /// Character drawn in the first cell of each tab. Default: `None`.
    pub tab_indicator: Option<char>,
    /// Color for [`tab_indicator`](Self::tab_indicator). Default: `None`
    /// (falls back to default foreground, then white).
    pub tab_indicator_color: Option<Rgba>,
    /// Whether an unwrapped line wider than the viewport ends in an ellipsis.
    /// Default: false.
    pub truncate: bool,
    /// Position, size, visibility, and legacy text-style flags.
    pub renderable: RenderableOptions,
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            content: StyledText::default(),
            fg: None,
            bg: None,
            attributes: TextAttributes::empty(),
            selection_bg: None,
            selection_fg: None,
            selectable: true,
            wrap_mode: WrapMode::Word,
            text_align: Align::Start,
            tab_indicator: None,
            tab_indicator_color: None,
            truncate: false,
            renderable: RenderableOptions::default(),
        }
    }
}

/// A renderable that displays styled text at a fixed position.
///
/// It implements the shared text-buffer contract,
/// [`TextBufferRenderable`](crate::retained::TextBufferRenderable), in
/// `src/retained/text_buffer.rs`.
#[derive(Debug)]
pub struct TextRenderable {
    /// Shared renderable state: ID, position, size, visibility, colors and text-style flags. The colors and flags form the default style for chunks that set none of their own.
    pub state: RenderableState,
    pub(super) content: String,
    styled_content: StyledText,
    pub(super) text_buffer: TextBuffer,
    pub(super) default_attributes: TextAttributes,
    selectable: bool,
    wrap_mode: WrapMode,
    pub(super) wrap_indent: WrapIndent,
    pub(super) first_line_indent: i32,
    text_align: Align,
    scroll_x: Cell<u32>,
    scroll_y: Cell<u32>,
    line_cache: RefCell<ViewLineCache>,
    selection_endpoints: Option<(usize, usize)>,
    pub(super) selection_range: Option<(usize, usize)>,
    selection_behavior: SelectionBehavior,
    last_selection: Option<LocalSelectionBounds>,
    pub(super) selection_bg: Option<Rgba>,
    pub(super) selection_fg: Option<Rgba>,
    inherited_selection_bg: Option<Rgba>,
    inherited_selection_fg: Option<Rgba>,
    pub(super) tab_indicator: Option<char>,
    pub(super) tab_indicator_color: Option<Rgba>,
    pub(super) truncate: bool,
    /// Width and height of the last draw, so a selection resolves against the
    /// same layout the screen shows when the size is automatic.
    layout_size: Cell<Option<(u32, u32)>>,
    pub(super) legacy_rendering: bool,
    root_text_node: RootTextNodeRenderable,
    has_manual_styled_text: bool,
    node_text: Option<StyledText>,
    synced_root_style: Style,
}

impl TextRenderable {
    /// Create a selectable text renderable with the ID `id`, which replaces any ID in `options`, showing `content` as one unstyled chunk.
    ///
    /// It draws the content without wrapping until a call such as [`set_wrap_mode`](Self::set_wrap_mode) moves it to the styled draw path, which [`with_options`](Self::with_options) uses from the start.
    pub fn new(
        id: impl Into<String>,
        content: impl Into<String>,
        options: RenderableOptions,
    ) -> Self {
        let content = content.into();
        let has_manual_styled_text = !content.is_empty();
        let styled_content = StyledText::from(content.clone());
        let mut state = options_to_state(options);
        state.id = id.into();
        let initial_style = build_state_style(&state, TextAttributes::empty());
        let root_text_node = RootTextNodeRenderable::for_text_id(
            &state.id,
            initial_style.fg,
            initial_style.bg,
            initial_style.attributes,
        );
        let mut renderable = Self {
            state,
            content,
            styled_content,
            text_buffer: TextBuffer::new(),
            default_attributes: TextAttributes::empty(),
            selectable: true,
            wrap_mode: WrapMode::Word,
            wrap_indent: WrapIndent::None,
            first_line_indent: 0,
            text_align: Align::Start,
            scroll_x: Cell::new(0),
            scroll_y: Cell::new(0),
            line_cache: RefCell::new(ViewLineCache::default()),
            selection_endpoints: None,
            selection_range: None,
            selection_behavior: SelectionBehavior::Cell,
            last_selection: None,
            selection_bg: None,
            selection_fg: None,
            inherited_selection_bg: None,
            inherited_selection_fg: None,
            tab_indicator: None,
            tab_indicator_color: None,
            truncate: false,
            layout_size: Cell::new(None),
            legacy_rendering: true,
            root_text_node,
            has_manual_styled_text,
            node_text: None,
            synced_root_style: initial_style,
        };
        renderable.rebuild_text_buffer();
        renderable
    }

    /// Build a styled text renderable with upstream-compatible defaults.
    #[must_use]
    pub fn with_options(id: impl Into<String>, options: TextOptions) -> Self {
        let TextOptions {
            content: styled_content,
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
        if fg.is_some() {
            state.fg = fg;
        }
        if bg.is_some() {
            state.bg = bg;
        }

        let has_manual_styled_text = !styled_content.chunks.is_empty();
        let content = styled_content.plain_text();
        let initial_style = build_state_style(&state, attributes);
        let root_text_node = RootTextNodeRenderable::for_text_id(
            &state.id,
            initial_style.fg,
            initial_style.bg,
            initial_style.attributes,
        );
        let mut renderable = Self {
            state,
            content,
            styled_content,
            text_buffer: TextBuffer::new(),
            default_attributes: attributes,
            selectable,
            wrap_mode,
            wrap_indent: WrapIndent::None,
            first_line_indent: 0,
            text_align,
            scroll_x: Cell::new(0),
            scroll_y: Cell::new(0),
            line_cache: RefCell::new(ViewLineCache::default()),
            selection_endpoints: None,
            selection_range: None,
            selection_behavior: SelectionBehavior::Cell,
            last_selection: None,
            selection_bg,
            selection_fg,
            inherited_selection_bg: None,
            inherited_selection_fg: None,
            tab_indicator,
            tab_indicator_color,
            truncate,
            layout_size: Cell::new(None),
            legacy_rendering: false,
            root_text_node,
            has_manual_styled_text,
            node_text: None,
            synced_root_style: initial_style,
        };
        renderable.rebuild_text_buffer();
        renderable
    }

    /// Return the content without styling.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Return whether manually set content currently takes precedence over
    /// child text nodes.
    #[must_use]
    pub const fn has_manual_styled_text(&self) -> bool {
        self.has_manual_styled_text
    }

    /// Borrow the owned [`RootTextNodeRenderable`].
    #[must_use]
    pub fn root_text_node(&self) -> &RootTextNodeRenderable {
        &self.root_text_node
    }

    /// Mutably borrow the owned [`RootTextNodeRenderable`] and mark this
    /// renderable dirty so the next pass can aggregate changes.
    pub fn root_text_node_mut(&mut self) -> &mut RootTextNodeRenderable {
        self.mark_dirty();
        &mut self.root_text_node
    }

    /// Append a [`TextNodeChild`] to this renderable's root text node and
    /// switch to node-driven aggregation.
    pub fn add_text_node(&mut self, child: TextNodeChild) {
        self.has_manual_styled_text = false;
        self.root_text_node.add(child);
        self.mark_dirty();
    }

    /// Insert a [`TextNodeChild`] before the direct child node whose ID is
    /// `anchor_id`.
    ///
    /// Returns `true` and switches to node-driven aggregation when `anchor_id`
    /// matched a direct child node. Returns `false` without mutating existing
    /// children when `anchor_id` is unknown.
    pub fn insert_text_node_before(&mut self, child: TextNodeChild, anchor_id: &str) -> bool {
        if !self.root_text_node.insert_before(child, anchor_id) {
            return false;
        }
        self.has_manual_styled_text = false;
        self.mark_dirty();
        true
    }

    /// Remove the direct child node with the given ID from the root text node.
    ///
    /// Returns `true` when a child was removed, or `false` without mutating
    /// existing children when `id` is unknown.
    pub fn remove_text_node(&mut self, id: &str) -> bool {
        if !self.root_text_node.remove(id) {
            return false;
        }
        self.mark_dirty();
        true
    }

    /// Return the direct text-node children owned by this renderable's root
    /// text node, in order.
    #[must_use]
    pub fn get_text_children(&self) -> &[TextNodeChild] {
        self.root_text_node.children()
    }

    /// Remove every child from the root text node.
    ///
    /// When node-driven aggregation is active, this also clears the displayed
    /// text buffer and marks the renderable dirty. When manual content takes
    /// precedence, manual content stays intact.
    pub fn clear_text_nodes(&mut self) {
        self.root_text_node.clear();
        if !self.has_manual_styled_text {
            self.content.clear();
            self.node_text = Some(StyledText::default());
            self.rebuild_text_buffer();
            self.clamp_known_scroll();
            self.reapply_last_selection();
            self.root_text_node.mark_clean();
            self.mark_dirty();
        }
    }

    /// Aggregate dirty text nodes into this renderable's text buffer.
    ///
    /// Invoked automatically during [`Renderable::on_lifecycle_pass`] and as a
    /// read-only fallback during [`Renderable::render`] when
    /// `!has_manual_styled_text && root_text_node.is_dirty()`.
    pub fn sync_text_nodes(&mut self) {
        self.sync_root_style();
        if self.has_manual_styled_text || !self.root_text_node.is_dirty() {
            return;
        }
        let parent_style = self.root_node_style();
        let chunks = self
            .root_text_node
            .gather_with_inherited_style(&parent_style);
        let has_chunks = !chunks.is_empty();
        let aggregated = StyledText::new(chunks);
        self.content = aggregated.plain_text();
        if has_chunks {
            self.legacy_rendering = false;
        }
        self.node_text = Some(aggregated);
        self.rebuild_text_buffer();
        self.clamp_known_scroll();
        self.reapply_last_selection();
        self.mark_dirty();
    }

    /// Replace the content with one unstyled chunk.
    pub fn set_content(&mut self, content: impl Into<String>) {
        let new_content = content.into();
        let was_manual = self.has_manual_styled_text;
        let had_node_text = self.node_text.take().is_some();
        self.has_manual_styled_text = true;
        if was_manual && !had_node_text && self.styled_content.is_single_unstyled_text(&new_content)
        {
            // As in upstream Core (PR #2081), reapply a live selection even on
            // equal text so a preceding wrap-mode change takes effect.
            self.reapply_last_selection();
            return;
        }
        self.styled_content = StyledText::from(new_content.clone());
        self.content = new_content;
        self.rebuild_text_buffer();
        self.clamp_known_scroll();
        self.reapply_last_selection();
        self.mark_dirty();
    }

    /// Replace the content with owned styled chunks.
    pub fn set_styled_content(&mut self, content: StyledText) {
        let was_manual = self.has_manual_styled_text;
        let had_node_text = self.node_text.take().is_some();
        self.has_manual_styled_text = true;
        if was_manual && !had_node_text && self.styled_content == content && !self.legacy_rendering
        {
            self.reapply_last_selection();
            return;
        }
        self.content = content.plain_text();
        self.styled_content = content;
        self.legacy_rendering = false;
        self.rebuild_text_buffer();
        self.clamp_known_scroll();
        self.reapply_last_selection();
        self.mark_dirty();
    }

    /// Set the default foreground color for chunks that have none, and mark the renderable for a repaint. An unchanged color does nothing.
    pub fn set_fg(&mut self, fg: Rgba) {
        if self.state.fg == Some(fg) {
            return;
        }
        self.state.fg = Some(fg);
        self.rebuild_text_buffer();
        self.mark_dirty();
    }

    /// Turn bold on or off in the default style for chunks that set no attributes of their own, and mark the renderable for a repaint. An unchanged value does nothing.
    pub fn set_bold(&mut self, bold: bool) {
        if self.state.bold == bold {
            return;
        }
        self.state.bold = bold;
        self.rebuild_text_buffer();
        self.mark_dirty();
    }

    /// Return the line wrapping mode.
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }

    /// Set the line wrapping mode.
    ///
    /// A change to a wrapping mode scrolls back to column 0, as upstream.
    pub fn set_wrap_mode(&mut self, wrap_mode: WrapMode) {
        if self.wrap_mode == wrap_mode && !self.legacy_rendering {
            return;
        }
        if self.wrap_mode != wrap_mode && wrap_mode != WrapMode::None {
            self.scroll_x.set(0);
        }
        self.wrap_mode = wrap_mode;
        self.legacy_rendering = false;
        self.clear_line_cache();
        self.clamp_known_scroll();
        self.mark_dirty();
    }

    /// Return the hanging indentation mode for soft-wrapped continuation lines
    /// (`anomalyco/opentui` PR #1346).
    #[must_use]
    pub const fn wrap_indent(&self) -> WrapIndent {
        self.wrap_indent
    }

    /// Set hanging indentation for soft-wrapped continuation lines.
    pub fn set_wrap_indent(&mut self, wrap_indent: WrapIndent) {
        if self.wrap_indent == wrap_indent && !self.legacy_rendering {
            return;
        }
        self.wrap_indent = wrap_indent;
        self.legacy_rendering = false;
        self.clear_line_cache();
        self.clamp_known_scroll();
        self.mark_dirty();
    }

    /// Tab stop width in cells (upstream issue #2077).
    #[must_use]
    pub fn tab_width(&self) -> u8 {
        self.text_buffer.tab_width()
    }

    /// Set tab stop width in cells (upstream issue #2077).
    pub fn set_tab_width(&mut self, width: u8) {
        let clamped = width.max(1);
        if self.text_buffer.tab_width() == clamped && !self.legacy_rendering {
            return;
        }
        self.text_buffer.set_tab_width(clamped);
        self.legacy_rendering = false;
        self.clear_line_cache();
        self.clamp_known_scroll();
        self.mark_dirty();
    }

    /// First-line indent in cells (negative for hanging indent; upstream issue #2077).
    #[must_use]
    pub const fn first_line_indent(&self) -> i32 {
        self.first_line_indent
    }

    /// Set first-line indent in cells (negative for hanging indent; upstream issue #2077).
    pub fn set_first_line_indent(&mut self, indent: i32) {
        if self.first_line_indent == indent && !self.legacy_rendering {
            return;
        }
        self.first_line_indent = indent;
        self.legacy_rendering = false;
        self.clear_line_cache();
        self.clamp_known_scroll();
        self.mark_dirty();
    }

    /// Return the horizontal alignment used for each rendered line.
    #[must_use]
    pub const fn text_align(&self) -> Align {
        self.text_align
    }

    /// Set horizontal alignment for each rendered line.
    pub fn set_text_align(&mut self, text_align: Align) {
        if self.text_align != text_align || self.legacy_rendering {
            self.text_align = text_align;
            self.legacy_rendering = false;
            self.mark_dirty();
        }
    }

    /// Return the horizontal scroll offset in cells.
    #[must_use]
    pub fn scroll_x(&self) -> u32 {
        self.scroll_x.get()
    }

    /// Set and, when width is known, clamp the horizontal scroll offset.
    pub fn set_scroll_x(&mut self, scroll_x: u32) {
        // Leave the legacy path first, so the clamp measures the drawn layout.
        let was_legacy = std::mem::replace(&mut self.legacy_rendering, false);
        let clamped = self
            .state
            .width
            .map_or(scroll_x, |_| scroll_x.min(self.max_scroll_x()));
        if self.scroll_x.get() == clamped && !was_legacy {
            return;
        }
        self.scroll_x.set(clamped);
        self.mark_dirty();
    }

    /// Return the vertical scroll offset in virtual lines.
    #[must_use]
    pub fn scroll_y(&self) -> u32 {
        self.scroll_y.get()
    }

    /// Set and, when viewport dimensions are known, clamp vertical scrolling.
    pub fn set_scroll_y(&mut self, scroll_y: u32) {
        // Leave the legacy path first, so the clamp measures the drawn layout.
        let was_legacy = std::mem::replace(&mut self.legacy_rendering, false);
        let clamped = if self.state.width.is_some() && self.state.height.is_some() {
            scroll_y.min(self.max_scroll_y())
        } else {
            scroll_y
        };
        if self.scroll_y.get() == clamped && !was_legacy {
            return;
        }
        self.scroll_y.set(clamped);
        self.mark_dirty();
    }

    /// Return the largest valid horizontal scroll offset for a known width.
    ///
    /// As upstream, the widest unwrapped line sets the limit, also when the
    /// text wraps.
    #[must_use]
    pub fn max_scroll_x(&self) -> u32 {
        let Some(width) = self.state.width else {
            return 0;
        };
        cells_u32(self.logical_max_width()).saturating_sub(width)
    }

    /// Return the largest valid vertical scroll offset for a known viewport.
    ///
    /// The line count uses the wrapping of the draw. Text built with
    /// [`TextRenderable::new`] counts unwrapped lines while it stays on the
    /// legacy draw path.
    #[must_use]
    pub fn max_scroll_y(&self) -> u32 {
        let (Some(width), Some(height)) = (self.state.width, self.state.height) else {
            return 0;
        };
        cells_u32(self.line_info(width).virtual_line_count()).saturating_sub(height)
    }

    /// Whether this renderable is eligible for future selection handling.
    #[must_use]
    pub const fn selectable(&self) -> bool {
        self.selectable
    }

    /// Set whether this renderable is eligible for future selection handling.
    pub fn set_selectable(&mut self, selectable: bool) {
        if self.selectable != selectable {
            self.selectable = selectable;
            self.mark_dirty();
        }
    }

    /// Set the colors used to draw renderer-level selection.
    pub fn set_selection_colors(&mut self, bg: Option<Rgba>, fg: Option<Rgba>) {
        if self.selection_bg != bg || self.selection_fg != fg {
            self.selection_bg = bg;
            self.selection_fg = fg;
            self.mark_dirty();
        }
    }

    /// Legacy text draws line by line without wrapping, so its selection
    /// and its selected draw must not wrap either.
    pub(super) fn effective_wrap_mode(&self) -> WrapMode {
        if self.legacy_rendering {
            WrapMode::None
        } else {
            self.wrap_mode
        }
    }

    pub(super) fn selection_size(&self) -> (u32, u32) {
        self.layout_size.get().unwrap_or_else(|| {
            (
                self.state.width.unwrap_or(0),
                self.state.height.unwrap_or(0),
            )
        })
    }

    pub(super) fn default_style(&self) -> Style {
        build_state_style(&self.state, self.default_attributes)
    }

    fn root_node_style(&self) -> TextNodeStyle {
        let defaults = self.default_style();
        let mut style = TextNodeStyle::default().with_attributes(defaults.attributes);
        if let Some(fg) = defaults.fg {
            style = style.with_fg(fg);
        }
        if let Some(bg) = defaults.bg {
            style = style.with_bg(bg);
        }
        style
    }

    fn sync_root_style(&mut self) {
        let current = self.default_style();
        if current.fg != self.synced_root_style.fg {
            self.root_text_node.set_fg(current.fg);
            self.synced_root_style.fg = current.fg;
        }
        if current.bg != self.synced_root_style.bg {
            self.root_text_node.set_bg(current.bg);
            self.synced_root_style.bg = current.bg;
        }
        if current.attributes != self.synced_root_style.attributes {
            self.root_text_node.set_attributes(current.attributes);
            self.synced_root_style.attributes = current.attributes;
        }
    }

    pub(super) fn rebuild_text_buffer(&mut self) {
        self.sync_root_style();
        let defaults = self.default_style();
        let source = if self.has_manual_styled_text {
            &self.styled_content
        } else {
            self.node_text.as_ref().unwrap_or(&self.styled_content)
        };
        let chunks = build_styled_chunks(&source.chunks, defaults);
        self.text_buffer.set_styled_text(&chunks);
        self.clear_line_cache();
    }

    pub(super) fn clear_line_cache(&self) {
        *self.line_cache.borrow_mut() = ViewLineCache::default();
    }

    /// Line layout at `width` in the wrapping mode that the draw uses.
    fn line_info(&self, width: u32) -> crate::text::LineInfo {
        TextBufferView::new(&self.text_buffer)
            .viewport(0, 0, width, 0)
            .wrap_mode(self.effective_wrap_mode())
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .line_info()
    }

    /// Width in cells of the widest unwrapped line.
    pub(super) fn logical_max_width(&self) -> usize {
        TextBufferView::new(&self.text_buffer)
            .first_line_indent(self.first_line_indent)
            .line_info()
            .max_width
    }

    pub(super) fn clamp_known_scroll(&self) {
        if self.state.width.is_some() {
            self.scroll_x
                .set(self.scroll_x.get().min(self.max_scroll_x()));
        }
        if self.state.width.is_some() && self.state.height.is_some() {
            self.scroll_y
                .set(self.scroll_y.get().min(self.max_scroll_y()));
        }
    }
}

/// Build the effective default [`Style`] from `state` and `default_attributes`.
fn build_state_style(state: &RenderableState, default_attributes: TextAttributes) -> Style {
    let mut attrs = TextAttributes::empty();
    if state.bold {
        attrs |= TextAttributes::BOLD;
    }
    if state.italic {
        attrs |= TextAttributes::ITALIC;
    }
    if state.underline {
        attrs |= TextAttributes::UNDERLINE;
    }
    if state.strikethrough {
        attrs |= TextAttributes::STRIKETHROUGH;
    }
    if state.dim {
        attrs |= TextAttributes::DIM;
    }
    if state.blink {
        attrs |= TextAttributes::BLINK;
    }
    Style {
        attributes: attrs.merge(default_attributes),
        fg: state.fg,
        bg: state.bg,
    }
}

/// Resolve [`TextChunk`] entries against `defaults` into [`StyledChunk`] items.
fn build_styled_chunks(chunks: &[TextChunk], defaults: Style) -> Vec<StyledChunk<'_>> {
    chunks
        .iter()
        .map(|chunk| {
            StyledChunk::new(
                &chunk.text,
                Style {
                    fg: chunk.fg.or(defaults.fg),
                    bg: chunk.bg.or(defaults.bg),
                    attributes: chunk.attributes.unwrap_or(defaults.attributes),
                },
            )
        })
        .collect()
}

/// Convert a cell or line count to `u32`, saturating at `u32::MAX`.
pub(super) fn cells_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

//! `MarkdownRenderable` — a markdown document as a node in the retained tree.
//!
//! The crate already renders markdown: [`MarkdownRenderer`] walks a CommonMark
//! document and paints it into a buffer. What it does not do is *live* in a
//! tree — it has no position, no box, and no dirty flag, so an application
//! that wants markdown next to other widgets has to drive it by hand.
//!
//! This is the wrapper that closes that gap. It holds the document and its
//! style, redraws when either changes, and clips to its own box instead of the
//! buffer's edge, which is what lets markdown sit inside a pane.
//!
//! # Measuring
//!
//! [`MarkdownRenderable::measure`] answers "how many rows does this document
//! need at this width" without drawing it anywhere. The first of `measure`,
//! `measured_height`, `layout_hosted_blocks`, `hit_rect`, `block_rows`, and
//! `render` after a change fills a shared layout cache so subsequent queries
//! at the same width return the cached height without laying the document out
//! again. Measuring at a different width keeps a one-row probe and leaves the
//! cache untouched.
//!
//! Measuring is what makes markdown committable to scrollback: a
//! [`ScrollbackSnapshot`](crate::retained::ScrollbackSnapshot) has to declare
//! its height before it is rendered, and for a markdown block only the
//! document knows it.
//!
//! # Streaming
//!
//! [`MarkdownRenderable::append_content`] adds to the document in place, for
//! output that arrives a chunk at a time. While [`is_streaming`](MarkdownRenderable::is_streaming)
//! is true in flat draw mode, rows of settled top-level blocks stay in the
//! widget's scratch buffer and each append lays out only the tail after them;
//! a fence or list that is still open renders as far as it goes and completes
//! itself when the rest arrives, cutting back or redrawing from row 0 if a
//! later chunk extends an earlier block or adds a link/footnote definition.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use crate::buffer::OptimizedBuffer;
use crate::markdown::renderer::ClaimedBlock;
use crate::markdown::{MarkdownInlineHook, MarkdownRenderer, MarkdownStyle, TaskMarkers};
use crate::renderer::Rect;
use crate::retained::base::{
    LifecyclePass, Renderable, RenderableHandle, RenderableOptions, RenderableState,
    options_to_state,
};
use crate::retained::code::CodeRenderable;
use crate::retained::context::RenderContext;
use crate::retained::markdown_block_state::{self as block_state, BlockState};
use crate::retained::markdown_node::{
    MarkdownMath, MarkdownRenderNode, MarkdownToken, MarkdownTokenKind, RenderNodeContext,
};
use crate::retained::markdown_parse_state::{ParseState, parse_incremental};
use crate::retained::markdown_table_options::MarkdownTableOptions;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};

#[path = "markdown_block_children.rs"]
mod block_children;
#[path = "markdown_refresh.rs"]
mod refresh;
#[path = "markdown_stream_rows.rs"]
mod stream_rows;
#[path = "markdown_table_block.rs"]
mod table_block;

/// How a [`MarkdownRenderable`] is built.
///
mod options;
pub use options::MarkdownOptions;

/// Unambiguous alias for [`MarkdownOptions`] to distinguish retained widget
/// construction options from [`crate::markdown::MarkdownOptions`].
pub type MarkdownRenderableOptions = MarkdownOptions;

/// A markdown document positioned in the retained tree.
#[derive(Debug)]
pub struct MarkdownRenderable {
    /// Tree state: position, size, visibility, children, dirty flag.
    pub state: RenderableState,
    content: String,
    style: MarkdownStyle,
    /// Shared syntax theme handle when set via [`set_shared_theme`](Self::set_shared_theme).
    shared_theme: Option<std::sync::Arc<crate::highlight::Theme>>,
    streaming: bool,
    conceal: bool,
    /// Upstream `concealCode`; carried, not applied. See
    /// [`set_conceal_code`](Self::set_conceal_code).
    pub(super) conceal_code: bool,
    render_node: Option<MarkdownRenderNode>,
    layout: crate::markdown::MarkdownOptions,
    /// Passed to [`MarkdownRenderer::with_code_block_panel`].
    code_block_panel: bool,
    /// See [`set_plain_open_fence`](Self::set_plain_open_fence).
    plain_open_fence: bool,
    /// Lazily populated top-level block parse for `top_level()` and
    /// `stable_block_count()`, avoiding eager reparsing on flat streaming appends.
    parsed: RefCell<ParsedCache>,
    /// Passed to [`MarkdownRenderer::with_table_options`].
    table_options: MarkdownTableOptions,
    /// Custom concealed task-list markers (GH #88 / upstream PR #2173).
    task_markers: Option<TaskMarkers>,
    /// Optional synchronous inline span hook (upstream PR #2023 / GH #75).
    inline_hook: Option<MarkdownInlineHook>,
    /// Optional substring filter limiting which blocks/cells invoke `inline_hook`.
    inline_hook_filter: Option<Vec<String>>,
    /// Per-widget (and shared across hosted prose children) rewritten span cache
    /// so `rerun_inline_hook(select)` only re-invokes `inline_hook` for matched
    /// blocks and cells without reparsing.
    inline_hook_cache: Rc<RefCell<crate::markdown::renderer::InlineHookCache>>,
    /// Cache scope key (`0` for the root widget, `index + 1` for hosted prose child `index`).
    inline_hook_scope: usize,
    reconciled_render_node: Option<MarkdownRenderNode>,
    reconciled_conceal: bool,
    reconciled_task_markers: Option<TaskMarkers>,
    reconciled_inline_hook: Option<MarkdownInlineHook>,
    reconciled_inline_hook_filter: Option<Vec<String>>,
    reconciled_key: Option<ReconcileKey>,
    /// See [`set_block_children`](Self::set_block_children).
    block_children: bool,
    blocks: Vec<MarkdownBlockState>,
    /// Shared layout cache and incremental kept-rows streaming buffer.
    stream_rows: RefCell<stream_rows::StreamRowsCache>,
    /// Generation counter bumped on every content mutation.
    content_gen: u64,
    /// Generation counter bumped on every style/layout/option change.
    look_gen: u64,
    /// Session width method propagated by the retained renderer (GH #83).
    pub(super) width_method: Option<crate::unicode::WidthMethod>,
}

#[derive(Debug, Default)]
struct ParsedCache {
    state: Option<ParseState>,
    content_gen: u64,
    math: bool,
    streaming: bool,
    valid: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReconcileKey {
    pub(super) content_gen: u64,
    pub(super) look_gen: u64,
    pub(super) width: u32,
    pub(super) height_limit: Option<u32>,
    pub(super) origin_left: i32,
    pub(super) origin_top: i32,
    pub(super) width_method: crate::unicode::WidthMethod,
}

#[derive(Clone, Debug)]
struct MarkdownBlockState {
    token: MarkdownToken,
    hosted: Option<HostedBlock>,
    /// The cells and column alignments a hosted table was built from; see `markdown_table_block`.
    table_cells: Option<table_block::TableData>,
}

#[derive(Clone, Debug)]
struct HostedBlock {
    handle: RenderableHandle,
    initially_visible: bool,
    /// The hook's node came with no height, so this renderable sizes it to
    /// the rows it reserves and measures it again on each pass.
    auto_height: bool,
}

impl MarkdownRenderable {
    /// Build a markdown renderable.
    #[must_use]
    pub fn new(id: impl Into<String>, options: MarkdownOptions) -> Self {
        let MarkdownOptions {
            content,
            style,
            streaming,
            conceal,
            conceal_code,
            render_node,
            layout,
            table_options,
            block_children,
            renderable,
        } = options;
        let mut state = options_to_state(renderable);
        state.id = id.into();
        Self {
            state,
            content,
            style,
            shared_theme: None,
            streaming,
            conceal,
            conceal_code,
            render_node,
            layout,
            code_block_panel: false,
            plain_open_fence: false,
            parsed: RefCell::new(ParsedCache::default()),
            table_options,
            task_markers: None,
            inline_hook: None,
            inline_hook_filter: None,
            inline_hook_cache: Rc::new(RefCell::new(
                crate::markdown::renderer::InlineHookCache::default(),
            )),
            inline_hook_scope: 0,
            reconciled_render_node: None,
            reconciled_conceal: conceal,
            reconciled_task_markers: None,
            reconciled_inline_hook: None,
            reconciled_inline_hook_filter: None,
            reconciled_key: None,
            block_children,
            blocks: Vec::new(),
            stream_rows: RefCell::new(stream_rows::StreamRowsCache::new()),
            content_gen: 0,
            look_gen: 0,
            width_method: None,
        }
    }

    /// Build a markdown renderable from a document and the default style.
    #[must_use]
    pub fn from_content(
        id: impl Into<String>,
        content: impl Into<String>,
        renderable: RenderableOptions,
    ) -> Self {
        Self::new(
            id,
            MarkdownOptions {
                content: content.into(),
                renderable,
                ..MarkdownOptions::default()
            },
        )
    }

    /// The document.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Replace the document. A no-op if the text is unchanged, so a caller may
    /// set it every frame without forcing a redraw.
    pub fn set_content(&mut self, content: impl Into<String>) {
        let content = content.into();
        if self.content != content {
            let prev_len = self.content.len();
            let is_append = content.starts_with(&self.content);
            self.content = content;
            if is_append {
                self.update_inline_hook_cache_for_append(prev_len);
            } else {
                self.inline_hook_cache.borrow_mut().clear();
            }
            self.invalidate_content(is_append);
            self.invalidate_parsed(is_append);
            self.mark_dirty();
        }
    }

    /// Append to the document, for content that arrives a chunk at a time.
    ///
    /// Appending rather than re-setting matters while streaming: the caller
    /// holds only the new chunk, and asking it to keep the whole document just
    /// to hand it back would make every chunk cost the document's length.
    pub fn append_content(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        let prev_len = self.content.len();
        self.content.push_str(chunk);
        self.update_inline_hook_cache_for_append(prev_len);
        self.invalidate_content(true);
        self.invalidate_parsed(true);
        self.mark_dirty();
    }

    fn update_inline_hook_cache_for_append(&self, prev_len: usize) {
        if self.inline_hook.is_none() {
            return;
        }
        let prev_line_start = self
            .content
            .get(..prev_len)
            .and_then(|prefix| prefix.rfind('\n'))
            .map_or(0, |idx| idx + 1);
        let tail = self.content.get(prev_line_start..).unwrap_or_default();
        if tail.contains("]:") {
            // A newly appended link reference or footnote definition can alter
            // earlier settled blocks, so drop the entire hook cache.
            self.inline_hook_cache.borrow_mut().clear();
        } else {
            let stable_end = self.content.get(..prev_len).map_or(0, stable_boundary);
            self.inline_hook_cache
                .borrow_mut()
                .retain_prefix(stable_end);
        }
    }

    /// Empty the document.
    pub fn clear_content(&mut self) {
        if !self.content.is_empty() {
            if self.content.capacity() > 64 * 1024 {
                self.content = String::new();
            } else {
                self.content.clear();
            }
            self.inline_hook_cache.borrow_mut().clear();
            self.invalidate_content(false);
            self.invalidate_parsed(false);
            self.mark_dirty();
        }
    }

    /// The style.
    #[must_use]
    pub const fn style(&self) -> &MarkdownStyle {
        &self.style
    }

    /// Replace the style and rebuild hosted blocks on the next lifecycle pass.
    ///
    /// A hosted block copies its style when it is built. Dropping those blocks
    /// makes a custom render-node callback run again before the next draw,
    /// matching upstream Markdown style changes. When `style` equals the
    /// current style and no custom `render_node` hook is attached, this is a
    /// no-op (upstream PR #2190); with a custom `render_node` hook attached,
    /// calling `set_style` still forces hosted blocks to rebuild so the hook
    /// can observe updated closure state.
    pub fn set_style(&mut self, style: MarkdownStyle) {
        if self.style == style && self.render_node.is_none() {
            return;
        }
        self.style = style;
        self.shared_theme = None;
        self.inline_hook_cache.borrow_mut().clear();
        self.invalidate_look();
        self.drop_hosted_children();
        self.mark_dirty();
    }

    /// Share a syntax highlighting [`Theme`](crate::highlight::Theme) for fenced code blocks without
    /// copying its token palette (upstream PR #2190).
    ///
    /// When the new theme is value-equal to the current theme, the shared
    /// `Arc` handle is adopted to deduplicate palette storage without marking
    /// the widget dirty.
    pub fn set_shared_theme(&mut self, theme: impl Into<std::sync::Arc<crate::highlight::Theme>>) {
        let arc = theme.into();
        let changed = self.style.code_theme != *arc;
        self.style.code_theme = (*arc).clone();
        self.shared_theme = Some(arc);
        if !changed {
            return;
        }
        self.invalidate_look();
        self.drop_hosted_children();
        self.mark_dirty();
    }

    /// Return a shared handle to this markdown widget's active code-block [`Theme`](crate::highlight::Theme).
    #[must_use]
    pub fn shared_theme(&self) -> std::sync::Arc<crate::highlight::Theme> {
        self.shared_theme.as_ref().map_or_else(
            || std::sync::Arc::new(self.style.code_theme.clone()),
            std::sync::Arc::clone,
        )
    }

    /// The flat renderer's layout options.
    #[must_use]
    pub const fn layout(&self) -> crate::markdown::MarkdownOptions {
        self.layout
    }

    /// Replace the flat renderer's layout options.
    pub fn set_layout(&mut self, layout: crate::markdown::MarkdownOptions) {
        if self.layout != layout {
            self.layout = layout;
            self.inline_hook_cache.borrow_mut().clear();
            self.invalidate_look();
            self.invalidate_parsed(false);
            self.mark_dirty();
        }
    }

    /// Whether code blocks are drawn on a background panel; see
    /// [`set_code_block_panel`](Self::set_code_block_panel). Off by default.
    #[must_use]
    pub const fn code_block_panel(&self) -> bool {
        self.code_block_panel
    }

    /// Set whether code blocks are drawn on a background panel, as
    /// [`MarkdownRenderer::with_code_block_panel`] does: each code row is
    /// filled to the right edge with the background of
    /// [`MarkdownStyle::code_block`], and the fence language is drawn dimmed
    /// at the right of the first row when it fits. Row counts do not change,
    /// so [`measure`](Self::measure) returns the same height either way.
    /// A no-op if the value is unchanged.
    pub fn set_code_block_panel(&mut self, on: bool) {
        // Same shape as `set_layout`: mark dirty only on a change.
        if self.code_block_panel != on {
            self.code_block_panel = on;
            self.invalidate_look();
            self.mark_dirty();
        }
    }

    /// Whether an open code fence at the end of the text is drawn plain; see
    /// [`set_plain_open_fence`](Self::set_plain_open_fence).
    #[must_use]
    pub const fn plain_open_fence(&self) -> bool {
        self.plain_open_fence
    }

    /// Draw a fenced code block at the end of the text whose closing fence
    /// has not arrived without token colours, and highlight it once the
    /// closing fence is in the text.
    ///
    /// The default is `false`. The flat draw passes the setting to
    /// [`MarkdownRenderer::with_plain_open_fence`], and a hosted code child of
    /// an open fence is built without a language. While streaming, this keeps
    /// the open fence at the end of a reply from being highlighted again on
    /// each delta.
    pub fn set_plain_open_fence(&mut self, on: bool) {
        if self.plain_open_fence != on {
            self.plain_open_fence = on;
            self.invalidate_look();
            // Hosted default children were built with the old setting.
            if self.render_node.is_none() {
                self.clear_hosted_blocks();
            }
            self.mark_dirty();
        }
    }

    /// Mark the lazy top-level block parse stale without reparsing eagerly.
    fn invalidate_parsed(&mut self, keep_previous: bool) {
        let parsed = self.parsed.get_mut();
        parsed.valid = false;
        if !keep_previous || !self.streaming {
            parsed.state = None;
        }
    }

    /// Ensure the lazy top-level block parse matches the current document and options.
    pub(super) fn ensure_parsed_tokens(
        &self,
    ) -> std::cell::Ref<'_, [crate::retained::markdown_parse_state::ParsedToken]> {
        {
            let mut cache = self.parsed.borrow_mut();
            let current = cache.valid
                && cache.state.is_some()
                && cache.content_gen == self.content_gen
                && cache.math == self.layout.math
                && cache.streaming == self.streaming;
            if !current {
                let (previous, trailing_unstable) = if self.streaming {
                    (cache.state.take(), block_state::STREAMING_TRAILING_UNSTABLE)
                } else {
                    (None, 0)
                };
                cache.state = Some(parse_incremental(
                    &self.content,
                    previous,
                    trailing_unstable,
                    self.layout.math,
                ));
                cache.content_gen = self.content_gen;
                cache.math = self.layout.math;
                cache.streaming = self.streaming;
                cache.valid = true;
            }
        }
        std::cell::Ref::map(self.parsed.borrow(), |cache| {
            cache
                .state
                .as_ref()
                .map_or(&[][..], |state| state.tokens.as_slice())
        })
    }

    /// The top-level blocks of the text.
    fn top_level(&self) -> Vec<MarkdownToken> {
        let tokens = self.ensure_parsed_tokens();
        tokens.iter().map(|parsed| parsed.token.clone()).collect()
    }

    /// The table options; see [`set_table_options`](Self::set_table_options).
    /// Upstream `tableOptions`.
    #[must_use]
    pub const fn table_options(&self) -> &MarkdownTableOptions {
        &self.table_options
    }

    /// Replace the table options and redraw. Upstream's `tableOptions` setter.
    /// Only `style`, `borders`, `outer_border` and `cell_padding_x` change the
    /// drawn tables; see [`MarkdownTableOptions`]. A no-op if the value is
    /// unchanged. Hosted tables are rebuilt with the new options on the next
    /// pass; other hosted blocks keep their children.
    pub fn set_table_options(&mut self, options: MarkdownTableOptions) {
        if self.table_options != options {
            self.table_options = options;
            self.invalidate_look();
            self.drop_hosted_tables();
            self.mark_dirty();
        }
    }

    /// The flat renderer this widget measures and draws with. Every render
    /// path builds it here, so measuring and drawing use the same options.
    fn flat_renderer(&self) -> MarkdownRenderer {
        let renderer = MarkdownRenderer::with_options(self.style.clone(), self.layout)
            .with_code_block_panel(self.code_block_panel)
            .with_plain_open_fence(self.plain_open_fence)
            .with_table_options(&self.table_options);
        if self.conceal {
            renderer.with_task_markers(self.task_markers.clone().unwrap_or_default())
        } else {
            renderer
        }
    }

    pub(super) fn inline_hook_config(
        &self,
    ) -> Option<crate::markdown::renderer::InlineHookConfig<'_>> {
        self.inline_hook
            .as_ref()
            .map(|hook| crate::markdown::renderer::InlineHookConfig {
                hook,
                filter: self.inline_hook_filter.as_deref(),
                conceal: self.conceal,
                cache: Some(&self.inline_hook_cache),
                scope_id: self.inline_hook_scope,
            })
    }

    pub(super) fn share_inline_hook_cache(
        &mut self,
        cache: Rc<RefCell<crate::markdown::renderer::InlineHookCache>>,
        scope_id: usize,
    ) {
        self.inline_hook_cache = cache;
        self.inline_hook_scope = scope_id;
    }

    /// Configured synchronous inline span hook, if any (upstream PR #2023 / GH #75).
    #[must_use]
    pub const fn inline_hook(&self) -> Option<&MarkdownInlineHook> {
        self.inline_hook.as_ref()
    }

    /// Set or clear the synchronous inline span hook for paragraphs, headings,
    /// lists, blockquotes, and table cells (upstream PR #2023 / GH #75). Code
    /// blocks and `render_node` results never reach the hook. Link spans can
    /// change the label and style but do not register URLs for terminal or GPU
    /// presentation.
    pub fn set_inline_hook(&mut self, hook: Option<MarkdownInlineHook>) {
        let unchanged = match (&self.inline_hook, &hook) {
            (Some(current), Some(next)) => current.same_callback(next),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.inline_hook = hook;
            self.inline_hook_cache.borrow_mut().clear();
            self.invalidate_look();
            if self.render_node.is_none() && self.block_children {
                self.clear_hosted_blocks();
            }
            self.mark_dirty();
        }
    }

    /// Configured substring filter for [`inline_hook`](Self::inline_hook).
    #[must_use]
    pub fn inline_hook_filter(&self) -> Option<&[String]> {
        self.inline_hook_filter.as_deref()
    }

    /// Restrict [`inline_hook`](Self::inline_hook) to blocks and table cells
    /// whose source contains at least one entry in `filter`. Passing `None`
    /// runs the hook on every prose block and table cell.
    pub fn set_inline_hook_filter(&mut self, filter: Option<Vec<String>>) {
        if self.inline_hook_filter != filter {
            self.inline_hook_filter = filter;
            self.inline_hook_cache.borrow_mut().clear();
            self.invalidate_look();
            if self.render_node.is_none() && self.block_children {
                self.clear_hosted_blocks();
            }
            self.mark_dirty();
        }
    }

    /// Re-run the inline hook on shown blocks and table cells whose source
    /// `select` accepts without re-parsing the Markdown document (upstream
    /// `rerunInlineHook`, PR #2023 / GH #75). Does nothing without a hook.
    pub fn rerun_inline_hook(&mut self, mut select: impl FnMut(&str) -> bool) {
        if self.inline_hook.is_none() {
            return;
        }
        let cache_was_empty = self.inline_hook_cache.borrow().is_empty();
        let evicted_scopes = self
            .inline_hook_cache
            .borrow_mut()
            .evict_selected(&mut select);
        let mut any_matched = !evicted_scopes.is_empty();

        if self.block_children && self.render_node.is_none() {
            let mut drop_handles = Vec::new();
            let mut dirty_handles = Vec::new();
            for (index, block) in self.blocks.iter_mut().enumerate() {
                if block.token.kind == MarkdownTokenKind::Code {
                    continue;
                }
                if let Some(table) = &block.table_cells {
                    let matched = table
                        .cells
                        .iter()
                        .flat_map(|row| row.iter())
                        .any(|cell| select(&cell.source));
                    if matched {
                        any_matched = true;
                        if let Some(hosted) = block.hosted.take() {
                            drop_handles.push(hosted.handle);
                        }
                    }
                } else {
                    let scope_id = index + 1;
                    if evicted_scopes.contains(&scope_id)
                        && let Some(hosted) = &block.hosted
                    {
                        dirty_handles.push(hosted.handle);
                    }
                }
            }
            for handle in drop_handles {
                self.destroy_hosted(handle);
            }
            for handle in dirty_handles {
                if let Some(child) = self.get_renderable_by_handle_mut(handle) {
                    child.mark_dirty();
                }
            }
        }

        if any_matched || (cache_was_empty && !self.block_children) {
            self.invalidate_look();
            self.mark_dirty();
        }
    }

    /// Configured concealed task-list markers, or `None` for the defaults
    /// (`☐` and `☑`) when [`conceal`](Self::conceal) is enabled.
    #[must_use]
    pub const fn task_markers(&self) -> Option<&TaskMarkers> {
        self.task_markers.as_ref()
    }

    /// Set the task-list box markers used when [`conceal`](Self::conceal) is
    /// enabled (GH #88 / upstream PR #2173). Updates existing items on the
    /// next render, including while streaming. Has no effect when `conceal` is
    /// false.
    pub fn set_task_markers(&mut self, markers: Option<TaskMarkers>) {
        if self.task_markers != markers {
            self.task_markers = markers;
            self.invalidate_look();
            self.drop_hosted_children();
            self.mark_dirty();
        }
    }

    /// Whether more content is still expected.
    #[must_use]
    pub const fn is_streaming(&self) -> bool {
        self.streaming
    }

    /// Set whether more content is still expected.
    pub fn set_streaming(&mut self, streaming: bool) {
        if self.streaming != streaming {
            self.streaming = streaming;
            self.invalidate_look();
            if !streaming {
                self.invalidate_parsed(false);
            }
            self.mark_dirty();
        }
    }

    /// Whether markdown syntax markers (such as concealed task boxes) are
    /// hidden; see [`MarkdownOptions::conceal`].
    #[must_use]
    pub const fn conceal(&self) -> bool {
        self.conceal
    }

    /// Set whether markdown syntax markers are hidden.
    pub const fn set_conceal(&mut self, conceal: bool) {
        if self.conceal != conceal {
            self.conceal = conceal;
            self.look_gen = self.look_gen.wrapping_add(1);
            self.state.dirty = true;
        }
    }

    /// The current top-level block renderer.
    #[must_use]
    pub const fn render_node(&self) -> Option<&MarkdownRenderNode> {
        self.render_node.as_ref()
    }

    /// Replace the top-level block renderer. Reconciliation occurs on the next
    /// lifecycle pass, so the hook takes effect only when a
    /// [`CliRenderer`](crate::retained::CliRenderer) renders this widget; see
    /// [`MarkdownOptions::render_node`].
    pub fn set_render_node(&mut self, render_node: Option<MarkdownRenderNode>) {
        let unchanged = match (&self.render_node, &render_node) {
            (Some(current), Some(next)) => current.same_callback(next),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.render_node = render_node;
            self.invalidate_look();
            self.mark_dirty();
        }
    }

    /// How many rows the document needs at `width`.
    ///
    /// Nothing is drawn outside the widget's offscreen cache. Reads or fills
    /// the shared layout cache when `width` matches (or the cache is stale),
    /// and uses a one-row probe without disturbing the cache when probing a
    /// different width.
    pub(super) fn with_effective_width_method<T>(&self, f: impl FnOnce() -> T) -> T {
        if let Some(method) = self.width_method {
            crate::unicode::with_width_method(method, f)
        } else {
            f()
        }
    }

    #[must_use]
    pub fn measure(&self, width: u32) -> u32 {
        self.measure_cached(width)
    }

    /// The width this renderable draws at inside `available` columns.
    ///
    /// An explicit width wins; otherwise the renderable takes what is left of
    /// the buffer to the right of its own left edge.
    fn content_width(&self, available: u32) -> u32 {
        self.state
            .width
            .unwrap_or_else(|| available.saturating_sub(self.state.left.max(0) as u32))
    }
}

mod layout;

mod offered;
mod tail;

mod parser;
pub use parser::markdown_stable_boundary;
pub(crate) use parser::{
    DefaultChildFlags, default_renderable, fence_is_open, i32_from_u32, markdown_blocks,
    nonnegative_margin, stable_boundary, stable_boundary_with_lock, top_level_tokens,
};
#[cfg(test)]
use parser::{is_closing_fence, is_container_start, parse_fence_open};

mod render;

#[cfg(test)]
mod tests;

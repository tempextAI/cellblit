//! Shared layout cache and incremental kept-rows streaming for
//! [`MarkdownRenderable`] (`STREAMING_MARKDOWN_DESIGN.md` D1-D8, GH #78,
//! upstream PR #2174).
//!
//! - **Layout cache (all modes):** one layout per content/look/width/height
//!   change, shared across `measure`, `measured_height`, `layout_hosted_blocks`,
//!   `hit_rect`, `block_rows`, and `render`.
//! - **Kept rows (flat streaming mode):** settled top-level blocks stay drawn in
//!   the scratch buffer; each append clears only the tail below `kept_row`,
//!   lays out only the tail, cuts back if a block grows across `kept_end`, and
//!   drops kept rows if a link reference or footnote definition ends past
//!   `oldest_len`.

use std::fmt;
use std::ops::Range;

use super::{MarkdownRenderable, stable_boundary_with_lock};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::link::LinkPool;
use crate::markdown::MarkdownRenderer;
use crate::markdown::renderer::{
    ClaimedBlock, ClaimedBlockRow, EMPTY_DEFS_FINGERPRINT, StreamBoundaryState, StreamTailReport,
};
use crate::retained::renderer::links::{PaintLinkKey, paint_link_key, with_active_link_pool};
use crate::unicode::WidthMethod;

/// Maximum number of `(offset, row, block_count)` cutback records kept while
/// streaming (`STREAMING_MARKDOWN_DESIGN.md` §4.3).
const MAX_KEPT_RECORDS: usize = 64;

#[derive(Default)]
struct CachedRenderer {
    look_gen: u64,
    renderer: Option<MarkdownRenderer>,
}

impl fmt::Debug for CachedRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedRenderer")
            .field("look_gen", &self.look_gen)
            .field("present", &self.renderer.is_some())
            .finish()
    }
}

impl CachedRenderer {
    fn get_or_build(
        &mut self,
        look_gen: u64,
        build: impl FnOnce() -> MarkdownRenderer,
    ) -> &mut MarkdownRenderer {
        if self.look_gen != look_gen {
            self.renderer = None;
            self.look_gen = look_gen;
        }
        self.renderer.get_or_insert_with(build)
    }

    fn clear(&mut self) {
        self.renderer = None;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LayoutCacheKey {
    content_gen: u64,
    look_gen: u64,
    inline_hook_cache_gen: u64,
    width: u32,
    height_limit: Option<u32>,
    width_method: WidthMethod,
    claimed: Vec<ClaimedBlock>,
}

#[derive(Clone, Copy, Debug)]
struct KeptRecord {
    offset: usize,
    row: u32,
    block_count: usize,
    state: Option<StreamBoundaryState>,
}

#[derive(Debug)]
pub(super) struct StreamRowsCache {
    /// Offscreen target holding the drawn rows (and kept prefix rows while streaming).
    pub(super) scratch: OptimizedBuffer,
    key: Option<LayoutCacheKey>,
    paint_links: Option<PaintLinkKey>,
    /// Full laid-out document row count (even when `height_limit` caps `scratch`).
    pub(super) total_rows: u32,
    /// Claimed-block row assignments for `layout_hosted_blocks`.
    pub(super) claimed_rows: Vec<ClaimedBlockRow>,
    /// Per-top-level-block row ranges (`start..end`) for `block_rows()`.
    pub(super) block_rows: Vec<Range<u32>>,
    /// Cached flat renderer reused across appends with unchanged `look_gen`.
    renderer: CachedRenderer,

    // Kept-rows incremental streaming state (flat mode while `streaming == true`).
    kept_look_gen: u64,
    kept_width: u32,
    kept_height_limit: Option<u32>,
    kept_width_method: Option<WidthMethod>,
    kept_end: usize,
    kept_row: u32,
    kept_state: Option<StreamBoundaryState>,
    kept_scanner_boundary: usize,
    kept_scanner_locked: bool,
    kept_block_rows: Vec<Range<u32>>,
    records: Vec<KeptRecord>,
    oldest_len: usize,
    kept_defs_fingerprint: u64,
}

impl StreamRowsCache {
    pub(super) fn new() -> Self {
        Self {
            scratch: OptimizedBuffer::new(1, 1),
            key: None,
            paint_links: None,
            total_rows: 0,
            claimed_rows: Vec::new(),
            block_rows: Vec::new(),
            renderer: CachedRenderer::default(),
            kept_look_gen: 0,
            kept_width: 0,
            kept_height_limit: None,
            kept_width_method: None,
            kept_end: 0,
            kept_row: 0,
            kept_state: None,
            kept_scanner_boundary: 0,
            kept_scanner_locked: false,
            kept_block_rows: Vec::new(),
            records: Vec::new(),
            oldest_len: 0,
            kept_defs_fingerprint: 0,
        }
    }

    /// Drop all kept prefix rows while keeping scratch buffer allocation.
    pub(super) fn drop_kept(&mut self) {
        self.kept_end = 0;
        self.kept_row = 0;
        self.kept_state = None;
        self.kept_scanner_boundary = 0;
        self.kept_scanner_locked = false;
        self.kept_block_rows.clear();
        self.records.clear();
        self.oldest_len = 0;
        self.kept_defs_fingerprint = 0;
        self.kept_width_method = None;
    }

    pub(super) fn drop_renderer(&mut self) {
        self.renderer.clear();
    }

    fn reset_kept_meta(
        &mut self,
        look_gen: u64,
        width: u32,
        height_limit: Option<u32>,
        width_method: WidthMethod,
    ) {
        self.drop_kept();
        self.kept_look_gen = look_gen;
        self.kept_width = width;
        self.kept_height_limit = height_limit;
        self.kept_width_method = Some(width_method);
    }

    fn advance_scanner(&mut self, content: &str) -> usize {
        if self.kept_scanner_locked {
            return self.kept_scanner_boundary;
        }
        let base = self.kept_scanner_boundary;
        let tail = content.get(base..).unwrap_or_default();
        let (rel_stable, locked) = stable_boundary_with_lock(tail);
        let scanner = base.saturating_add(rel_stable);
        self.kept_scanner_boundary = scanner;
        self.kept_scanner_locked = locked;
        scanner
    }

    /// Invalidate the layout cache entry without reallocating `scratch`.
    pub(super) fn invalidate_key(&mut self) {
        self.key = None;
    }

    #[allow(clippy::too_many_arguments)]
    fn matches_layout(
        &self,
        content_gen: u64,
        look_gen: u64,
        inline_hook_cache_gen: u64,
        width: u32,
        height_limit: Option<u32>,
        width_method: WidthMethod,
        claimed: &[ClaimedBlock],
    ) -> bool {
        self.key.as_ref().is_some_and(|key| {
            key.content_gen == content_gen
                && key.look_gen == look_gen
                && key.inline_hook_cache_gen == inline_hook_cache_gen
                && key.width == width
                && key.height_limit == height_limit
                && key.width_method == width_method
                && key.claimed.as_slice() == claimed
        })
    }

    /// Whether the cached `total_rows` is valid for `width` (regardless of
    /// `height_limit`, because `total_rows` is always the full uncapped height).
    fn matches_measure(
        &self,
        content_gen: u64,
        look_gen: u64,
        inline_hook_cache_gen: u64,
        width: u32,
        width_method: WidthMethod,
        claimed: &[ClaimedBlock],
    ) -> bool {
        self.key.as_ref().is_some_and(|key| {
            key.content_gen == content_gen
                && key.look_gen == look_gen
                && key.inline_hook_cache_gen == inline_hook_cache_gen
                && key.width == width
                && key.width_method == width_method
                && key.claimed.as_slice() == claimed
        })
    }

    /// Whether the cached layout is current for content/look/width_method at
    /// some width.
    fn is_current_for(
        &self,
        content_gen: u64,
        look_gen: u64,
        inline_hook_cache_gen: u64,
        width_method: WidthMethod,
    ) -> bool {
        self.key.as_ref().is_some_and(|key| {
            key.content_gen == content_gen
                && key.look_gen == look_gen
                && key.inline_hook_cache_gen == inline_hook_cache_gen
                && key.width_method == width_method
        })
    }

    fn kept_matches(
        &self,
        look_gen: u64,
        width: u32,
        height_limit: Option<u32>,
        width_method: WidthMethod,
    ) -> bool {
        self.kept_look_gen == look_gen
            && self.kept_width == width
            && self.kept_height_limit == height_limit
            && self.kept_width_method == Some(width_method)
    }
}

impl MarkdownRenderable {
    pub(super) fn effective_width_method(&self) -> WidthMethod {
        self.width_method
            .unwrap_or_else(crate::unicode::width_method)
    }

    /// Bump `look_gen`, drop kept streaming rows, and invalidate the layout cache.
    pub(super) fn invalidate_look(&mut self) {
        self.look_gen = self.look_gen.wrapping_add(1);
        let cache = self.stream_rows.get_mut();
        cache.drop_kept();
        cache.drop_renderer();
        cache.invalidate_key();
    }

    /// Bump `content_gen` after a content mutation. Drops kept rows unless
    /// `is_append` is true.
    pub(super) fn invalidate_content(&mut self, is_append: bool) {
        self.content_gen = self.content_gen.wrapping_add(1);
        let cache = self.stream_rows.get_mut();
        if !is_append {
            cache.drop_kept();
        }
        cache.invalidate_key();
    }

    /// Ensure the layout cache is populated for `(width, self.state.height)`.
    pub(super) fn ensure_layout(&self, width: u32) {
        self.ensure_layout_inner(width, false);
    }

    pub(super) fn ensure_paint_layout(&self, width: u32) {
        self.ensure_layout_inner(width, true);
    }

    fn ensure_layout_inner(&self, width: u32, for_paint: bool) {
        let paint_links = paint_link_key();
        let inline_hook_cache_gen = self.inline_hook_cache.borrow().generation();
        if self.content.is_empty() || width == 0 {
            let mut cache = self.stream_rows.borrow_mut();
            cache.total_rows = 0;
            cache.claimed_rows.clear();
            cache.block_rows.clear();
            cache.drop_kept();
            if cache.scratch.cells().len() > 1 || cache.scratch.size() != (1, 1) {
                cache.scratch.resize(1, 1);
            }
            cache.scratch.shrink_to_fit();
            cache.key = Some(LayoutCacheKey {
                content_gen: self.content_gen,
                look_gen: self.look_gen,
                inline_hook_cache_gen,
                width,
                height_limit: self.state.height,
                width_method: self.effective_width_method(),
                claimed: Vec::new(),
            });
            return;
        }

        let width_method = self.effective_width_method();
        let claimed = self.claimed_blocks(width);
        let mut cache_guard = self.stream_rows.borrow_mut();
        let cache = &mut *cache_guard;
        if cache.matches_layout(
            self.content_gen,
            self.look_gen,
            inline_hook_cache_gen,
            width,
            self.state.height,
            width_method,
            &claimed,
        ) && (!for_paint || cache.paint_links == paint_links)
        {
            return;
        }
        if cache.paint_links != paint_links {
            // Kept rows carry pool IDs, even when the geometry did not change.
            cache.drop_kept();
            cache.paint_links = paint_links;
        }

        let max_rows = self.state.height.unwrap_or(u32::MAX);
        let can_keep_rows = self.streaming
            && claimed.is_empty()
            && self.render_node.is_none()
            && !self.block_children
            && self.inline_hook.is_none();

        if !can_keep_rows {
            cache.drop_kept();
            let mut claimed_rows = Vec::new();
            let mut block_rows = Vec::new();
            let rows = self.with_effective_width_method(|| {
                let renderer = cache
                    .renderer
                    .get_or_build(self.look_gen, || self.flat_renderer());
                with_active_link_pool(|links| {
                    renderer.render_grown_with_claimed_blocks_and_rows(
                        &mut cache.scratch,
                        width,
                        Rgba::TRANSPARENT,
                        &self.content,
                        &claimed,
                        max_rows,
                        links,
                        self.inline_hook_config(),
                        &mut claimed_rows,
                        &mut block_rows,
                    )
                })
            });
            let visible = rows.min(max_rows);
            if visible > 0 {
                cache.scratch.grow_rows(visible, Rgba::TRANSPARENT);
                cache.scratch.truncate_rows(visible);
            }
            cache.total_rows = rows;
            cache.claimed_rows = claimed_rows;
            cache.block_rows = block_rows;
            cache.key = Some(LayoutCacheKey {
                content_gen: self.content_gen,
                look_gen: self.look_gen,
                inline_hook_cache_gen,
                width,
                height_limit: self.state.height,
                width_method,
                claimed,
            });
            return;
        }

        // Flat streaming mode with kept rows (STREAMING_MARKDOWN_DESIGN.md §4.3-4.4).
        if !cache.kept_matches(self.look_gen, width, self.state.height, width_method) {
            cache.reset_kept_meta(self.look_gen, width, self.state.height, width_method);
        }

        let scanner = cache.advance_scanner(&self.content);
        let report = with_active_link_pool(|links| {
            self.render_kept_stream_tail(cache, width, width_method, scanner, max_rows, links)
        });

        // Combine kept block rows with drawn tail block rows BEFORE advancing kept state.
        let mut full_block_rows = cache.kept_block_rows.clone();
        full_block_rows.extend(report.block_rows.iter().cloned());

        // Advance settled boundary directly from the single-pass tail report.
        if report.settled > cache.kept_end && report.settled_row <= max_rows {
            if cache.kept_end == 0 {
                cache.oldest_len = self.content.len();
                cache.kept_defs_fingerprint = report.defs_fingerprint;
            }
            cache.kept_end = report.settled;
            cache.kept_row = report.settled_row;
            cache.kept_state = report.settled_state;
            let settled_count = report.settled_block_count.min(report.block_rows.len());
            cache
                .kept_block_rows
                .extend(report.block_rows[..settled_count].iter().cloned());
            if cache.records.len() >= MAX_KEPT_RECORDS {
                cache.records.remove(0);
            }
            cache.records.push(KeptRecord {
                offset: cache.kept_end,
                row: cache.kept_row,
                block_count: cache.kept_block_rows.len(),
                state: cache.kept_state,
            });
        }

        let visible = report.rows.min(max_rows);
        if visible > 0 {
            cache.scratch.grow_rows(visible, Rgba::TRANSPARENT);
            cache.scratch.truncate_rows(visible);
        }
        cache.total_rows = report.rows;
        cache.claimed_rows.clear();
        cache.block_rows = full_block_rows;
        cache.key = Some(LayoutCacheKey {
            content_gen: self.content_gen,
            look_gen: self.look_gen,
            inline_hook_cache_gen,
            width,
            height_limit: self.state.height,
            width_method,
            claimed,
        });
    }

    fn render_kept_stream_tail(
        &self,
        cache: &mut StreamRowsCache,
        width: u32,
        width_method: WidthMethod,
        scanner: usize,
        max_rows: u32,
        mut links: Option<&mut LinkPool>,
    ) -> StreamTailReport {
        let isolated_state =
            if cache.kept_end > 0 && cache.kept_defs_fingerprint == EMPTY_DEFS_FINGERPRINT {
                cache.kept_state
            } else {
                None
            };
        let mut report = self.with_effective_width_method(|| {
            let renderer = cache
                .renderer
                .get_or_build(self.look_gen, || self.flat_renderer());
            renderer.render_stream_tail_with_state(
                &mut cache.scratch,
                width,
                Rgba::TRANSPARENT,
                &self.content,
                cache.kept_end,
                cache.kept_row,
                scanner,
                max_rows,
                isolated_state,
                links.as_deref_mut(),
            )
        });

        // Cutback if a block in the new text grew across `kept_end` (at most 3 tail draws).
        if report.start < cache.kept_end {
            if let Some(pos) = cache
                .records
                .iter()
                .rposition(|rec| rec.offset <= report.start)
            {
                let rec = cache.records[pos];
                cache.kept_end = rec.offset;
                cache.kept_row = rec.row;
                cache.kept_state = rec.state;
                cache.kept_block_rows.truncate(rec.block_count);
                cache.records.truncate(pos + 1);
            } else {
                cache.reset_kept_meta(self.look_gen, width, self.state.height, width_method);
            }
            report = self.with_effective_width_method(|| {
                let renderer = cache
                    .renderer
                    .get_or_build(self.look_gen, || self.flat_renderer());
                renderer.render_stream_tail_with_state(
                    &mut cache.scratch,
                    width,
                    Rgba::TRANSPARENT,
                    &self.content,
                    cache.kept_end,
                    cache.kept_row,
                    scanner,
                    max_rows,
                    None,
                    links.as_deref_mut(),
                )
            });
            if report.start < cache.kept_end {
                cache.reset_kept_meta(self.look_gen, width, self.state.height, width_method);
                report = self.with_effective_width_method(|| {
                    let renderer = cache
                        .renderer
                        .get_or_build(self.look_gen, || self.flat_renderer());
                    renderer.render_stream_tail_with_state(
                        &mut cache.scratch,
                        width,
                        Rgba::TRANSPARENT,
                        &self.content,
                        0,
                        0,
                        scanner,
                        max_rows,
                        None,
                        links.as_deref_mut(),
                    )
                });
            }
        }

        // Conservative definition-change drop (D7): any link reference or
        // footnote definition ending after `oldest_len`, OR any change to the
        // definition set (including a tail definition turning into prose),
        // drops kept rows and redraws whole text from row 0.
        if cache.kept_end > 0
            && (report.last_def_end > cache.oldest_len
                || report.defs_fingerprint != cache.kept_defs_fingerprint)
        {
            cache.reset_kept_meta(self.look_gen, width, self.state.height, width_method);
            report = self.with_effective_width_method(|| {
                let renderer = cache
                    .renderer
                    .get_or_build(self.look_gen, || self.flat_renderer());
                renderer.render_stream_tail_with_state(
                    &mut cache.scratch,
                    width,
                    Rgba::TRANSPARENT,
                    &self.content,
                    0,
                    0,
                    scanner,
                    max_rows,
                    None,
                    links,
                )
            });
        }

        report
    }

    /// Measure height at `width`, reading or filling the layout cache when
    /// `width` matches or the cache is stale, and falling back to a one-row
    /// probe when probing a different width (`STREAMING_MARKDOWN_DESIGN.md` §4.2).
    pub(super) fn measure_cached(&self, width: u32) -> u32 {
        if self.content.is_empty() || width == 0 {
            return 0;
        }
        let width_method = self.effective_width_method();
        let inline_hook_cache_gen = self.inline_hook_cache.borrow().generation();
        let claimed = self.claimed_blocks(width);
        {
            let cache = self.stream_rows.borrow();
            if cache.matches_measure(
                self.content_gen,
                self.look_gen,
                inline_hook_cache_gen,
                width,
                width_method,
                &claimed,
            ) {
                return cache.total_rows;
            }
            // Outside paint, do not replace kept rows carrying pool IDs with a
            // pool-free probe. The next paint can still advance from its prefix.
            if (cache.paint_links.is_some() && paint_link_key().is_none())
                || cache.is_current_for(
                    self.content_gen,
                    self.look_gen,
                    inline_hook_cache_gen,
                    width_method,
                )
            {
                drop(cache);
                return self.with_effective_width_method(|| {
                    let mut probe = OptimizedBuffer::new(width, 1);
                    self.flat_renderer().render_to_with_claimed_blocks(
                        &mut probe,
                        (0, 0),
                        &self.content,
                        &claimed,
                        &mut Vec::new(),
                        self.inline_hook_config(),
                    )
                });
            }
        }
        self.ensure_layout(width);
        self.stream_rows.borrow().total_rows
    }

    /// Row ranges (`start..end`) of each top-level block from the latest layout,
    /// in order (upstream PR #2174).
    ///
    /// Suitable for passing directly to
    /// [`ScrollbackSurface::commit_rows`](crate::retained::ScrollbackSurface::commit_rows)
    /// when committing finalized blocks during streaming: commit blocks `from..to`
    /// with start `rows[from - 1].end` (or `rows[0].start` for `from == 0`) and
    /// end `rows[to - 1].end`.
    ///
    /// Returns an empty list when the document is empty or has zero width. When
    /// `state.width` is set, lays out (or reuses the cache) at that exact width;
    /// otherwise reuses the latest cached width when still current, or falls
    /// back to 80 columns.
    #[must_use]
    pub fn block_rows(&self) -> Vec<Range<u32>> {
        if self.content.is_empty() {
            return Vec::new();
        }
        if let Some(width) = self.state.width {
            if width == 0 {
                return Vec::new();
            }
            self.ensure_layout(width);
            return self.stream_rows.borrow().block_rows.clone();
        }
        let width_method = self.effective_width_method();
        let inline_hook_cache_gen = self.inline_hook_cache.borrow().generation();
        let cached_width = {
            let cache = self.stream_rows.borrow();
            if cache.is_current_for(
                self.content_gen,
                self.look_gen,
                inline_hook_cache_gen,
                width_method,
            ) {
                cache.key.as_ref().map(|k| k.width)
            } else {
                None
            }
        };
        let width = cached_width.unwrap_or(80);
        if width == 0 {
            return Vec::new();
        }
        self.ensure_layout(width);
        self.stream_rows.borrow().block_rows.clone()
    }
}

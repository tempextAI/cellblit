//! Inline hook capture and emission for [`MarkdownRenderer`]
//! (upstream `anomalyco/opentui` PR #2023 / GH #75).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::CowStr;

use super::{
    LinkPool, MarkdownRenderer, OptimizedBuffer, Style, autolink_destination, link_with_destination,
};
use crate::markdown::inline_hook::{
    MarkdownInlineContext, MarkdownInlineHook, MarkdownInlineSpan, hook_source,
    matches_inline_hook_filter,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct InlineHookCacheKey {
    scope_id: usize,
    source_start: usize,
    source_end: usize,
    table_cell: bool,
    conceal: bool,
}

#[derive(Clone, Debug)]
struct CachedHookEntry {
    source: String,
    spans: Vec<MarkdownInlineSpan>,
}

/// Maximum cached inline-hook entries retained per widget before eviction.
const MAX_INLINE_HOOK_CACHE_ENTRIES: usize = 4_096;

/// Per-widget cache of rewritten inline spans keyed by `(scope, source range,
/// table_cell, conceal)` so [`MarkdownRenderable::rerun_inline_hook`] only
/// re-invokes the hook for prose blocks and table cells accepted by `select`.
#[derive(Debug, Default)]
pub struct InlineHookCache {
    entries: HashMap<InlineHookCacheKey, CachedHookEntry>,
    generation: u64,
}

impl InlineHookCache {
    pub(crate) const fn generation(&self) -> u64 {
        self.generation
    }

    fn shrink_if_oversized(&mut self) {
        let len = self.entries.len();
        let cap = self.entries.capacity();
        if len == 0 && cap > 64 {
            self.entries = HashMap::new();
        } else if cap > len.saturating_mul(4).saturating_add(64) {
            self.entries.shrink_to(len.saturating_mul(2).max(64));
        }
    }

    pub(crate) fn clear(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.generation = self.generation.wrapping_add(1);
        }
        self.shrink_if_oversized();
    }

    pub(crate) fn clear_scope(&mut self, scope_id: usize) {
        let before = self.entries.len();
        self.entries.retain(|key, _| key.scope_id != scope_id);
        if self.entries.len() != before {
            self.generation = self.generation.wrapping_add(1);
            self.shrink_if_oversized();
        }
    }

    /// Keep root-scope (`scope_id == 0`) cached entries whose source ends at or
    /// before `stable_end`, evicting unstable trailing entries without
    /// discarding settled prefix blocks across streaming appends.
    pub(crate) fn retain_prefix(&mut self, stable_end: usize) {
        let before = self.entries.len();
        self.entries
            .retain(|key, _| key.scope_id != 0 || key.source_end <= stable_end);
        if self.entries.len() != before {
            self.generation = self.generation.wrapping_add(1);
            self.shrink_if_oversized();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Evict every cached entry whose exact hook `source` satisfies `select`,
    /// returning the `scope_id`s of evicted entries.
    pub(crate) fn evict_selected(&mut self, select: &mut impl FnMut(&str) -> bool) -> Vec<usize> {
        let mut evicted_scopes = Vec::new();
        self.entries.retain(|key, entry| {
            if select(&entry.source) {
                evicted_scopes.push(key.scope_id);
                false
            } else {
                true
            }
        });
        if !evicted_scopes.is_empty() {
            self.generation = self.generation.wrapping_add(1);
            self.shrink_if_oversized();
        }
        evicted_scopes
    }

    fn get(&self, key: &InlineHookCacheKey, source: &str) -> Option<Vec<MarkdownInlineSpan>> {
        self.entries
            .get(key)
            .filter(|entry| entry.source == source)
            .map(|entry| entry.spans.clone())
    }

    fn insert(&mut self, key: InlineHookCacheKey, source: String, spans: Vec<MarkdownInlineSpan>) {
        if self.entries.len() >= MAX_INLINE_HOOK_CACHE_ENTRIES && !self.entries.contains_key(&key) {
            self.entries.clear();
            self.generation = self.generation.wrapping_add(1);
            self.shrink_if_oversized();
        }
        self.entries.insert(key, CachedHookEntry { source, spans });
    }
}

/// Borrowed inline hook configuration threaded through one render pass so
/// [`MarkdownRenderer`] stays `Send + Sync`.
#[derive(Clone, Copy)]
pub struct InlineHookConfig<'a> {
    pub(crate) hook: &'a MarkdownInlineHook,
    pub(crate) filter: Option<&'a [String]>,
    pub(crate) conceal: bool,
    pub(crate) cache: Option<&'a RefCell<InlineHookCache>>,
    pub(crate) scope_id: usize,
}

/// Inline spans collected for one prose block or table cell before running the
/// configured [`MarkdownInlineHook`](crate::markdown::MarkdownInlineHook).
#[derive(Debug)]
pub(super) struct ProseCapture {
    pub(super) source: Range<usize>,
    pub(super) is_heading: bool,
    pub(super) table_cell: bool,
    pub(super) base_style: Style,
    pub(super) spans: Vec<MarkdownInlineSpan>,
}

impl MarkdownRenderer {
    /// Start capturing inline spans for a prose block or table cell when an
    /// inline hook is configured.
    pub(super) fn begin_prose_capture(
        &mut self,
        source: Range<usize>,
        is_heading: bool,
        table_cell: bool,
        base_style: Style,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) {
        if inline_hook.is_none() {
            return;
        }
        self.prose_capture = Some(ProseCapture {
            source,
            is_heading,
            table_cell,
            base_style,
            spans: Vec::new(),
        });
    }

    /// Ensure a prose capture is open for tight list-item inline content.
    pub(super) fn ensure_tight_item_capture(
        &mut self,
        source: &Range<usize>,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) {
        if inline_hook.is_none()
            || self.prose_capture.is_some()
            || self.table.is_some()
            || self.code.is_some()
            || self.list_stack.is_empty()
        {
            return;
        }
        self.prose_capture = Some(ProseCapture {
            source: source.clone(),
            is_heading: false,
            table_cell: false,
            base_style: self.current_style,
            spans: Vec::new(),
        });
    }

    /// Append plain text (splitting bare autolinks when enabled) into the
    /// active prose capture. Returns `true` if captured.
    pub(super) fn capture_hook_text(
        &mut self,
        text: &str,
        source: &Range<usize>,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) -> bool {
        self.ensure_tight_item_capture(source, inline_hook);
        if self.prose_capture.is_none() {
            return false;
        }
        let style = self.current_style;
        let active_link = self.active_link_urls.last().cloned();
        let autolink = self.options.gfm_autolinks && self.link_depth == 0;
        let link_style = self.style.link;
        if let Some(capture) = self.prose_capture.as_mut() {
            capture.source.end = capture.source.end.max(source.end);
            if !autolink || active_link.is_some() {
                capture
                    .spans
                    .push(span_from_style(text.to_owned(), style, active_link, false));
            } else {
                push_text_with_autolinks(text, style, link_style, &mut capture.spans);
            }
        }
        true
    }

    /// Append an inline code span into the active prose capture. Returns `true`
    /// if captured.
    pub(super) fn capture_hook_code(
        &mut self,
        text: &str,
        source: &Range<usize>,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) -> bool {
        self.ensure_tight_item_capture(source, inline_hook);
        if self.prose_capture.is_none() {
            return false;
        }
        let style = self.code_style();
        let active_link = self.active_link_urls.last().cloned();
        if let Some(capture) = self.prose_capture.as_mut() {
            capture.source.end = capture.source.end.max(source.end);
            capture
                .spans
                .push(span_from_style(text.to_owned(), style, active_link, true));
        }
        true
    }

    /// Append a soft or hard break into the active prose capture. Returns
    /// `true` if captured.
    pub(super) fn capture_hook_break(&mut self, hard: bool) -> bool {
        let Some(capture) = self.prose_capture.as_mut() else {
            return false;
        };
        if capture.table_cell {
            capture.spans.push(span_from_style(
                " ".to_owned(),
                capture.base_style,
                None,
                false,
            ));
            return true;
        }
        let text = if hard {
            if self.options.hard_break_blank_row {
                "\n\n".to_owned()
            } else {
                "\n".to_owned()
            }
        } else if self.options.soft_break_as_space {
            " ".to_owned()
        } else {
            "\n".to_owned()
        };
        capture
            .spans
            .push(span_from_style(text, self.current_style, None, false));
        true
    }

    /// Append an explicit link destination suffix (` (url)`) into the active
    /// prose capture when `show_link_destinations` is enabled.
    pub(super) fn capture_hook_link_suffix(&mut self, destination: &str) -> bool {
        let Some(capture) = self.prose_capture.as_mut() else {
            return false;
        };
        let style = self.current_style;
        let url = self.active_link_urls.last().cloned();
        capture.spans.push(span_from_style(
            format!(" ({destination})"),
            style,
            url,
            false,
        ));
        true
    }

    /// Append plain text under `html_subset` mode into the active prose capture.
    /// Returns `true` if captured.
    pub(super) fn capture_hook_html_text(
        &mut self,
        text: &str,
        source: &Range<usize>,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) -> bool {
        if self.html_block.is_some() {
            return false;
        }
        self.ensure_tight_item_capture(source, inline_hook);
        if self.prose_capture.is_none() {
            return false;
        }
        let breaks = std::mem::take(&mut self.html_breaks);
        for _ in 0..breaks {
            self.capture_hook_break(true);
        }
        let style = self.html_text_style();
        let saved = std::mem::replace(&mut self.current_style, style);
        let captured = self.capture_hook_text(text, source, inline_hook);
        self.current_style = saved;
        captured
    }

    /// Append a pre-styled inline span (such as a footnote marker `[1]` or raw
    /// inline HTML) into the active prose capture so it stays in source order.
    pub(super) fn capture_hook_inline_span(
        &mut self,
        text: String,
        style: Style,
        source: &Range<usize>,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) -> bool {
        self.ensure_tight_item_capture(source, inline_hook);
        let Some(capture) = self.prose_capture.as_mut() else {
            return false;
        };
        capture.source.end = capture.source.end.max(source.end);
        let active_link = self.active_link_urls.last().cloned();
        capture
            .spans
            .push(span_from_style(text, style, active_link, false));
        true
    }

    /// Finish the active prose or table-cell capture, invoke the inline hook
    /// when the filter matches, and paint or capture the resulting spans.
    pub(super) fn flush_prose_capture(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        mut links: Option<&mut LinkPool>,
        inline_hook: Option<InlineHookConfig<'_>>,
    ) {
        let Some(capture) = self.prose_capture.take() else {
            return;
        };
        let raw_slice = markdown.get(capture.source.clone()).unwrap_or_default();
        let source_text = if capture.table_cell {
            raw_slice.trim().to_owned()
        } else if capture.is_heading {
            hook_source(raw_slice)
        } else {
            raw_slice.trim_end_matches(['\r', '\n']).to_owned()
        };

        let spans = if let Some(cfg) = inline_hook {
            let cache_key = InlineHookCacheKey {
                scope_id: cfg.scope_id,
                source_start: capture.source.start,
                source_end: capture.source.end,
                table_cell: capture.table_cell,
                conceal: cfg.conceal,
            };
            if let Some(cached) = cfg
                .cache
                .and_then(|cache| cache.borrow().get(&cache_key, &source_text))
            {
                cached
            } else {
                let result = if matches_inline_hook_filter(cfg.filter, &source_text) {
                    let ctx = MarkdownInlineContext {
                        source: &source_text,
                        conceal: cfg.conceal,
                        style: &self.style,
                        table_cell: capture.table_cell,
                    };
                    cfg.hook.call(capture.spans, &ctx)
                } else {
                    capture.spans
                };
                if let Some(cache) = cfg.cache {
                    cache
                        .borrow_mut()
                        .insert(cache_key, source_text, result.clone());
                }
                result
            }
        } else {
            capture.spans
        };

        // GFM autolinks were already split before running the hook, and the
        // hook owns the final `span.link` values. Suppress re-autolinking while
        // painting the returned spans so explicit or hook-assigned links are
        // never overwritten.
        let saved_link_depth = self.link_depth;
        self.link_depth = self.link_depth.saturating_add(1);

        if capture.table_cell {
            for span in spans {
                if span.text.is_empty() {
                    continue;
                }
                let style =
                    self.style_for_hook_span(&span, capture.base_style, links.as_deref_mut());
                self.capture_cell_text(&span.text, style, !span.code, links.as_deref_mut());
            }
            self.link_depth = saved_link_depth;
            return;
        }

        let saved_style = self.current_style;
        for span in spans {
            if span.text.is_empty() {
                continue;
            }
            let style = self.style_for_hook_span(&span, capture.base_style, links.as_deref_mut());
            self.current_style = style;
            if span.code {
                self.write_inline_unit(buffer, &span.text, style);
            } else {
                for (index, line) in span.text.split('\n').enumerate() {
                    if index > 0 {
                        self.newline(buffer);
                    }
                    if !line.is_empty() {
                        let cow = CowStr::Borrowed(line);
                        self.write_text_direct(buffer, &cow, links.as_deref_mut());
                    }
                }
            }
        }
        self.current_style = saved_style;
        self.link_depth = saved_link_depth;
    }

    fn style_for_hook_span(
        &self,
        span: &MarkdownInlineSpan,
        base: Style,
        links: Option<&mut LinkPool>,
    ) -> Style {
        let mut style = Style {
            fg: span.fg.or(base.fg),
            bg: span.bg.or(base.bg),
            attributes: span.attributes.unwrap_or(base.attributes),
        };
        if let Some(url) = span.link.as_deref()
            && let Some(pool) = links
        {
            style = link_with_destination(style, pool, url, self.max_link_destination_bytes);
        }
        style
    }
}

fn span_from_style(
    text: String,
    style: Style,
    link: Option<String>,
    code: bool,
) -> MarkdownInlineSpan {
    let attrs = style.attributes.clear_link_id();
    MarkdownInlineSpan {
        text,
        fg: style.fg,
        bg: style.bg,
        attributes: (!attrs.is_empty()).then_some(attrs),
        link,
        code,
        target: None,
    }
}

fn push_text_with_autolinks(
    text: &str,
    style: Style,
    link_style: Style,
    out: &mut Vec<MarkdownInlineSpan>,
) {
    let mut cursor = 0usize;
    let bytes = text.as_bytes();
    while cursor < bytes.len() {
        let ws_start = cursor;
        while cursor < bytes.len() && text[cursor..].starts_with(char::is_whitespace) {
            let ch = text[cursor..].chars().next().unwrap_or(' ');
            cursor += ch.len_utf8();
        }
        let word_start = cursor;
        while cursor < bytes.len() && !text[cursor..].starts_with(char::is_whitespace) {
            let ch = text[cursor..].chars().next().unwrap_or(' ');
            cursor += ch.len_utf8();
        }
        let word = &text[word_start..cursor];
        if let Some((end, kind)) = super::autolink_match(word) {
            if ws_start < word_start {
                out.push(span_from_style(
                    text[ws_start..word_start].to_owned(),
                    style,
                    None,
                    false,
                ));
            }
            let (link_text, rest) = word.split_at(end);
            out.push(span_from_style(
                link_text.to_owned(),
                style.merge(link_style),
                Some(autolink_destination(link_text, kind)),
                false,
            ));
            if !rest.is_empty() {
                out.push(span_from_style(rest.to_owned(), style, None, false));
            }
        } else if ws_start < cursor {
            // Coalesce adjacent plain spans with identical style.
            let piece = &text[ws_start..cursor];
            if let Some(last) = out.last_mut()
                && !last.code
                && last.link.is_none()
                && last.fg == style.fg
                && last.bg == style.bg
                && last.attributes == {
                    let attrs = style.attributes.clear_link_id();
                    (!attrs.is_empty()).then_some(attrs)
                }
            {
                last.text.push_str(piece);
            } else {
                out.push(span_from_style(piece.to_owned(), style, None, false));
            }
        }
    }
}

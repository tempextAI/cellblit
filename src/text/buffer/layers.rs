//! Capture-named highlight layers with lazy style resolution and bounded
//! capture-group slot reclamation (GH #79 / upstream PRs #2025, #2026, #2030,
//! #2036, #2091).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::{StyleRun, TextBuffer};
use crate::highlight::{SyntaxStyleRegistry, Theme, TokenKind};
use crate::style::Style;
use crate::text::segment::StyledSegment;

/// Identifier for a named capture highlight layer on a [`TextBuffer`].
///
/// Layers are ordered by their priority when resolving styles: priority-0
/// application highlights paint underneath syntax highlights (`priority = 1`),
/// while priority-1+ legacy highlights and higher-priority layers paint above
/// syntax.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HighlightLayerId(pub u32);

impl HighlightLayerId {
    /// Default layer ID for application-provided highlights beneath syntax.
    pub const APP: Self = Self(0);
    /// Default layer ID for syntax-highlighting captures.
    pub const SYNTAX: Self = Self(1);

    /// Create a layer identifier from a raw `u32`.
    #[must_use]
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Return the underlying raw `u32` identifier.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// One capture-named highlight span inside a [`TextBuffer`] highlight layer.
///
/// `start..end` is a byte range into the buffer text. The capture group name
/// (for example `"keyword"` or `"keyword.control"`) is resolved lazily against
/// the active [`SyntaxStyleRegistry`] or capture [`Theme`] whenever styles are
/// queried or rendered, so theme swaps require zero re-tokenization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureHighlightRun {
    /// Inclusive start byte offset into the buffer text.
    pub start: usize,
    /// Exclusive end byte offset into the buffer text.
    pub end: usize,
    /// Capture group name resolved lazily at style-lookup time.
    pub capture: String,
    /// Run-local priority within its layer (default `0`). Orders overlapping
    /// runs inside the same layer without escaping the layer's own priority.
    pub priority: u8,
}

impl CaptureHighlightRun {
    /// Create a capture highlight run over byte range `start..end`.
    #[must_use]
    pub fn new(start: usize, end: usize, capture: impl Into<String>) -> Self {
        Self {
            start,
            end,
            capture: capture.into(),
            priority: 0,
        }
    }

    /// Set a run-local priority within the layer.
    #[must_use]
    pub const fn with_priority(mut self, priority: u8) -> Self {
        self.priority = priority;
        self
    }
}

/// Compact interned capture group handle inside [`CaptureGroupTable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct CaptureGroupId(u32);

#[derive(Clone, Debug)]
struct CaptureGroupSlot {
    name: String,
    specificity: u8,
    ref_count: usize,
}

/// Bounded, slot-reclaiming capture-name interner for a [`TextBuffer`].
///
/// Replaces global append-only group-set tables (upstream PR #2091): dropping
/// or replacing highlight layers decrements refcounts and immediately returns
/// unused slots to `free_list`, preventing unbounded growth across thousands
/// of theme or highlight replacements.
#[derive(Clone, Debug, Default)]
pub(super) struct CaptureGroupTable {
    slots: Vec<Option<CaptureGroupSlot>>,
    by_name: HashMap<String, CaptureGroupId>,
    free_list: Vec<u32>,
    active_count: usize,
}

impl CaptureGroupTable {
    pub(super) fn intern(&mut self, name: &str) -> CaptureGroupId {
        if let Some(&id) = self.by_name.get(name) {
            if let Some(slot) = self.slots.get_mut(id.0 as usize).and_then(Option::as_mut) {
                slot.ref_count = slot.ref_count.saturating_add(1);
            }
            return id;
        }

        let specificity = u8::try_from(name.split('.').count()).unwrap_or(u8::MAX);
        let owned = name.to_owned();
        let slot_data = CaptureGroupSlot {
            name: owned.clone(),
            specificity,
            ref_count: 1,
        };

        let id = if let Some(free_idx) = self.free_list.pop() {
            self.slots[free_idx as usize] = Some(slot_data);
            CaptureGroupId(free_idx)
        } else {
            let idx = u32::try_from(self.slots.len()).unwrap_or(u32::MAX);
            self.slots.push(Some(slot_data));
            CaptureGroupId(idx)
        };

        self.by_name.insert(owned, id);
        self.active_count = self.active_count.saturating_add(1);
        id
    }

    pub(super) fn release(&mut self, id: CaptureGroupId) {
        let Some(slot_opt) = self.slots.get_mut(id.0 as usize) else {
            return;
        };
        let should_free = match slot_opt.as_mut() {
            Some(slot) => {
                slot.ref_count = slot.ref_count.saturating_sub(1);
                slot.ref_count == 0
            }
            None => false,
        };
        if should_free {
            if let Some(removed) = slot_opt.take() {
                self.by_name.remove(&removed.name);
                self.free_list.push(id.0);
                self.active_count = self.active_count.saturating_sub(1);
            }
        }
    }

    pub(super) fn get(&self, id: CaptureGroupId) -> Option<(&str, u8)> {
        self.slots
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .map(|slot| (slot.name.as_str(), slot.specificity))
    }

    pub(super) fn clear(&mut self) {
        self.slots.clear();
        self.by_name.clear();
        self.free_list.clear();
        self.active_count = 0;
    }

    pub(super) const fn active_len(&self) -> usize {
        self.active_count
    }

    pub(super) fn slot_capacity(&self) -> usize {
        self.slots.len()
    }
}

#[derive(Clone, Debug)]
pub(super) struct InternedCaptureRun {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) group: CaptureGroupId,
    pub(super) priority: u8,
}

#[derive(Clone, Debug)]
pub(super) struct HighlightLayerState {
    pub(super) priority: u8,
    pub(super) runs: Vec<InternedCaptureRun>,
}

#[derive(Clone, Debug)]
pub(super) struct CaptureThemeBinding {
    pub(super) theme: Arc<Theme>,
    pub(super) language: Option<String>,
}

impl TextBuffer {
    /// Replace a capture-named highlight layer on this buffer.
    ///
    /// Runs store byte ranges and interned capture names resolved lazily
    /// against [`syntax_styles`](Self::syntax_styles) or the capture [`Theme`]
    /// attached via [`set_capture_theme`](Self::set_capture_theme). Passing an
    /// empty `runs` vector clears `layer_id`.
    ///
    /// Dropped capture names from the previous layer are immediately reclaimed
    /// in the buffer's bounded capture group table.
    pub fn set_highlight_layer(
        &mut self,
        layer_id: HighlightLayerId,
        priority: u8,
        runs: Vec<CaptureHighlightRun>,
    ) {
        self.set_highlight_layer_borrowed(
            layer_id,
            priority,
            runs.iter()
                .map(|r| (r.start, r.end, r.capture.as_str(), r.priority)),
        );
    }

    /// Replace a capture-named highlight layer from borrowed capture names
    /// without per-run heap `String` allocations.
    ///
    /// Interns incoming runs *before* releasing the previous layer's runs so
    /// capture names that stay live keep their slots without hash-map churn.
    pub(crate) fn set_highlight_layer_borrowed<'a>(
        &mut self,
        layer_id: HighlightLayerId,
        priority: u8,
        runs: impl IntoIterator<Item = (usize, usize, &'a str, u8)>,
    ) {
        let iter = runs.into_iter();
        let (lower, _) = iter.size_hint();
        let mut interned = Vec::with_capacity(lower);
        for (start, end, capture, run_priority) in iter {
            if start >= end || capture.is_empty() {
                continue;
            }
            let group = self.capture_groups.intern(capture);
            interned.push(InternedCaptureRun {
                start,
                end,
                group,
                priority: run_priority,
            });
        }

        let old = if interned.is_empty() {
            self.highlight_layers.remove(&layer_id)
        } else {
            self.highlight_layers.insert(
                layer_id,
                HighlightLayerState {
                    priority,
                    runs: interned,
                },
            )
        };

        if let Some(old) = old {
            for run in old.runs {
                self.capture_groups.release(run.group);
            }
        }
        self.bump_revision();
    }

    /// Clear a single capture-named highlight layer and reclaim its capture slots.
    ///
    /// Returns `true` if the layer existed.
    pub fn clear_highlight_layer(&mut self, layer_id: HighlightLayerId) -> bool {
        let Some(old) = self.highlight_layers.remove(&layer_id) else {
            return false;
        };
        for run in old.runs {
            self.capture_groups.release(run.group);
        }
        self.bump_revision();
        true
    }

    /// Clear every capture-named highlight layer and reset the capture group table.
    pub fn clear_highlight_layers(&mut self) {
        if self.highlight_layers.is_empty() {
            return;
        }
        self.highlight_layers.clear();
        self.capture_groups.clear();
        self.bump_revision();
    }

    /// Whether any capture-named highlight layers are currently attached.
    #[must_use]
    pub fn has_highlight_layers(&self) -> bool {
        !self.highlight_layers.is_empty()
    }

    /// Number of capture runs currently stored in `layer_id`.
    #[must_use]
    pub fn highlight_layer_len(&self, layer_id: HighlightLayerId) -> usize {
        self.highlight_layers
            .get(&layer_id)
            .map_or(0, |layer| layer.runs.len())
    }

    /// Attach a [`Theme`] (and optional language name) for lazy capture-name
    /// resolution.
    ///
    /// Swapping the capture theme invalidates only the style lookup cache and
    /// never requires re-tokenizing buffer content. Whichever of
    /// `set_capture_theme` or [`set_syntax_styles`](Self::set_syntax_styles)
    /// was called more recently takes precedence for overlapping capture names,
    /// while the other remains available as fallback.
    pub fn set_capture_theme(&mut self, theme: Arc<Theme>, language: Option<String>) {
        self.capture_theme = Some(CaptureThemeBinding { theme, language });
        self.capture_theme_first = true;
        self.bump_revision();
    }

    /// Detach the capture [`Theme`] binding.
    pub fn clear_capture_theme(&mut self) {
        if self.capture_theme.take().is_some() {
            self.capture_theme_first = false;
            self.bump_revision();
        }
    }

    /// Number of distinct capture group names currently referenced by active layers.
    #[must_use]
    pub const fn capture_group_table_len(&self) -> usize {
        self.capture_groups.active_len()
    }

    /// Total slot count allocated in the capture group table (active + reclaimed).
    ///
    /// Remains bounded across repeated layer and theme replacements because
    /// dropped slots are returned to the free list.
    #[must_use]
    pub fn capture_group_table_capacity(&self) -> usize {
        self.capture_groups.slot_capacity()
    }
}

/// Resolve a capture group name lazily against the active style tables.
///
/// Returns `None` when the capture has no explicit style so lower layers
/// (such as priority-0 application highlights) show through cleanly.
fn resolve_capture_style(
    syntax_styles: Option<&SyntaxStyleRegistry>,
    capture_theme: Option<&CaptureThemeBinding>,
    capture_theme_first: bool,
    name: &str,
) -> Option<Style> {
    let from_registry = || {
        syntax_styles
            .and_then(|reg| lookup_registry_capture(reg, name))
            .filter(|&style| style != Style::NONE)
    };
    let from_theme = || {
        capture_theme
            .and_then(|binding| {
                lookup_theme_capture(&binding.theme, binding.language.as_deref(), name)
            })
            .filter(|&style| style != Style::NONE)
    };

    if capture_theme_first {
        from_theme().or_else(from_registry)
    } else {
        from_registry().or_else(from_theme)
    }
}

fn lookup_registry_capture(registry: &SyntaxStyleRegistry, name: &str) -> Option<Style> {
    if let Some(id) = registry.id_for_name(name) {
        if let Some(style) = registry.style(id) {
            return Some(style);
        }
    }
    // Try progressively shorter dot-separated prefixes (e.g. `keyword.control.flow`
    // -> `keyword.control` -> `keyword`).
    let mut candidate = name;
    while let Some((prefix, _)) = candidate.rsplit_once('.') {
        if let Some(id) = registry.id_for_name(prefix) {
            if let Some(style) = registry.style(id) {
                return Some(style);
            }
        }
        candidate = prefix;
    }
    None
}

fn explicit_theme_style(theme: &Theme, language: Option<&str>, kind: TokenKind) -> Option<Style> {
    if let Some(lang) = language {
        let lang_style = *theme.style_for_language(lang, kind);
        let base_style = *theme.style_for(kind);
        if lang_style != base_style {
            return Some(lang_style);
        }
    }
    theme.explicit_style(kind).copied()
}

fn parent_token_kind(parent: &str) -> Option<TokenKind> {
    TokenKind::from_scope_name(parent).or_else(|| {
        TokenKind::ALL.into_iter().find(|k| {
            k.scope_name()
                .strip_prefix(parent)
                .is_some_and(|rest| rest.starts_with('.'))
        })
    })
}

fn lookup_theme_capture(theme: &Theme, language: Option<&str>, name: &str) -> Option<Style> {
    // Try exact scope name first, then progressively shorter dot-separated
    // prefixes down to the base parent (matching `lookup_registry_capture` and
    // `code_chunks::group_style`).
    let mut candidate = name;
    loop {
        if let Some(kind) = TokenKind::from_scope_name(candidate) {
            if let Some(style) = explicit_theme_style(theme, language, kind) {
                return Some(style);
            }
        }
        if let Some((prefix, _)) = candidate.rsplit_once('.') {
            candidate = prefix;
        } else {
            break;
        }
    }
    parent_token_kind(candidate).and_then(|kind| explicit_theme_style(theme, language, kind))
}

struct ResolvedSpan {
    start: usize,
    end: usize,
    style: Style,
    layer_priority: u8,
    run_priority: u8,
    is_capture: bool,
    specificity: u8,
    order: usize,
}

/// Sweep legacy [`StyledSegment`]s and lazily resolved capture highlight layers
/// into merged, non-overlapping [`StyleRun`]s.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_layered_style_runs(
    default_style: Style,
    text_len: usize,
    segments: &[StyledSegment],
    layers: &BTreeMap<HighlightLayerId, HighlightLayerState>,
    groups: &CaptureGroupTable,
    syntax_styles: Option<&SyntaxStyleRegistry>,
    capture_theme: Option<&CaptureThemeBinding>,
    capture_theme_first: bool,
) -> Vec<StyleRun> {
    let mut resolved_cache: HashMap<u32, Option<Style>> = HashMap::new();
    let total_layer_runs: usize = layers.values().map(|l| l.runs.len()).sum();
    let mut spans: Vec<ResolvedSpan> = Vec::with_capacity(segments.len() + total_layer_runs);
    let mut empties: Vec<usize> = Vec::new();
    let mut order = 0usize;

    for seg in segments {
        let idx = spans.len();
        spans.push(ResolvedSpan {
            start: seg.range.start,
            end: seg.range.end,
            style: seg.style,
            layer_priority: seg.priority,
            run_priority: 0,
            is_capture: false,
            specificity: 0,
            order,
        });
        order += 1;
        if seg.is_empty() {
            empties.push(idx);
        }
    }

    for layer in layers.values() {
        for run in &layer.runs {
            let end = run.end.min(text_len);
            let start = run.start.min(end);
            if start >= end {
                continue;
            }
            let Some((name, specificity)) = groups.get(run.group) else {
                continue;
            };
            let style = *resolved_cache.entry(run.group.0).or_insert_with(|| {
                resolve_capture_style(syntax_styles, capture_theme, capture_theme_first, name)
            });
            let Some(style) = style else {
                continue;
            };
            spans.push(ResolvedSpan {
                start,
                end,
                style,
                layer_priority: layer.priority,
                run_priority: run.priority,
                is_capture: true,
                specificity,
                order,
            });
            order += 1;
        }
    }

    let mut boundaries = Vec::with_capacity(spans.len().saturating_mul(2));
    let mut starts: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    let mut ends: Vec<(usize, usize)> = Vec::with_capacity(spans.len());

    for (i, span) in spans.iter().enumerate() {
        if span.start >= span.end {
            continue;
        }
        boundaries.push(span.start);
        boundaries.push(span.end);
        starts.push((span.start, i));
        ends.push((span.end, i));
    }

    boundaries.sort_unstable();
    boundaries.dedup();
    starts.sort_unstable();
    ends.sort_unstable();

    let mut empty_in: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &i in &empties {
        let p = spans[i].start;
        if let Err(pos) = boundaries.binary_search(&p) {
            if pos >= 1 && pos < boundaries.len() {
                empty_in.entry(pos - 1).or_default().push(i);
            }
        }
    }

    let mut runs = Vec::with_capacity(boundaries.len().saturating_sub(1));
    let mut active: Vec<usize> = Vec::new();
    let mut legacy_buf: Vec<usize> = Vec::new();
    let mut covering: Vec<usize> = Vec::new();
    let mut start_cursor = 0usize;
    let mut end_cursor = 0usize;

    for (w, window) in boundaries.windows(2).enumerate() {
        let start = window[0];
        let end = window[1];

        while let Some(&(_, idx)) = ends.get(end_cursor).filter(|&&(pos, _)| pos == start) {
            if let Ok(pos) = active.binary_search(&idx) {
                active.remove(pos);
            }
            end_cursor += 1;
        }
        while let Some(&(_, idx)) = starts.get(start_cursor).filter(|&&(pos, _)| pos == start) {
            if let Err(pos) = active.binary_search(&idx) {
                active.insert(pos, idx);
            }
            start_cursor += 1;
        }
        if start >= end {
            continue;
        }

        // Preserve exact legacy staircase filtering among `StyledSegment`s so
        // attaching a capture layer anywhere in the buffer never alters how
        // unrelated overlapping legacy segments combine.
        legacy_buf.clear();
        covering.clear();
        for &i in &active {
            if spans[i].is_capture {
                covering.push(i);
            } else {
                legacy_buf.push(i);
            }
        }
        if let Some(es) = empty_in.get(&w) {
            legacy_buf.extend_from_slice(es);
            legacy_buf.sort_unstable();
        }
        let mut max_legacy_priority = 0u8;
        for &i in &legacy_buf {
            let pri = spans[i].layer_priority;
            if pri >= max_legacy_priority {
                covering.push(i);
                max_legacy_priority = pri;
            }
        }

        // Order surviving spans so:
        // - Lower layer_priority paints underneath higher layer_priority
        //   (e.g. priority-0 app highlights paint beneath priority-1 syntax).
        // - At equal layer_priority, capture layers (`!is_capture == false`)
        //   paint before legacy segments (`!is_capture == true`), preserving
        //   v0.30.0 priority-1+ app highlight overlays above syntax.
        // - Within a capture layer, run_priority orders runs without escaping
        //   layer_priority, then specificity, then insertion order.
        if covering.len() > 1 {
            covering.sort_unstable_by_key(|&i| {
                let s = &spans[i];
                (
                    s.layer_priority,
                    !s.is_capture,
                    s.run_priority,
                    s.specificity,
                    s.order,
                )
            });
        }

        let mut style = default_style;
        for &i in &covering {
            style = style.merge(spans[i].style);
        }

        runs.push(StyleRun {
            range: start..end,
            style,
        });
    }

    runs
}

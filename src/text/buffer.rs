//! Styled text buffer with highlighting support.
//!
//! This module provides [`TextBuffer`], a rope-backed text storage that
//! supports styled segments and syntax highlighting. Use this for read-only
//! or display-oriented text. For editing with cursor and undo, see
//! [`EditBuffer`](super::EditBuffer).

#[path = "buffer/compat.rs"]
mod compat;
mod layers;
mod style_ids;

pub use layers::{CaptureHighlightRun, HighlightLayerId};

use crate::highlight::SyntaxStyleRegistry;
use crate::style::Style;
use crate::text::extmark::{Extmark, ExtmarkId, ExtmarkKind, ExtmarkSet};
use crate::text::line_columns::display_column;
use crate::text::rope::RopeWrapper;
use crate::text::segment::{Highlight, StyledChunk, StyledSegment};
use crate::unicode::WidthMethod;
use layers::{CaptureGroupTable, CaptureThemeBinding, HighlightLayerState};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use cache::{MemRegistry, StyleLookupCache};

#[derive(Clone, Debug)]
pub(super) struct StyleRun {
    range: Range<usize>,
    style: Style,
}

/// Text buffer with styled segments and highlights.
///
/// `TextBuffer` uses a rope data structure internally for O(log n) insertions
/// and deletions, making it suitable for large documents. It also supports:
///
/// - Styled segments for syntax highlighting or markup
/// - Memory registry for efficient string deduplication
/// - Tab width configuration
/// - Unicode width calculation methods
///
/// For editing with cursor movement and undo/redo, wrap this in an
/// [`EditBuffer`](super::EditBuffer).
/// Failure changing a [`TextBuffer`]'s width calculation method (GH #83).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WidthMethodError {
    /// Buffer follows the renderer session width method.
    FollowsSessionWidth,
    /// `WidthMethod::NoZwj` cannot be switched from or to dynamically.
    NoZwjUnsupported,
}

impl std::fmt::Display for WidthMethodError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::FollowsSessionWidth => "buffer follows session width method",
            Self::NoZwjUnsupported => "NoZwj does not support dynamic width switching",
        })
    }
}

impl std::error::Error for WidthMethodError {}

#[derive(Clone, Debug, Default)]
pub struct TextBuffer {
    rope: RopeWrapper,
    segments: Vec<StyledSegment>,
    /// Syntax style ID of each entry in `segments`, at the same index.
    segment_style_ids: Vec<Option<u32>>,
    default_style: Style,
    tab_width: u8,
    mem_registry: MemRegistry,
    extmarks: ExtmarkSet,
    width_method: WidthMethod,
    /// Whether this buffer follows the active renderer session's width method.
    follow_session_width: bool,
    /// Show controls as caret or hex notation, as an editor does. Read-only
    /// text keeps them hidden at zero width.
    control_notation: bool,
    syntax_styles: Option<Arc<SyntaxStyleRegistry>>,
    capture_theme: Option<CaptureThemeBinding>,
    /// True when `set_capture_theme` was called more recently than `set_syntax_styles`.
    capture_theme_first: bool,
    highlight_layers: BTreeMap<HighlightLayerId, HighlightLayerState>,
    capture_groups: CaptureGroupTable,
    revision: u64,
    /// Monotonic revision bumped only on mutations that can affect line wrapping
    /// or measurement (text, tab width, width method, control notation).
    text_revision: u64,
    style_cache: RefCell<StyleLookupCache>,
}

impl TextBuffer {
    /// Create an empty text buffer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            rope: RopeWrapper::new(),
            segments: Vec::new(),
            segment_style_ids: Vec::new(),
            default_style: Style::NONE,
            tab_width: 4,
            mem_registry: MemRegistry::default(),
            extmarks: ExtmarkSet::default(),
            width_method: WidthMethod::default(),
            follow_session_width: false,
            control_notation: false,
            syntax_styles: None,
            capture_theme: None,
            capture_theme_first: false,
            highlight_layers: BTreeMap::new(),
            capture_groups: CaptureGroupTable::default(),
            revision: 0,
            text_revision: 0,
            style_cache: RefCell::new(StyleLookupCache::default()),
        }
    }

    /// Create a buffer with initial text.
    #[must_use]
    pub fn with_text(text: &str) -> Self {
        Self {
            rope: RopeWrapper::from_str(text),
            segments: Vec::new(),
            segment_style_ids: Vec::new(),
            default_style: Style::NONE,
            tab_width: 4,
            mem_registry: MemRegistry::default(),
            extmarks: ExtmarkSet::default(),
            width_method: WidthMethod::default(),
            follow_session_width: false,
            control_notation: false,
            syntax_styles: None,
            capture_theme: None,
            capture_theme_first: false,
            highlight_layers: BTreeMap::new(),
            capture_groups: CaptureGroupTable::default(),
            revision: 0,
            text_revision: 0,
            style_cache: RefCell::new(StyleLookupCache::default()),
        }
    }

    /// Set the default style for unstyled text.
    pub fn set_default_style(&mut self, style: Style) {
        self.default_style = style;
        self.bump_revision();
    }

    /// Get the default style.
    #[must_use]
    pub fn default_style(&self) -> Style {
        self.default_style
    }

    /// Set tab width, bumping revision when the value changes so layout caches
    /// invalidate.
    pub fn set_tab_width(&mut self, width: u8) {
        if self.tab_width != width {
            self.tab_width = width;
            self.bump_text_revision();
        }
    }

    /// Get tab width.
    #[must_use]
    pub fn tab_width(&self) -> u8 {
        self.tab_width
    }

    /// Set width calculation method for this buffer, bumping revision when
    /// changed so views re-measure existing text (GH #83).
    pub fn set_width_method(&mut self, method: WidthMethod) {
        if self.width_method != method {
            self.width_method = method;
            self.bump_text_revision();
        }
    }

    /// Set width calculation method with upstream `#2149` guards: rejects
    /// buffers that follow session width and rejects switching from or to
    /// [`WidthMethod::NoZwj`].
    ///
    /// # Errors
    ///
    /// Returns [`WidthMethodError::FollowsSessionWidth`] or
    /// [`WidthMethodError::NoZwjUnsupported`].
    pub fn try_set_width_method(&mut self, method: WidthMethod) -> Result<(), WidthMethodError> {
        if self.follow_session_width {
            return Err(WidthMethodError::FollowsSessionWidth);
        }
        if self.width_method == WidthMethod::NoZwj || method == WidthMethod::NoZwj {
            return Err(WidthMethodError::NoZwjUnsupported);
        }
        self.set_width_method(method);
        Ok(())
    }

    /// Set whether this buffer follows the active renderer session's width method.
    pub fn set_follow_session_width(&mut self, follow: bool) {
        self.follow_session_width = follow;
    }

    /// Whether this buffer follows the active renderer session's width method.
    #[must_use]
    pub const fn follows_session_width(&self) -> bool {
        self.follow_session_width
    }

    /// Get width calculation method.
    #[must_use]
    pub fn width_method(&self) -> WidthMethod {
        self.width_method
    }

    /// Show controls as caret or hex notation (`^A`, `^?`, `<85>`).
    pub(crate) fn set_control_notation(&mut self, enabled: bool) {
        if self.control_notation != enabled {
            self.control_notation = enabled;
            self.bump_text_revision();
        }
    }

    /// Whether controls show as caret or hex notation.
    #[must_use]
    pub(crate) fn control_notation(&self) -> bool {
        self.control_notation
    }

    /// Attach a syntax style registry for style-id and capture-layer highlights.
    pub fn set_syntax_styles(&mut self, registry: Arc<SyntaxStyleRegistry>) {
        self.syntax_styles = Some(registry);
        self.capture_theme_first = false;
        if !self.highlight_layers.is_empty() {
            self.bump_revision();
        }
    }

    /// Clear the syntax style registry.
    pub fn clear_syntax_styles(&mut self) {
        if self.syntax_styles.take().is_some() {
            if self.capture_theme.is_some() {
                self.capture_theme_first = true;
            }
            if !self.highlight_layers.is_empty() {
                self.bump_revision();
            }
        }
    }

    /// Set the text content, clearing all segments, highlight layers, and extmarks.
    ///
    /// Returns early without rebuilding the rope or bumping revision when the
    /// buffer already holds the exact same plain bytes with no segments, no
    /// highlight layers, and no extmarks (GH #67 / upstream PR #1942).
    pub fn set_text(&mut self, text: &str) {
        if self.segments.is_empty()
            && self.highlight_layers.is_empty()
            && self.extmarks.is_empty()
            && self.rope.equals_str(text)
        {
            return;
        }
        self.rope.replace(text);
        self.clear_segments();
        self.highlight_layers.clear();
        self.capture_groups.clear();
        self.extmarks.clear();
        self.clear_style_cache();
        self.bump_text_revision();
    }

    /// Append text to the buffer.
    pub fn append(&mut self, text: &str) {
        self.rope.append(text);
        self.bump_text_revision();
    }

    /// Set styled text content from chunks.
    pub fn set_styled_text(&mut self, chunks: &[StyledChunk<'_>]) {
        self.rope.clear();
        self.clear_segments();
        self.highlight_layers.clear();
        self.capture_groups.clear();
        self.extmarks.clear();
        self.clear_style_cache();
        self.bump_text_revision();

        let mut offset = 0;
        for chunk in chunks {
            let start = offset;
            self.rope.append(chunk.text);
            offset += chunk.text.len();

            if !chunk.style.is_empty() {
                self.push_segment(StyledSegment::new(start..offset, chunk.style), None);
            }
        }
    }

    /// Clear all content, segments, highlight layers, and extmarks.
    pub fn clear(&mut self) {
        self.rope.clear();
        self.clear_segments();
        self.highlight_layers.clear();
        self.capture_groups.clear();
        self.extmarks.clear();
        self.clear_style_cache();
        self.bump_text_revision();
    }

    fn clear_style_cache(&self) {
        let mut cache = self.style_cache.borrow_mut();
        cache.revision = 0;
        if cache.runs.capacity() > 4096 {
            cache.runs = Vec::new();
        } else {
            cache.runs.clear();
        }
    }

    /// Reset content, highlights, extmarks, and the external text memory registry.
    ///
    /// Unlike [`clear`](Self::clear), which keeps registered external text
    /// entries, `reset` also clears the memory registry (matching upstream
    /// `TextBuffer.reset`).
    pub fn reset(&mut self) {
        self.clear();
        self.mem_registry.clear();
    }

    /// Get the number of bytes.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Get the number of characters.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Get the number of lines.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Check if empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rope.is_empty()
    }

    /// Get a line by index.
    #[must_use]
    pub fn line(&self, idx: usize) -> Option<String> {
        self.rope.line(idx).map(|s| s.to_string())
    }

    /// Iterate over all lines as owned strings.
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.rope.lines().map(|line| line.to_string())
    }

    /// Get the underlying rope.
    #[must_use]
    pub fn rope(&self) -> &RopeWrapper {
        &self.rope
    }

    /// Get mutable access to the rope.
    pub fn rope_mut(&mut self) -> &mut RopeWrapper {
        self.bump_text_revision();
        &mut self.rope
    }

    /// Get the buffer revision (increments on content or style changes).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Monotonic revision bumped only when text or line-measurement settings change.
    #[must_use]
    pub(crate) fn text_revision(&self) -> u64 {
        self.text_revision
    }

    /// Add a highlight (styled segment) to a range.
    pub fn add_highlight(&mut self, range: Range<usize>, style: Style, priority: u8) {
        self.push_segment(
            StyledSegment::new(range, style).with_priority(priority),
            None,
        );
        self.bump_revision();
    }

    /// Add a highlight by char range.
    pub fn add_highlight_by_char_range(
        &mut self,
        char_start: usize,
        char_end: usize,
        style: Style,
        priority: u8,
        ref_id: Option<u16>,
    ) {
        let start = self.rope.char_to_byte(char_start);
        let end = self.rope.char_to_byte(char_end);
        let mut segment = StyledSegment::new(start..end, style).with_priority(priority);
        let id = ref_id.unwrap_or(0);
        segment = segment.with_ref(id);
        self.push_segment(segment, None);
        self.bump_revision();
    }

    /// Add a highlight by line/column range.
    pub fn add_highlight_line(
        &mut self,
        line: usize,
        col_start: usize,
        col_end: usize,
        style: Style,
        priority: u8,
        ref_id: Option<u16>,
    ) {
        self.push_line_highlight(line, col_start..col_end, style, priority, ref_id, None);
    }

    /// Add a highlight to one line and record its syntax style ID, if any.
    fn push_line_highlight(
        &mut self,
        line: usize,
        cols: Range<usize>,
        style: Style,
        priority: u8,
        ref_id: Option<u16>,
        style_id: Option<u32>,
    ) {
        let (col_start, col_end) = (cols.start, cols.end);
        let Some(line_slice) = self.rope.line(line) else {
            return;
        };
        let line_len = line_slice.len_chars();
        let safe_start = col_start.min(line_len);
        let safe_end = col_end.min(line_len);

        if safe_start >= safe_end {
            return;
        }

        let line_start = self.rope.line_to_char(line);
        let start = self.rope.char_to_byte(line_start + safe_start);
        let end = self.rope.char_to_byte(line_start + safe_end);
        let mut segment = StyledSegment::new(start..end, style)
            .with_priority(priority)
            .with_line(line);
        let id = ref_id.unwrap_or(0);
        segment = segment.with_ref(id);
        self.push_segment(segment, style_id);
        self.bump_revision();
    }

    /// Add a highlight using a syntax style ID.
    ///
    /// `col_start` and `col_end` are character columns. The buffer keeps
    /// `style_id`, and [`line_highlights`](Self::line_highlights) reports it.
    pub fn add_highlight_with_style_id(
        &mut self,
        line: usize,
        col_start: usize,
        col_end: usize,
        style_id: u32,
        priority: u8,
        ref_id: Option<u16>,
    ) {
        let Some(registry) = self.syntax_styles.as_ref() else {
            return;
        };
        let Some(style) = registry.style(style_id) else {
            return;
        };
        self.push_line_highlight(
            line,
            col_start..col_end,
            style,
            priority,
            ref_id,
            Some(style_id),
        );
    }

    /// Highlights that carry a syntax style ID on one source line.
    ///
    /// This is upstream `getLineHighlights`. Only highlights added through
    /// [`add_highlight_with_style_id`](Self::add_highlight_with_style_id)
    /// carry a style ID, so only those are reported, in the order they were
    /// added. `start` and `end` are display columns from the line start, as
    /// upstream reports them; a tab is as wide as drawing makes it. Both
    /// `priority` and `hl_ref` are set, and an absent reference ID reads `0`.
    /// A line past the end of the buffer has no highlights.
    ///
    /// The columns are clipped to the line when the highlight is added, and a
    /// highlight that is empty after clipping is not kept. Upstream keeps the
    /// columns as given: a highlight from 0 to 100 on `abc` reads back as 0 to
    /// 100 there and as 0 to 3 here. The writer lives in this module.
    #[must_use]
    pub fn line_highlights(&self, line: usize) -> Vec<Highlight> {
        let Some(text) = self.line(line) else {
            return Vec::new();
        };
        let text = text.trim_end_matches('\n').trim_end_matches('\r');
        let line_start = self.rope.char_to_byte(self.rope.line_to_char(line));
        let method = self.width_method;
        let tab_width = usize::from(self.tab_width.max(1));
        let notation = self.control_notation;
        let column = |byte: usize| {
            display_column(
                text,
                byte.saturating_sub(line_start),
                method,
                tab_width,
                notation,
            )
        };
        self.segments
            .iter()
            .zip(&self.segment_style_ids)
            .filter(|(segment, _)| segment.line == Some(line))
            .filter_map(|(segment, style_id)| {
                style_id.map(|style_id| Highlight {
                    start: column(segment.range.start),
                    end: column(segment.range.end),
                    style_id,
                    priority: Some(segment.priority),
                    hl_ref: Some(segment.ref_id.unwrap_or(0)),
                })
            })
            .collect()
    }

    /// Clear all highlights, including capture-named highlight layers.
    pub fn clear_highlights(&mut self) {
        self.retain_segments(|seg| seg.ref_id.is_none() && seg.line.is_none());
        self.highlight_layers.clear();
        self.capture_groups.clear();
        self.bump_revision();
    }

    /// Remove all highlights with a specific reference ID.
    pub fn remove_highlights_by_ref(&mut self, ref_id: u16) {
        self.retain_segments(|seg| seg.ref_id != Some(ref_id));
        self.bump_revision();
    }

    /// Clear highlights for a specific line.
    pub fn clear_line_highlights(&mut self, line: usize) {
        self.retain_segments(|seg| seg.line != Some(line));
        self.bump_revision();
    }

    /// Clear highlights for a specific line and reference ID.
    pub fn clear_line_highlights_by_ref(&mut self, line: usize, ref_id: u16) {
        self.retain_segments(|seg| !(seg.line == Some(line) && seg.ref_id == Some(ref_id)));
        self.bump_revision();
    }

    /// Clear highlights for a range of lines and a specific reference ID.
    ///
    /// Equivalent to calling [`clear_line_highlights_by_ref`](Self::clear_line_highlights_by_ref)
    /// for every line in `lines`, but does it in a single pass over the
    /// segment list instead of one pass per line.
    pub fn clear_line_highlights_by_ref_range(&mut self, lines: Range<usize>, ref_id: u16) {
        if lines.start >= lines.end {
            return;
        }
        self.retain_segments(|seg| {
            !(seg.ref_id == Some(ref_id) && seg.line.is_some_and(|l| lines.contains(&l)))
        });
        self.bump_revision();
    }

    /// Add a segment and its syntax style ID at the same index.
    fn push_segment(&mut self, segment: StyledSegment, style_id: Option<u32>) {
        self.segments.push(segment);
        self.segment_style_ids.push(style_id);
    }

    /// Remove every segment and style ID.
    fn clear_segments(&mut self) {
        self.segments.clear();
        self.segment_style_ids.clear();
    }

    /// Keep the segments `keep` accepts and the style ID at each kept index.
    ///
    /// `Vec::retain` visits each element once, in order, so the style IDs
    /// compact in the same pass without a second allocation.
    fn retain_segments(&mut self, mut keep: impl FnMut(&StyledSegment) -> bool) {
        let style_ids = &mut self.segment_style_ids;
        let mut read = 0usize;
        let mut write = 0usize;
        self.segments.retain(|segment| {
            let kept = keep(segment);
            if kept {
                if read != write {
                    let style_id = style_ids.get(read).copied().flatten();
                    if let Some(slot) = style_ids.get_mut(write) {
                        *slot = style_id;
                    }
                }
                write += 1;
            }
            read += 1;
            kept
        });
        style_ids.truncate(write);
        style_ids.resize(self.segments.len(), None);
    }

    /// Add a virtual text annotation anchored at a line/column position.
    pub fn add_extmark(
        &mut self,
        line: usize,
        col: usize,
        text: impl Into<String>,
        kind: ExtmarkKind,
        style: Style,
        priority: u8,
    ) -> ExtmarkId {
        let id = self.extmarks.add(line, col, text, kind, style, priority);
        self.bump_revision();
        id
    }

    /// Move an extmark to a new line/column position.
    pub fn move_extmark(&mut self, id: ExtmarkId, line: usize, col: usize) -> bool {
        let moved = self.extmarks.move_mark(id, line, col);
        if moved {
            self.bump_revision();
        }
        moved
    }

    /// Replace an extmark's virtual text.
    pub fn update_extmark_text(&mut self, id: ExtmarkId, text: impl Into<String>) -> bool {
        let updated = self.extmarks.update_text(id, text);
        if updated {
            self.bump_revision();
        }
        updated
    }

    /// Remove an extmark by ID.
    pub fn remove_extmark(&mut self, id: ExtmarkId) -> Option<Extmark> {
        let removed = self.extmarks.remove(id);
        if removed.is_some() {
            self.bump_revision();
        }
        removed
    }

    /// Set an extmark's span, the number of columns it covers on its line.
    ///
    /// A mark added through [`add_extmark`](Self::add_extmark) has span 0,
    /// which is a drawing anchor rather than a region. Hit testing
    /// deliberately never returns a zero-span mark, so a mark must be given a
    /// span here before [`extmark_set`](Self::extmark_set) can make it
    /// clickable through `EditorView::extmark_at_cell`.
    ///
    /// Returns whether the mark exists.
    pub fn set_extmark_span(&mut self, id: ExtmarkId, span: usize) -> bool {
        let updated = self.extmarks.set_span(id, span);
        if updated {
            self.bump_revision();
        }
        updated
    }

    /// Borrow the extmark set, for hit testing against a screen position.
    ///
    /// `EditorView::extmark_at_cell` takes the set rather than reaching into
    /// the buffer, so a consumer that keeps its marks elsewhere works the same
    /// way. This is the accessor for marks stored in the buffer itself.
    #[must_use]
    pub const fn extmark_set(&self) -> &ExtmarkSet {
        &self.extmarks
    }

    /// Clear all extmarks.
    pub fn clear_extmarks(&mut self) {
        if !self.extmarks.is_empty() {
            self.extmarks.clear();
            self.bump_revision();
        }
    }

    /// Iterate extmarks in insertion order.
    pub fn extmarks(&self) -> impl Iterator<Item = &Extmark> {
        self.extmarks.iter()
    }

    /// Iterate extmarks anchored to one logical line.
    pub fn extmarks_for_line(&self, line: usize) -> impl Iterator<Item = &Extmark> {
        self.extmarks.for_line(line)
    }

    /// Return the number of extmarks in the buffer.
    #[must_use]
    pub fn extmark_count(&self) -> usize {
        self.extmarks.len()
    }

    /// Register external text in the memory registry.
    pub fn register_text(&mut self, text: &str, owned: bool) -> u32 {
        self.mem_registry.register(text, owned)
    }

    /// Unregister external text by ID, reclaiming its slot for future registrations.
    /// Returns `true` if an entry was removed.
    pub fn unregister_text(&mut self, id: u32) -> bool {
        self.mem_registry.unregister(id)
    }

    /// Remove all entries from the external text memory registry.
    pub fn clear_registered_text(&mut self) {
        self.mem_registry.clear();
    }

    /// Replace external text by ID.
    pub fn replace_text_by_id(&mut self, id: u32, text: &str, owned: bool) {
        self.mem_registry.replace(id, text, owned);
    }

    /// Set buffer text from a registered memory ID.
    pub fn set_text_from_mem_id(&mut self, id: u32) {
        if let Some(text) = self.mem_registry.get(id).map(str::to_owned) {
            self.set_text(&text);
        }
    }

    /// Get segments overlapping a byte range.
    pub fn segments_in_range(&self, range: Range<usize>) -> impl Iterator<Item = &StyledSegment> {
        self.segments
            .iter()
            .filter(move |seg| seg.range.start < range.end && range.start < seg.range.end)
    }

    /// Get the style at a byte position.
    #[must_use]
    pub fn style_at(&self, pos: usize) -> Style {
        if self.segments.is_empty() && self.highlight_layers.is_empty() {
            return self.default_style;
        }

        self.refresh_style_cache();
        let cache = self.style_cache.borrow();
        if let Ok(idx) = cache.runs.binary_search_by(|run| {
            if pos < run.range.start {
                std::cmp::Ordering::Greater
            } else if pos >= run.range.end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        }) {
            cache.runs[idx].style
        } else {
            self.default_style
        }
    }

    /// Get the style at `pos` together with the exclusive byte offset where
    /// that style run ends (`usize::MAX` when no later run exists).
    ///
    /// Callers rendering a line left-to-right can reuse the returned style for
    /// all subsequent offsets below the returned end byte without re-entering
    /// the binary search.
    #[must_use]
    pub(crate) fn style_run_at(&self, pos: usize) -> (Style, usize) {
        if self.segments.is_empty() && self.highlight_layers.is_empty() {
            return (self.default_style, usize::MAX);
        }

        self.refresh_style_cache();
        let cache = self.style_cache.borrow();
        match cache.runs.binary_search_by(|run| {
            if pos < run.range.start {
                std::cmp::Ordering::Greater
            } else if pos >= run.range.end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        }) {
            Ok(idx) => {
                let run = &cache.runs[idx];
                (run.style, run.range.end)
            }
            Err(next_idx) => {
                let next_start = cache
                    .runs
                    .get(next_idx)
                    .map_or(usize::MAX, |run| run.range.start);
                (self.default_style, next_start)
            }
        }
    }

    /// Convert to plain string.
    #[must_use]
    pub fn to_string(&self) -> String {
        self.rope.to_string()
    }
}

mod cache;

#[cfg(test)]
mod tests;

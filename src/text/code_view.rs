//! Read-only code viewer: numbered gutter, diff marks, diagnostics.
//!
//! Port of the upstream `CodeRenderable` + `LineNumberRenderable` pair from
//! `anomalyco/opentui`, reduced to this crate's renderer-first shape: a plain
//! struct holding content and viewport state, with one [`CodeView::render`]
//! method that draws into an [`OptimizedBuffer`]. There is no widget tree and
//! no event loop — callers own input handling and call `render` per frame.
//!
//! The view composes existing crate pieces:
//!
//! - content lines drawn plain, or styled through a [`Tokenizer`] + [`Theme`]
//!   from the highlight module,
//! - a line-number gutter that auto-sizes to the largest displayed number
//!   (mirroring the upstream gutter width rule `max(min_width, digits + 2)`),
//! - per-line diff marks ([`DiffMark`]) and diagnostics ([`Diagnostic`]) that
//!   claim one sign column each only while any are present,
//! - viewport scrolling via [`ScrollView`], so every offset mutation clamps.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::buffer::{Align, ClipRect};
use crate::highlight::{LineState, Theme, Token, Tokenizer, TokenizerRegistry};
use crate::renderer::Rect;
use crate::style::{Style, TextAttributes};
use crate::surface::ScrollView;
use crate::text::{TextChunk, WrapIndent, WrapMode};
use crate::{OptimizedBuffer, Rgba};

#[path = "code_view_chunks.rs"]
mod chunks;
pub use chunks::split_chunk_lines;

#[path = "code_view_layout.rs"]
mod layout;
#[path = "code_view_wrap.rs"]
mod wrap;

/// How a line changed relative to some baseline (a diff).
///
/// Rendered as a one-column glyph at the right edge of the gutter, plus a
/// background tint across the whole line: the gutter keeps the full tint and
/// the content area gets a darkened version, mirroring the upstream
/// `LineNumberRenderable` line-color split.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMark {
    /// Line was added (`+`, green).
    Added,
    /// Line was removed (`-`, red).
    Removed,
    /// Line was modified (`~`, amber).
    Modified,
}

#[path = "code_view_diff_mark.rs"]
mod diff_mark;

/// Diagnostic severity, ordered most severe first so `min` picks the glyph
/// shown when several diagnostics share a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// A definite problem (`x`, red).
    Error,
    /// A probable problem (`!`, amber).
    Warning,
    /// A suggestion (`*`, blue).
    Hint,
}

#[path = "code_view_severity.rs"]
mod severity;

/// A diagnostic attached to one line of the viewed code.
///
/// `cols` is a half-open range of *display columns* within the line; the view
/// underlines those cells in the severity color. An empty range draws only the
/// gutter glyph. The message is not drawn by [`CodeView::render`] — callers
/// surface it in their own panel (see the `66_code_view` example).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Zero-based content line the diagnostic points at.
    pub line: usize,
    /// Display-column range to underline within the line.
    pub cols: Range<usize>,
    /// How severe the diagnostic is.
    pub severity: Severity,
    /// Human-readable description, surfaced by the caller.
    pub message: String,
}

/// A scrollable code viewer that draws into an [`OptimizedBuffer`].
///
/// See the module docs for the design shape. Typical use:
///
#[derive(Clone, Debug)]
pub struct CodeView {
    lines: Vec<String>,
    /// Per-line tokens; empty until [`CodeView::highlight`] runs.
    tokens: Vec<Vec<Token>>,
    theme: Theme,
    marks: BTreeMap<usize, DiffMark>,
    diagnostics: Vec<Diagnostic>,
    scroll: ScrollView,
    first_line_number: usize,
    min_gutter_width: u32,
    /// Columns before the line numbers. Upstream default: 1.
    gutter_padding_left: u32,
    /// Columns between the line numbers and the diff-mark column. Upstream
    /// default: 1.
    gutter_padding_right: u32,
    /// Reserve room for at least this many line-number digits.
    min_line_number_digits: u32,
    /// Keep the diff-mark column even while no line has a mark.
    reserve_mark_column: bool,
    show_line_numbers: bool,
    /// Per-line overrides of the displayed number. `Some(n)` shows `n` instead
    /// of the sequential number; `None` hides the number for that row. Used by
    /// a diff view, where a row's number comes from the old or the new file
    /// and a padding row has no number at all.
    line_numbers: BTreeMap<usize, Option<usize>>,
    current_line: Option<usize>,
    /// How lines wrap for the row layout; see [`CodeView::set_wrap_mode`].
    wrap_mode: WrapMode,
    /// Hanging indentation mode for soft-wrapped continuation lines.
    wrap_indent: WrapIndent,
    /// Explicit tab stop width override, or `None` for legacy unwrapped 2-col /
    /// wrapped 4-col defaults (upstream issue #2077).
    tab_width: Option<u8>,
    /// First-line indent in cells; negative applies a hanging indent to
    /// soft-wrap continuation rows (upstream issue #2077).
    first_line_indent: i32,
    /// Bumped whenever `lines` changes; part of the wrap cache key.
    content_generation: u64,
    /// The last wrap layout and the inputs it was built from.
    wrap_cache: wrap::WrapCache,
    /// Caller colours and attributes drawn over the theme defaults; see
    /// [`CodeView::set_base_overrides`].
    base_overrides: BaseOverrides,
    /// Lines drawn in place of the view's lines while a code renderable
    /// drops concealed lines; see `set_rendered_lines`.
    rendered: wrap::RenderedLines,
    /// The tab indicator and truncation of unwrapped rows; see
    /// `set_row_layout`.
    row_layout: layout::RowLayout,
    /// Horizontal alignment applied to each unwrapped row inside the code area.
    text_align: Align,
    width_method: crate::unicode::WidthMethod,
}

/// A caller's default foreground, code-area background and attributes.
#[derive(Clone, Copy, Debug, Default)]
struct BaseOverrides {
    fg: Option<Rgba>,
    bg: Option<Rgba>,
    attributes: TextAttributes,
}

impl CodeView {
    /// Create a viewer over `content` displayed inside `viewport`.
    ///
    /// Lines are split on `\n`; the content is plain until
    /// [`CodeView::highlight`] attaches token styles. Numbering starts at 1.
    #[must_use]
    pub fn new(content: &str, viewport: Rect) -> Self {
        let lines: Vec<String> = content.lines().map(str::to_owned).collect();
        let content_height = u32::try_from(lines.len()).unwrap_or(u32::MAX);
        Self {
            lines,
            tokens: Vec::new(),
            theme: Theme::default(),
            marks: BTreeMap::new(),
            diagnostics: Vec::new(),
            scroll: ScrollView::new(viewport, content_height),
            first_line_number: 1,
            min_gutter_width: 3,
            gutter_padding_left: 1,
            gutter_padding_right: 1,
            min_line_number_digits: 0,
            reserve_mark_column: false,
            show_line_numbers: true,
            line_numbers: BTreeMap::new(),
            current_line: None,
            wrap_mode: WrapMode::None,
            wrap_indent: WrapIndent::None,
            tab_width: None,
            first_line_indent: 0,
            content_generation: 0,
            wrap_cache: wrap::WrapCache::default(),
            base_overrides: BaseOverrides::default(),
            rendered: wrap::RenderedLines::default(),
            row_layout: layout::RowLayout::default(),
            text_align: Align::Start,
            width_method: crate::unicode::WidthMethod::default(),
        }
    }

    /// Set the code-area background color. `None` (the default) leaves the code
    /// area transparent so underlying buffer cells show through, matching
    /// upstream `TextBufferRenderable`. Pass `Some(view.theme().background())`
    /// to fill the code area with the active theme's background color.
    pub fn set_background(&mut self, bg: Option<Rgba>) {
        self.base_overrides.bg = bg;
    }

    /// Explicit code-area background color, or `None` when transparent.
    #[must_use]
    pub const fn background(&self) -> Option<Rgba> {
        self.base_overrides.bg
    }

    /// Set horizontal alignment applied to each unwrapped row inside the code
    /// area (default [`Align::Start`]).
    pub fn set_text_align(&mut self, text_align: Align) {
        self.text_align = text_align;
    }

    /// Horizontal alignment applied to each unwrapped row inside the code area.
    #[must_use]
    pub const fn text_align(&self) -> Align {
        self.text_align
    }

    /// Leading cell padding applied to an unwrapped `text` row inside a code
    /// area of `content_w` columns under the current [`text_align`](Self::text_align).
    pub(crate) fn align_padding_for_text(&self, text: &str, content_w: u32) -> u32 {
        let indent = self.unwrapped_first_line_indent();
        if self.text_align == Align::Start {
            return indent;
        }
        indent.saturating_add(align_padding(
            self.text_align,
            self.unwrapped_column_after(0, text),
            content_w.saturating_sub(indent),
        ))
    }

    /// Draw `fg` for text without a foreground of its own and `bg` for the
    /// code area (or leave the code area transparent when `bg` is `None`), and
    /// add `attributes` to the base style. `None` foreground and empty
    /// attributes keep the theme's. The gutter keeps its theme colours, and a
    /// later [`CodeView::set_theme`] keeps these.
    pub(crate) fn set_base_overrides(
        &mut self,
        fg: Option<Rgba>,
        bg: Option<Rgba>,
        attributes: TextAttributes,
    ) {
        self.base_overrides = BaseOverrides { fg, bg, attributes };
    }

    /// Replace the viewed content. Clears token styles (the old highlight no
    /// longer matches) and re-clamps the scroll offset to the new line count,
    /// mirroring the upstream `content` setter which marks highlights dirty.
    pub fn set_content(&mut self, content: &str) {
        self.lines = content.lines().map(str::to_owned).collect();
        self.tokens.clear();
        // The overrides addressed rows of the old content; keeping them would
        // number the new content from a document that is no longer here.
        self.line_numbers.clear();
        self.content_generation = self.content_generation.wrapping_add(1);
        self.sync_wrap_layout();
    }

    /// Number of content lines.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// One content line, or `None` past the end.
    #[must_use]
    pub fn line(&self, idx: usize) -> Option<&str> {
        self.lines.get(idx).map(String::as_str)
    }

    /// Tokenize every line with `tokenizer`, carrying multi-line state (block
    /// comments, raw strings) across lines. Until this runs, lines draw in the
    /// theme's plain foreground — the upstream "no filetype" fallback.
    pub fn highlight(&mut self, tokenizer: &dyn Tokenizer) {
        let mut state = LineState::default();
        self.tokens = self
            .lines
            .iter()
            .map(|line| {
                let (tokens, next) = tokenizer.tokenize_line(line, state);
                state = next;
                tokens
            })
            .collect();
    }

    /// Tokenize every line with the tokenizer named by a fenced-code info
    /// string, e.g. the `rs,ignore` of ` ```rs,ignore `. The string is
    /// normalized by [`normalize_fence_info`] first, so aliases and trailing
    /// attributes still find their language.
    ///
    /// Returns whether a tokenizer matched. On `false` nothing is tokenized
    /// and the content keeps the plain fallback, which is what an unknown
    /// fence language should look like.
    ///
    /// [`normalize_fence_info`]: crate::highlight::normalize_fence_info
    pub fn highlight_fence(&mut self, registry: &TokenizerRegistry, info: &str) -> bool {
        let Some(tokenizer) = registry.for_fence_info_shared(info) else {
            return false;
        };
        self.highlight(tokenizer.as_ref());
        true
    }

    /// Tokenize every line using [`TokenizerRegistry::for_fence_info_or_auto_shared`],
    /// falling back to the universal lexical tokenizer for unrecognized code
    /// tags while keeping plain-text tags unhighlighted.
    pub fn highlight_fence_or_auto(&mut self, registry: &TokenizerRegistry, info: &str) -> bool {
        let Some(tokenizer) = registry.for_fence_info_or_auto_shared(info) else {
            return false;
        };
        self.highlight(tokenizer.as_ref());
        true
    }

    /// Replace the color theme. Existing tokens keep their kinds; only the
    /// styles they map to change.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// The active color theme.
    #[must_use]
    pub const fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Per-line tokens, empty until a highlight pass runs.
    pub(crate) fn line_tokens(&self) -> &[Vec<Token>] {
        &self.tokens
    }

    /// Show `number` for `line` instead of its sequential number, or hide the
    /// number entirely with `None`.
    ///
    /// A diff needs both: a row's number comes from the old file or the new
    /// one depending on which side it belongs to, and a padding row inserted
    /// to keep two sides aligned belongs to neither.
    pub fn set_line_number(&mut self, line: usize, number: Option<usize>) {
        self.line_numbers.insert(line, number);
        self.sync_wrap_layout();
    }

    /// Drop every per-line number override, returning the gutter to
    /// sequential numbering.
    pub fn clear_line_numbers(&mut self) {
        self.line_numbers.clear();
        self.sync_wrap_layout();
    }

    /// The number shown for `line`, or `None` when the row shows none.
    #[must_use]
    pub fn displayed_line_number(&self, line: usize) -> Option<usize> {
        self.line_numbers
            .get(&line)
            .copied()
            .unwrap_or_else(|| Some(self.first_line_number.saturating_add(line)))
    }

    /// Set the number displayed for the first line (default 1), so an excerpt
    /// can keep its position in the original file.
    pub fn set_first_line_number(&mut self, first: usize) {
        self.first_line_number = first;
        self.sync_wrap_layout();
    }

    /// The number displayed for the first line.
    #[must_use]
    pub const fn first_line_number(&self) -> usize {
        self.first_line_number
    }

    /// Show or hide the line-number column. Sign columns for marks and
    /// diagnostics stay visible either way.
    pub fn set_show_line_numbers(&mut self, show: bool) {
        self.show_line_numbers = show;
        self.sync_wrap_layout();
    }

    /// Whether the line-number column is shown.
    #[must_use]
    pub const fn show_line_numbers(&self) -> bool {
        self.show_line_numbers
    }

    /// Set the minimum width of the number region of the gutter (default 3).
    pub fn set_min_gutter_width(&mut self, width: u32) {
        self.min_gutter_width = width;
        self.sync_wrap_layout();
    }

    /// Set the columns before and after the line numbers (default 1 each).
    ///
    /// The right padding sits between the numbers and the diff-mark column,
    /// because the mark keeps the last gutter column. Mirrors upstream
    /// `GutterLayout.paddingLeft` and `paddingRight`.
    pub fn set_gutter_padding(&mut self, left: u32, right: u32) {
        self.gutter_padding_left = left;
        self.gutter_padding_right = right;
        self.sync_wrap_layout();
    }

    /// Reserve room for at least `digits` line-number digits (default 0).
    /// Mirrors upstream `GutterLayout.minDigits`.
    pub fn set_min_line_number_digits(&mut self, digits: u32) {
        self.min_line_number_digits = digits;
        self.sync_wrap_layout();
    }

    /// Keep the diff-mark column while no line has a mark (default false).
    /// Mirrors upstream `GutterLayout.minAfterWidth`.
    pub fn set_reserve_mark_column(&mut self, reserve: bool) {
        self.reserve_mark_column = reserve;
        self.sync_wrap_layout();
    }

    /// Highlight `line` as the current line (background tint plus active
    /// line-number color), or clear with `None`.
    pub fn set_current_line(&mut self, line: Option<usize>) {
        self.current_line = line;
    }

    /// The current line, if one is set.
    #[must_use]
    pub const fn current_line(&self) -> Option<usize> {
        self.current_line
    }

    /// Attach a diff mark to a line, replacing any previous mark there.
    pub fn set_mark(&mut self, line: usize, mark: DiffMark) {
        self.marks.insert(line, mark);
        self.sync_wrap_layout();
    }

    /// Remove the diff mark on `line`, if any.
    pub fn clear_mark(&mut self, line: usize) {
        self.marks.remove(&line);
        self.sync_wrap_layout();
    }

    /// Remove every diff mark.
    pub fn clear_marks(&mut self) {
        self.marks.clear();
        self.sync_wrap_layout();
    }

    /// Replace gutter layout settings, per-line number overrides, and diff
    /// marks in one batch, synchronizing the wrap layout a single time instead
    /// of once per row.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_gutter_and_annotations(
        &mut self,
        min_gutter_width: u32,
        padding_left: u32,
        padding_right: u32,
        min_digits: u32,
        reserve_mark_column: bool,
        line_numbers: impl IntoIterator<Item = (usize, Option<usize>)>,
        marks: impl IntoIterator<Item = (usize, DiffMark)>,
    ) {
        self.min_gutter_width = min_gutter_width;
        self.gutter_padding_left = padding_left;
        self.gutter_padding_right = padding_right;
        self.min_line_number_digits = min_digits;
        self.reserve_mark_column = reserve_mark_column;
        self.line_numbers.clear();
        self.line_numbers.extend(line_numbers);
        self.marks.clear();
        self.marks.extend(marks);
        self.sync_wrap_layout();
    }

    /// The diff mark on `line`, if any.
    #[must_use]
    pub fn mark(&self, line: usize) -> Option<DiffMark> {
        self.marks.get(&line).copied()
    }

    /// Add a diagnostic. Several diagnostics may share a line; the gutter
    /// shows the most severe one, and every in-range underline is drawn.
    pub fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
        self.sync_wrap_layout();
    }

    /// All diagnostics, in insertion order.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Diagnostics attached to one line.
    pub fn diagnostics_for_line(&self, line: usize) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics.iter().filter(move |d| d.line == line)
    }

    /// Remove every diagnostic.
    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
        self.sync_wrap_layout();
    }

    /// Total gutter width in columns: one sign column per side while any
    /// diagnostics (left) or diff marks (right) exist, plus the number region
    /// `max(min_gutter_width, digits + 2)` when numbers are shown. The `+ 2`
    /// is one column of padding on each side of the right-aligned number,
    /// matching the upstream gutter measure function. The paddings and a
    /// minimum digit count can be changed with
    /// [`CodeView::set_gutter_padding`] and
    /// [`CodeView::set_min_line_number_digits`].
    #[must_use]
    pub fn gutter_width(&self) -> u32 {
        let signs = self.sign_column_widths();
        let signs_total = signs.0 + signs.1;
        if !self.show_line_numbers {
            return signs_total;
        }
        // Only count sequential line numbers for lines without explicit overrides;
        // otherwise padding rows with `line_number = None` in an aligned diff
        // inflate the gutter width past the highest displayed line number.
        let sequential_last = if self.line_numbers.len() >= self.lines.len()
            && (0..self.lines.len()).all(|idx| self.line_numbers.contains_key(&idx))
        {
            0
        } else {
            self.first_line_number
                .saturating_add(self.lines.len().saturating_sub(1))
        };
        // An override can be wider than any sequential number — a diff shows
        // the original file's numbering — so the widest shown number wins.
        let last_number = self
            .line_numbers
            .values()
            .filter_map(|number| *number)
            .fold(sequential_last, usize::max);
        let digits = digit_count(last_number).max(self.min_line_number_digits);
        let base = self.min_gutter_width.max(
            digits
                .saturating_add(self.gutter_padding_left)
                .saturating_add(self.gutter_padding_right),
        );
        base + signs_total
    }

    /// `(before, after)` sign column widths: diagnostics claim the left
    /// column, diff marks the right, each only while any exist. The mark
    /// column also stays while it is reserved.
    fn sign_column_widths(&self) -> (u32, u32) {
        (
            u32::from(!self.diagnostics.is_empty()),
            u32::from(self.reserve_mark_column || !self.marks.is_empty()),
        )
    }

    // --- scrolling (delegated to the composed ScrollView) ---

    /// Scroll by a signed row delta, saturating at both ends. A row is a
    /// line, or a wrapped row while [`CodeView::wrap_mode`] is not
    /// [`WrapMode::None`].
    pub fn scroll_by(&mut self, delta: i64) {
        self.scroll.scroll_by(delta);
    }

    /// Set the scroll offset, clamped to the content.
    pub fn set_scroll_offset(&mut self, offset: u32) {
        self.scroll.set_offset(offset);
    }

    /// Current scroll offset: the index of the first visible line, or of the
    /// first visible wrapped row while [`CodeView::wrap_mode`] is not
    /// [`WrapMode::None`].
    #[must_use]
    pub const fn scroll_offset(&self) -> u32 {
        self.scroll.scroll_offset()
    }

    /// Largest valid scroll offset.
    #[must_use]
    pub const fn max_scroll_offset(&self) -> u32 {
        self.scroll.max_offset()
    }

    /// Half-open range of rows currently visible. Without wrapping a row is
    /// a content line; while [`CodeView::wrap_mode`] is not
    /// [`WrapMode::None`], it is a wrapped row of the layout, as upstream's
    /// `scrollY` counts visual rows.
    #[must_use]
    pub fn visible_range(&self) -> (u32, u32) {
        self.scroll.visible_range()
    }

    /// Replace the viewport rectangle (e.g. on resize) and re-clamp scroll.
    pub fn set_viewport(&mut self, viewport: Rect) {
        self.scroll.set_viewport(viewport);
        self.sync_wrap_layout();
    }

    /// The viewport rectangle the view renders into.
    #[must_use]
    pub const fn viewport(&self) -> Rect {
        self.scroll.viewport()
    }

    /// Draw the visible lines and gutter into `buffer`, clipped to the
    /// viewport. With [`WrapMode::None`] (the default), content longer than
    /// the viewport width is truncated by a scissor; with another mode, each
    /// wrapped row of a line is drawn on its own row (see
    /// [`CodeView::set_wrap_mode`]).
    pub fn render(&self, buffer: &mut OptimizedBuffer) {
        self.render_rows(buffer, None, None);
    }

    /// Draw the gutter and the visible rows; `styled` lines, when given,
    /// replace the token-styled text. `sources`, when given, holds the source
    /// line of each styled line: rendered line `r` is drawn with the gutter,
    /// marks and tint of source line `sources[r]`, and rows past the last
    /// rendered line stay empty. Wrapped drawing ignores it.
    fn render_rows(
        &self,
        buffer: &mut OptimizedBuffer,
        styled: Option<&[Vec<TextChunk>]>,
        sources: Option<&[usize]>,
    ) {
        let vp = self.scroll.viewport();
        if vp.width == 0 || vp.height == 0 {
            return;
        }
        let gutter_w = self.gutter_width().min(vp.width);
        let content_x = vp.x + gutter_w;
        let content_w = vp.width - gutter_w;

        // The gutter background spans the full viewport height, so short
        // content still reads as a gutter next to an empty body.
        buffer.fill_rect(vp.x, vp.y, gutter_w, vp.height, self.theme.gutter());
        // The code area defaults to transparent (matching upstream
        // TextBufferRenderable) so underlying buffer colors and line tints
        // show through unless a caller opts into an explicit background color.
        if content_w > 0 {
            buffer.fill_rect(
                content_x,
                vp.y,
                content_w,
                vp.height,
                self.base_overrides.bg.unwrap_or(Rgba::TRANSPARENT),
            );
        }

        if self.wrap_mode != WrapMode::None && content_w > 0 {
            self.render_wrapped_rows(buffer, (gutter_w, content_x, content_w), styled);
            return;
        }

        let (start, end) = self.scroll.visible_range();
        for row in start..end {
            let rendered = usize::try_from(row).unwrap_or(usize::MAX);
            let idx = match sources {
                Some(map) => match map.get(rendered) {
                    Some(&source) => source,
                    None => break,
                },
                None => rendered,
            };
            let y = vp.y + (row - start);
            let text = styled.map(|lines| (lines, rendered));
            self.render_row(buffer, idx, y, (gutter_w, content_x, content_w), text);
        }
    }

    /// Draw one visible line: row backgrounds, gutter signs and number, then
    /// the (possibly styled) text and any diagnostic underlines.
    fn render_row(
        &self,
        buffer: &mut OptimizedBuffer,
        idx: usize,
        y: u32,
        (gutter_w, content_x, content_w): (u32, u32, u32),
        styled: Option<(&[Vec<TextChunk>], usize)>,
    ) {
        let vp = self.scroll.viewport();
        let mark = self.mark(idx);
        let is_current = self.current_line == Some(idx);

        // Backgrounds. A diff tint wins over the current-line tint; the gutter
        // keeps the full tint while the content side is darkened (upstream
        // line-color split).
        if let Some(mark) = mark {
            buffer.fill_rect(vp.x, y, gutter_w, 1, mark.line_bg());
            if content_w > 0 {
                buffer.fill_rect(content_x, y, content_w, 1, darken(mark.line_bg()));
            }
        } else if is_current && content_w > 0 {
            buffer.fill_rect(content_x, y, content_w, 1, self.theme.selection());
        }

        self.render_gutter_row(buffer, idx, y, gutter_w, mark, is_current);

        if content_w == 0 {
            return;
        }

        // Clip the text to the content area so long lines cannot spill into
        // neighboring screen regions.
        buffer.push_scissor(ClipRect::new(
            i32::try_from(content_x).unwrap_or(i32::MAX),
            i32::try_from(y).unwrap_or(i32::MAX),
            content_w,
            1,
        ));
        let align_pad = self.row_align_padding(idx, content_w, styled);
        let draw_x = content_x.saturating_add(align_pad);
        let end = match styled {
            Some((lines, rendered)) => {
                self.render_chunk_line(buffer, lines.get(rendered), draw_x, y)
            }
            None => self.render_line_text(buffer, idx, draw_x, y),
        };
        self.draw_truncation(
            buffer,
            (content_x, content_w),
            y,
            end.saturating_sub(content_x),
        );
        buffer.pop_scissor();

        let scroll = self.scroll_x();
        let (diag_area, diag_scroll) = if align_pad >= scroll {
            let shift = align_pad - scroll;
            (
                (
                    content_x.saturating_add(shift),
                    content_w.saturating_sub(shift),
                ),
                0,
            )
        } else {
            ((content_x, content_w), scroll - align_pad)
        };
        for diagnostic in self.diagnostics_for_line(idx) {
            apply_underline(buffer, diag_area, y, diagnostic, diag_scroll);
        }
    }

    /// Leading cell padding for one unwrapped row under [`Self::text_align`].
    fn row_align_padding(
        &self,
        idx: usize,
        content_w: u32,
        styled: Option<(&[Vec<TextChunk>], usize)>,
    ) -> u32 {
        let Some((lines, rendered)) = styled else {
            return self
                .align_padding_for_text(self.lines.get(idx).map_or("", String::as_str), content_w);
        };
        let indent = self.unwrapped_first_line_indent();
        if self.text_align == Align::Start {
            return indent;
        }
        let line_width = lines.get(rendered).map_or(0, |chunks| {
            chunks.iter().fold(0, |col, chunk| {
                self.unwrapped_column_after(col, &chunk.text)
            })
        });
        indent.saturating_add(align_padding(
            self.text_align,
            line_width,
            content_w.saturating_sub(indent),
        ))
    }

    /// Draw the gutter cells for one row: severity glyph, right-aligned line
    /// number, diff glyph.
    fn render_gutter_row(
        &self,
        buffer: &mut OptimizedBuffer,
        idx: usize,
        y: u32,
        gutter_w: u32,
        mark: Option<DiffMark>,
        is_current: bool,
    ) {
        let vp = self.scroll.viewport();
        let (before_w, after_w) = self.sign_column_widths();

        if before_w > 0 {
            // Most severe diagnostic wins the single glyph cell.
            if let Some(severity) = self.diagnostics_for_line(idx).map(|d| d.severity).min() {
                buffer.draw_text(
                    vp.x,
                    y,
                    severity.glyph().encode_utf8(&mut [0u8; 4]),
                    Style::fg(severity.color()),
                );
            }
        }

        if self.show_line_numbers
            && let Some(number) = self.displayed_line_number(idx)
        {
            let number = number.to_string();
            let number_len = u32::try_from(number.len()).unwrap_or(u32::MAX);
            // Right-aligned, ending the right padding before the after-sign.
            // `gutter_w` is clamped to the viewport but the sign columns are
            // not, so a one- or two-column viewport with a diff mark has no
            // room for a number at all: skip it deliberately rather than
            // underflow.
            let right_edge =
                (vp.x + gutter_w).checked_sub(after_w.saturating_add(self.gutter_padding_right));
            if let Some(number_x) = right_edge.and_then(|edge| edge.checked_sub(number_len)) {
                if number_x >= vp.x + before_w && number_x + number_len <= vp.x + gutter_w {
                    let fg = if is_current {
                        self.theme.line_number_active()
                    } else {
                        self.theme.line_number()
                    };
                    buffer.draw_text(number_x, y, &number, Style::fg(fg));
                }
            }
        }

        if after_w > 0
            && let Some(mark) = mark
            && let Some(mark_x) = (vp.x + gutter_w).checked_sub(1)
        {
            buffer.draw_text(
                mark_x,
                y,
                mark.glyph().encode_utf8(&mut [0u8; 4]),
                Style::fg(mark.color()),
            );
        }
    }

    /// The style every code cell starts from: the theme's default style, with
    /// the theme foreground filled in when the theme left it unset.
    ///
    /// The background is not carried here — [`CodeView::render`] paints it as
    /// a rect so the current-line and diff tints still show through the cells
    /// that hold glyphs.
    fn base_style(&self) -> Style {
        let mut style = self.theme.default_style();
        if style.fg.is_none() {
            style.fg = Some(self.theme.foreground());
        }
        if let Some(fg) = self.base_overrides.fg {
            style.fg = Some(fg);
        }
        style.attributes = style.attributes.merge(self.base_overrides.attributes);
        style
    }

    /// Plain style for an unhighlighted view (no tokenizer ran on this view),
    /// or [`Self::base_style`] when tokens are present (upstream PR #2180).
    pub(super) fn plain_or_base_style(&self) -> Style {
        if self.tokens.is_empty()
            && let Some(fg) = self.base_overrides.fg
        {
            Style::fg(fg).with_attributes(self.base_overrides.attributes)
        } else {
            self.base_style()
        }
    }

    /// Draw one line of text, splitting it into token-styled segments when
    /// highlighting is attached and falling back to the plain theme foreground
    /// otherwise. Token byte ranges are validated the same way
    /// `HighlightedBuffer` validates them: malformed ranges are skipped rather
    /// than trusted.
    ///
    /// Returns the column after the last drawn cell.
    fn render_line_text(&self, buffer: &mut OptimizedBuffer, idx: usize, x: u32, y: u32) -> u32 {
        let Some(line) = self.lines.get(idx) else {
            return x;
        };
        let tokens = self.tokens.get(idx).map_or(&[][..], Vec::as_slice);
        if tokens.is_empty() {
            let plain_style = self.plain_or_base_style();
            return x.saturating_add(self.draw_code_text(buffer, (x, x), y, line, plain_style));
        }
        let default_style = self.base_style();

        let mut col = x;
        let mut cursor = 0usize;
        for token in tokens {
            if token.start > token.end || token.end > line.len() || token.start < cursor {
                continue;
            }
            if let Some(gap) = line.get(cursor..token.start) {
                if !gap.is_empty() {
                    let width = self.draw_code_text(buffer, (x, col), y, gap, default_style);
                    col = col.saturating_add(width);
                }
            } else {
                // Token start is not a char boundary: distrust the rest.
                break;
            }
            let Some(text) = line.get(token.start..token.end) else {
                break;
            };
            let style = default_style.merge(*self.theme.style_for(token.kind));
            let width = self.draw_code_text(buffer, (x, col), y, text, style);
            col = col.saturating_add(width);
            cursor = token.end;
        }
        if let Some(rest) = line.get(cursor..)
            && !rest.is_empty()
        {
            let width = self.draw_code_text(buffer, (x, col), y, rest, default_style);
            col = col.saturating_add(width);
        }
        col
    }
}

/// Advance a drawing column by the display width of `text`, saturating.
#[path = "code_view_helpers.rs"]
mod helpers;
use helpers::{apply_underline, darken, digit_count};

/// Leading cells for `line_width` inside `content_w` under `text_align`.
const fn align_padding(text_align: Align, line_width: u32, content_w: u32) -> u32 {
    let spare = content_w.saturating_sub(line_width);
    match text_align {
        Align::Start => 0,
        Align::Center => spare / 2,
        Align::End => spare,
    }
}

#[cfg(test)]
#[path = "code_view_tests.rs"]
mod tests;

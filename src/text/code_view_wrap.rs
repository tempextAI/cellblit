//! Wrap layout for a [`CodeView`]: which part of which line each row holds.
//!
//! Upstream `CodeRenderable` extends `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts` of `anomalyco/opentui`). Its
//! `wrapMode` is `"none"`, `"char"` or `"word"`, and when it is not `"none"`
//! the lines wrap at the node width. A continuation row keeps the source
//! line of its first row (`src/types.ts`, `lineSources` and `lineWraps`).
//!
//! This module does not have its own wrap algorithm. It lays the view's
//! lines out through [`TextBufferView`], the text view that
//! `TextRenderable` draws with, so a code line wraps exactly where a text
//! view with the same text, width and mode wraps it. The wrap width is the
//! viewport width less [`CodeView::gutter_width`], because the gutter sits
//! beside the content.
//!
//! Departures from upstream and from the rest of the view:
//!
//! - Upstream's default mode is `"word"`; the view's default is
//!   [`WrapMode::None`], because the view has clipped long rows until now.
//! - While wrapping, [`CodeView::render`] and
//!   [`CodeView::render_chunk_lines`] draw one layout row per screen row,
//!   and the scroll offset and content height count layout rows. The first
//!   row of a line draws the gutter signs and number; a continuation row
//!   draws the gutter background and the line's tint only, as upstream's
//!   `LineNumberRenderable` does (`src/renderables/LineNumberRenderable.ts`).
//! - A tab runs to the next stop of the text view's tab width (four
//!   columns), counted from the start of its row, in the layout and in the
//!   drawing. The tab indicator, if set, draws in the first cell of each
//!   tab. With [`WrapMode::None`] drawing is unchanged.
//! - A diagnostic underlines the display columns of its line on whichever
//!   rows hold them; its gutter glyph is on the first row only.
//! - The layout is kept with the content generation, the generation of the
//!   rendered lines, the content width and the mode it was built from, and
//!   is rebuilt only when one of them changes.
//! - While a code renderable drops concealed lines, it sets rendered lines:
//!   the text of each and its source line. The layout, the scroll range and
//!   the line info then use those lines in place of the view's lines, as
//!   upstream lays out the rendered text (`src/renderables/Code.ts`). The
//!   first row of a rendered line draws its source line's gutter.

use std::borrow::Cow;
use std::ops::Range;

use super::{
    CodeView,
    helpers::{advance, apply_underline, darken},
};
use crate::OptimizedBuffer;
use crate::TextBuffer;
use crate::buffer::ClipRect;
use crate::color::Rgba;
use crate::style::Style;
use crate::text::{LineColumnInfo, TextBufferView, TextChunk, WrapIndent, WrapMode};

type WrapCacheKey = (
    u64,
    u64,
    u32,
    WrapMode,
    WrapIndent,
    Option<u8>,
    i32,
    crate::unicode::WidthMethod,
);

/// The last wrap layout and the inputs it was built from: content
/// generation, rendered-lines generation, content width, mode, wrap indent,
/// and width method.
#[derive(Clone, Debug, Default)]
pub(super) struct WrapCache {
    key: Option<WrapCacheKey>,
    rows: Vec<VisualRow>,
    pad_cols: Vec<u32>,
}

/// The lines a code renderable draws in place of the view's lines while
/// concealed lines are dropped: the text of each rendered line and its
/// source line.
#[derive(Clone, Debug, Default)]
pub(super) struct RenderedLines {
    /// Text and source line of each rendered line; `None` with no map.
    lines: Option<(Vec<String>, Vec<usize>)>,
    /// Bumped on each change; part of the wrap cache key.
    generation: u64,
}

/// One row of a [`CodeView`]'s wrap layout: part of one content line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualRow {
    /// Index of the content line the row shows: a rendered line while a
    /// code renderable has set rendered lines, a view line otherwise.
    pub line: usize,
    /// `0` for the first row of the line, `1` for the next row, and so on.
    pub wrap_index: usize,
    /// Byte range of the row in the line's text.
    pub bytes: Range<usize>,
}

impl CodeView {
    /// Width calculation method used for wrapping and measurement (GH #83).
    #[must_use]
    pub const fn width_method(&self) -> crate::unicode::WidthMethod {
        self.width_method
    }

    /// Update width calculation method and rebuild wrap layout when changed (GH #83).
    pub fn set_width_method(&mut self, method: crate::unicode::WidthMethod) {
        if self.width_method != method {
            self.width_method = method;
            self.sync_wrap_layout();
        }
    }

    /// Set how lines wrap: [`WrapMode::None`] (the default), at any
    /// character ([`WrapMode::Char`]), or at word breaks
    /// ([`WrapMode::Word`]).
    ///
    /// The mode sets the row layout that [`CodeView::visual_row_count`]
    /// reports. With a mode other than [`WrapMode::None`],
    /// [`CodeView::render`] and [`CodeView::render_chunk_lines`] draw each
    /// layout row on its own screen row, and the scroll unit changes from
    /// lines to layout rows: [`CodeView::scroll_offset`],
    /// [`CodeView::set_scroll_offset`], [`CodeView::scroll_by`],
    /// [`CodeView::max_scroll_offset`] and [`CodeView::visible_range`] then
    /// count rows, as upstream's `scrollY` does. Changing the mode re-clamps
    /// the offset to the new row count.
    pub fn set_wrap_mode(&mut self, mode: WrapMode) {
        self.wrap_mode = mode;
        self.sync_wrap_layout();
    }

    /// How lines wrap; see [`CodeView::set_wrap_mode`].
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }

    /// Set hanging indentation for soft-wrapped continuation lines
    /// (`anomalyco/opentui` PR #1346).
    pub fn set_wrap_indent(&mut self, indent: WrapIndent) {
        if self.wrap_indent != indent {
            self.wrap_indent = indent;
            self.sync_wrap_layout();
        }
    }

    /// Tab stop width in cells (upstream issue #2077).
    #[must_use]
    pub fn tab_width(&self) -> u8 {
        self.tab_width.unwrap_or(4)
    }

    /// Set tab stop width in cells (upstream issue #2077).
    pub fn set_tab_width(&mut self, width: u8) {
        let clamped = Some(width.max(1));
        if self.tab_width != clamped {
            self.tab_width = clamped;
            self.sync_wrap_layout();
        }
    }

    /// First-line indent in cells (negative for hanging indent; upstream issue #2077).
    #[must_use]
    pub const fn first_line_indent(&self) -> i32 {
        self.first_line_indent
    }

    /// Set first-line indent in cells (negative for hanging indent; upstream issue #2077).
    pub fn set_first_line_indent(&mut self, indent: i32) {
        if self.first_line_indent != indent {
            self.first_line_indent = indent;
            self.sync_wrap_layout();
        }
    }

    /// Current hanging indentation mode for soft-wrapped continuation lines.
    #[must_use]
    pub const fn wrap_indent(&self) -> WrapIndent {
        self.wrap_indent
    }

    /// Number of rows the content takes when its lines wrap at the content
    /// width (the viewport width less [`CodeView::gutter_width`]).
    ///
    /// Each line takes at least one row, so an empty line is one row. With
    /// [`WrapMode::None`], or when the gutter leaves no content columns,
    /// each line is one row.
    #[must_use]
    pub fn visual_row_count(&self) -> usize {
        self.visual_rows().len()
    }

    /// Number of rows the content would take in a box `total_width` cells
    /// wide: the lines wrap at `total_width` less [`CodeView::gutter_width`].
    /// The viewport is not changed. With [`WrapMode::None`], or when the
    /// gutter leaves no content columns, each line is one row.
    pub(crate) fn visual_row_count_at(&self, total_width: u32) -> usize {
        self.rows_at_content_width(total_width.saturating_sub(self.gutter_width()))
            .len()
    }

    /// The wrap layout: one entry per row, in order.
    pub(crate) fn visual_rows(&self) -> Vec<VisualRow> {
        self.rows_at_content_width(self.viewport().width.saturating_sub(self.gutter_width()))
    }

    /// The layout in display columns (upstream `lineInfo`) when the lines
    /// wrap at `total_width` less [`CodeView::gutter_width`].
    ///
    /// The lines are laid out by [`TextBufferView`], as for
    /// [`CodeView::visual_row_count`]. With [`WrapMode::None`], or when the
    /// gutter leaves no content columns, the text view does not wrap, so
    /// each line is one row of its display width. While a code renderable
    /// has set rendered lines, they are laid out in place of the view's
    /// lines and each row's source is remapped through their map.
    pub(crate) fn line_column_info_at(&self, total_width: u32) -> LineColumnInfo {
        let lines = self.layout_lines();
        if lines.is_empty() {
            return LineColumnInfo::default();
        }
        let width = total_width.saturating_sub(self.gutter_width());
        let mode = if width == 0 {
            WrapMode::None
        } else {
            self.wrap_mode
        };
        let mut buffer = TextBuffer::with_text(&lines.join("\n"));
        buffer.set_tab_width(self.tab_width());
        buffer.set_width_method(self.width_method);
        let info = TextBufferView::new(&buffer)
            .viewport(0, 0, width.max(1), 1)
            .wrap_mode(mode)
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .line_info();
        let mut info = LineColumnInfo::from_line_info(&info, &buffer);
        for line in &mut info.line_sources {
            *line = self.source_line(*line);
        }
        info
    }

    /// The lines the layout is built from: the rendered lines while a code
    /// renderable has set them, the view's lines otherwise.
    fn layout_lines(&self) -> &[String] {
        self.rendered
            .lines
            .as_ref()
            .map_or(&self.lines[..], |(texts, _)| texts.as_slice())
    }

    /// The source line of layout line `line`: its entry in the rendered
    /// lines' map, or `line` itself without one.
    fn source_line(&self, line: usize) -> usize {
        self.rendered
            .lines
            .as_ref()
            .and_then(|(_, sources)| sources.get(line).copied())
            .unwrap_or(line)
    }

    /// The wrap layout at a content width of `width` cells.
    fn rows_at_content_width(&self, width: u32) -> Vec<VisualRow> {
        self.rows_and_pads_at_content_width(width).0
    }

    /// The wrap layout and per-row continuation indent pads at content width `width`.
    fn rows_and_pads_at_content_width(&self, width: u32) -> (Vec<VisualRow>, Vec<u32>) {
        let lines = self.layout_lines();
        if self.wrap_mode == WrapMode::None || width == 0 || lines.is_empty() {
            let rows: Vec<VisualRow> = lines
                .iter()
                .enumerate()
                .map(|(line, text)| VisualRow {
                    line,
                    wrap_index: 0,
                    bytes: 0..text.len(),
                })
                .collect();
            let pads = vec![0; rows.len()];
            return (rows, pads);
        }

        // One buffer for all lines; each row is mapped back to its line by
        // the byte offset where the row starts.
        let joined = lines.join("\n");
        let mut line_starts = Vec::with_capacity(lines.len());
        let mut offset = 0usize;
        for text in lines {
            line_starts.push(offset);
            offset = offset.saturating_add(text.len()).saturating_add(1);
        }
        let mut buffer = TextBuffer::with_text(&joined);
        buffer.set_tab_width(self.tab_width());
        buffer.set_width_method(self.width_method);
        let view = TextBufferView::new(&buffer)
            .viewport(0, 0, width, 1)
            .wrap_mode(self.wrap_mode)
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent);

        view.with_virtual_lines(|vlines| {
            let mut rows: Vec<VisualRow> = Vec::with_capacity(vlines.len());
            let mut pads: Vec<u32> = Vec::with_capacity(vlines.len());
            for vline in vlines {
                let line = line_starts
                    .partition_point(|&line_start| line_start <= vline.byte_start)
                    .saturating_sub(1);
                let line_start = line_starts.get(line).copied().unwrap_or(0);
                let line_len = lines.get(line).map_or(0, String::len);
                let wrap_index = match rows.last() {
                    Some(previous) if previous.line == line => {
                        previous.wrap_index.saturating_add(1)
                    }
                    _ => 0,
                };
                let row_start = vline.byte_start.saturating_sub(line_start).min(line_len);
                let row_end = vline
                    .byte_end
                    .saturating_sub(line_start)
                    .clamp(row_start, line_len);
                rows.push(VisualRow {
                    line,
                    wrap_index,
                    bytes: row_start..row_end,
                });
                pads.push(u32::try_from(vline.pad_cols).unwrap_or(u32::MAX));
            }
            (rows, pads)
        })
    }
}

impl CodeView {
    /// Width of the content area the layout wraps at.
    fn wrap_width(&self) -> u32 {
        self.viewport().width.saturating_sub(self.gutter_width())
    }

    /// Lay out, scroll over and draw `lines` in place of the view's lines:
    /// the text of each rendered line and its source line, whose gutter the
    /// line's first row draws. `None` returns to the view's lines. A code
    /// renderable sets this when concealed lines leave fewer rendered lines
    /// than source lines. Without wrapping, the drawn text still comes from
    /// the caller of `render_mapped_chunk_lines`.
    pub(crate) fn set_rendered_lines(&mut self, lines: Option<(Vec<String>, Vec<usize>)>) {
        // The same lines keep the cached layout.
        if self.rendered.lines == lines {
            return;
        }
        self.rendered.lines = lines;
        self.rendered.generation = self.rendered.generation.wrapping_add(1);
        self.sync_wrap_layout();
    }

    /// Rebuild the wrap layout when its inputs changed, and set the scroll
    /// content height to the row count: without wrapping, one row per
    /// rendered line when they are set, per view line otherwise.
    pub(super) fn sync_wrap_layout(&mut self) {
        let width = self.wrap_width();
        let height = if self.wrap_mode == WrapMode::None || width == 0 {
            self.wrap_cache = WrapCache::default();
            self.layout_lines().len()
        } else {
            let key = self.wrap_cache_key(width);
            if self.wrap_cache.key != Some(key) {
                let (rows, pad_cols) = self.rows_and_pads_at_content_width(width);
                self.wrap_cache = WrapCache {
                    key: Some(key),
                    rows,
                    pad_cols,
                };
            }
            self.wrap_cache.rows.len()
        };
        self.scroll
            .set_content_height(u32::try_from(height).unwrap_or(u32::MAX));
    }

    /// The inputs the layout is built from at content width `width`.
    const fn wrap_cache_key(&self, width: u32) -> WrapCacheKey {
        (
            self.content_generation,
            self.rendered.generation,
            width,
            self.wrap_mode,
            self.wrap_indent,
            self.tab_width,
            self.first_line_indent,
            self.width_method,
        )
    }

    /// The cached layout and indent pads when they match the current inputs;
    /// a fresh pair otherwise.
    fn current_rows_and_pads(&self) -> (Cow<'_, [VisualRow]>, Cow<'_, [u32]>) {
        let width = self.wrap_width();
        let key = self.wrap_cache_key(width);
        if self.wrap_cache.key == Some(key) {
            (
                Cow::Borrowed(&self.wrap_cache.rows),
                Cow::Borrowed(&self.wrap_cache.pad_cols),
            )
        } else {
            let (rows, pads) = self.rows_and_pads_at_content_width(width);
            (Cow::Owned(rows), Cow::Owned(pads))
        }
    }

    /// Draw the visible layout rows.
    pub(super) fn render_wrapped_rows(
        &self,
        buffer: &mut OptimizedBuffer,
        geometry: (u32, u32, u32),
        styled: Option<&[Vec<TextChunk>]>,
    ) {
        let (rows, pads) = self.current_rows_and_pads();
        let tab = u32::from(self.tab_width().max(1));
        let vp = self.viewport();
        let (start, end) = self.scroll.visible_range();
        for visible in start..end {
            let Some(index) = usize::try_from(visible).ok() else {
                break;
            };
            if index >= rows.len() {
                break;
            }
            let y = vp.y + (visible - start);
            let pad_cols = pads.get(index).copied().unwrap_or(0);
            self.render_visual_row(buffer, &rows, index, pad_cols, y, geometry, (styled, tab));
        }
    }

    /// Draw one layout row: the line's tint, the gutter on the first row of
    /// the line, the row's part of the text and the diagnostic underlines in
    /// its columns.
    #[allow(clippy::too_many_arguments)]
    fn render_visual_row(
        &self,
        buffer: &mut OptimizedBuffer,
        rows: &[VisualRow],
        index: usize,
        pad_cols: u32,
        y: u32,
        (gutter_w, content_x, content_w): (u32, u32, u32),
        (styled, tab): (Option<&[Vec<TextChunk>]>, u32),
    ) {
        let Some(row) = rows.get(index) else {
            return;
        };
        let vp = self.viewport();
        let rendered = row.line;
        let line = self.source_line(rendered);
        let mark = self.mark(line);
        let is_current = self.current_line == Some(line);
        if let Some(mark) = mark {
            buffer.fill_rect(vp.x, y, gutter_w, 1, mark.line_bg());
            buffer.fill_rect(content_x, y, content_w, 1, darken(mark.line_bg()));
        } else if is_current {
            buffer.fill_rect(content_x, y, content_w, 1, self.theme.selection());
        }
        if row.wrap_index == 0 {
            self.render_gutter_row(buffer, line, y, gutter_w, mark, is_current);
        }

        buffer.push_scissor(ClipRect::new(
            i32::try_from(content_x).unwrap_or(i32::MAX),
            i32::try_from(y).unwrap_or(i32::MAX),
            content_w,
            1,
        ));
        let spans = styled.map_or_else(
            || self.token_spans(line),
            |lines| chunk_spans(lines.get(rendered), self.base_style()),
        );
        let row_content_x = content_x.saturating_add(pad_cols);
        let mut col = row_content_x;
        let indicator = self.tab_indicator();
        for (text, style) in clip_spans(&spans, &row.bytes) {
            col = draw_tabbed(
                buffer,
                (row_content_x, col),
                y,
                (text, style, indicator),
                tab,
            );
        }
        buffer.pop_scissor();

        // Display columns of the line that this row holds.
        let row_start = rows
            .get(..index)
            .unwrap_or(&[])
            .iter()
            .rev()
            .take_while(|previous| previous.line == rendered)
            .filter_map(|previous| {
                self.layout_lines()
                    .get(rendered)?
                    .get(previous.bytes.clone())
            })
            .map(|text| tabbed_width(text, tab))
            .fold(0usize, usize::saturating_add);
        let row_end = row_start.saturating_add(
            usize::try_from(col.saturating_sub(row_content_x)).unwrap_or(usize::MAX),
        );
        for diagnostic in self.diagnostics_for_line(line) {
            let from = diagnostic.cols.start.max(row_start);
            let to = diagnostic.cols.end.min(row_end);
            if from >= to {
                continue;
            }
            let mut part = diagnostic.clone();
            part.cols = (from - row_start)..(to - row_start);
            apply_underline(
                buffer,
                (row_content_x, content_w.saturating_sub(pad_cols)),
                y,
                &part,
                0,
            );
        }
    }

    /// The line's text as styled byte spans, from its tokens. Malformed
    /// token ranges are skipped, as [`CodeView::render`] skips them.
    fn token_spans(&self, idx: usize) -> Vec<(String, Style)> {
        let Some(line) = self.lines.get(idx) else {
            return Vec::new();
        };
        let tokens = self.tokens.get(idx).map_or(&[][..], Vec::as_slice);
        if tokens.is_empty() {
            return vec![(line.clone(), self.plain_or_base_style())];
        }
        let default_style = self.base_style();
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        for token in tokens {
            if token.start > token.end || token.end > line.len() || token.start < cursor {
                continue;
            }
            let (Some(gap), Some(text)) = (
                line.get(cursor..token.start),
                line.get(token.start..token.end),
            ) else {
                break;
            };
            spans.push((gap.to_owned(), default_style));
            let style = default_style.merge(*self.theme.style_for(token.kind));
            spans.push((text.to_owned(), style));
            cursor = token.end;
        }
        if let Some(rest) = line.get(cursor..) {
            spans.push((rest.to_owned(), default_style));
        }
        spans
    }
}

/// A line of styled chunks as styled spans over the view's base style.
fn chunk_spans(line: Option<&Vec<TextChunk>>, base: Style) -> Vec<(String, Style)> {
    line.map_or(&[][..], Vec::as_slice)
        .iter()
        .map(|chunk| {
            let style = base.merge(Style {
                fg: chunk.fg,
                bg: chunk.bg,
                attributes: chunk.attributes.unwrap_or_default(),
            });
            (chunk.text.clone(), style)
        })
        .collect()
}

/// The parts of `spans` (laid end to end) that fall inside `bytes`.
fn clip_spans<'a>(spans: &'a [(String, Style)], bytes: &Range<usize>) -> Vec<(&'a str, Style)> {
    let mut parts = Vec::new();
    let mut offset = 0usize;
    for (text, style) in spans {
        let start = offset;
        let end = offset.saturating_add(text.len());
        offset = end;
        let from = start.max(bytes.start);
        let to = end.min(bytes.end);
        if from >= to {
            continue;
        }
        if let Some(part) = text.get(from - start..to - start) {
            parts.push((part, *style));
        }
    }
    parts
}

/// Draw `text` at `col`, running each tab to the next stop counted from
/// `row_x` and drawing the tab indicator, if any, in its colour in the
/// first cell of each tab. Returns the column after the text.
fn draw_tabbed(
    buffer: &mut OptimizedBuffer,
    (row_x, mut col): (u32, u32),
    y: u32,
    (text, style, indicator): (&str, Style, Option<(char, Rgba)>),
    tab: u32,
) -> u32 {
    let mut encoded = [0_u8; 4];
    for (i, part) in text.split('\t').enumerate() {
        if i > 0 {
            if let Some((ch, color)) = indicator {
                buffer.draw_text(col, y, ch.encode_utf8(&mut encoded), style.with_fg(color));
            }
            let used = col.saturating_sub(row_x);
            col = col.saturating_add(tab - used % tab);
        }
        if !part.is_empty() {
            buffer.draw_text(col, y, part, style);
            col = advance(col, part);
        }
    }
    col
}

/// Display width of one row's text, with tabs run to the next stop.
fn tabbed_width(text: &str, tab: u32) -> usize {
    let tab = usize::try_from(tab).unwrap_or(1).max(1);
    let mut width = 0usize;
    for (i, part) in text.split('\t').enumerate() {
        if i > 0 {
            width = width.saturating_add(tab - width % tab);
        }
        width = width.saturating_add(crate::unicode::display_width(part));
    }
    width
}

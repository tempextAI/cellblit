//! Visual-line layout in display columns and the line-information provider.
//!
//! Upstream OpenTUI reports a view's visual lines through its `LineInfo`
//! record and its `LineInfoProvider` interface (`types.ts`). This module gives
//! the same contract as [`LineColumnInfo`] and [`LineInfoProvider`].
//!
//! The byte-offset [`LineInfo`] record does not change. [`LineColumnInfo`] is
//! derived from the same cached layout, so a provider query lays the text out
//! only when the cache is cold or stale.

use crate::text::view::{LineInfo, TextBufferView, line_width_from_col, unwrapped_line_width_for};
use crate::text::{EditorView, TextBuffer};
use crate::unicode::WidthMethod;

/// Visual-line layout in display columns, as upstream OpenTUI reports it.
///
/// This is the upstream `LineInfo` record (`types.ts`). The Rust name differs
/// because [`LineInfo`] already names this crate's byte-offset layout record.
/// Each vector holds one entry per visual (wrapped) line, in display order.
///
/// Offsets are global display columns. Each source line starts one column
/// after the end of the previous source line, so every line break counts as
/// one column, as upstream counts it. Whitespace that word wrapping drops at
/// a break or at the end of a source line still counts toward the next start
/// column and [`line_width_cols_max`](Self::line_width_cols_max), matching
/// upstream `packages/native/src/text-buffer-view.zig:2442-2451,2724-2739`.
///
/// One layout rule still differs from upstream `packages/native/src/utf8.zig:484-491`:
/// a tab extends to the next tab stop instead of a fixed `tab_width`, so the
/// column layout matches how [`TextBufferView`] and code views render tabs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LineColumnInfo {
    /// Display-column offset of each visual line start (upstream `lineStartCols`).
    pub line_start_cols: Vec<usize>,
    /// Display-column width of each visual line (upstream `lineWidthCols`).
    pub line_width_cols: Vec<usize>,
    /// Width of the widest source line before wrapping (upstream `lineWidthColsMax`).
    pub line_width_cols_max: usize,
    /// Source line index of each visual line (upstream `lineSources`).
    pub line_sources: Vec<usize>,
    /// Wrap index of each visual line within its source line, from 0 (upstream `lineWraps`).
    pub line_wraps: Vec<usize>,
}

impl LineColumnInfo {
    /// Derive the column layout from a byte-offset layout of `buffer`.
    ///
    /// `info` must come from a view of `buffer`, for example
    /// [`TextBufferView::line_info`]. The conversion reads the buffer text
    /// only where word wrapping skipped whitespace between two visual lines.
    /// Entries past the shortest vector of `info` are ignored.
    #[must_use]
    pub fn from_line_info(info: &LineInfo, buffer: &TextBuffer) -> Self {
        let count = info
            .sources
            .len()
            .min(info.starts.len())
            .min(info.ends.len())
            .min(info.widths.len());
        let mut out = Self {
            line_start_cols: Vec::with_capacity(count),
            line_width_cols: Vec::with_capacity(count),
            line_width_cols_max: 0,
            line_sources: Vec::with_capacity(count),
            line_wraps: Vec::with_capacity(count),
        };
        let method = buffer.width_method();
        let tab_width = usize::from(buffer.tab_width().max(1));

        // The previous visual line: its source line, its start column within
        // that source line, its width, and its end byte.
        let mut previous: Option<usize> = None;
        let mut line_start_col = 0usize;
        let mut col_in_line = 0usize;
        let mut previous_width = 0usize;
        let mut previous_end = 0usize;
        let mut wrap_index = 0usize;

        let rows = info
            .starts
            .iter()
            .zip(&info.ends)
            .zip(&info.widths)
            .zip(&info.sources);
        for (((&start, &end), &width), &source) in rows {
            match previous {
                Some(source_line) if source_line == source => {
                    let after_prev = col_in_line.saturating_add(previous_width);
                    let skipped =
                        skipped_width(buffer, previous_end, start, after_prev, method, tab_width);
                    col_in_line = after_prev.saturating_add(skipped);
                    wrap_index = wrap_index.saturating_add(1);
                }
                Some(source_line) => {
                    let after_prev = col_in_line.saturating_add(previous_width);
                    let trailing = trailing_skipped_width(
                        buffer,
                        source_line,
                        previous_end,
                        after_prev,
                        method,
                        tab_width,
                    );
                    let line_width = after_prev.saturating_add(trailing);
                    out.line_width_cols_max = out.line_width_cols_max.max(line_width);
                    // One column per line break. The layout gives every
                    // source line a visual line, so `source` is the next line.
                    line_start_col = line_start_col
                        .saturating_add(line_width)
                        .saturating_add(source.saturating_sub(source_line));
                    col_in_line = 0;
                    wrap_index = 0;
                }
                None => {
                    line_start_col = source;
                }
            }
            out.line_start_cols
                .push(line_start_col.saturating_add(col_in_line));
            out.line_width_cols.push(width);
            out.line_sources.push(source);
            out.line_wraps.push(wrap_index);
            previous = Some(source);
            previous_width = width;
            previous_end = end;
        }
        if let Some(source_line) = previous {
            let after_prev = col_in_line.saturating_add(previous_width);
            let trailing = trailing_skipped_width(
                buffer,
                source_line,
                previous_end,
                after_prev,
                method,
                tab_width,
            );
            let line_width = after_prev.saturating_add(trailing);
            out.line_width_cols_max = out.line_width_cols_max.max(line_width);
        }
        out
    }

    /// Number of visual lines.
    #[must_use]
    pub fn virtual_line_count(&self) -> usize {
        self.line_sources.len()
    }

    /// Source lines of the visual rows `start_line..start_line + line_count`.
    ///
    /// The range is clipped to the visual lines that exist, so a start past
    /// the end or a zero count returns an empty vector.
    #[must_use]
    pub fn line_sources_in(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        bounded_sources(&self.line_sources, start_line, line_count)
    }
}

/// A view that reports its visual-line layout (upstream `LineInfoProvider`).
///
/// [`TextBufferView`] and [`EditorView`] implement it. A line-number gutter or
/// a scroll indicator can read any provider through this trait.
///
/// Upstream exposes `lineInfo` as a getter. Here it is
/// [`line_column_info`](Self::line_column_info), because
/// [`TextBufferView::line_info`] already returns the byte-offset [`LineInfo`].
pub trait LineInfoProvider {
    /// Layout of every visual line in display columns (upstream `lineInfo`).
    ///
    /// This is the whole document, not the visible rows, as upstream's
    /// renderables report it.
    fn line_column_info(&self) -> LineColumnInfo;

    /// Number of source lines (upstream `lineCount`).
    fn line_count(&self) -> usize;

    /// Number of visual lines after wrapping (upstream `virtualLineCount`).
    fn virtual_line_count(&self) -> usize;

    /// Visual line at the top of the viewport (upstream `scrollY`).
    fn scroll_y(&self) -> usize;

    /// Source lines of the visual rows `start_line..start_line + line_count`.
    ///
    /// This is upstream `getLineSources`, which exists at the reviewed head
    /// `32d67005` only, not at the stable pin `da5507e1`. The range is clipped
    /// to the visual lines that exist. The default reads
    /// [`line_column_info`](Self::line_column_info); the views in this crate
    /// read their layout cache directly and copy only the requested rows.
    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        self.line_column_info()
            .line_sources_in(start_line, line_count)
    }
}

impl LineInfoProvider for TextBufferView<'_> {
    fn line_column_info(&self) -> LineColumnInfo {
        self.read_layout(None, |info| {
            LineColumnInfo::from_line_info(info, self.text_buffer())
        })
    }

    fn line_count(&self) -> usize {
        self.text_buffer().len_lines()
    }

    fn virtual_line_count(&self) -> usize {
        self.read_layout(None, LineInfo::virtual_line_count)
    }

    fn scroll_y(&self) -> usize {
        self.scroll_row() as usize
    }

    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        self.read_layout(None, |info| {
            bounded_sources(&info.sources, start_line, line_count)
        })
    }
}

/// The editor reports the layout of its last frame: the text width that
/// [`EditorView::render_to`] or [`EditorView::scroll_to_cursor`] last used.
/// Before the first frame it uses the viewport set with
/// [`EditorView::set_viewport`], less the line-number gutter. With neither,
/// the text is not wrapped.
impl LineInfoProvider for EditorView {
    fn line_column_info(&self) -> LineColumnInfo {
        let view = self.layout_view();
        view.read_layout(Some(&*self.layout_cache()), |info| {
            LineColumnInfo::from_line_info(info, view.text_buffer())
        })
    }

    fn line_count(&self) -> usize {
        self.edit_buffer().buffer().len_lines()
    }

    fn virtual_line_count(&self) -> usize {
        self.layout_view()
            .read_layout(Some(&*self.layout_cache()), LineInfo::virtual_line_count)
    }

    fn scroll_y(&self) -> usize {
        self.scroll().1 as usize
    }

    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        self.layout_view()
            .read_layout(Some(&*self.layout_cache()), |info| {
                bounded_sources(&info.sources, start_line, line_count)
            })
    }
}

/// Width of the text before `byte` in one line, which is where drawing puts
/// that byte.
///
/// `byte` is clipped to the line and moved back to a character boundary. A
/// tab extends to the next tab stop, as drawing places it. With `notation`
/// set, as for an edit buffer, each control is as wide as its caret or hex
/// notation.
pub fn display_column(
    line: &str,
    byte: usize,
    method: WidthMethod,
    tab_width: usize,
    notation: bool,
) -> usize {
    let mut end = byte.min(line.len());
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    line.get(..end).map_or(0, |prefix| {
        unwrapped_line_width_for(prefix, method, tab_width, notation)
    })
}

/// Copy `sources[start..start + count]`, clipped to the slice.
fn bounded_sources(sources: &[usize], start: usize, count: usize) -> Vec<usize> {
    sources
        .get(start..)
        .map_or_default(|rest| rest.iter().take(count).copied().collect())
}

/// Display width of trailing text on `source_line` that word wrapping dropped
/// after `previous_end` (excluding the line terminator); zero when nothing was
/// dropped at the end of the source line.
fn trailing_skipped_width(
    buffer: &TextBuffer,
    source_line: usize,
    previous_end: usize,
    start_col: usize,
    method: WidthMethod,
    tab_width: usize,
) -> usize {
    let rope = buffer.rope();
    let Some(slice) = rope.line(source_line) else {
        return 0;
    };
    let line_start = rope.char_to_byte(rope.line_to_char(source_line));
    let mut content_len = slice.len_bytes();
    while content_len > 0 && slice.get_byte(content_len - 1) == Some(b'\n') {
        content_len -= 1;
    }
    while content_len > 0 && slice.get_byte(content_len - 1) == Some(b'\r') {
        content_len -= 1;
    }
    let content_end = line_start.saturating_add(content_len);
    skipped_width(
        buffer,
        previous_end,
        content_end,
        start_col,
        method,
        tab_width,
    )
}

/// Display width of the text between two byte offsets that word wrapping
/// skipped at a line break; zero when nothing was skipped.
fn skipped_width(
    buffer: &TextBuffer,
    from: usize,
    to: usize,
    start_col: usize,
    method: WidthMethod,
    tab_width: usize,
) -> usize {
    if to <= from {
        return 0;
    }
    let rope = buffer.rope();
    let text = rope
        .slice(rope.byte_to_char(from)..rope.byte_to_char(to))
        .to_string();
    line_width_from_col(
        &text,
        start_col,
        method,
        tab_width,
        buffer.control_notation(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::WrapMode;

    #[test]
    fn word_wrap_probe_p7_drops_overflowing_whitespace_at_break() {
        // Probe P7: whitespace that would push a word-wrapped row past the wrap
        // width is dropped from the row width while still counting toward the
        // next row's start column (upstream `text-buffer-view.zig:2442-2451`).
        let buffer = TextBuffer::with_text("aaaa bbbb\ncccc dddd");
        let view = TextBufferView::new(&buffer)
            .viewport(0, 0, 4, 10)
            .wrap_mode(WrapMode::Word);
        let info = view.line_column_info();
        assert_eq!(info.line_width_cols, vec![4, 4, 4, 4]);
        assert_eq!(info.line_start_cols, vec![0, 5, 10, 15]);
        assert_eq!(info.line_sources, vec![0, 0, 1, 1]);
        assert_eq!(info.line_wraps, vec![0, 1, 0, 1]);
        assert_eq!(info.line_width_cols_max, 9);

        // Probe P1 shape: line 1 fills width 6 before its break space.
        let p1_buffer = TextBuffer::with_text("ab\n123456 12345");
        let p1_view = TextBufferView::new(&p1_buffer)
            .viewport(0, 0, 6, 10)
            .wrap_mode(WrapMode::Word);
        let p1 = p1_view.line_column_info();
        assert_eq!(p1.line_width_cols, vec![2, 6, 5]);
        assert_eq!(p1.line_start_cols, vec![0, 3, 10]);
        assert_eq!(p1.line_sources, vec![0, 1, 1]);
        assert_eq!(p1.line_wraps, vec![0, 0, 1]);
        assert_eq!(p1.line_width_cols_max, 12);

        // Multiple spaces at the boundary and a prior break on the same row.
        let multi_buffer = TextBuffer::with_text("ab cde f\naaaa   bbbb");
        let multi_view = TextBufferView::new(&multi_buffer)
            .viewport(0, 0, 6, 10)
            .wrap_mode(WrapMode::Word);
        let multi = multi_view.line_column_info();
        assert_eq!(multi.line_width_cols, vec![6, 1, 6, 4]);
        assert_eq!(multi.line_start_cols, vec![0, 7, 9, 16]);
        assert_eq!(multi.line_sources, vec![0, 0, 1, 1]);
        assert_eq!(multi.line_wraps, vec![0, 1, 0, 1]);

        // Negative control: widening the viewport lets the break space fit on
        // the preceding row, and widening to the full line removes wrapping.
        let wider = TextBufferView::new(&buffer)
            .viewport(0, 0, 5, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(wider.line_width_cols, vec![5, 4, 5, 4]);
        assert_eq!(wider.line_start_cols, vec![0, 5, 10, 15]);

        let unwrapped = TextBufferView::new(&buffer)
            .viewport(0, 0, 9, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(unwrapped.line_width_cols, vec![9, 9]);
        assert_eq!(unwrapped.line_wraps, vec![0, 0]);
    }

    #[test]
    fn word_wrap_trailing_whitespace_omits_empty_continuation_and_keeps_offsets() {
        // Trailing whitespace that overflows the wrap width is dropped without
        // emitting an empty continuation row, while still advancing the next
        // source line's start column (upstream `text-buffer-view.zig:2724-2739`).
        let single_space = TextBuffer::with_text("aaaa \nbb");
        let info = TextBufferView::new(&single_space)
            .viewport(0, 0, 4, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(info.virtual_line_count(), 2);
        assert_eq!(info.line_width_cols, vec![4, 2]);
        assert_eq!(info.line_start_cols, vec![0, 6]);
        assert_eq!(info.line_sources, vec![0, 1]);
        assert_eq!(info.line_wraps, vec![0, 0]);
        assert_eq!(info.line_width_cols_max, 5);

        let multi_space = TextBuffer::with_text("aaaa   \nbb");
        let multi = TextBufferView::new(&multi_space)
            .viewport(0, 0, 4, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(multi.virtual_line_count(), 2);
        assert_eq!(multi.line_width_cols, vec![4, 2]);
        assert_eq!(multi.line_start_cols, vec![0, 8]);
        assert_eq!(multi.line_width_cols_max, 7);

        let trailing_only = TextBuffer::with_text("aaaa ");
        let trailing = TextBufferView::new(&trailing_only)
            .viewport(0, 0, 4, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(trailing.virtual_line_count(), 1);
        assert_eq!(trailing.line_width_cols, vec![4]);
        assert_eq!(trailing.line_start_cols, vec![0]);
        assert_eq!(trailing.line_width_cols_max, 5);

        // Negative control: an actual empty source line still keeps its own row,
        // and leading indentation is preserved rather than elided.
        let with_blank = TextBuffer::with_text("aaaa\n\nbb");
        let blank = TextBufferView::new(&with_blank)
            .viewport(0, 0, 4, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(blank.virtual_line_count(), 3);
        assert_eq!(blank.line_width_cols, vec![4, 0, 2]);
        assert_eq!(blank.line_sources, vec![0, 1, 2]);
        assert_eq!(blank.line_wraps, vec![0, 0, 0]);

        let indented = TextBuffer::with_text("      foo");
        let indent = TextBufferView::new(&indented)
            .viewport(0, 0, 4, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(indent.line_width_cols, vec![4, 2, 3]);
        assert_eq!(indent.line_start_cols, vec![0, 4, 6]);
        assert_eq!(indent.line_wraps, vec![0, 1, 2]);
    }

    #[test]
    fn word_wrap_probe_p1_tabs_advance_to_tab_stop_and_account_for_skipped_tabs() {
        // Tabs expand to the next tab stop (matching view rendering). When a tab
        // overflows the wrap width at a word break, it is dropped from the row
        // width and its column span from the break column advances the next row.
        let mut buffer = TextBuffer::with_text("a\tbc\nxy\tz");
        buffer.set_tab_width(4);
        let info = TextBufferView::new(&buffer)
            .viewport(0, 0, 3, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(info.line_width_cols, vec![1, 2, 2, 1]);
        assert_eq!(info.line_start_cols, vec![0, 4, 7, 11]);
        assert_eq!(info.line_sources, vec![0, 0, 1, 1]);
        assert_eq!(info.line_wraps, vec![0, 1, 0, 1]);
        assert_eq!(info.line_width_cols_max, 6);

        // Negative control 1: changing tab_width to 2 shrinks the first tab to
        // 1 cell (fitting on row 0) and updates start columns and max width.
        buffer.set_tab_width(2);
        let tab2 = TextBufferView::new(&buffer)
            .viewport(0, 0, 3, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(tab2.line_width_cols, vec![2, 2, 2, 1]);
        assert_eq!(tab2.line_start_cols, vec![0, 2, 5, 9]);
        assert_eq!(tab2.line_sources, vec![0, 0, 1, 1]);
        assert_eq!(tab2.line_wraps, vec![0, 1, 0, 1]);
        assert_eq!(tab2.line_width_cols_max, 5);

        // Negative control 2: widening the viewport to 6 with tab_width 4 fits
        // both lines without wrapping, matching the max width computed above.
        buffer.set_tab_width(4);
        let unwrapped = TextBufferView::new(&buffer)
            .viewport(0, 0, 6, 10)
            .wrap_mode(WrapMode::Word)
            .line_column_info();
        assert_eq!(unwrapped.line_width_cols, vec![6, 5]);
        assert_eq!(unwrapped.line_start_cols, vec![0, 7]);
        assert_eq!(unwrapped.line_wraps, vec![0, 0]);
        assert_eq!(unwrapped.line_width_cols_max, info.line_width_cols_max);
    }
}

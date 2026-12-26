//! Read a buffer back as styled text runs, and reset its opacity stack.
//!
//! Upstream `OptimizedBuffer.getSpanLines` and `clearOpacity`
//! (`packages/core/src/buffer.ts`).

use super::OptimizedBuffer;
use crate::cell::CellColorIntent;
use crate::color::Rgba;
use crate::style::TextAttributes;

/// A run of adjacent cells on one row that share colors and style flags.
///
/// Returned by [`OptimizedBuffer::span_lines`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CapturedSpan {
    /// Text of the cells in column order. A continuation cell of a wide
    /// character adds nothing.
    pub text: String,
    /// Foreground color shared by every cell of the run.
    pub fg: Rgba,
    /// Background color shared by every cell of the run.
    pub bg: Rgba,
    /// Terminal colour intent of the foreground shared by every cell.
    pub fg_intent: CellColorIntent,
    /// Terminal colour intent of the background shared by every cell.
    pub bg_intent: CellColorIntent,
    /// Style flags shared by every cell of the run. The link ID is cleared.
    pub attributes: TextAttributes,
    /// Number of cells in the run, continuation cells included.
    pub width: u32,
}

/// The styled runs of one buffer row.
///
/// Returned by [`OptimizedBuffer::span_lines`].
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CapturedLine {
    /// Runs in column order. Their widths add up to the buffer width.
    pub spans: Vec<CapturedSpan>,
}

impl CapturedLine {
    /// Concatenate the text of all spans in this row without styling.
    #[must_use]
    pub fn plain_text(&self) -> String {
        let total_len: usize = self.spans.iter().map(|span| span.text.len()).sum();
        let mut output = String::with_capacity(total_len);
        for span in &self.spans {
            output.push_str(&span.text);
        }
        output
    }
}

/// A read-only snapshot of a cell buffer: dimensions, cursor position, and one
/// [`CapturedLine`] per row.
///
/// Mirrors upstream `CapturedFrame` (`types.ts:236-253`). Returned by
/// [`OptimizedBuffer::capture_frame`] and [`CapturedFrame::from_buffer`].
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CapturedFrame {
    /// Buffer width in cells.
    pub cols: u32,
    /// Buffer height in cells.
    pub rows: u32,
    /// Cursor position as `(column, row)` in zero-based coordinates.
    pub cursor: (u32, u32),
    /// Styled lines in top-to-bottom row order.
    pub lines: Vec<CapturedLine>,
}

impl CapturedFrame {
    /// Create a [`CapturedFrame`] from its dimensions, cursor position, and
    /// captured lines.
    #[must_use]
    pub const fn new(cols: u32, rows: u32, cursor: (u32, u32), lines: Vec<CapturedLine>) -> Self {
        Self {
            cols,
            rows,
            cursor,
            lines,
        }
    }

    /// Capture a read-only [`CapturedFrame`] from `buffer` with the given
    /// `(column, row)` cursor position.
    #[must_use]
    pub fn from_buffer(buffer: &OptimizedBuffer, cursor: (u32, u32)) -> Self {
        buffer.capture_frame(cursor)
    }

    /// Join all captured lines into plain text separated by `'\n'`.
    ///
    /// Returns an empty string when [`lines`](Self::lines) is empty.
    #[must_use]
    pub fn plain_text(&self) -> String {
        let mut output = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                output.push('\n');
            }
            for span in &line.spans {
                output.push_str(&span.text);
            }
        }
        output
    }
}

impl OptimizedBuffer {
    /// Read the buffer back as one [`CapturedLine`] per row.
    ///
    /// Adjacent cells join one [`CapturedSpan`] while their foreground,
    /// background and style flags (link ID cleared) are equal, as upstream
    /// `getSpanLines` does. Each cell adds 1 to the span width. A
    /// continuation cell of a wide character adds `""` to the text and joins
    /// the span before it whatever its own colors: upstream continuation
    /// cells carry the style of their lead cell, while a Rust continuation
    /// cell keeps its own foreground and flags. A continuation cell at the
    /// start of a row opens a span of its own.
    ///
    /// Cell text comes from [`Self::cell_text`] without a pool: characters
    /// and global graphemes resolve, an empty cell reads `" "`, and a cell
    /// whose text does not resolve (a local-pool grapheme or a freed slot)
    /// reads `" "`, the upstream fallback.
    #[must_use]
    pub fn span_lines(&self) -> Vec<CapturedLine> {
        let mut lines = Vec::with_capacity(self.height as usize);
        for y in 0..self.height {
            let mut spans: Vec<CapturedSpan> = Vec::new();
            for x in 0..self.width {
                let Some(cell) = self.get(x, y) else {
                    continue;
                };
                let resolved = self.cell_text(x, y, None);
                let text = resolved.as_deref().unwrap_or(" ");
                let attributes = cell.attributes.flags_only();
                match spans.last_mut() {
                    Some(span)
                        if cell.content.is_continuation()
                            || (span.fg == cell.fg
                                && span.bg == cell.bg
                                && span.fg_intent == cell.fg_intent
                                && span.bg_intent == cell.bg_intent
                                && span.attributes == attributes) =>
                    {
                        span.text.push_str(text);
                        span.width += 1;
                    }
                    _ => spans.push(CapturedSpan {
                        text: text.to_owned(),
                        fg: cell.fg,
                        bg: cell.bg,
                        fg_intent: cell.fg_intent,
                        bg_intent: cell.bg_intent,
                        attributes,
                        width: 1,
                    }),
                }
            }
            lines.push(CapturedLine { spans });
        }
        lines
    }

    /// Clear the opacity stack, so later drawing is fully opaque again.
    ///
    /// [`Self::current_opacity`] returns `1.0` afterwards.
    pub fn clear_opacity(&mut self) {
        self.opacity_stack.clear();
    }

    /// Capture the buffer as a read-only [`CapturedFrame`] with the given
    /// zero-based `(column, row)` cursor coordinates.
    ///
    /// `cols` and `rows` record the buffer dimensions and `lines` comes from
    /// [`Self::span_lines`]. Capture only reads the buffer and holds at most
    /// one span per cell.
    #[must_use]
    pub fn capture_frame(&self, cursor: (u32, u32)) -> CapturedFrame {
        CapturedFrame {
            cols: self.width,
            rows: self.height,
            cursor,
            lines: self.span_lines(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CapturedFrame, CapturedLine, CapturedSpan};
    use crate::buffer::OptimizedBuffer;
    use crate::color::Rgba;
    use crate::style::Style;
    use std::error::Error;

    type TestResult = Result<(), Box<dyn Error>>;

    fn on_black(fg: Rgba) -> Style {
        Style::fg(fg).with_bg(Rgba::BLACK)
    }

    fn span(lines: &[CapturedLine], row: usize, index: usize) -> Result<&CapturedSpan, String> {
        lines
            .get(row)
            .and_then(|line| line.spans.get(index))
            .ok_or_else(|| format!("no span {index} on row {row}"))
    }

    fn span_count(lines: &[CapturedLine], row: usize) -> Option<usize> {
        lines.get(row).map(|line| line.spans.len())
    }

    #[test]
    fn span_lines_join_cells_with_the_same_style() -> TestResult {
        let mut buffer = OptimizedBuffer::new(3, 1);
        buffer.draw_text(0, 0, "abc", on_black(Rgba::RED));

        let lines = buffer.span_lines();
        let first = span(&lines, 0, 0)?;

        assert_eq!(lines.len(), 1);
        assert_eq!(span_count(&lines, 0), Some(1));
        assert_eq!(first.text, "abc");
        assert_eq!(first.width, 3);
        assert_eq!(first.fg, Rgba::RED);
        assert_eq!(first.bg, Rgba::BLACK);
        Ok(())
    }

    #[test]
    fn span_lines_split_where_the_foreground_changes() -> TestResult {
        let mut buffer = OptimizedBuffer::new(3, 1);
        buffer.draw_text(0, 0, "ab", on_black(Rgba::RED));
        buffer.draw_text(2, 0, "c", on_black(Rgba::GREEN));

        let lines = buffer.span_lines();
        let first = span(&lines, 0, 0)?;
        let second = span(&lines, 0, 1)?;

        assert_eq!(span_count(&lines, 0), Some(2));
        assert_eq!(first.text, "ab");
        assert_eq!(first.width, 2);
        assert_eq!(first.fg, Rgba::RED);
        assert_eq!(second.text, "c");
        assert_eq!(second.width, 1);
        assert_eq!(second.fg, Rgba::GREEN);
        Ok(())
    }

    #[test]
    fn span_lines_count_the_continuation_cell_of_a_wide_character() -> TestResult {
        let mut buffer = OptimizedBuffer::new(3, 1);
        buffer.draw_text(0, 0, "界a", on_black(Rgba::RED));

        let lines = buffer.span_lines();
        let first = span(&lines, 0, 0)?;

        assert_eq!(lines.len(), 1);
        assert_eq!(span_count(&lines, 0), Some(1));
        assert_eq!(first.text, "界a");
        assert_eq!(first.width, 3);
        Ok(())
    }

    #[test]
    fn span_lines_return_one_line_per_row() -> TestResult {
        let mut buffer = OptimizedBuffer::new(2, 2);
        buffer.draw_text(0, 0, "ab", on_black(Rgba::RED));
        buffer.draw_text(0, 1, "cd", on_black(Rgba::RED));

        let lines = buffer.span_lines();
        let top = span(&lines, 0, 0)?;
        let bottom = span(&lines, 1, 0)?;

        assert_eq!(lines.len(), 2);
        assert_eq!(span_count(&lines, 0), Some(1));
        assert_eq!(span_count(&lines, 1), Some(1));
        assert_eq!(top.text, "ab");
        assert_eq!(bottom.text, "cd");
        Ok(())
    }

    #[test]
    fn span_lines_split_runs_whose_colour_intent_differs() -> TestResult {
        use crate::cell::{Ansi16Color, CellColorIntent};
        let mut buffer = OptimizedBuffer::new(3, 1);
        buffer.draw_text(0, 0, "abc", on_black(Rgba::RED));
        let named = buffer.get_mut(1, 0).ok_or("no cell at (1, 0)")?;
        named.set_fg_named(Ansi16Color::Red, Rgba::RED);
        let lines = buffer.span_lines();

        assert_eq!(span_count(&lines, 0), Some(3));
        assert_eq!(span(&lines, 0, 1)?.text, "b");
        assert_eq!(
            span(&lines, 0, 1)?.fg_intent,
            CellColorIntent::Named(Ansi16Color::Red)
        );
        assert_eq!(span(&lines, 0, 2)?.fg_intent, CellColorIntent::Rgba);
        Ok(())
    }

    #[test]
    fn clear_opacity_makes_later_fills_opaque() -> TestResult {
        let mut buffer = OptimizedBuffer::new(2, 1);
        buffer.push_opacity(0.5);
        buffer.clear_opacity();
        let opacity = buffer.current_opacity();
        buffer.fill_rect(0, 0, 1, 1, Rgba::RED);
        let bg = buffer.get(0, 0).ok_or("no cell at (0, 0)")?.bg;

        assert!((opacity - 1.0).abs() < f32::EPSILON, "opacity {opacity}");
        assert!((bg.a - 1.0).abs() < f32::EPSILON, "bg alpha {}", bg.a);
        assert_eq!(bg, Rgba::RED);
        Ok(())
    }

    #[test]
    fn capture_frame_records_dimensions_cursor_styled_spans_and_plain_text() -> TestResult {
        let mut buffer = OptimizedBuffer::new(4, 2);
        buffer.draw_text(0, 0, "ab", on_black(Rgba::RED));
        buffer.draw_text(2, 0, "cd", on_black(Rgba::GREEN));
        buffer.draw_text(0, 1, "界x", on_black(Rgba::BLUE));

        let frame = buffer.capture_frame((2, 1));
        assert_eq!(frame, CapturedFrame::from_buffer(&buffer, (2, 1)));
        assert_eq!(frame.cols, 4);
        assert_eq!(frame.rows, 2);
        assert_eq!(frame.cursor, (2, 1));
        assert_eq!(frame.lines.len(), 2);
        assert_eq!(span_count(&frame.lines, 0), Some(2));
        assert_eq!(span(&frame.lines, 0, 0)?.text, "ab");
        assert_eq!(span(&frame.lines, 0, 0)?.fg, Rgba::RED);
        assert_eq!(span(&frame.lines, 0, 1)?.text, "cd");
        assert_eq!(span(&frame.lines, 0, 1)?.fg, Rgba::GREEN);
        assert_eq!(
            frame.lines.first().map(CapturedLine::plain_text).as_deref(),
            Some("abcd")
        );
        assert_eq!(
            frame.lines.get(1).map(CapturedLine::plain_text).as_deref(),
            Some("界x ")
        );
        assert_eq!(frame.plain_text(), "abcd\n界x ");
        // Total span width per row equals frame.cols.
        for line in &frame.lines {
            let row_width: u32 = line.spans.iter().map(|s| s.width).sum();
            assert_eq!(row_width, frame.cols);
        }
        // Negative control: capture is read-only and a second capture matches exactly.
        assert_eq!(buffer.capture_frame((2, 1)), frame);
        assert_ne!(buffer.capture_frame((0, 0)), frame);
        Ok(())
    }

    #[test]
    fn capture_frame_default_and_empty_buffer_negative_controls() {
        let empty_frame = CapturedFrame::default();
        assert_eq!(empty_frame.cols, 0);
        assert_eq!(empty_frame.rows, 0);
        assert_eq!(empty_frame.cursor, (0, 0));
        assert!(
            empty_frame.lines.is_empty(),
            "default CapturedFrame must contain zero lines"
        );
        assert_eq!(empty_frame.plain_text(), "");

        let constructed = CapturedFrame::new(2, 1, (1, 0), Vec::new());
        assert_eq!(constructed.cols, 2);
        assert_eq!(constructed.rows, 1);
        assert_eq!(constructed.cursor, (1, 0));
        assert_eq!(constructed.plain_text(), "");

        // Blank buffer still produces spaces across every cell and preserves cursor.
        let blank = OptimizedBuffer::new(3, 2);
        let blank_frame = blank.capture_frame((1, 1));
        assert_eq!(blank_frame.cols, 3);
        assert_eq!(blank_frame.rows, 2);
        assert_eq!(blank_frame.cursor, (1, 1));
        assert_eq!(blank_frame.plain_text(), "   \n   ");
    }
}

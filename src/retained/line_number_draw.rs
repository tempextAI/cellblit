//! Painting of the line-number gutter rows and of the line content colors.
//!
//! Port of the drawing code of upstream
//! `src/renderables/LineNumberRenderable.ts` of `anomalyco/opentui`:
//! `GutterRenderable.refreshFrameBuffer` and `getLineSources` for the gutter
//! rows, and `LineNumberRenderable.renderSelf` for the content colors.
//!
//! Written differences from upstream:
//!
//! - The gutter draws straight into the caller's buffer at column `x`, not
//!   into a frame buffer of its own, and it paints on every call; upstream
//!   keeps the last painted sources and skips a repaint when they match.
//! - The `bg` fill goes through [`OptimizedBuffer::fill_rect`], which skips
//!   a fully transparent color, so a transparent `bg` leaves the cells below
//!   in place. Upstream clears its own frame buffer to that color, which
//!   shows the same cells once it is composited.
//! - A row with a gutter color is filled with it even when the color equals
//!   `bg`; upstream skips that fill, which paints the same cells.

use super::LineNumberGutter;
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::style::Style;
use crate::text::LineInfoProvider;
use crate::unicode::display_width;

impl LineNumberGutter {
    /// Paint the gutter rows of the box (x, y, width, height), the first row being
    /// visual row `first_row` of `target` (upstream refreshFrameBuffer :292-350).
    #[allow(clippy::too_many_arguments)] // the box, the target and its first row
    pub(crate) fn draw_rows<P: LineInfoProvider + ?Sized>(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        target: &P,
        first_row: usize,
    ) {
        if width == 0 || height == 0 {
            return;
        }
        buffer.fill_rect(x, y, width, height, self.bg);
        // Read one row above the box as well: when the top row continues the
        // line of the row above, it must stay blank.
        let source_start = first_row.saturating_sub(1);
        let source_offset = first_row - source_start;
        let rows = usize::try_from(height).unwrap_or(usize::MAX);
        let sources = target.line_sources(source_start, rows.saturating_add(source_offset));
        let mut last_source = if source_offset > 0 {
            sources.first().copied()
        } else {
            None
        };
        let visible = sources.iter().skip(source_offset).take(rows);
        for (row, &source) in visible.enumerate() {
            let row_y = y.saturating_add(row as u32);
            let line_bg = self.line_colors_gutter.get(&source).copied();
            if let Some(color) = line_bg {
                buffer.fill_rect(x, row_y, width, 1, color);
            }
            if last_source != Some(source) {
                self.draw_row_marks(buffer, x, row_y, width, source, line_bg.unwrap_or(self.bg));
            }
            last_source = Some(source);
        }
    }

    /// Draw the signs and the number of the first visual row of `source`.
    fn draw_row_marks(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        row_y: u32,
        width: u32,
        source: usize,
        line_bg: Rgba,
    ) {
        let (max_before, max_after) = self.sign_widths();
        let style = |fg: Rgba| Style::builder().fg(fg).bg(line_bg).build();
        let sign = self.line_signs.get(&source);
        let before = sign.and_then(|sign| sign.before.as_deref());
        if let Some(text) = before.filter(|text| !text.is_empty()) {
            // Right-align in the widest-before column.
            let pad = max_before.saturating_sub(display_width(text) as u32);
            let color = sign.and_then(|sign| sign.before_color).unwrap_or(self.fg);
            buffer.draw_text(x.saturating_add(pad), row_y, text, style(color));
        }
        if let Some(number) = self.displayed_number(source) {
            let text = number.to_string();
            let number_x = i64::from(width)
                - i64::from(max_after)
                - i64::from(self.padding_right)
                - text.len() as i64;
            if number_x > i64::from(max_before) {
                buffer.draw_text(
                    x.saturating_add(number_x as u32),
                    row_y,
                    &text,
                    style(self.fg),
                );
            }
        }
        let after = sign.and_then(|sign| sign.after.as_deref());
        if let Some(text) = after.filter(|text| !text.is_empty()) {
            let after_x = width
                .checked_sub(self.padding_right)
                .and_then(|rest| rest.checked_sub(max_after));
            if let Some(after_x) = after_x {
                let color = sign.and_then(|sign| sign.after_color).unwrap_or(self.fg);
                buffer.draw_text(x.saturating_add(after_x), row_y, text, style(color));
            }
        }
    }

    /// Fill each row's content color from `x` to `x + width` (upstream renderSelf :540-565).
    #[allow(clippy::too_many_arguments)] // the box, the target and its first row
    pub(crate) fn draw_content_tint<P: LineInfoProvider + ?Sized>(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        target: &P,
        first_row: usize,
    ) {
        if self.line_colors_content.is_empty() || width == 0 || height == 0 {
            return;
        }
        let rows = usize::try_from(height).unwrap_or(usize::MAX);
        for (row, source) in target.line_sources(first_row, rows).into_iter().enumerate() {
            if let Some(&color) = self.line_colors_content.get(&source) {
                buffer.fill_rect(x, y.saturating_add(row as u32), width, 1, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::super::{LineColor, LineColorConfig, LineNumberOptions, LineSign};
    use super::*;
    use crate::cell::{Cell, CellContent};
    use crate::text::LineColumnInfo;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const FG: Rgba = Rgba::new(0.5, 0.5, 0.5, 1.0);
    const BG: Rgba = Rgba::BLACK;

    /// A target whose visual rows have the given source lines.
    struct Sources(Vec<usize>);

    impl LineInfoProvider for Sources {
        fn line_column_info(&self) -> LineColumnInfo {
            LineColumnInfo {
                line_sources: self.0.clone(),
                ..LineColumnInfo::default()
            }
        }

        fn line_count(&self) -> usize {
            self.0.last().map_or(0, |line| line + 1)
        }

        fn virtual_line_count(&self) -> usize {
            self.0.len()
        }

        fn scroll_y(&self) -> usize {
            0
        }

        fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
            let start = start_line.min(self.0.len());
            let end = start.saturating_add(line_count).min(self.0.len());
            self.0
                .get(start..end)
                .map_or_else(Vec::new, <[usize]>::to_vec)
        }
    }

    fn options() -> LineNumberOptions {
        LineNumberOptions {
            fg: FG,
            bg: BG,
            ..LineNumberOptions::default()
        }
    }

    fn sign(before: &str, after: &str) -> LineSign {
        LineSign {
            before: (!before.is_empty()).then(|| before.to_string()),
            after: (!after.is_empty()).then(|| after.to_string()),
            ..LineSign::default()
        }
    }

    fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
        (0..buffer.width())
            .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            })
            .collect()
    }

    fn cell(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Cell, String> {
        buffer
            .get(x, y)
            .copied()
            .ok_or_else(|| format!("no cell at ({x}, {y})"))
    }

    #[test]
    fn numbers_right_align_and_the_after_sign_follows_them() -> TestResult {
        let mut opts = options();
        opts.padding_right = 2;
        opts.line_signs = BTreeMap::from([(1, sign("", "+"))]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(7, 3);
        gutter.draw_rows(&mut buffer, 1, 0, 5, 3, &Sources(vec![0, 1, 2]), 0);

        assert_eq!(gutter.width(3), 5);
        assert_eq!(row_text(&buffer, 0), "  1    ");
        assert_eq!(row_text(&buffer, 1), "  2+   ");
        assert_eq!(row_text(&buffer, 2), "  3    ");
        // The two padding cells belong to the gutter; column 6 does not.
        assert_eq!(cell(&buffer, 5, 1)?.bg, BG);
        assert_eq!(cell(&buffer, 6, 1)?.bg, Rgba::TRANSPARENT);
        Ok(())
    }

    #[test]
    fn a_continuation_row_gets_no_number_and_no_sign() -> TestResult {
        let mut opts = options();
        opts.line_signs = BTreeMap::from([(0, sign(">", "<"))]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(5, 3);
        gutter.draw_rows(&mut buffer, 0, 0, 5, 3, &Sources(vec![0, 0, 1]), 0);

        assert_eq!(row_text(&buffer, 0), "> 1< ");
        assert_eq!(row_text(&buffer, 1), "     ");
        assert_eq!(row_text(&buffer, 2), "  2  ");
        assert_eq!(cell(&buffer, 0, 1)?.bg, BG);
        Ok(())
    }

    #[test]
    fn the_look_back_keeps_a_scrolled_continuation_row_blank() -> TestResult {
        let gutter = LineNumberGutter::new(&options());
        let target = Sources(vec![0, 0, 1]);
        let mut buffer = OptimizedBuffer::new(3, 2);
        gutter.draw_rows(&mut buffer, 0, 0, 3, 2, &target, 1);

        assert_eq!(row_text(&buffer, 0), "   ");
        assert_eq!(row_text(&buffer, 1), " 2 ");
        assert_eq!(cell(&buffer, 1, 0)?.bg, BG);

        // One row further down, the row above holds another line.
        let mut lower = OptimizedBuffer::new(3, 1);
        gutter.draw_rows(&mut lower, 0, 0, 3, 1, &target, 2);
        assert_eq!(row_text(&lower, 0), " 2 ");
        Ok(())
    }

    #[test]
    fn before_signs_right_align_in_the_widest_column() -> TestResult {
        let mut opts = options();
        opts.line_signs = BTreeMap::from([(0, sign("ab", "")), (1, sign("c", ""))]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(5, 3);
        gutter.draw_rows(&mut buffer, 0, 0, 5, 3, &Sources(vec![0, 1, 2]), 0);

        assert_eq!(row_text(&buffer, 0), "ab 1 ");
        assert_eq!(row_text(&buffer, 1), " c 2 ");
        // A row with no before sign still keeps the column free.
        assert_eq!(row_text(&buffer, 2), "   3 ");
        assert_eq!(cell(&buffer, 0, 1)?.bg, BG);
        Ok(())
    }

    #[test]
    fn sign_colors_default_to_fg_and_a_sign_color_wins() -> TestResult {
        let mut opts = options();
        opts.line_signs = BTreeMap::from([
            (
                0,
                LineSign {
                    before_color: Some(Rgba::RED),
                    ..sign("+", "*")
                },
            ),
            (
                1,
                LineSign {
                    after_color: Some(Rgba::BLUE),
                    ..sign("-", "~")
                },
            ),
        ]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(5, 2);
        gutter.draw_rows(&mut buffer, 0, 0, 5, 2, &Sources(vec![0, 1]), 0);

        assert_eq!(row_text(&buffer, 0), "+ 1* ");
        assert_eq!(row_text(&buffer, 1), "- 2~ ");
        assert_eq!(cell(&buffer, 0, 0)?.fg, Rgba::RED);
        assert_eq!(cell(&buffer, 3, 0)?.fg, FG);
        assert_eq!(cell(&buffer, 0, 1)?.fg, FG);
        assert_eq!(cell(&buffer, 3, 1)?.fg, Rgba::BLUE);
        assert_eq!(cell(&buffer, 2, 0)?.fg, FG);
        Ok(())
    }

    #[test]
    fn a_hidden_line_draws_its_signs_but_no_number() -> TestResult {
        let mut opts = options();
        opts.line_signs = BTreeMap::from([(0, sign(">", "<"))]);
        opts.hide_line_numbers = BTreeSet::from([0]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(5, 2);
        gutter.draw_rows(&mut buffer, 0, 0, 5, 2, &Sources(vec![0, 1]), 0);

        assert_eq!(row_text(&buffer, 0), ">  < ");
        assert_eq!(row_text(&buffer, 1), "  2  ");
        assert_eq!(cell(&buffer, 2, 0)?.bg, BG);
        Ok(())
    }

    #[test]
    fn a_gutter_line_color_fills_its_row_and_backs_the_number() -> TestResult {
        let green = Rgba::GREEN;
        let mut opts = options();
        opts.line_colors = BTreeMap::from([(
            1,
            LineColor::Config(LineColorConfig {
                gutter: Some(green),
                content: Some(Rgba::BLUE),
            }),
        )]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(5, 4);
        gutter.draw_rows(&mut buffer, 1, 0, 3, 4, &Sources(vec![0, 1, 1, 2]), 0);

        assert_eq!(row_text(&buffer, 1), "  2  ");
        let number = cell(&buffer, 2, 1)?;
        assert_eq!((number.fg, number.bg), (FG, green));
        assert_eq!(cell(&buffer, 1, 1)?.bg, green);
        assert_eq!(cell(&buffer, 3, 1)?.bg, green);
        // The wrapped row of the same line takes the color too.
        assert_eq!(cell(&buffer, 1, 2)?.bg, green);
        assert_eq!(cell(&buffer, 1, 0)?.bg, BG);
        assert_eq!(cell(&buffer, 0, 1)?.bg, Rgba::TRANSPARENT);
        assert_eq!(cell(&buffer, 4, 1)?.bg, Rgba::TRANSPARENT);
        Ok(())
    }

    #[test]
    fn a_number_that_would_start_left_of_the_before_column_is_skipped() -> TestResult {
        let mut opts = options();
        opts.line_signs = BTreeMap::from([(0, sign(">", ""))]);
        opts.line_numbers = BTreeMap::from([(0, 100), (1, 10)]);
        let gutter = LineNumberGutter::new(&opts);
        let mut buffer = OptimizedBuffer::new(4, 3);
        gutter.draw_rows(&mut buffer, 0, 0, 4, 3, &Sources(vec![0, 1, 2]), 0);

        // "100" would start at column 0 and "10" at column 1.
        assert_eq!(row_text(&buffer, 0), ">   ");
        assert_eq!(row_text(&buffer, 1), "    ");
        // "3" starts at column 2, the first one allowed.
        assert_eq!(row_text(&buffer, 2), "  3 ");
        assert_eq!(cell(&buffer, 2, 2)?.fg, FG);
        Ok(())
    }

    #[test]
    fn rows_past_the_last_source_are_left_alone() -> TestResult {
        // The default `bg` is transparent, so the gutter fill changes nothing.
        let gutter = LineNumberGutter::new(&LineNumberOptions {
            fg: FG,
            ..LineNumberOptions::default()
        });
        let mut buffer = OptimizedBuffer::new(3, 4);
        buffer.fill_rect(0, 0, 3, 4, Rgba::RED);
        for row in 0..4 {
            buffer.draw_text(0, row, "zzz", Style::fg(Rgba::WHITE));
        }
        gutter.draw_rows(&mut buffer, 0, 0, 3, 4, &Sources(vec![0, 1]), 0);

        assert_eq!(row_text(&buffer, 1), "z2z");
        assert_eq!(row_text(&buffer, 2), "zzz");
        assert_eq!(row_text(&buffer, 3), "zzz");
        let below = cell(&buffer, 1, 3)?;
        assert_eq!((below.fg, below.bg), (Rgba::WHITE, Rgba::RED));
        Ok(())
    }

    #[test]
    fn content_tint_fills_only_colored_rows_across_the_given_width() -> TestResult {
        let mut opts = options();
        opts.line_colors = BTreeMap::from([(
            1,
            LineColor::Config(LineColorConfig {
                gutter: None,
                content: Some(Rgba::BLUE),
            }),
        )]);
        let gutter = LineNumberGutter::new(&opts);
        let target = Sources(vec![0, 1, 1, 2]);
        let mut buffer = OptimizedBuffer::new(7, 4);
        gutter.draw_content_tint(&mut buffer, 2, 0, 3, 4, &target, 0);

        for row in 1..3 {
            for column in 2..5 {
                assert_eq!(cell(&buffer, column, row)?.bg, Rgba::BLUE);
            }
            assert_eq!(cell(&buffer, 1, row)?.bg, Rgba::TRANSPARENT);
            assert_eq!(cell(&buffer, 5, row)?.bg, Rgba::TRANSPARENT);
        }
        assert_eq!(cell(&buffer, 2, 0)?.bg, Rgba::TRANSPARENT);
        assert_eq!(cell(&buffer, 2, 3)?.bg, Rgba::TRANSPARENT);

        // Starting at visual row 2, the top row is the wrapped row of line 1.
        let mut scrolled = OptimizedBuffer::new(7, 2);
        gutter.draw_content_tint(&mut scrolled, 2, 0, 3, 2, &target, 2);
        assert_eq!(cell(&scrolled, 2, 0)?.bg, Rgba::BLUE);
        assert_eq!(cell(&scrolled, 2, 1)?.bg, Rgba::TRANSPARENT);
        Ok(())
    }

    #[test]
    fn content_tint_does_nothing_once_the_content_map_is_empty() -> TestResult {
        let mut opts = options();
        opts.line_colors = BTreeMap::from([(0, LineColor::Plain(Rgba::GREEN))]);
        let mut gutter = LineNumberGutter::new(&opts);
        let target = Sources(vec![0, 1]);
        let mut tinted = OptimizedBuffer::new(3, 2);
        gutter.draw_content_tint(&mut tinted, 0, 0, 3, 2, &target, 0);
        assert_ne!(cell(&tinted, 0, 0)?.bg, Rgba::TRANSPARENT);

        gutter.clear_all_line_colors();
        let mut buffer = OptimizedBuffer::new(3, 2);
        buffer.fill_rect(0, 0, 3, 2, Rgba::RED);
        gutter.draw_content_tint(&mut buffer, 0, 0, 3, 2, &target, 0);
        assert!(gutter.line_colors_content().is_empty());
        assert_eq!(cell(&buffer, 0, 0)?.bg, Rgba::RED);
        assert_eq!(cell(&buffer, 2, 1)?.bg, Rgba::RED);
        Ok(())
    }
}

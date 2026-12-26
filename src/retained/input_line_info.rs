//! The line info of [`TextareaRenderable`] and [`InputRenderable`].
//!
//! Port of upstream `lineInfo`, `lineCount`, `virtualLineCount`, `scrollY`
//! and `getLineSources` on `EditBufferRenderable`
//! (`src/renderables/EditBufferRenderable.ts` of `anomalyco/opentui`), which
//! read the renderable's editor view.
//!
//! Written difference from upstream: [`TextareaRenderable`] hands its size to
//! the editor only when it draws, so its rows wrap at the text width of the
//! last draw (see the [`LineInfoProvider`] impl of [`EditorView`]); before the
//! first draw its lines do not wrap. [`InputRenderable`] stays single-line
//! with wrapping disabled, so its editor always reports one source line and
//! one visual row.
//!
//! [`EditorView`]: crate::text::EditorView

use super::{InputRenderable, TextareaRenderable};
use crate::text::{LineColumnInfo, LineInfoProvider};

impl TextareaRenderable {
    /// The layout of every row in display columns (upstream `lineInfo`):
    /// start column, width, source line and wrap index of each row, and the
    /// width of the widest source line.
    ///
    /// The rows are those of the last draw, at its text width and in the
    /// current [`wrap_mode`](TextareaRenderable::wrap_mode). Before the first
    /// draw the lines do not wrap.
    #[must_use]
    pub fn line_info(&self) -> LineColumnInfo {
        LineInfoProvider::line_column_info(&*self.core.editor.borrow())
    }
}

/// The text area reports the layout of its editor, so a line-number gutter
/// can read it as upstream's `LineNumberRenderable` reads an edit buffer
/// renderable.
impl LineInfoProvider for TextareaRenderable {
    fn line_column_info(&self) -> LineColumnInfo {
        self.line_info()
    }

    fn line_count(&self) -> usize {
        self.core.line_count()
    }

    fn virtual_line_count(&self) -> usize {
        LineInfoProvider::virtual_line_count(&*self.core.editor.borrow())
    }

    /// The first visible row, as the last draw scrolled it to the cursor.
    fn scroll_y(&self) -> usize {
        usize::try_from(self.core.scroll_y()).unwrap_or(usize::MAX)
    }

    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        LineInfoProvider::line_sources(&*self.core.editor.borrow(), start_line, line_count)
    }
}

impl InputRenderable {
    /// The layout of the single row in display columns (upstream `lineInfo`):
    /// start column, width, source line and wrap index, and the width of the
    /// widest source line.
    ///
    /// A single-line input never wraps, so the result contains one row for
    /// source line `0` at start column `0` whose width is the unwrapped
    /// display width of the current value.
    #[must_use]
    pub fn line_info(&self) -> LineColumnInfo {
        LineInfoProvider::line_column_info(&*self.core.editor.borrow())
    }
}

/// The single-line input reports the layout of its editor, so a line-number
/// gutter can read it as upstream's `LineNumberRenderable` reads an edit
/// buffer renderable.
impl LineInfoProvider for InputRenderable {
    fn line_column_info(&self) -> LineColumnInfo {
        self.line_info()
    }

    fn line_count(&self) -> usize {
        self.core.line_count()
    }

    fn virtual_line_count(&self) -> usize {
        LineInfoProvider::virtual_line_count(&*self.core.editor.borrow())
    }

    /// The first visible row; always `0` for a single-line input.
    fn scroll_y(&self) -> usize {
        usize::try_from(self.core.scroll_y()).unwrap_or(usize::MAX)
    }

    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        LineInfoProvider::line_sources(&*self.core.editor.borrow(), start_line, line_count)
    }
}

#[cfg(test)]
mod tests {
    use super::{InputRenderable, LineInfoProvider};
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::retained::{
        InputOptions, LifecyclePass, LineNumberOptions, LineNumberRenderable, Renderable,
        RenderableOptions,
    };

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const PASS: LifecyclePass = LifecyclePass {
        frame_id: 1,
        delta_time: 0.0,
    };

    fn input_with(value: &str, width: u32) -> InputRenderable {
        InputRenderable::new(
            "input",
            RenderableOptions {
                width: Some(width),
                height: Some(1),
                ..RenderableOptions::default()
            },
            InputOptions {
                value: value.to_owned(),
                ..InputOptions::default()
            },
        )
    }

    fn row_range_text(buffer: &OptimizedBuffer, y: u32, from: u32, to: u32) -> String {
        (from..to)
            .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            })
            .collect()
    }

    #[test]
    fn input_line_info_reports_single_line_metrics_for_ascii_and_wide_cjk() {
        let mut input = input_with("hello world", 20);

        assert_eq!(input.line_count(), 1);
        assert_eq!(input.virtual_line_count(), 1);
        assert_eq!(input.scroll_y(), 0);
        assert_eq!(input.line_sources(0, 1), vec![0]);
        assert_eq!(input.line_sources(0, 4), vec![0]);
        assert_eq!(input.line_sources(1, 5), [] as [usize; 0]);
        assert_eq!(input.line_sources(0, 0), [] as [usize; 0]);

        let ascii_info = input.line_info();
        assert_eq!(ascii_info, input.line_column_info());
        assert_eq!(ascii_info.line_start_cols, vec![0]);
        assert_eq!(ascii_info.line_width_cols, vec![11]);
        assert_eq!(ascii_info.line_width_cols_max, 11);
        assert_eq!(ascii_info.line_sources, vec![0]);
        assert_eq!(ascii_info.line_wraps, vec![0]);

        // Two wide CJK characters (2 columns each) plus one ASCII character (1 column) = 5.
        // That differs from both the character count (3) and the UTF-8 byte length (7).
        input.set_text("你好a");
        let cjk_info = input.line_column_info();
        assert_eq!(cjk_info, input.line_info());
        assert_eq!(input.line_count(), 1);
        assert_eq!(input.virtual_line_count(), 1);
        assert_eq!(input.scroll_y(), 0);
        assert_eq!(cjk_info.line_start_cols, vec![0]);
        assert_eq!(cjk_info.line_width_cols, vec![5]);
        assert_eq!(cjk_info.line_width_cols_max, 5);
        assert_eq!(cjk_info.line_sources, vec![0]);
        assert_eq!(cjk_info.line_wraps, vec![0]);
        assert_ne!(
            cjk_info.line_width_cols,
            vec![3],
            "wide CJK text must measure display columns, not character count"
        );
        assert_ne!(
            cjk_info.line_width_cols,
            vec![7],
            "wide CJK text must measure display columns, not UTF-8 byte length"
        );

        input.set_text("");
        let empty_info = input.line_info();
        assert_eq!(input.line_count(), 1);
        assert_eq!(input.virtual_line_count(), 1);
        assert_eq!(empty_info.line_start_cols, vec![0]);
        assert_eq!(empty_info.line_width_cols, vec![0]);
        assert_eq!(empty_info.line_width_cols_max, 0);
        assert_eq!(empty_info.line_sources, vec![0]);
        assert_eq!(empty_info.line_wraps, vec![0]);
    }

    #[test]
    fn line_number_renderable_renders_gutter_for_input_renderable() -> TestResult {
        let input = input_with("hello", 20);
        let options = LineNumberOptions::default();
        let mut node = LineNumberRenderable::with_target("ln", input, options);
        node.state_mut().width = Some(20);
        node.state_mut().height = Some(2);
        node.on_lifecycle_pass(PASS);

        assert!(node.show_line_numbers());
        let target = node
            .target()
            .ok_or("line number node must keep its input")?;
        assert_eq!(target.state().left, 3);
        assert_eq!(target.state().width, Some(17));
        assert_eq!(target.line_sources(0, 1), vec![0]);
        assert_eq!(
            target.line_sources(1, 5),
            [] as [usize; 0],
            "out-of-range row request must return no source lines"
        );

        let mut buffer = OptimizedBuffer::new(20, 2);
        node.render(&mut buffer, 0.0);

        assert_eq!(row_range_text(&buffer, 0, 0, 3), " 1 ");
        assert_eq!(row_range_text(&buffer, 0, 3, 20).trim_end(), "hello");
        assert_eq!(
            row_range_text(&buffer, 1, 0, 20).trim_end(),
            "",
            "a single-line input must not paint a second gutter row"
        );

        // Negative control: hiding line numbers removes "1" and shifts input to column 0.
        node.set_show_line_numbers(false);
        let mut hidden = OptimizedBuffer::new(20, 2);
        node.render(&mut hidden, 0.0);
        assert!(!node.show_line_numbers());
        assert_eq!(row_range_text(&hidden, 0, 0, 20).trim_end(), "hello");
        Ok(())
    }

    #[test]
    fn input_stays_single_line_and_unwrapped_after_narrow_render() {
        let mut input = input_with("abcdefghij", 4);
        let mut buffer = OptimizedBuffer::new(4, 1);
        input.render(&mut buffer, 0.0);

        assert_eq!(input.line_count(), 1);
        assert_eq!(input.virtual_line_count(), 1);
        assert_eq!(input.scroll_y(), 0);
        assert_eq!(input.line_sources(0, 1), vec![0]);
        assert_eq!(input.line_sources(1, 5), [] as [usize; 0]);

        let info = input.line_info();
        assert_eq!(info.line_start_cols, vec![0]);
        assert_eq!(info.line_width_cols, vec![10]);
        assert_eq!(info.line_width_cols_max, 10);
        assert_eq!(info.line_sources, vec![0]);
        assert_eq!(info.line_wraps, vec![0]);

        assert_eq!(input.insert("\nXYZ"), 3);
        assert_eq!(input.plain_text(), "abcdefghijXYZ");
        assert_eq!(input.line_count(), 1);
        assert_eq!(input.virtual_line_count(), 1);
        assert_eq!(input.line_info().line_width_cols, vec![13]);
        assert_eq!(input.line_sources(1, 3), [] as [usize; 0]);
    }
}

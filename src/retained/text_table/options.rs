//! Options for a [`TextTableRenderable`](super::TextTableRenderable):
//! upstream `TextTableOptions`.

use crate::buffer::{Align, BorderStyle};
use crate::color::Rgba;
use crate::retained::base::RenderableOptions;
use crate::style::TextAttributes;
use crate::text::WrapMode;
use crate::text::table_width::{TextTableColumnFitter, TextTableColumnWidthMode};

use super::TextTableContent;

/// Options for a [`TextTableRenderable`](super::TextTableRenderable):
/// upstream `TextTableOptions`.
///
/// `#[non_exhaustive]`: start from [`TextTableOptions::default`] and set the
/// public fields or use the `with_*` methods. The legacy text-style fields of
/// [`RenderableOptions`] (`fg`, `bg`, `bold`, and the rest) do not apply to a
/// table; its colors and attributes are the fields below.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TextTableOptions {
    /// Shared retained options: id, position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// The cells, row by row. Default: empty.
    pub content: TextTableContent,
    /// How cell text wraps. Default: [`WrapMode::Word`].
    pub wrap_mode: WrapMode,
    /// How the columns are sized. Default: [`TextTableColumnWidthMode::Full`].
    pub column_width_mode: TextTableColumnWidthMode,
    /// How a table wider than its space shrinks. Default:
    /// [`TextTableColumnFitter::Proportional`].
    pub column_fitter: TextTableColumnFitter,
    /// Padding on all four sides of each cell, used where
    /// `cell_padding_x` or `cell_padding_y` is `None`. Default: 0.
    pub cell_padding: u32,
    /// Padding left and right of each cell's text.
    pub cell_padding_x: Option<u32>,
    /// Padding above and below each cell's text.
    pub cell_padding_y: Option<u32>,
    /// Blank cells between columns when there are no inner borders.
    /// Default: 0.
    pub column_gap: u32,
    /// Whether the border glyphs are drawn. Default: true.
    pub show_borders: bool,
    /// Whether border lines separate the rows and columns. Default: true.
    pub border: bool,
    /// Whether the frame around the table is drawn. `None` follows
    /// `border`.
    pub outer_border: Option<bool>,
    /// Whether the renderer's selection can select cell text. Default: true.
    pub selectable: bool,
    /// Background of selected text. `None` draws the selection inverted.
    pub selection_bg: Option<Rgba>,
    /// Foreground of selected text when `selection_bg` is set.
    pub selection_fg: Option<Rgba>,
    /// Border glyph set. Default: [`BorderStyle::Single`].
    pub border_style: BorderStyle,
    /// Border glyph color. Default: `#FFFFFF`.
    pub border_color: Rgba,
    /// Background of the border cells. Default: transparent.
    pub border_background_color: Rgba,
    /// Background of the whole box. Default: transparent.
    pub background_color: Rgba,
    /// Text color where a chunk has none. Default: `#FFFFFF`.
    pub fg: Rgba,
    /// Text background where a chunk has none. Default: transparent.
    pub bg: Rgba,
    /// Text attributes where a chunk has none. Default: none.
    pub attributes: TextAttributes,
    /// Horizontal alignment per column. Columns past the end default to
    /// [`Align::Start`]. Default: empty.
    pub column_alignments: Vec<Align>,
}

impl Default for TextTableOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            content: Vec::new(),
            wrap_mode: WrapMode::Word,
            column_width_mode: TextTableColumnWidthMode::Full,
            column_fitter: TextTableColumnFitter::Proportional,
            cell_padding: 0,
            cell_padding_x: None,
            cell_padding_y: None,
            column_gap: 0,
            show_borders: true,
            border: true,
            outer_border: None,
            selectable: true,
            selection_bg: None,
            selection_fg: None,
            border_style: BorderStyle::Single,
            border_color: Rgba::WHITE,
            border_background_color: Rgba::TRANSPARENT,
            background_color: Rgba::TRANSPARENT,
            fg: Rgba::WHITE,
            bg: Rgba::TRANSPARENT,
            attributes: TextAttributes::empty(),
            column_alignments: Vec::new(),
        }
    }
}

impl TextTableOptions {
    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the content.
    #[must_use]
    pub fn with_content(mut self, content: TextTableContent) -> Self {
        self.content = content;
        self
    }

    /// Set the wrap mode.
    #[must_use]
    pub fn with_wrap_mode(mut self, wrap_mode: WrapMode) -> Self {
        self.wrap_mode = wrap_mode;
        self
    }

    /// Set the column width mode.
    #[must_use]
    pub fn with_column_width_mode(mut self, mode: TextTableColumnWidthMode) -> Self {
        self.column_width_mode = mode;
        self
    }

    /// Set the column fitter.
    #[must_use]
    pub fn with_column_fitter(mut self, fitter: TextTableColumnFitter) -> Self {
        self.column_fitter = fitter;
        self
    }

    /// Set the padding on all four sides of each cell.
    #[must_use]
    pub fn with_cell_padding(mut self, padding: u32) -> Self {
        self.cell_padding = padding;
        self
    }

    /// Set whether border lines separate the rows and columns.
    #[must_use]
    pub fn with_border(mut self, border: bool) -> Self {
        self.border = border;
        self
    }

    /// Set the border glyph set.
    #[must_use]
    pub fn with_border_style(mut self, style: BorderStyle) -> Self {
        self.border_style = style;
        self
    }

    /// Set the per-column horizontal alignments.
    #[must_use]
    pub fn with_column_alignments(mut self, alignments: Vec<Align>) -> Self {
        self.column_alignments = alignments;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::retained::Renderable;
    use crate::retained::text_table::TextTableRenderable;
    use crate::text::TextChunk;

    fn cell(text: &str) -> Option<Vec<TextChunk>> {
        Some(vec![TextChunk {
            text: text.to_owned(),
            fg: None,
            bg: None,
            attributes: None,
            link: None,
        }])
    }

    fn row_chars(buf: &OptimizedBuffer, y: u32) -> String {
        let mut s = String::new();
        for x in 0..buf.width() {
            if let Some(c) = buf.get(x, y) {
                match c.content {
                    CellContent::Char(ch) => s.push(ch),
                    CellContent::Empty => s.push(' '),
                    CellContent::Continuation | CellContent::Grapheme(_) => {}
                }
            }
        }
        s
    }

    /// GH #85 (upstream PR #2112): `TextTableRenderable` aligns left, center,
    /// right, unmarked, short rows, wrapped lines, and wide CJK cells per column.
    #[test]
    fn text_table_column_alignments_handle_wrapped_short_and_wide_cells() {
        let mut table = TextTableRenderable::new(
            TextTableOptions::default()
                .with_renderable(RenderableOptions {
                    width: Some(25),
                    ..Default::default()
                })
                .with_border(true)
                .with_border_style(BorderStyle::Single)
                .with_wrap_mode(WrapMode::Word)
                .with_column_fitter(TextTableColumnFitter::Proportional)
                .with_cell_padding(0)
                .with_column_width_mode(TextTableColumnWidthMode::Content)
                .with_column_alignments(vec![Align::Start, Align::Center, Align::End])
                .with_content(vec![
                    vec![cell("LeftHdr"), cell("Center"), cell("RightHdr")],
                    vec![cell("a"), cell("b"), cell("c")],
                    vec![cell("short")],
                    vec![cell("x"), cell("日"), cell("語")],
                ]),
        );

        let mut buf = OptimizedBuffer::new(30, 12);
        table.render(&mut buf, 0.0);

        let col_of_char = |buf: &OptimizedBuffer, y: u32, target: char| -> Option<u32> {
            (0..buf.width())
                .find(|&x| buf.get(x, y).map(|c| c.content) == Some(CellContent::Char(target)))
        };
        let r_wide = row_chars(&buf, 7);

        let left_col = col_of_char(&buf, 1, 'L').unwrap_or(0);
        let center_col = col_of_char(&buf, 1, 'C').unwrap_or(0);
        let right_start = col_of_char(&buf, 1, 'R').unwrap_or(0);
        let right_end = right_start + "RightHdr".len() as u32;

        assert_eq!(col_of_char(&buf, 3, 'a'), Some(left_col));
        // "b" (width 1) in 6-wide "Center": spare = 5, pad = 2.
        assert_eq!(col_of_char(&buf, 3, 'b'), Some(center_col + 2));
        // "c" (width 1) in 8-wide "RightCol": right-aligned at right_end - 1.
        assert_eq!(col_of_char(&buf, 3, 'c'), Some(right_end - 1));
        // Wide CJK '語' (width 2) right-aligned in 8-wide "RightCol": starts at col right_end - 2.
        assert_eq!(
            buf.get(right_end - 2, 7).map(|c| c.content),
            Some(CellContent::Char('語')),
            "wide CJK must right-align by terminal cell width: {r_wide:?}"
        );
        // Wide CJK '日' (width 2) centered in 6-wide "Center": spare = 4, pad = 2.
        assert_eq!(
            buf.get(center_col + 2, 7).map(|c| c.content),
            Some(CellContent::Char('日')),
            "wide CJK must center by terminal cell width: {r_wide:?}"
        );

        // Negative control: switching column 2 alignment to Start moves 'c' flush left.
        table.set_column_alignments(vec![Align::Start, Align::Start, Align::Start]);
        let mut buf2 = OptimizedBuffer::new(30, 12);
        table.render(&mut buf2, 0.0);
        assert_eq!(col_of_char(&buf2, 3, 'c'), Some(right_start));
    }
}

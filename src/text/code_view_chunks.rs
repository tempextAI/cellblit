//! Drawing styled chunks in a [`CodeView`] in place of its tokens.
//!
//! Upstream `CodeRenderable` draws a `StyledText` built from chunks
//! (`renderables/Code.ts`, `startHighlight`). [`split_chunk_lines`] turns a
//! flat chunk list into lines, and [`CodeView::render_chunk_lines`] draws
//! those lines with the view's gutter, line numbers, diff marks, current-line
//! tint and diagnostics, exactly as [`CodeView::render`] draws them.
//!
//! In [`CodeView::render_chunk_lines`], rows follow the view's own lines: the
//! scroll range, the gutter and the line numbers come from the content the
//! view holds. A styled line past the view's last line is not drawn, and a
//! view line with no styled line draws empty. The crate-private
//! `render_mapped_chunk_lines` instead takes a source line for each styled
//! line, for lines that conceal removed; each row then shows the number,
//! marks and tints of its source line. The scroll range counts the
//! rendered lines the code renderable set on the view. Chunk links are not
//! drawn.

use super::CodeView;
use crate::OptimizedBuffer;
use crate::style::Style;
use crate::text::TextChunk;

/// Split chunks into lines at each `\n` in their text.
///
/// Lines follow [`str::lines`], which is how [`CodeView`] splits content: a
/// `\r` before a `\n` is dropped, and a final line ending does not start
/// another line. Each piece keeps its chunk's style. Empty pieces are
/// dropped, so a line may hold no chunks.
#[must_use]
pub fn split_chunk_lines(chunks: &[TextChunk]) -> Vec<Vec<TextChunk>> {
    let mut lines = Vec::new();
    let mut current: Vec<TextChunk> = Vec::new();
    let mut open = false;
    for chunk in chunks {
        let mut parts = chunk.text.split('\n').peekable();
        while let Some(part) = parts.next() {
            let ends_line = parts.peek().is_some();
            let part = if ends_line {
                part.strip_suffix('\r').unwrap_or(part)
            } else {
                part
            };
            if !part.is_empty() {
                current.push(TextChunk {
                    text: part.to_owned(),
                    ..chunk.clone()
                });
                open = true;
            }
            if ends_line {
                lines.push(std::mem::take(&mut current));
                open = false;
            }
        }
    }
    if open {
        lines.push(current);
    }
    lines
}

impl CodeView {
    /// Draw like [`CodeView::render`], but take each line's text and styles
    /// from `lines` instead of the view's tokens.
    ///
    /// `lines[i]` is drawn on view line `i`, usually from
    /// [`split_chunk_lines`]. Each chunk's colours and attributes are laid
    /// over the view's base style, as token styles are.
    pub fn render_chunk_lines(&self, buffer: &mut OptimizedBuffer, lines: &[Vec<TextChunk>]) {
        self.render_rows(buffer, Some(lines), None);
    }

    /// Draw like [`CodeView::render_chunk_lines`], but draw `lines[r]` with
    /// the gutter number, diff mark, tint and diagnostics of source line
    /// `sources[r]`, and draw only as many rows as `sources` holds. Used when
    /// conceal dropped source lines from the styled lines. Wrapped drawing
    /// lays out the rendered lines set on the view, with their sources.
    pub(crate) fn render_mapped_chunk_lines(
        &self,
        buffer: &mut OptimizedBuffer,
        lines: &[Vec<TextChunk>],
        sources: &[usize],
    ) {
        self.render_rows(buffer, Some(lines), Some(sources));
    }

    /// Draw one line of styled chunks starting at column `x`. Returns the
    /// column after the last drawn cell.
    pub(super) fn render_chunk_line(
        &self,
        buffer: &mut OptimizedBuffer,
        line: Option<&Vec<TextChunk>>,
        x: u32,
        y: u32,
    ) -> u32 {
        let base = self.base_style();
        let mut col = x;
        for chunk in line.map_or(&[][..], Vec::as_slice) {
            let style = base.merge(Style {
                fg: chunk.fg,
                bg: chunk.bg,
                attributes: chunk.attributes.unwrap_or_default(),
            });
            let width = self.draw_code_text(buffer, (x, col), y, &chunk.text, style);
            col = col.saturating_add(width);
        }
        col
    }
}

//! The rendered-line to source-line map for concealed lines in
//! [`CodeRenderable`].
//!
//! Port of upstream `getMergedConcealLineRanges` and
//! `getConcealLinesSourceMap` on `CodeRenderable` (`src/renderables/Code.ts`
//! of `anomalyco/opentui`). With conceal on, a highlight that sets
//! `meta.conceal_lines` and conceals to empty text drops its line from the
//! drawn chunks. The map gives the source line of each rendered line, so the
//! rows below keep their own line numbers, diff marks and tints, and
//! [`line_info`](CodeRenderable::line_info) reports source lines. As upstream
//! does, the map is not built while a chunk callback is set, because the
//! callback can rewrite the text.
//!
//! Offsets are bytes, as in [`SimpleHighlight`]; upstream counts UTF-16 code
//! units. The two agree only for ASCII.
//!
//! The renderable hands the text of each rendered line and its source line
//! to the view, which lays them out in place of its own lines, as upstream
//! lays out the rendered text. So the row counts follow the drawn rows: the
//! view's scroll range, `max_scroll_y`, `scroll_height`,
//! `virtual_line_count`, `measure` and the line info count the rendered
//! rows. With a wrap mode set, the rendered lines wrap at the content width;
//! the first row of each draws its source line's gutter and a continuation
//! row draws a blank gutter with the line's tint. As upstream counts the
//! lines of its text buffer, which holds the rendered text, the
//! `line_count` of the text-buffer and line-info traits is the rendered
//! line count in every wrap mode. The inherent
//! [`CodeRenderable::line_count`] still counts source lines.

use super::CodeRenderable;
use crate::buffer::OptimizedBuffer;
use crate::retained::code_highlight::SimpleHighlight;
use crate::text::{CodeView, TextChunk};

impl CodeRenderable {
    /// The drawn chunk lines and the source line of each, when chunks are
    /// drawn and a conceal map exists.
    fn mapped_chunk_lines(&self) -> Option<(&[Vec<TextChunk>], &[usize])> {
        let lines = self.chunk_lines.as_deref()?;
        let sources = self.rendered_line_sources.as_deref()?;
        Some((lines, sources))
    }

    /// The number of rendered lines while a conceal map is stored, or
    /// `None`: the length of the map. Without wrapping each rendered line
    /// is one drawn row.
    pub(super) fn mapped_line_count(&self) -> Option<usize> {
        self.rendered_line_sources.as_ref().map(Vec::len)
    }

    /// Hand the rendered lines of the conceal map to the view: the text of
    /// each chunk line and its source line. The view lays them out, so
    /// wrapping, the scroll range and the line info follow the rendered
    /// lines, as upstream lays out the rendered text.
    pub(super) fn sync_rendered_rows(&mut self) {
        let lines = self.rendered_line_sources.as_ref().map(|sources| {
            let chunk_lines = self.chunk_lines.as_deref().unwrap_or(&[]);
            let texts = (0..sources.len())
                .map(|rendered| {
                    chunk_lines.get(rendered).map_or_default(|line| {
                        line.iter()
                            .map(|chunk| chunk.text.as_str())
                            .collect::<String>()
                    })
                })
                .collect();
            (texts, sources.clone())
        });
        self.view.get_mut().set_rendered_lines(lines);
    }

    /// Draw the chunk lines or the tokens into `view`. With a conceal map,
    /// each rendered line is drawn with its source line's gutter.
    pub(super) fn draw_lines(&self, view: &CodeView, buffer: &mut OptimizedBuffer) {
        match (&self.chunk_lines, self.mapped_chunk_lines()) {
            (_, Some((lines, sources))) => view.render_mapped_chunk_lines(buffer, lines, sources),
            (Some(lines), None) => view.render_chunk_lines(buffer, lines),
            (None, None) => view.render(buffer),
        }
    }
}

/// Upstream `isIdentityLineSources`: every entry equals its index.
fn is_identity(sources: &[usize]) -> bool {
    sources
        .iter()
        .enumerate()
        .all(|(index, &line)| index == line)
}

/// Upstream `getMergedConcealLineRanges`: the byte ranges of highlights that
/// set `meta.conceal_lines` and conceal to empty text, sorted by start, with
/// overlapping or touching ranges merged.
///
/// Empty conceal text is `meta.conceal` set to `""`, or `meta.conceal` absent
/// with group `conceal` or a group starting with `conceal.`.
pub(super) fn merged_conceal_line_ranges(highlights: &[SimpleHighlight]) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = highlights
        .iter()
        .filter(|highlight| {
            highlight.meta.as_ref().is_some_and(|meta| {
                meta.conceal_lines.is_some()
                    && meta.conceal.as_deref().map_or_else(
                        || highlight.group == "conceal" || highlight.group.starts_with("conceal."),
                        str::is_empty,
                    )
            })
        })
        .map(|highlight| (highlight.start, highlight.end))
        .collect();
    if ranges.len() <= 1 {
        return ranges;
    }
    // Overlapping ranges must collapse before the line-by-line mapping.
    ranges.sort_by_key(|range| range.0);
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for next in ranges {
        match merged.last_mut() {
            Some(current) if next.0 <= current.1 => current.1 = current.1.max(next.1),
            _ => merged.push(next),
        }
    }
    merged
}

/// Upstream `getConcealLinesSourceMap`: the source line of each rendered line
/// of `content` once the conceal-lines highlights drop their lines.
///
/// `None` when conceal is off, the content is empty, no highlight conceals a
/// line, or every rendered line is its own source line.
pub(super) fn conceal_lines_source_map(
    content: &str,
    highlights: &[SimpleHighlight],
    conceal: bool,
) -> Option<Vec<usize>> {
    if !conceal || content.is_empty() {
        return None;
    }
    let ranges = merged_conceal_line_ranges(highlights);
    if ranges.is_empty() {
        return None;
    }

    let mut sources: Vec<usize> = Vec::new();
    // Until visible text is drawn, a rendered line can still map to a later
    // collapsed source line.
    let mut current_has_text = false;
    let mut range_index = 0;
    let mut line_start = 0;
    // One pass per source line; the loop ends at the last line.
    for source_line in 0..=content.len() {
        let newline = content[line_start..]
            .find('\n')
            .map(|offset| line_start + offset);
        let line_end = newline.unwrap_or(content.len());

        while range_index < ranges.len() && ranges[range_index].1 <= line_start {
            range_index += 1;
        }
        let range = ranges.get(range_index);
        let fully_concealed = range.is_some_and(|&(start, end)| {
            line_end > line_start && start <= line_start && end >= line_end
        });
        let break_concealed = newline.is_some_and(|offset| {
            range.is_some_and(|&(start, end)| start <= offset && end >= offset)
        });

        if !fully_concealed || !break_concealed {
            let has_text = line_end > line_start && !fully_concealed;
            if has_text || newline.is_some() || !fully_concealed {
                match sources.last_mut() {
                    None => sources.push(source_line),
                    Some(last) if !current_has_text => *last = source_line,
                    Some(_) => {}
                }
                if has_text {
                    current_has_text = true;
                }
            }
            if newline.is_some() && !break_concealed {
                sources.push(source_line + 1);
                current_has_text = false;
            }
        }

        match newline {
            Some(offset) => line_start = offset + 1,
            None => break,
        }
    }

    if sources.is_empty() || is_identity(&sources) {
        None
    } else {
        Some(sources)
    }
}

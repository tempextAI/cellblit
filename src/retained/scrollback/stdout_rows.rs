use std::io::Write;

use crate::ansi::AnsiWriter;
use crate::buffer::OptimizedBuffer;
use crate::cell::{CellColorIntent, CellContent};
use crate::retained::base::{Renderable, RenderableOptions, RootRenderable};
use crate::retained::text::TextRenderable;
use crate::unicode::split_graphemes_with_widths;

use super::{ScrollbackCommit, captured_stdout_commit_bytes, captured_stdout_row_bytes};

/// One row of captured host stdout, with whether it ended in a newline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StdoutRow {
    /// The row's text, control characters already resolved.
    pub line: String,
    /// Whether the row ended with `\n`.
    pub trailing_newline: bool,
}

/// The payload width of each row of `snapshot`, trailing blanks trimmed.
///
/// Scanning starts at `row_columns` and walks left past every empty cell,
/// stopping at the first cell that carries content or continues a wide
/// character.
/// Trimming matters because a commit is appended, not painted into a fixed
/// grid: emitting a row's full buffer width would pad every line with spaces
/// that the terminal then keeps in its history.
///
/// A trailing continuation cell is counted: it belongs to the wide character
/// before it, so a row ending in one measures the character's full width.
/// Trimming it made the next inline commit start one column early and
/// overwrite the character's second half, and a row that filled the width
/// lost its wrap (upstream f813c7a1, #1597).
#[must_use]
pub fn snapshot_row_widths(snapshot: &OptimizedBuffer, row_columns: u32) -> Vec<u32> {
    let limit = row_columns.min(snapshot.width());
    let mut widths = Vec::with_capacity(snapshot.height() as usize);

    for y in 0..snapshot.height() {
        let mut x = limit;
        while x > 0 {
            let blank = snapshot
                .get(x - 1, y)
                .is_none_or(|cell| matches!(cell.content, CellContent::Empty));
            if blank {
                x -= 1;
            } else {
                break;
            }
        }
        widths.push(x);
    }

    widths
}

/// Where the cursor lands after writing `columns` cells starting at
/// `tail_column` in a terminal `width` cells wide.
///
/// The loop exists rather than a modulo because the terminal's own wrap is
/// what is being modeled: a write that exactly fills the last column leaves
/// the cursor *at* the right edge, not on the next row, and only a further
/// write moves it down.
#[must_use]
pub fn advance_tail_column(tail_column: u32, columns: u32, width: u32) -> u32 {
    if columns == 0 {
        return tail_column;
    }

    let mut tail = tail_column;
    let mut remaining = columns;

    while remaining > 0 {
        if tail >= width {
            tail = 0;
        }

        let step = remaining.min(width.saturating_sub(tail));
        tail += step;
        remaining -= step;

        if remaining > 0 && tail >= width {
            tail = 0;
        }
    }

    tail
}

/// The tail column after `commit` is emitted, starting from `initial`.
///
/// This is pure arithmetic over the commit's trimmed row widths and its
/// newline intent — no terminal is touched — which is what lets the renderer
/// answer [`ScrollbackRenderContext::tail_column`](super::ScrollbackRenderContext::tail_column) for commits that are still
/// queued.
#[must_use]
pub fn tail_column_after_commit(commit: &ScrollbackCommit, initial: u32, width: u32) -> u32 {
    let mut tail = initial;

    if commit.start_on_new_line && tail > 0 {
        tail = 0;
    }

    let row_widths = commit.row_widths();
    let last = row_widths.len().saturating_sub(1);
    for (index, row_width) in row_widths.iter().enumerate() {
        tail = advance_tail_column(tail, *row_width, width);
        if index < last || commit.trailing_newline {
            tail = 0;
        }
    }

    tail
}

/// Split captured host stdout into rows.
///
/// Captured stdout is an arbitrary byte stream, but a commit is row-shaped, so
/// ANSI escape sequences (SGR, OSC, etc.; upstream PR #1902) and control
/// characters are resolved here rather than left for the emitter. `\n` ends a
/// row and marks its newline intent. `\r` *restarts* the row it is in,
/// discarding what was written before it, so that a progress bar or spinner
/// redrawing itself in place does not accumulate its own history one stale
/// prefix at a time.
#[must_use]
pub fn split_stdout_rows(text: &str) -> Vec<StdoutRow> {
    let clean = crate::ansi::strip_ansi_sequences(text);
    let mut rows = Vec::new();
    let mut current = String::new();

    for ch in clean.chars() {
        match ch {
            '\r' => current.clear(),
            '\n' => {
                rows.push(StdoutRow {
                    line: std::mem::take(&mut current),
                    trailing_newline: true,
                });
            }
            _ => current.push(ch),
        }
    }

    if !current.is_empty() {
        rows.push(StdoutRow {
            line: current,
            trailing_newline: false,
        });
    }

    rows
}

/// Render one captured stdout row into a commit.
///
/// The row is rendered through [`TextRenderable`] rather than copied as text,
/// so captured output goes through the same shaping path as everything else
/// and a commit has one shape regardless of its source.
///
/// Row length is counted in display cells, as upstream does, so a row of wide
/// characters commits a buffer wide enough for every glyph. A row wider than
/// `width` is cut at the last whole grapheme that fits.
#[must_use]
pub fn stdout_snapshot_commit(line: &str, trailing_newline: bool, width: u32) -> ScrollbackCommit {
    stdout_snapshot_commit_with_width_method(
        line,
        trailing_newline,
        width,
        crate::unicode::width_method(),
    )
}

/// [`stdout_snapshot_commit`] measured and rendered under an explicit
/// [`WidthMethod`](crate::unicode::WidthMethod) (upstream PR #1929).
pub fn stdout_snapshot_commit_with_width_method(
    line: &str,
    trailing_newline: bool,
    width: u32,
    width_method: crate::unicode::WidthMethod,
) -> ScrollbackCommit {
    crate::unicode::with_width_method(width_method, || {
        let max_width = width.max(1) as usize;
        let mut row_columns = 0;
        let mut rendered = String::with_capacity(line.len().min(max_width.saturating_mul(4)));
        for (grapheme, cells) in split_graphemes_with_widths(line) {
            if row_columns + cells > max_width {
                break;
            }
            rendered.push_str(grapheme);
            row_columns += cells;
        }
        let buffer_width = (row_columns as u32).max(1);

        let mut buffer = OptimizedBuffer::new(buffer_width, 1).with_id("captured-stdout-snapshot");
        let mut root = RootRenderable::new("captured-stdout-snapshot");
        let mut text = TextRenderable::new(
            "captured-stdout-snapshot",
            rendered,
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(buffer_width),
                height: Some(1),
                ..RenderableOptions::default()
            },
        );
        text.on_width_method_changed(width_method);
        root.add(Box::new(text));
        root.render_recursive(&mut buffer, 0.0);
        // Captured stdout is plain text and must use the terminal's default
        // foreground rather than literal white so it stays visible on light
        // terminals (upstream PR #2289).
        for x in 0..buffer_width {
            if let Some(cell) = buffer.get_mut(x, 0) {
                cell.fg_intent = CellColorIntent::Default;
            }
        }

        ScrollbackCommit::new(
            buffer,
            Some(row_columns as u32),
            Some(false),
            Some(trailing_newline),
        )
    })
}

/// Turn captured host stdout into width-bounded row commits.
///
/// Each commit maps to one append step, so a burst of output stays a sequence
/// of small deterministic writes instead of one large one. A row longer than
/// the terminal is chunked, and only the final chunk carries the row's newline
/// intent — otherwise a wrapped line would gain a hard break it never had.
/// An empty row still produces a commit, because a bare newline is output.
#[must_use]
pub fn stdout_snapshot_commits(text: &str, width: u32) -> Vec<ScrollbackCommit> {
    stdout_snapshot_commits_at(text, width, 0)
}

/// Columns between tab stops in captured stdout, as upstream's `STDOUT_TAB_WIDTH`.
const STDOUT_TAB_WIDTH: usize = 8;

/// [`stdout_snapshot_commits`] for a write that continues the terminal row at
/// `tail_column`.
///
/// Rows are cut in display cells where the terminal row ends, not at the
/// width of the write, so the first chunk only gets the cells left after the
/// tail column (upstream 74a273e5, #1617). A grapheme that would cross the
/// right edge starts a new row; the chunk before it is padded with spaces to
/// the edge, so the predicted tail column wraps where the terminal does. A
/// tab expands to spaces up to the next stop of eight columns, counted from
/// the start of the terminal row, and never past the last column.
pub fn stdout_snapshot_commits_at(
    text: &str,
    width: u32,
    tail_column: u32,
) -> Vec<ScrollbackCommit> {
    stdout_snapshot_commits_at_with_width_method(
        text,
        width,
        tail_column,
        crate::unicode::width_method(),
    )
}

/// Pre-painted terminal-width chunk produced from captured stdout so excess
/// rows of a huge single write can be cut before allocating cell buffers
/// (GH #47 / upstream PR #1856).
#[derive(Clone, Debug)]
pub struct StdoutRowChunk {
    pub(crate) text: String,
    pub(crate) row_columns: u32,
    pub(crate) trailing_newline: bool,
}

impl StdoutRowChunk {
    pub(crate) fn accounted_bytes(&self) -> usize {
        captured_stdout_row_bytes(self.row_columns)
    }

    pub(crate) fn paint(
        &self,
        width: u32,
        width_method: crate::unicode::WidthMethod,
    ) -> (ScrollbackCommit, usize) {
        let commit = stdout_snapshot_commit_with_width_method(
            &self.text,
            self.trailing_newline,
            width,
            width_method,
        );
        let bytes = captured_stdout_commit_bytes(&commit);
        (commit, bytes)
    }
}

/// Chunk captured stdout into terminal-width rows without painting cell buffers.
pub fn stdout_row_chunks_at_with_width_method(
    text: &str,
    width: u32,
    tail_column: u32,
    width_method: crate::unicode::WidthMethod,
) -> Vec<StdoutRowChunk> {
    if text.is_empty() {
        return Vec::new();
    }

    crate::unicode::with_width_method(width_method, || {
        let width = width.max(1) as usize;
        // A tail at the right edge wraps before the next cell, so it starts a full row.
        let mut start = if (tail_column as usize) < width {
            tail_column as usize
        } else {
            0
        };
        let rows = split_stdout_rows(text);
        let mut chunks = Vec::with_capacity(rows.len());

        for row in rows {
            let mut chunk = String::with_capacity(row.line.len().min(width.saturating_mul(4)));
            let mut cells = 0;
            for (segment, segment_cells) in split_graphemes_with_widths(&row.line) {
                let column = start + cells;
                // A tab advances to the next stop counted from the start of the
                // terminal row, as in a terminal, and stops at the last column
                // (upstream 74a273e5, #1617).
                let tab;
                let (grapheme, grapheme_cells) = if segment == "\t" {
                    let tab_cells = (STDOUT_TAB_WIDTH - column % STDOUT_TAB_WIDTH)
                        .min(width.saturating_sub(1).saturating_sub(column));
                    tab = " ".repeat(tab_cells);
                    (tab.as_str(), tab_cells)
                } else {
                    (segment, segment_cells)
                };
                if column > 0 && column + grapheme_cells > width {
                    let padding = width.saturating_sub(column);
                    chunk.extend(std::iter::repeat_n(' ', padding));
                    let chunk_cols = (cells + padding).min(width) as u32;
                    chunks.push(StdoutRowChunk {
                        text: std::mem::take(&mut chunk),
                        row_columns: chunk_cols,
                        trailing_newline: false,
                    });
                    cells = 0;
                    start = 0;
                }
                chunk.push_str(grapheme);
                cells += grapheme_cells;
            }
            let chunk_cols = cells.min(width) as u32;
            chunks.push(StdoutRowChunk {
                text: chunk,
                row_columns: chunk_cols,
                trailing_newline: row.trailing_newline,
            });
            start = if row.trailing_newline {
                0
            } else {
                start + cells
            };
        }

        chunks
    })
}

/// Build the `[N lines dropped]` placeholder commit for dropped captured stdout
/// rows (GH #47 / upstream PR #1856).
pub fn dropped_lines_marker_commit(
    dropped: u64,
    width: u32,
    width_method: crate::unicode::WidthMethod,
) -> (ScrollbackCommit, usize) {
    let label = format!("[{dropped} lines dropped]");
    let mut commit = stdout_snapshot_commit_with_width_method(&label, true, width, width_method);
    commit.start_on_new_line = true;
    let bytes = captured_stdout_commit_bytes(&commit);
    (commit, bytes)
}

/// [`stdout_snapshot_commits_at`] measured and painted under an explicit
/// [`WidthMethod`](crate::unicode::WidthMethod) (upstream PR #1929).
pub fn stdout_snapshot_commits_at_with_width_method(
    text: &str,
    width: u32,
    tail_column: u32,
    width_method: crate::unicode::WidthMethod,
) -> Vec<ScrollbackCommit> {
    stdout_row_chunks_at_with_width_method(text, width, tail_column, width_method)
        .into_iter()
        .map(|chunk| chunk.paint(width, width_method).0)
        .collect()
}

/// Predict the tail column after writing an unfinished captured stdout line
/// starting at `tail_column` under `width_method`.
pub fn tail_column_after_stdout_line(
    line: &str,
    tail_column: u32,
    width: u32,
    width_method: crate::unicode::WidthMethod,
) -> u32 {
    if line.is_empty() {
        return tail_column;
    }
    let clean = crate::ansi::strip_ansi_sequences(line);
    if clean.is_empty() {
        return tail_column;
    }
    let width_usize = width.max(1) as usize;
    let mut column = tail_column as usize;
    crate::unicode::with_width_method(width_method, || {
        for (segment, segment_cells) in split_graphemes_with_widths(&clean) {
            let effective_col = if column < width_usize { column } else { 0 };
            let grapheme_cells = if segment == "\t" {
                (STDOUT_TAB_WIDTH - effective_col % STDOUT_TAB_WIDTH)
                    .min(width_usize.saturating_sub(1).saturating_sub(effective_col))
            } else {
                segment_cells
            };
            if grapheme_cells == 0 || grapheme_cells > width_usize {
                continue;
            }
            if column >= width_usize {
                column = 0;
            }
            if column > 0 && column + grapheme_cells > width_usize {
                column = 0;
            }
            column =
                advance_tail_column(column as u32, grapheme_cells as u32, width.max(1)) as usize;
        }
    });
    column as u32
}

/// Emit one commit through `writer`, returning the new tail column.
///
/// Cells are written one at a time through [`AnsiWriter::write_cell`], so
/// color, attributes, and hyperlink state survive the trip into scrollback —
/// the terminal's history keeps the styling the live region had. Rows are
/// trimmed to their payload width first, so no row pads its own history with
/// trailing spaces.
///
/// The writer's style state is reset after the commit. Without that, the last
/// cell's color would bleed into whatever the footer draws next, and the
/// footer is repainted immediately after an append.
pub fn write_commit<W: Write>(
    writer: &mut AnsiWriter<W>,
    commit: &ScrollbackCommit,
    tail_column: u32,
    width: u32,
) -> u32 {
    let mut tail = tail_column;

    if commit.start_on_new_line && tail > 0 {
        writer.write_str("\r\n");
        tail = 0;
    }

    let row_widths = commit.row_widths();
    let last = row_widths.len().saturating_sub(1);

    for (y, row_width) in row_widths.iter().enumerate() {
        for x in 0..*row_width {
            if let Some(cell) = commit.snapshot.get(x, y as u32) {
                writer.write_cell(cell);
            }
        }

        tail = advance_tail_column(tail, *row_width, width);
        if y < last || commit.trailing_newline {
            writer.write_str("\r\n");
            tail = 0;
        }
    }

    writer.reset();
    tail
}

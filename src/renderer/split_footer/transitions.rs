//! Changes to a split footer after it is placed: a new height, the replay
//! reset, and leaving the mode before a resize's cursor report is read.
//!
//! # Changing the height
//!
//! A new footer height takes effect on the next frame, after any cursor
//! report a resize asked for has placed the footer, so the state keeps both
//! heights: the requested one, which the buffers take at once, and the one
//! the footer on screen was placed with. Several changes before a frame count
//! as one, from the height on screen to the last height set. A shorter footer
//! keeps its first row, so the output row stays where it is, and the rows it
//! gives up are erased one at a time with `EL 2`, as upstream erases them. A
//! taller footer that still fits below its first row keeps that row too. One
//! that does not fit scrolls the screen up by the rows it lacks, with
//! newlines on the last row, so the output above moves into the terminal's
//! scrollback instead of being covered. Upstream does the same, with `CSI n S`
//! for the scroll (`renderer.ts:2836-2945`, `renderer.zig:833-875`).
//!
//! Two cases differ from upstream. Upstream keeps the scroll when a footer is
//! grown and shrunk back before a frame, which here is no change at all. And
//! a footer that filled the screen from its first row and is made shorter
//! goes to the bottom of the screen here, where an append has a row above it
//! to land on; upstream puts it directly below the output rows it counts on
//! screen (`renderer.ts:2893-2903`).
//!
//! A footer as tall as the screen borrows a two-row scroll region at the top of
//! the screen (`ESC[1;2r`), writes appended rows there, scrolls them out with
//! `ESC D`, resets the region, and repaints the footer so committed rows still
//! reach the terminal's scrollback (upstream `#1618`).
//!
//! # Replay reset
//!
//! [`reset_for_replay`](SplitFooter::reset_for_replay) is for an
//! application that clears the screen and writes its whole output again, as
//! upstream's `resetSplitFooterForReplay` does (`renderer.ts:2280-2306`): the
//! footer's rows are erased, the scroll region and attributes are reset, the
//! screen is erased and, on request, the terminal's scrollback too, and the
//! footer starts over at the top of the empty screen. Upstream puts the
//! footer on the first row and writes the first append over it; here the
//! footer goes on the second row and the first row is the output row, as on
//! a screen whose cursor was at the top when the renderer started (see
//! [`place`](SplitFooter::place)). After the first appended line the two
//! agree. The reset leaves the cursor on the footer's last row, where a frame
//! leaves it, so that a resize before the next frame finds the footer where
//! it expects.
//!
//! # Leaving the mode before a resize's cursor report is read
//!
//! A resize of a footer above the bottom of the screen asks the terminal
//! where the cursor is, because only the terminal knows how many rows it
//! moved. Leaving split-footer mode before the reply is read cannot erase the
//! footer where the resize guessed it is: a terminal that brought rows back
//! from its history has put output there. The cursor still says where the
//! footer is, though, so the erase moves relative to it
//! ([`exit_relative_to_cursor`](SplitFooter::exit_relative_to_cursor)).

use std::fmt::Write as _;
use std::io::Write;

use super::{OptimizedBuffer, Relocation, SplitFooter};
use crate::ansi::{AnsiWriter, sequences};

/// Reset the scroll region and leave the cursor where it is: setting the
/// region homes the cursor, so it is saved first and restored after.
const RESET_SCROLL_REGION_IN_PLACE: &str = "\x1b7\x1b[r\x1b8";

impl SplitFooter {
    /// Ask for a footer `requested_height` rows tall from the next frame on.
    ///
    /// Before the first frame nothing is on screen and the height simply
    /// replaces the old one. After it, the next frame moves the footer from
    /// the height on screen to this one (see the module documentation).
    pub(in crate::renderer) fn set_requested_height(&mut self, requested_height: u32) {
        debug_assert!(
            requested_height > 0,
            "footer height is validated by the caller"
        );
        self.requested_height = requested_height;
        if self.top.is_none() {
            self.placed_height = requested_height;
        }
    }

    /// Whether the next frame changes the footer's height on screen.
    pub(super) fn height_changes(&self) -> bool {
        self.top.is_some() && self.placed_rows() != self.height()
    }

    /// Place the footer from the cursor report a resize asked for, when it
    /// has been read and no frame has used it yet, for a write that does not
    /// wait for it. Without the report the resize's own placement stands.
    pub(super) fn relocate_from_read_report(&mut self) {
        if self.seed.is_some()
            && let Some(relocation) = self.relocation.take()
            && let Some((_, row)) = self.seed.take()
        {
            self.relocate(relocation, row);
        }
    }

    /// Move a footer whose first row is `top` from the height it was placed
    /// with to the requested height, and return its first row afterward.
    ///
    /// A shorter footer keeps its first row and erases the rows it gave up,
    /// unless it filled the screen down from row 0: then nothing above it is
    /// on screen to stay next to, and it goes to the bottom of the screen,
    /// where an append has a row to land on, and the rows above it are
    /// erased; upstream puts it directly below the output rows it counts on
    /// screen. Each row is erased on its own (`EL 2`), as upstream's
    /// `clearStaleSplitSurfaceRows` does: an erase to the end of the screen
    /// from row 0 is a full clear to tmux, which copies the screen, footer
    /// and all, into its history first.
    ///
    /// A taller footer keeps its first row when it still fits below it.
    /// Otherwise newlines on the last row scroll the screen up by the rows it
    /// lacks, so the output above goes into the terminal's scrollback, and
    /// the footer starts at the bottom. The frame repaints every footer cell
    /// after this, so the rows a footer keeps or takes need no erase.
    pub(super) fn change_height<W: Write>(&mut self, writer: &mut AnsiWriter<W>, top: u32) -> u32 {
        let old_rows = self.placed_rows();
        self.placed_height = self.requested_height;
        let rows = self.height();
        if rows == old_rows {
            return top;
        }
        let pinned = self.pinned_top();
        if rows < old_rows {
            let new_top = if top == 0 { pinned } else { top };
            let new_end = new_top.saturating_add(rows);
            let old_end = top.saturating_add(old_rows).min(self.terminal_height);
            for row in top..old_end {
                if row < new_top || row >= new_end {
                    write_cursor_position(writer, row, 0);
                    writer.write_str(sequences::CLEAR_LINE);
                }
            }
            return new_top;
        }
        if top <= pinned {
            return top;
        }
        write_cursor_position(writer, self.terminal_height.saturating_sub(1), 0);
        for _ in pinned..top {
            writer.write_str("\n");
        }
        pinned
    }

    /// Start over on an empty screen, and return the bytes that empty it:
    /// the scroll region and attributes reset, the cursor home, the screen
    /// erased, the terminal's scrollback erased too when `clear_saved_lines`
    /// is set, and the cursor home again. Upstream writes the same bytes
    /// (`renderer.ts:2297-2304`).
    ///
    /// When `footer_rows_known` is set (see
    /// [`footer_rows_known`](Self::footer_rows_known), read before the
    /// caller wrote the queued rows), the footer's rows are erased before
    /// those bytes, each on its own (`EL 2`). A terminal that moves the
    /// erased screen into its scrollback, as tmux does by default
    /// (`scroll-on-clear`), then keeps the output there and not a copy of
    /// the footer; upstream leaves the footer on screen for the erase (tmux
    /// run, 2026-10-07). An erase to the end of the screen would be a full
    /// clear to tmux when the footer starts on row 0. While a resize waits
    /// for a cursor report that has not been read, the footer's rows are
    /// not known and nothing is erased before the upstream bytes, which
    /// could otherwise erase output that tmux brought back from its history.
    ///
    /// After them the cursor goes to the start of the footer's last row,
    /// where every frame leaves it ([`park_row`](Self::park_row)). Nothing is
    /// drawn there yet, but a resize before the next frame finds the cursor
    /// where it expects: on a terminal that brings rows back from its
    /// history, the cursor report it asks for then moves the footer down
    /// with them.
    ///
    /// Rows still queued are dropped; the caller writes them first. A cursor
    /// report that the first frame or a resize was waiting for is no longer
    /// needed: the footer goes on the second row, below an empty output row,
    /// or on the first when it fills the screen.
    pub(in crate::renderer) fn reset_for_replay(
        &mut self,
        clear_saved_lines: bool,
        footer_rows_known: bool,
    ) -> Vec<u8> {
        self.commit_pending_rows();
        self.apply_replay_reset(clear_saved_lines, footer_rows_known)
    }

    /// Encode the reset and update placement without consuming replay rows.
    pub(super) fn apply_replay_reset(
        &mut self,
        clear_saved_lines: bool,
        footer_rows_known: bool,
    ) -> Vec<u8> {
        let mut bytes = String::with_capacity(64);
        self.relocate_from_read_report();
        if footer_rows_known && let Some(top) = self.top {
            let end = top
                .saturating_add(self.placed_rows())
                .min(self.terminal_height);
            for row in top..end {
                let _ = write!(
                    bytes,
                    "\x1b[{};1H{}",
                    row.saturating_add(1),
                    sequences::CLEAR_LINE
                );
            }
        }
        self.clear_from = None;
        self.clear_keeps_history = false;
        self.seed = None;
        self.seed_deadline = None;
        self.narrow_verify = None;
        self.moved_cursor_row = None;
        self.relocation = None;
        self.drawn = None;
        self.tail_column = 0;
        self.placed_height = self.requested_height;
        self.top = Some(self.pinned_top().min(1));
        bytes.push_str(RESET_SCROLL_REGION);
        bytes.push_str(sequences::RESET);
        bytes.push_str(sequences::CURSOR_HOME);
        bytes.push_str(sequences::CLEAR_SCREEN);
        if clear_saved_lines {
            bytes.push_str(sequences::ERASE_SCROLLBACK);
        }
        bytes.push_str(sequences::CURSOR_HOME);
        if let Some(row) = self.park_row() {
            let _ = write!(bytes, "\x1b[{};1H", row.saturating_add(1));
        }
        bytes.into_bytes()
    }

    /// The exit bytes for a footer that a resize has moved by rows only the
    /// terminal knows, before the cursor report that would say how many has
    /// been read.
    ///
    /// The cursor is still on the footer row `relocation.cursor_row`, where
    /// the last frame or the application left it, and a terminal moves the
    /// cursor with its row. So the cursor moves up that many rows to the
    /// footer's first row, and each row from there to the bottom of the
    /// screen is erased on its own (`EL 2`, relative moves), as
    /// [`exit_bytes`](Self::exit_bytes) erases them when it knows where they
    /// are. The rows above stay, the rows a terminal brought back from its
    /// history among them. The cursor ends on the output row, or on the
    /// footer's first row when the last append ended mid-row, and the scroll
    /// region is reset without moving it.
    ///
    /// On a narrower screen, a terminal that rewraps long rows has turned
    /// each footer row above the cursor into several; the pieces above the
    /// first erased row stay, because on a terminal that does not rewrap
    /// those rows hold output. When the application has moved the cursor
    /// since the resize, the move went to a row worked out from the guessed
    /// placement and the cursor no longer says where the footer is: nothing
    /// is erased, the footer stays on screen, and the cursor stays where the
    /// application moved it.
    pub(super) fn exit_relative_to_cursor(&self, relocation: Relocation) -> String {
        let mut bytes = String::with_capacity(64);
        if !relocation.cursor_moved {
            bytes.push('\r');
            if relocation.cursor_row > 0 {
                let _ = write!(bytes, "\x1b[{}A", relocation.cursor_row);
            }
            bytes.push_str(sequences::CURSOR_SAVE);
            let rows = self.terminal_height.max(1);
            for row in 0..rows {
                bytes.push_str(sequences::CLEAR_LINE);
                if row + 1 < rows {
                    bytes.push_str("\x1b[B");
                }
            }
            bytes.push_str(sequences::CURSOR_RESTORE);
            if self.tail_column == 0 {
                bytes.push_str("\x1b[A");
            }
        }
        bytes.push_str(RESET_SCROLL_REGION_IN_PLACE);
        bytes
    }

    /// Bytes that leave the screen as a shell expects it on exit: the scroll
    /// region reset, the footer's rows and the rows below it erased, and the
    /// cursor on the output row, or on the first erased row when the last
    /// append ended mid-row.
    ///
    /// A footer on row 0 is erased one row at a time (`EL 2`): an erase to
    /// the end of the screen from row 0 is a full clear to tmux, which copies
    /// the screen, footer and all, into its history first. While a resize
    /// still waits for the cursor report that says where the footer is, the
    /// erase moves relative to the cursor instead (see
    /// [`exit_relative_to_cursor`](Self::exit_relative_to_cursor)).
    pub(in crate::renderer) fn exit_bytes(&mut self) -> Vec<u8> {
        self.cancel_replay_reset();
        self.relocate_from_read_report();
        let Some(top) = self.top.take() else {
            return Vec::new();
        };
        let bytes = if let Some(relocation) = self.relocation.take() {
            self.exit_relative_to_cursor(relocation)
        } else if top == 0 || (self.clear_from == Some(0) && self.clear_keeps_history) {
            let mut bytes = String::from(RESET_SCROLL_REGION);
            for row in 0..self.terminal_height.max(1) {
                let _ = write!(bytes, "\x1b[{};1H{}", row + 1, sequences::CLEAR_LINE);
            }
            bytes.push_str(sequences::CURSOR_HOME);
            bytes
        } else {
            let erase_row = self.clear_from.map_or(top, |row| row.min(top));
            let mut bytes = format!(
                "{RESET_SCROLL_REGION}\x1b[{};1H{}",
                erase_row + 1,
                sequences::CLEAR_SCREEN_BELOW
            );
            if self.tail_column == 0 {
                let _ = write!(bytes, "\x1b[{top};1H");
            }
            bytes
        };
        self.pending.clear();
        self.clear_from = None;
        self.clear_keeps_history = false;
        self.narrow_verify = None;
        self.drawn = None;
        bytes.into_bytes()
    }

    /// Write one append above a footer whose first row is `top`, and return
    /// the footer's first row afterward.
    pub(super) fn write_rows<W: Write>(
        &mut self,
        writer: &mut AnsiWriter<W>,
        top: u32,
        rows: &OptimizedBuffer,
        row_widths: &[u32],
        start_on_new_line: bool,
        trailing_newline: bool,
    ) -> u32 {
        let width = self.terminal_width;
        // With no row above the footer there is no output row to keep an
        // unfinished line on, so each append starts at the first column.
        let start_tail = if top == 0 { 0 } else { self.tail_column };
        let (advanced, next_tail) = rows_advanced(
            start_tail,
            row_widths,
            start_on_new_line,
            trailing_newline,
            width,
        );
        let target = top.saturating_add(advanced).min(self.pinned_top());
        // Footer rows that the append turns into output rows lose their
        // footer cells before anything lands on them.
        for row in top..target {
            write_cursor_position(writer, row, 0);
            writer.write_str(sequences::CLEAR_LINE);
        }
        // Rows that run past the row above the footer scroll the rows above
        // it, never the footer. Setting the region homes the cursor, so it
        // comes before the move to the output row.
        let scrolls = top.saturating_add(advanced) > target;
        // Terminals ignore a scroll region of fewer than two rows. With one
        // row above the footer, or none, the region takes in the footer's
        // first rows as well; the rows written there scroll back up before
        // the region is reset, and the frame repaints the footer (upstream
        // #1618).
        let borrows = target < 2 && (scrolls || top == 0);
        if scrolls || borrows {
            writer.write_str(&scroll_region_above(target.max(2)));
        }
        // A previous append that filled its row to the last column left the
        // cursor waiting to wrap, and the moves since have cancelled the wait;
        // a move to that column lands on the last glyph. Such a row is closed
        // with a newline here instead: the row model counts the wrap the same.
        let mut tail = start_tail;
        let new_row = start_on_new_line && tail > 0;
        let wrap = !new_row && tail >= width && row_widths.first().is_some_and(|w| *w > 0);
        write_cursor_position(
            writer,
            top.saturating_sub(1),
            tail.min(width.saturating_sub(1)),
        );
        if new_row || wrap {
            writer.write_str("\r\n");
            tail = 0;
        }
        let last = row_widths.len().saturating_sub(1);
        for (y, row_width) in row_widths.iter().enumerate() {
            for x in 0..*row_width {
                if let Some(cell) = rows.get(x, y as u32) {
                    writer.write_cell(cell);
                }
            }
            tail = advance_tail(tail, *row_width, width).0;
            writer.reset();
            // Erase what is left of the row, unless the row ended on the last
            // column: there the cursor waits to wrap, and an erase would
            // remove the last glyph.
            if tail < width {
                writer.write_str(sequences::CLEAR_LINE_RIGHT);
            }
            if y < last || trailing_newline {
                writer.write_str("\r\n");
                tail = 0;
            }
        }
        debug_assert_eq!(tail, next_tail, "emitted rows follow the row model");
        if borrows {
            // With no row above the footer, a row that fills the width ends
            // here, so that the scroll below keeps it.
            if top == 0 && tail >= width {
                writer.write_str("\r\n");
            }
            // Scroll the last line written back up out of the footer's row.
            // A terminal of one row has already scrolled on each newline.
            if self.terminal_height > 1 {
                writer.write_str("\x1bD");
            }
        }
        if scrolls || borrows {
            writer.write_str(RESET_SCROLL_REGION);
        }
        self.tail_column = if top == 0 { 0 } else { next_tail };
        target
    }
}

/// `DECSTBM` with no parameters: the whole screen scrolls again.
pub(super) const RESET_SCROLL_REGION: &str = "\x1b[r";

/// An absolute `CUP` to a terminal row; the writer's row origin is 0 while
/// the frame's prefix is written.
pub(super) fn write_cursor_position<W: Write>(writer: &mut AnsiWriter<W>, row: u32, col: u32) {
    writer.move_cursor_absolute(row, col);
}

/// `DECSTBM` over the rows above a footer whose first row is `top`: terminal
/// rows 1 through `top`, one-based.
pub(super) fn scroll_region_above(top: u32) -> String {
    format!("\x1b[1;{top}r")
}

/// Where the cursor lands after writing `columns` cells from `tail` on a
/// terminal `width` cells wide, and how many times it wrapped to a new row.
///
/// The same model as [`crate::retained::advance_tail_column`]: a write that
/// exactly fills the last column leaves the cursor at the edge, and only a
/// further write wraps it.
pub(super) fn advance_tail(tail: u32, columns: u32, width: u32) -> (u32, u32) {
    if columns == 0 || width == 0 {
        return (tail, 0);
    }
    let mut tail = tail;
    let mut remaining = columns;
    let mut wraps = 0;
    while remaining > 0 {
        if tail >= width {
            tail = 0;
            wraps += 1;
        }
        let step = remaining.min(width - tail);
        tail += step;
        remaining -= step;
        if remaining > 0 && tail >= width {
            tail = 0;
            wraps += 1;
        }
    }
    (tail, wraps)
}

/// How many rows an append moves the cursor down, counting both its newlines
/// and the terminal's wraps, and the tail column it leaves.
pub(super) fn rows_advanced(
    tail: u32,
    row_widths: &[u32],
    start_on_new_line: bool,
    trailing_newline: bool,
    width: u32,
) -> (u32, u32) {
    let mut tail = tail;
    let mut rows = 0_u32;
    if start_on_new_line && tail > 0 {
        rows += 1;
        tail = 0;
    }
    let last = row_widths.len().saturating_sub(1);
    for (index, row_width) in row_widths.iter().enumerate() {
        let (next_tail, wraps) = advance_tail(tail, *row_width, width);
        tail = next_tail;
        rows = rows.saturating_add(wraps);
        if index < last || trailing_newline {
            rows = rows.saturating_add(1);
            tail = 0;
        }
    }
    (rows, tail)
}

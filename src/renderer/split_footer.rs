//! Split-footer screen mode: a footer drawn on the primary screen, with
//! output appended above it.
//!
//! Upstream calls this `screenMode: "split-footer"` (`renderer.ts:242`; native
//! side `renderer.zig` and `split-scrollback.zig`, read at `de8dc970`). The
//! renderer owns the bottom rows of the screen and nothing else. Everything
//! above the footer belongs to the terminal: output committed there scrolls
//! into the terminal's own scrollback, and the shell's earlier lines stay
//! where they were.
//!
//! # Geometry
//!
//! The footer is `height` rows tall, the requested height clamped to the
//! terminal height. Its first terminal row is `top`. The row directly above
//! it, `top - 1`, is the output row: the next appended cell lands there, at
//! the tail column. The footer settles at the bottom of the screen, the
//! pinned row `terminal_height - height`, and never sits below it.
//!
//! # Appending output
//!
//! Appended rows wait in a queue and are written at the start of the next
//! frame, inside the same terminal write as the footer, so a burst of output
//! never shows the footer half drawn. When the appended rows would run past
//! the row above the footer, a scroll region over the rows above the footer
//! (`ESC [ 1 ; top r`) confines the scroll to them: the terminal moves the
//! output up into its scrollback and leaves the footer's rows alone, so the
//! footer keeps its previous frame and the cell diff stays valid. Upstream
//! writes the same bytes: `ESC[1;21r`, a cursor move to row 21, the row, and
//! `ESC[r` for a 3-row footer on a 24-row screen (oracle run of upstream
//! 0.5.14 under Bun, 2026-10-04).
//!
//! # Changing the height, the replay reset, and leaving the mode
//!
//! A new footer height, the replay reset for an application that writes its
//! whole output again, and the erase of a footer whose rows a resize has
//! made unknown are in [`transitions`].
//!
//! # Entering the mode at runtime
//!
//! A renderer that switches into split-footer mode from the alternate screen
//! places the footer from a cursor report requested at the switch, as a
//! resize does, instead of from the startup probe's report, which says where
//! the cursor was at startup. One that switches from the main screen, or
//! from an alternate screen entered from the main screen, asks for no
//! report: every row of the main-screen frame is the renderer's, so the
//! footer goes below all of them (see [`PlacementReport`]).

use std::collections::VecDeque;
use std::io::Write;
use std::time::{Duration, Instant};

use crate::ansi::{AnsiWriter, sequences};
use crate::buffer::OptimizedBuffer;

mod transitions;
use transitions::{rows_advanced, write_cursor_position};

/// How long a frame waits for a cursor report: the startup report, before the
/// footer is placed at the bottom of the screen instead, and the report
/// requested after a resize, before the footer's row is guessed instead.
/// Upstream waits the same 120 ms for its startup report
/// (`renderer.ts:3300-3318`).
const SEED_WAIT: Duration = Duration::from_millis(120);

/// How long a stale-size hold waits for the terminal's delayed `TIOCSWINSZ`
/// after `CSI 18 t` proves the live grid has already moved past the PTY size
/// (tmux delays back-to-back `TIOCSWINSZ` by ~300 ms).
const STALE_RESIZE_WAIT: Duration = Duration::from_millis(450);

/// Footer geometry of the last frame actually emitted to the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DrawnGeometry {
    width: u32,
    terminal_height: u32,
    footer_height: u32,
    top: u32,
    pinned_top: u32,
}

/// A narrowing-and-shortening at-bottom resize waiting for `CSI 18 t`
/// (`\x1b[8;rows;cols t`) to confirm the terminal's live grid size before
/// erasing above base's row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NarrowVerify {
    expected: (u32, u32),
    fallback_clear_from: u32,
    deadline: Instant,
    reported: Option<(u32, u32)>,
}

/// Follow-up work [`SplitFooter::resize`] asks the renderer to schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ResizePlan {
    /// Ask the terminal where the cursor moved (footer above the bottom).
    pub(super) cursor_report_needed: bool,
    /// Ask the terminal for its live grid size (`CSI 18 t`) before erasing row 0.
    pub(super) narrow_probe_needed: bool,
}

/// Rows appended above the footer, waiting for the next frame.
#[derive(Debug)]
struct PendingRows {
    rows: OptimizedBuffer,
    row_widths: Vec<u32>,
    start_on_new_line: bool,
    trailing_newline: bool,
}

/// A private placement copy for sizing a batch without moving the live footer.
/// Measure with the same encoder as delivery, including clears and scrolling.
pub struct SplitRowBudget {
    placement: SplitFooter,
    writer: AnsiWriter<std::io::Sink>,
    top: u32,
    total: usize,
}

impl super::Renderer {
    pub(crate) fn split_row_budget(&self) -> Option<SplitRowBudget> {
        let split = self.split.as_ref()?;
        let mut placement = SplitFooter::new(
            split.requested_height,
            split.terminal_width,
            split.terminal_height,
        );
        placement.restore_prefix_state(split.snapshot_prefix_state());
        placement.pending_replay_reset = split.pending_replay_reset;
        placement.placement_report = split.placement_report;
        let caps = self.terminal.capabilities();
        let mut writer = AnsiWriter::with_color_mode(std::io::sink(), caps.color.into());
        writer.set_styled_underlines(caps.styled_underlines);
        writer.set_explicit_width(caps.explicit_width);
        let top = placement.write_prefix(&mut writer);
        Some(SplitRowBudget {
            total: writer.buffer().len(),
            placement,
            writer,
            top,
        })
    }

    pub(crate) fn split_replay_pending(&self) -> bool {
        self.split
            .as_ref()
            .is_some_and(SplitFooter::replay_reset_pending)
    }

    /// Image positions must survive every possible shortening of this batch.
    /// Otherwise use the existing unknown-placement path until it settles.
    pub(crate) fn footer_rows_for_sideband(&self) -> Option<(u32, u32)> {
        let split = self.split.as_ref()?;
        let rows = split.rows_after_prefix()?;
        if self.max_frame_bytes().is_some() && split.has_pending_rows() {
            let earliest = if split.replay_reset_pending() {
                split.terminal_height.saturating_sub(split.height()).min(1)
            } else {
                split.top_after_pending(split.top?, split.tail_column, split.pinned_top(), 1)
            };
            if earliest != rows.0 {
                return None;
            }
        }
        Some(rows)
    }

    pub(crate) fn split_has_pending_rows(&self) -> bool {
        self.split
            .as_ref()
            .is_some_and(SplitFooter::has_pending_rows)
    }
}

impl SplitRowBudget {
    /// Return the cumulative prefix size. Ignore an oversized commit when
    /// projecting placement for the next one.
    pub(crate) fn measure(
        &mut self,
        rows: &OptimizedBuffer,
        widths: &[u32],
        start: bool,
        newline: bool,
        limit: usize,
    ) -> Result<usize, (usize, u64)> {
        self.writer.clear_buffer();
        let tail = self.placement.tail_column;
        let next =
            self.placement
                .write_rows(&mut self.writer, self.top, rows, widths, start, newline);
        let bytes = self.writer.buffer();
        if bytes.len() > limit {
            self.placement.tail_column = tail;
            return Err((bytes.len(), super::fnv1a_bytes(bytes)));
        }
        self.top = next;
        self.total = self.total.saturating_add(bytes.len());
        Ok(self.total)
    }
}

/// A footer that was above the bottom of the screen when the terminal was
/// resized, waiting for a cursor report to find where the terminal moved it.
#[derive(Clone, Copy, Debug)]
struct Relocation {
    /// Terminal row of the footer's first row when it was last drawn.
    drawn_top: u32,
    /// Terminal width the footer was last drawn at.
    drawn_width: u32,
    /// Footer row the terminal cursor was left on.
    cursor_row: u32,
    /// The application moved the cursor since the resize, to a row worked out
    /// from the placement the resize guessed, so the cursor no longer says
    /// where the footer is. The report the resize asked for went out before
    /// the move and still does.
    cursor_moved: bool,
}

/// The cursor report that places the footer the first time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PlacementReport {
    /// The startup capability probe's report: the renderer was built in
    /// split-footer mode, or switched into it before the probe went out.
    Startup,
    /// The report requested when the renderer switched into split-footer
    /// mode.
    Requested,
    /// No report is coming: the footer goes at the bottom of the screen.
    Nothing,
    /// No report is needed: every row on screen is output, as on a main
    /// screen that the renderer drew whole, or one that leaving an alternate
    /// screen brings back. The footer goes at the bottom, below an empty
    /// output row, after the screen scrolls up to make room for both.
    BelowScreen,
}

/// Placement state saved before [`SplitFooter::write_prefix`] so a dropped
/// frame does not leave the split footer thinking it was placed on screen.
#[derive(Clone, Copy, Debug)]
pub(super) struct SplitPrefixRollback {
    top: Option<u32>,
    tail_column: u32,
    clear_from: Option<u32>,
    clear_keeps_history: bool,
    placed_height: u32,
    seed: Option<(u32, u32)>,
    seed_deadline: Option<Instant>,
    narrow_verify: Option<NarrowVerify>,
    moved_cursor_row: Option<u32>,
    relocation: Option<Relocation>,
    drawn: Option<DrawnGeometry>,
}

/// State of a renderer in split-footer mode.
#[derive(Debug)]
pub(super) struct SplitFooter {
    /// The footer height the caller asked for; never 0.
    requested_height: u32,
    /// The requested height that `top` was worked out for: the footer on
    /// screen, until the next frame applies a change of height.
    placed_height: u32,
    terminal_width: u32,
    terminal_height: u32,
    /// Terminal row of the footer's first row, once the footer is placed.
    top: Option<u32>,
    /// Column the next appended cell lands in on the output row.
    tail_column: u32,
    /// Rows waiting for the next frame, oldest first.
    pending: VecDeque<PendingRows>,
    /// Prefix of the queue being encoded. A retry can shorten this batch
    /// without taking ownership of the remaining rows.
    batch_limit: usize,
    /// First terminal row the next frame erases before repainting the footer.
    clear_from: Option<u32>,
    /// When `clear_from` is row 0 because a narrowing resize filled the screen
    /// with rewrapped footer rows, erase row 0 with `EL 2` and rows `1..` with
    /// `ED` so tmux does not push the rewrapped footer into scrollback history.
    clear_keeps_history: bool,
    /// Zero-based `(column, row)` of the cursor from a cursor report: before
    /// the first frame, the startup probe's reply; after a resize, the reply
    /// to the request the resize sent.
    seed: Option<(u32, u32)>,
    /// When the next frame stops waiting for that reply.
    seed_deadline: Option<Instant>,
    /// Live-size verification for an at-bottom narrowing-and-shortening resize.
    narrow_verify: Option<NarrowVerify>,
    /// Footer row the application moved the cursor to since the last frame,
    /// which otherwise leaves it on the last row.
    moved_cursor_row: Option<u32>,
    /// Set by a resize that the next frame should place the footer after
    /// from a cursor report.
    relocation: Option<Relocation>,
    /// Last footer geometry actually emitted to the terminal.
    drawn: Option<DrawnGeometry>,
    /// The cursor report the first frame places the footer from.
    placement_report: PlacementReport,
    /// Whether the next replay frame also clears saved lines. Scheduling it
    /// does not change the footer placement on screen.
    pending_replay_reset: Option<bool>,
}

impl SplitFooter {
    /// A footer placed the first time from the startup probe's cursor report.
    pub(super) fn new(requested_height: u32, terminal_width: u32, terminal_height: u32) -> Self {
        debug_assert!(
            requested_height > 0,
            "footer height is validated by the constructor"
        );
        Self {
            requested_height,
            placed_height: requested_height,
            terminal_width,
            terminal_height,
            top: None,
            tail_column: 0,
            pending: VecDeque::new(),
            batch_limit: usize::MAX,
            clear_from: None,
            clear_keeps_history: false,
            seed: None,
            seed_deadline: None,
            narrow_verify: None,
            moved_cursor_row: None,
            relocation: None,
            drawn: None,
            placement_report: PlacementReport::Startup,
            pending_replay_reset: None,
        }
    }

    /// The same footer, placed the first time from `report` instead.
    pub(super) fn placed_from(mut self, report: PlacementReport) -> Self {
        self.placement_report = report;
        self
    }

    /// The cursor report the next frame places the footer from, if any: the
    /// first placement's, or the one a resize asked for.
    pub(super) fn awaited_report(&self) -> Option<PlacementReport> {
        match self.top {
            None => Some(self.placement_report).filter(|report| {
                matches!(
                    report,
                    PlacementReport::Startup | PlacementReport::Requested
                )
            }),
            Some(_) => self.relocation.map(|_| PlacementReport::Requested),
        }
    }

    /// The terminal's size, as `(width, height)`.
    pub(super) fn terminal_size(&self) -> (u32, u32) {
        (self.terminal_width, self.terminal_height)
    }

    /// Current column on the output row above the footer.
    pub(super) const fn tail_column(&self) -> u32 {
        self.tail_column
    }

    /// A cursor report is on its way: hold the next frame for it, briefly.
    pub(super) fn wait_for_seed(&mut self, now: Instant) {
        if self.wants_cursor_report() {
            self.seed_deadline = Some(now + SEED_WAIT);
        }
    }

    /// Hold an at-bottom narrowing-and-shortening erase until `CSI 18 t`
    /// confirms the terminal's live grid size (or `SEED_WAIT` elapses).
    pub(super) fn wait_for_narrow_verify(&mut self, now: Instant) {
        if let Some(verify) = self.narrow_verify.as_mut() {
            verify.deadline = now + SEED_WAIT;
        }
    }

    /// No `CSI 18 t` query went out (e.g. non-probing writer): proceed without
    /// waiting for a size report.
    pub(super) fn cancel_narrow_verify(&mut self) {
        self.narrow_verify = None;
    }

    /// Whether this split footer is waiting for a `CSI 18 t` size reply.
    pub(super) fn wants_size_report(&self) -> bool {
        self.narrow_verify
            .is_some_and(|verify| verify.reported.is_none())
    }

    /// Record the terminal's live `(width, height)` from `CSI 8 ; rows ; cols t`.
    ///
    /// When the live grid already differs from the PTY's reported size (for
    /// example while tmux delays `TIOCSWINSZ`), hold the stale frame up to
    /// [`STALE_RESIZE_WAIT`] so the real resize arrives before anything draws.
    pub(super) fn seed_live_size(&mut self, live: (u32, u32), now: Instant) {
        if let Some(verify) = self.narrow_verify.as_mut()
            && verify.reported.is_none()
        {
            verify.reported = Some(live);
            if live != verify.expected {
                verify.deadline = now + STALE_RESIZE_WAIT;
            }
        }
    }

    /// Whether the next frame should wait for a cursor report or live-size check.
    pub(super) fn waiting_for_seed(&self, now: Instant) -> bool {
        let waiting_report = self.wants_cursor_report()
            && self.seed.is_none()
            && self.seed_deadline.is_some_and(|deadline| now < deadline);
        let waiting_narrow = self.narrow_verify.is_some_and(|verify| {
            now < verify.deadline && verify.reported.is_none_or(|live| live != verify.expected)
        });
        waiting_report || waiting_narrow
    }

    /// Whether the next frame places the footer from a cursor report: the
    /// first frame, unless no report is coming for it, and the first after a
    /// resize of a footer above the bottom of the screen.
    fn wants_cursor_report(&self) -> bool {
        self.awaited_report().is_some()
    }

    /// Whether the footer's rows on screen are known: it is on screen, and no
    /// resize is waiting for a cursor report that has not been read yet.
    pub(super) fn footer_rows_known(&self) -> bool {
        self.top.is_some() && (self.relocation.is_none() || self.seed.is_some())
    }

    /// No cursor report is coming for the last resize: the next frame keeps
    /// the placement that the resize worked out, and no older report can be
    /// taken for the missing one.
    pub(super) fn cancel_relocation(&mut self) {
        self.relocation = None;
        self.seed = None;
    }

    /// Record a cursor report: where the cursor was before the first frame,
    /// or where it is after a resize.
    pub(super) fn seed(&mut self, cursor: (u32, u32)) {
        self.seed = Some(cursor);
    }

    /// The application moved the terminal cursor to this footer row.
    pub(super) fn cursor_moved_to(&mut self, row: u32) {
        if let Some(top) = self.top {
            let last_screen_row = self.terminal_height.saturating_sub(1);
            self.moved_cursor_row = Some(row.min(last_screen_row.saturating_sub(top)));
            if let Some(relocation) = self.relocation.as_mut() {
                relocation.cursor_moved = true;
            }
        }
    }

    /// Footer rows the next frame draws: the requested height clamped to the
    /// terminal height.
    pub(super) fn height(&self) -> u32 {
        self.requested_height.min(self.terminal_height.max(1))
    }

    /// Footer rows that `top` was worked out for, clamped to the terminal
    /// height; the same as [`height`](Self::height) unless the height was
    /// changed since the last frame.
    fn placed_rows(&self) -> u32 {
        self.placed_height.min(self.terminal_height.max(1))
    }

    /// The footer's first terminal row once it has settled at the bottom, for
    /// the height that `top` was worked out for.
    fn pinned_top(&self) -> u32 {
        self.terminal_height.saturating_sub(self.placed_rows())
    }

    pub(super) fn requested_height(&self) -> u32 {
        self.requested_height
    }

    pub(super) fn top(&self) -> Option<u32> {
        self.top
    }

    /// Snapshot placement fields that `write_prefix` mutates so a frame dropped
    /// for exceeding `max_frame_bytes` can roll them back cleanly (GH #51).
    pub(super) fn snapshot_prefix_state(&self) -> SplitPrefixRollback {
        SplitPrefixRollback {
            top: self.top,
            tail_column: self.tail_column,
            clear_from: self.clear_from,
            clear_keeps_history: self.clear_keeps_history,
            placed_height: self.placed_height,
            seed: self.seed,
            seed_deadline: self.seed_deadline,
            narrow_verify: self.narrow_verify,
            moved_cursor_row: self.moved_cursor_row,
            relocation: self.relocation,
            drawn: self.drawn,
        }
    }

    /// Restore placement fields captured before a dropped frame's `write_prefix`.
    pub(super) fn restore_prefix_state(&mut self, state: SplitPrefixRollback) {
        self.top = state.top;
        self.tail_column = state.tail_column;
        self.clear_from = state.clear_from;
        self.clear_keeps_history = state.clear_keeps_history;
        self.placed_height = state.placed_height;
        self.seed = state.seed;
        self.seed_deadline = state.seed_deadline;
        self.narrow_verify = state.narrow_verify;
        self.moved_cursor_row = state.moved_cursor_row;
        self.relocation = state.relocation;
        self.drawn = state.drawn;
        self.batch_limit = usize::MAX;
    }

    /// Retry an oversized encoding before any bytes reach the terminal. The
    /// actual footer repaint can cost more than the retained queue estimated.
    /// A reset alone advances replay; an ordinary frame must consume a row.
    pub(super) fn retry_smaller_batch(&mut self, rollback: SplitPrefixRollback) -> bool {
        let count = self.pending.len().min(self.batch_limit);
        if count == 0 || (count == 1 && !self.replay_reset_pending()) {
            return false;
        }
        self.restore_prefix_state(rollback);
        self.batch_limit = count / 2;
        true
    }

    /// Commit a delivered prefix, or retain its prior placement on failure.
    pub(super) fn finish_prefix(
        &mut self,
        rollback: SplitPrefixRollback,
        delivery: Option<super::renderer_present::PresentOutcome>,
    ) {
        use super::renderer_present::PresentOutcome;

        match delivery {
            Some(PresentOutcome::Written) => self.commit_pending_rows(),
            Some(PresentOutcome::Dropped) => {
                self.discard_encoded_rows();
                self.restore_prefix_state(rollback);
            }
            None => self.restore_prefix_state(rollback),
        }
    }

    /// Remove only rows in the last encoding. A reset-only attempt removes none.
    pub(super) fn discard_encoded_rows(&mut self) {
        let count = self.pending.len().min(self.batch_limit);
        self.pending.drain(..count);
        self.batch_limit = usize::MAX;
    }

    pub(super) fn append(
        &mut self,
        rows: OptimizedBuffer,
        row_widths: Vec<u32>,
        start_on_new_line: bool,
        trailing_newline: bool,
    ) {
        self.pending.push_back(PendingRows {
            rows,
            row_widths,
            start_on_new_line,
            trailing_newline,
        });
    }

    /// Schedule a replay reset and discard rows from before the reset.
    pub(super) fn defer_replay_reset(&mut self, clear_saved_lines: bool) {
        self.pending.clear();
        self.pending_replay_reset = Some(clear_saved_lines);
    }

    pub(super) fn replay_reset_pending(&self) -> bool {
        self.pending_replay_reset.is_some()
    }

    /// Discard the unpresented reset and its rows without moving the footer.
    pub(super) fn cancel_replay_reset(&mut self) {
        if self.pending_replay_reset.take().is_some() {
            self.pending.clear();
        }
    }

    /// Whether rows are queued that no frame has written yet.
    pub(super) fn has_pending_rows(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Whether the next frame has bytes to write besides the footer's cells.
    pub(super) fn has_pending_output(&self) -> bool {
        self.top.is_none()
            || self.clear_from.is_some()
            || self.pending_replay_reset.is_some()
            || !self.pending.is_empty()
            || self.height_changes()
    }

    /// Whether the next frame must repaint every footer cell: the footer is
    /// not on screen yet, part of the screen is about to be erased, the
    /// footer changes height, or the appended rows will move the footer down.
    pub(super) fn next_frame_repaints(&self) -> bool {
        let Some(top) = self.top else {
            return true;
        };
        if self.clear_from.is_some() || self.pending_replay_reset.is_some() || self.height_changes()
        {
            return true;
        }
        // With no output row, every append borrows a footer row. With one
        // output row, only an advance can borrow it. Allow the prediction to
        // reach row 2 even if the real footer is pinned at row 1, so that a
        // scroll counts as a repaint but continuing the current line does not.
        if top == 0 {
            return self.batch_limit != 0 && self.has_pending_rows();
        }
        self.top_after_pending(
            top,
            self.tail_column,
            self.pinned_top().max(2),
            self.batch_limit,
        ) != top
    }

    /// The footer's first row after this batch of pending appends is written.
    fn top_after_pending(&self, mut top: u32, mut tail: u32, pinned: u32, count: usize) -> u32 {
        for pending in self.pending.iter().take(count) {
            if top == 0 {
                break;
            }
            let (rows, next_tail) = rows_advanced(
                tail,
                &pending.row_widths,
                pending.start_on_new_line,
                pending.trailing_newline,
                self.terminal_width,
            );
            top = top.saturating_add(rows).min(pinned);
            tail = next_tail;
        }
        top
    }

    /// The footer's first terminal row and its row count once the next
    /// frame's prefix is written: the row after every pending append, and the
    /// rows the footer's buffer draws.
    ///
    /// Unless a replay reset sets the next placement, return `None` when the
    /// footer is not on screen, a resize awaits a cursor report, or the next
    /// frame changes the footer's height.
    pub(super) fn rows_after_prefix(&self) -> Option<(u32, u32)> {
        if self.replay_reset_pending() {
            let height = self.height();
            let pinned = self.terminal_height.saturating_sub(height);
            return Some((
                self.top_after_pending(pinned.min(1), 0, pinned, self.batch_limit),
                height,
            ));
        }
        let top = self.top?;
        // A pending relocation covers both a report not read yet (the rows
        // are not known, see `footer_rows_known`) and one read but not yet
        // applied, which `relocate` may move the footer by.
        if self.relocation.is_some() || self.height_changes() {
            return None;
        }
        Some((
            self.top_after_pending(top, self.tail_column, self.pinned_top(), self.batch_limit),
            self.height(),
        ))
    }

    /// The terminal row each frame leaves the cursor on: the footer's last
    /// row.
    ///
    /// A terminal that gets shorter keeps the cursor's row on screen by moving
    /// every row up. With the cursor on the last row, it moves them up by
    /// exactly the rows it lost, so the footer and the output row land where
    /// [`resize`](Self::resize) expects them. A cursor left mid-footer moves
    /// them by less, and the next append would land on a line of output.
    pub(super) fn park_row(&self) -> Option<u32> {
        let top = self.top?;
        Some(top.saturating_add(self.height()).saturating_sub(1))
    }

    /// Record a new terminal size.
    ///
    /// A footer at the bottom of the screen stays at the bottom: a shorter
    /// screen has moved it up with everything else (see
    /// [`park_row`](Self::park_row)), and on a taller one the bottom is the one
    /// place where it cannot cover output, whether the terminal added blank
    /// rows below or brought rows back from its scrollback above.
    ///
    /// A footer still above the bottom has moved by as many rows as the
    /// terminal brought back or removed, and only the terminal knows how
    /// many. When the terminal answered the startup probe's cursor report,
    /// the renderer asks it where the cursor is, and the next frame waits for
    /// the reply, as the first frame does, and places the footer from it (see
    /// [`relocate`](Self::relocate)). Until the reply arrives, and without
    /// one, the footer stays where it is unless the screen is now too short
    /// for it.
    ///
    /// The next frame erases from the footer's new first row to the bottom of
    /// the screen and repaints the footer. Nothing above that row is erased,
    /// because a terminal that brought rows back from its scrollback has put
    /// output there; a terminal that added blank rows instead keeps a copy of
    /// the old footer above the new one. When the screen got narrower, the
    /// terminal may have rewrapped the old footer rows into twice as many, so
    /// the erase starts up to two footer heights above the bottom, as
    /// upstream's does (`renderer.ts:4015-4040`).
    ///
    /// Returns whether the terminal must be asked where the cursor is now:
    /// the size changed while the footer was above the bottom of the screen,
    /// or while an earlier resize was still waiting for its report. A resize
    /// to the size already recorded moves no rows, so the report already
    /// requested, or already read, still answers it, and nothing more is
    /// asked.
    pub(super) fn resize(&mut self, terminal_width: u32, terminal_height: u32) -> ResizePlan {
        let old_width = self.terminal_width;
        let old_terminal_height = self.terminal_height;
        // The footer as placed, which a height change since the last frame
        // has not moved yet.
        let old_height = self.placed_rows();
        let old_pinned = self.pinned_top();
        self.terminal_width = terminal_width;
        self.terminal_height = terminal_height;
        self.tail_column = self.tail_column.min(terminal_width);
        let Some(old_top) = self.top else {
            return ResizePlan {
                cursor_report_needed: false,
                narrow_probe_needed: false,
            };
        };
        let base = self.drawn.unwrap_or(DrawnGeometry {
            width: old_width,
            terminal_height: old_terminal_height,
            footer_height: old_height,
            top: old_top,
            pinned_top: old_pinned,
        });
        let resized = (terminal_width, terminal_height) != (old_width, old_terminal_height);
        let cursor_report_needed =
            resized && (self.relocation.is_some() || base.top < base.pinned_top);
        if cursor_report_needed {
            // A report read before this resize no longer says where the
            // footer is. A second resize before the next frame keeps what the
            // first one recorded about the footer as drawn.
            self.seed = None;
            if self.relocation.is_none() {
                self.relocation = Some(Relocation {
                    drawn_top: base.top,
                    drawn_width: base.width,
                    cursor_row: self
                        .moved_cursor_row
                        .unwrap_or_else(|| base.footer_height.saturating_sub(1)),
                    cursor_moved: false,
                });
            }
        }
        let pinned = self.pinned_top();
        let top = if base.top >= base.pinned_top {
            pinned
        } else {
            base.top.min(pinned)
        };
        let mut clear_from = top;
        let mut clear_keeps_history = false;
        let mut narrow_probe_needed = false;
        let mut fallback_clear_from = top;
        if terminal_width < base.width {
            let base_formula = base
                .terminal_height
                .saturating_sub(base.footer_height.saturating_mul(2));
            fallback_clear_from = top.min(base_formula);
            if base.top >= base.pinned_top && terminal_height < base.terminal_height {
                let rows_per_row = base.width.div_ceil(terminal_width.max(1));
                let bottom = base.terminal_height.min(terminal_height);
                let narrowed =
                    bottom.saturating_sub(base.footer_height.saturating_mul(rows_per_row));
                clear_from = clear_from.min(narrowed);
                clear_keeps_history = clear_from == 0;
                narrow_probe_needed = narrowed < base_formula;
            } else {
                clear_from = fallback_clear_from;
            }
        }
        let clear_from = clear_from.min(terminal_height.saturating_sub(1));
        let fallback_clear_from = fallback_clear_from.min(terminal_height.saturating_sub(1));
        self.narrow_verify = if narrow_probe_needed {
            Some(NarrowVerify {
                expected: (terminal_width, terminal_height),
                fallback_clear_from,
                deadline: Instant::now() + SEED_WAIT,
                reported: None,
            })
        } else {
            None
        };
        self.clear_from = Some(clear_from);
        self.clear_keeps_history = clear_from == 0 && clear_keeps_history;
        self.top = Some(top);
        ResizePlan {
            cursor_report_needed,
            narrow_probe_needed,
        }
    }

    /// Write everything the next frame owes the terminal before the footer's
    /// cells: the footer's first placement, a pending erase, a change of
    /// height, and the appended rows. Returns the footer's first terminal
    /// row.
    ///
    /// Call [`commit_pending_rows`](Self::commit_pending_rows) once the frame
    /// has been written so a dropped frame keeps its pending rows intact.
    ///
    /// The writer's row origin is 0 here; the caller sets it to the returned
    /// row before writing the footer's cells.
    pub(super) fn write_prefix<W: Write>(&mut self, writer: &mut AnsiWriter<W>) -> u32 {
        if let Some(clear_saved_lines) = self.pending_replay_reset {
            let reset = self.apply_replay_reset(clear_saved_lines, self.footer_rows_known());
            writer.write_raw(&reset);
        }
        self.write_prefix_without_replay(writer)
    }

    /// Flush queued output without emitting a deferred reset outside a frame.
    pub(super) fn write_prefix_without_replay<W: Write>(
        &mut self,
        writer: &mut AnsiWriter<W>,
    ) -> u32 {
        writer.set_row_origin(0);
        if let Some(verify) = self.narrow_verify.take()
            && verify.reported != Some(verify.expected)
        {
            // Size probe timed out or proved the terminal already moved past
            // the PTY size: fall back to base's safe row so history rows pulled
            // onto rows 0..fallback are never erased.
            self.clear_from = Some(verify.fallback_clear_from);
            self.clear_keeps_history = false;
        }
        if let Some(relocation) = self.relocation.take() {
            // Without a report the resize's own placement stands.
            if let Some((_, row)) = self.seed.take() {
                self.relocate(relocation, row);
            }
            self.seed_deadline = None;
        }
        let top = self.top.unwrap_or_else(|| self.place(writer));
        if let Some(row) = self.clear_from.take() {
            write_cursor_position(writer, row, 0);
            if row == 0 && self.clear_keeps_history {
                writer.write_str(sequences::CLEAR_LINE);
                if self.terminal_height > 1 {
                    write_cursor_position(writer, 1, 0);
                    writer.write_str(sequences::CLEAR_SCREEN_BELOW);
                }
            } else {
                writer.write_str(sequences::CLEAR_SCREEN_BELOW);
            }
        }
        self.clear_keeps_history = false;
        let mut top = self.change_height(writer, top);
        let pending = std::mem::take(&mut self.pending);
        for item in pending.iter().take(self.batch_limit) {
            top = self.write_rows(
                writer,
                top,
                &item.rows,
                &item.row_widths,
                item.start_on_new_line,
                item.trailing_newline,
            );
        }
        self.pending = pending;
        self.top = Some(top);
        self.drawn = Some(DrawnGeometry {
            width: self.terminal_width,
            terminal_height: self.terminal_height,
            footer_height: self.height(),
            top,
            pinned_top: self.pinned_top(),
        });
        // The frame ends with the cursor on the footer's last row.
        self.moved_cursor_row = None;
        top
    }

    /// Commit the reset once and keep any deferred suffix in FIFO order.
    pub(super) fn commit_pending_rows(&mut self) {
        self.discard_encoded_rows();
        self.pending_replay_reset = None;
    }

    /// Place the footer from the cursor report read after a resize.
    ///
    /// When the footer was drawn, the cursor sat at the start of its row
    /// `cursor_row`, and a terminal moves the cursor with the rows around it,
    /// so the footer's first row is now `cursor_row` rows above the reported
    /// row. That holds whether the terminal added blank rows below, brought
    /// rows back from its scrollback above, or dropped rows on a shorter
    /// screen.
    ///
    /// A narrower screen adds one uncertainty. A terminal that rewraps long
    /// rows has turned each full-width footer row above the cursor into as
    /// many rows as the old width needs at the new one; a terminal that does
    /// not rewrap has cut them short. So the footer's first row is either
    /// `cursor_row` rows or that many rewrapped rows above the reported row.
    ///
    /// When either reading puts the footer's first row where it was drawn,
    /// the terminal did not move the footer, and the placement and erase that
    /// the resize worked out stand. Otherwise the report replaces them. The
    /// erase starts at the reported footer, not at the row the resize
    /// assumed, which the terminal may since have filled with output. The
    /// footer is placed as if its rows had not rewrapped, because a footer
    /// placed higher would, on a terminal that does not rewrap, put the
    /// output row on a line of output; the erase reaches up over the rows a
    /// rewrap would have made, which leaves a blank gap above the footer on a
    /// terminal that rewraps, and erases that many lines of output on one
    /// that does not.
    fn relocate(&mut self, relocation: Relocation, reported_row: u32) {
        let width = self.terminal_width;
        let rows_per_footer_row = if width > 0 && width < relocation.drawn_width {
            relocation.drawn_width.div_ceil(width)
        } else {
            1
        };
        let unwrapped_top = reported_row.saturating_sub(relocation.cursor_row);
        let rewrapped_top =
            reported_row.saturating_sub(relocation.cursor_row.saturating_mul(rows_per_footer_row));
        if unwrapped_top == relocation.drawn_top || rewrapped_top == relocation.drawn_top {
            return;
        }
        let top = unwrapped_top.min(self.pinned_top());
        let clear_from = top
            .min(rewrapped_top)
            .min(self.terminal_height.saturating_sub(1));
        self.clear_from = Some(clear_from);
        self.clear_keeps_history = clear_from == 0 && width < relocation.drawn_width;
        self.top = Some(top);
    }

    /// Put the footer on screen below the output row, and return its first
    /// row.
    ///
    /// The output row is the cursor's row, or the next one when the cursor
    /// sat after text on its row, as upstream seeds it from its own startup
    /// cursor report (`renderer.ts:3320-3326`). Without a report it is the last
    /// row. When every row on screen is output
    /// ([`PlacementReport::BelowScreen`]), it is the row below the last one.
    /// When the footer's rows would run past the bottom of the screen,
    /// newlines on the last row scroll everything up by the rows it lacks.
    ///
    /// Upstream makes one row less room (`footerHeight - 1` newlines,
    /// `ansi.zig:418-425`), so with the cursor on the last row its first
    /// append lands on the shell's last line; with `seq 1 40` before it, the
    /// line `40` is overwritten (oracle run of upstream 0.5.14, 2026-10-04).
    fn place<W: Write>(&mut self, writer: &mut AnsiWriter<W>) -> u32 {
        let last_row = self.terminal_height.saturating_sub(1);
        let output_row = if self.placement_report == PlacementReport::BelowScreen {
            self.terminal_height
        } else {
            self.seed.map_or(last_row, |(column, row)| {
                row.min(last_row) + u32::from(column > 0)
            })
        };
        let scroll = output_row
            .saturating_add(self.height())
            .saturating_sub(last_row);
        if scroll > 0 {
            write_cursor_position(writer, last_row, 0);
            for _ in 0..scroll {
                writer.write_str("\n");
            }
        }
        self.tail_column = 0;
        self.seed = None;
        self.seed_deadline = None;
        self.placed_height = self.requested_height;
        output_row.saturating_add(1).saturating_sub(scroll)
    }
}

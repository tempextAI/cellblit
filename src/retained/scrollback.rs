//! Scrollback write API — render finished lines above a live footer.
//!
//! This is the inline (non-alternate-screen) output model: the application
//! keeps a small live region pinned at the bottom of the terminal and appends
//! finished output *above* it, into the terminal's own scrollback. The
//! terminal owns the history; the renderer owns only the footer.
//!
//! # The shape of the API
//!
//! A scrollback write is not a `println!`. It is "render a renderable tree,
//! then commit the rendered cells as one append". The caller hands in a
//! [`ScrollbackWriter`]; the renderer calls it with a
//! [`ScrollbackRenderContext`], renders the returned [`ScrollbackSnapshot`]
//! into an off-screen [`OptimizedBuffer`], and pushes the result onto a FIFO
//! queue as one [`ScrollbackCommit`].
//!
//! Three things fall out of that shape, and they are the reason for it:
//!
//! - **Ordering.** Application-authored output and captured host stdout land
//!   in the same queue, so their relative order is fixed at enqueue time
//!   rather than at write time.
//! - **Batching.** The queue lets a frame drain several commits into one
//!   terminal write, which is what keeps a burst of output from flickering the
//!   footer once per line.
//! - **Fidelity.** Committed rows go through the same renderable, layout, and
//!   styling path as the live region, so scrollback output looks like the UI
//!   it scrolled out of, colors and attributes included.
//!
//! # Newline intent and the tail column
//!
//! One logical write can span several commits, so newline intent is carried on
//! the commit rather than inferred from the payload.
//! [`ScrollbackCommit::start_on_new_line`] opens a fresh row when the previous
//! commit ended mid-row; [`ScrollbackCommit::trailing_newline`] closes the row
//! after the commit's last row. Between them the renderer tracks a *tail
//! column*: how far into the current terminal row the last append reached.
//! Getting this wrong glues two rows together or leaves a blank one, so the
//! tail column is computed with [`tail_column_after_commit`] and exposed to
//! writers through [`ScrollbackRenderContext::tail_column`], which lets a
//! writer indent a continuation to line up with what came before.
//!
//! # What this crate does and does not own
//!
//! The crate draws cells; it does not own the host's stdout and does not run a
//! frame loop. In split-footer mode
//! ([`CliRenderer::with_terminal_split_footer`]) each
//! [`CliRenderer::render_frame`] drains the queue and writes the commits above
//! the footer, in the same terminal write as the footer. In the other modes
//! the application drains it: call [`CliRenderer::take_scrollback_commits`]
//! and hand each commit to [`write_commit`], which emits it through an
//! [`AnsiWriter`]. Draining marks the primitive renderer's damage tracking
//! invalid, because the terminal scrolled underneath it and the footer's
//! previous frame no longer describes the screen.
//!
//! [`CliRenderer::with_terminal_split_footer`]: crate::retained::CliRenderer::with_terminal_split_footer
//! [`CliRenderer::render_frame`]: crate::retained::CliRenderer::render_frame
//! [`CliRenderer::take_scrollback_commits`]: crate::retained::CliRenderer::take_scrollback_commits
//! [`AnsiWriter`]: crate::ansi::AnsiWriter

use std::collections::VecDeque;
use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::retained::base::Renderable;
use crate::unicode::WidthMethod;

pub use super::scrollback_surface::{
    ScrollbackSurface, ScrollbackSurfaceCommitOptions, ScrollbackSurfaceError,
    ScrollbackSurfaceOptions,
};

/// Why a scrollback write was refused.
///
/// Upstream throws for each of these; the crate returns them, because a
/// library that owns the terminal has no business panicking on a caller's
/// state mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollbackError {
    /// The renderer's external-output mode is not
    /// [`ExternalOutputMode::CaptureStdout`], so there is no footer to append
    /// above. Upstream additionally requires its `split-footer` screen mode;
    /// this crate does not, because an application in another mode can drain
    /// the queue and emit the commits itself, so the output mode is the whole
    /// gate.
    ///
    /// [`ExternalOutputMode::CaptureStdout`]: crate::retained::ExternalOutputMode::CaptureStdout
    NotCapturingStdout,
    /// The renderer has been destroyed.
    Destroyed,
}

impl fmt::Display for ScrollbackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotCapturingStdout => write!(
                f,
                "scrollback writes require external output mode capture-stdout"
            ),
            Self::Destroyed => write!(f, "scrollback writes require a live renderer"),
        }
    }
}

impl std::error::Error for ScrollbackError {}

/// What a [`ScrollbackWriter`] is told about the terminal before it builds its
/// tree.
///
/// Mirrors upstream `ScrollbackRenderContext`. Upstream carries an additional
/// `renderContext` field, which is its per-renderable service object; this
/// crate's renderables take no such object, so the context carries the terminal
/// measurements and active [`WidthMethod`] a writer actually reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollbackRenderContext {
    /// Terminal width in cells. A snapshot wider than this is clamped.
    pub width: u32,
    /// Terminal height in cells. Only a default for the snapshot height — a
    /// commit may be taller, because it scrolls rather than fits.
    pub height: u32,
    /// How far into the current terminal row the previous append reached,
    /// including commits still queued. Zero means the row is fresh.
    pub tail_column: u32,
    /// Active display-width calculation method for the terminal session.
    /// Defaults to [`WidthMethod::default()`].
    pub width_method: WidthMethod,
}

impl ScrollbackRenderContext {
    /// Build a scrollback render context using the default [`WidthMethod`].
    #[must_use]
    pub const fn new(width: u32, height: u32, tail_column: u32) -> Self {
        Self {
            width,
            height,
            tail_column,
            width_method: WidthMethod::WcWidth,
        }
    }

    /// Set the display-width method carried by this context.
    #[must_use]
    pub const fn with_width_method(mut self, width_method: WidthMethod) -> Self {
        self.width_method = width_method;
        self
    }
}

/// Drop guard for [`ScrollbackSnapshot`]'s optional teardown callback.
///
/// Kept as a field rather than a direct `Drop` implementation on
/// [`ScrollbackSnapshot`] so callers can move [`ScrollbackSnapshot::root`] out
/// while still running the teardown automatically when the snapshot drops.
struct ScrollbackTeardown {
    callback: Option<Box<dyn FnOnce()>>,
}

impl ScrollbackTeardown {
    fn new(callback: impl FnOnce() + 'static) -> Self {
        Self {
            callback: Some(Box::new(callback)),
        }
    }

    fn run(&mut self) {
        if let Some(callback) = self.callback.take() {
            callback();
        }
    }
}

impl Drop for ScrollbackTeardown {
    fn drop(&mut self) {
        self.run();
    }
}

impl fmt::Debug for ScrollbackTeardown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScrollbackTeardown")
            .field("pending", &self.callback.is_some())
            .finish()
    }
}

/// The tree a [`ScrollbackWriter`] wants committed, plus its newline intent.
///
/// Mirrors upstream `ScrollbackSnapshot`. `width`, `height`, and
/// `row_columns` are `None` to mean "take it from the tree"; upstream spells
/// the same thing `undefined`. Attach an optional cleanup hook with
/// [`with_teardown`](Self::with_teardown): it runs at most once, either when
/// [`run_teardown`](Self::run_teardown) is called or automatically when the
/// snapshot is dropped after commit.
#[derive(Debug)]
pub struct ScrollbackSnapshot {
    /// The tree to render. It is rendered under a private root, exactly as the
    /// live tree is, so a snapshot behaves the same wherever it is built.
    pub root: Box<dyn Renderable>,
    /// Snapshot width. Defaults to the root's width, then the terminal width;
    /// always clamped to at least 1 and at most the terminal width.
    pub width: Option<u32>,
    /// Snapshot height. Defaults to the root's height, then the terminal
    /// height; clamped to at least 1 and deliberately *not* capped, because a
    /// commit taller than the screen is a legitimate append.
    pub height: Option<u32>,
    /// How many columns of each row carry payload. Defaults to the snapshot
    /// width. Columns past this are never inspected, which is how a narrow
    /// payload avoids paying for a wide buffer.
    pub row_columns: Option<u32>,
    /// Open a fresh row before this commit if the previous one ended mid-row.
    /// Defaults to `true`.
    pub start_on_new_line: Option<bool>,
    /// Close the row after this commit's last row. Defaults to `true`.
    pub trailing_newline: Option<bool>,
    /// Optional teardown hook run once after commit or on drop.
    teardown: Option<ScrollbackTeardown>,
}

impl ScrollbackSnapshot {
    /// A snapshot of `root` with every option left at its default.
    #[must_use]
    pub const fn new(root: Box<dyn Renderable>) -> Self {
        Self {
            root,
            width: None,
            height: None,
            row_columns: None,
            start_on_new_line: None,
            trailing_newline: None,
            teardown: None,
        }
    }

    /// Set the snapshot width.
    #[must_use]
    pub const fn with_width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    /// Set the snapshot height.
    #[must_use]
    pub const fn with_height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }

    /// Set how many columns of each row carry payload.
    #[must_use]
    pub const fn with_row_columns(mut self, row_columns: u32) -> Self {
        self.row_columns = Some(row_columns);
        self
    }

    /// Set whether the commit opens a fresh row.
    #[must_use]
    pub const fn with_start_on_new_line(mut self, start_on_new_line: bool) -> Self {
        self.start_on_new_line = Some(start_on_new_line);
        self
    }

    /// Set whether the commit closes its last row.
    #[must_use]
    pub const fn with_trailing_newline(mut self, trailing_newline: bool) -> Self {
        self.trailing_newline = Some(trailing_newline);
        self
    }

    /// Attach an optional teardown callback run once after the snapshot is
    /// committed or when the snapshot is dropped.
    ///
    /// Replacing a previously attached callback discards the earlier callback
    /// without invoking it.
    #[must_use]
    pub fn with_teardown(mut self, teardown: impl FnOnce() + 'static) -> Self {
        if let Some(mut previous) = self.teardown.take() {
            previous.callback = None;
        }
        self.teardown = Some(ScrollbackTeardown::new(teardown));
        self
    }

    /// Whether an unrun teardown callback is attached to this snapshot.
    #[must_use]
    pub const fn has_teardown(&self) -> bool {
        self.teardown.is_some()
    }

    /// Run the attached teardown callback once, if one is pending.
    ///
    /// Calling this more than once is a no-op. If not called explicitly, the
    /// teardown callback runs automatically when the snapshot is dropped.
    pub fn run_teardown(&mut self) {
        if let Some(mut teardown) = self.teardown.take() {
            teardown.run();
        }
    }
}

/// Builds the tree for one scrollback commit.
///
/// Mirrors upstream's `ScrollbackWriter` function type. Every
/// `FnOnce(&ScrollbackRenderContext) -> ScrollbackSnapshot` implements it, so
/// a closure is the usual way to write one; the trait exists to give the
/// upstream name a home and to keep the renderer's signature readable.
pub trait ScrollbackWriter {
    /// Build the snapshot to commit.
    fn write(self, context: &ScrollbackRenderContext) -> ScrollbackSnapshot;
}

impl<F> ScrollbackWriter for F
where
    F: FnOnce(&ScrollbackRenderContext) -> ScrollbackSnapshot,
{
    fn write(self, context: &ScrollbackRenderContext) -> ScrollbackSnapshot {
        self(context)
    }
}

/// One rendered append, waiting to be emitted.
///
/// Mirrors upstream `ExternalOutputCommit`. Application writes and captured
/// host stdout produce the same struct, which is what makes their interleaving
/// deterministic.
#[derive(Debug)]
pub struct ScrollbackCommit {
    /// The rendered cells. Rows are emitted top to bottom.
    pub snapshot: OptimizedBuffer,
    /// How many columns of each row carry payload, clamped to the snapshot
    /// width at construction.
    pub row_columns: u32,
    /// Open a fresh row before this commit if the previous one ended mid-row.
    pub start_on_new_line: bool,
    /// Close the row after this commit's last row.
    pub trailing_newline: bool,
}

/// The payload of upstream's `external_output` renderer event.
///
/// Mirrors upstream `CliRendererExternalOutputEvent`, pinned head `da5507e1`,
/// `packages/core/src/renderer.ts:235-240`. It has the same four fields as
/// [`ScrollbackCommit`], because upstream emits the queued commit itself
/// (`renderer.ts:2441-2446`). This crate emits no renderer events
///. Upstream's event only observes; the commit is still
/// written. The matching observer is `peek` on
/// [`CliRenderer::scrollback_queue`](crate::retained::CliRenderer::scrollback_queue).
/// In split-footer mode call it before `render_frame`, which drains the queue.
/// [`CliRenderer::take_scrollback_commits`](crate::retained::CliRenderer::take_scrollback_commits)
/// consumes the commits, so in split-footer mode they never reach the output.
pub type CliRendererExternalOutputEvent = ScrollbackCommit;

impl ScrollbackCommit {
    /// Build a commit, clamping `row_columns` to the snapshot width the way
    /// upstream's `enqueueRenderedScrollbackCommit` does.
    #[must_use]
    pub fn new(
        snapshot: OptimizedBuffer,
        row_columns: Option<u32>,
        start_on_new_line: Option<bool>,
        trailing_newline: Option<bool>,
    ) -> Self {
        let width = snapshot.width();
        let row_columns = row_columns.unwrap_or(width).min(width);
        Self {
            snapshot,
            row_columns,
            start_on_new_line: start_on_new_line.unwrap_or(true),
            trailing_newline: trailing_newline.unwrap_or(true),
        }
    }

    /// The payload width of each row, trailing blanks trimmed.
    ///
    /// See [`snapshot_row_widths`] for what "trimmed" means and why.
    #[must_use]
    pub fn row_widths(&self) -> Vec<u32> {
        snapshot_row_widths(&self.snapshot, self.row_columns)
    }
}

/// Default memory cap for captured host stdout rows queued in split-footer mode:
/// 64 MiB (GH #47 / upstream PR #1856, ~9,700 rows at 80 columns).
///
/// Application commits from [`CliRenderer::write_to_scrollback`] and
/// [`ScrollbackSurface::commit_rows`] do not count toward this cap.
///
/// [`CliRenderer::write_to_scrollback`]: crate::retained::CliRenderer::write_to_scrollback
pub const DEFAULT_CAPTURED_STDOUT_MAX_BYTES: usize = 64 * 1024 * 1024;

/// Fixed per-row overhead charged to each queued captured stdout row (3 KiB,
/// matching upstream PR #1856).
const CAPTURED_STDOUT_ROW_OVERHEAD_BYTES: usize = 3 * 1024;

/// Per-cell weight charged to each queued captured stdout row (48 bytes/cell,
/// matching upstream PR #1856).
const CAPTURED_STDOUT_CELL_BYTES: usize = 48;

/// Memory weight accounted for one captured stdout [`ScrollbackCommit`]:
/// 3 KiB plus 48 bytes per cell (GH #47 / upstream PR #1856).
#[must_use]
pub fn captured_stdout_commit_bytes(commit: &ScrollbackCommit) -> usize {
    let cells =
        (commit.snapshot.width() as usize).saturating_mul(commit.snapshot.height() as usize);
    CAPTURED_STDOUT_ROW_OVERHEAD_BYTES
        .saturating_add(cells.saturating_mul(CAPTURED_STDOUT_CELL_BYTES))
}

/// Memory weight accounted for one captured stdout row before painting it into
/// an [`OptimizedBuffer`].
pub(crate) fn captured_stdout_row_bytes(row_columns: u32) -> usize {
    CAPTURED_STDOUT_ROW_OVERHEAD_BYTES
        .saturating_add((row_columns.max(1) as usize).saturating_mul(CAPTURED_STDOUT_CELL_BYTES))
}

#[derive(Debug)]
struct QueuedScrollbackCommit {
    commit: ScrollbackCommit,
    /// Whether this commit originated from captured host stdout (including
    /// coalesced `[N lines dropped]` placeholders) and counts toward the
    /// captured-stdout memory bound.
    captured_stdout: bool,
    /// Non-zero when this entry is a coalesced `[N lines dropped]` placeholder.
    dropped_lines: u64,
    /// Accounted captured-stdout bytes (`0` for non-captured writer/surface commits).
    accounted_bytes: usize,
}

/// A FIFO of commits waiting to be emitted.
///
/// Mirrors upstream's external-output queue. Ordering is the whole point:
/// application writes and captured stdout share one queue so that whichever
/// was enqueued first is emitted first, whatever produced it.
#[derive(Debug, Default)]
pub struct ScrollbackQueue {
    commits: VecDeque<QueuedScrollbackCommit>,
    captured_bytes: usize,
}

impl ScrollbackQueue {
    /// An empty queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a commit.
    pub fn push(&mut self, commit: ScrollbackCommit) {
        self.commits.push_back(QueuedScrollbackCommit {
            commit,
            captured_stdout: false,
            dropped_lines: 0,
            accounted_bytes: 0,
        });
    }

    /// Append a captured-stdout commit accounted toward the captured byte bound.
    pub(crate) fn push_captured(&mut self, commit: ScrollbackCommit, accounted_bytes: usize) {
        self.captured_bytes = self.captured_bytes.saturating_add(accounted_bytes);
        self.commits.push_back(QueuedScrollbackCommit {
            commit,
            captured_stdout: true,
            dropped_lines: 0,
            accounted_bytes,
        });
    }

    /// Insert a coalesced `[N lines dropped]` placeholder commit at `index`.
    pub(crate) fn insert_dropped_marker(
        &mut self,
        index: usize,
        commit: ScrollbackCommit,
        accounted_bytes: usize,
        dropped_lines: u64,
    ) {
        let pos = index.min(self.commits.len());
        self.captured_bytes = self.captured_bytes.saturating_add(accounted_bytes);
        self.commits.insert(
            pos,
            QueuedScrollbackCommit {
                commit,
                captured_stdout: true,
                dropped_lines,
                accounted_bytes,
            },
        );
    }

    fn shrink_if_oversized(&mut self) {
        let len = self.commits.len();
        let cap = self.commits.capacity();
        if len == 0 && cap > 64 {
            self.commits = VecDeque::new();
        } else if cap > len.saturating_mul(4).saturating_add(64) {
            self.commits.shrink_to(len.saturating_mul(2).max(64));
        }
    }

    /// Drop oldest captured-stdout entries until accounted captured bytes are
    /// `<= target_bytes` (preserving application writer/surface commits).
    ///
    /// Returns `(total_marker_lines, newly_dropped_real_lines, first_removed_index)`.
    /// Evicting an earlier `[M lines dropped]` placeholder carries its `M`
    /// forward into `total_marker_lines` without double-counting it in
    /// `newly_dropped_real_lines`.
    pub(crate) fn drop_oldest_captured_to(
        &mut self,
        target_bytes: usize,
    ) -> (u64, u64, Option<usize>) {
        if self.captured_bytes <= target_bytes {
            return (0, 0, None);
        }
        let mut total_marker_lines = 0_u64;
        let mut newly_dropped_real = 0_u64;
        let mut first_index = None;
        let mut kept_count = 0usize;
        let mut current_bytes = self.captured_bytes;
        self.commits.retain(|entry| {
            if entry.captured_stdout && current_bytes > target_bytes {
                if first_index.is_none() {
                    first_index = Some(kept_count);
                }
                current_bytes = current_bytes.saturating_sub(entry.accounted_bytes);
                if entry.dropped_lines > 0 {
                    total_marker_lines = total_marker_lines.saturating_add(entry.dropped_lines);
                } else {
                    total_marker_lines = total_marker_lines.saturating_add(1);
                    newly_dropped_real = newly_dropped_real.saturating_add(1);
                }
                false
            } else {
                kept_count += 1;
                true
            }
        });
        self.captured_bytes = current_bytes;
        self.shrink_if_oversized();
        (total_marker_lines, newly_dropped_real, first_index)
    }

    /// Accounted bytes currently held by queued captured-stdout commits.
    ///
    /// Application commits from [`CliRenderer::write_to_scrollback`](crate::retained::CliRenderer::write_to_scrollback)
    /// and [`ScrollbackSurface::commit_rows`] contribute `0`.
    #[must_use]
    pub const fn captured_stdout_bytes(&self) -> usize {
        self.captured_bytes
    }

    /// Inspect the oldest queued commit without removing it.
    pub(crate) fn peek_front(&self) -> Option<&ScrollbackCommit> {
        self.commits.front().map(|entry| &entry.commit)
    }

    /// Remove and return the oldest commit.
    pub fn pop(&mut self) -> Option<ScrollbackCommit> {
        let entry = self.commits.pop_front()?;
        self.captured_bytes = self.captured_bytes.saturating_sub(entry.accounted_bytes);
        self.shrink_if_oversized();
        Some(entry.commit)
    }

    /// Remove and return every commit, oldest first.
    pub fn drain(&mut self) -> Vec<ScrollbackCommit> {
        self.captured_bytes = 0;
        let out = self.commits.drain(..).map(|entry| entry.commit).collect();
        self.shrink_if_oversized();
        out
    }

    /// The queued commits, oldest first, without removing them.
    pub fn peek(&self) -> impl Iterator<Item = &ScrollbackCommit> {
        self.commits.iter().map(|entry| &entry.commit)
    }

    /// How many commits are queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commits.len()
    }

    /// Whether the queue is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commits.is_empty()
    }

    /// Discard every queued commit.
    pub fn clear(&mut self) {
        self.commits.clear();
        self.captured_bytes = 0;
        self.shrink_if_oversized();
    }
}

mod stdout_rows;
pub use stdout_rows::{
    StdoutRow, advance_tail_column, snapshot_row_widths, split_stdout_rows, stdout_snapshot_commit,
    stdout_snapshot_commits, tail_column_after_commit, write_commit,
};
pub(crate) use stdout_rows::{
    StdoutRowChunk, dropped_lines_marker_commit, stdout_row_chunks_at_with_width_method,
    tail_column_after_stdout_line,
};

#[cfg(test)]
mod tests;

//! Double-buffered terminal renderer with diff detection.
//!
//! This module provides [`Renderer`], the main entry point for rendering to
//! the terminal. It implements double-buffering with diff detection to minimize
//! the amount of ANSI output needed per frame.
//!
//! # Architecture
//!
//! The renderer maintains two buffers:
//! - **Back buffer**: Where your application draws (via [`Renderer::buffer`])
//! - **Front buffer**: The previous frame (used for diff detection)
//!
//! On [`present`](Renderer::present), the renderer computes which cells changed
//! and only outputs ANSI sequences for those cells. This dramatically reduces
//! output bandwidth for UIs that change incrementally.
//!
//! # Examples
//!
//!
//! # Hit Testing
//!
//! The renderer includes a hit grid for mouse interaction. Register clickable
//! areas with [`register_hit_area`](Renderer::register_hit_area) and query
//! them with [`hit_test`](Renderer::hit_test).

mod diff;
mod frame_budget;
mod gpu_export;
mod hitgrid;
mod lifecycle;
mod row_shift;
mod scroll;
mod sideband;
mod split_footer;
mod stats;
pub(crate) mod stdout_thread;
mod suspend_resume;
mod threaded;

pub use diff::{BufferDiff, DirtyRegion};
pub use frame_budget::{
    FrameBudgetCollector, FrameDeadlineMiss, FrameTimingSummary, TES_OS_03_FRAME_BUDGET,
    TES_OS_03_VIEWPORT,
};
pub use gpu_export::{
    DEFAULT_MAX_DAMAGE_RECTS, DEFAULT_MAX_SYNC_HOLD, DamageRect, GpuBackgroundRun,
    GpuExportOptions, GpuExportScope, GpuFrameExport, GpuFrameFeatures, GpuFrameMetadata,
    GpuSyncFrameState, GpuTextRun, coalesce_damage_rects, coalesce_damage_rects_into,
    export_buffer_frame,
};
pub use hitgrid::{HitGrid, HitRegion};
pub use sideband::FrameSideband;
pub use stats::{AllocatorStats, BuildOptions, NativeRenderStats};
pub use stdout_thread::{
    CloseOutputStatus, DEFAULT_STDOUT_CLOSE_MAX_WAIT, DEFAULT_STDOUT_CLOSE_STALL_TIMEOUT,
    STDOUT_THREAD_ENV, StdoutThreadState,
};
pub use threaded::{ThreadedRenderStats, ThreadedRenderer};

/// Policy controlling DEC private mode 2026 synchronized-output brackets around
/// each presented frame (GH #33 / upstream PR #1851).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SynchronizedOutputMode {
    /// Use detected terminal capability, dropping mode 2026 inside local
    /// multiplexers (`tmux`, `screen`, `zellij`) and over remote sessions
    /// (`SSH`/`mosh` or explicit `remote = true`) unless the terminal confirmed
    /// mode 2026 via DECRPM 2026.
    #[default]
    Auto,
    /// Always bracket frames with `CSI ? 2026 h` / `CSI ? 2026 l`.
    On,
    /// Never emit synchronized-output brackets.
    Off,
}

use crate::ansi::AnsiWriter;
use crate::ansi::sequences;
use crate::ansi::status::{StatusId, StatusReport};
use crate::buffer::{BoxOptions, BoxStyle, ClipRect, OptimizedBuffer, ScissorStack, TitleAlign};
use crate::color::Rgba;
use crate::error::Result as OpenTuiResult;
use crate::link::LinkPool;
use crate::terminal::{
    ClipboardTarget, ColorScheme, ConsoleWriter, CursorStyle, MousePointerStyle, Terminal,
    TerminalResponse, is_tty, stdin_is_non_canonical,
};
use crate::text::EditorView;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::io::{self, Stdout, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use split_footer::{PlacementReport, SplitFooter};

// ── terminal resume / suspend lifecycle ───────────────────────────
//
// Upstream parity: anomalyco/opentui #1008 — force a full repaint after
// the terminal resumes from suspend (SIGTSTP / SIGCONT or equivalent
// terminal restore). Without this, the diff-based renderer would only
// repaint changed cells after resume, leaving the rest of the screen
// blank or stale.

/// Set by a `SIGCONT` handler when the process resumes after suspend.
pub(crate) static RESUME_PENDING: AtomicBool = AtomicBool::new(false);

/// Count of resumes in this process, bumped next to each store of
/// [`RESUME_PENDING`]. It is only read, never taken, so the sideband walk
/// cannot lose a resume to the present that takes the repaint flag. It is
/// compared only for inequality, so a wrap does no harm.
pub(crate) static RESUME_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Set once [`register_resume_handler`] has run.
static RESUME_HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Whether [`register_resume_handler`] has already run.
///
/// Says only that the repaint-on-resume flag has an owner, not which `SIGCONT`
/// handler is installed: [`Terminal::install_suspend_handler`] installs a
/// superset of this one, and either may be the one in place.
pub(crate) fn resume_handler_installed() -> bool {
    RESUME_HANDLER_INSTALLED.load(Ordering::Acquire)
}

/// Install a `SIGCONT` handler that marks the next frame for full
/// repaint. Safe to call multiple times (idempotent). On platforms
/// without `SIGCONT` the function is a no-op.
///
/// Does nothing to `SIGCONT` if [`Terminal::install_suspend_handler`] has
/// already armed the terminal's own handler. That one sets this same repaint
/// flag *and* re-enters raw mode, so replacing it would silently drop the
/// raw-mode re-entry after `Ctrl+Z`; the check lives in `terminal::suspend`,
/// under the lock both installers take, so it holds whatever order the two are
/// called in and whether or not `debug_assert!` is compiled in.
///
/// Upstream parity: anomalyco/opentui commit `493ad8a` (#1008).
#[allow(unsafe_code)]
pub fn register_resume_handler() {
    #[cfg(target_family = "unix")]
    {
        use std::sync::Once;
        static INIT: Once = Once::new();
        // SAFETY: `resume_signal_handler` is a plain C function whose body is
        // one atomic store and one atomic `fetch_add` on lock-free atomics,
        // both async-signal-safe, and SIGCONT is not fatal. `Once` keeps
        // this to a single installation.
        INIT.call_once(|| {
            crate::terminal::suspend::install_sigcont_unless_owned(
                crate::terminal::suspend::handler_address(resume_signal_handler),
            );
        });
    }
    RESUME_HANDLER_INSTALLED.store(true, Ordering::Release);
}

#[cfg(target_family = "unix")]
// SAFETY: The C ABI matches `signal`; this handler uses only lock-free atomics.
extern "C" fn resume_signal_handler(_: libc::c_int) {
    RESUME_PENDING.store(true, Ordering::Release);
    RESUME_COUNT.fetch_add(1, Ordering::AcqRel);
}

/// Consume the resume-pending flag. Returns `true` exactly once after
/// each resume event.
pub(crate) fn take_resume_pending() -> bool {
    RESUME_PENDING.swap(false, Ordering::Acquire)
}

/// Whether a diffed frame would put no bytes on the terminal at all.
///
/// Separate from [`Renderer::present_diff`] so the condition can be tested on
/// its own in unit tests, and complemented by [`Renderer::new_with_writer`]
/// for end-to-end observation of emitted bytes.
///
/// An attached but empty sideband counts as nothing to emit; producers are
/// free to hand back an empty one rather than `None`.
fn frame_emits_nothing(dirty: &[diff::DirtyRegion], sideband: Option<&FrameSideband>) -> bool {
    dirty.is_empty() && sideband.is_none_or(FrameSideband::is_empty)
}

/// Write one frame as one write: the synchronized-output begin bracket, the
/// sideband bytes that precede the cells, the cell ANSI, the sideband bytes
/// that follow, and the end bracket, staged into one buffer and handed to the
/// terminal in a single `write_all` followed by one flush.
///
/// One write is the robust shape against every terminal: an end bracket
/// that lands in its own write can be split from the frame by a read
/// boundary, and a terminal that sees the split never closes the update
///. Staging removes the deliberate several-writes-per-
/// frame pattern; it cannot stop the kernel from splitting a frame larger
/// than the pty's output queue, which is the honest limit
///. Technique reference: uncurses
/// `Screen::write_frame` (MIT), idea only.
///
/// If the write fails, the end bracket is still written on its own so a
/// terminal that received the begin bracket does not stall on a half frame;
/// the original error is returned.
fn stage_frame_bytes_into(
    staged: &mut Vec<u8>,
    cell_ansi: &[u8],
    sideband: Option<&FrameSideband>,
    synchronized: bool,
) {
    staged.clear();
    let (before, after) = sideband.map_or((&[][..], &[][..]), |output| {
        (output.before_cells(), output.after_cells())
    });
    let brackets = if synchronized {
        sequences::sync::BEGIN.len() + sequences::sync::END.len()
    } else {
        0
    };
    let needed = brackets + before.len() + cell_ansi.len() + after.len();
    if staged.capacity() < needed {
        staged.reserve(needed - staged.len());
    }
    if synchronized {
        staged.extend_from_slice(sequences::sync::BEGIN.as_bytes());
    }
    staged.extend_from_slice(before);
    staged.extend_from_slice(cell_ansi);
    staged.extend_from_slice(after);
    if synchronized {
        staged.extend_from_slice(sequences::sync::END.as_bytes());
    }
}

fn write_frame_output_with_stage<W: Write>(
    terminal: &mut Terminal<W>,
    cell_ansi: &[u8],
    sideband: Option<&FrameSideband>,
    synchronized: bool,
    stage_buf: &mut Vec<u8>,
) -> io::Result<()> {
    let write_result = if !synchronized && sideband.is_none_or(FrameSideband::is_empty) {
        terminal.write_output(cell_ansi)
    } else {
        stage_frame_bytes_into(stage_buf, cell_ansi, sideband, synchronized);
        terminal.write_output(stage_buf)
    };
    if write_result.is_err() && synchronized {
        // Closing the update prevents the terminal from keeping a partial frame open.
        if let Err(error) = terminal.end_sync() {
            tracing::debug!(%error, "could not close synchronized output after a write failure");
        }
    }
    let flush_result = terminal.flush();
    write_result.and(flush_result)
}

fn write_frame_output<W: Write>(
    terminal: &mut Terminal<W>,
    cell_ansi: &[u8],
    sideband: Option<&FrameSideband>,
    synchronized: bool,
) -> io::Result<()> {
    let mut stage_buf = Vec::new();
    write_frame_output_with_stage(terminal, cell_ansi, sideband, synchronized, &mut stage_buf)
}

/// End a split-footer frame with the cursor at the start of the footer's last
/// row, where a resize finds it (see `SplitFooter::park_row`). The move is an
/// absolute `CUP`, because a frame can end in the pending-wrap state, where
/// the writer's tracked column is one past the real cursor.
fn park_split_footer_cursor<W: Write>(writer: &mut AnsiWriter<W>, split: Option<&SplitFooter>) {
    if let Some(row) = split.and_then(SplitFooter::park_row) {
        writer.move_cursor_absolute(row.saturating_sub(writer.row_origin()), 0);
    }
}

/// Renderer configuration options.
///
/// These options control terminal setup behavior when creating a [`Renderer`].
#[derive(Clone, Copy, Debug)]
pub struct RendererOptions {
    /// Use the alternate screen buffer.
    pub use_alt_screen: bool,
    /// Hide the cursor on start.
    pub hide_cursor: bool,
    /// Enable mouse tracking.
    pub enable_mouse: bool,
    /// Query terminal capabilities on startup.
    ///
    /// A renderer that queries also applies the width method that detection
    /// selected (for example [`WidthMethod::UnicodeWide`](crate::unicode::WidthMethod::UnicodeWide)
    /// on Ghostty 1.3 and later) as the global method, at construction and
    /// again when a probe reply changes it, unless the application has called
    /// [`set_width_method`](crate::unicode::set_width_method).
    ///
    /// The startup probe also turns pixel tracking on: after a resize to a
    /// new size, the reply to the resize's `CSI 14 t` refills the profile's
    /// pixel size. To learn the cell size without the probe and without the
    /// width method, leave this off and call
    /// [`Renderer::query_cell_pixel_size`].
    pub query_capabilities: bool,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self {
            use_alt_screen: true,
            hide_cursor: true,
            enable_mouse: true,
            query_capabilities: true,
        }
    }
}

impl RendererOptions {
    /// Set whether to enter the alternate screen buffer on startup.
    #[must_use]
    pub const fn with_alt_screen(mut self, use_alt_screen: bool) -> Self {
        self.use_alt_screen = use_alt_screen;
        self
    }

    /// Set whether to hide the hardware cursor on startup.
    #[must_use]
    pub const fn with_hide_cursor(mut self, hide_cursor: bool) -> Self {
        self.hide_cursor = hide_cursor;
        self
    }

    /// Set whether to enable terminal mouse tracking on startup.
    #[must_use]
    pub const fn with_mouse(mut self, enable_mouse: bool) -> Self {
        self.enable_mouse = enable_mouse;
        self
    }

    /// Set whether to query terminal capabilities on startup.
    #[must_use]
    pub const fn with_query_capabilities(mut self, query_capabilities: bool) -> Self {
        self.query_capabilities = query_capabilities;
        self
    }
}

/// Options for [`Renderer::reset_split_footer_for_replay_with`].
///
/// Upstream's counterpart is `SplitFooterReplayResetOptions { clearSavedLines }`
/// (`renderer.ts:338-340`). The default keeps the terminal's scrollback.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SplitFooterReplayResetOptions {
    /// Erase the terminal's scrollback too, with `ESC[3J`.
    pub clear_saved_lines: bool,
    /// Include the erase in the next frame, with the rows that fit and the
    /// footer repaint (upstream issue #1631). Synchronized output, if enabled,
    /// brackets that frame, not an arbitrarily large transcript. Closing before
    /// presentation cancels the reset. A failed write cannot undo accepted bytes.
    pub defer_until_next_frame: bool,
}

impl SplitFooterReplayResetOptions {
    /// Options that keep the terminal's scrollback and write immediately.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            clear_saved_lines: false,
            defer_until_next_frame: false,
        }
    }

    /// Set whether the reset erases the terminal's scrollback.
    #[must_use]
    pub const fn with_clear_saved_lines(mut self, clear_saved_lines: bool) -> Self {
        self.clear_saved_lines = clear_saved_lines;
        self
    }

    /// Set whether the screen clear waits for the next frame.
    #[must_use]
    pub const fn with_defer_until_next_frame(mut self, defer_until_next_frame: bool) -> Self {
        self.defer_until_next_frame = defer_until_next_frame;
        self
    }
}

/// The screen a [`Renderer`] draws on.
///
/// Upstream's `ScreenMode` (`renderer.ts:225`), with the split footer's
/// height carried in the mode. [`Renderer::new_with_options`] chooses the
/// alternate or the main screen through
/// [`RendererOptions::use_alt_screen`], [`Renderer::new_split_footer`]
/// chooses split-footer mode, [`Renderer::screen_mode`] reports the mode, and
/// [`Renderer::set_screen_mode`] switches it at runtime.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScreenMode {
    /// The alternate screen: the renderer draws the whole screen, and the
    /// screen it covered comes back when it leaves. Upstream's
    /// `"alternate-screen"`, and its default.
    AlternateScreen,
    /// The primary screen, drawn whole from its first row. Upstream's
    /// `"main-screen"`.
    MainScreen,
    /// A footer on the primary screen, with output appended above it into
    /// the terminal's scrollback; see [`Renderer::new_split_footer`].
    /// Upstream's `"split-footer"`.
    SplitFooter {
        /// The requested footer height, greater than 0. The footer drawn is
        /// this many rows, or the terminal's height when that is less.
        footer_height: u32,
    },
}

/// Record the first error of a sequence of steps that all run.
fn keep_first_error(slot: &mut Option<io::Error>, result: io::Result<()>) {
    if let Err(error) = result
        && slot.is_none()
    {
        *slot = Some(error);
    }
}

/// Rendering statistics.
#[derive(Clone, Debug, Default)]
pub struct RenderStats {
    /// Frames presented so far, including unchanged frames that wrote no cells.
    pub frames: u64,
    /// Time between the last two presented frames. The first frame measures from
    /// the creation of the renderer.
    pub last_frame_time: Duration,
    /// Cells written by the last frame: the changed cells for a diff, every cell
    /// for a full redraw, and 0 for an unchanged frame.
    pub last_frame_cells: usize,
    /// Frame rate implied by `last_frame_time`, in frames per second; 0 when that
    /// time is zero.
    pub fps: f32,
    /// Bytes held by the front and back cell buffers, measured at the last frame.
    pub buffer_bytes: usize,
    /// Bytes held by the front and back hit grids, measured at the last frame.
    pub hitgrid_bytes: usize,
    /// Sum of `buffer_bytes` and `hitgrid_bytes`.
    pub total_bytes: usize,
}

/// Cumulative and per-frame cell and byte write counters.
///
/// Additive counterpart to [`RenderStats`] that keeps `RenderStats` SemVer
/// minor-compatible for downstream callers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderThroughputStats {
    /// Total frames presented so far (including unchanged frames).
    pub frames: u64,
    /// Cells updated by the most recent presented frame (`0` for unchanged frames).
    pub last_frame_cells: usize,
    /// Cumulative cells updated across all presented frames.
    pub cells_changed: u64,
    /// Encoded ANSI/output bytes written by the most recent presented frame (`0` for unchanged frames).
    pub last_frame_bytes: usize,
    /// Cumulative encoded ANSI/output bytes written across all presented frames.
    pub bytes_written: u64,
}

/// Rectangle with unsigned coordinates for dirty-region tracking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left column, in cells.
    pub x: u32,
    /// Top row, in cells.
    pub y: u32,
    /// Width in cells.
    pub width: u32,
    /// Height in rows.
    pub height: u32,
}

impl Rect {
    /// Create a new rectangle.
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Check if this rectangle is empty (zero area).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    fn max_x(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    fn max_y(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    fn merge(&self, other: &Self) -> Self {
        let x1 = self.x.min(other.x);
        let y1 = self.y.min(other.y);
        let x2 = self.max_x().max(other.max_x());
        let y2 = self.max_y().max(other.max_y());
        Self::new(x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
    }

    fn intersects_or_touches(&self, other: &Self) -> bool {
        let x2 = self.max_x();
        let y2 = self.max_y();
        let ox2 = other.max_x();
        let oy_end = other.max_y();
        self.x <= ox2 && other.x <= x2 && self.y <= oy_end && other.y <= y2
    }

    fn clamp_to(&self, width: u32, height: u32) -> Option<Self> {
        if self.is_empty() {
            return None;
        }
        if self.x >= width || self.y >= height {
            return None;
        }
        let max_x = self.max_x().min(width);
        let max_y = self.max_y().min(height);
        let clamped = Self::new(
            self.x,
            self.y,
            max_x.saturating_sub(self.x),
            max_y.saturating_sub(self.y),
        );
        if clamped.is_empty() {
            None
        } else {
            Some(clamped)
        }
    }
}

/// Default single-frame terminal output byte limit: 8 MiB (GH #51 / upstream PR #1890).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Payload emitted when an encoded frame or split-footer scrollback commit
/// exceeds the active single-frame output byte limit (GH #51 / upstream PR #1890).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameDroppedEvent {
    /// Encoded byte length of the dropped frame or commit.
    pub bytes: usize,
    /// Active single-frame output byte limit.
    pub limit: usize,
}

impl FrameDroppedEvent {
    /// Construct a new dropped-frame event payload.
    #[must_use]
    pub const fn new(bytes: usize, limit: usize) -> Self {
        Self { bytes, limit }
    }
}

/// Fast deterministic 64-bit FNV-1a hash for deduplicating `frame:dropped`
/// events across unchanged repaints.
pub(crate) fn fnv1a_bytes(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

type FrameDroppedCallback =
    std::panic::AssertUnwindSafe<Box<dyn FnMut(FrameDroppedEvent) + Send + Sync>>;

/// CLI renderer with double buffering.
///
/// The renderer is the main entry point for terminal rendering. It manages:
/// - Double-buffered cell storage for flicker-free updates
/// - Diff-based output to minimize ANSI sequences
/// - Terminal state (cursor, alt screen, mouse tracking)
/// - Hit testing grid for mouse interaction
/// - Hyperlink pool for OSC 8 links
///
/// # Terminal Cleanup
///
/// The renderer implements [`Drop`] to restore terminal state automatically.
/// For explicit cleanup, call [`cleanup`](Self::cleanup). A renderer built
/// with [`new_unmanaged`](Self::new_unmanaged) restores nothing on drop.
///
/// # Thread Safety
///
/// `Renderer` is not `Send` because it holds a reference to stdout. Keep it
/// on the main thread and send drawing commands via channels if needed.
pub struct Renderer {
    width: u32,
    height: u32,

    front_buffer: OptimizedBuffer,
    back_buffer: OptimizedBuffer,

    terminal: Terminal<ConsoleWriter<Stdout>>,
    /// Hit areas for the last presented frame (used by `hit_test`).
    front_hit_grid: HitGrid,
    /// Hit areas being built for the next frame (populated by `register_hit_area`).
    back_hit_grid: HitGrid,
    layer_hit_grids: BTreeMap<u32, HitGrid>,
    hit_scissor: ScissorStack,
    link_pool: LinkPool,
    grapheme_pool: crate::grapheme_pool::GraphemePool,
    scratch_buffer: Vec<u8>,
    /// Reusable single-write staging buffer for synchronized/sideband frames
    /// so synchronous presents allocate zero bytes in steady state.
    frame_stage_buffer: Vec<u8>,
    /// The ANSI writer's encode buffer, kept between frames so a present
    /// allocates none.
    encode_buffer: Vec<u8>,
    /// Reusable diff to avoid per-frame allocation.
    cached_diff: BufferDiff,
    manual_dirty_regions: Vec<Rect>,
    /// Detect rows that moved between frames and emit them as one scroll.
    /// On only in the alternate screen: in the primary screen a scrolled-off
    /// row can land in the terminal's scrollback.
    scroll_optimization: bool,
    /// The scroll the next incremental frame must emit before its cells; the
    /// front buffer has already been shifted to match.
    pending_scroll: Option<scroll::ScrollPlan>,
    /// The row transforms the next incremental frame must emit before its
    /// cells; their rows in the front buffer have already been shifted to
    /// match, and their dirty regions rebuilt.
    pending_row_plans: Vec<row_shift::RowPlan>,
    /// Reusable scratch buffers for scroll detection (zero steady-state allocs).
    scroll_scratch: scroll::ScrollScratch,
    /// Reusable scratch buffers for row-shift planning (zero steady-state allocs).
    row_shift_scratch: row_shift::RowShiftScratch,

    layers: BTreeMap<u32, OptimizedBuffer>,
    active_hit_layer: u32,
    layers_dirty: bool,

    background: Rgba,
    /// `Some(on)` forces synchronized-output brackets on or off around every
    /// frame; `None` follows [`SynchronizedOutputMode::Auto`].
    sync_output_override: Option<bool>,
    /// Optional explicit override for remote-session mode 2026 policy (upstream PR #1851).
    remote_override: Option<bool>,
    force_redraw: bool,
    /// When true, verify every diffed or skipped frame against the full back
    /// buffer before swapping (GH #40 / upstream PR #1783).
    verify_frame_diff: bool,
    /// Maximum encoded bytes emitted in a single frame (`None` disables the limit;
    /// default `Some(DEFAULT_MAX_FRAME_BYTES)`, GH #51 / upstream PR #1890).
    max_frame_bytes: Option<usize>,
    /// Optional callback invoked once per distinct oversized dropped frame or commit.
    on_frame_dropped: Option<FrameDroppedCallback>,
    /// Content hash of the most recently dropped oversized frame, cleared when
    /// a frame writes cleanly so unchanged repaints do not spam `frame:dropped`.
    last_dropped_frame_hash: Option<u64>,
    /// Count of frames and split-footer commits dropped for exceeding `max_frame_bytes`.
    dropped_frames: u64,
    /// Cumulative encoded bytes dropped for exceeding `max_frame_bytes`.
    dropped_frame_bytes: u64,
    /// Queued `frame:dropped` events waiting to be forwarded to `CliRenderer` listeners.
    pending_frame_dropped_events: Vec<FrameDroppedEvent>,
    /// Whether the most recent `present` call dropped the frame for exceeding `max_frame_bytes`.
    last_present_dropped: bool,
    /// Encoded cell-buffer ANSI byte length of the last successfully written frame.
    last_written_cell_bytes: usize,
    /// Total encoded output bytes written for the last successfully written frame
    /// (including synchronized-output brackets and sideband bytes when written).
    last_written_frame_bytes: usize,
    /// Test seam: runs after the resume flag is consumed and before the frame
    /// is written, so a test can land a resume in the middle of a frame.
    #[cfg(test)]
    mid_frame_hook: Option<Box<dyn FnMut()>>,
    stats: RenderStats,
    throughput: RenderThroughputStats,
    last_present_at: Instant,
    capability_probe_pending: bool,
    /// Apply the detected width method globally (`query_capabilities`).
    applies_detected_width: bool,
    show_debug_overlay: bool,
    debug_overlay_position: (u32, u32),
    /// Footer state when the renderer draws in split-footer mode.
    split: Option<SplitFooter>,
    /// Split-footer state parked while on the alternate screen so a round trip
    /// `SplitFooter -> AlternateScreen -> SplitFooter` preserves history and
    /// footer placement (upstream PR #2041, GH #73). Dropped on resize or
    /// switching to `MainScreen`.
    parked_split: Option<SplitFooter>,
    /// The alternate screen in use was entered from the main screen, so the
    /// primary screen behind it holds a main-screen frame, and the cursor the
    /// terminal saved is where that frame left it, not the shell's.
    alt_covers_main_frame: bool,
    /// The sideband of frames held for a split-footer cursor report. Those
    /// frames wrote nothing, so their sideband goes out, once and first, with
    /// the next frame that is written.
    held_sideband: Option<FrameSideband>,
    /// Last terminal `(columns, rows)` observed from the OS before suspend or
    /// at startup, used on resume to distinguish an OS terminal resize during
    /// suspension from an explicit application resize (upstream PR #2181).
    last_terminal_size: Option<(u16, u16)>,
    /// Optional dedicated background stdout writer thread (GH #46).
    stdout_thread: Option<stdout_thread::StdoutThread>,
    /// Whether the caller explicitly called [`set_stdout_thread_enabled`](Self::set_stdout_thread_enabled).
    stdout_thread_explicitly_configured: bool,
    /// Whether [`suspend`](Self::suspend) paused an active stdout thread that
    /// [`resume`](Self::resume) should restart.
    resume_stdout_thread: bool,
    /// Latest frame coalesced while the background stdout thread was busy.
    coalesced_buffer: Option<OptimizedBuffer>,
    /// Whether `coalesced_buffer` holds an unsent frame awaiting writer idle.
    coalesced_pending: bool,
    /// Number of frames folded into `coalesced_buffer` while the writer was busy.
    coalesced_frames: u64,
    /// Stall timeout when draining queued stdout output during cleanup.
    stdout_close_stall_timeout: Duration,
    /// Maximum total wait when draining queued stdout output during cleanup.
    stdout_close_max_wait: Duration,
    /// Bounded coalesced damage rectangles from the most recent written or
    /// exported frame.
    last_frame_damage: Vec<DamageRect>,
    /// Reserved inline graphics regions from the most recent written or
    /// exported frame.
    last_frame_reserved_regions: Vec<Rect>,
    /// Monotonic sequence number incremented on each written or exported frame.
    export_frame_seq: u64,
    /// The shared front buffer contains cell changes not sent to the terminal.
    terminal_front_stale: bool,
}

mod renderer_access;
mod renderer_construct;
mod renderer_control;
mod renderer_present;
mod renderer_present_emit;

pub(crate) use renderer_construct::verify_frame_diff_env_enabled;

impl Drop for Renderer {
    fn drop(&mut self) {
        if self.terminal.restore_on_drop() {
            if let Err(error) = self.cleanup() {
                tracing::error!(%error, "renderer terminal cleanup failed during drop");
            }
        } else if self.stdout_thread.is_some() {
            // Unmanaged renderers restore no terminal modes, but still drain or
            // abort the background stdout thread within the close timeouts so
            // dropping on a stalled link cannot block indefinitely.
            let (_status, error) = self.stop_stdout_thread_with_timeouts();
            if let Some(error) = error {
                tracing::error!(%error, "background stdout thread stop failed during drop");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::float_cmp)] // Exact float comparison is intentional in tests

    mod construction;
    mod interaction;
    mod shared;
    mod unicode;
}

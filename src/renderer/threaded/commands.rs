//! Commands and replies for the threaded renderer.

use crate::ansi::status::{StatusId, StatusReport};
use crate::buffer::OptimizedBuffer;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::{FrameSideband, RendererOptions};
use crate::terminal::{ClipboardTarget, ColorScheme, CursorStyle, MousePointerStyle, ScannedInput};
use std::io::{self, Write};

/// Initial configuration passed from [`ThreadedRenderer`](super::ThreadedRenderer)
/// construction to the render thread.
pub(super) struct WorkerConfig {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) options: RendererOptions,
    pub(super) managed: bool,
    pub(super) split_footer_height: Option<u32>,
    pub(super) writer: Option<Box<dyn Write + Send>>,
}

/// Commands sent from main thread to render thread.
#[allow(clippy::large_enum_variant)] // Large variants move buffers to avoid per-frame heap allocations.
pub(super) enum RenderCommand {
    /// Submit a frame for synchronous rendering (waits for terminal write).
    Present {
        buffer: OptimizedBuffer,
        grapheme_pool: GraphemePool,
        link_pool: LinkPool,
        sideband: Option<FrameSideband>,
        /// Whether this frame may begin with a detected scroll. The handle's
        /// setting travels with each frame, so changing it needs no round
        /// trip.
        scroll_optimization: bool,
    },
    /// Submit a frame for non-blocking rendering (replies before terminal write).
    PresentAsync {
        buffer: OptimizedBuffer,
        grapheme_pool: GraphemePool,
        link_pool: LinkPool,
        sideband: Option<FrameSideband>,
        /// Whether this frame may begin with a detected scroll.
        scroll_optimization: bool,
    },
    /// Wait for any queued non-blocking frame writes to finish and return any
    /// deferred write error.
    FlushPendingPresent,
    /// Queue rows to append above the split footer on the next frame.
    AppendAboveFooter {
        rows: OptimizedBuffer,
        row_widths: Vec<u32>,
        start_on_new_line: bool,
        trailing_newline: bool,
    },
    /// Change the requested footer height in split-footer mode.
    SetSplitFooterHeight { footer_height: u32 },
    /// Clear the screen and restart the split footer for full output replay.
    ResetSplitFooterForReplay {
        clear_saved_lines: bool,
        defer_until_next_frame: bool,
    },
    /// Query the requested split-footer height, or `None` outside split-footer mode.
    QuerySplitFooterHeight,
    /// Resize the terminal.
    Resize { width: u32, height: u32 },
    /// Set cursor position and visibility.
    SetCursor { x: u32, y: u32, visible: bool },
    /// Set cursor style.
    SetCursorStyle { style: CursorStyle, blinking: bool },
    /// Set window title.
    SetTitle { title: String },
    /// Set the terminal mouse pointer shape.
    SetMousePointer(MousePointerStyle),
    /// Write UTF-8 text through OSC 52.
    WriteClipboard {
        target: ClipboardTarget,
        text: String,
    },
    /// Send a capability-gated desktop notification.
    Notify { title: String, body: String },
    /// Report, clear or update program status on the render thread's terminal.
    Status(StatusCommand),
    /// Force a full redraw on next present.
    Invalidate,
    /// Request indexed palette entries and default colors.
    RequestPalette { size: u16 },
    /// Request the colors needed to infer terminal theme mode.
    RequestThemeMode,
    /// Read the render thread's last inferred terminal theme mode.
    QueryColorScheme,
    /// Ask the render thread's terminal for its text area size in pixels.
    QueryCellPixelSize,
    /// Remove terminal probe replies from a chunk of input bytes.
    FeedInput {
        bytes: Vec<u8>,
        /// Also release bytes held mid-sequence (used on a read timeout).
        release_pending: bool,
    },
    /// Enter raw mode or arm a restore handler on the render thread's terminal.
    ArmTerminal(TerminalArm),
    /// Report whether the render thread's terminal owns the raw-mode guard.
    QueryRawMode,
    /// Return a clone of the render thread's terminal profile.
    ProfileSnapshot,
    /// Force synchronized-output brackets on or off, or follow detection.
    SetSynchronizedOutput(Option<bool>),
    /// Explicitly mark the session as remote (`true`) or local (`false`).
    SetRemote(bool),
    /// Shutdown the render thread. `attended` is true when a caller waits for
    /// the `ShutdownComplete` reply (`shutdown()`), and false when the
    /// renderer was dropped and nobody will read it.
    Shutdown { attended: bool },
}

/// Program status work for the render thread's terminal; one variant per
/// [`Terminal`](crate::terminal::Terminal) method.
#[derive(Clone, Debug)]
pub(super) enum StatusCommand {
    Set(StatusReport),
    Clear(Option<StatusId>),
    Progress(Option<u8>),
}

/// Terminal lifecycle work that must run where the `Terminal` lives.
///
/// The threaded renderer's `Terminal` is owned by the render thread, so the
/// raw-mode guard the restore handlers save their settings from can only be
/// created and read there, and explicit suspend/resume must run against that
/// same terminal. Each variant is one command round trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TerminalArm {
    /// Enter raw mode, giving the render thread's terminal the guard.
    RawMode,
    /// Choose whether entering raw mode arms the out-of-band restore paths.
    AutoRestore(bool),
    /// Restore the terminal on suspend and re-arm it on resume.
    SuspendHandler,
    /// Stop restoring the terminal on suspend.
    RemoveSuspendHandler,
    /// Restore the terminal when killed by `SIGINT` or `SIGTERM`.
    TerminateHandler,
    /// Return `SIGINT` and `SIGTERM` to the default action.
    RemoveTerminateHandler,
    /// Restore the terminal if the process panics.
    PanicHook,
    /// Hand the terminal back without stopping the process.
    Suspend,
    /// Take the terminal again after [`Suspend`](Self::Suspend).
    Resume,
}

/// Replies sent from render thread to main thread.
#[allow(clippy::large_enum_variant)] // Buffer replies intentionally avoid extra boxing/allocations.
pub(super) enum RenderReply {
    /// Terminal setup completed, or failed before the command loop started.
    StartupComplete(io::Result<()>),
    /// Frame resources and rendering result returned together. A frame
    /// that rendered carries the number of cells it updated and bytes written.
    FrameComplete {
        buffer: OptimizedBuffer,
        grapheme_pool: GraphemePool,
        link_pool: LinkPool,
        bytes_written: usize,
        result: io::Result<usize>,
    },
    /// Frame returned intact while the render thread's terminal is suspended.
    ///
    /// Nothing was written to the terminal and buffers were not swapped, so
    /// staged cells stay in the caller's back buffer until resume.
    FrameSuspended {
        buffer: OptimizedBuffer,
        grapheme_pool: GraphemePool,
        link_pool: LinkPool,
    },
    /// Resize completed, returning the resulting buffer dimensions and any
    /// terminal write failure.
    ResizeComplete {
        width: u32,
        height: u32,
        result: io::Result<()>,
    },
    /// All queued non-blocking presents have finished writing.
    FlushComplete(io::Result<()>),
    /// Split-footer height update completed, returning the active footer buffer
    /// height and result.
    SplitFooterHeightSet { height: u32, result: io::Result<()> },
    /// Current requested split-footer height, or `None` outside split-footer mode.
    SplitFooterHeight(Option<u32>),
    /// Cursor operation completed.
    CursorComplete(io::Result<()>),
    /// Title operation completed.
    TitleComplete(io::Result<()>),
    /// Pointer or clipboard operation completed.
    TerminalWriteComplete(io::Result<()>),
    /// Notification handled on the render thread's terminal.
    NotifyComplete(io::Result<()>),
    /// Invalidation acknowledged.
    InvalidateComplete,
    /// Input bytes with terminal replies removed, plus typed replies.
    InputFiltered(ScannedInput),
    /// Result of a palette or theme-mode query write.
    TerminalQueryComplete(io::Result<()>),
    /// Whether the pixel-size query was written.
    CellPixelQuery(io::Result<bool>),
    /// Last theme mode inferred by the render thread's terminal.
    ColorScheme(ColorScheme),
    /// Result of an [`RenderCommand::ArmTerminal`] request.
    TerminalArmed(io::Result<()>),
    /// Whether the render thread's terminal owns the raw-mode guard.
    RawMode(bool),
    /// Cloned snapshot of the render thread's terminal profile.
    ProfileSnapshot(crate::terminal::TerminalProfile),
    /// Shutdown complete, carrying the terminal-restore result so `shutdown()`
    /// can report a failed restore instead of dropping it.
    ShutdownComplete(io::Result<()>),
    /// Synchronized-output override applied.
    SyncOutputComplete,
    /// An error occurred.
    Error(String),
}

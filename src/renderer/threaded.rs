//! Threaded renderer with channel-based communication.
//!
//! This module provides [`ThreadedRenderer`], which owns terminal I/O on a
//! dedicated render thread. Public commands use bounded channel round trips;
//! [`ThreadedRenderer::present`] waits until that thread completes the frame.
//!
//! # Architecture
//!
//! ```text
//! Main Thread                         Render Thread
//! -----------                         -------------
//! draw into back_buffer
//! send Present(buffer, pool, links)  ─────────────▶
//!                                       receive
//!                                       diff against front
//!                                       write ANSI to terminal
//!                                       swap buffers
//! receive buffer  ◀─────────────────   send FrameComplete(buffer)
//! present returns; draw next frame
//! ```
//!
//! # Usage
//!

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use std::sync::mpsc::{Receiver, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod commands;
mod handle;
#[cfg(test)]
mod tests;
mod worker;

use commands::{RenderCommand, RenderReply, StatusCommand, TerminalArm};
use worker::render_thread_main;
#[cfg(test)]
use worker::{arm_terminal, filter_terminal_input, finish_shutdown, render_diff, render_full};

/// Bound renderer dimensions before they size any allocation.
///
/// A threaded renderer sizes three allocations from the caller's dimensions:
/// the cell buffers, the render thread's ANSI scratch buffer (20 bytes per
/// cell) and the cached diff (one eighth of the cell count). Only the cell
/// buffers clamp themselves, so without this the stored dimensions would
/// disagree with the buffer behind them and the scratch reservation would
/// follow the raw product: a garbage 100000x100000 size query asks for ~200 GB,
/// which aborts in `handle_alloc_error` under a container memory limit or
/// strict overcommit. Clamping here uses the same budget as the cell buffers,
/// so `size()` and the backing buffer always agree.
fn bound_dims(width: u32, height: u32) -> (u32, u32) {
    crate::buffer::bound_allocation(width, height, std::mem::size_of::<crate::Cell>())
}

/// Threaded renderer statistics.
#[derive(Clone, Debug, Default)]
pub struct ThreadedRenderStats {
    /// Total frames rendered.
    pub frames: u64,
    /// Last frame render time.
    pub last_frame_time: Duration,
    /// Last frame cells updated.
    pub last_frame_cells: usize,
    /// Approximate FPS.
    pub fps: f32,
}

/// Threaded renderer with channel-based communication.
///
/// The main thread owns this struct and uses it for drawing. Terminal I/O
/// happens on a separate render thread, but each public command waits for its
/// matching reply before returning to the caller.
///
/// # Ownership Model
///
/// Buffers are moved via channels, not shared:
/// - Main thread draws into `back_buffer`
/// - On `present()`, buffer is sent to render thread
/// - Render thread diffs, writes ANSI, then returns the buffer
/// - Main thread receives the buffer back for the next frame
///
/// This avoids sharing frame resources between threads and allocates no
/// buffer per frame: `present()` takes the back buffer to send it, leaving the
/// slot empty, and the render thread returns its previous front buffer to
/// refill that slot for the next frame. The two buffers ping-pong.
///
/// # Terminal Cleanup
///
/// The render thread restores the terminal on [`shutdown`](Self::shutdown)
/// and when the renderer is dropped. A renderer built with
/// [`new_unmanaged`](Self::new_unmanaged) restores nothing in either case.
pub struct ThreadedRenderer {
    /// Channel to send commands to render thread.
    tx: SyncSender<RenderCommand>,
    /// Channel to receive replies from render thread.
    rx: Receiver<RenderReply>,
    /// Handle to join the render thread.
    handle: Option<JoinHandle<()>>,

    /// Current back buffer for drawing.
    ///
    /// `None` only transiently, inside [`present_inner`](Self::present_inner)
    /// between taking the buffer to send and receiving it back; every public
    /// method observes it as `Some`. `Option::take` refills the slot with no
    /// per-frame allocation.
    back_buffer: Option<OptimizedBuffer>,
    /// Grapheme pool for multi-codepoint graphemes.
    grapheme_pool: GraphemePool,
    /// Link pool for hyperlinks.
    link_pool: LinkPool,

    /// Buffer dimensions.
    width: u32,
    height: u32,

    /// Background color for clear.
    background: Rgba,

    /// Statistics.
    stats: ThreadedRenderStats,
    throughput: super::RenderThroughputStats,
    last_present_at: Instant,

    /// Forced synchronized-output state, or `None` to follow the render
    /// thread's detected capability. Mirrors the direct renderer's override;
    /// the authoritative copy lives on the render thread, this is the
    /// handle-side cache returned by `synchronized_output_override`.
    sync_output_override: Option<bool>,
    /// Explicit remote-session override (`Some(true)`/`Some(false)`), or `None`
    /// to follow the render thread's detected remote capability.
    remote_override: Option<bool>,

    /// Detect rows that moved between frames and emit them as one scroll.
    /// Sent with every frame; see [`Self::set_scroll_optimization`].
    scroll_optimization: bool,
}

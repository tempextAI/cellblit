//! Cross-platform background stdout writer thread (GH #46 / upstream PRs #1858,
//! #1881, #1872, #1893).
//!
//! When enabled, a dedicated `"opentui-stdout"` thread takes ownership of the
//! terminal's [`ConsoleWriter<Stdout>`] and writes staged frames and control
//! sequences in strict FIFO order without blocking the application's input
//! loop. Large frames stream in bounded chunks so progress is tracked
//! continuously and slow-link shutdown can abort a stalled frame cleanly,
//! close synchronized output (`ESC[?2026l`), and restore terminal modes.

use std::collections::VecDeque;
use std::io::{self, Stdout, Write};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::ansi::sequences;
use crate::terminal::{ConsoleWriter, DeliveredModes};

/// Environment variable that disables the background stdout writer thread when
/// set to `"0"`, `"false"`, `"off"`, or `"no"` (case-insensitive).
pub const STDOUT_THREAD_ENV: &str = "OTUI_STDOUT_THREAD";

/// Default stall timeout during slow-link close when no output bytes advance.
pub const DEFAULT_STDOUT_CLOSE_STALL_TIMEOUT: Duration = Duration::from_secs(1);

/// Default maximum total time spent draining queued output during close.
pub const DEFAULT_STDOUT_CLOSE_MAX_WAIT: Duration = Duration::from_secs(10);

/// Frames up to this size are written in a single call for terminal atomicity;
/// larger frames stream in [`STREAM_CHUNK_BYTES`] chunks so slow links report
/// continuous progress and can abort promptly on close timeout.
const STREAM_CHUNK_THRESHOLD: usize = 4096;

/// Target chunk size when streaming large frames over the stdout thread.
const STREAM_CHUNK_BYTES: usize = 1024;

/// Maximum grace period spent waiting for a blocked real-OS stdout thread to
/// unwind after aborting on close timeout before falling back to a direct
/// restore write.
const REAL_STDOUT_RECLAIM_GRACE: Duration = Duration::from_millis(500);

/// Live activity state of the background stdout writer thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StdoutThreadState {
    /// No frame is currently queued or being written on the background thread.
    Idle,
    /// A frame is currently queued or being written on the background thread.
    InFlight,
}

/// Outcome of draining queued stdout output during
/// [`crate::renderer::Renderer::cleanup_with_close_status`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseOutputStatus {
    /// All queued output drained before terminal restoration ran.
    Drained,
    /// Queued output exceeded the stall or maximum-wait close timeout and was
    /// dropped so terminal restoration could run promptly.
    DroppedQueuedAfterTimeout,
}

/// Result of shutting down and reclaiming the background stdout thread.
pub struct ReclaimOutcome {
    pub writer: Option<ConsoleWriter<Stdout>>,
    /// True when a real-OS stdout thread was detached while a synchronized
    /// frame (`ESC[?2026h`) was still active, so the caller should emit
    /// `ESC[?2026l` before terminal restoration.
    pub sync_may_be_open: bool,
    /// Terminal modes observed in successful writes before shutdown.
    /// A detached stdout writer can still finish a write or flush later.
    pub delivered_modes: DeliveredModes,
    pub error: io::Result<()>,
}

/// Whether [`STDOUT_THREAD_ENV`] explicitly disables the background stdout thread.
pub fn stdout_thread_env_disabled() -> bool {
    std::env::var(STDOUT_THREAD_ENV).is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

struct PendingFrame {
    bytes: Vec<u8>,
    synchronized: bool,
}

enum QueuedItem {
    Control(Vec<u8>),
    Frame(PendingFrame),
    Flush,
}

struct SharedState {
    /// Single FIFO work queue preserving exact ordering between frames,
    /// terminal control writes, and explicit flushes.
    queue: VecDeque<QueuedItem>,
    /// True while the worker is executing any popped item (Control, Frame, or Flush).
    active_item: bool,
    /// True while the worker is actively writing a popped `Frame`.
    active_frame: bool,
    /// True while the active frame has `synchronized == true`.
    active_frame_synchronized: bool,
    /// Number of `QueuedItem::Frame` items currently sitting in `queue`.
    queued_frames: usize,
    bytes_written: u64,
    last_progress_at: Instant,
    abort_current_frame: bool,
    shutdown: bool,
    drop_on_shutdown: bool,
    last_error: Option<io::Error>,
    exited: bool,
    delivered_modes: DeliveredModes,
    reclaimed_writer: Option<ConsoleWriter<Stdout>>,
    recycled_frame_buffer: Option<Vec<u8>>,
}

impl SharedState {
    fn new(initial_modes: DeliveredModes) -> Self {
        Self {
            queue: VecDeque::new(),
            active_item: false,
            active_frame: false,
            active_frame_synchronized: false,
            queued_frames: 0,
            bytes_written: 0,
            last_progress_at: Instant::now(),
            abort_current_frame: false,
            shutdown: false,
            drop_on_shutdown: false,
            last_error: None,
            exited: false,
            delivered_modes: initial_modes,
            reclaimed_writer: None,
            recycled_frame_buffer: None,
        }
    }

    const fn is_frame_in_flight(&self) -> bool {
        self.active_frame || self.queued_frames > 0
    }

    fn is_busy(&self) -> bool {
        self.active_item || !self.queue.is_empty()
    }

    fn record_error(&mut self, error: io::Error) {
        if self.last_error.is_none() {
            self.last_error = Some(error);
        }
    }
}

struct SharedInner {
    state: Mutex<SharedState>,
    cv: Condvar,
}

/// Handle stored inside [`ConsoleWriter`] while the background stdout thread
/// owns the underlying writer so control sequences serialize through the worker
/// in strict FIFO order without interleaving with in-flight frames.
pub struct StdoutControlSink {
    inner: AssertUnwindSafe<Arc<SharedInner>>,
}

impl StdoutControlSink {
    fn lock_state(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.inner
            .0
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn write_control(&self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut state = self.lock_state();
        if state.exited {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "stdout writer thread has exited",
            ));
        }
        if !state.is_busy() {
            state.last_progress_at = Instant::now();
        }
        if let Some(QueuedItem::Control(existing)) = state.queue.back_mut() {
            existing.extend_from_slice(buf);
        } else {
            state.queue.push_back(QueuedItem::Control(buf.to_vec()));
        }
        drop(state);
        self.inner.0.cv.notify_all();
        Ok(buf.len())
    }

    pub fn flush_control(&self) -> io::Result<()> {
        let mut state = self.lock_state();
        if state.exited {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "stdout writer thread has exited",
            ));
        }
        if !state.is_busy() {
            state.last_progress_at = Instant::now();
        }
        if !matches!(state.queue.back(), Some(QueuedItem::Flush)) {
            state.queue.push_back(QueuedItem::Flush);
        }
        drop(state);
        self.inner.0.cv.notify_all();
        Ok(())
    }
}

/// Dedicated background stdout writer thread owned by [`crate::renderer::Renderer`].
pub struct StdoutThread {
    inner: AssertUnwindSafe<Arc<SharedInner>>,
    handle: Option<AssertUnwindSafe<JoinHandle<()>>>,
    custom_writer: bool,
}

impl StdoutThread {
    /// Spawn the `"opentui-stdout"` worker thread by detaching the underlying
    /// writer from `terminal_writer` and installing the control sink in its
    /// place. Restores `terminal_writer` unchanged if OS thread creation fails.
    pub fn spawn_from_writer(
        terminal_writer: &mut ConsoleWriter<Stdout>,
        custom_writer: bool,
        initial_modes: DeliveredModes,
    ) -> io::Result<Self> {
        let inner = Arc::new(SharedInner {
            state: Mutex::new(SharedState::new(initial_modes)),
            cv: Condvar::new(),
        });
        let worker_inner = Arc::clone(&inner);
        let sink = Arc::new(StdoutControlSink {
            inner: AssertUnwindSafe(Arc::clone(&inner)),
        });
        let writer = terminal_writer.detach_for_stdout_thread(sink);
        // Stash the writer in an Option across spawn so we can reinstall it
        // intact if OS thread creation fails.
        let handoff = Arc::new(Mutex::new(Some(writer)));
        let worker_handoff = Arc::clone(&handoff);

        let spawned = thread::Builder::new()
            .name("opentui-stdout".to_owned())
            .spawn(move || {
                let Some(writer) = worker_handoff
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take()
                else {
                    return;
                };
                run_worker(writer, &worker_inner);
            });

        match spawned {
            Ok(handle) => Ok(Self {
                inner: AssertUnwindSafe(inner),
                handle: Some(AssertUnwindSafe(handle)),
                custom_writer,
            }),
            Err(error) => {
                let writer = handoff
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(writer) = writer {
                    terminal_writer.restore_from_stdout_thread(writer);
                }
                Err(error)
            }
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.inner
            .0
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn state(&self) -> StdoutThreadState {
        let state = self.lock_state();
        if state.is_frame_in_flight() {
            StdoutThreadState::InFlight
        } else {
            StdoutThreadState::Idle
        }
    }

    pub fn take_error(&self) -> io::Result<()> {
        let mut state = self.lock_state();
        let error = state.last_error.take();
        drop(state);
        error.map_or(Ok(()), Err)
    }

    /// Reuse a previously written frame buffer if one is waiting, avoiding a
    /// fresh heap allocation on steady-state frames.
    pub fn take_recycled_frame_buffer(&self) -> Vec<u8> {
        self.lock_state()
            .recycled_frame_buffer
            .take()
            .unwrap_or_default()
    }

    /// Hand off one staged frame to the worker thread without blocking.
    pub fn submit_frame(&self, bytes: Vec<u8>, synchronized: bool) -> io::Result<()> {
        let mut state = self.lock_state();
        if let Some(error) = state.last_error.take() {
            return Err(error);
        }
        if state.exited {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "stdout writer thread has exited",
            ));
        }
        if !state.is_busy() {
            state.last_progress_at = Instant::now();
        }
        state.queue.push_back(QueuedItem::Frame(PendingFrame {
            bytes,
            synchronized,
        }));
        state.queued_frames = state.queued_frames.saturating_add(1);
        state.abort_current_frame = false;
        drop(state);
        self.inner.0.cv.notify_all();
        Ok(())
    }

    /// Block until the current in-flight frame, queued control bytes, and
    /// explicit flush finish on the worker thread.
    pub fn wait_until_idle(&self) -> io::Result<()> {
        let mut state = self.lock_state();
        if !state.exited {
            if !state.is_busy() {
                state.last_progress_at = Instant::now();
            }
            if !matches!(state.queue.back(), Some(QueuedItem::Flush)) {
                state.queue.push_back(QueuedItem::Flush);
            }
            self.inner.0.cv.notify_all();
        }
        while state.is_busy() && !state.exited {
            state = self
                .inner
                .0
                .cv
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let error = state.last_error.take();
        drop(state);
        error.map_or(Ok(()), Err)
    }

    /// Wait until all current work finishes or either `stall_timeout` (no byte
    /// progress) or `max_wait` (measured from `close_started`) expires.
    ///
    /// Returns `true` when all work drained before timeout, or `false` when a
    /// timeout fired.
    pub fn wait_for_idle_with_timeouts(
        &self,
        stall_timeout: Duration,
        max_wait: Duration,
        close_started: Instant,
    ) -> bool {
        let max_deadline = close_started.checked_add(max_wait);
        let mut state = self.lock_state();
        if !state.exited && !state.is_busy() {
            return true;
        }
        while state.is_busy() && !state.exited {
            let now = Instant::now();
            let stall_deadline = state.last_progress_at.checked_add(stall_timeout);
            let next_deadline = match (stall_deadline, max_deadline) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            let Some(deadline) = next_deadline else {
                state = self
                    .inner
                    .0
                    .cv
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            if now >= deadline {
                return false;
            }
            let wait_for = deadline.saturating_duration_since(now);
            let (guard, _) = self
                .inner
                .0
                .cv
                .wait_timeout(state, wait_for)
                .unwrap_or_else(PoisonError::into_inner);
            state = guard;
        }
        drop(state);
        true
    }

    /// Return a test observer for the point where close discards the queue.
    #[cfg(test)]
    pub(super) fn observe_queue_discard(&self) -> impl FnOnce() -> bool + use<> {
        let inner = Arc::clone(&self.inner.0);
        move || {
            let (state, _) = inner
                .cv
                .wait_timeout_while(
                    inner.state.lock().unwrap_or_else(PoisonError::into_inner),
                    Duration::from_secs(5),
                    |state| !state.drop_on_shutdown && !state.exited,
                )
                .unwrap_or_else(PoisonError::into_inner);
            let discarded = state.drop_on_shutdown;
            drop(state);
            discarded
        }
    }

    /// Shut down the worker thread and reclaim the underlying [`ConsoleWriter`].
    ///
    /// When `abort_and_drop` is `true`, any in-flight frame aborts at the next
    /// chunk boundary (closing synchronized output first if it was opened) and
    /// unsent queued items are discarded.
    pub fn shutdown_and_reclaim(mut self, abort_and_drop: bool) -> ReclaimOutcome {
        let mut state = self.lock_state();
        if abort_and_drop {
            state.abort_current_frame = true;
            state.drop_on_shutdown = true;
            state.queue.clear();
            state.queued_frames = 0;
        }
        state.shutdown = true;
        self.inner.0.cv.notify_all();

        if abort_and_drop && !self.custom_writer {
            let grace_deadline = Instant::now() + REAL_STDOUT_RECLAIM_GRACE;
            while !state.exited {
                let now = Instant::now();
                if now >= grace_deadline {
                    break;
                }
                let (guard, _) = self
                    .inner
                    .0
                    .cv
                    .wait_timeout(state, grace_deadline.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner);
                state = guard;
            }
            if !state.exited {
                // Real OS stdout is still blocked in a kernel write; detach the
                // join handle so terminal restore can attempt direct output.
                let sync_may_be_open = state.active_frame_synchronized;
                let delivered_modes = state.delivered_modes;
                let error = state.last_error.take();
                drop(state);
                drop(self.handle.take());
                return ReclaimOutcome {
                    writer: None,
                    sync_may_be_open,
                    delivered_modes,
                    error: error.map_or(Ok(()), Err),
                };
            }
        } else {
            while !state.exited {
                state = self
                    .inner
                    .0
                    .cv
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }

        let reclaimed = state.reclaimed_writer.take();
        let delivered_modes = state.delivered_modes;
        let error = state.last_error.take();
        drop(state);

        if let Some(handle) = self.handle.take()
            && handle.0.join().is_err()
        {
            tracing::error!("background stdout writer thread panicked during reclaim");
        }

        ReclaimOutcome {
            writer: reclaimed,
            sync_may_be_open: false,
            delivered_modes,
            error: error.map_or(Ok(()), Err),
        }
    }
}

impl Drop for StdoutThread {
    fn drop(&mut self) {
        let Some(handle) = self.handle.take() else {
            return;
        };
        {
            let mut state = self.lock_state();
            state.shutdown = true;
            drop(state);
            self.inner.0.cv.notify_all();
        }
        if handle.0.join().is_err() {
            tracing::error!("background stdout writer thread panicked during drop");
        }
    }
}

fn next_chunk_len(remaining: &[u8]) -> usize {
    if remaining.len() <= STREAM_CHUNK_BYTES {
        return remaining.len();
    }
    let mut end = STREAM_CHUNK_BYTES;
    let min_end = end.saturating_sub(3);
    while end > min_end && (remaining[end] & 0b1100_0000) == 0b1000_0000 {
        end -= 1;
    }
    end.max(1)
}

/// Ensures that even if a custom writer panics during `write_all` or `flush`,
/// the worker always clears busy flags, parks the writer, sets `exited = true`,
/// and wakes all waiting threads so `wait_until_idle`, `shutdown_and_reclaim`,
/// and `Drop` never deadlock.
struct WorkerExitGuard<'a> {
    inner: &'a SharedInner,
    writer: Option<ConsoleWriter<Stdout>>,
}

impl Drop for WorkerExitGuard<'_> {
    fn drop(&mut self) {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.active_item = false;
        state.active_frame = false;
        state.active_frame_synchronized = false;
        state.queue.clear();
        state.queued_frames = 0;
        if let Some(writer) = self.writer.take() {
            state.reclaimed_writer = Some(writer);
        }
        if std::thread::panicking() {
            state.record_error(io::Error::other("stdout writer thread panicked"));
        }
        state.exited = true;
        drop(state);
        self.inner.cv.notify_all();
    }
}

fn run_worker(writer: ConsoleWriter<Stdout>, inner: &SharedInner) {
    let mut guard = WorkerExitGuard {
        inner,
        writer: Some(writer),
    };

    loop {
        let next_item = {
            let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if state.shutdown && state.drop_on_shutdown {
                    state.queue.clear();
                    state.queued_frames = 0;
                    break None;
                }
                if let Some(item) = state.queue.pop_front() {
                    state.active_item = true;
                    state.last_progress_at = Instant::now();
                    if let QueuedItem::Frame(ref frame) = item {
                        state.queued_frames = state.queued_frames.saturating_sub(1);
                        state.active_frame = true;
                        state.active_frame_synchronized = frame.synchronized;
                    }
                    break Some(item);
                }
                if state.shutdown {
                    break None;
                }
                state = inner.cv.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
        };

        let Some(item) = next_item else {
            break;
        };

        let Some(writer) = guard.writer.as_mut() else {
            break;
        };

        match item {
            QueuedItem::Control(control_bytes) => {
                let (written, write_result) = write_control_packet(writer, &control_bytes);
                if written > 0 {
                    let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.delivered_modes.apply(&control_bytes[..written]);
                    state.bytes_written = state.bytes_written.saturating_add(written as u64);
                    state.last_progress_at = Instant::now();
                    drop(state);
                    inner.cv.notify_all();
                }
                let flush_result = writer.flush();
                let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.active_item = false;
                if let Err(error) = write_result.and(flush_result) {
                    state.record_error(error);
                }
                drop(state);
                inner.cv.notify_all();
            }
            QueuedItem::Frame(frame) => {
                write_worker_frame(writer, frame, inner);
            }
            QueuedItem::Flush => {
                let flush_result = writer.flush();
                let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.active_item = false;
                state.last_progress_at = Instant::now();
                if let Err(error) = flush_result {
                    state.record_error(error);
                }
                drop(state);
                inner.cv.notify_all();
            }
        }
    }
}

// Keep the accepted prefix even if the writer fails before the packet ends.
fn write_control_packet(writer: &mut impl Write, bytes: &[u8]) -> (usize, io::Result<()>) {
    let mut written = 0;
    while written < bytes.len() {
        match writer.write(&bytes[written..]) {
            Ok(0) => return (written, Err(io::ErrorKind::WriteZero.into())),
            Ok(count) => written += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return (written, Err(error)),
        }
    }
    (written, Ok(()))
}

fn write_worker_frame(
    writer: &mut ConsoleWriter<Stdout>,
    mut frame: PendingFrame,
    inner: &SharedInner,
) {
    let mut offset = 0usize;
    let total = frame.bytes.len();
    let mut write_error: Option<io::Error> = None;
    let mut aborted = false;

    if total <= STREAM_CHUNK_THRESHOLD {
        let abort_before = {
            let state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.abort_current_frame
        };
        if abort_before {
            aborted = true;
        } else {
            match writer.write_all(&frame.bytes) {
                Ok(()) => {
                    offset = total;
                    let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.bytes_written = state.bytes_written.saturating_add(total as u64);
                    state.last_progress_at = Instant::now();
                    drop(state);
                    inner.cv.notify_all();
                }
                Err(error) => {
                    write_error = Some(error);
                }
            }
        }
    } else {
        while offset < total {
            let abort_now = {
                let state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.abort_current_frame
            };
            if abort_now {
                aborted = true;
                break;
            }
            let chunk_len = next_chunk_len(&frame.bytes[offset..]);
            let chunk = &frame.bytes[offset..offset + chunk_len];
            match writer.write_all(chunk) {
                Ok(()) => {
                    offset += chunk_len;
                    let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
                    state.bytes_written = state.bytes_written.saturating_add(chunk_len as u64);
                    state.last_progress_at = Instant::now();
                    drop(state);
                    inner.cv.notify_all();
                }
                Err(error) => {
                    write_error = Some(error);
                    break;
                }
            }
        }
    }

    // If a synchronized frame failed mid-write (including on chunk 0 or a
    // single-write frame where `offset` is still 0 after partially writing
    // `ESC[?2026h`) or was aborted after at least one chunk went out, close
    // synchronized output (`ESC[?2026l`) before returning so subsequent
    // restore sequences are not buffered by the terminal.
    let interrupted_after_sync_begin =
        frame.synchronized && offset < total && (write_error.is_some() || (aborted && offset > 0));
    if interrupted_after_sync_begin
        && let Err(error) = writer.write_all(sequences::sync::END.as_bytes())
    {
        tracing::debug!(%error, "could not close synchronized output after interrupted frame");
    }

    let flush_result = writer.flush();

    let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.active_item = false;
    state.active_frame = false;
    state.active_frame_synchronized = false;
    if let Some(error) = write_error {
        state.record_error(error);
    } else if let Err(error) = flush_result {
        state.record_error(error);
    }
    const MAX_RECYCLED_FRAME_BUFFER: usize = 256 * 1024;
    if frame.bytes.capacity() <= MAX_RECYCLED_FRAME_BUFFER {
        frame.bytes.clear();
        state.recycled_frame_buffer = Some(frame.bytes);
    }
    drop(state);
    inner.cv.notify_all();
}

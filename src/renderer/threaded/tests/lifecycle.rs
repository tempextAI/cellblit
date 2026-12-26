//! Render-thread lifecycle tests.

use super::super::{
    RenderCommand, RenderReply, TerminalArm, ThreadedRenderStats, ThreadedRenderer, arm_terminal,
};
use super::support::{CapturingWriter, disconnected_test_renderer, test_threaded_renderer};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::{FrameSideband, RendererOptions};
use crate::terminal::Terminal;
use crate::{Cell, Style};
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// Upstream #789 / PR #1279: a render request arriving while a frame was
/// in flight was coalesced into a flag that the scheduling decision had
/// already read, so the loop went idle with the request still pending.
///
/// This renderer has no scheduler and no in-flight flag: `present` is
/// caller-driven and blocks until the frame comes back, so a burst of
/// requests is a burst of frames. The test locks that one-to-one
/// relationship — the property whose absence upstream lost a wakeup.
#[test]
fn a_burst_of_presents_renders_every_frame() -> io::Result<()> {
    const BURST: u64 = 8;
    const MAX_RENDER_COMMANDS: u64 = BURST + 2;
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let handle = thread::spawn(move || {
        let mut presented = 0_u64;
        for _ in 0..MAX_RENDER_COMMANDS {
            let Ok(command) = render_rx.recv() else {
                break;
            };
            match command {
                RenderCommand::Present {
                    buffer,
                    grapheme_pool,
                    link_pool,
                    ..
                } => {
                    presented += 1;
                    let _ = render_tx.send(RenderReply::FrameComplete {
                        buffer,
                        grapheme_pool,
                        link_pool,
                        bytes_written: 0,
                        result: Ok(0),
                    });
                }
                _ => break,
            }
        }
        presented
    });
    let mut renderer = ThreadedRenderer {
        tx,
        rx,
        handle: None,
        back_buffer: Some(OptimizedBuffer::new(1, 1)),
        grapheme_pool: GraphemePool::new(),
        link_pool: LinkPool::new(),
        width: 1,
        height: 1,
        background: Rgba::BLACK,
        stats: ThreadedRenderStats::default(),
        throughput: crate::renderer::RenderThroughputStats::default(),
        last_present_at: Instant::now(),
        sync_output_override: None,
        remote_override: None,
        scroll_optimization: false,
    };

    for _ in 0..BURST {
        renderer.present()?;
    }
    assert_eq!(
        renderer.stats.frames, BURST,
        "each present must count as a rendered frame"
    );
    drop(renderer);

    let presented = handle.join().map_err(|_| io::Error::other("test thread"))?;
    assert_eq!(presented, BURST, "no request may be coalesced away");
    Ok(())
}

/// Upstream PR #1170: a backpressured frame scheduled a retry after its
/// callback had stopped the renderer, reviving a cancelled loop.
///
/// Backpressure here is the bounded command channel, and a stopped
/// renderer is a joined render thread. A present after shutdown must fail
/// as disconnected — never restart the thread or count a frame.
#[test]
fn present_after_shutdown_does_not_revive_the_render_thread() -> io::Result<()> {
    const MAX_COMMANDS: usize = 8;
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let handle = thread::spawn(move || {
        for _ in 0..MAX_COMMANDS {
            let Ok(command) = render_rx.recv() else {
                return;
            };
            match command {
                RenderCommand::Present {
                    buffer,
                    grapheme_pool,
                    link_pool,
                    ..
                } => {
                    let _ = render_tx.send(RenderReply::FrameComplete {
                        buffer,
                        grapheme_pool,
                        link_pool,
                        bytes_written: 0,
                        result: Ok(0),
                    });
                }
                RenderCommand::Shutdown { .. } => {
                    let _ = render_tx.send(RenderReply::ShutdownComplete(Ok(())));
                    return;
                }
                _ => return,
            }
        }
    });
    let mut renderer = ThreadedRenderer {
        tx,
        rx,
        handle: Some(handle),
        back_buffer: Some(OptimizedBuffer::new(1, 1)),
        grapheme_pool: GraphemePool::new(),
        link_pool: LinkPool::new(),
        width: 1,
        height: 1,
        background: Rgba::BLACK,
        stats: ThreadedRenderStats::default(),
        throughput: crate::renderer::RenderThroughputStats::default(),
        last_present_at: Instant::now(),
        sync_output_override: None,
        remote_override: None,
        scroll_optimization: false,
    };

    renderer.present()?;
    renderer.shutdown_internal()?;

    let Err(error) = renderer.present() else {
        return Err(io::Error::other(
            "a stopped renderer must not render another frame",
        ));
    };
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert!(renderer.handle.is_none(), "no thread may be revived");
    assert_eq!(renderer.stats.frames, 1, "the failed frame is not counted");
    Ok(())
}

/// The buffer round-trips with no per-frame allocation, proven by content.
///
/// The two buffers ping-pong: a cell drawn before the first present is
/// carried to the render thread as the new front buffer, and the second
/// present returns that same buffer. Asserting the drawn cell survives two
/// presents proves the allocation was reused, not replaced by a fresh blank
/// one (which is what a per-frame `OptimizedBuffer::new` would produce).
/// Ending in `shutdown()` returning `Ok(())` is the happy-path contract.
#[test]
fn present_round_trip_then_shutdown_reports_ok() -> io::Result<()> {
    let mut renderer = test_threaded_renderer(4, 2);
    renderer.buffer().set(0, 0, Cell::new('X', Style::NONE));
    renderer.present()?;
    renderer.present()?;
    assert_eq!(
        renderer
            .buffer()
            .get(0, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('X'),
        "the drawn cell round-trips back, so the buffer was reused not reallocated"
    );
    assert_eq!(renderer.stats.frames, 2, "both frames round-trip");
    renderer.shutdown()
}

/// A failed present must leave `back_buffer` refilled, never `None`.
///
/// The render thread returns the buffer only on `FrameComplete`; on an
/// `Error` reply (or a dead thread) `present` takes the buffer and none
/// comes back, so the error arms must restore a blank slot. Otherwise the
/// slot stays `None`, breaking the field invariant, and the next `buffer()`
/// silently allocates one inside `back_buffer_mut` — reintroducing the
/// per-frame allocation this change removes. The follow-up present proves
/// the renderer recovers and the refilled buffer round-trips.
#[test]
fn a_failed_present_refills_the_back_buffer_slot() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let handle = thread::spawn(move || {
        // First present fails; the second echoes the buffer straight back.
        if let Ok(RenderCommand::Present { .. }) = render_rx.recv() {
            let _ = render_tx.send(RenderReply::Error("render failed".to_string()));
        }
        if let Ok(RenderCommand::Present {
            buffer,
            grapheme_pool,
            link_pool,
            ..
        }) = render_rx.recv()
        {
            let _ = render_tx.send(RenderReply::FrameComplete {
                buffer,
                grapheme_pool,
                link_pool,
                bytes_written: 0,
                result: Ok(0),
            });
        }
    });
    let mut renderer = disconnected_test_renderer(tx, rx);
    renderer.handle = Some(handle);

    let first = renderer.present();
    assert!(first.is_err(), "the render thread reported a frame error");
    assert!(
        renderer.back_buffer.is_some(),
        "a failed present must refill the back buffer slot, not leave it None"
    );

    renderer.buffer().set(0, 0, Cell::new('Z', Style::NONE));
    renderer.present()?;
    assert_eq!(
        renderer
            .buffer()
            .get(0, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('Z'),
        "the recovered buffer round-trips through the render thread"
    );

    if let Some(handle) = renderer.handle.take() {
        handle
            .join()
            .map_err(|_| io::Error::other("test render thread panicked"))?;
    }
    Ok(())
}

#[derive(Default)]
struct SharedWriterState {
    bytes: Vec<u8>,
    fail_writes: bool,
}

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<SharedWriterState>>);

impl SharedWriter {
    fn take_bytes(&self) -> io::Result<Vec<u8>> {
        self.0
            .lock()
            .map(|mut guard| std::mem::take(&mut guard.bytes))
            .map_err(|_| io::Error::other("shared writer lock poisoned"))
    }

    fn set_fail_writes(&self, fail: bool) -> io::Result<()> {
        self.0
            .lock()
            .map(|mut guard| guard.fail_writes = fail)
            .map_err(|_| io::Error::other("shared writer lock poisoned"))
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| io::Error::other("shared writer lock poisoned"))?;
        if guard.fail_writes {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "injected writer failure",
            ));
        }
        guard.bytes.extend_from_slice(buf);
        drop(guard);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let guard = self
            .0
            .lock()
            .map_err(|_| io::Error::other("shared writer lock poisoned"))?;
        if guard.fail_writes {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "injected flush failure",
            ));
        }
        drop(guard);
        Ok(())
    }
}

fn bytes_contain(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

#[cfg(unix)]
#[test]
fn suspend_suppresses_frames_preserves_buffer_and_resume_repaints_full() -> io::Result<()> {
    let writer = SharedWriter::default();
    let options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: true,
        enable_mouse: true,
        query_capabilities: false,
    };
    let mut renderer = ThreadedRenderer::new_with_writer(4, 2, options, Box::new(writer.clone()))?;
    let _ = writer.take_bytes()?;

    // Negative control: while not suspended, presents write frame bytes normally.
    renderer.buffer().set(0, 0, Cell::new('A', Style::NONE));
    renderer.present()?;
    let first_frame = writer.take_bytes()?;
    assert!(
        first_frame.contains(&b'A'),
        "active first present must emit drawn cell A"
    );
    assert_eq!(renderer.stats().frames, 1);

    renderer.buffer().set(0, 0, Cell::new('A', Style::NONE));
    renderer.buffer().set(1, 0, Cell::new('B', Style::NONE));
    renderer.present()?;
    let second_frame = writer.take_bytes()?;
    assert!(
        second_frame.contains(&b'B'),
        "active incremental present must emit updated cell B"
    );
    assert_eq!(renderer.stats().frames, 2);

    // Explicit suspend restores modes to the shell and suppresses frame output.
    renderer.suspend()?;
    let suspend_bytes = writer.take_bytes()?;
    assert!(
        bytes_contain(&suspend_bytes, b"\x1b[?1049l"),
        "suspend must leave alternate screen"
    );
    assert!(
        bytes_contain(&suspend_bytes, b"\x1b[?25h"),
        "suspend must show cursor"
    );

    // A second suspend while already suspended is a no-op.
    renderer.suspend()?;
    assert_eq!(
        writer.take_bytes()?,
        Vec::<u8>::new(),
        "repeated suspend must emit no bytes"
    );

    // Stage changes while suspended; present writes 0 bytes and keeps the buffer intact.
    renderer.clear();
    renderer.buffer().set(2, 0, Cell::new('S', Style::NONE));
    renderer.buffer().set(3, 1, Cell::new('T', Style::NONE));
    renderer.present()?;
    renderer.present_with_sideband(FrameSideband::new(b"BEFORE".to_vec(), b"AFTER".to_vec()))?;
    assert_eq!(
        writer.take_bytes()?,
        Vec::<u8>::new(),
        "present while suspended must emit zero bytes"
    );
    assert_eq!(
        renderer.stats().frames,
        2,
        "suspended presents must not increment rendered frame count"
    );
    assert_eq!(
        renderer
            .buffer()
            .get(2, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('S'),
        "staged cell S must survive suspended presents"
    );
    assert_eq!(
        renderer
            .buffer()
            .get(3, 1)
            .and_then(|cell| cell.content.as_char()),
        Some('T'),
        "staged cell T must survive suspended presents"
    );

    // Resume re-enters modes and forces a full repaint of the preserved buffer.
    renderer.resume()?;
    let resume_bytes = writer.take_bytes()?;
    assert!(
        bytes_contain(&resume_bytes, b"\x1b[?1049h"),
        "resume must re-enter alternate screen"
    );
    assert!(
        bytes_contain(&resume_bytes, b"\x1b[?25l"),
        "resume must hide cursor again"
    );

    renderer.present()?;
    let repainted = writer.take_bytes()?;
    assert!(
        repainted.contains(&b'S') && repainted.contains(&b'T'),
        "first present after resume must paint staged cells S and T"
    );
    assert_eq!(
        renderer.stats().last_frame_cells,
        8,
        "first present after resume must repaint all 4x2 cells"
    );
    assert_eq!(renderer.stats().frames, 3);

    // Settle both buffers identically, verify unchanged present emits 0 bytes,
    // then verify suspend+resume forces a full repaint even with 0 diff cells.
    for _ in 0..2 {
        renderer.clear();
        renderer.buffer().set(0, 0, Cell::new('Q', Style::NONE));
        renderer.present()?;
    }
    let _ = writer.take_bytes()?;

    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('Q', Style::NONE));
    renderer.present()?;
    assert_eq!(
        writer.take_bytes()?,
        Vec::<u8>::new(),
        "negative control: unchanged active present writes zero bytes"
    );

    renderer.suspend()?;
    let _ = writer.take_bytes()?;
    renderer.resume()?;
    let _ = writer.take_bytes()?;

    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('Q', Style::NONE));
    renderer.present()?;
    let full_after_resume = writer.take_bytes()?;
    assert!(
        full_after_resume.contains(&b'Q'),
        "post-resume present must repaint even when cell contents match front buffer"
    );
    assert_eq!(renderer.stats().last_frame_cells, 8);

    // Calling resume when not suspended is a no-op and does not force a repaint.
    renderer.resume()?;
    assert_eq!(
        writer.take_bytes()?,
        Vec::<u8>::new(),
        "resume when not suspended must emit no bytes"
    );
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('Q', Style::NONE));
    renderer.present()?;
    assert_eq!(
        writer.take_bytes()?,
        Vec::<u8>::new(),
        "no-op resume must not force a redundant full repaint"
    );

    renderer.shutdown()
}

#[test]
fn lifecycle_controls_execute_on_render_thread_and_update_terminal() -> io::Result<()> {
    let mut terminal = Terminal::new(CapturingWriter(Rc::new(RefCell::new(Vec::new()))));
    assert!(terminal.auto_restore(), "auto_restore starts enabled");
    arm_terminal(&mut terminal, TerminalArm::AutoRestore(false))?;
    assert!(
        !terminal.auto_restore(),
        "AutoRestore(false) must disable auto_restore on the terminal"
    );
    arm_terminal(&mut terminal, TerminalArm::AutoRestore(true))?;
    assert!(
        terminal.auto_restore(),
        "AutoRestore(true) must re-enable auto_restore on the terminal"
    );
    arm_terminal(&mut terminal, TerminalArm::RemoveSuspendHandler)?;
    arm_terminal(&mut terminal, TerminalArm::RemoveTerminateHandler)?;
    #[cfg(unix)]
    {
        let Err(error) = arm_terminal(&mut terminal, TerminalArm::TerminateHandler) else {
            return Err(io::Error::other(
                "TerminateHandler without raw mode must fail with InvalidInput",
            ));
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        arm_terminal(&mut terminal, TerminalArm::Suspend)?;
        assert!(
            terminal.is_suspended(),
            "Suspend must mark the terminal suspended"
        );
        arm_terminal(&mut terminal, TerminalArm::Resume)?;
        assert!(
            !terminal.is_suspended(),
            "Resume must clear the terminal suspended flag"
        );
    }

    let writer = SharedWriter::default();
    let mut renderer = ThreadedRenderer::new_unmanaged_with_writer(4, 2, Box::new(writer.clone()))?;
    renderer.set_auto_restore(false)?;
    renderer.set_auto_restore(true)?;
    renderer.remove_suspend_handler()?;
    renderer.remove_terminate_handler()?;
    assert_eq!(
        writer.take_bytes()?,
        Vec::<u8>::new(),
        "lifecycle configuration and handler removal must not write ANSI bytes"
    );
    #[cfg(unix)]
    {
        let Err(error) = renderer.install_terminate_handler() else {
            return Err(io::Error::other(
                "install_terminate_handler without raw mode must fail",
            ));
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    renderer.shutdown()
}

#[test]
fn install_terminate_handler_round_trips_ok_and_error() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut renderer = disconnected_test_renderer(tx, rx);

    render_tx
        .send(RenderReply::TerminalArmed(Ok(())))
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "queue ok reply"))?;
    renderer.install_terminate_handler()?;
    let RenderCommand::ArmTerminal(arm) = render_rx
        .recv()
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "receive arm command"))?
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected ArmTerminal command",
        ));
    };
    assert_eq!(arm, TerminalArm::TerminateHandler);

    render_tx
        .send(RenderReply::TerminalArmed(Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "raw mode is not active",
        ))))
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "queue error reply"))?;
    let Err(error) = renderer.install_terminate_handler() else {
        return Err(io::Error::other(
            "expected render thread InvalidInput error to propagate",
        ));
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    Ok(())
}

#[test]
fn lifecycle_and_suspend_controls_report_broken_pipe_when_worker_is_gone() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    drop(render_rx);
    let (_render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut renderer = disconnected_test_renderer(tx, rx);

    let Err(err) = renderer.set_auto_restore(false) else {
        return Err(io::Error::other(
            "set_auto_restore must fail on a closed worker",
        ));
    };
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

    let Err(err) = renderer.install_terminate_handler() else {
        return Err(io::Error::other(
            "install_terminate_handler must fail on a closed worker",
        ));
    };
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

    let Err(err) = renderer.remove_suspend_handler() else {
        return Err(io::Error::other(
            "remove_suspend_handler must fail on a closed worker",
        ));
    };
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

    let Err(err) = renderer.remove_terminate_handler() else {
        return Err(io::Error::other(
            "remove_terminate_handler must fail on a closed worker",
        ));
    };
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

    let Err(err) = renderer.suspend() else {
        return Err(io::Error::other("suspend must fail on a closed worker"));
    };
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

    let Err(err) = renderer.resume() else {
        return Err(io::Error::other("resume must fail on a closed worker"));
    };
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);

    Ok(())
}

#[cfg(unix)]
#[test]
fn suspend_and_resume_propagate_writer_errors_and_preserve_repaint() -> io::Result<()> {
    let writer = SharedWriter::default();
    let options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: true,
        enable_mouse: true,
        query_capabilities: false,
    };
    let mut renderer = ThreadedRenderer::new_with_writer(4, 2, options, Box::new(writer.clone()))?;
    for _ in 0..2 {
        renderer.clear();
        renderer.buffer().set(0, 0, Cell::new('K', Style::NONE));
        renderer.present()?;
    }
    let _ = writer.take_bytes()?;

    writer.set_fail_writes(true)?;
    let Err(suspend_err) = renderer.suspend() else {
        return Err(io::Error::other(
            "suspend must surface write failure from the render thread",
        ));
    };
    assert_eq!(suspend_err.kind(), io::ErrorKind::BrokenPipe);

    let Err(resume_err) = renderer.resume() else {
        return Err(io::Error::other(
            "resume must surface write failure from the render thread",
        ));
    };
    assert_eq!(resume_err.kind(), io::ErrorKind::BrokenPipe);

    writer.set_fail_writes(false)?;
    let _ = writer.take_bytes()?;

    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('K', Style::NONE));
    renderer.present()?;
    let recovered = writer.take_bytes()?;
    assert!(
        recovered.contains(&b'K'),
        "full repaint must still run after recovering from a failed resume write"
    );
    assert_eq!(renderer.stats().last_frame_cells, 8);

    renderer.shutdown()
}

#[derive(Default)]
struct GateWriterState {
    bytes: Vec<u8>,
    blocked: bool,
    in_write: bool,
    fail_writes: bool,
}

#[derive(Clone, Default)]
struct GateWriter {
    inner: Arc<(Mutex<GateWriterState>, Condvar)>,
}

impl GateWriter {
    fn set_blocked(&self, blocked: bool) -> io::Result<()> {
        let (lock, cvar) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
        guard.blocked = blocked;
        drop(guard);
        cvar.notify_all();
        Ok(())
    }

    fn set_fail_writes(&self, fail: bool) -> io::Result<()> {
        let (lock, _) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
        guard.fail_writes = fail;
        drop(guard);
        Ok(())
    }

    fn wait_until_in_write(&self, timeout: Duration) -> io::Result<bool> {
        let (lock, cvar) = &*self.inner;
        Ok(cvar
            .wait_timeout_while(
                lock.lock()
                    .map_err(|_| io::Error::other("gate writer lock poisoned"))?,
                timeout,
                |state| !state.in_write,
            )
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?
            .0
            .in_write)
    }

    fn is_in_write(&self) -> io::Result<bool> {
        let (lock, _) = &*self.inner;
        let guard = lock
            .lock()
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
        let active = guard.in_write;
        drop(guard);
        Ok(active)
    }

    fn take_bytes(&self) -> io::Result<Vec<u8>> {
        let (lock, _) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
        let out = std::mem::take(&mut guard.bytes);
        drop(guard);
        Ok(out)
    }
}

impl Write for GateWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (lock, cvar) = &*self.inner;
        let mut guard = lock
            .lock()
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
        if guard.blocked {
            guard.in_write = true;
            cvar.notify_all();
            while guard.blocked {
                guard = cvar
                    .wait(guard)
                    .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
            }
            guard.in_write = false;
            cvar.notify_all();
        }
        if guard.fail_writes {
            drop(guard);
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "injected gate writer failure",
            ));
        }
        guard.bytes.extend_from_slice(buf);
        drop(guard);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let (lock, _) = &*self.inner;
        let guard = lock
            .lock()
            .map_err(|_| io::Error::other("gate writer lock poisoned"))?;
        if guard.fail_writes {
            drop(guard);
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "injected gate flush failure",
            ));
        }
        drop(guard);
        Ok(())
    }
}

/// Split-footer mode on `ThreadedRenderer`: draws footer at the bottom of the
/// screen, commits lines above the footer inside the scroll region without
/// clobbering the footer, resizes the footer buffer on `set_split_footer_height`,
/// resets the screen on `reset_split_footer_for_replay`, and rejects invalid
/// calls on non-split-footer renderers (negative control).
#[test]
fn split_footer_threaded_renders_appends_resizes_and_resets_for_replay() -> io::Result<()> {
    let options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: false,
    };

    // Negative control 1: zero footer height is rejected at construction.
    let zero_writer = SharedWriter::default();
    let Err(zero_err) =
        ThreadedRenderer::new_split_footer_with_writer(20, 6, 0, options, Box::new(zero_writer))
    else {
        return Err(io::Error::other(
            "split-footer construction with height 0 must fail",
        ));
    };
    assert_eq!(zero_err.kind(), io::ErrorKind::InvalidInput);

    let Err(zero_default_err) = ThreadedRenderer::new_split_footer(0, options) else {
        return Err(io::Error::other("new_split_footer with height 0 must fail"));
    };
    assert_eq!(zero_default_err.kind(), io::ErrorKind::InvalidInput);

    // Negative control 2: a non-split-footer ThreadedRenderer reports None from
    // split_footer_height() and rejects split-footer operations with InvalidInput.
    let plain_writer = SharedWriter::default();
    let mut plain = ThreadedRenderer::new_unmanaged_with_writer(20, 6, Box::new(plain_writer))?;
    assert_eq!(
        plain.split_footer_height(),
        None,
        "non-split-footer renderer must report None"
    );
    let Err(plain_append_err) =
        plain.append_above_footer(OptimizedBuffer::new(20, 1), vec![0], true, true)
    else {
        return Err(io::Error::other(
            "append_above_footer must fail outside split-footer mode",
        ));
    };
    assert_eq!(plain_append_err.kind(), io::ErrorKind::InvalidInput);
    let Err(plain_height_err) = plain.set_split_footer_height(2) else {
        return Err(io::Error::other(
            "set_split_footer_height must fail outside split-footer mode",
        ));
    };
    assert_eq!(plain_height_err.kind(), io::ErrorKind::InvalidInput);
    let Err(plain_reset_err) = plain.reset_split_footer_for_replay(false) else {
        return Err(io::Error::other(
            "reset_split_footer_for_replay must fail outside split-footer mode",
        ));
    };
    assert_eq!(plain_reset_err.kind(), io::ErrorKind::InvalidInput);
    plain.shutdown()?;

    // Positive path: create a 20x6 terminal with a 2-row split footer.
    let writer = SharedWriter::default();
    let mut renderer = ThreadedRenderer::new_split_footer_with_writer(
        20,
        6,
        2,
        options,
        Box::new(writer.clone()),
    )?;
    assert_eq!(
        renderer.size(),
        (20, 2),
        "handle buffer size must match the footer dimensions"
    );
    assert_eq!(
        renderer.buffer().size(),
        (20, 2),
        "back buffer must have footer height"
    );
    assert_eq!(renderer.split_footer_height(), Some(2));

    let mut parser = vt100::Parser::new(
        std::num::NonZeroU16::new(6).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(20).unwrap_or(std::num::NonZeroU16::MIN),
        100,
    );
    let startup_bytes = writer.take_bytes()?;
    assert!(
        !bytes_contain(&startup_bytes, b"\x1b[?1049h"),
        "split-footer mode must not enter the alternate screen"
    );
    parser.process(&startup_bytes);

    // Draw the 2-row footer and present; it must settle at rows 4..6 (bottom).
    renderer.clear();
    renderer.buffer().draw_text(0, 0, "FOOTER-TOP", Style::NONE);
    renderer.buffer().draw_text(0, 1, "FOOTER-BOT", Style::NONE);
    renderer.present()?;
    let frame1 = writer.take_bytes()?;
    parser.process(&frame1);
    assert!(
        parser
            .screen()
            .rows(0, 20)
            .nth(4)
            .is_some_and(|row| row.starts_with("FOOTER-TOP")),
        "first footer row must render at row 4 of a 6-row terminal"
    );
    assert!(
        parser
            .screen()
            .rows(0, 20)
            .nth(5)
            .is_some_and(|row| row.starts_with("FOOTER-BOT")),
        "second footer row must render at row 5 of a 6-row terminal"
    );

    // Append 5 committed lines above the footer; scroll region keeps footer intact.
    for index in 1..=5 {
        let mut line = OptimizedBuffer::new(20, 1);
        line.draw_text(0, 0, &format!("hist-{index}"), Style::NONE);
        renderer.append_above_footer(line, vec![6], true, true)?;
    }
    renderer.clear();
    renderer.buffer().draw_text(0, 0, "FOOTER-TOP", Style::NONE);
    renderer.buffer().draw_text(0, 1, "FOOTER-BOT", Style::NONE);
    renderer.present()?;
    let frame2 = writer.take_bytes()?;
    assert!(
        bytes_contain(&frame2, b"\x1b[1;4r"),
        "appending past the output area must constrain scrolling to rows 1..=4 above the footer"
    );
    parser.process(&frame2);
    let screen_text = parser.screen().contents();
    assert!(
        screen_text.contains("hist-5"),
        "latest committed line must appear above the footer"
    );
    assert!(
        parser
            .screen()
            .rows(0, 20)
            .nth(4)
            .is_some_and(|row| row.starts_with("FOOTER-TOP")),
        "appending lines above the footer must not clobber footer row 0"
    );
    assert!(
        parser
            .screen()
            .rows(0, 20)
            .nth(5)
            .is_some_and(|row| row.starts_with("FOOTER-BOT")),
        "appending lines above the footer must not clobber footer row 1"
    );

    // Reject height 0 on an active split-footer renderer without mutating size.
    let Err(bad_height_err) = renderer.set_split_footer_height(0) else {
        return Err(io::Error::other(
            "set_split_footer_height(0) must fail with InvalidInput",
        ));
    };
    assert_eq!(bad_height_err.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(renderer.size(), (20, 2));

    // Grow footer height from 2 to 3 rows and verify handle and output resize cleanly.
    renderer.set_split_footer_height(3)?;
    assert_eq!(renderer.size(), (20, 3));
    assert_eq!(renderer.buffer().size(), (20, 3));
    assert_eq!(renderer.split_footer_height(), Some(3));
    renderer.clear();
    renderer.buffer().draw_text(0, 0, "GROW-0", Style::NONE);
    renderer.buffer().draw_text(0, 1, "GROW-1", Style::NONE);
    renderer.buffer().draw_text(0, 2, "GROW-2", Style::NONE);
    renderer.present()?;
    let frame3 = writer.take_bytes()?;
    parser.process(&frame3);
    assert!(
        parser
            .screen()
            .rows(0, 20)
            .nth(3)
            .is_some_and(|row| row.starts_with("GROW-0")),
        "grown 3-row footer must start at row 3"
    );
    assert!(
        parser
            .screen()
            .rows(0, 20)
            .nth(5)
            .is_some_and(|row| row.starts_with("GROW-2")),
        "grown 3-row footer must end at row 5"
    );

    // Replay reset clears the visible screen (and scrollback when requested).
    renderer.reset_split_footer_for_replay(true)?;
    let reset_bytes = writer.take_bytes()?;
    assert!(
        bytes_contain(&reset_bytes, b"\x1b[2J"),
        "reset_split_footer_for_replay must erase the screen"
    );
    assert!(
        bytes_contain(&reset_bytes, b"\x1b[3J"),
        "reset_split_footer_for_replay(true) must erase saved scrollback lines"
    );
    parser.process(&reset_bytes);
    let after_reset = parser.screen().contents();
    assert!(
        !after_reset.contains("hist-5") && !after_reset.contains("GROW-0"),
        "replay reset must clear previous history and footer rows from the screen"
    );

    // A failing write during replay reset with pending appended rows surfaces the I/O error.
    let mut pending_line = OptimizedBuffer::new(20, 1);
    pending_line.draw_text(0, 0, "queued", Style::NONE);
    renderer.append_above_footer(pending_line, vec![6], true, true)?;
    writer.set_fail_writes(true)?;
    let Err(replay_io_err) = renderer.reset_split_footer_for_replay(false) else {
        return Err(io::Error::other(
            "replay reset must surface writer I/O failures",
        ));
    };
    assert_eq!(replay_io_err.kind(), io::ErrorKind::BrokenPipe);
    writer.set_fail_writes(false)?;

    // Terminal resize keeps the buffer sized to the clamped footer height.
    renderer.resize(24, 8)?;
    assert_eq!(renderer.size(), (24, 3));
    assert_eq!(renderer.buffer().size(), (24, 3));

    renderer.shutdown()
}

/// Non-blocking present (`zjweio`) returns immediately while the terminal
/// writer is blocked in `write()`, whereas default `present()` blocks until
/// the writer finishes (negative control proving the contract difference).
#[test]
fn present_nonblocking_returns_before_terminal_write_while_default_present_blocks() -> io::Result<()>
{
    let writer = GateWriter::default();
    let mut renderer = ThreadedRenderer::new_unmanaged_with_writer(8, 2, Box::new(writer.clone()))?;

    // Arm the slow-link gate so `write()` blocks until explicitly released.
    writer.set_blocked(true)?;
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('N', Style::NONE));

    // Non-blocking present must return immediately BEFORE the writer is unblocked.
    renderer.present_nonblocking()?;
    assert!(
        writer.wait_until_in_write(Duration::from_secs(2))?,
        "render thread must enter the blocked terminal write after present_nonblocking returns"
    );
    assert!(
        writer.is_in_write()?,
        "writer must still be blocked inside write() after present_nonblocking returned"
    );
    assert_eq!(renderer.stats().frames, 1);

    // Caller can immediately stage the next frame while the previous write is still blocked.
    renderer.clear();
    renderer.buffer().set(1, 0, Cell::new('M', Style::NONE));
    assert_eq!(
        renderer
            .buffer()
            .get(1, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('M')
    );

    // Release the gate and explicitly synchronize via flush_pending_present().
    writer.set_blocked(false)?;
    renderer.flush_pending_present()?;
    let async_bytes = writer.take_bytes()?;
    assert!(
        async_bytes.contains(&b'N'),
        "background write must emit non-blocking frame N once unblocked"
    );

    // Sideband variant also returns before write and flushes sideband + cells.
    writer.set_blocked(true)?;
    renderer.present_nonblocking_with_sideband(FrameSideband::new(
        b"SB-PRE".to_vec(),
        b"SB-POST".to_vec(),
    ))?;
    assert!(
        writer.wait_until_in_write(Duration::from_secs(2))?,
        "sideband non-blocking present must also unblock caller before write completes"
    );
    writer.set_blocked(false)?;
    renderer.flush_pending_present()?;
    let sideband_bytes = writer.take_bytes()?;
    assert!(
        bytes_contain(&sideband_bytes, b"SB-PRE")
            && sideband_bytes.contains(&b'M')
            && bytes_contain(&sideband_bytes, b"SB-POST"),
        "non-blocking sideband frame must emit before-bytes, cell M, and after-bytes"
    );

    // Negative control: default synchronous `present()` MUST block while the writer is blocked.
    writer.set_blocked(true)?;
    renderer.clear();
    renderer.buffer().set(2, 0, Cell::new('S', Style::NONE));
    let (done_tx, done_rx) = mpsc::channel();
    let caller = thread::spawn(move || {
        let result = renderer.present();
        if done_tx.send(()).is_err() {
            tracing::debug!("synchronous present test receiver dropped");
        }
        (renderer, result)
    });

    assert!(
        writer.wait_until_in_write(Duration::from_secs(2))?,
        "render thread must enter blocked write for synchronous present"
    );
    assert!(
        done_rx.recv_timeout(Duration::from_millis(50)).is_err(),
        "default present() must stay blocked until the terminal write completes"
    );

    writer.set_blocked(false)?;
    done_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| io::Error::other("synchronous present did not finish after unblocking"))?;
    let (renderer, sync_result) = caller
        .join()
        .map_err(|_| io::Error::other("synchronous present thread panicked"))?;
    sync_result?;
    let sync_bytes = writer.take_bytes()?;
    assert!(
        sync_bytes.contains(&b'S'),
        "synchronous present must emit frame S before returning"
    );

    renderer.shutdown()
}

/// Deferred write errors from `present_nonblocking` (`BrokenPipe`) surface
/// cleanly on `flush_pending_present`, on the next `present_nonblocking`, and
/// on `shutdown`, while keeping buffers intact and allowing full recovery.
#[test]
fn present_nonblocking_surfaces_broken_pipe_on_flush_next_present_and_shutdown() -> io::Result<()> {
    let writer = GateWriter::default();
    let mut renderer = ThreadedRenderer::new_unmanaged_with_writer(6, 2, Box::new(writer.clone()))?;

    // 1. Deferred BrokenPipe surfaces on flush_pending_present() and is cleared once read.
    writer.set_fail_writes(true)?;
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('E', Style::NONE));
    renderer.present_nonblocking()?;
    let Err(flush_err) = renderer.flush_pending_present() else {
        return Err(io::Error::other(
            "flush_pending_present must surface BrokenPipe from failed non-blocking write",
        ));
    };
    assert_eq!(flush_err.kind(), io::ErrorKind::BrokenPipe);
    renderer.flush_pending_present()?;

    // Recovery after clearing writer failure repaints cleanly.
    writer.set_fail_writes(false)?;
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('R', Style::NONE));
    renderer.present_nonblocking()?;
    renderer.flush_pending_present()?;
    let recovered = writer.take_bytes()?;
    assert!(
        recovered.contains(&b'R'),
        "recovery frame after BrokenPipe must repaint cell R"
    );

    // 2. Deferred BrokenPipe surfaces on the next present_nonblocking() without losing the staged frame.
    writer.set_fail_writes(true)?;
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('F', Style::NONE));
    renderer.present_nonblocking()?;

    renderer.clear();
    renderer.buffer().set(1, 0, Cell::new('G', Style::NONE));
    let Err(next_err) = renderer.present_nonblocking() else {
        return Err(io::Error::other(
            "next present_nonblocking must surface BrokenPipe from the previous frame",
        ));
    };
    assert_eq!(next_err.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(
        renderer
            .buffer()
            .get(1, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('G'),
        "surfacing a deferred error must return the caller's staged buffer intact"
    );

    writer.set_fail_writes(false)?;
    renderer.present_nonblocking()?;
    renderer.flush_pending_present()?;
    let after_next = writer.take_bytes()?;
    assert!(
        after_next.contains(&b'G'),
        "retry present after surfacing deferred error must write preserved cell G"
    );

    // 3. Deferred BrokenPipe surfaces on shutdown() when no flush or present follows.
    writer.set_fail_writes(true)?;
    renderer.clear();
    renderer.buffer().set(2, 0, Cell::new('H', Style::NONE));
    renderer.present_nonblocking()?;
    let Err(shutdown_err) = renderer.shutdown() else {
        return Err(io::Error::other(
            "shutdown must surface unconsumed deferred write error",
        ));
    };
    assert_eq!(shutdown_err.kind(), io::ErrorKind::BrokenPipe);

    // 4. Negative control: disconnected worker reports BrokenPipe and restores buffers.
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    drop(render_rx);
    let (_render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut disconnected = disconnected_test_renderer(tx, rx);
    disconnected.buffer().set(0, 0, Cell::new('D', Style::NONE));
    let Err(disc_present_err) = disconnected.present_nonblocking() else {
        return Err(io::Error::other(
            "present_nonblocking on disconnected worker must fail",
        ));
    };
    assert_eq!(disc_present_err.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(
        disconnected
            .buffer()
            .get(0, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('D'),
        "disconnected present_nonblocking must restore the back buffer"
    );
    let Err(disc_flush_err) = disconnected.flush_pending_present() else {
        return Err(io::Error::other(
            "flush_pending_present on disconnected worker must fail",
        ));
    };
    assert_eq!(disc_flush_err.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(
        disconnected.split_footer_height(),
        None,
        "disconnected renderer must report None from split_footer_height"
    );

    Ok(())
}

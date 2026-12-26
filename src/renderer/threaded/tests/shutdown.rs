//! Shutdown and terminal-restore failure tests.

use super::super::{RenderCommand, RenderReply, finish_shutdown};
use super::support::disconnected_test_renderer;
use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// nfh9rq: `shutdown()` returns `io::Result<()>`, so a terminal-restore
/// failure on the render thread must reach the caller instead of being
/// dropped by a `let _ =`. The render thread carries the cleanup result in
/// `ShutdownComplete`; this locks that a restore error surfaces from
/// `shutdown()` and that the thread is still joined.
#[test]
fn shutdown_surfaces_a_render_thread_cleanup_failure() {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let handle = thread::spawn(move || {
        if matches!(render_rx.recv(), Ok(RenderCommand::Shutdown { .. })) {
            let _ = render_tx.send(RenderReply::ShutdownComplete(Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "terminal restore write failed",
            ))));
        }
    });
    let mut renderer = disconnected_test_renderer(tx, rx);
    renderer.handle = Some(handle);

    let error = renderer
        .shutdown_internal()
        .expect_err("a restore failure carried in ShutdownComplete must surface");
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert!(
        renderer.handle.is_none(),
        "the render thread is joined even when it reports a restore failure"
    );
}

/// Collects the formatted tracing output written on the threads that
/// install its dispatcher, so a test can count the error lines it logs.
#[derive(Clone, Default)]
struct ErrorLogCapture(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

struct ErrorLogWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl Write for ErrorLogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("log capture lock poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for ErrorLogCapture {
    type Writer = ErrorLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        ErrorLogWriter(std::sync::Arc::clone(&self.0))
    }
}

impl ErrorLogCapture {
    fn dispatch(&self) -> tracing::Dispatch {
        tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .with_writer(self.clone())
                .with_ansi(false)
                .without_time()
                .with_target(false)
                .finish(),
        )
    }

    /// Count the logged error lines that contain `text`.
    fn error_lines_with(&self, text: &str) -> usize {
        let bytes = self.0.lock().map_or_default(|b| b.clone());
        String::from_utf8_lossy(&bytes)
            .lines()
            .filter(|line| line.contains("ERROR") && line.contains(text))
            .count()
    }
}

const RESTORE_FAILURE: &str = "terminal restore write failed";

/// Stand in for the render thread: answer one `Shutdown` through the
/// thread's own reply path with a failed terminal restore while `dispatch`
/// collects what the thread logs, then signal `done`.
fn spawn_failing_cleanup_thread(
    render_rx: Receiver<RenderCommand>,
    render_tx: SyncSender<RenderReply>,
    dispatch: tracing::Dispatch,
    done: mpsc::Sender<()>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::callsite::rebuild_interest_cache();
            if let Ok(RenderCommand::Shutdown { attended }) = render_rx.recv() {
                let cleanup = Err(io::Error::new(io::ErrorKind::BrokenPipe, RESTORE_FAILURE));
                finish_shutdown(&render_tx, attended, cleanup);
            }
        });
        let _ = done.send(());
    })
}

/// 1lkivf: a renderer dropped without `shutdown()` leaves no caller to
/// read the shutdown reply, so a failed terminal restore must be logged
/// exactly once instead of lost.
#[test]
fn drop_without_shutdown_logs_a_failed_terminal_restore_once() {
    let capture = ErrorLogCapture::default();
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let (done_tx, done_rx) = mpsc::channel();
    let mut renderer = disconnected_test_renderer(tx, rx);
    renderer.handle = Some(spawn_failing_cleanup_thread(
        render_rx,
        render_tx,
        capture.dispatch(),
        done_tx,
    ));

    drop(renderer);

    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the render thread must finish after the renderer is dropped");
    assert_eq!(
        capture.error_lines_with(RESTORE_FAILURE),
        1,
        "a failed restore after a drop must be logged once"
    );
}

/// 1lkivf: `shutdown()` already returns a failed terminal restore, so the
/// render thread must not log it as well.
#[test]
fn shutdown_returns_a_failed_terminal_restore_without_logging_it() {
    let capture = ErrorLogCapture::default();
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let (done_tx, done_rx) = mpsc::channel();
    let mut renderer = disconnected_test_renderer(tx, rx);
    renderer.handle = Some(spawn_failing_cleanup_thread(
        render_rx,
        render_tx,
        capture.dispatch(),
        done_tx,
    ));

    let error = renderer
        .shutdown_internal()
        .expect_err("shutdown must return the failed restore");
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the render thread must finish after shutdown");
    assert_eq!(
        capture.error_lines_with(RESTORE_FAILURE),
        0,
        "shutdown returns the error, so nothing may be logged"
    );
}

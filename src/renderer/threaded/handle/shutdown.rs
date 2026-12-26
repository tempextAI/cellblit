//! Shutdown, statistics, and drop handling for [`ThreadedRenderer`](super::super::ThreadedRenderer).

use super::super::{RenderCommand, RenderReply, ThreadedRenderer};
use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

impl ThreadedRenderer {
    /// Gracefully shut down the render thread.
    ///
    /// Sends the shutdown command, waits up to five seconds for the thread's
    /// acknowledgment and exit, then joins it only after it has finished. The
    /// render thread restores the terminal, acknowledges, and breaks its loop
    /// in that order. A renderer from [`new_unmanaged`](Self::new_unmanaged)
    /// skips the restore, writes nothing, and acknowledges with `Ok`.
    ///
    /// # Errors
    ///
    /// Returns the terminal-restore error carried by the acknowledgment,
    /// [`io::ErrorKind::TimedOut`] when the command cannot be delivered or the
    /// thread does not exit within five seconds, and [`io::ErrorKind::Other`] when
    /// the thread panicked. A timed-out thread is detached rather than joined,
    /// so shutdown never blocks past the deadline.
    pub fn shutdown(mut self) -> io::Result<()> {
        self.shutdown_internal()
    }

    pub(in crate::renderer::threaded) fn shutdown_internal(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut command = RenderCommand::Shutdown { attended: true };
        let command_sent = loop {
            match self.tx.try_send(command) {
                Ok(()) => break true,
                Err(mpsc::TrySendError::Disconnected(_)) => break false,
                Err(mpsc::TrySendError::Full(returned)) => {
                    command = returned;
                    // A stale reply can hold the render thread in its bounded
                    // reply channel. Drain it while waiting for command space.
                    // A reply only carries a result for a caller that has stopped waiting.
                    match self.rx.try_recv() {
                        Ok(_)
                        | Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => {}
                    }
                    if Instant::now() >= deadline {
                        self.handle.take();
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "render thread did not accept shutdown before the deadline",
                        ));
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
        };

        let cleanup_result = if command_sent {
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "render thread did not acknowledge shutdown before the deadline",
                    ));
                }
                match self.rx.recv_timeout(remaining) {
                    Ok(RenderReply::ShutdownComplete(result)) => break result,
                    Ok(_) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        break Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "render thread did not acknowledge shutdown before the deadline",
                        ));
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "render thread disconnected before acknowledging shutdown",
                        ));
                    }
                }
            }
        } else {
            Ok(())
        };

        while self
            .handle
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            if Instant::now() >= deadline {
                self.handle.take();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "render thread did not exit before the shutdown deadline",
                ));
            }
            thread::sleep(Duration::from_millis(1));
        }
        if let Some(handle) = self.handle.take() {
            handle.join().map_err(|payload| {
                io::Error::other(format!(
                    "render thread panicked: {}",
                    panic_payload_message(payload.as_ref())
                ))
            })?;
        }

        cleanup_result
    }

    pub(super) fn update_stats(&mut self, cells_updated: usize, bytes_written: usize) {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last_present_at);
        self.last_present_at = now;

        self.stats.frames = self.stats.frames.saturating_add(1);
        self.stats.last_frame_time = frame_time;
        self.stats.last_frame_cells = cells_updated;
        self.stats.fps = if frame_time.as_secs_f32() > 0.0 {
            1.0 / frame_time.as_secs_f32()
        } else {
            0.0
        };

        self.throughput.frames = self.stats.frames;
        self.throughput.last_frame_cells = cells_updated;
        self.throughput.cells_changed = self
            .throughput
            .cells_changed
            .saturating_add(cells_updated as u64);
        self.throughput.last_frame_bytes = bytes_written;
        self.throughput.bytes_written = self
            .throughput
            .bytes_written
            .saturating_add(bytes_written as u64);
    }
}

impl Drop for ThreadedRenderer {
    fn drop(&mut self) {
        if self.handle.is_some() {
            // Drop is best effort and must never wait on a full command channel
            // or a wedged render thread. Dropping the sender after this method
            // still makes a healthy worker run its disconnected cleanup path.
            if self
                .tx
                .try_send(RenderCommand::Shutdown { attended: false })
                .is_err()
            {
                // The worker is busy or gone; dropping the sender triggers its cleanup path.
            }
            if self.handle.as_ref().is_some_and(JoinHandle::is_finished)
                && let Some(handle) = self.handle.take()
            {
                if handle.join().is_err() {
                    tracing::error!("render thread panicked during drop");
                }
            }
        }
    }
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload")
}

//! Frame submission for [`ThreadedRenderer`](super::super::ThreadedRenderer).

use super::super::{RenderCommand, RenderReply, ThreadedRenderer};
use crate::buffer::OptimizedBuffer;
use crate::renderer::FrameSideband;
use std::io;

impl ThreadedRenderer {
    /// Submit the current frame for rendering.
    ///
    /// This blocks until the render thread has written the frame to the
    /// terminal and returned the buffer, so the result is this frame's write
    /// and the frame's bytes are written to stdout when it returns. The write is most of the
    /// wait only for large frames: at 200x50, a frame that changes one row
    /// waits well under 0.1 ms, while a full repaint waits about 1.5 ms on a
    /// local pty, about 6 ms under tmux, and as long as the link needs on a
    /// slow connection.
    pub fn present(&mut self) -> io::Result<()> {
        self.present_inner(None, false)
    }

    /// Submit one frame with terminal output around its cell ANSI.
    ///
    /// The sideband is moved to the render thread and consumed by this frame.
    pub fn present_with_sideband(&mut self, sideband: FrameSideband) -> io::Result<()> {
        self.present_inner(Some(sideband), false)
    }

    /// Submit the current frame for rendering and return before the terminal
    /// write completes.
    ///
    /// The render thread encodes the frame, swaps buffers, and hands the back
    /// buffer back immediately so the caller can begin drawing the next frame
    /// while the terminal write runs in the background. Any I/O error from a
    /// previous non-blocking write is surfaced first on this call, on
    /// [`flush_pending_present`](Self::flush_pending_present), on
    /// [`present`](Self::present), or on [`shutdown`](Self::shutdown).
    ///
    /// # Errors
    ///
    /// Returns any deferred terminal write error from the previous
    /// non-blocking frame, or [`io::ErrorKind::BrokenPipe`] when the render
    /// thread is gone.
    pub fn present_nonblocking(&mut self) -> io::Result<()> {
        self.present_inner(None, true)
    }

    /// Submit one frame with terminal sideband output and return before the
    /// terminal write completes.
    ///
    /// Behaves like [`present_nonblocking`](Self::present_nonblocking), while
    /// moving `sideband` to the render thread for this frame.
    ///
    /// # Errors
    ///
    /// Returns any deferred terminal write error from the previous
    /// non-blocking frame, or [`io::ErrorKind::BrokenPipe`] when the render
    /// thread is gone.
    pub fn present_nonblocking_with_sideband(&mut self, sideband: FrameSideband) -> io::Result<()> {
        self.present_inner(Some(sideband), true)
    }

    /// Wait until all queued non-blocking presents have finished writing to
    /// the terminal and return any deferred write error.
    ///
    /// # Errors
    ///
    /// Returns any deferred terminal write error from a prior non-blocking
    /// present, or [`io::ErrorKind::BrokenPipe`] when the render thread is
    /// gone.
    pub fn flush_pending_present(&mut self) -> io::Result<()> {
        self.tx
            .send(RenderCommand::FlushPendingPresent)
            .map_err(|err| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    format!("render thread disconnected: {err}"),
                )
            })?;
        match self.rx.recv() {
            Ok(RenderReply::FlushComplete(result)) => result,
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    fn present_inner(
        &mut self,
        sideband: Option<FrameSideband>,
        nonblocking: bool,
    ) -> io::Result<()> {
        // Take ownership of the current buffer and pools. `Option::take` leaves
        // `None` behind, so no buffer is allocated per frame: the buffer always
        // returns from the render thread (or the send-error path below) before
        // `present` returns and before any other method runs. The pools take to
        // their empty `Default`, which allocates nothing. The `unwrap_or_else`
        // only runs on the otherwise unreachable `None` case, keeping the hot
        // path allocation-free and panic-free.
        let buffer = self
            .back_buffer
            .take()
            .unwrap_or_else(|| OptimizedBuffer::new(self.width, self.height));
        let grapheme_pool = std::mem::take(&mut self.grapheme_pool);
        let link_pool = std::mem::take(&mut self.link_pool);

        // Send to render thread
        let command = if nonblocking {
            RenderCommand::PresentAsync {
                buffer,
                grapheme_pool,
                link_pool,
                sideband,
                scroll_optimization: self.scroll_optimization,
            }
        } else {
            RenderCommand::Present {
                buffer,
                grapheme_pool,
                link_pool,
                sideband,
                scroll_optimization: self.scroll_optimization,
            }
        };
        if let Err(error) = self.tx.send(command) {
            if let RenderCommand::Present {
                buffer,
                grapheme_pool,
                link_pool,
                ..
            }
            | RenderCommand::PresentAsync {
                buffer,
                grapheme_pool,
                link_pool,
                ..
            } = error.0
            {
                self.back_buffer = Some(buffer);
                self.grapheme_pool = grapheme_pool;
                self.link_pool = link_pool;
            }
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            ));
        }

        // Wait for buffer to be returned
        match self.rx.recv() {
            Ok(RenderReply::FrameComplete {
                buffer,
                grapheme_pool,
                link_pool,
                bytes_written,
                result,
            }) => {
                self.back_buffer = Some(buffer);
                self.grapheme_pool = grapheme_pool;
                self.link_pool = link_pool;
                let cells_updated = result?;
                self.update_stats(cells_updated, bytes_written);
                Ok(())
            }
            Ok(RenderReply::FrameSuspended {
                buffer,
                grapheme_pool,
                link_pool,
            }) => {
                self.back_buffer = Some(buffer);
                self.grapheme_pool = grapheme_pool;
                self.link_pool = link_pool;
                Ok(())
            }
            // The render thread never returned the buffer, so the slot is
            // still `None`. The drawn frame is gone with the failed present;
            // refill the slot with a blank buffer so the next `buffer()`,
            // `clear()`, or `present()` draws into a real buffer instead of
            // silently allocating one inside `back_buffer_mut`. This keeps
            // `back_buffer` `Some` on return, as the field's invariant states.
            Ok(RenderReply::Error(msg)) => {
                self.back_buffer = Some(OptimizedBuffer::new(self.width, self.height));
                Err(io::Error::other(msg))
            }
            Err(_) => {
                self.back_buffer = Some(OptimizedBuffer::new(self.width, self.height));
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "render thread disconnected",
                ))
            }
            _ => {
                self.back_buffer = Some(OptimizedBuffer::new(self.width, self.height));
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected reply",
                ))
            }
        }
    }
}

//! Explicit suspend and resume for [`CliRenderer`] users.

use std::io;

use super::CliRenderer;

impl CliRenderer {
    /// Hand the terminal back without stopping the process, for example to
    /// run an editor.
    ///
    /// See [`Renderer::suspend`](crate::renderer::Renderer::suspend): while
    /// suspended, [`render_frame`](Self::render_frame) writes nothing and the
    /// sideband walk does not run, so nothing is marked as sent and a node
    /// removed meanwhile is taken down by the first frame after the resume.
    /// After a resume (explicit or after a job-control stop), Kitty pictures
    /// are transferred and placed again: the terminal may have dropped them.
    /// Upstream parity: `CliRenderer.suspend`.
    ///
    /// # Errors
    ///
    /// Returns the terminal's error, or [`io::ErrorKind::Unsupported`] for a
    /// headless renderer, which has no terminal.
    pub fn suspend(&mut self) -> io::Result<()> {
        self.primitive.as_mut().map_or_else(
            || Err(headless("suspend")),
            crate::renderer::Renderer::suspend,
        )
    }

    /// Take the terminal again after [`suspend`](Self::suspend).
    ///
    /// See [`Renderer::resume`](crate::renderer::Renderer::resume): the next
    /// frame repaints every cell. Upstream parity: `CliRenderer.resume`.
    ///
    /// # Errors
    ///
    /// Returns the terminal's error, or [`io::ErrorKind::Unsupported`] for a
    /// headless renderer, which has no terminal.
    pub fn resume(&mut self) -> io::Result<()> {
        let Some(primitive) = self.primitive.as_mut() else {
            return Err(headless("resume"));
        };
        let resized = primitive.resume_and_refresh_size()?;
        if let Some((width, height)) = resized {
            self.sync_size_after_primitive_resize(width, height);
        }
        Ok(())
    }
}

/// The error a headless renderer returns for a terminal-only call.
fn headless(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("a headless renderer has no terminal to {what}"),
    )
}

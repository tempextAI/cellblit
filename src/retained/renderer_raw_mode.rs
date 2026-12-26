//! Raw mode for a terminal-backed [`CliRenderer`].
//!
//! The renderer keeps its primitive [`Renderer`](crate::renderer::Renderer)
//! private, so this is how an application enters raw mode with the guard the
//! renderer's terminal owns.

use super::CliRenderer;
use crate::renderer::Renderer;
use std::io;

impl CliRenderer {
    /// Enter raw mode with the guard owned by the renderer's terminal.
    ///
    /// This arms the suspend, terminate and panic restore paths, as
    /// [`Renderer::enter_raw_mode`](crate::renderer::Renderer::enter_raw_mode)
    /// documents. A guard the application holds from
    /// [`enable_raw_mode`](crate::terminal::enable_raw_mode) arms none of
    /// them. No constructor enters raw mode by itself, and that includes
    /// [`with_terminal_split_footer`](Self::with_terminal_split_footer).
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::Unsupported`] for a headless renderer, which has no
    /// terminal. Otherwise the underlying `termios` error when stdin is not a
    /// terminal.
    pub fn enter_raw_mode(&mut self) -> io::Result<()> {
        self.primitive.as_mut().map_or_else(
            || {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "a headless CliRenderer has no terminal to put in raw mode",
                ))
            },
            Renderer::enter_raw_mode,
        )
    }
}

//! Terminal lifecycle controls on [`Renderer`].
//!
//! Each method passes through to the [`Terminal`](crate::terminal::Terminal)
//! method of the same name. The renderer owns its terminal and gives out no
//! mutable access to it, so without these a renderer user could not reach
//! the controls.

use super::Renderer;
use std::io;

impl Renderer {
    /// Choose whether [`enter_raw_mode`](Self::enter_raw_mode) arms the
    /// out-of-band restore paths. On by default.
    ///
    /// Only read when raw mode is entered, so set it before that. To stand
    /// the handlers down later, use
    /// [`remove_suspend_handler`](Self::remove_suspend_handler) and
    /// [`remove_terminate_handler`](Self::remove_terminate_handler). See
    /// [`Terminal::set_auto_restore`](crate::terminal::Terminal::set_auto_restore).
    pub fn set_auto_restore(&mut self, enabled: bool) {
        self.terminal.set_auto_restore(enabled);
    }

    /// Restore the terminal when the process is killed by `SIGINT` or
    /// `SIGTERM`, and claim both signals even if the program has already
    /// taken them.
    ///
    /// [`enter_raw_mode`](Self::enter_raw_mode) arms this handler on its own
    /// only when both signals are unclaimed. Call
    /// [`enter_raw_mode`](Self::enter_raw_mode) first. See
    /// [`Terminal::install_terminate_handler`](crate::terminal::Terminal::install_terminate_handler).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active.
    pub fn install_terminate_handler(&mut self) -> io::Result<()> {
        self.terminal.install_terminate_handler()
    }

    /// Stop restoring the terminal on suspend.
    ///
    /// See
    /// [`Terminal::remove_suspend_handler`](crate::terminal::Terminal::remove_suspend_handler).
    pub fn remove_suspend_handler(&mut self) {
        self.terminal.remove_suspend_handler();
    }

    /// Return `SIGINT` and `SIGTERM` to the default action.
    ///
    /// See
    /// [`Terminal::remove_terminate_handler`](crate::terminal::Terminal::remove_terminate_handler).
    pub fn remove_terminate_handler(&mut self) {
        self.terminal.remove_terminate_handler();
    }
}

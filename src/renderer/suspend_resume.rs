//! Explicit suspend and resume for [`Renderer`] users.

use std::io;

use super::{Renderer, take_resume_pending};

impl Renderer {
    /// Hand the terminal back without stopping the process, for example to
    /// run an editor.
    ///
    /// See [`Terminal::suspend`](crate::terminal::Terminal::suspend). While
    /// suspended, [`present`](Self::present) writes nothing and keeps the
    /// frame. A retained [`CliRenderer`](crate::retained::CliRenderer) does
    /// not run its sideband walk while suspended, and after a resume its Kitty
    /// pictures are transferred and placed again. Upstream parity:
    /// `CliRenderer.suspend`.
    ///
    /// # Errors
    ///
    /// Returns the error [`Terminal::suspend`](crate::terminal::Terminal::suspend)
    /// returns.
    pub fn suspend(&mut self) -> io::Result<()> {
        if self.stdout_thread.is_some() {
            let (_, thread_err) = self.stop_stdout_thread_with_timeouts();
            self.resume_stdout_thread = true;
            if let Some(error) = thread_err {
                // Always proceed with terminal suspend even if background write failed.
                tracing::debug!(%error, "background stdout thread reported error before suspend");
            }
        }
        if !self.terminal.uses_custom_writer()
            && let Ok((cols, rows)) = crate::terminal::terminal_size()
            && cols > 0
            && rows > 0
        {
            self.last_terminal_size = Some((cols, rows));
        }
        self.terminal.suspend()
    }

    /// Take the terminal again after [`suspend`](Self::suspend).
    ///
    /// See [`Terminal::resume`](crate::terminal::Terminal::resume). If the
    /// terminal was resized while suspended, the renderer adopts the new size
    /// before the next frame; otherwise any size the application set while
    /// suspended is preserved (upstream PR #2181). The next
    /// [`present`](Self::present) repaints every cell. Upstream parity:
    /// `CliRenderer.resume`.
    ///
    /// # Errors
    ///
    /// Returns the error [`Terminal::resume`](crate::terminal::Terminal::resume)
    /// or [`resize`](Self::resize) returns.
    pub fn resume(&mut self) -> io::Result<()> {
        self.resume_and_refresh_size()?;
        Ok(())
    }

    /// Resume the terminal and return `Some((cols, rows))` when the terminal
    /// itself resized while suspended.
    pub(crate) fn resume_and_refresh_size(&mut self) -> io::Result<Option<(u32, u32)>> {
        self.terminal.resume()?;
        let resized = self.refresh_terminal_size_after_resume()?;
        if std::mem::take(&mut self.resume_stdout_thread)
            && let Err(error) = self.enable_stdout_thread_auto()
        {
            tracing::debug!(%error, "could not restart background stdout writer thread after resume");
        }
        Ok(resized)
    }

    /// Consume a pending job-control (`SIGCONT`) resume flag, arming a full
    /// redraw and adopting any terminal resize that occurred while stopped.
    pub(crate) fn refresh_on_resume_pending(&mut self) -> io::Result<Option<(u32, u32)>> {
        if !take_resume_pending() {
            return Ok(None);
        }
        self.force_redraw = true;
        self.refresh_terminal_size_after_resume()
    }

    /// Query the OS terminal size after a resume. When the terminal reports a
    /// non-zero size different from the last observed terminal size, resize the
    /// renderer to match and return `Some((cols, rows))`. When the terminal
    /// size did not change (or stdout is not a TTY), keep the renderer's
    /// current size so any application resize while suspended wins.
    pub(crate) fn refresh_terminal_size_after_resume(&mut self) -> io::Result<Option<(u32, u32)>> {
        if !self.terminal.restore_on_drop() || self.terminal.uses_custom_writer() {
            return Ok(None);
        }
        let Ok((cols, rows)) = crate::terminal::terminal_size() else {
            return Ok(None);
        };
        if cols == 0 || rows == 0 {
            return Ok(None);
        }
        let changed = self
            .last_terminal_size
            .is_some_and(|prev| prev != (cols, rows));
        self.last_terminal_size = Some((cols, rows));
        if changed {
            let (w, h) = (u32::from(cols), u32::from(rows));
            self.resize(w, h)?;
            return Ok(Some((w, h)));
        }
        Ok(None)
    }

    /// Opt into a polite, async-signal-safe `SIGWINCH` pending flag.
    ///
    /// # Design decision
    ///
    /// As a core rendering library, `Renderer` does not install a process-wide
    /// `SIGWINCH` handler on construction because embedding hosts may manage
    /// process signals themselves. Instead,
    /// callers that want `SIGWINCH` notification opt in explicitly, mirroring
    /// [`Terminal::install_suspend_handler`](crate::terminal::Terminal::install_suspend_handler).
    ///
    /// The installed handler sets only an atomic flag so the application stays
    /// in control of when [`resize`](Self::resize) runs by polling
    /// [`take_resize_pending`](Self::take_resize_pending) in its event loop.
    /// This prevents mid-frame resize races while catching net-zero
    /// shrink-and-restore resize bursts that size polling alone misses.
    ///
    /// On Unix, if another custom `SIGWINCH` handler is already installed (not
    /// `SIG_DFL`, not `SIG_IGN`, and not this crate's own handler), it is left
    /// untouched and this method returns `Ok(false)`. Each `Ok(true)` call
    /// increments the active registration count; pair with
    /// [`remove_resize_handler`](Self::remove_resize_handler) to restore the
    /// saved `SIGWINCH` disposition when the count returns to zero. On
    /// non-Unix targets this is a no-op returning `Ok(false)`.
    ///
    /// # Errors
    ///
    /// Returns an OS error if querying or updating the `SIGWINCH` signal action
    /// fails on Unix.
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)] // Process-wide handler; &mut self mirrors install_suspend_handler.
    pub fn install_resize_handler(&mut self) -> io::Result<bool> {
        crate::terminal::install_resize_handler()
    }

    /// Remove an opt-in `SIGWINCH` registration installed through
    /// [`install_resize_handler`](Self::install_resize_handler).
    ///
    /// Restores the previously saved `SIGWINCH` disposition once the final
    /// active registration is removed, without overwriting a handler installed
    /// externally in the meantime. Calling this when no handler is installed is
    /// a no-op.
    ///
    /// # Errors
    ///
    /// Returns an OS error if querying or restoring the `SIGWINCH` signal
    /// action fails on Unix.
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)] // Process-wide handler; &mut self mirrors remove_suspend_handler.
    pub fn remove_resize_handler(&mut self) -> io::Result<()> {
        crate::terminal::remove_resize_handler()
    }

    /// Return whether this crate's opt-in `SIGWINCH` handler is currently
    /// installed.
    #[must_use]
    #[allow(clippy::unused_self)] // Process-wide handler state exposed on Renderer for convenience.
    pub fn resize_handler_installed(&self) -> bool {
        crate::terminal::is_resize_handler_installed()
    }

    /// Return `true` once if `SIGWINCH` arrived since the last check and clear
    /// the pending flag.
    ///
    /// Poll this in the application's event loop before querying terminal size
    /// and calling [`resize`](Self::resize).
    #[must_use]
    #[allow(clippy::unused_self)] // Process-wide pending flag exposed on Renderer for convenience.
    pub fn take_resize_pending(&self) -> bool {
        crate::terminal::take_resize_pending()
    }
}

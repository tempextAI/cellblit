use super::{SuspendState, Terminal, Write, install_panic_hook_once, io, sequences, suspend};

impl<W: Write> Terminal<W> {
    /// Restore the terminal on an external suspend and re-arm it on resume.
    ///
    /// Upstream evidence: #906 / PR #907. `Ctrl+Z` from the shell or
    /// `kill -TSTP` stops the process with no chance for ordinary cleanup to
    /// run, leaving mouse tracking, the alternate screen, and raw mode on.
    ///
    /// Requires raw mode: the handler restores the settings saved when raw
    /// mode was entered.
    ///
    /// Already armed by [`enter_raw_mode`](Self::enter_raw_mode) unless
    /// [`set_auto_restore(false)`](Self::set_auto_restore) says otherwise. What
    /// this adds is the unconditional claim: it takes `SIGTSTP` and `SIGCONT`
    /// even if something else already handles them, because the caller named
    /// this handler.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active.
    ///
    /// # Coordination with the renderer
    ///
    /// [`crate::renderer::register_resume_handler`] installs its own `SIGCONT`
    /// handler for the post-resume full repaint. Only one handler per signal
    /// can be installed, so the handler here sets the same repaint flag and is
    /// a superset of it. Install order does not matter: whichever runs second
    /// refuses to replace this handler with the weaker one.
    pub fn install_suspend_handler(&mut self) -> io::Result<()> {
        self.arm_restore_state(suspend::Claim::Always)
    }

    /// Stop restoring the terminal on suspend.
    pub fn remove_suspend_handler(&mut self) {
        self.restore_armed = false;
        suspend::disarm();
    }

    /// Restore the terminal when the process is killed by `SIGINT` or
    /// `SIGTERM`.
    ///
    /// Raw mode clears `ISIG`, so a `Ctrl+C` typed at a running TUI arrives as
    /// byte `0x03` and the application's quit path does the restore. This
    /// covers what that path cannot see: an external `kill -INT` or
    /// `kill -TERM`, and a `Ctrl+C` arriving before raw mode is entered. Both
    /// otherwise terminate with the default disposition, leaving mouse
    /// tracking and the alternate screen on.
    /// [`install_panic_hook`](Self::install_panic_hook) does not cover it,
    /// because nothing panics.
    ///
    /// The handler restores the terminal, then re-raises the signal with the
    /// default disposition, so the process still dies with the wait status the
    /// parent expects.
    ///
    /// Requires raw mode, for the same reason as
    /// [`install_suspend_handler`](Self::install_suspend_handler), and armed
    /// already by [`enter_raw_mode`](Self::enter_raw_mode) unless
    /// [`set_auto_restore(false)`](Self::set_auto_restore) says otherwise. What
    /// this adds is the unconditional claim on `SIGINT` and `SIGTERM`.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active.
    pub fn install_terminate_handler(&mut self) -> io::Result<()> {
        self.arm_restore_state(suspend::Claim::Always)?;
        suspend::arm_terminate(suspend::Claim::Always);
        Ok(())
    }

    /// Return `SIGINT` and `SIGTERM` to the default disposition.
    pub fn remove_terminate_handler(&mut self) {
        suspend::disarm_terminate();
    }

    /// Whether the `SIGINT` and `SIGTERM` handlers are installed.
    #[must_use]
    pub fn terminate_handler_installed(&self) -> bool {
        suspend::terminate_armed()
    }

    /// Restore the terminal if the process panics.
    ///
    /// Release builds set `panic = "abort"`, so [`Drop`] does not run on a
    /// panic and the terminal would be left in raw mode with mouse tracking
    /// on (upstream PR #1181 / #1112). The hook chains to whatever hook is
    /// already installed, so an application's own panic reporting still runs —
    /// and runs against a restored terminal, where its message is readable.
    ///
    /// Requires raw mode, for the same reason as
    /// [`install_suspend_handler`](Self::install_suspend_handler), and
    /// installed already by [`enter_raw_mode`](Self::enter_raw_mode) unless
    /// [`set_auto_restore(false)`](Self::set_auto_restore) says otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active.
    pub fn install_panic_hook(&mut self) -> io::Result<()> {
        self.arm_restore_state(suspend::Claim::Always)?;
        install_panic_hook_once();
        Ok(())
    }

    /// Publish the terminal settings and enabled modes the out-of-band
    /// restore paths (signal handler, panic hook) need.
    #[cfg(unix)]
    pub(super) fn arm_restore_state(&mut self, claim: suspend::Claim) -> io::Result<()> {
        let guard = self.raw_mode_guard.as_ref().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "raw mode must be active before arming terminal restore",
            )
        })?;
        suspend::arm(guard.fd(), guard.original(), self.suspend_state(), claim);
        self.restore_armed = true;
        self.publish_status_exit();
        Ok(())
    }

    /// The restore paths need termios and Unix signals, so this target has
    /// nothing to arm.
    #[cfg(not(unix))]
    pub(super) fn arm_restore_state(&mut self, _claim: suspend::Claim) -> io::Result<()> {
        self.restore_armed = false;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "terminal restore handlers need termios and Unix signals",
        ))
    }

    /// The modes currently switched on.
    pub(super) fn suspend_state(&self) -> SuspendState {
        SuspendState {
            mouse: self.mouse_enabled,
            focus: self.focus_reporting,
            alt_screen: self.alt_screen,
            modify_other_keys: self.modify_other_keys,
            kitty_keyboard: self.kitty_keyboard,
            cursor_hidden: !self.cursor.visible,
            color_scheme_updates: self.color_scheme_updates,
            // Only turn mode 2027 off during out-of-band suspend/exit when
            // this terminal turned it on and it was not already set (`1`) or
            // permanent (`3`/`4`) before setup.
            unicode_grapheme_mode: self.unicode_grapheme_mode
                && !matches!(self.initial_mode_2027, Some(1 | 3 | 4)),
            scroll_region: self.scroll_region,
        }
    }

    /// Keep the out-of-band restore paths in step with the current modes.
    ///
    /// A stale copy would leave the signal handler disabling a mode that is no
    /// longer on, or worse, skipping one that is.
    pub(super) fn publish_suspend_state(&self) {
        if self.restore_armed {
            suspend::publish(self.suspend_state());
        }
    }

    /// Set the terminal background color via OSC 11.
    ///
    /// Upstream parity: matches anomalyco/opentui `setTerminalBgColorOutput`
    /// (commit 8de7a016). Call this when the TUI palette changes so the
    /// terminal's chrome/gutters (outside the cells the renderer controls)
    /// also tint to the background color. Terminals that don't honor OSC 11
    /// silently ignore the sequence.
    pub fn set_terminal_bg_color(&mut self, r: u8, g: u8, b: u8) -> io::Result<()> {
        let seq = sequences::set_terminal_bg_color(r, g, b);
        self.background_set = true;
        self.writer.write_all(seq.as_bytes())
    }

    /// Reset the terminal background color to user default via OSC 111.
    ///
    /// [`cleanup`](Self::cleanup) calls this only when
    /// [`set_terminal_bg_color`](Self::set_terminal_bg_color) changed the
    /// background, so a background the user or shell chose survives exit
    /// (upstream PR #1548). Upstream at `5f6f286c` sends no OSC 111 on exit at
    /// all, because in some terminals the reset breaks later OSC 11 theme
    /// reports; this crate still undoes a background it set.
    pub fn reset_terminal_bg_color(&mut self) -> io::Result<()> {
        self.background_set = false;
        self.writer
            .write_all(sequences::TERMINAL_BG_COLOR_RESET.as_bytes())
    }
}

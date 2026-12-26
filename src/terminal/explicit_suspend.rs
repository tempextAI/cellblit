//! Explicit suspend and resume: hand the terminal back without stopping the
//! process, for example to run an editor, then take it again.
//!
//! The `SIGTSTP` and `SIGCONT` handlers in [`suspend`](super::suspend) do the
//! same for a job-control stop. These methods write the same bytes, from the
//! modes the terminal has on.

use std::io::{self, Write};

use super::Terminal;
#[cfg(unix)]
use super::suspend;

impl<W: Write> Terminal<W> {
    /// Hand the terminal back to the shell or another program without
    /// stopping the process.
    ///
    /// Writes the bytes the `SIGTSTP` handler writes (mouse tracking, focus
    /// reporting, `modifyOtherKeys`, color-scheme updates and the alternate
    /// screen off, the cursor shown, the scroll region reset), flushes them,
    /// and puts back the terminal settings saved when raw mode was entered.
    /// The out-of-band restore paths stand down until
    /// [`resume`](Self::resume), so a signal or a panic in between writes
    /// nothing a second time. The terminal keeps its record of the modes, and
    /// `resume` turns the same ones on again. Calling this while suspended
    /// does nothing. Upstream parity: `CliRenderer.suspend`.
    ///
    /// # Errors
    ///
    /// Returns the write, flush or `termios` error; the terminal counts as
    /// suspended even then, so `resume` still puts it back. On targets
    /// without `termios` it returns [`io::ErrorKind::Unsupported`].
    #[cfg(unix)]
    pub fn suspend(&mut self) -> io::Result<()> {
        if self.suspended.is_some() {
            return Ok(());
        }
        // Keep out-of-band restore handlers armed while mode-disable bytes are
        // written and flushed, matching `cleanup()` (upstream PR #2083). A
        // signal arriving in that window can still restore the terminal; once
        // write and flush succeed and termios is restored, disarm so the next
        // program owns the terminal.
        self.suspended = Some(suspend::is_armed());
        self.kitty_keyboard_confirmed = false;
        self.kitty_keyboard_query_pending = false;
        // Keep raw mode active while mode-disable bytes are written and
        // flushed, then unconditionally restore raw mode and discard any
        // queued tty input when suspend settles (even on write/flush failure,
        // GH #55 / upstream PR #1905).
        let mut failure: Option<io::Error> = None;
        super::keep_first(
            &mut failure,
            self.writer.write_all(&suspend::suspend_sequence_with_mouse(
                self.suspend_state(),
                self.mouse_tracking(),
            )),
        );
        super::keep_first(&mut failure, self.flush());
        super::keep_first(
            &mut failure,
            self.raw_mode_guard
                .as_ref()
                .map_or(Ok(()), super::RawModeGuard::restore),
        );
        if let Some(guard) = self.raw_mode_guard.as_ref() {
            super::raw::discard_queued_input_if_tty(guard.fd());
        } else if !self.custom_writer {
            super::raw::discard_queued_input_if_tty(libc::STDIN_FILENO);
        }
        if failure.is_none() {
            suspend::disarm();
        }
        failure.map_or(Ok(()), Err)
    }

    /// Take the terminal again after [`suspend`](Self::suspend).
    ///
    /// Puts raw mode back from the settings saved when it was entered, turns
    /// on again the modes `suspend` turned off, flushes, and arms the
    /// out-of-band restore paths again if they were armed before. The next
    /// frame a `Renderer` presents is a full repaint. Calling this when not
    /// suspended does nothing. Upstream parity: `CliRenderer.resume`.
    ///
    /// # Errors
    ///
    /// Returns the `termios`, write or flush error. On targets without
    /// `termios` it returns [`io::ErrorKind::Unsupported`].
    #[cfg(unix)]
    pub fn resume(&mut self) -> io::Result<()> {
        let Some(was_armed) = self.suspended.take() else {
            return Ok(());
        };
        if let Some(guard) = &self.raw_mode_guard {
            guard.reenter()?;
        }
        self.writer.write_all(&suspend::resume_sequence_with_mouse(
            self.suspend_state(),
            self.mouse_tracking(),
        ))?;
        self.flush()?;
        if self.kitty_keyboard != 0 {
            self.kitty_keyboard_confirmed = false;
            self.kitty_keyboard_query_pending = true;
        }
        if was_armed {
            suspend::rearm();
        }
        // A resize while suspended owes the pixel-size query (upstream asks
        // on resume).
        self.send_owed_pixel_query()?;
        // Re-emit any kept OSC 7577 resume command with a fresh timestamp
        // when regaining the terminal (upstream PRs #2266, #2267).
        self.resend_program_resume()?;
        // The renderer diffs frames, so the screen the other program left
        // must be painted over in full (anomalyco/opentui #1008).
        crate::renderer::RESUME_PENDING.store(true, std::sync::atomic::Ordering::Release);
        crate::renderer::RESUME_COUNT.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Ok(())
    }

    /// Explicit suspend needs `termios`, which this target does not have.
    ///
    /// # Errors
    ///
    /// Always returns [`io::ErrorKind::Unsupported`].
    #[cfg(not(unix))]
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)] // the Unix signature
    pub fn suspend(&mut self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "explicit suspend needs termios",
        ))
    }

    /// Explicit resume needs `termios`, which this target does not have.
    ///
    /// # Errors
    ///
    /// Always returns [`io::ErrorKind::Unsupported`].
    #[cfg(not(unix))]
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)] // the Unix signature
    pub fn resume(&mut self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "explicit resume needs termios",
        ))
    }

    /// Whether [`suspend`](Self::suspend) has handed the terminal back and
    /// [`resume`](Self::resume) has not yet taken it again.
    #[must_use]
    pub const fn is_suspended(&self) -> bool {
        self.suspended.is_some()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::unix::io::{AsRawFd, FromRawFd};

    use super::super::{RawModeGuard, Terminal};

    struct FailingWriter {
        bytes: Vec<u8>,
        fail_write: bool,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.bytes.extend_from_slice(buf);
            if self.fail_write {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "synthetic suspend write failure",
                ));
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.fail_write {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "synthetic suspend flush failure",
                ));
            }
            Ok(())
        }
    }

    #[allow(unsafe_code)]
    fn open_pty() -> io::Result<(File, File)> {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        // SAFETY: both out-pointers are valid; optional pointers may be null.
        let rc = unsafe {
            libc::openpty(
                &raw mut master,
                &raw mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openpty succeeded and returned owned open descriptors.
        Ok(unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) })
    }

    #[allow(unsafe_code)]
    fn get_lflag(fd: libc::c_int) -> io::Result<libc::tcflag_t> {
        // SAFETY: zeroed termios is valid before tcgetattr fills it.
        let mut termios: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: valid fd and writable termios pointer.
        if unsafe { libc::tcgetattr(fd, &raw mut termios) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(termios.c_lflag)
    }

    #[allow(unsafe_code)]
    fn pending_bytes(fd: libc::c_int) -> io::Result<libc::c_int> {
        let mut available: libc::c_int = 0;
        // SAFETY: FIONREAD writes one c_int into `available`.
        if unsafe { libc::ioctl(fd, libc::FIONREAD, &raw mut available) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(available)
    }

    /// #55: `suspend()` must restore raw mode and discard queued mouse-motion
    /// input even when writing the suspend sequence fails (reject path), and
    /// must leave zero echoed or queued reports on the happy path.
    #[test]
    fn suspend_restores_raw_mode_on_write_error_and_discards_queued_mouse_motion() -> io::Result<()>
    {
        let (mut master, slave) = open_pty()?;
        let guard = RawModeGuard::new(&slave)?;
        let mut term = Terminal::new(FailingWriter {
            bytes: Vec::new(),
            fail_write: true,
        });
        term.raw_mode_guard = Some(guard);

        // Queue mouse motion while raw mode is active during suspend transition.
        master.write_all(b"\x1b[<35;12;8M\x1b[<35;13;8M")?;
        master.flush()?;
        std::thread::sleep(std::time::Duration::from_millis(10));

        let result = term.suspend();
        assert!(
            result.is_err(),
            "failing writer must surface its write error from suspend()"
        );
        assert!(term.is_suspended());

        // Raw mode must still have been restored to cooked mode on settle.
        let lflag = get_lflag(slave.as_raw_fd())?;
        assert_ne!(
            lflag & libc::ICANON,
            0,
            "suspend() must leave raw mode even when write/flush fails"
        );
        assert_ne!(
            lflag & libc::ECHO,
            0,
            "suspend() must restore echo even when write/flush fails"
        );

        // Queued mouse motion must have been flushed from the tty input queue.
        assert_eq!(
            pending_bytes(slave.as_raw_fd())?,
            0,
            "suspend() must discard queued stdin on settle"
        );

        // Master must see zero echoed mouse-motion bytes.
        let mut echoed = Vec::new();
        // SAFETY: set master non-blocking briefly to verify nothing was echoed.
        #[allow(unsafe_code)]
        unsafe {
            let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
            libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        let mut buf = [0_u8; 256];
        match master.read(&mut buf) {
            Ok(n) => echoed.extend_from_slice(&buf[..n]),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err),
        }
        assert_eq!(
            echoed,
            Vec::<u8>::new(),
            "no mouse motion bytes may echo during suspend transition, got {:?}",
            String::from_utf8_lossy(&echoed)
        );

        // Resume succeeds once writer recovers.
        term.writer.fail_write = false;
        term.resume()?;
        assert!(!term.is_suspended());
        Ok(())
    }

    /// Upstream PR #2083 (`d7b6e732`): out-of-band restore handlers must stay
    /// armed while `suspend()` writes and flushes mode-disable bytes, and only
    /// disarm once flush and termios restore settle (and stay armed on write/flush
    /// failure so a signal or panic can still restore the terminal).
    #[test]
    fn suspend_keeps_restore_handlers_armed_until_flush_settles() -> io::Result<()> {
        use super::super::suspend;
        let _lock = suspend::lock_globals();

        struct ArmedObserverWriter {
            armed_during_write: Vec<bool>,
            armed_during_flush: Vec<bool>,
            fail_write: bool,
            fail_flush: bool,
        }
        impl Write for ArmedObserverWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.armed_during_write.push(suspend::is_armed());
                if self.fail_write {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "synthetic write failure",
                    ));
                }
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                self.armed_during_flush.push(suspend::is_armed());
                if self.fail_flush {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "synthetic flush failure",
                    ));
                }
                Ok(())
            }
        }

        // Happy path: armed during write & flush, disarmed only after settle.
        suspend::force_armed_for_test();
        let mut term = Terminal::new(ArmedObserverWriter {
            armed_during_write: Vec::new(),
            armed_during_flush: Vec::new(),
            fail_write: false,
            fail_flush: false,
        });
        term.enable_mouse()?;
        term.suspend()?;
        assert!(
            !term.writer.armed_during_write.is_empty()
                && term.writer.armed_during_write.iter().all(|&a| a),
            "restore handlers must stay armed during suspend write: {:?}",
            term.writer.armed_during_write
        );
        assert_eq!(
            term.writer.armed_during_flush,
            vec![true],
            "restore handlers must stay armed during suspend flush"
        );
        assert!(
            !suspend::is_armed(),
            "restore handlers must disarm once suspend flush settles"
        );

        // Negative control 1: failed flush keeps restore handlers armed.
        suspend::force_armed_for_test();
        let mut failing_flush = Terminal::new(ArmedObserverWriter {
            armed_during_write: Vec::new(),
            armed_during_flush: Vec::new(),
            fail_write: false,
            fail_flush: true,
        });
        failing_flush.enable_mouse()?;
        assert!(failing_flush.suspend().is_err());
        assert!(
            suspend::is_armed(),
            "failed suspend flush must keep restore handlers armed"
        );

        // Negative control 2: failed write keeps restore handlers armed.
        suspend::force_armed_for_test();
        let mut failing_write = Terminal::new(ArmedObserverWriter {
            armed_during_write: Vec::new(),
            armed_during_flush: Vec::new(),
            fail_write: false,
            fail_flush: false,
        });
        failing_write.enable_mouse()?;
        failing_write.writer.fail_write = true;
        assert!(failing_write.suspend().is_err());
        assert!(
            suspend::is_armed(),
            "failed suspend write must keep restore handlers armed"
        );
        suspend::disarm();
        suspend::disarm_terminate();
        Ok(())
    }
}

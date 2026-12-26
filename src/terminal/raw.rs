//! Raw mode terminal handling.
//!
//! Provides functions to enter and exit raw mode on Unix terminals using termios.
//! Raw mode disables terminal line buffering and echo, allowing character-by-character
//! input reading.
//!
//! # Safety
//! This module uses unsafe code for FFI calls to libc termios functions.
//! These are necessary for low-level terminal control and cannot be avoided.

#![allow(unsafe_code)]
#![allow(clippy::borrow_as_ptr)]

use std::io;
use std::os::unix::io::{AsRawFd, RawFd};
use std::time::Instant;

/// Saved terminal state for restoration.
#[derive(Debug)]
pub struct RawModeGuard {
    fd: RawFd,
    original: libc::termios,
    /// The saved settings were already written back, so `Drop` must not
    /// write them a second time.
    restored: bool,
}

impl RawModeGuard {
    /// Enter raw mode on the given file descriptor.
    ///
    /// Returns a guard that will restore the terminal state when dropped.
    pub fn new<F: AsRawFd>(fd: &F) -> io::Result<Self> {
        let fd = fd.as_raw_fd();
        let original = get_termios(fd)?;
        set_termios(fd, &raw_termios(original))?;
        Ok(Self {
            fd,
            original,
            restored: false,
        })
    }

    /// The descriptor this guard controls.
    #[must_use]
    pub const fn fd(&self) -> RawFd {
        self.fd
    }

    /// The terminal settings in force before raw mode was entered.
    #[must_use]
    pub const fn original(&self) -> libc::termios {
        self.original
    }

    /// Restore the saved settings now and return the result.
    ///
    /// Unlike dropping the guard, this reports the error when the terminal
    /// cannot be put back.
    pub fn restore_now(mut self) -> io::Result<()> {
        self.restore_once()
    }

    /// Restore the saved settings and record that it was done, so `Drop`
    /// does not write them again.
    fn restore_once(&mut self) -> io::Result<()> {
        self.restored = true;
        self.restore()
    }

    /// Restore the original terminal state.
    ///
    /// The guard keeps its settings, so [`reenter`](Self::reenter) can put
    /// raw mode back and `Drop` still restores.
    pub(super) fn restore(&self) -> io::Result<()> {
        set_termios(self.fd, &self.original)
    }

    /// Put raw mode back after [`restore`](Self::restore), from the settings
    /// saved when the guard was made.
    pub(super) fn reenter(&self) -> io::Result<()> {
        set_termios(self.fd, &raw_termios(self.original))
    }
}

/// Derive raw-mode settings from a saved cooked-mode termios.
///
/// Shared with the suspend handler, which must re-enter exactly these
/// settings on `SIGCONT` without going back through `tcgetattr` (the
/// terminal is in cooked mode at that point, so a fresh read would capture
/// the wrong baseline).
pub fn raw_termios(original: libc::termios) -> libc::termios {
    let mut raw = original;

    // Input modes: no break, no CR to NL, no parity check, no strip char,
    // no start/stop output control.
    raw.c_iflag &= !(libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON);

    // Output modes: disable post processing
    raw.c_oflag &= !libc::OPOST;

    // Control modes: set 8 bit chars
    raw.c_cflag |= libc::CS8;

    // Local modes: echo off, canonical off, no extended functions,
    // no signal chars (^C, ^Z, etc)
    raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);

    // Control characters: set minimal input to return, no timeout
    raw.c_cc[libc::VMIN] = 0;
    raw.c_cc[libc::VTIME] = 1; // 100ms timeout for reads

    raw
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        // A dropped guard has no caller to report a failed restore to;
        // `restore_now` is the path that reports it.
        if !self.restored
            && let Err(error) = self.restore()
            && !super::is_hangup_restore_error(&error)
        {
            tracing::error!(%error, "raw-mode restore failed during drop");
        }
    }
}

/// Enter raw mode for stdin.
///
/// Returns a guard that restores the terminal when dropped.
pub fn enable_raw_mode() -> io::Result<RawModeGuard> {
    RawModeGuard::new(&io::stdin())
}

/// Whether stdin is a terminal with canonical input disabled.
///
/// A failed attribute read is treated as not ready. Callers use this only to
/// decide whether terminal replies can be read without the line discipline
/// echoing or buffering them.
#[must_use]
pub fn stdin_is_non_canonical() -> bool {
    let stdin = io::stdin();
    is_tty(&stdin)
        && get_termios(stdin.as_raw_fd()).is_ok_and(|termios| termios.c_lflag & libc::ICANON == 0)
}

/// Polls interrupted by a signal before [`wait_for_stdin_input`] gives up;
/// a resize, the usual reason for the wait, arrives as `SIGWINCH`.
const MAX_INTERRUPTED_POLLS: u32 = 8;

/// Wait until stdin has input to read, or until `deadline`.
///
/// Nothing is read: input that arrives stays queued for whoever reads or
/// discards it next. An error other than an interrupted call ends the wait.
pub fn wait_for_stdin_input(deadline: Instant) {
    let mut poll_fd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    for _ in 0..=MAX_INTERRUPTED_POLLS {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        // Rounded up, so that less than a millisecond left still blocks
        // instead of returning at once.
        let timeout =
            libc::c_int::try_from(remaining.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX);
        // SAFETY: `poll_fd` is one initialized `pollfd` that outlives the
        // call, and the count passed is 1.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, timeout) };
        if ready >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return;
        }
    }
}

/// Wait up to `timeout` for stdin to have bytes to read.
///
/// Returns `true` when a `read` of stdin will not block. A wait interrupted
/// by a signal returns `false`, so the caller polls again.
///
/// # Errors
///
/// Returns the `poll` error other than an interrupted call.
pub fn poll_stdin(timeout: std::time::Duration) -> io::Result<bool> {
    let mut poll_fd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let millis =
        libc::c_int::try_from(timeout.as_micros().div_ceil(1000)).unwrap_or(libc::c_int::MAX);
    // SAFETY: `poll_fd` is one initialized `pollfd` that outlives the call,
    // and the count passed is 1.
    let ready = unsafe { libc::poll(&mut poll_fd, 1, millis) };
    if ready >= 0 {
        return Ok(ready > 0);
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::Interrupted {
        Ok(false)
    } else {
        Err(error)
    }
}

/// Check if the given file descriptor is a TTY.
#[must_use]
pub fn is_tty<F: AsRawFd>(fd: &F) -> bool {
    // SAFETY: isatty is safe to call with any fd
    unsafe { libc::isatty(fd.as_raw_fd()) == 1 }
}

/// Fallback size for a terminal that cannot report a usable one.
pub const DEFAULT_TERMINAL_SIZE: (u16, u16) = (80, 24);

/// Reject a reported size of zero in either dimension.
///
/// Upstream parity: anomalyco/opentui PR #687 — a real TTY can report 0
/// columns or rows while still claiming to be a TTY. Carrying that value
/// forward produces a zero-sized buffer and division by zero downstream, so
/// it is treated as "unknown", not as a size.
fn validate_dimensions(cols: u16, rows: u16) -> io::Result<(u16, u16)> {
    if cols == 0 || rows == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "terminal reported zero dimensions",
        ));
    }
    Ok((cols, rows))
}

/// Get the terminal size.
///
/// Asks stdout first, then stdin, stderr and `/dev/tty`. A wrapper that pipes
/// stdout (`op run`, `script`, a screen recorder) leaves the program on the
/// user's terminal through the others; asking stdout alone fell back to 80x24
/// on every resize (upstream #1344).
///
/// Returns stdout's error if no source reports a size, or an error if the
/// returned dimensions are zero (which would cause division by zero errors in
/// buffer allocation code).
pub fn terminal_size() -> io::Result<(u16, u16)> {
    let stdout = window_size(libc::STDOUT_FILENO);
    if stdout.is_ok() {
        return stdout;
    }
    for fd in [libc::STDIN_FILENO, libc::STDERR_FILENO] {
        if let Ok(size) = window_size(fd) {
            return Ok(size);
        }
    }
    if let Ok(size) = std::fs::File::open("/dev/tty").and_then(|tty| window_size(tty.as_raw_fd())) {
        return Ok(size);
    }
    stdout
}

/// The size `fd`'s terminal reports through `TIOCGWINSZ`.
fn window_size(fd: RawFd) -> io::Result<(u16, u16)> {
    // SAFETY: all-zero is a valid bit pattern for the plain-integer winsize struct
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };

    // SAFETY: ioctl with TIOCGWINSZ is safe when passed a valid winsize struct
    let result = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut size) };

    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    validate_dimensions(size.ws_col, size.ws_row)
}

/// Get the terminal size, falling back to [`DEFAULT_TERMINAL_SIZE`].
///
/// Never returns a zero dimension, so callers can size buffers from it
/// directly (upstream parity: anomalyco/opentui PR #687).
#[must_use]
pub fn terminal_size_or_default() -> (u16, u16) {
    terminal_size().unwrap_or(DEFAULT_TERMINAL_SIZE)
}

/// Get termios attributes.
fn get_termios(fd: RawFd) -> io::Result<libc::termios> {
    // SAFETY: all-zero is a valid bit pattern for the plain-integer termios struct
    let mut termios: libc::termios = unsafe { std::mem::zeroed() };

    // SAFETY: tcgetattr is safe when passed a valid termios struct
    let result = unsafe { libc::tcgetattr(fd, &mut termios) };

    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(termios)
    }
}

/// Set termios attributes.
fn set_termios(fd: RawFd, termios: &libc::termios) -> io::Result<()> {
    // SAFETY: tcsetattr is safe when passed a valid termios struct
    let result = unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, termios) };

    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Discard unread input queued in the kernel line discipline on `fd` when it
/// refers to a terminal (`tcflush(fd, TCIFLUSH)`).
///
/// Called when [`Terminal::suspend`](super::Terminal::suspend) settles so
/// mouse-motion or escape bytes that arrived while disabling modes never reach
/// the shell or next foreground program (GH #55 / upstream PR #1905).
pub(super) fn discard_queued_input_if_tty(fd: RawFd) {
    // SAFETY: `isatty` and `tcflush` are safe libc calls on any descriptor;
    // `tcflush` runs only after `isatty` confirms a TTY.
    unsafe {
        if libc::isatty(fd) == 1 && libc::tcflush(fd, libc::TCIFLUSH) == -1 {
            tracing::debug!(
                error = %io::Error::last_os_error(),
                "tcflush on suspend settle failed"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::IsTerminal;
    use std::os::unix::io::FromRawFd;

    // ============================================
    // TTY Detection Tests
    // ============================================

    #[test]
    fn test_is_tty_stdin() {
        let stdin = io::stdin();
        assert_eq!(is_tty(&stdin), stdin.is_terminal());
    }

    #[test]
    fn test_is_tty_stdout() {
        let stdout = io::stdout();
        assert_eq!(is_tty(&stdout), stdout.is_terminal());
    }

    #[test]
    fn test_is_tty_stderr() {
        let stderr = io::stderr();
        assert_eq!(is_tty(&stderr), stderr.is_terminal());
    }

    #[test]
    fn test_is_tty_pipe_returns_false() -> io::Result<()> {
        // Create a pipe - neither end is a TTY
        let (read_fd, write_fd) = create_pipe()?;

        assert_ne!(read_fd.as_raw_fd(), write_fd.as_raw_fd());
        // Neither end of a pipe is a TTY
        assert!(!is_tty(&read_fd), "Read end of pipe should not be TTY");
        assert!(!is_tty(&write_fd), "Write end of pipe should not be TTY");
        assert_eq!(
            [is_tty(&read_fd), is_tty(&write_fd)],
            [false, false],
            "both pipe ends must report non-TTY"
        );

        // Clean up
        drop(read_fd);
        drop(write_fd);
        Ok(())
    }

    #[test]
    fn test_is_tty_file_returns_false() -> io::Result<()> {
        // Create a temp file - not a TTY
        let file = tempfile::tempfile()?;
        assert!(file.as_raw_fd() >= 0);
        assert!(!is_tty(&file), "Regular file should not be TTY");
        assert!(
            get_termios(file.as_raw_fd()).is_err(),
            "Regular file should not support termios"
        );
        Ok(())
    }

    // ============================================
    // Terminal Size Tests
    // ============================================

    #[test]
    fn test_terminal_size_does_not_panic() {
        match terminal_size() {
            Ok((cols, rows)) => {
                assert!(cols > 0);
                assert!(rows > 0);
            }
            Err(err) => {
                assert_ne!(err.kind(), io::ErrorKind::InvalidData);
            }
        }
    }

    #[test]
    fn test_zero_dimensions_are_invalid() -> io::Result<()> {
        // Upstream PR #687: a real TTY can report 0 columns or rows. Passing
        // that through would size a buffer to zero and divide by it later, so
        // it must be rejected rather than carried forward.
        for (cols, rows) in [(0, 24), (80, 0), (0, 0)] {
            let Err(error) = validate_dimensions(cols, rows) else {
                return Err(io::Error::other("zero dimensions must be rejected"));
            };
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
        assert_eq!(validate_dimensions(80, 24)?, (80, 24));
        assert_eq!(validate_dimensions(1, 1)?, (1, 1));
        Ok(())
    }

    #[test]
    fn test_terminal_size_or_default_never_returns_zero() {
        // The fallback exists so callers can size buffers without repeating
        // the zero check; it must hold with or without a TTY present.
        let (cols, rows) = terminal_size_or_default();
        assert!(cols > 0, "fallback size must have positive columns");
        assert!(rows > 0, "fallback size must have positive rows");
    }

    #[test]
    fn test_raw_termios_disables_echo_and_canonical_mode() {
        // The suspend handler rebuilds raw mode from the saved cooked-mode
        // settings on resume, so this derivation must be the same one
        // RawModeGuard::new applies.
        let mut cooked: libc::termios = unsafe { std::mem::zeroed() };
        cooked.c_lflag = libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG;
        cooked.c_iflag = libc::ICRNL | libc::IXON;
        cooked.c_oflag = libc::OPOST;

        let raw = raw_termios(cooked);

        assert_eq!(raw.c_lflag & libc::ECHO, 0, "echo must be off in raw mode");
        assert_eq!(raw.c_lflag & libc::ICANON, 0);
        assert_eq!(raw.c_iflag & libc::ICRNL, 0);
        assert_eq!(raw.c_oflag & libc::OPOST, 0);
        assert_ne!(raw.c_cflag & libc::CS8, 0);
    }

    #[test]
    fn test_terminal_size_valid_dimensions() {
        let (cols, rows) = match terminal_size() {
            Ok((cols, rows)) => (cols, rows),
            Err(err) => {
                assert!(
                    !err.to_string().is_empty(),
                    "terminal_size error should carry a message"
                );
                terminal_size_or_default()
            }
        };
        assert!(cols > 0, "Columns should be positive");
        assert!(rows > 0, "Rows should be positive");
        assert!(cols < 10000, "Columns should be reasonable");
        assert!(rows < 10000, "Rows should be reasonable");
    }

    // ============================================
    // Termios Flag Tests
    // ============================================

    #[test]
    fn test_termios_input_flags_disabled() {
        // Verify the flags that should be disabled in raw mode
        let input_flags_to_disable =
            libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON;

        // These should all be present in the disable mask
        assert_ne!(input_flags_to_disable & libc::BRKINT, 0);
        assert_ne!(input_flags_to_disable & libc::ICRNL, 0);
        assert_ne!(input_flags_to_disable & libc::INPCK, 0);
        assert_ne!(input_flags_to_disable & libc::ISTRIP, 0);
        assert_ne!(input_flags_to_disable & libc::IXON, 0);
    }

    #[test]
    fn test_termios_local_flags_disabled() {
        // Local flags that should be disabled
        let local_flags_to_disable = libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG;

        assert_ne!(local_flags_to_disable & libc::ECHO, 0);
        assert_ne!(local_flags_to_disable & libc::ICANON, 0);
        assert_ne!(local_flags_to_disable & libc::IEXTEN, 0);
        assert_ne!(local_flags_to_disable & libc::ISIG, 0);
    }

    #[test]
    fn test_termios_control_chars() {
        // VMIN and VTIME indices should be valid
        const { assert!(libc::VMIN < libc::NCCS) };
        const { assert!(libc::VTIME < libc::NCCS) };
    }

    // ============================================
    // RawModeGuard Tests
    // ============================================

    #[test]
    fn test_raw_mode_guard_debug() {
        // RawModeGuard should implement Debug
        // We can't actually enter raw mode without a TTY, but we can test the type
        fn assert_debug<T: std::fmt::Debug>() {}
        assert_debug::<RawModeGuard>();
    }

    #[test]
    fn test_raw_mode_guard_new_on_pipe_fails() -> io::Result<()> {
        // RawModeGuard should fail on a pipe (not a TTY)
        let (read_fd, _write_fd) = create_pipe()?;
        let Err(error) = RawModeGuard::new(&read_fd) else {
            return Err(io::Error::other("RawModeGuard should fail on pipe"));
        };

        // Should fail because pipe is not a TTY
        assert!(
            matches!(
                error.raw_os_error(),
                Some(libc::ENOTTY | libc::ENODEV | libc::EINVAL)
            ),
            "unexpected errno for RawModeGuard on pipe: {error:?}"
        );
        assert!(!is_tty(&read_fd));
        Ok(())
    }

    // ============================================
    // Internal Function Tests
    // ============================================

    #[test]
    fn test_get_termios_on_pipe_fails() -> io::Result<()> {
        // get_termios should fail on a pipe
        let (read_fd, _write_fd) = create_pipe()?;
        let Err(error) = get_termios(read_fd.as_raw_fd()) else {
            return Err(io::Error::other("get_termios should fail on pipe"));
        };

        assert!(
            matches!(
                error.raw_os_error(),
                Some(libc::ENOTTY | libc::ENODEV | libc::EINVAL)
            ),
            "unexpected errno for get_termios on pipe: {error:?}"
        );
        assert!(!is_tty(&read_fd));
        Ok(())
    }

    #[test]
    fn test_set_termios_on_pipe_fails() -> io::Result<()> {
        // set_termios should fail on a pipe
        let (read_fd, _write_fd) = create_pipe()?;
        let termios: libc::termios = unsafe { std::mem::zeroed() };
        let Err(error) = set_termios(read_fd.as_raw_fd(), &termios) else {
            return Err(io::Error::other("set_termios should fail on pipe"));
        };

        assert!(
            matches!(
                error.raw_os_error(),
                Some(libc::ENOTTY | libc::ENODEV | libc::EINVAL)
            ),
            "unexpected errno for set_termios on pipe: {error:?}"
        );
        assert!(!is_tty(&read_fd));
        Ok(())
    }

    // ============================================
    // Edge Case Tests
    // ============================================

    #[test]
    fn test_is_tty_with_invalid_fd() {
        // Create a struct that yields an invalid fd
        struct InvalidFd;
        impl AsRawFd for InvalidFd {
            fn as_raw_fd(&self) -> RawFd {
                -1 // Invalid fd
            }
        }

        // Should return false for invalid fd
        assert!(!is_tty(&InvalidFd), "Invalid fd should not be TTY");
    }

    #[test]
    fn test_get_termios_with_invalid_fd_fails() {
        let result = get_termios(-1);
        assert!(result.is_err(), "get_termios should fail on invalid fd");
    }

    #[test]
    fn test_set_termios_with_invalid_fd_fails() {
        let termios: libc::termios = unsafe { std::mem::zeroed() };
        let result = set_termios(-1, &termios);
        assert!(result.is_err(), "set_termios should fail on invalid fd");
    }

    // ============================================
    // Restore Reporting Tests
    // ============================================

    fn open_pty() -> io::Result<(File, File)> {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        // SAFETY: both out-pointers are valid; the name, settings and size
        // pointers may be null.
        let result = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openpty succeeded, so both descriptors are open and owned here.
        Ok(unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) })
    }

    /// Put /dev/null under `fd`'s number, so a restore meets a descriptor
    /// that is no longer a terminal. Closing it instead would free the number
    /// for another test thread to reuse.
    fn replace_with_dev_null(fd: RawFd) -> io::Result<()> {
        let null = File::open("/dev/null")?;
        // SAFETY: both descriptors are open; dup2 replaces the second.
        let replaced = unsafe { libc::dup2(null.as_raw_fd(), fd) };
        if replaced != fd {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    #[test]
    fn restore_now_on_a_pty_puts_back_canonical_mode_and_echo() -> io::Result<()> {
        let (_master, slave) = open_pty()?;
        let fd = slave.as_raw_fd();
        let cooked = get_termios(fd)?;
        assert_eq!(cooked.c_lflag & libc::ICANON, libc::ICANON);
        assert_eq!(cooked.c_lflag & libc::ECHO, libc::ECHO);

        let guard = RawModeGuard::new(&slave)?;
        assert_eq!(guard.fd(), fd);
        let raw = get_termios(fd)?;
        assert_eq!(raw.c_lflag & (libc::ICANON | libc::ECHO), 0);
        assert_ne!(raw.c_lflag, cooked.c_lflag);

        guard.restore_now()?;
        let after = get_termios(fd)?;
        assert_eq!(after.c_lflag, cooked.c_lflag);
        assert_eq!(after.c_lflag & libc::ICANON, libc::ICANON);
        assert_eq!(after.c_lflag & libc::ECHO, libc::ECHO);
        Ok(())
    }

    #[test]
    fn restore_now_returns_the_error_when_the_descriptor_is_no_longer_a_terminal() -> io::Result<()>
    {
        let (master, slave) = open_pty()?;
        let guard = RawModeGuard::new(&slave)?;
        replace_with_dev_null(slave.as_raw_fd())?;
        drop(master);

        let Err(error) = guard.restore_now() else {
            return Err(io::Error::other("restoring over /dev/null must fail"));
        };
        // Linux reports ENOTTY for /dev/null and macOS reports ENODEV.
        assert!(matches!(
            error.raw_os_error(),
            Some(libc::ENOTTY | libc::ENODEV)
        ));
        assert!(!is_tty(&slave));
        Ok(())
    }

    #[test]
    fn a_guard_that_already_restored_does_not_restore_again_when_dropped() -> io::Result<()> {
        let (_master, slave) = open_pty()?;
        let fd = slave.as_raw_fd();
        let cooked = get_termios(fd)?;
        assert_eq!(cooked.c_lflag & libc::ICANON, libc::ICANON);
        let mut guard = RawModeGuard::new(&slave)?;
        guard.restore_once()?;
        assert!(guard.restored);

        // Another owner puts the terminal back in raw mode. A second restore
        // from the dropped guard would undo that.
        set_termios(fd, &raw_termios(cooked))?;
        drop(guard);

        let after = get_termios(fd)?;
        assert_eq!(after.c_lflag & libc::ICANON, 0);
        assert_eq!(after.c_lflag & libc::ECHO, 0);
        assert_ne!(after.c_lflag, cooked.c_lflag);
        Ok(())
    }

    // ============================================
    // Helper Functions
    // ============================================

    /// Create a pipe and return both ends as Files for RAII cleanup
    fn create_pipe() -> io::Result<(File, File)> {
        let mut fds = [0i32; 2];
        let result = unsafe { libc::pipe(fds.as_mut_ptr()) };
        if result == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: pipe() succeeded, so fds are valid
        let read_file = unsafe { File::from_raw_fd(fds[0]) };
        let write_file = unsafe { File::from_raw_fd(fds[1]) };
        Ok((read_file, write_file))
    }
}

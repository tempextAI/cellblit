//! Raw mode and terminal size on targets that are neither Unix nor Windows.
//!
//! The Unix module (`raw.rs`) drives termios and `TIOCGWINSZ`, and the
//! Windows module (`windows/raw.rs`) drives the console API. No equivalent is
//! implemented here, so the crate builds on other targets but cannot enter
//! raw mode or read the terminal size:
//! [`enable_raw_mode`], [`poll_stdin`], and [`terminal_size`] return
//! [`io::ErrorKind::Unsupported`], and [`terminal_size_or_default`] returns
//! [`DEFAULT_TERMINAL_SIZE`]. Output through `ConsoleWriter` is unaffected.

use std::convert::Infallible;
use std::io::{self, IsTerminal};
use std::time::Instant;

/// Saved terminal state for restoration.
///
/// Raw mode is not implemented on this target, so the type has no values.
#[derive(Debug)]
pub struct RawModeGuard {
    _never: Infallible,
}

impl RawModeGuard {
    /// Enter raw mode on the given terminal.
    ///
    /// # Errors
    ///
    /// Always returns [`io::ErrorKind::Unsupported`] on this target.
    pub fn new<T: IsTerminal>(_terminal: &T) -> io::Result<Self> {
        Err(unsupported("raw mode"))
    }

    /// Restore the saved terminal state now and return the result.
    ///
    /// No guard exists on this target, so this cannot be called.
    pub fn restore_now(self) -> io::Result<()> {
        match self._never {}
    }
}

/// Enter raw mode for stdin.
///
/// # Errors
///
/// Always returns [`io::ErrorKind::Unsupported`] on this target.
pub fn enable_raw_mode() -> io::Result<RawModeGuard> {
    RawModeGuard::new(&io::stdin())
}

/// Whether stdin is a terminal with canonical input disabled.
///
/// Always `false`: raw mode is never entered on this target, so the renderer
/// keeps a deferred capability probe deferred rather than sending it to a
/// terminal that would echo the replies.
#[must_use]
pub const fn stdin_is_non_canonical() -> bool {
    false
}

/// Wait until stdin has input to read, or until `deadline`.
///
/// Returns at once: raw mode is never entered on this target, so no terminal
/// reply is ever waited for.
pub const fn wait_for_stdin_input(_deadline: Instant) {}

/// Wait up to `timeout` for stdin to have bytes to read.
///
/// # Errors
///
/// Always returns [`io::ErrorKind::Unsupported`] on this target.
pub fn poll_stdin(_timeout: std::time::Duration) -> io::Result<bool> {
    Err(unsupported("stdin polling"))
}

/// Check whether the given handle is a terminal.
#[must_use]
pub fn is_tty<T: IsTerminal>(terminal: &T) -> bool {
    terminal.is_terminal()
}

/// Fallback size for a terminal that cannot report a usable one.
pub const DEFAULT_TERMINAL_SIZE: (u16, u16) = (80, 24);

/// Get the terminal size.
///
/// # Errors
///
/// Always returns [`io::ErrorKind::Unsupported`] on this target.
pub fn terminal_size() -> io::Result<(u16, u16)> {
    Err(unsupported("terminal size query"))
}

/// Get the terminal size, falling back to [`DEFAULT_TERMINAL_SIZE`].
#[must_use]
pub fn terminal_size_or_default() -> (u16, u16) {
    terminal_size().unwrap_or(DEFAULT_TERMINAL_SIZE)
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} is implemented only for Unix terminals"),
    )
}

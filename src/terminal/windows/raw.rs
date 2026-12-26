//! Raw mode, terminal size and input waits on the Windows console.
//!
//! The Unix module (`raw.rs`) drives termios. Here the same functions drive
//! the console API through `kernel32`, as `console.rs` already does for
//! output, so no extra dependency is needed:
//!
//! - Raw mode clears line input, echo and processed input on stdin, turns on
//!   virtual-terminal input so keys and mouse reports arrive as the escape
//!   sequences the input parser reads on Unix, switches the input code page
//!   to UTF-8, and turns on virtual-terminal processing for stdout. Ctrl+C
//!   then arrives as byte `0x03`, as it does in Unix raw mode. The guard
//!   restores all of it when dropped.
//! - The size is the visible window of the console screen buffer.
//! - An input wait looks at the waiting console events and discards those
//!   that carry no character (key releases, focus and resize records), so a
//!   following `read` finds bytes instead of blocking.
//!
//! Unlike Unix, nothing restores the console if the process is terminated
//! without unwinding; there is no signal to catch.

#![allow(unsafe_code)]

use std::io::{self, IsTerminal};
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::time::{Duration, Instant};

/// Saved console state for restoration.
#[derive(Debug)]
pub struct RawModeGuard {
    input: RawHandle,
    input_mode: u32,
    output: Option<(RawHandle, u32)>,
    input_code_page: u32,
    /// The saved modes were already written back, so `Drop` must not write
    /// them a second time.
    restored: bool,
}

// SAFETY: The handles are the process's standard handles, as sendable as `Stdin`.
unsafe impl Send for RawModeGuard {}

impl RawModeGuard {
    /// Enter raw mode on the given console input handle.
    ///
    /// Returns a guard that restores the console when dropped.
    ///
    /// # Errors
    ///
    /// Returns the console error when the handle is not a console or its
    /// mode cannot be set.
    pub fn new<H: AsRawHandle>(terminal: &H) -> io::Result<Self> {
        let input = terminal.as_raw_handle();
        let input_mode = console_mode(input)?;
        let raw_input = (input_mode
            & !(win::ENABLE_LINE_INPUT | win::ENABLE_ECHO_INPUT | win::ENABLE_PROCESSED_INPUT))
            | win::ENABLE_VIRTUAL_TERMINAL_INPUT;
        set_console_mode(input, raw_input)?;

        // SAFETY: GetConsoleCP takes no arguments.
        let input_code_page = unsafe { win::GetConsoleCP() };
        // SAFETY: SetConsoleCP takes a code page number; failure leaves the
        // code page unchanged, which only affects non-ASCII input.
        unsafe { win::SetConsoleCP(win::CP_UTF8) };

        // Output is best effort: a redirected stdout has no console mode, and
        // only a mode this guard changed is restored.
        let stdout = io::stdout().as_raw_handle();
        let output = console_mode(stdout).ok().and_then(|mode| {
            set_console_mode(
                stdout,
                mode | win::ENABLE_PROCESSED_OUTPUT | win::ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            )
            .ok()
            .map(|()| (stdout, mode))
        });

        Ok(Self {
            input,
            input_mode,
            output,
            input_code_page,
            restored: false,
        })
    }

    /// Restore the saved console state now and return the result.
    ///
    /// Unlike dropping the guard, this reports the error when the console
    /// cannot be put back.
    pub fn restore_now(mut self) -> io::Result<()> {
        self.restored = true;
        self.restore()
    }

    /// Restore the original console state. Every step runs; the first
    /// error is returned.
    fn restore(&self) -> io::Result<()> {
        let input = set_console_mode(self.input, self.input_mode);
        let output = self
            .output
            .map_or(Ok(()), |(handle, mode)| set_console_mode(handle, mode));
        if self.input_code_page != 0 {
            // SAFETY: SetConsoleCP takes a code page number.
            unsafe { win::SetConsoleCP(self.input_code_page) };
        }
        input.and(output)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        // A destructor cannot report the error; the console keeps whatever
        // mode the failed step left, as the Unix guard does on a failed
        // `tcsetattr`. `restore_now` is the path that reports it.
        if self.restored {
            return;
        }
        if let Err(error) = self.restore() {
            tracing::warn!(%error, "restoring the console mode failed");
        }
    }
}

/// Enter raw mode for stdin.
///
/// Returns a guard that restores the console when dropped.
///
/// # Errors
///
/// Returns the console error when stdin is not a console.
pub fn enable_raw_mode() -> io::Result<RawModeGuard> {
    RawModeGuard::new(&io::stdin())
}

/// Whether stdin is a console with line input disabled.
#[must_use]
pub fn stdin_is_non_canonical() -> bool {
    console_mode(io::stdin().as_raw_handle()).is_ok_and(|mode| mode & win::ENABLE_LINE_INPUT == 0)
}

/// Wait until stdin has input to read, or until `deadline`.
///
/// Nothing is read except console events that carry no character.
pub fn wait_for_stdin_input(deadline: Instant) {
    // A failed wait ends early, as the Unix wait does on a `poll` error;
    // whoever reads stdin next sees the console error itself.
    poll_stdin(deadline.saturating_duration_since(Instant::now())).ok();
}

/// Wait up to `timeout` for stdin to have bytes to read.
///
/// Returns `true` when a `read` of stdin will not block. Console events that
/// carry no character (key releases, focus changes, resizes) are discarded
/// on the way, because they wake a wait but give a `read` nothing. When
/// stdin is not a console, returns `true` at once and the caller's `read`
/// decides.
///
/// # Errors
///
/// Returns the console error when the wait or the event read fails.
pub fn poll_stdin(timeout: Duration) -> io::Result<bool> {
    let input = io::stdin().as_raw_handle();
    if console_mode(input).is_err() {
        return Ok(true);
    }
    let deadline = Instant::now() + timeout;
    loop {
        if has_character_event(input)? {
            return Ok(true);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(false);
        }
        let millis = u32::try_from(remaining.as_millis().max(1)).unwrap_or(u32::MAX - 1);
        // SAFETY: waiting on a live console input handle.
        match unsafe { win::WaitForSingleObject(input, millis) } {
            win::WAIT_OBJECT_0 => {}
            win::WAIT_TIMEOUT => return Ok(false),
            _ => return Err(io::Error::last_os_error()),
        }
    }
}

/// Whether the console input queue holds a key press that carries a
/// character; events in front of it that carry none are removed.
fn has_character_event(input: RawHandle) -> io::Result<bool> {
    loop {
        let mut record = win::InputRecord::default();
        let mut count = 0u32;
        // SAFETY: one record buffer and a count that outlive the call.
        if unsafe { win::PeekConsoleInputW(input, &raw mut record, 1, &raw mut count) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if count == 0 {
            return Ok(false);
        }
        if record.event_type == win::KEY_EVENT
            && record.key.key_down != 0
            && record.key.unicode_char != 0
        {
            return Ok(true);
        }
        // SAFETY: as above; this removes the record just peeked.
        if unsafe { win::ReadConsoleInputW(input, &raw mut record, 1, &raw mut count) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
}

/// Check whether the given handle is a terminal.
#[must_use]
pub fn is_tty<T: IsTerminal>(terminal: &T) -> bool {
    terminal.is_terminal()
}

/// Fallback size for a terminal that cannot report a usable one.
pub const DEFAULT_TERMINAL_SIZE: (u16, u16) = (80, 24);

/// Get the terminal size: the visible window of the console screen buffer.
///
/// Asks stdout first, then stderr, as the Unix module asks more than one
/// handle.
///
/// # Errors
///
/// Returns stdout's error when no handle is a console, or an error when the
/// window has a zero dimension.
pub fn terminal_size() -> io::Result<(u16, u16)> {
    let stdout = window_size(io::stdout().as_raw_handle());
    if stdout.is_ok() {
        return stdout;
    }
    window_size(io::stderr().as_raw_handle()).or(stdout)
}

/// Get the terminal size, falling back to [`DEFAULT_TERMINAL_SIZE`].
#[must_use]
pub fn terminal_size_or_default() -> (u16, u16) {
    terminal_size().unwrap_or(DEFAULT_TERMINAL_SIZE)
}

fn window_size(handle: RawHandle) -> io::Result<(u16, u16)> {
    let mut info = win::ConsoleScreenBufferInfo::default();
    // SAFETY: GetConsoleScreenBufferInfo writes one struct through the
    // pointer, which outlives the call.
    if unsafe { win::GetConsoleScreenBufferInfo(handle, &raw mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let window = info.window;
    let cols = i32::from(window.right) - i32::from(window.left) + 1;
    let rows = i32::from(window.bottom) - i32::from(window.top) + 1;
    match (u16::try_from(cols), u16::try_from(rows)) {
        (Ok(cols), Ok(rows)) if cols > 0 && rows > 0 => Ok((cols, rows)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "terminal reported zero dimensions",
        )),
    }
}

fn console_mode(handle: RawHandle) -> io::Result<u32> {
    let mut mode = 0u32;
    // SAFETY: GetConsoleMode only writes through the provided pointer.
    if unsafe { win::GetConsoleMode(handle, &raw mut mode) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(mode)
}

fn set_console_mode(handle: RawHandle, mode: u32) -> io::Result<()> {
    // SAFETY: SetConsoleMode takes a handle and a flag word.
    if unsafe { win::SetConsoleMode(handle, mode) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// FFI layouts follow the Windows headers. Fields that are never read are
// underscore-named padding, kept so the sizes and offsets match.
mod win {
    use std::os::windows::io::RawHandle;

    pub const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
    pub const ENABLE_LINE_INPUT: u32 = 0x0002;
    pub const ENABLE_ECHO_INPUT: u32 = 0x0004;
    pub const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;
    pub const ENABLE_PROCESSED_OUTPUT: u32 = 0x0001;
    pub const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    pub const CP_UTF8: u32 = 65001;
    pub const KEY_EVENT: u16 = 0x0001;
    pub const WAIT_OBJECT_0: u32 = 0;
    pub const WAIT_TIMEOUT: u32 = 0x0000_0102;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct SmallRect {
        pub left: i16,
        pub top: i16,
        pub right: i16,
        pub bottom: i16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct ConsoleScreenBufferInfo {
        /// `dwSize` and `dwCursorPosition`, two `COORD`s.
        pub _size_and_cursor: [i16; 4],
        pub _attributes: u16,
        pub window: SmallRect,
        /// `dwMaximumWindowSize`, a `COORD`.
        pub _maximum_window_size: [i16; 2],
    }

    /// `KEY_EVENT_RECORD`; the largest event in the `INPUT_RECORD` union is
    /// 16 bytes, so this member gives the union its size and alignment.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct KeyEventRecord {
        pub key_down: i32,
        /// `wRepeatCount`, `wVirtualKeyCode` and `wVirtualScanCode`.
        pub _repeat_and_codes: [u16; 3],
        pub unicode_char: u16,
        pub _control_key_state: u32,
    }

    /// `INPUT_RECORD`, read as a key event; other event types are only
    /// checked by `event_type` and discarded.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct InputRecord {
        pub event_type: u16,
        pub key: KeyEventRecord,
    }

    // SAFETY: Standard Win32 kernel32 console APIs using the Windows system ABI;
    // callers pass valid handles and properly initialized C-layout buffers.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetConsoleMode(handle: RawHandle, mode: *mut u32) -> i32;
        pub fn SetConsoleMode(handle: RawHandle, mode: u32) -> i32;
        pub fn GetConsoleCP() -> u32;
        pub fn SetConsoleCP(code_page: u32) -> i32;
        pub fn GetConsoleScreenBufferInfo(
            handle: RawHandle,
            info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
        pub fn PeekConsoleInputW(
            handle: RawHandle,
            buffer: *mut InputRecord,
            length: u32,
            read: *mut u32,
        ) -> i32;
        pub fn ReadConsoleInputW(
            handle: RawHandle,
            buffer: *mut InputRecord,
            length: u32,
            read: *mut u32,
        ) -> i32;
        pub fn WaitForSingleObject(handle: RawHandle, milliseconds: u32) -> u32;
    }
}

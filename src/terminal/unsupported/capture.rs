//! Output capture on targets without Unix descriptors.
//!
//! The Unix module (`capture.rs`) redirects descriptors with `dup2`. No
//! equivalent is implemented here, so every constructor returns
//! [`io::ErrorKind::Unsupported`] and the type has no values.

use std::convert::Infallible;
use std::io;

/// The most output one [`OutputCapture::read_new`] call returns.
pub const READ_CHUNK_BYTES: usize = 64 * 1024;

/// Program output diverted away from the terminal.
///
/// Descriptor redirection is not implemented on this target.
pub struct OutputCapture {
    never: Infallible,
}

impl OutputCapture {
    /// Capture standard output.
    ///
    /// # Errors
    ///
    /// Always returns [`io::ErrorKind::Unsupported`] on this target.
    pub fn stdout() -> io::Result<Self> {
        Err(unsupported())
    }

    /// Capture standard error.
    ///
    /// # Errors
    ///
    /// Always returns [`io::ErrorKind::Unsupported`] on this target.
    pub fn stderr() -> io::Result<Self> {
        Err(unsupported())
    }

    /// Capture standard output and standard error into one sink.
    ///
    /// # Errors
    ///
    /// Always returns [`io::ErrorKind::Unsupported`] on this target.
    pub fn stdout_and_stderr() -> io::Result<Self> {
        Err(unsupported())
    }

    /// Return the captured output written since the last call.
    ///
    /// # Errors
    ///
    /// None on this target: no capture can exist to call it on.
    pub fn read_new(&mut self) -> io::Result<Vec<u8>> {
        match self.never {}
    }

    /// Put the descriptors back and return everything not yet read.
    ///
    /// # Errors
    ///
    /// None on this target: no capture can exist to call it on.
    pub fn restore(self) -> io::Result<Vec<u8>> {
        match self.never {}
    }
}

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "output capture is implemented only for Unix descriptors",
    )
}

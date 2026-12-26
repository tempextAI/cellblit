//! Raw stdin logging for input debugging.
//!
//! Port of upstream anomalyco/opentui commit `34e78b2`: when the
//! `OTUI_STDIN_LOG` environment variable names a file, the raw stdin byte
//! stream is written to it exactly as received, before any parsing. The file
//! is truncated at setup and created owner-readable only, because it can
//! contain passwords or other sensitive input. Writes are synchronous, so
//! logging is intended for short debugging sessions.
//!
//! Upstream hooks its renderer's stdin handler. This crate leaves the read
//! loop to the application, so binaries wire [`StdinLog`] at their read
//! site: `demo_showcase` and the interactive examples do this, and
//! applications can do the same.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// Environment variable naming the raw stdin log file.
pub const STDIN_LOG_ENV: &str = "OTUI_STDIN_LOG";

/// Appends the raw stdin byte stream to a debug log file.
#[derive(Debug)]
pub struct StdinLog {
    file: File,
}

impl StdinLog {
    /// Open the log named by `OTUI_STDIN_LOG`, truncating it.
    ///
    /// Returns `None` when the variable is unset or empty. A set variable
    /// whose file cannot be created is logged via `tracing::warn!` rather than
    /// writing directly to stderr, and logging stays disabled.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os(STDIN_LOG_ENV).filter(|path| !path.is_empty())?;
        match Self::create(Path::new(&path)) {
            Ok(log) => Some(log),
            Err(error) => {
                tracing::warn!(
                    env = STDIN_LOG_ENV,
                    path = %path.display(),
                    %error,
                    "cannot open stdin log file"
                );
                None
            }
        }
    }

    /// Create (or truncate) the log file at `path`, owner-accessible only.
    ///
    /// # Errors
    ///
    /// Rejects unsafe Unix destinations before truncating them. Returns an
    /// I/O error if the file cannot be opened or cleared.
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        let file = options.open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // Validate the open descriptor, not a path that could be replaced.
            let info = file.metadata()?;
            #[allow(unsafe_code)]
            // SAFETY: geteuid only reads the effective user ID and takes no arguments.
            let uid = unsafe { libc::geteuid() };
            if !info.is_file() || info.uid() != uid || info.nlink() != 1 || info.mode() & 0o077 != 0
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "stdin log must be a private, single-link regular file owned by this user",
                ));
            }
        }
        file.set_len(0)?;
        Ok(Self { file })
    }

    /// Append one raw stdin chunk, exactly as received.
    pub fn record(&mut self, bytes: &[u8]) {
        if let Err(error) = self.file.write_all(bytes) {
            tracing::warn!(%error, "stdin log write failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Byte chunks from upstream renderer.stdin-log.test.ts: a bracketed
    // paste marker split across chunks plus an invalid 0xFF byte, none of
    // which may be altered by logging.
    const CHUNKS: [&[u8]; 3] = [
        &[0x1b, 0x5b, 0x32],
        &[0x30, 0x30, 0x7e, 0x66, 0x6f, 0x0a, 0xff],
        &[0x1b, 0x5b, 0x32, 0x30, 0x31, 0x7e],
    ];

    #[test]
    fn writes_the_raw_stdin_byte_stream() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("stdin.bin");
        StdinLog::create(&path)?.record(b"stale data");

        let mut log = StdinLog::create(&path)?;
        for chunk in CHUNKS {
            log.record(chunk);
        }
        drop(log);

        let expected: Vec<u8> = CHUNKS.concat();
        assert_eq!(std::fs::read(&path)?, expected);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn log_file_is_owner_accessible_only() {
        use std::os::unix::fs::PermissionsExt;

        let path = std::env::temp_dir().join(format!("opentui-stdin-mode-{}", std::process::id()));
        let log = StdinLog::create(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        drop(log);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn from_env_is_disabled_when_unset() {
        // The variable is only set by binaries under test in child
        // processes, never in this test process.
        assert!(std::env::var_os(STDIN_LOG_ENV).is_none());
        assert!(StdinLog::from_env().is_none());
    }

    #[test]
    fn create_truncates_before_each_session() {
        let path = std::env::temp_dir().join(format!("opentui-stdin-trunc-{}", std::process::id()));
        {
            let mut first = StdinLog::create(&path).unwrap();
            first.file.write_all(b"previous session").unwrap();
        }
        let log = StdinLog::create(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        drop(log);
        std::fs::remove_file(&path).unwrap();
    }
}

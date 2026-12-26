//! Capturing program output that would otherwise land on the screen.
//!
//! Upstream evidence: anomalyco/opentui #293. A TUI owns the screen, so a
//! stray `println!` from library code — or from the application's own logging
//! — corrupts the frame. [`LogConsole`](crate::console::LogConsole) can show
//! that output inside the interface and hands it back oldest-first when it is
//! torn down, but something has to divert the bytes to it first. That is what
//! this module does.
//!
//! The redirect happens at the descriptor, not in Rust's `println!` machinery,
//! so it also catches writes from C libraries and from code that took its own
//! copy of stdout.
//!
//! # Ordering against terminal teardown
//!
//! Restore the capture **before**
//! [`Terminal::cleanup`](crate::terminal::Terminal::cleanup). Cleanup writes
//! the mode-disabling bytes to stdout and flushes them while raw mode is still
//! on (upstream #904 / PR #905); with a capture still in force those bytes go
//! into the capture sink instead of the terminal, and the terminal is left with
//! mouse tracking and the alternate screen on — the exact failure the cleanup
//! ordering exists to prevent. Restoring first also means the replayed log
//! reaches the real terminal.
//!
//!
//! # Why a file and not a pipe
//!
//! A pipe holds about 64 KB before a write blocks. An application that logs
//! more than that between reads would deadlock against itself, because the only
//! thread that could drain the pipe is the one blocked writing to it. Writes to
//! a regular file never block, so nothing is lost and nothing can hang. The
//! sink is unlinked as soon as it is opened: it has no name for anything else
//! to find, and the kernel frees it when the last descriptor closes, including
//! on a crash.
//!
//! The other side of never blocking the writer is that the sink never bounds
//! itself: a program in a runaway `println!` loop can leave any amount of
//! output there between two polls. [`OutputCapture::read_new`] therefore
//! returns at most one fixed-size chunk per call, so the cost of a poll follows
//! the reader's schedule rather than the writer's volume.

#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::io::{AsRawFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};

/// The most output one [`OutputCapture::read_new`] call returns.
///
/// Sized to match the pipe capacity the file sink replaces: enough that an
/// ordinary logging application drains in a single call, small enough that a
/// runaway one costs a fixed allocation per poll instead of one sized by how
/// much it wrote.
pub const READ_CHUNK_BYTES: usize = 64 * 1024;

/// Program output diverted away from the terminal.
///
/// Redirects one or more descriptors into a private sink and puts them back on
/// [`restore`](Self::restore) or on drop. Read the captured bytes as the
/// program runs with [`read_new`](Self::read_new), and take whatever is left
/// from `restore`; between them every captured byte is returned exactly once.
pub struct OutputCapture {
    /// `(descriptor, saved copy of what it pointed at)`, in redirect order.
    targets: Vec<(RawFd, RawFd)>,
    sink: File,
    /// How far into the sink [`read_new`](Self::read_new) has already read.
    offset: u64,
    restored: bool,
}

impl OutputCapture {
    /// Capture standard output.
    ///
    /// # Errors
    ///
    /// Returns the underlying error if the sink cannot be created or the
    /// descriptor cannot be redirected.
    pub fn stdout() -> io::Result<Self> {
        Self::redirect(&[libc::STDOUT_FILENO])
    }

    /// Capture standard error.
    ///
    /// # Errors
    ///
    /// As [`stdout`](Self::stdout).
    pub fn stderr() -> io::Result<Self> {
        Self::redirect(&[libc::STDERR_FILENO])
    }

    /// Capture standard output and standard error into one sink.
    ///
    /// Sharing the sink is what preserves arrival order between the two
    /// streams; two separate captures could only be replayed one after the
    /// other, which scrambles a log that interleaves them.
    ///
    /// # Errors
    ///
    /// As [`stdout`](Self::stdout).
    pub fn stdout_and_stderr() -> io::Result<Self> {
        Self::redirect(&[libc::STDOUT_FILENO, libc::STDERR_FILENO])
    }

    /// Capture the given descriptors into one sink.
    ///
    /// # Errors
    ///
    /// Returns the underlying error if the sink cannot be created or a
    /// descriptor cannot be redirected. On a partial failure, restoration of
    /// every redirected descriptor is attempted before returning.
    pub fn redirect(targets: &[RawFd]) -> io::Result<Self> {
        let sink = create_sink()?;
        let mut capture = Self {
            targets: Vec::with_capacity(targets.len()),
            sink,
            offset: 0,
            restored: false,
        };

        for &target in targets {
            // Bytes buffered in Rust's own writer were produced before the
            // capture began but would be written after it, so they have to be
            // pushed out while the descriptor still points at the terminal.
            if let Err(error) = flush_std_writer(target) {
                capture.restore_descriptors()?;
                return Err(error);
            }

            // F_DUPFD_CLOEXEC rather than dup: the saved copy must not leak
            // into a child process.
            // SAFETY: duplicating a descriptor the caller named.
            let saved = unsafe { libc::fcntl(target, libc::F_DUPFD_CLOEXEC, 0) };
            if saved < 0 {
                let error = io::Error::last_os_error();
                capture.restore_descriptors()?;
                return Err(error);
            }
            // SAFETY: pointing `target` at the sink; both descriptors are open.
            if unsafe { libc::dup2(capture.sink.as_raw_fd(), target) } < 0 {
                let error = io::Error::last_os_error();
                close_fd(saved);
                capture.restore_descriptors()?;
                return Err(error);
            }
            capture.targets.push((target, saved));
        }

        Ok(capture)
    }

    /// Take up to [`READ_CHUNK_BYTES`] of the output captured since the last
    /// read.
    ///
    /// Returns an empty vector when nothing new has been written. Each byte is
    /// returned once: the read position only moves forward, so calling again
    /// returns the next chunk and a caller that wants everything now calls
    /// until the result is empty.
    ///
    /// # Errors
    ///
    /// Returns the underlying error if the sink cannot be read.
    pub fn read_new(&mut self) -> io::Result<Vec<u8>> {
        let end = self.sink.metadata()?.len();
        let Some(pending) = end.checked_sub(self.offset).filter(|&len| len > 0) else {
            return Ok(Vec::new());
        };
        // Saturating rather than failing: a delta past the address space is
        // still read one chunk at a time, like any other delta.
        let pending = usize::try_from(pending).unwrap_or(usize::MAX);
        // The program decides how much it writes between two polls; the reader
        // decides how much it allocates to collect it.
        let wanted = pending.min(READ_CHUNK_BYTES);

        // Read at an explicit offset. The redirected descriptors share the
        // sink's write position, so seeking here would move where the program's
        // next write lands.
        let mut buffer = vec![0_u8; wanted];
        let mut filled = 0;
        while filled < wanted {
            match self.sink.read_at(&mut buffer[filled..], self.offset) {
                Ok(0) => break,
                Ok(read) => {
                    filled += read;
                    self.offset += read as u64;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        buffer.truncate(filled);
        Ok(buffer)
    }

    /// Put the descriptors back and return everything not yet read.
    ///
    /// The descriptors are restored *before* the final read, so a write racing
    /// the restore either reaches the sink and is returned here or reaches the
    /// terminal — never both, and never neither.
    ///
    /// Unlike [`read_new`](Self::read_new) this is not chunked: it is the last
    /// chance to see the output, so the whole remainder comes back in one
    /// vector. Poll during the run to keep that remainder small.
    ///
    /// # Errors
    ///
    /// Returns the underlying error if a descriptor cannot be restored or the
    /// sink cannot be read. Drop retries any descriptor that was not restored.
    pub fn restore(mut self) -> io::Result<Vec<u8>> {
        self.restore_descriptors()?;
        // The descriptors are already back, so nothing can be appended to the
        // sink while this drains it a chunk at a time.
        let mut remaining = Vec::new();
        loop {
            let chunk = self.read_new()?;
            if chunk.is_empty() {
                return Ok(remaining);
            }
            if remaining.is_empty() {
                remaining = chunk;
            } else {
                remaining.extend_from_slice(&chunk);
            }
        }
    }

    /// Whether the descriptors are still redirected.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !self.restored
    }

    /// Point every captured descriptor back at what it pointed at before.
    ///
    /// Restores in reverse order and is a no-op the second time, so `restore`
    /// followed by `Drop` cannot double-restore.
    fn restore_descriptors(&mut self) -> io::Result<()> {
        if self.restored {
            return Ok(());
        }
        let mut error = None;
        for index in (0..self.targets.len()).rev() {
            let (target, saved) = self.targets[index];
            // Anything still buffered was produced while the capture was in
            // force and belongs in the sink, not on the terminal.
            if let Err(flush_error) = flush_std_writer(target) {
                error.get_or_insert(flush_error);
            }
            if let Err(restore_error) = restore_fd(saved, target) {
                error.get_or_insert(restore_error);
            } else {
                close_fd(saved);
                self.targets.remove(index);
            }
        }
        self.restored = self.targets.is_empty();
        error.map_or(Ok(()), Err)
    }
}

impl Drop for OutputCapture {
    fn drop(&mut self) {
        // A capture that outlived its owner would send the terminal teardown
        // bytes into the sink, so the restore cannot be left to the caller
        // remembering to ask for it.
        if self.restore_descriptors().is_err() {
            // Drop cannot report an error. Close saved descriptors even if a
            // second restoration attempt fails, so they cannot leak to a child.
            for (_, saved) in self.targets.drain(..) {
                close_fd(saved);
            }
        }
    }
}

/// Flush the standard writer that owns this descriptor, if any.
///
/// `stdout` is line buffered and frame output contains no newlines, so bytes
/// sit in the buffer indefinitely; whichever side of the redirect flushes them
/// is the side they appear on.
fn flush_std_writer(target: RawFd) -> io::Result<()> {
    if target == libc::STDOUT_FILENO {
        io::stdout().flush()
    } else if target == libc::STDERR_FILENO {
        io::stderr().flush()
    } else {
        Ok(())
    }
}

/// Retry only interrupted restores; repeated interruption is a real failure.
fn restore_fd(saved: RawFd, target: RawFd) -> io::Result<()> {
    const MAX_ATTEMPTS: usize = 3;
    for attempt in 0..MAX_ATTEMPTS {
        // SAFETY: `saved` is a descriptor we duplicated and kept open; dup2
        // replaces `target` atomically when it succeeds.
        if unsafe { libc::dup2(saved, target) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted || attempt + 1 == MAX_ATTEMPTS {
            return Err(error);
        }
    }
    Err(io::Error::from_raw_os_error(libc::EINTR))
}

fn close_fd(fd: RawFd) {
    // SAFETY: closing a descriptor this module opened and no longer refers to.
    unsafe {
        libc::close(fd);
    }
}

/// Create the sink and unlink it, leaving an unnamed file only this process
/// holds open.
fn create_sink() -> io::Result<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let directory = std::env::temp_dir();
    let mut last = None;
    for _ in 0..16 {
        let name = format!(
            "cellblit-capture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = directory.join(name);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => {
                // Unlink now: the descriptor keeps working, nothing else can
                // open the file by name, and the space is reclaimed even if the
                // process dies without unwinding.
                std::fs::remove_file(&path)?;
                return Ok(file);
            }
            // A leftover file from a previous process that reused this pid.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create a capture sink",
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for the terminal: a real descriptor whose contents the test
    /// can inspect. Redirecting a descriptor the test owns keeps the test from
    /// touching the harness's own stdout, which other tests are writing to.
    struct FakeTerminal {
        file: File,
        _directory: tempfile::TempDir,
    }

    impl FakeTerminal {
        fn new() -> io::Result<Self> {
            let directory = tempfile::tempdir()?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(directory.path().join("terminal"))?;
            Ok(Self {
                file,
                _directory: directory,
            })
        }

        fn fd(&self) -> RawFd {
            self.file.as_raw_fd()
        }

        fn contents(&self) -> io::Result<String> {
            const MAX_READ_CHUNKS: usize = 4096;
            let mut buffer = Vec::new();
            let mut offset = 0;
            let mut reached_eof = false;
            for _ in 0..=MAX_READ_CHUNKS {
                let mut chunk = [0_u8; 256];
                let read = self.file.read_at(&mut chunk, offset)?;
                if read == 0 {
                    reached_eof = true;
                    break;
                }
                buffer.extend_from_slice(&chunk[..read]);
                offset += read as u64;
            }
            if !reached_eof {
                return Err(io::Error::other(
                    "fake terminal contents exceeded read bound",
                ));
            }
            String::from_utf8(buffer)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }

    fn write_to(fd: RawFd, text: &str) -> io::Result<()> {
        const MAX_WRITE_CHUNKS: usize = 4096;
        let mut offset = 0;
        for _ in 0..=MAX_WRITE_CHUNKS {
            if offset >= text.len() {
                break;
            }
            // SAFETY: writing a sub-slice of a live buffer to an open
            // descriptor.
            let written = unsafe {
                libc::write(
                    fd,
                    text.as_bytes()[offset..].as_ptr().cast::<libc::c_void>(),
                    text.len() - offset,
                )
            };
            if written <= 0 {
                return Err(io::Error::last_os_error());
            }
            offset +=
                usize::try_from(written).map_err(|_| io::Error::other("negative write count"))?;
        }
        if offset < text.len() {
            return Err(io::Error::other("incomplete write to fake terminal"));
        }
        Ok(())
    }

    #[test]
    fn test_capture_takes_output_and_gives_the_descriptor_back() -> io::Result<()> {
        // The whole point: while the interface owns the screen, program output
        // must not reach it; afterwards, writes must reach it again. A byte on
        // the wrong side of that line is either a corrupted frame or a lost log
        // line.
        let terminal = FakeTerminal::new()?;
        write_to(terminal.fd(), "before\n")?;

        let capture = OutputCapture::redirect(&[terminal.fd()])?;
        write_to(terminal.fd(), "during\n")?;
        let captured = capture.restore()?;

        write_to(terminal.fd(), "after\n")?;

        assert_eq!(String::from_utf8_lossy(&captured), "during\n");
        assert_eq!(
            terminal.contents()?,
            "before\nafter\n",
            "captured output must not also reach the terminal"
        );
        Ok(())
    }

    #[test]
    fn test_every_captured_byte_is_returned_exactly_once() -> io::Result<()> {
        // A consumer that polls while the program runs and drains the rest at
        // teardown must see the whole log once: a byte returned twice is a
        // duplicated log line, a byte returned by neither call is a lost one.
        let terminal = FakeTerminal::new()?;
        let mut capture = OutputCapture::redirect(&[terminal.fd()])?;

        write_to(terminal.fd(), "one\n")?;
        let first = capture.read_new()?;
        write_to(terminal.fd(), "two\n")?;
        let second = capture.read_new()?;
        let third = capture.read_new()?;
        write_to(terminal.fd(), "three\n")?;
        let rest = capture.restore()?;

        assert_eq!(String::from_utf8_lossy(&first), "one\n");
        assert_eq!(String::from_utf8_lossy(&second), "two\n");
        assert_eq!(
            third,
            Vec::<u8>::new(),
            "a read with nothing new must return none"
        );
        assert_eq!(String::from_utf8_lossy(&rest), "three\n");
        assert_eq!(
            terminal.contents()?,
            "",
            "nothing written during the capture may reach the terminal"
        );
        Ok(())
    }

    #[test]
    fn test_a_large_backlog_is_read_in_bounded_chunks_and_none_of_it_is_lost() -> io::Result<()> {
        // The sink is a regular file precisely so a writer never blocks, which
        // means a program in a runaway logging loop can leave any amount of
        // output between two polls. One poll must cost the reader a fixed
        // allocation — but bounding the read is only correct if the caller can
        // still recover every byte, in order, from the calls that follow.
        let terminal = FakeTerminal::new()?;
        let mut capture = OutputCapture::redirect(&[terminal.fd()])?;

        // Two full chunks and a remainder, so the bound is exercised on a read
        // that is not the last one.
        let total = READ_CHUNK_BYTES * 2 + 100;
        let payload: String = (0..total)
            .map(|index| char::from(b'a' + (index % 26) as u8))
            .collect();
        write_to(terminal.fd(), &payload)?;

        let first = capture.read_new()?;
        assert_eq!(
            first.len(),
            READ_CHUNK_BYTES,
            "a poll must return one chunk, not the whole backlog"
        );
        assert_eq!(
            first.as_slice(),
            &payload.as_bytes()[..READ_CHUNK_BYTES],
            "the first chunk must match the start of the backlog"
        );

        // `restore` is the last chance to see the output, so it drains the
        // rest — more than one chunk of it — rather than returning one more.
        let rest = capture.restore()?;
        assert_eq!(rest.len(), total - READ_CHUNK_BYTES);

        let mut recovered = first;
        recovered.extend_from_slice(&rest);
        assert_eq!(
            recovered,
            payload.as_bytes(),
            "the chunks must reassemble into exactly what was written"
        );
        assert_eq!(
            terminal.contents()?,
            "",
            "nothing written during the capture may reach the terminal"
        );
        Ok(())
    }

    #[test]
    fn test_capture_preserves_arrival_order_across_streams() -> io::Result<()> {
        // Both streams share one sink so the replayed log reads in the order it
        // was written; separate sinks could only be replayed one whole stream
        // after the other.
        let out = FakeTerminal::new()?;
        let err = FakeTerminal::new()?;
        let capture = OutputCapture::redirect(&[out.fd(), err.fd()])?;

        write_to(out.fd(), "out 1\n")?;
        write_to(err.fd(), "err 1\n")?;
        write_to(out.fd(), "out 2\n")?;

        let captured = capture.restore()?;
        assert_eq!(
            String::from_utf8_lossy(&captured),
            "out 1\nerr 1\nout 2\n",
            "interleaved output must keep its arrival order"
        );
        assert_eq!(out.contents()?, "", "stdout terminal must stay empty");
        assert_eq!(err.contents()?, "", "stderr terminal must stay empty");
        Ok(())
    }

    #[test]
    fn test_drop_restores_the_descriptor() -> io::Result<()> {
        // Terminal cleanup writes the mode-disabling bytes to stdout. If a
        // forgotten capture were still in force they would land in the sink and
        // the terminal would be left with mouse tracking on.
        let terminal = FakeTerminal::new()?;
        {
            let capture = OutputCapture::redirect(&[terminal.fd()])?;
            write_to(terminal.fd(), "swallowed\n")?;
            assert!(capture.is_active());
        }
        write_to(terminal.fd(), "cleanup\n")?;
        assert_eq!(terminal.contents()?, "cleanup\n");
        Ok(())
    }

    #[test]
    fn test_restore_is_not_repeated_by_drop() -> io::Result<()> {
        // `restore` consumes the capture and `Drop` runs immediately after. A
        // second dup2 would point the descriptor at a closed copy, closing the
        // terminal out from under the application.
        let terminal = FakeTerminal::new()?;
        let capture = OutputCapture::redirect(&[terminal.fd()])?;
        let captured = capture.restore()?;
        assert_eq!(captured, Vec::<u8>::new());

        write_to(terminal.fd(), "still writable\n")?;
        assert_eq!(terminal.contents()?, "still writable\n");
        Ok(())
    }

    #[test]
    fn test_create_sink_uses_owner_only_permissions() -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let sink = create_sink()?;
        let mode = sink.metadata()?.mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "capture sink must not expose group/other permissions, got mode {mode:o}"
        );
        Ok(())
    }
}

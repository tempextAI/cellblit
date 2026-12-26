//! Console-aware stdout writer.
//!
//! On most platforms this is a transparent pass-through to the inner writer.
//! On Windows, when stdout is a real console, `WriteFile` decodes bytes using
//! the active output code page, so UTF-8 output depends on shared code-page
//! state. Instead of mutating that global state, this writer detects a real
//! console handle, converts each complete UTF-8 write to UTF-16, and calls
//! `WriteConsoleW` (upstream anomalyco/opentui commit `a597e88`).
//!
//! Frames and control writes are complete UTF-8 units. A write that ends in
//! an incomplete UTF-8 sequence has its tail held back until the next write
//! completes it; a write containing invalid UTF-8 is dropped whole rather
//! than partially emitting an ANSI sequence to the console.
//!
//! This module uses unsafe code for the two Win32 console calls
//! (`GetConsoleMode`, `WriteConsoleW`) on Windows builds.

#![allow(unsafe_code)]

use std::io::{self, Write};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError};

use crate::renderer::stdout_thread::StdoutControlSink;

/// Chunk size of the UTF-16 conversion buffer, in code units.
const UTF16_BUFFER_SIZE: usize = 4096;

/// Longest UTF-8 sequence, in bytes.
const MAX_UTF8_SEQUENCE: usize = 4;

/// Result of one bounded UTF-8 to UTF-16 conversion step.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
struct Utf16Chunk {
    /// Bytes of input consumed.
    input_len: usize,
    /// UTF-16 code units produced.
    output_len: usize,
}

/// Convert as much of `input` as fits into `output`, never splitting a
/// surrogate pair across the buffer boundary.
///
/// # Errors
///
/// Returns `Err(())` when `input` starts with an invalid or incomplete
/// UTF-8 sequence.
#[cfg(any(windows, test))]
fn utf8_to_utf16_chunk(output: &mut [u16], input: &[u8]) -> Result<Utf16Chunk, ()> {
    debug_assert!(output.len() >= 2);

    let mut input_index = 0;
    let mut output_index = 0;
    while input_index < input.len() {
        let first_byte = input[input_index];
        if first_byte < 0x80 {
            if output_index == output.len() {
                break;
            }
            output[output_index] = u16::from(first_byte);
            input_index += 1;
            output_index += 1;
            continue;
        }

        let sequence_len = utf8_sequence_len(first_byte).ok_or(())?;
        if input.len() - input_index < sequence_len {
            return Err(());
        }
        let sequence = &input[input_index..input_index + sequence_len];
        let decoded = std::str::from_utf8(sequence).map_err(|_| ())?;
        let codepoint = decoded.chars().next().ok_or(())?;
        let output_len = codepoint.len_utf16();
        if output.len() - output_index < output_len {
            break;
        }

        codepoint.encode_utf16(&mut output[output_index..output_index + output_len]);
        input_index += sequence_len;
        output_index += output_len;
    }

    Ok(Utf16Chunk {
        input_len: input_index,
        output_len: output_index,
    })
}

/// Byte length of the UTF-8 sequence introduced by `first_byte`, or `None`
/// for bytes that cannot start a sequence.
fn utf8_sequence_len(first_byte: u8) -> Option<usize> {
    match first_byte {
        0x00..=0x7F => Some(1),
        0xC2..=0xDF => Some(2),
        0xE0..=0xEF => Some(3),
        0xF0..=0xF4 => Some(4),
        _ => None,
    }
}

/// Split `input` into its longest complete-UTF-8-sequence prefix and an
/// incomplete trailing sequence of at most three bytes. The split is purely
/// structural: the prefix may still contain invalid UTF-8, which the caller
/// validates as a unit.
#[cfg(any(windows, test))]
fn split_incomplete_tail(input: &[u8]) -> (&[u8], &[u8]) {
    let scan_start = input.len().saturating_sub(MAX_UTF8_SEQUENCE - 1);
    for index in (scan_start..input.len()).rev() {
        let byte = input[index];
        if let Some(len) = utf8_sequence_len(byte) {
            if len > input.len() - index {
                return input.split_at(index);
            }
            return (input, &[]);
        }
        if !(0x80..0xC0).contains(&byte) {
            // Not a continuation byte: the tail cannot be a truncated
            // sequence, so leave validation to the caller.
            return (input, &[]);
        }
    }
    (input, &[])
}

/// Feed one write through the pending-tail carry and emit complete UTF-8
/// data as bounded UTF-16 chunks. Invalid data drops the current write (and
/// any pending tail) without emitting.
#[cfg(any(windows, test))]
fn push_console_write(
    pending: &mut Vec<u8>,
    utf16: &mut [u16],
    buf: &[u8],
    mut emit: impl FnMut(&[u16]) -> bool,
) {
    let assembled;
    let input: &[u8] = if pending.is_empty() {
        buf
    } else {
        assembled = {
            let mut bytes = std::mem::take(pending);
            bytes.extend_from_slice(buf);
            bytes
        };
        &assembled[..]
    };

    let (complete, tail) = split_incomplete_tail(input);
    if std::str::from_utf8(complete).is_err() {
        return;
    }
    let tail = tail.to_vec();

    let mut remaining = complete;
    while !remaining.is_empty() {
        let Ok(chunk) = utf8_to_utf16_chunk(utf16, remaining) else {
            return;
        };
        debug_assert!(chunk.input_len > 0);
        if !emit(&utf16[..chunk.output_len]) {
            return;
        }
        remaining = &remaining[chunk.input_len..];
    }
    *pending = tail;
}

enum ConsoleOutput<W: Write> {
    Inner(W),
    // Mutex + AssertUnwindSafe keeps `ConsoleWriter<W>` (and `Renderer`)
    // `Sync + UnwindSafe + RefUnwindSafe` without requiring `Sync` on caller
    // writers, and `&mut self` accesses the inner writer via `get_mut()` with
    // zero locking overhead.
    Custom(AssertUnwindSafe<Mutex<Box<dyn Write + Send>>>),
    // Control-sequence sink installed while the background stdout writer thread
    // owns the real writer (GH #46).
    Threaded(AssertUnwindSafe<Arc<StdoutControlSink>>),
}

/// Writer that forwards bytes unchanged except to a real Windows console,
/// which receives UTF-16 through `WriteConsoleW`.
pub struct ConsoleWriter<W: Write> {
    output: ConsoleOutput<W>,
    #[cfg(windows)]
    console: Option<ConsoleState>,
}

#[cfg(windows)]
struct ConsoleState {
    handle: std::os::windows::io::RawHandle,
    pending: Vec<u8>,
    utf16: Box<[u16; UTF16_BUFFER_SIZE]>,
}

// SAFETY: The console handle is stdout's, which is as sendable as `Stdout` itself.
#[cfg(windows)]
unsafe impl Send for ConsoleState {}

impl ConsoleWriter<io::Stdout> {
    /// Wrap stdout, detecting whether it is a real Windows console.
    #[must_use]
    pub fn stdout() -> Self {
        let inner = io::stdout();
        #[cfg(windows)]
        let console = {
            use std::os::windows::io::AsRawHandle;
            let handle = inner.as_raw_handle();
            is_windows_console(handle).then(|| ConsoleState {
                handle,
                pending: Vec::new(),
                utf16: Box::new([0; UTF16_BUFFER_SIZE]),
            })
        };
        Self {
            output: ConsoleOutput::Inner(inner),
            #[cfg(windows)]
            console,
        }
    }

    /// Route terminal output to a caller-supplied writer without touching
    /// stdout or Windows console APIs.
    #[must_use]
    pub(crate) fn from_boxed_writer(writer: Box<dyn Write + Send>) -> Self {
        Self {
            output: ConsoleOutput::Custom(AssertUnwindSafe(Mutex::new(writer))),
            #[cfg(windows)]
            console: None,
        }
    }

    /// Move the underlying output (and Windows console state) into a returned
    /// `ConsoleWriter<Stdout>` for ownership by the background stdout thread,
    /// installing `sink` in its place so terminal control writes serialize
    /// through the worker thread.
    pub(crate) fn detach_for_stdout_thread(&mut self, sink: Arc<StdoutControlSink>) -> Self {
        let output = std::mem::replace(
            &mut self.output,
            ConsoleOutput::Threaded(AssertUnwindSafe(sink)),
        );
        #[cfg(windows)]
        let console = self.console.take();
        Self {
            output,
            #[cfg(windows)]
            console,
        }
    }

    /// Reinstall a `ConsoleWriter<Stdout>` reclaimed from the background stdout
    /// thread back into this writer.
    pub(crate) fn restore_from_stdout_thread(&mut self, original: Self) {
        self.output = original.output;
        #[cfg(windows)]
        {
            self.console = original.console;
        }
    }
}

impl<W: Write> ConsoleWriter<W> {
    /// Wrap an arbitrary writer; bytes pass through unchanged.
    pub fn new(inner: W) -> Self {
        Self {
            output: ConsoleOutput::Inner(inner),
            #[cfg(windows)]
            console: None,
        }
    }
}

impl<W: Write> Write for ConsoleWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        #[cfg(windows)]
        if let Some(console) = &mut self.console {
            // Mirror upstream: console write failures drop the rest of the
            // frame instead of erroring out of the render path.
            push_console_write(&mut console.pending, &mut console.utf16[..], buf, |chunk| {
                write_console_utf16(console.handle, chunk)
            });
            return Ok(buf.len());
        }
        match &mut self.output {
            ConsoleOutput::Inner(inner) => inner.write(buf),
            ConsoleOutput::Custom(writer) => writer
                .0
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .write(buf),
            ConsoleOutput::Threaded(sink) => sink.0.write_control(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        if self.console.is_some() {
            // `WriteConsoleW` is unbuffered; an incomplete UTF-8 tail stays
            // pending until the write that completes it.
            return Ok(());
        }
        match &mut self.output {
            ConsoleOutput::Inner(inner) => inner.flush(),
            ConsoleOutput::Custom(writer) => writer
                .0
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner)
                .flush(),
            ConsoleOutput::Threaded(sink) => sink.0.flush_control(),
        }
    }
}

/// Check whether `handle` is a real console (as opposed to a pipe or file).
#[cfg(windows)]
fn is_windows_console(handle: std::os::windows::io::RawHandle) -> bool {
    let mut mode = 0u32;
    // SAFETY: `GetConsoleMode` only writes through the provided pointer.
    unsafe { win::GetConsoleMode(handle, &raw mut mode) != 0 }
}

/// Write UTF-16 code units to the console, retrying partial writes.
/// Returns `false` when the console rejects the write.
#[cfg(windows)]
fn write_console_utf16(handle: std::os::windows::io::RawHandle, data: &[u16]) -> bool {
    let mut remaining = data;
    while !remaining.is_empty() {
        let mut written = 0u32;
        // SAFETY: the pointer/length pair describes a live slice and
        // `written` outlives the call.
        let ok = unsafe {
            win::WriteConsoleW(
                handle,
                remaining.as_ptr(),
                u32::try_from(remaining.len()).unwrap_or(u32::MAX),
                &raw mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return false;
        }
        remaining = &remaining[written as usize..];
    }
    true
}

#[cfg(windows)]
mod win {
    use std::os::windows::io::RawHandle;

    // SAFETY: Standard Win32 kernel32 console APIs using the Windows system ABI;
    // callers pass valid console handles and live UTF-16 slice pointers.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetConsoleMode(handle: RawHandle, mode: *mut u32) -> i32;
        pub fn WriteConsoleW(
            handle: RawHandle,
            buffer: *const u16,
            chars_to_write: u32,
            chars_written: *mut u32,
            reserved: *mut core::ffi::c_void,
        ) -> i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(output_len: usize, input: &[u8]) -> Result<(Vec<u16>, Utf16Chunk), &'static str> {
        let mut output = vec![0u16; output_len];
        let chunk = utf8_to_utf16_chunk(&mut output, input).map_err(|()| "valid input")?;
        output.truncate(chunk.output_len);
        Ok((output, chunk))
    }

    #[test]
    fn utf8_converts_to_utf16() -> Result<(), &'static str> {
        let input = "Aé東😀".as_bytes();
        let expected = [0x0041u16, 0x00E9, 0x6771, 0xD83D, 0xDE00];
        let (output, chunk) = convert(expected.len(), input)?;
        assert_eq!(chunk.input_len, input.len());
        assert_eq!(chunk.output_len, expected.len());
        assert_eq!(output, expected);
        Ok(())
    }

    #[test]
    fn chunking_does_not_split_surrogate_pairs() -> Result<(), &'static str> {
        let input = "A😀B".as_bytes();

        let (output, first) = convert(2, input)?;
        assert_eq!(first.input_len, 1);
        assert_eq!(output, [u16::from(b'A')]);

        let (output, second) = convert(2, &input[first.input_len..])?;
        assert_eq!(second.input_len, 4);
        assert_eq!(output, [0xD83D, 0xDE00]);

        let offset = first.input_len + second.input_len;
        let (output, third) = convert(2, &input[offset..])?;
        assert_eq!(third.input_len, 1);
        assert_eq!(output, [u16::from(b'B')]);
        Ok(())
    }

    #[test]
    fn conversion_is_bounded_by_the_utf16_buffer() -> Result<(), &'static str> {
        let input = vec![b'x'; UTF16_BUFFER_SIZE + 1];

        let (_, first) = convert(UTF16_BUFFER_SIZE, &input)?;
        assert_eq!(first.input_len, UTF16_BUFFER_SIZE);
        assert_eq!(first.output_len, UTF16_BUFFER_SIZE);

        let (output, second) = convert(UTF16_BUFFER_SIZE, &input[first.input_len..])?;
        assert_eq!(second.input_len, 1);
        assert_eq!(output, [u16::from(b'x')]);
        Ok(())
    }

    #[test]
    fn conversion_rejects_invalid_and_incomplete_input() {
        let mut output = [0u16; 8];
        assert!(utf8_to_utf16_chunk(&mut output, b"\xFF").is_err());
        assert!(utf8_to_utf16_chunk(&mut output, b"\xF0\x9F").is_err());
    }

    #[test]
    fn pass_through_preserves_bytes_for_non_console_output() -> io::Result<()> {
        let expected = "\x1b[31mAé東😀\x1b[0m".as_bytes();
        let split = expected.len() / 2;

        let mut writer = ConsoleWriter::new(Vec::new());
        writer.write_all(&expected[..split])?;
        writer.write_all(&expected[split..])?;
        writer.flush()?;

        let ConsoleOutput::Inner(inner) = writer.output else {
            return Err(io::Error::other("expected inner Vec writer"));
        };
        assert_eq!(inner.len(), expected.len());
        assert_eq!(inner, expected);
        let text = std::str::from_utf8(&inner).map_err(io::Error::other)?;
        assert_eq!(text, "\x1b[31mAé東😀\x1b[0m");
        Ok(())
    }

    fn push_and_collect(pending: &mut Vec<u8>, buf: &[u8]) -> Vec<u16> {
        let mut utf16 = [0u16; UTF16_BUFFER_SIZE];
        let mut emitted = Vec::new();
        push_console_write(pending, &mut utf16, buf, |chunk| {
            emitted.extend_from_slice(chunk);
            true
        });
        emitted
    }

    #[test]
    fn console_carry_holds_back_incomplete_tail_across_writes() -> Result<(), &'static str> {
        let expected = "\x1b[31mAé東😀\x1b[0m";
        let bytes = expected.as_bytes();
        // Split inside the 😀 sequence so the tail must be carried.
        let split = expected.find('😀').ok_or("missing emoji in fixture")? + 2;

        let mut pending = Vec::new();
        let mut emitted = push_and_collect(&mut pending, &bytes[..split]);
        assert_eq!(pending, [0xF0, 0x9F]);
        assert_eq!(pending, &bytes[split - 2..split]);
        assert_eq!(
            emitted,
            [
                0x001Bu16, 0x005B, 0x0033, 0x0031, 0x006D, 0x0041, 0x00E9, 0x6771
            ]
        );
        emitted.extend(push_and_collect(&mut pending, &bytes[split..]));

        assert_eq!(pending, Vec::<u8>::new());
        assert_eq!(emitted, expected.encode_utf16().collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn console_write_with_invalid_utf8_is_dropped_whole() {
        let mut pending = Vec::new();
        let emitted = push_and_collect(&mut pending, b"ok\xFFdropped");
        assert!(emitted.is_empty(), "expected empty, got {emitted:?}");
        assert!(pending.is_empty(), "expected empty, got {pending:?}");
    }

    #[test]
    fn split_incomplete_tail_is_structural() {
        assert_eq!(split_incomplete_tail(b"abc"), (&b"abc"[..], &[][..]));
        let emoji = "😀".as_bytes();
        assert_eq!(
            split_incomplete_tail(&emoji[..3]),
            (&[][..], &emoji[..3]),
            "truncated sequence is held back"
        );
        assert_eq!(split_incomplete_tail(emoji), (emoji, &[][..]));
        // A bare continuation byte is not a truncated sequence start; the
        // validity check rejects it instead.
        assert_eq!(
            split_incomplete_tail(b"\x80\x80"),
            (&b"\x80\x80"[..], &[][..])
        );
    }
}

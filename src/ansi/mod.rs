//! ANSI escape sequence generation and buffering.
//!
//! This is the low-level output layer used by the renderer to translate cells
//! into terminal control sequences. Most applications never touch this module
//! directly; instead, they draw into buffers and let the renderer emit ANSI.

pub mod notify;
pub mod output;
pub mod resume;
pub mod sequences;
pub mod sgr;
pub mod status;

pub use notify::{
    NOTIFY_OSC9_PREFIX, NOTIFY_OSC99_PREFIX, NOTIFY_OSC777_PREFIX, NOTIFY_SUFFIX, NotifySupport,
    notify_osc9, notify_osc9_if_supported, notify_osc99, notify_osc777, notify_osc777_if_supported,
    notify_osc777_optional, notify_support, sanitize_notify_text, write_notify_osc9,
    write_notify_osc99, write_notify_osc777,
};
pub use output::AnsiWriter;
pub use resume::{
    PROGRAM_RESUME_MAX_ARGV, PROGRAM_RESUME_MAX_BYTES, PROGRAM_RESUME_PREFIX,
    PROGRAM_RESUME_REVISION, PROGRAM_RESUME_SUFFIX, ProgramResume, ProgramResumeError,
    program_resume_clear, program_resume_report, validate_program_resume,
};
pub use sequences::*;
pub use sgr::{parse_sgr_spans, strip_ansi_sequences};
pub use status::{
    BlockedKind, PROGRAM_STATUS_QUERY, ProgramState, ProgressOsc94, StatusError, StatusId,
    StatusReport, program_status_clear, program_status_report, progress_osc94,
};

use crate::color::Rgba;
use crate::style::TextAttributes;
use crate::terminal::ColorSupport;
use std::io::{self, Write};

/// Color output mode for ANSI sequences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorMode {
    /// True color (24-bit RGB).
    #[default]
    TrueColor,
    /// 256-color palette.
    Color256,
    /// 16-color (basic ANSI).
    Color16,
    /// No color output.
    NoColor,
}

impl From<ColorSupport> for ColorMode {
    fn from(support: ColorSupport) -> Self {
        match support {
            ColorSupport::TrueColor => ColorMode::TrueColor,
            ColorSupport::Extended => ColorMode::Color256,
            ColorSupport::Basic => ColorMode::Color16,
            ColorSupport::None => ColorMode::NoColor,
        }
    }
}

/// Generate SGR (Select Graphic Rendition) sequence for foreground color.
#[must_use]
pub fn fg_color(color: Rgba) -> String {
    fg_color_with_mode(color, ColorMode::TrueColor)
}

/// Generate SGR sequence for background color.
#[must_use]
pub fn bg_color(color: Rgba) -> String {
    bg_color_with_mode(color, ColorMode::TrueColor)
}

/// Run one encoder into a fresh buffer and return its text.
///
/// The encoders write ASCII, plus the caller's URL for a hyperlink, into a
/// `Vec<u8>`, and a `Vec<u8>` writer returns no error. If an encoder ever
/// does fail, the result is the empty string: a caller that asked for an
/// escape sequence must not receive half of one.
fn encoded(encode: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> String {
    let mut buf = Vec::new();
    match encode(&mut buf) {
        Ok(()) => String::from_utf8(buf)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
        Err(error) => {
            tracing::warn!(%error, "ANSI encoder write failed; returning empty sequence");
            String::new()
        }
    }
}

/// Generate SGR sequence for foreground color with specified color mode.
#[must_use]
pub fn fg_color_with_mode(color: Rgba, mode: ColorMode) -> String {
    encoded(|buf| write_fg_color_with_mode(buf, color, mode))
}

/// Precomputed ASCII decimal bytes and lengths for every `u8` (0..=255).
const DEC_U8: [([u8; 3], u8); 256] = {
    let mut table = [([0u8; 3], 0u8); 256];
    let mut i = 0usize;
    while i < 256 {
        let n = i as u8;
        table[i] = if n >= 100 {
            ([b'0' + n / 100, b'0' + (n / 10) % 10, b'0' + n % 10], 3)
        } else if n >= 10 {
            ([b'0' + n / 10, b'0' + n % 10, 0], 2)
        } else {
            ([b'0' + n, 0, 0], 1)
        };
        i += 1;
    }
    table
};

/// Append a `u8` as ASCII decimal digits directly into `buf` without division.
#[inline]
pub(crate) fn push_u8_decimal(buf: &mut Vec<u8>, n: u8) {
    let (digits, len) = DEC_U8[n as usize];
    buf.extend_from_slice(&digits[..len as usize]);
}

/// Write a u8 as decimal digits to a writer without formatting overhead.
#[inline]
fn write_u8_decimal(w: &mut impl Write, n: u8) -> io::Result<()> {
    let (digits, len) = DEC_U8[n as usize];
    w.write_all(&digits[..len as usize])
}

/// Write a u32 as decimal digits to a writer without formatting overhead.
///
/// Stack buffer is sized for max u32 digits (10) to avoid heap allocation.
#[inline]
fn write_u32_decimal(w: &mut impl Write, n: u32) -> io::Result<()> {
    // Fast paths for common small values (most cursor positions)
    if n < 10 {
        return w.write_all(&[b'0' + n as u8]);
    }
    if n < 100 {
        return w.write_all(&[b'0' + (n / 10) as u8, b'0' + (n % 10) as u8]);
    }
    if n < 1000 {
        return w.write_all(&[
            b'0' + (n / 100) as u8,
            b'0' + ((n / 10) % 10) as u8,
            b'0' + (n % 10) as u8,
        ]);
    }

    // General case: build digits in reverse on stack
    let mut buf = [0u8; 10]; // max u32 is 4294967295 (10 digits)
    let mut i = buf.len();
    let mut val = n;
    while val > 0 {
        i -= 1;
        buf[i] = b'0' + (val % 10) as u8;
        val /= 10;
    }
    w.write_all(&buf[i..])
}

/// Write SGR sequence for foreground color to a writer.
///
/// Uses direct byte writes to avoid `write!` formatting overhead on hot paths.
pub fn write_fg_color_with_mode(
    w: &mut impl Write,
    color: Rgba,
    mode: ColorMode,
) -> io::Result<()> {
    match mode {
        ColorMode::TrueColor => {
            let (r, g, b) = color.to_rgb_u8();
            w.write_all(b"\x1b[38;2;")?;
            write_u8_decimal(w, r)?;
            w.write_all(b";")?;
            write_u8_decimal(w, g)?;
            w.write_all(b";")?;
            write_u8_decimal(w, b)?;
            w.write_all(b"m")
        }
        ColorMode::Color256 => {
            let idx = color.to_256_color();
            w.write_all(b"\x1b[38;5;")?;
            write_u8_decimal(w, idx)?;
            w.write_all(b"m")
        }
        ColorMode::Color16 => {
            let idx = color.to_16_color();
            // ANSI 16 colors: 30-37 for normal, 90-97 for bright
            let code = if idx < 8 { 30 + idx } else { 90 + idx - 8 };
            w.write_all(b"\x1b[")?;
            write_u8_decimal(w, code)?;
            w.write_all(b"m")
        }
        ColorMode::NoColor => Ok(()),
    }
}

/// Generate SGR sequence for background color with specified color mode.
#[must_use]
pub fn bg_color_with_mode(color: Rgba, mode: ColorMode) -> String {
    encoded(|buf| write_bg_color_with_mode(buf, color, mode))
}

/// Write SGR sequence for background color to a writer.
///
/// Uses direct byte writes to avoid `write!` formatting overhead on hot paths.
pub fn write_bg_color_with_mode(
    w: &mut impl Write,
    color: Rgba,
    mode: ColorMode,
) -> io::Result<()> {
    match mode {
        ColorMode::TrueColor => {
            let (r, g, b) = color.to_rgb_u8();
            w.write_all(b"\x1b[48;2;")?;
            write_u8_decimal(w, r)?;
            w.write_all(b";")?;
            write_u8_decimal(w, g)?;
            w.write_all(b";")?;
            write_u8_decimal(w, b)?;
            w.write_all(b"m")
        }
        ColorMode::Color256 => {
            let idx = color.to_256_color();
            w.write_all(b"\x1b[48;5;")?;
            write_u8_decimal(w, idx)?;
            w.write_all(b"m")
        }
        ColorMode::Color16 => {
            let idx = color.to_16_color();
            // ANSI 16 colors: 40-47 for normal, 100-107 for bright
            let code = if idx < 8 { 40 + idx } else { 100 + idx - 8 };
            w.write_all(b"\x1b[")?;
            write_u8_decimal(w, code)?;
            w.write_all(b"m")
        }
        ColorMode::NoColor => Ok(()),
    }
}

/// Generate SGR sequence for text attributes.
#[must_use]
pub fn attributes(attrs: TextAttributes) -> String {
    encoded(|buf| write_attributes(buf, attrs))
}

/// Write SGR sequence for text attributes to a writer.
///
/// Uses a stack-allocated array to avoid heap allocation on every call.
pub fn write_attributes(w: &mut impl Write, attrs: TextAttributes) -> io::Result<()> {
    // Stack-allocated array - max 8 attribute codes possible
    let mut codes: [&str; 8] = [""; 8];
    let mut count = 0;

    if attrs.contains(TextAttributes::BOLD) {
        codes[count] = "1";
        count += 1;
    }
    if attrs.contains(TextAttributes::DIM) {
        codes[count] = "2";
        count += 1;
    }
    if attrs.contains(TextAttributes::ITALIC) {
        codes[count] = "3";
        count += 1;
    }
    if attrs.contains(TextAttributes::UNDERLINE) {
        codes[count] = "4";
        count += 1;
    }
    if attrs.contains(TextAttributes::BLINK) {
        codes[count] = "5";
        count += 1;
    }
    if attrs.contains(TextAttributes::INVERSE) {
        codes[count] = "7";
        count += 1;
    }
    if attrs.contains(TextAttributes::HIDDEN) {
        codes[count] = "8";
        count += 1;
    }
    if attrs.contains(TextAttributes::STRIKETHROUGH) {
        codes[count] = "9";
        count += 1;
    }

    if count == 0 {
        Ok(())
    } else {
        // Write CSI sequence manually to avoid format! overhead
        w.write_all(b"\x1b[")?;
        for (i, code) in codes[..count].iter().enumerate() {
            if i > 0 {
                w.write_all(b";")?;
            }
            w.write_all(code.as_bytes())?;
        }
        w.write_all(b"m")
    }
}

/// Generate cursor position sequence (1-indexed).
#[must_use]
pub fn cursor_position(row: u32, col: u32) -> String {
    encoded(|buf| write_cursor_position(buf, row, col))
}

/// Write cursor position sequence to a writer.
///
/// Uses direct byte writes to avoid `write!` formatting overhead on hot paths.
pub fn write_cursor_position(w: &mut impl Write, row: u32, col: u32) -> io::Result<()> {
    w.write_all(b"\x1b[")?;
    write_u32_decimal(w, row + 1)?;
    w.write_all(b";")?;
    write_u32_decimal(w, col + 1)?;
    w.write_all(b"H")
}

/// Generate relative cursor movement.
#[must_use]
pub fn cursor_move(dx: i32, dy: i32) -> String {
    encoded(|buf| write_cursor_move(buf, dx, dy))
}

/// Write relative cursor movement to a writer.
///
/// Uses direct byte writes to avoid `write!` formatting overhead on hot paths.
pub fn write_cursor_move(w: &mut impl Write, dx: i32, dy: i32) -> io::Result<()> {
    if dy < 0 {
        w.write_all(b"\x1b[")?;
        write_u32_decimal(w, dy.unsigned_abs())?;
        w.write_all(b"A")?;
    } else if dy > 0 {
        w.write_all(b"\x1b[")?;
        write_u32_decimal(w, dy as u32)?;
        w.write_all(b"B")?;
    }

    if dx > 0 {
        w.write_all(b"\x1b[")?;
        write_u32_decimal(w, dx as u32)?;
        w.write_all(b"C")?;
    } else if dx < 0 {
        w.write_all(b"\x1b[")?;
        write_u32_decimal(w, dx.unsigned_abs())?;
        w.write_all(b"D")?;
    }
    Ok(())
}

/// Write CHA (cursor horizontal absolute): `ESC [ <col> G`, 0-indexed input.
pub fn write_cursor_column(w: &mut impl Write, col: u32) -> io::Result<()> {
    w.write_all(b"\x1b[")?;
    write_u32_decimal(w, col + 1)?;
    w.write_all(b"G")
}

/// Write VPA (vertical position absolute): `ESC [ <row> d`, 0-indexed input.
pub fn write_cursor_row(w: &mut impl Write, row: u32) -> io::Result<()> {
    w.write_all(b"\x1b[")?;
    write_u32_decimal(w, row + 1)?;
    w.write_all(b"d")
}

/// Write DECSTBM (set scrolling region) sequence: `ESC [ <top> ; <bottom> r`.
///
/// The provided `top`/`bottom` rows are 0-indexed; the emitted ANSI sequence is
/// 1-indexed as required by the terminal protocol.
pub fn write_set_scroll_region(w: &mut impl Write, top: u32, bottom: u32) -> io::Result<()> {
    w.write_all(b"\x1b[")?;
    write_u32_decimal(w, top + 1)?;
    w.write_all(b";")?;
    write_u32_decimal(w, bottom + 1)?;
    w.write_all(b"r")
}

/// Write DECSTBM reset sequence (full-screen scroll region): `ESC [ r`.
pub fn write_reset_scroll_region(w: &mut impl Write) -> io::Result<()> {
    w.write_all(b"\x1b[r")
}

/// Write SU (Scroll Up) sequence: `ESC [ <n> S`.
pub fn write_scroll_up(w: &mut impl Write, lines: u32) -> io::Result<()> {
    if lines == 0 {
        return Ok(());
    }

    w.write_all(b"\x1b[")?;
    write_u32_decimal(w, lines)?;
    w.write_all(b"S")
}

/// Write SD (Scroll Down) sequence: `ESC [ <n> T`.
pub fn write_scroll_down(w: &mut impl Write, lines: u32) -> io::Result<()> {
    if lines == 0 {
        return Ok(());
    }

    w.write_all(b"\x1b[")?;
    write_u32_decimal(w, lines)?;
    w.write_all(b"T")
}

/// Escape a URL for safe inclusion in OSC 8 hyperlink sequences.
///
/// Control characters are percent-encoded to prevent escape sequence injection:
/// - C0 controls (U+0000-U+001F): Contains ESC (0x1B) and BEL (0x07)
/// - DEL (U+007F)
/// - C1 controls (U+0080-U+009F): Contains CSI (U+009B), ST (U+009C), OSC (U+009D)
///
/// This is critical because unescaped control characters could terminate the
/// OSC sequence early and allow arbitrary terminal command injection.
#[must_use]
pub fn escape_url_for_osc8(url: &str) -> String {
    let mut escaped = String::with_capacity(url.len());

    for ch in url.chars() {
        if ch.is_control() {
            // Percent-encode all control characters (C0, DEL, and C1)
            // This handles both single-byte ASCII controls and multi-byte C1 controls
            for byte in ch.to_string().bytes() {
                escaped.push('%');
                // Use uppercase hex for RFC 3986 compatibility
                let high = (byte >> 4) & 0x0F;
                let low = byte & 0x0F;
                escaped.push(if high < 10 {
                    char::from(b'0' + high)
                } else {
                    char::from(b'A' + high - 10)
                });
                escaped.push(if low < 10 {
                    char::from(b'0' + low)
                } else {
                    char::from(b'A' + low - 10)
                });
            }
        } else {
            escaped.push(ch);
        }
    }

    escaped
}

/// Generate OSC 8 hyperlink start sequence.
#[must_use]
pub fn hyperlink_start(id: u32, url: &str) -> String {
    encoded(|buf| write_hyperlink_start(buf, id, url))
}

/// Write OSC 8 hyperlink start sequence to a writer.
///
/// The URL is automatically escaped to prevent control character injection.
pub fn write_hyperlink_start(w: &mut impl Write, id: u32, url: &str) -> io::Result<()> {
    let escaped_url = escape_url_for_osc8(url);
    write!(w, "\x1b]8;id={id};{escaped_url}\x1b\\")
}

/// OSC 8 hyperlink end sequence.
pub const HYPERLINK_END: &str = "\x1b]8;;\x1b\\";

#[cfg(test)]
mod tests;

//! OSC 52 terminal clipboard output.

use std::io::{self, Write};

const SCREEN_CHUNK_SIZE: usize = 252;

/// OSC 52 target selector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardTarget {
    /// Selector `c`: the standard system clipboard. This is the default.
    #[default]
    Clipboard,
    /// Selector `p`: the primary selection, on terminals that support one.
    Primary,
    /// Selector `s`: the select selection, on terminals that support one.
    Select,
    /// Selector `q`: the secondary selection, on terminals that support one.
    Secondary,
}

impl ClipboardTarget {
    const fn byte(self) -> u8 {
        match self {
            Self::Clipboard => b'c',
            Self::Primary => b'p',
            Self::Select => b's',
            Self::Secondary => b'q',
        }
    }
}

/// Result of the XTGETTCAP `Ms` query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Osc52Support {
    /// No positive `Ms` reply has arrived, so clipboard writes still send
    /// the sequence. This is the default.
    #[default]
    Unknown,
    /// The terminal answered `Ms` positively, which also sets
    /// [`Capabilities::osc52`](super::Capabilities::osc52).
    Supported,
    /// OSC 52 is not available, so a clipboard write returns an
    /// [`io::Error`] of kind [`io::ErrorKind::Unsupported`] and writes
    /// nothing. No reply sets this value in this version.
    Unsupported,
}

pub(super) fn write_osc52(
    writer: &mut impl Write,
    target: ClipboardTarget,
    text: &[u8],
    tmux: bool,
    screen: bool,
    support: Osc52Support,
) -> io::Result<()> {
    if support == Osc52Support::Unsupported {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "terminal reports that OSC 52 is unsupported",
        ));
    }

    // Terminate OSC 52 with BEL unconditionally (upstream PR #2263).
    // Konsole <22.04, Yakuake, and Deepin Terminal 6.5 use a fixed 256-byte
    // VT token buffer that silently drops ST (`ESC \`) on payloads >184 bytes,
    // while BEL (`\x07`) works reliably across direct, tmux, and screen paths.
    const TERMINATOR: &[u8] = b"\x07";
    let encoded_len = text
        .len()
        .checked_add(2)
        .and_then(|length| length.checked_div(3))
        .and_then(|groups| groups.checked_mul(4))
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "clipboard text is too large")
        })?;
    let capacity = 7usize
        .checked_add(encoded_len)
        .and_then(|length| length.checked_add(TERMINATOR.len()))
        .filter(|length| u32::try_from(*length).is_ok())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "clipboard text is too large")
        })?;
    let mut sequence = Vec::with_capacity(capacity);
    sequence.extend_from_slice(b"\x1b]52;");
    sequence.push(target.byte());
    sequence.push(b';');
    encode_base64(text, &mut sequence);
    sequence.extend_from_slice(TERMINATOR);

    write_passthrough(writer, &sequence, tmux, screen)
}

/// Write an OSC or escape sequence through the active multiplexer passthrough,
/// if any (upstream PR #2021).
///
/// - `tmux`: single `\x1bPtmux;...\x1b\\` wrapper with every inner `ESC`
///   doubled.
/// - `screen`: GNU screen `\x1bP...\x1b\\` chunks of at most 252 payload bytes;
///   an `ESC` that would land on the last byte of a full chunk starts the next
///   chunk so no escape sequence is split across a DCS boundary.
/// - neither: writes `sequence` directly.
pub(super) fn write_passthrough(
    writer: &mut impl Write,
    sequence: &[u8],
    tmux: bool,
    screen: bool,
) -> io::Result<()> {
    if sequence.is_empty() {
        return Ok(());
    }
    if tmux {
        let escaped_count = sequence
            .iter()
            .fold(0usize, |acc, &b| acc + usize::from(b == 0x1b));
        let output_capacity = sequence
            .len()
            .checked_add(escaped_count)
            .and_then(|length| length.checked_add(b"\x1bPtmux;".len() + b"\x1b\\".len()))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "passthrough sequence too large",
                )
            })?;
        let mut output = Vec::with_capacity(output_capacity);
        output.extend_from_slice(b"\x1bPtmux;");
        for &byte in sequence {
            if byte == 0x1b {
                output.push(0x1b);
            }
            output.push(byte);
        }
        output.extend_from_slice(b"\x1b\\");
        return writer.write_all(&output);
    }

    if screen {
        let mut output = Vec::with_capacity(sequence.len().saturating_add(16));
        let mut offset = 0;
        while offset < sequence.len() {
            let mut end = (offset + SCREEN_CHUNK_SIZE).min(sequence.len());
            // Keep a trailing ESC attached to the byte after it so GNU screen
            // does not split an escape sequence across a DCS chunk boundary.
            if end < sequence.len()
                && end - offset == SCREEN_CHUNK_SIZE
                && sequence[end - 1] == 0x1b
            {
                end -= 1;
            }
            output.extend_from_slice(b"\x1bP");
            output.extend_from_slice(&sequence[offset..end]);
            output.extend_from_slice(b"\x1b\\");
            offset = end;
        }
        return writer.write_all(&output);
    }

    writer.write_all(sequence)
}

fn encode_base64(source: &[u8], output: &mut Vec<u8>) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in source.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(TABLE[usize::from(first >> 2)]);
        output.push(TABLE[usize::from((first & 0x03) << 4 | second >> 4)]);
        output.push(if chunk.len() > 1 {
            TABLE[usize::from((second & 0x0f) << 2 | third >> 6)]
        } else {
            b'='
        });
        output.push(if chunk.len() > 2 {
            TABLE[usize::from(third & 0x3f)]
        } else {
            b'='
        });
    }
}

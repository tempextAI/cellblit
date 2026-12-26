use super::{MAX_RESPONSE_LENGTH, TerminalResponse};

/// Bytes taken out of an input stream by [`ResponseScanner::feed`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScannedInput {
    /// Probe replies recognized in this chunk; never delivered to the app.
    pub responses: Vec<TerminalResponse>,
    /// Bytes that belong to the application (real user input).
    pub passthrough: Vec<u8>,
}

/// What a scan of one introducer decided.
enum Scan {
    /// A complete probe reply of this length.
    Response(usize),
    /// This many bytes belong to the application.
    Passthrough(usize),
    /// The sequence is not finished yet.
    Incomplete,
}

/// Separates terminal probe replies from application input.
///
/// Upstream evidence: anomalyco/opentui #1034 — probe replies (XTWINOPS
/// `...t`, OSC `10;rgb:...`, OSC `11;rgb:...`) reached the application's
/// stdin and, after teardown, the shell prompt, where zsh ran them as
/// commands. Every reply the terminal can send in answer to a capability
/// query must be consumed here, whether it arrives before the reader is
/// attached, late, duplicated, or interleaved with typing.
///
/// The scanner only recognizes the 7-bit introducer `ESC`. The 8-bit C1
/// forms (0x90 DCS, 0x9D OSC) are deliberately ignored because they are
/// indistinguishable from UTF-8 continuation bytes in typed text. For the
/// same reason a reply ends only at `ESC \` (or BEL for an OSC), never at the
/// 8-bit ST 0x9C, which is also a UTF-8 byte in reply text; upstream accepts
/// only these two as well.
#[derive(Clone, Debug, Default)]
pub struct ResponseScanner {
    pending: Vec<u8>,
    dropping: Option<Dropping>,
}

/// The tail of an oversized reply, dropped as it arrives.
///
/// Needed because giving up on the held bytes is not enough on its own: the
/// rest of the same reply arrives in later reads, does not begin with ESC, and
/// would be passed through as typed text — the same leak, one read later. The
/// input parser drops an oversized bracketed paste the same way (upstream
/// #1270).
#[derive(Clone, Copy, Debug)]
struct Dropping {
    /// True for an OSC, which BEL also ends; a DCS ends only at ST.
    allow_bel: bool,
    /// True when the last byte seen was ESC, so a `\` now ends the sequence.
    /// Carried across reads because ST can be split between two of them.
    saw_esc: bool,
}

impl ResponseScanner {
    /// Create an empty scanner.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// True when a partial sequence is being tracked across reads, either held
    /// in the buffer or dropped for running past `MAX_RESPONSE_LENGTH`.
    #[must_use]
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty() || self.dropping.is_some()
    }

    /// Hand back any partially held bytes.
    ///
    /// Callers do this when a read times out, so that a lone `ESC` keypress
    /// reaches the application instead of waiting forever for a terminator.
    ///
    /// A timeout also ends the drop of an oversized reply: the terminal has
    /// stopped sending, so the reply is over, and dropping any longer would
    /// eat the user's next keystrokes. Dropped bytes are never handed back —
    /// they came from the terminal, not the keyboard.
    ///
    /// An incomplete OSC, DCS, or recognized graphics APC body stays held
    /// rather than being handed back. Those bytes can only be a terminal
    /// reply — the keyboard never produces one — so releasing them would
    /// deliver reply payload as keystrokes (the upstream #1034 leak, one
    /// read later). The hold is bounded: once the held bytes pass
    /// `MAX_RESPONSE_LENGTH`, [`feed`](Self::feed) drops them through the
    /// same oversized-reply path and reports
    /// [`TerminalResponse::SequenceTooLong`]. A lone `ESC` or an incomplete
    /// CSI is still released, because either can be real typed input.
    pub fn take_pending(&mut self) -> Vec<u8> {
        self.dropping = None;
        if self.pending_is_string_body() {
            return Vec::new();
        }
        std::mem::take(&mut self.pending)
    }

    /// True when the held bytes are an unfinished OSC, DCS, or recognized
    /// graphics APC body — terminal reply bytes that must never reach the
    /// parser, even on a read timeout.
    fn pending_is_string_body(&self) -> bool {
        match self.pending.get(1) {
            Some(b']' | b'P') => true,
            Some(b'_') => is_kitty_graphics_prefix_or_header(&self.pending),
            _ => false,
        }
    }

    /// Consume probe replies from `bytes` and return the rest.
    pub fn feed(&mut self, bytes: &[u8]) -> ScannedInput {
        let mut cursor_reports_remaining = 0;
        self.feed_with_cursor_reports(bytes, &mut cursor_reports_remaining)
    }

    pub(super) fn feed_with_cursor_reports(
        &mut self,
        bytes: &[u8],
        cursor_reports_remaining: &mut u8,
    ) -> ScannedInput {
        let mut out = ScannedInput::default();
        let Some(bytes) = self.drop_oversized_tail(bytes) else {
            // Every byte in this chunk was more of a reply being dropped.
            return out;
        };
        if self.pending.is_empty() {
            // Fast path: no buffered partial sequence from a prior read.
            if !bytes.contains(&0x1b) {
                out.passthrough = bytes.to_vec();
                return out;
            }
            let index = scan_slice(bytes, cursor_reports_remaining, &mut out);
            if index < bytes.len() {
                self.pending.extend_from_slice(&bytes[index..]);
            }
        } else {
            self.pending.extend_from_slice(bytes);
            let index = scan_slice(&self.pending, cursor_reports_remaining, &mut out);
            self.pending.drain(..index);
        }
        if self.pending.len() > MAX_RESPONSE_LENGTH {
            // Whatever is still held is one unfinished sequence starting at an
            // ESC: the loop above passes every other byte straight through and
            // only stops on a sequence with no terminator yet. Past this length
            // the terminator is not coming, so the bytes cannot be held.
            let held = std::mem::take(&mut self.pending);
            match held.get(1) {
                Some(&introducer @ (b']' | b'P' | b'_')) => {
                    // OSC, DCS, and a recognized graphics APC are replies
                    // from the terminal — see `classify`. So an
                    // oversized one is a reply we know is not user input, and
                    // giving it back would deliver it to the application as
                    // keystrokes (`ESC ]` decodes as Alt+`]`, the body as
                    // characters) and, after teardown, to the shell as a
                    // command. Drop it, and report the drop rather than hide
                    // it. Seeding `saw_esc` from the last held byte keeps an
                    // ST that straddles this point recognizable.
                    self.dropping = Some(Dropping {
                        allow_bel: introducer == b']',
                        saw_esc: held.last() == Some(&0x1b),
                    });
                    out.responses.push(TerminalResponse::SequenceTooLong);
                }
                // A CSI or a bare ESC can be something the user typed, and no
                // probe reply comes anywhere near this long, so those still go
                // back to the application rather than being swallowed.
                _ => out.passthrough.extend_from_slice(&held),
            }
        }
        out
    }

    /// Drop the rest of an oversized reply.
    ///
    /// Returns the bytes after its terminator, or `None` while the reply is
    /// still running.
    fn drop_oversized_tail<'a>(&mut self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        let Some(mut state) = self.dropping else {
            return Some(bytes);
        };
        let mut end = None;
        for (index, &byte) in bytes.iter().enumerate() {
            let after_esc = std::mem::replace(&mut state.saw_esc, byte == 0x1b);
            // Not 0x9C: it is also a UTF-8 byte in reply text (see the type docs).
            if (after_esc && byte == b'\\') || (state.allow_bel && byte == 0x07) {
                end = Some(index + 1);
                break;
            }
        }
        if let Some(end) = end {
            self.dropping = None;
            Some(&bytes[end..])
        } else {
            self.dropping = Some(state);
            None
        }
    }
}

/// Scan `slice` from byte 0 until completion or an incomplete ESC sequence,
/// returning the number of consumed bytes.
fn scan_slice(slice: &[u8], cursor_reports_remaining: &mut u8, out: &mut ScannedInput) -> usize {
    let mut index = 0;
    while index < slice.len() {
        let rest = &slice[index..];
        if rest[0] != 0x1b {
            let run = rest.iter().position(|&b| b == 0x1b).unwrap_or(rest.len());
            out.passthrough.extend_from_slice(&rest[..run]);
            index += run;
            continue;
        }
        match classify(rest, *cursor_reports_remaining > 0) {
            Scan::Response(len) => {
                if let Some(response) = TerminalResponse::parse(&rest[..len]) {
                    if matches!(response, TerminalResponse::CursorPosition { .. }) {
                        *cursor_reports_remaining = cursor_reports_remaining.saturating_sub(1);
                    }
                    out.responses.push(response);
                }
                index += len;
            }
            Scan::Passthrough(len) => {
                out.passthrough.extend_from_slice(&rest[..len]);
                index += len;
            }
            Scan::Incomplete => break,
        }
    }
    index
}

/// Decide what the sequence starting at `rest[0] == ESC` is.
fn classify(rest: &[u8], cursor_report_expected: bool) -> Scan {
    if rest.len() < 2 {
        return Scan::Incomplete;
    }
    match rest[1] {
        b'[' => classify_csi(rest, cursor_report_expected),
        b'P' => classify_string(rest, false),
        b'_' => classify_kitty_apc(rest),
        b']' => classify_string(rest, true),
        // ESC alone, SS3 (`ESC O`), or an Alt-modified key: application input.
        // Return just the ESC so the next byte is examined on its own.
        _ => Scan::Passthrough(1),
    }
}

/// Classify a CSI sequence. Only replies a capability query can provoke are
/// consumed; everything else (arrow keys, CSI-u key reports, SGR mouse) is
/// application input.
fn classify_csi(rest: &[u8], cursor_report_expected: bool) -> Scan {
    let Some(final_offset) = rest[2..].iter().position(|&b| (0x40..=0x7e).contains(&b)) else {
        return Scan::Incomplete;
    };
    let final_index = 2 + final_offset;
    let marker = rest.get(2).copied().filter(|b| (0x3c..=0x3f).contains(b));
    let is_reply = match rest[final_index] {
        // DA1 (`CSI ? ... c`) and DA2 (`CSI > ... c`).
        b'c' => marker == Some(b'?') || marker == Some(b'>'),
        // Kitty keyboard flags (`CSI ? flags u`). A CSI-u *key report* has no
        // private marker, so key input is never swallowed here.
        b'u' => marker == Some(b'?'),
        // DSR replies, including the `CSI ? 997 ; Ps n` color-scheme notice.
        b'n' => marker.is_none() || marker == Some(b'?'),
        // XTWINOPS replies (`CSI 4 ; h ; w t`) — the `924t` of upstream #1034.
        b't' => marker.is_none(),
        // XTSMGRAPHICS reply (`CSI ? Pi ; Ps ; Pv S`). Plain `CSI ... S` is
        // scroll-up, an output command no terminal sends as input, and the
        // private marker keeps the two apart regardless.
        b'S' => marker == Some(b'?'),
        // DECRPM private mode report (`CSI ? Ps ; Pm $ y`, GH #61).
        b'y' => marker == Some(b'?') && rest[..final_index].ends_with(b"$"),
        // Cursor position report (`CSI row ; column R`). Modified F3 key
        // encodings have no numeric row-and-column pair and stay application input.
        b'R' => {
            cursor_report_expected
                && marker.is_none()
                && cursor_position_shape(&rest[..=final_index])
        }
        _ => false,
    };
    if is_reply {
        Scan::Response(final_index + 1)
    } else {
        Scan::Passthrough(final_index + 1)
    }
}

fn cursor_position_shape(sequence: &[u8]) -> bool {
    sequence
        .strip_prefix(b"\x1b[")
        .and_then(|body| body.strip_suffix(b"R"))
        .and_then(|body| std::str::from_utf8(body).ok())
        .and_then(|body| body.split_once(';'))
        .is_some_and(|(row, column)| {
            !row.is_empty()
                && !column.is_empty()
                && !column.contains(';')
                && row.bytes().all(|byte| byte.is_ascii_digit())
                && column.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Classify a DCS (`ESC P`) or OSC (`ESC ]`) string. Both are only ever sent
/// by the terminal in reply to a query, so a complete one is always consumed.
/// It ends at `ESC \`, or BEL for an OSC, and not at 0x9C (see
/// [`ResponseScanner`]).
fn classify_string(rest: &[u8], allow_bel: bool) -> Scan {
    for (index, &byte) in rest.iter().enumerate().skip(2) {
        if allow_bel && byte == 0x07 {
            return Scan::Response(index + 1);
        }
        if byte == 0x1b && rest.get(index + 1) == Some(&b'\\') {
            return Scan::Response(index + 2);
        }
    }
    Scan::Incomplete
}

/// True when `bytes` is a prefix of or begins with a Kitty graphics reply
/// header (`ESC _ G i=<digits>[,...];`).
fn is_kitty_graphics_prefix_or_header(bytes: &[u8]) -> bool {
    const PREFIX: &[u8] = b"\x1b_Gi=";
    if bytes.len() <= PREFIX.len() {
        return PREFIX.starts_with(bytes);
    }
    if !bytes.starts_with(PREFIX) {
        return false;
    }
    let after = &bytes[PREFIX.len()..];
    let mut saw_digit = false;
    for &byte in after {
        if byte.is_ascii_digit() {
            saw_digit = true;
        } else if byte == b';' {
            return saw_digit;
        } else if byte == b',' || byte.is_ascii_alphabetic() || byte == b'=' {
            if !saw_digit {
                return false;
            }
        } else {
            return false;
        }
    }
    true
}

/// Classify a Kitty graphics APC reply (`ESC _ G i=<id>[,...];<msg> ESC \`).
fn classify_kitty_apc(rest: &[u8]) -> Scan {
    const PREFIX: &[u8] = b"\x1b_Gi=";
    if rest.len() < PREFIX.len() {
        return if PREFIX.starts_with(rest) {
            Scan::Incomplete
        } else {
            Scan::Passthrough(1)
        };
    }
    if !rest.starts_with(PREFIX) {
        return Scan::Passthrough(1);
    }
    let after = &rest[PREFIX.len()..];
    let mut saw_digit = false;
    for &byte in after {
        if byte.is_ascii_digit() {
            saw_digit = true;
        } else if byte == b';' {
            return if saw_digit {
                classify_string(rest, false)
            } else {
                Scan::Passthrough(1)
            };
        } else if byte == b',' || byte.is_ascii_alphabetic() || byte == b'=' {
            if !saw_digit {
                return Scan::Passthrough(1);
            }
        } else {
            return Scan::Passthrough(1);
        }
    }
    Scan::Incomplete
}

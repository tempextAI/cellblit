//! ANSI sequence parser for terminal input.
//!
//! Parses raw bytes from the terminal into structured events. Supports:
//! - Standard VT sequences (arrows, function keys)
//! - CSI sequences with modifiers
//! - SGR mouse encoding (1006)
//! - Legacy X10/X11 mouse encoding
//! - Bracketed paste mode
//! - Focus events

// Parser has many match arms for different terminal sequences
#![allow(clippy::match_same_arms)]
// Self is used for consistency with other methods even when not needed
#![allow(clippy::unused_self)]
// Result wrapping is for consistency in the parsing API
#![allow(clippy::unnecessary_wraps)]
// Mutable reference needed for future state handling
#![allow(clippy::needless_pass_by_ref_mut)]

use crate::input::event::{Event, PasteEvent, ResizeEvent};
use crate::input::keyboard::{KeyCode, KeyEvent, KeyEventType, KeyModifiers};
use crate::input::paste_helpers::{MAX_PASTE_BUFFER_SIZE, decode_paste_bytes};
use crate::terminal::{ColorScheme, MouseButton, MouseEvent, MouseEventKind};

/// Error type for input parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Input buffer is empty.
    Empty,
    /// Incomplete escape sequence (need more bytes).
    Incomplete,
    /// Unrecognized escape sequence.
    UnrecognizedSequence(Vec<u8>),
    /// Invalid UTF-8 in input.
    InvalidUtf8,
    /// Paste buffer exceeded maximum size limit.
    ///
    /// The paste operation was aborted because the incoming paste data
    /// exceeded the maximum paste buffer size (10 MB), or because replacing
    /// its invalid UTF-8 bytes would have pushed the delivered string past
    /// the same limit. This prevents unbounded memory growth from malformed
    /// or malicious input.
    PasteBufferOverflow,
    /// Invalid resize event format.
    ///
    /// The resize sequence (CSI 8;height;width t) contained non-numeric
    /// values for width or height.
    InvalidResizeFormat,
    /// Escape sequence exceeded maximum allowed length.
    ///
    /// CSI sequences are limited to 256 bytes and DCS/OSC sequences
    /// are limited to 64 KB. This prevents denial-of-service
    /// attacks via maliciously long sequences that never terminate.
    SequenceTooLong,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => formatter.write_str("input buffer is empty"),
            Self::Incomplete => formatter.write_str("input sequence is incomplete"),
            Self::UnrecognizedSequence(bytes) => {
                write!(
                    formatter,
                    "unrecognized input sequence ({} bytes)",
                    bytes.len()
                )
            }
            Self::InvalidUtf8 => formatter.write_str("input is not valid UTF-8"),
            Self::PasteBufferOverflow => formatter.write_str("paste exceeds the size limit"),
            Self::InvalidResizeFormat => formatter.write_str("invalid resize event format"),
            Self::SequenceTooLong => formatter.write_str("input sequence exceeds the size limit"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Result of parsing input.
pub type ParseResult = Result<(Event, usize), ParseError>;

/// Bracketed paste start marker (CSI 200 ~).
const PASTE_START: &[u8] = b"\x1b[200~";

/// Bracketed paste end marker (CSI 201 ~).
const PASTE_END: &[u8] = b"\x1b[201~";

/// Bytes compared at the boundary to confirm a retried paste buffer really is
/// the previous one grown by another read (see
/// [`InputParser::retry_absorbed`]).
const PASTE_RETRY_CHECK_BYTES: usize = 64;

/// Exclusive upper bound on CSI (Control Sequence Introducer) parameter bytes.
///
/// Real CSI sequences are typically <50 bytes. A 256-byte cap provides
/// ample headroom while preventing DoS via unterminated sequences.
/// [`InputParser::parse`] returns [`ParseError::SequenceTooLong`] once the
/// parameter length after `ESC [` reaches `MAX_CSI_LENGTH` bytes without a
/// final byte (so up to `MAX_CSI_LENGTH - 1` parameter bytes are accepted).
pub const MAX_CSI_LENGTH: usize = 256;

/// Exclusive upper bound on DCS (Device Control String) payload bytes.
///
/// DCS sequences can be larger (e.g., Sixel graphics), but still need bounds.
/// A 64KB cap is generous for any legitimate terminal query response.
/// [`InputParser::parse`] returns [`ParseError::SequenceTooLong`] once the
/// payload after `ESC P` reaches `MAX_DCS_LENGTH` bytes without a string
/// terminator (so up to `MAX_DCS_LENGTH - 1` payload bytes are accepted).
pub const MAX_DCS_LENGTH: usize = 64 * 1024;

/// Parser state for multi-byte sequences.
#[derive(Clone, Debug, Default)]
pub struct InputParser {
    /// Whether we're in bracketed paste mode.
    in_paste: bool,
    /// Accumulated paste content.
    paste_buffer: Vec<u8>,
    /// Whether an oversized paste is being discarded while scanning for the
    /// end marker. Set after a [`ParseError::PasteBufferOverflow`] whose input
    /// did not contain the end marker; the paste body is dropped without
    /// retention until `ESC [ 201 ~` arrives (upstream issue #1270 invariant).
    paste_discard: bool,
    /// Last few bytes seen while discarding an oversized paste, kept only so
    /// an end marker split across reads stays recognizable. Never longer than
    /// the end marker minus one byte.
    paste_discard_tail: Vec<u8>,
    /// Set when the previous `parse` call left exactly `ESC [` pending
    /// (returned [`ParseError::Incomplete`]). If the caller then flushes or
    /// drops that prefix on timeout, a following SGR mouse continuation
    /// (`<b;x;yM`) is reconstructed as one mouse event instead of leaking
    /// into keystrokes (upstream issue #1281).
    csi_recovery_armed: bool,
    /// Set when the previous `parse` call left a lone `ESC` pending. If the
    /// caller then flushes it as the Escape key on timeout, a following
    /// `[<b;x;yM` is reconstructed as one SGR mouse event instead of typed
    /// characters (upstream #1623 conformance row 38).
    esc_recovery_armed: bool,
    /// Whether Kitty keypad keys carry [`KeyModifiers::KEYPAD`]. Off by
    /// default; see [`Self::set_report_keypad`].
    report_keypad: bool,
    /// Paste body bytes scanned and copied while accumulating a paste,
    /// summed over calls. Measured in tests only: the same-buffer retry
    /// contract lets a caller re-feed a growing buffer on every read, and
    /// this total must stay linear in the paste's size rather than growing
    /// with the square of it.
    #[cfg(test)]
    paste_bytes_examined: usize,
    /// Set only while [`InputParser::parse_record`] runs: a completed paste
    /// then leaves a copy of its raw bytes in `kept_paste_bytes`.
    keep_paste_bytes: bool,
    /// Raw bytes of the paste completed during `parse_record`.
    kept_paste_bytes: Option<Vec<u8>>,
}

impl InputParser {
    /// Create a new input parser.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Report whether a key came from the numeric keypad.
    ///
    /// When on, Kitty keyboard protocol keypad keys that type text (digits,
    /// decimal, divide, multiply, subtract, add, Enter, equal and separator,
    /// code points 57399-57416) carry [`KeyModifiers::KEYPAD`]. Keypad
    /// navigation keys (arrows, Home, End, Page Up, Page Down, Insert, Delete
    /// and Begin) never carry it. Off by default, so keypad keys compare equal
    /// to their main-keyboard equivalents. Legacy and SS3 sequences do not
    /// identify the keypad and are not affected.
    pub fn set_report_keypad(&mut self, on: bool) {
        self.report_keypad = on;
    }

    /// Parse bytes into an event.
    ///
    /// Returns the event and number of bytes consumed, or an error.
    /// Call repeatedly with the same buffer until `Err(ParseError::Empty)`
    /// or `Err(ParseError::Incomplete)` is returned.
    pub fn parse(&mut self, input: &[u8]) -> ParseResult {
        if input.is_empty() {
            return Err(ParseError::Empty);
        }

        // Fast path for plain printable ASCII in ground state with no armed recovery.
        let first = input[0];
        if (0x20..=0x7e).contains(&first)
            && !self.in_paste
            && !self.paste_discard
            && !self.csi_recovery_armed
            && !self.esc_recovery_armed
        {
            return Ok((KeyEvent::char(first as char).into(), 1));
        }

        // Handle bracketed paste mode (including oversized-paste discard).
        if self.in_paste || self.paste_discard {
            return self.parse_paste(input);
        }

        // A lone "ESC [" left pending on the previous call may have been
        // flushed or dropped by the caller on timeout. If the next bytes look
        // like an SGR mouse continuation, reconstruct the full report so it
        // does not leak into text input (upstream issue #1281).
        if self.csi_recovery_armed && first == b'<' {
            if let Some(result) = self.parse_recovered_sgr(input) {
                return result;
            }
        }

        // A lone "ESC" left pending on the previous call may have been
        // flushed by the caller on timeout as the Escape key. Recover a
        // following "[<b;x;yM" the same way.
        if self.esc_recovery_armed && first == b'[' {
            if input.len() == 1 {
                return Err(ParseError::Incomplete);
            }
            if input[1] == b'<' {
                match self.parse_recovered_sgr(&input[1..]) {
                    Some(Ok((event, consumed))) => {
                        self.esc_recovery_armed = false;
                        return Ok((event, consumed + 1));
                    }
                    Some(Err(err)) => return Err(err),
                    None => {}
                }
            }
        }

        let result = self.parse_ground(input);
        // Arm recovery only when this call leaves exactly "ESC [" or a lone
        // "ESC" pending. Any other outcome (an event, other pending bytes)
        // clears it.
        if matches!(result, Err(ParseError::Incomplete)) {
            self.csi_recovery_armed = input == b"\x1b[";
            self.esc_recovery_armed = input == b"\x1b";
        } else {
            self.csi_recovery_armed = false;
            self.esc_recovery_armed = false;
        }
        result
    }

    /// Parse a single event from ground state (not in paste mode).
    fn parse_ground(&mut self, input: &[u8]) -> ParseResult {
        let first = input[0];

        match first {
            // Escape sequence
            0x1b => self.parse_escape(input),
            // Control characters with special key codes
            0x00 => Ok((KeyEvent::new(KeyCode::Null, KeyModifiers::CTRL).into(), 1)),
            // BS is Backspace with no modifiers, as upstream parses it
            // (`parse.keypress.ts`: "backspace or ctrl+h"). Some terminals
            // send BS for Backspace and many send it for Ctrl+Backspace; a
            // legacy terminal sends the same byte for Ctrl+H. Ctrl+H stays
            // reachable where the terminal reports it distinctly: kitty
            // `CSI 104 ; 5 u` and xterm modifyOtherKeys `CSI 27 ; 5 ; 104 ~`.
            0x08 => Ok((KeyEvent::key(KeyCode::Backspace).into(), 1)),
            0x09 => Ok((KeyEvent::key(KeyCode::Tab).into(), 1)),
            0x0A => Ok((KeyEvent::key(KeyCode::Enter).into(), 1)), // LF
            0x0D => Ok((KeyEvent::key(KeyCode::Enter).into(), 1)), // CR
            // Generic Ctrl+letter (Ctrl+A through Ctrl+Z, except BS/Tab/LF/CR)
            0x01..=0x07 | 0x0B..=0x0C | 0x0E..=0x1a => {
                // Ctrl+A through Ctrl+Z (excluding handled special cases)
                let c = (first - 1 + b'a') as char;
                Ok((
                    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CTRL).into(),
                    1,
                ))
            }
            0x7f => Ok((KeyEvent::key(KeyCode::Backspace).into(), 1)),
            // Regular characters (ASCII)
            0x20..=0x7e => Ok((KeyEvent::char(first as char).into(), 1)),
            // UTF-8 sequences
            0x80..=0xff => self.parse_utf8(input),
            _ => Ok((KeyEvent::char(first as char).into(), 1)),
        }
    }

    /// Try to reconstruct an SGR mouse report whose `ESC [` introducer was
    /// timeout-flushed by the caller (upstream issue #1281).
    ///
    /// Returns `Some(result)` when the continuation is (part of) a valid SGR
    /// report: a complete report yields one mouse event with the consumed
    /// count covering only the continuation bytes, and a still-partial report
    /// stays `Incomplete` with recovery armed. Returns `None` when the bytes
    /// are not a mouse report; the caller parses them normally and recovery
    /// is disarmed. A typed literal like `<0;1;2M` is indistinguishable from
    /// a mouse continuation here; treating it as a mouse report is the same
    /// tradeoff upstream accepted.
    fn parse_recovered_sgr(&mut self, input: &[u8]) -> Option<ParseResult> {
        // Bound the wait: a real SGR report fits well inside a CSI sequence.
        if input.len() > MAX_CSI_LENGTH {
            self.csi_recovery_armed = false;
            return None;
        }
        let mut seq = Vec::with_capacity(input.len() + 2);
        seq.extend_from_slice(b"\x1b[");
        seq.extend_from_slice(input);
        match self.parse_sgr_mouse(&seq) {
            Ok((event, consumed)) => {
                self.csi_recovery_armed = false;
                // The synthetic "ESC [" prefix was not part of the input.
                Some(Ok((event, consumed - 2)))
            }
            // Report still incomplete: keep recovery armed for the next call.
            Err(ParseError::Incomplete) => Some(Err(ParseError::Incomplete)),
            Err(_) => {
                self.csi_recovery_armed = false;
                None
            }
        }
    }

    /// Parse an escape sequence.
    fn parse_escape(&mut self, input: &[u8]) -> ParseResult {
        if input.len() == 1 {
            // Could be just Escape or start of sequence
            return Err(ParseError::Incomplete);
        }

        match input[1] {
            // CSI sequence: ESC [
            b'[' => match self.parse_csi(input) {
                Ok((Event::Key(mut key), consumed)) => {
                    if let Some(base_code) = input.get(..consumed).and_then(parse_kitty_base_code) {
                        key.base_code = Some(base_code);
                    }
                    Ok((key.into(), consumed))
                }
                other => other,
            },
            // SS3 sequence: ESC O (alternate function keys)
            b'O' => self.parse_ss3(input),
            // DCS sequence: ESC P (Device Control String)
            b'P' => self.parse_dcs(input),
            // OSC sequence: ESC ] (Operating System Command)
            b']' => self.parse_osc(input),
            // Alt+key: ESC <char>
            0x20..=0x7e => {
                let c = input[1] as char;
                Ok((KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT).into(), 2))
            }
            // Alt+non-ASCII UTF-8 character: ESC <utf8-char> (#1623 rows 22-24).
            0xc2..=0xf4 => match self.parse_utf8(&input[1..]) {
                Ok((Event::Key(key), len)) => {
                    Ok((KeyEvent::new(key.code, KeyModifiers::ALT).into(), len + 1))
                }
                Ok(_) | Err(ParseError::InvalidUtf8) => Ok((KeyEvent::key(KeyCode::Esc).into(), 1)),
                Err(err) => Err(err),
            },
            // Alt+Backspace: ESC followed by DEL or BS is one Backspace with
            // the Alt modifier, as upstream parses it (`parse.keypress.ts`,
            // "backspace or ctrl+h": `key.meta = s.charAt(0) === "\x1b"`).
            // Terminals with Alt-sends-Escape report Alt+Backspace this way.
            0x08 | 0x7f => Ok((
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT).into(),
                2,
            )),
            // Alt+Return: ESC CR (or ESC LF) is one Enter with the Alt
            // modifier, as upstream parses it (`parse.keypress.ts`,
            // `s === "\x1b\r"`: `key.meta = s.length === 2`), so a submit
            // binding on Alt+Return runs instead of a newline.
            0x0d | 0x0a => Ok((KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT).into(), 2)),
            // Double escape: Alt+Escape, Alt+<CSI key>, or a bare Escape.
            0x1b => self.parse_double_escape(input),
            _ => Ok((KeyEvent::key(KeyCode::Esc).into(), 1)),
        }
    }

    /// Parse input that starts with `ESC ESC`, as upstream does (#1623
    /// conformance rows 11, 35 and 36).
    ///
    /// `ESC ESC` alone waits for more bytes; the caller's timeout flush
    /// reports it as Alt+Escape. `ESC ESC [ ... final` is Alt plus the key
    /// when the CSI sequence is a key. Anything else (a third `ESC`, a
    /// printable byte, or a CSI sequence that is a mouse report, a paste,
    /// a focus change, or a terminal reply) makes the first `ESC` a bare
    /// Escape and leaves the rest for the next call.
    fn parse_double_escape(&mut self, input: &[u8]) -> ParseResult {
        let bare_escape: ParseResult = Ok((KeyEvent::key(KeyCode::Esc).into(), 1));
        if input.len() == 2 {
            return Err(ParseError::Incomplete);
        }
        if input[2] != b'[' {
            return bare_escape;
        }
        let csi = &input[1..];
        let mut end = 2;
        loop {
            if end > MAX_CSI_LENGTH {
                return bare_escape;
            }
            let Some(&byte) = csi.get(end) else {
                return Err(ParseError::Incomplete);
            };
            match byte {
                0x40..=0x7e => break,
                0x20..=0x3f => end += 1,
                _ => return bare_escape,
            }
        }
        // Parse on a copy so a paste start or other state change in the
        // CSI sequence does not touch this parser; the caller re-parses
        // those bytes after the bare Escape.
        let mut copy = self.clone();
        match copy.parse_csi(&csi[..=end]) {
            Ok((Event::Key(mut key), used)) if used == end + 1 => {
                if let Some(base_code) = parse_kitty_base_code(&csi[..=end]) {
                    key.base_code = Some(base_code);
                }
                key.modifiers |= KeyModifiers::ALT;
                Ok((key.into(), used + 1))
            }
            _ => bare_escape,
        }
    }

    /// Parse SS3 sequences (ESC O ...).
    ///
    /// Some terminals put an xterm modifier parameter between `O` and the
    /// final byte: `ESC O 5 A` is Ctrl+Up. Upstream's `fnKeyRe` reads those
    /// digits as the modifier, so this does too.
    fn parse_ss3(&mut self, input: &[u8]) -> ParseResult {
        if input.len() < 3 {
            return Err(ParseError::Incomplete);
        }

        // At most three modifier digits: the encoded value is at most 64.
        let digits = input[2..]
            .iter()
            .take(4)
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let final_at = 2 + digits;
        if digits > 3 {
            return Err(ParseError::UnrecognizedSequence(input[..final_at].to_vec()));
        }
        if final_at >= input.len() {
            return Err(ParseError::Incomplete);
        }
        let modifiers = std::str::from_utf8(&input[2..final_at])
            .ok()
            .and_then(|text| text.parse::<u32>().ok())
            .map_or(KeyModifiers::empty(), kitty_modifier_flags);

        let code = match input[final_at] {
            b'P' => KeyCode::F(1),
            b'Q' => KeyCode::F(2),
            b'R' => KeyCode::F(3),
            b'S' => KeyCode::F(4),
            b'A' => KeyCode::Up,
            b'B' => KeyCode::Down,
            b'C' => KeyCode::Right,
            b'D' => KeyCode::Left,
            b'H' => KeyCode::Home,
            b'F' => KeyCode::End,
            b'E' => KeyCode::KeypadBegin,
            b'M' => KeyCode::Enter,
            _ => {
                return Err(ParseError::UnrecognizedSequence(
                    input[..=final_at].to_vec(),
                ));
            }
        };

        Ok((KeyEvent::new(code, modifiers).into(), final_at + 1))
    }

    /// Parse X11/X10 mouse encoding (`ESC [ M <button+mods> <x+33> <y+33>`).
    ///
    /// X10/X11 encoding adds 32 to avoid control characters, and coordinates
    /// are 1-indexed (so 0-indexed coordinates subtract 33). Coordinate byte
    /// `0` wraps modulo 256 to column or row 223 (`(223 + 33) & 0xff == 0`,
    /// upstream #1623 row 28). An interrupting `ESC` within the 3-byte payload
    /// ends the cut-short report before that `ESC` so the next sequence parses
    /// cleanly (upstream #1623 row 29).
    fn parse_x11_mouse(&self, input: &[u8], start: usize) -> ParseResult {
        let avail = input.len().min(start + 3);
        if let Some(esc_offset) = input[start..avail].iter().position(|&b| b == 0x1b) {
            return Err(ParseError::UnrecognizedSequence(
                input[..start + esc_offset].to_vec(),
            ));
        }
        if input.len() < start + 3 {
            return Err(ParseError::Incomplete);
        }

        let invalid = || ParseError::UnrecognizedSequence(input[..start + 3].to_vec());
        let cb = input[start].checked_sub(32).ok_or_else(invalid)?;
        let decode_coord = |byte: u8| match byte {
            0 => Some(223),
            other => other.checked_sub(33),
        };
        let cx = decode_coord(input[start + 1]).ok_or_else(invalid)?;
        let cy = decode_coord(input[start + 2]).ok_or_else(invalid)?;

        let (button, kind) = decode_x11_button(cb);
        let (shift, alt, ctrl) = decode_x11_modifiers(cb);

        let event = MouseEvent::new(u32::from(cx), u32::from(cy), button, kind)
            .with_modifiers(shift, ctrl, alt);

        Ok((Event::Mouse(event), start + 3))
    }

    /// Parse SGR mouse encoding (ESC [ < Pb ; Px ; Py M/m).
    fn parse_sgr_mouse(&self, input: &[u8]) -> ParseResult {
        // Find 'M' or 'm' terminator
        let term_pos = input.iter().position(|&b| b == b'M' || b == b'm');
        let Some(term_pos) = term_pos else {
            return Err(ParseError::Incomplete);
        };
        let params = &input[2..term_pos];
        self.parse_sgr_mouse_parts(params, input[term_pos] == b'm', &input[..=term_pos])
    }

    /// Parse SGR mouse encoding from already-delimited CSI parameter bytes.
    pub(super) fn parse_sgr_mouse_parts(
        &self,
        params: &[u8],
        is_release: bool,
        sequence: &[u8],
    ) -> ParseResult {
        let params = params.strip_prefix(b"<").unwrap_or(params);

        let s = std::str::from_utf8(params).map_err(|_| ParseError::InvalidUtf8)?;
        let invalid = || ParseError::UnrecognizedSequence(sequence.to_vec());
        let mut parts = s.split(';');
        let cb: u8 = parts
            .next()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        let cx: u32 = parts
            .next()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        let cy: u32 = parts
            .next()
            .ok_or_else(invalid)?
            .parse()
            .map_err(|_| invalid())?;
        if parts.next().is_some() {
            return Err(invalid());
        }
        let cx = cx.checked_sub(1).ok_or_else(invalid)?;
        let cy = cy.checked_sub(1).ok_or_else(invalid)?;

        let (button, mut kind) = decode_sgr_button(cb);
        if is_release {
            // Wheel events have no release; lowercase `m` with the scroll bit
            // (and without motion) is an unrecognized stray report so it never
            // clears a held drag button (upstream #1623 rows 25-27).
            if cb & 0b0110_0000 == 0b0100_0000 {
                return Err(invalid());
            }
            kind = MouseEventKind::Release;
        }
        let (shift, alt, ctrl) = decode_sgr_modifiers(cb);

        let event = MouseEvent::new(cx, cy, button, kind).with_modifiers(shift, ctrl, alt);

        Ok((Event::Mouse(event), sequence.len()))
    }

    /// Parse resize sequence (CSI 8 ; height ; width t).
    ///
    /// Only handles XTWINOPS format. Other formats (e.g., CSI 4 for pixel size)
    /// are returned as unrecognized, carrying the complete `sequence` for the
    /// same step-over contract as [`Self::parse_tilde_key`].
    fn parse_resize(&self, params: &[u8], consumed: usize, sequence: &[u8]) -> ParseResult {
        let s = std::str::from_utf8(params).map_err(|_| ParseError::InvalidUtf8)?;
        let mut parts = s.split(';');
        let first = parts.next();
        let second = parts.next();
        let third = parts.next();

        if first == Some("8")
            && let (Some(height_str), Some(width_str)) = (second, third)
        {
            // Parse height and width, returning error on invalid values
            // rather than falling back to arbitrary defaults
            let height: u16 = height_str
                .parse()
                .map_err(|_| ParseError::InvalidResizeFormat)?;
            let width: u16 = width_str
                .parse()
                .map_err(|_| ParseError::InvalidResizeFormat)?;
            Ok((Event::Resize(ResizeEvent::new(width, height)), consumed))
        } else {
            Err(ParseError::UnrecognizedSequence(sequence.to_vec()))
        }
    }

    /// Parse bracketed paste content.
    ///
    /// Note: Paste buffer is limited to [`MAX_PASTE_BUFFER_SIZE`] to prevent
    /// unbounded memory growth from malformed or malicious input.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::PasteBufferOverflow`] if the paste data would
    /// exceed the maximum buffer size, or if replacing invalid UTF-8 would
    /// push the delivered string past it (see
    /// [`InputParser::take_paste_content`]). The parser state is reset when
    /// this occurs.
    /// Calling contract (two supported feeding styles):
    ///
    /// - **Same-buffer retry**: after the paste start returns `Incomplete`,
    ///   the caller retries with the same (possibly grown) buffer, still
    ///   beginning with `ESC [ 200 ~`. The start marker is stripped and any
    ///   previously absorbed content is dropped first, so re-fed bytes never
    ///   duplicate: content derives from the retried buffer alone. Only the
    ///   bytes past what the previous call absorbed are scanned and copied;
    ///   see [`InputParser::retry_absorbed`].
    /// - **Disjoint chunks**: while in paste mode, each `Incomplete` means
    ///   the chunk was absorbed into internal state; the caller feeds only
    ///   new bytes next. An end marker split across chunk boundaries is
    ///   recognized via the absorbed tail.
    ///
    /// Recovery policy for an unterminated paste (upstream issue #1270's
    /// design constraint): no timeout can prove a paste was malformed, so the
    /// parser never self-flushes. Recovery paths are the byte cap (overflow
    /// reported once, then the body is discarded while still scanning for the
    /// end marker) and the caller's explicit [`InputParser::clear`].
    fn parse_paste(&mut self, input: &[u8]) -> ParseResult {
        // A buffer beginning with the start marker is the same-buffer retry
        // case, or a new paste arriving while an oversized one was being
        // discarded. Content is recomputed from this buffer alone.
        let mut absorbed = 0;
        let content_start = if input.starts_with(PASTE_START) {
            absorbed = self.retry_absorbed(input);
            self.paste_buffer.truncate(absorbed);
            self.paste_discard = false;
            self.paste_discard_tail.clear();
            self.in_paste = true;
            PASTE_START.len()
        } else {
            0
        };

        let scan_start = content_start + absorbed;
        let (event, consumed) = self.parse_paste_chunk(&input[scan_start..]);
        event.map(|event| (event, scan_start + consumed))
    }

    /// Consume only new paste bytes. A leading start marker here is data,
    /// not a retry of the original buffer. Even on overflow the caller needs
    /// the exact end position so it never treats paste data as keystrokes.
    pub(super) fn parse_paste_chunk(
        &mut self,
        effective: &[u8],
    ) -> (Result<Event, ParseError>, usize) {
        if self.paste_discard {
            return match self.parse_paste_discard(effective) {
                Ok((event, used)) => (Ok(event), used),
                Err(error) => (Err(error), effective.len()),
            };
        }
        #[cfg(test)]
        {
            self.paste_bytes_examined += effective.len();
        }

        // 1. End marker spanning previously absorbed bytes and this input.
        let tail_len = self.paste_buffer.len().min(PASTE_END.len() - 1);
        if tail_len > 0 {
            let mut probe = Vec::with_capacity(tail_len + PASTE_END.len() - 1);
            probe.extend_from_slice(&self.paste_buffer[self.paste_buffer.len() - tail_len..]);
            probe.extend_from_slice(&effective[..effective.len().min(PASTE_END.len() - 1)]);
            if let Some(p) = find_paste_end(&probe) {
                if p < tail_len {
                    let marker_start = self.paste_buffer.len() - tail_len + p;
                    let from_input = PASTE_END.len() - (tail_len - p);
                    self.paste_buffer.truncate(marker_start);
                    self.in_paste = false;
                    return (self.finish_paste(), from_input);
                }
            }
        }

        // 2. End marker fully within this input.
        if let Some(pos) = find_paste_end(effective) {
            if self.paste_buffer.len() + pos > MAX_PASTE_BUFFER_SIZE {
                // Oversized, but the end marker is in hand: the paste is
                // over, so report the overflow without entering discard mode
                // and release the peak paste buffer allocation.
                self.in_paste = false;
                self.paste_buffer = Vec::new();
                return (Err(ParseError::PasteBufferOverflow), pos + PASTE_END.len());
            }

            self.paste_buffer.extend_from_slice(&effective[..pos]);
            self.in_paste = false;
            return (self.finish_paste(), pos + PASTE_END.len());
        }

        // A split terminator is framing, not part of the 4 MiB payload.
        // Retain at most five extra bytes, only while they could end the paste.
        let excess =
            (self.paste_buffer.len() + effective.len()).saturating_sub(MAX_PASTE_BUFFER_SIZE);
        if excess > 0 && !self.ends_with_partial_terminator(effective, excess) {
            // Report the overflow once, then keep scanning for the end
            // marker without retaining the discarded body (#1270 invariant:
            // the remaining paste bytes must not become key or mouse events).
            self.in_paste = false;
            self.paste_buffer = Vec::new();
            self.paste_discard = true;
            let keep = effective.len().min(PASTE_END.len() - 1);
            self.paste_discard_tail.clear();
            self.paste_discard_tail
                .extend_from_slice(&effective[effective.len() - keep..]);
            return (Err(ParseError::PasteBufferOverflow), effective.len());
        }

        self.paste_buffer.extend_from_slice(effective);
        (Err(ParseError::Incomplete), effective.len())
    }

    fn finish_paste(&mut self) -> Result<Event, ParseError> {
        self.take_paste_content()
            .map(|text| Event::Paste(PasteEvent::new(text)))
    }

    fn ends_with_partial_terminator(&self, bytes: &[u8], excess: usize) -> bool {
        (excess..PASTE_END.len()).any(|n| {
            let prefix = &PASTE_END[..n];
            let split = n.saturating_sub(bytes.len());
            self.paste_buffer.ends_with(&prefix[..split]) && bytes.ends_with(&prefix[split..])
        })
    }

    /// How much of a retried buffer's content the previous call already took.
    ///
    /// Under the same-buffer retry contract the buffer is the same one grown
    /// by another read, so what was absorbed last time is this buffer's
    /// leading content and only the rest is new. Re-scanning and re-copying
    /// the whole buffer on every retry instead costs work proportional to the
    /// square of the paste size: a 4 MiB paste arriving in 4 KiB reads is
    /// about 1024 calls over an average of 2 MiB, roughly 2 GiB of copying.
    ///
    /// A buffer that cannot be the grown one — too short, or differing at the
    /// boundary — is treated as a fresh buffer and its content is recomputed
    /// from scratch, which is what the contract's "content derives from the
    /// retried buffer alone" rule requires. Comparing every absorbed byte
    /// would reintroduce the quadratic cost, so the comparison is limited to
    /// the last [`PASTE_RETRY_CHECK_BYTES`] bytes before the boundary.
    fn retry_absorbed(&self, input: &[u8]) -> usize {
        let absorbed = self.paste_buffer.len();
        if absorbed == 0 {
            return 0;
        }
        let content = &input[PASTE_START.len()..];
        if content.len() < absorbed {
            return 0;
        }
        let window = absorbed.min(PASTE_RETRY_CHECK_BYTES);
        if self.paste_buffer[absorbed - window..] == content[absorbed - window..absorbed] {
            absorbed
        } else {
            0
        }
    }

    /// Take the accumulated paste bytes as the string the event delivers.
    ///
    /// Decoding is [`decode_paste_bytes`]: a leading byte order mark is
    /// removed, valid UTF-8 — everything a terminal normally sends — reuses
    /// the buffer's allocation rather than copying it, and the string is held
    /// to [`MAX_PASTE_BUFFER_SIZE`]. Each
    /// invalid byte sequence becomes a three-byte replacement character, so
    /// without that check 4 MiB of invalid bytes would hand over a 12 MiB
    /// string while the 4 MiB buffer was still alive.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::PasteBufferOverflow`] if replacing the invalid
    /// bytes would push the string past [`MAX_PASTE_BUFFER_SIZE`].
    fn take_paste_content(&mut self) -> Result<String, ParseError> {
        if self.keep_paste_bytes {
            self.kept_paste_bytes = Some(self.paste_buffer.clone());
        }
        decode_paste_bytes(std::mem::take(&mut self.paste_buffer))
    }

    /// Scan an oversized paste's remaining bytes for the end marker.
    ///
    /// The body is discarded (only a marker-sized tail is retained so a
    /// marker split across reads stays recognizable). When the end marker
    /// arrives, the discarded paste surfaces as a single empty paste event
    /// with an accurate consumed count — the overflow itself was already
    /// reported — so following input parses normally.
    fn parse_paste_discard(&mut self, input: &[u8]) -> ParseResult {
        // Marker spanning the retained tail and this input.
        let tail_len = self.paste_discard_tail.len();
        if tail_len > 0 {
            let mut probe = Vec::with_capacity(tail_len + PASTE_END.len() - 1);
            probe.extend_from_slice(&self.paste_discard_tail);
            probe.extend_from_slice(&input[..input.len().min(PASTE_END.len() - 1)]);
            if let Some(p) = find_paste_end(&probe) {
                if p < tail_len {
                    let from_input = PASTE_END.len() - (tail_len - p);
                    self.paste_discard = false;
                    self.paste_discard_tail.clear();
                    return Ok((Event::Paste(PasteEvent::new(String::new())), from_input));
                }
            }
        }

        // Marker fully within this input.
        if let Some(pos) = find_paste_end(input) {
            self.paste_discard = false;
            self.paste_discard_tail.clear();
            return Ok((
                Event::Paste(PasteEvent::new(String::new())),
                pos + PASTE_END.len(),
            ));
        }

        // Still no marker: retain only a marker-sized tail, drop the rest.
        if input.len() >= PASTE_END.len() - 1 {
            self.paste_discard_tail.clear();
            self.paste_discard_tail
                .extend_from_slice(&input[input.len() - (PASTE_END.len() - 1)..]);
        } else {
            self.paste_discard_tail.extend_from_slice(input);
            let excess = self
                .paste_discard_tail
                .len()
                .saturating_sub(PASTE_END.len() - 1);
            if excess > 0 {
                self.paste_discard_tail.drain(..excess);
            }
        }
        Err(ParseError::Incomplete)
    }

    /// Whether the parser is currently discarding the remainder of an
    /// oversized bracketed paste until its end marker arrives.
    #[must_use]
    pub(crate) const fn is_discarding_paste(&self) -> bool {
        self.paste_discard
    }

    /// Clear any buffered paste state.
    ///
    /// This is the caller's explicit recovery path for a stranded paste
    /// (timeout policy lives with the caller; see upstream issue #1270's
    /// design constraint). The `ESC [` mouse-continuation recovery marker is
    /// deliberately kept: a caller that flushes a pending introducer on
    /// timeout still needs the following SGR report reassembled.
    pub fn clear(&mut self) {
        self.in_paste = false;
        if self.paste_buffer.capacity() > 64 * 1024 {
            self.paste_buffer = Vec::new();
        } else {
            self.paste_buffer.clear();
        }
        self.paste_discard = false;
        self.paste_discard_tail.clear();
    }
}

mod csi;
mod helpers;
mod utf8;
use helpers::{
    decode_extended_key, decode_sgr_button, decode_sgr_modifiers, decode_x11_button,
    decode_x11_modifiers, find_paste_end, is_key_parameters, kitty_event_type,
    kitty_modifier_flags, parse_decimal_field_alternate, parse_decimal_field_prefix,
};

#[path = "parser_records.rs"]
pub(super) mod records;

/// Extract the optional third colon-separated subfield (`base-layout` code
/// point) from a completed Kitty CSI `u` sequence (`ESC [ ... u`).
///
/// The first `;`-separated field has the form `codepoint[:shifted[:base]]`.
/// Returns `Some(cp)` for a valid non-zero Unicode code point (`1..=0x10_ffff`)
/// when the primary key is not a Kitty functional key, matching
/// `parse_keypress_kitty.rs`.
fn parse_kitty_base_code(sequence: &[u8]) -> Option<u32> {
    let params = sequence.strip_prefix(b"\x1b[")?.strip_suffix(b"u")?;
    let first_field = params.split(|&b| b == b';').next()?;
    let primary = parse_decimal_field_prefix(first_field)?;
    if matches!(primary, 0 | 9 | 13 | 27 | 127 | 57_344..=57_454) {
        return None;
    }
    let base_field = first_field.split(|&b| b == b':').nth(2)?;
    if base_field.is_empty() || !base_field.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let base = std::str::from_utf8(base_field).ok()?.parse::<u32>().ok()?;
    (1..=0x10_ffff).contains(&base).then_some(base)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod base_code_tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn kitty_csi_u_decodes_third_colon_subfield_as_base_code() -> TestResult {
        let mut parser = InputParser::new();

        // Cyrillic 'с' (U+0441 = 1089) with empty shifted subfield and Latin 'c' (99) base layout.
        let (event, consumed) = parser.parse(b"\x1b[1089::99;5u")?;
        assert_eq!(consumed, 13);
        let key = event.key().ok_or("expected key event")?;
        assert_eq!(key.code, KeyCode::Char('с'));
        assert!(key.ctrl());
        assert_eq!(key.base_code, Some(99));

        // Cyrillic 'с' with both shifted (1057 = 'С') and base-layout (99 = 'c') subfields.
        let (event, consumed) = parser.parse(b"\x1b[1089:1057:99;6u")?;
        assert_eq!(consumed, 17);
        let key = event.key().ok_or("expected key event")?;
        assert_eq!(key.code, KeyCode::Char('с'));
        assert!(key.ctrl() && key.shift());
        assert_eq!(key.base_code, Some(99));

        // Korean 'ㅊ' (U+314A = 12618) with Latin 'c' (99) base layout and Alt prefix via ESC ESC.
        let (event, consumed) = parser.parse(b"\x1b\x1b[12618::99;5u")?;
        assert_eq!(consumed, 15);
        let key = event.key().ok_or("expected key event")?;
        assert_eq!(key.code, KeyCode::Char('ㅊ'));
        assert!(key.ctrl() && key.alt());
        assert_eq!(key.base_code, Some(99));

        // Negative controls: two-subfield sequence, zero base code, and functional key
        // leave base_code as None.
        let (two_field, _) = parser.parse(b"\x1b[97:65;5u")?;
        assert_eq!(
            two_field.key().ok_or("expected key event")?.base_code,
            None,
            "two-subfield Kitty CSI u must leave base_code unset"
        );
        let (zero_base, _) = parser.parse(b"\x1b[1089::0;5u")?;
        assert_eq!(
            zero_base.key().ok_or("expected key event")?.base_code,
            None,
            "zero base-layout code point must be ignored"
        );
        let (func_key, _) = parser.parse(b"\x1b[13::13;5u")?;
        assert_eq!(
            func_key.key().ok_or("expected key event")?.base_code,
            None,
            "functional Kitty keys must not carry a base_code"
        );
        Ok(())
    }
}

//! The scanner of the stdin parser: upstream `scanPending` and its states
//! (`stdin-parser.ts` in `src/lib/` of `anomalyco/opentui`, core).
//!
//! Upstream keeps every state in one switch. This port gives each state its
//! own method; the dispatch order and the branch order inside each state
//! stay as upstream.

use super::stdin_csi_rules::{
    ParametricCsi, PrivateReplyCsi, is_mouse_sgr_sequence, utf8_sequence_length,
};
use super::stdin_parser::StdinParser;
use super::stdin_types::{MouseEncoding, StdinResponseProtocol};

/// Whether `byte` can continue a scalar after `seen` bytes from `lead`.
///
/// The second byte excludes overlong encodings, surrogates, and values above
/// U+10FFFF. A prefix that no scalar can complete ends without a timeout.
const fn utf8_continues(lead: u8, seen: u8, byte: u8) -> bool {
    if byte < 0x80 || byte > 0xBF {
        return false;
    }
    if seen > 1 {
        return true;
    }
    match lead {
        0xE0 => byte >= 0xA0,
        0xED => byte <= 0x9F,
        0xF0 => byte >= 0x90,
        0xF4 => byte <= 0x8F,
        _ => true,
    }
}

const ESC: u8 = 0x1B;
const BEL: u8 = 0x07;

/// State of the scanner: upstream `ParserState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanState {
    /// Between units.
    Ground,
    /// Inside a UTF-8 character of `expected` bytes, `seen` of them read.
    Utf8 { expected: u8, seen: u8 },
    /// After an ESC: the next byte picks the kind of sequence.
    Esc,
    /// After `ESC ESC`: the next byte decides whether this is Alt+Escape,
    /// Alt+CSI key, or a lone Escape followed by a new sequence.
    EscEsc,
    /// After `ESC ESC [`: scanning a CSI sequence to decide whether it is
    /// Alt+CSI key or a lone Escape followed by a non-key CSI.
    EscEscCsi,
    /// Inside a UTF-8 character after `ESC`: `expected` bytes total, `seen`
    /// of them read.
    EscUtf8 { expected: u8, seen: u8 },
    /// After `ESC O`: one more byte ends the SS3 key.
    Ss3,
    /// After a `[` that followed an ESC flushed by the timeout: the next
    /// byte tells whether a mouse report was cut after its ESC.
    EscRecovery,
    /// After a flushed ESC and `[<`: the rest of an SGR mouse report.
    EscLessMouse,
    /// After a flushed ESC and `[M`: the three bytes of an X10 mouse report.
    EscLessX10Mouse,
    /// After `ESC [`: parameter bytes up to the final byte.
    Csi,
    /// After `ESC [ M`: the three payload bytes of an X10 mouse report.
    CsiX10Mouse { read: u8 },
    /// A cut bracketed-paste start marker (`ESC [`, `ESC [2`, `ESC [20`,
    /// `ESC [200`) held past the timeout for a read starting with its rest
    /// plus more bytes (upstream PR #2046).
    CsiPasteStartDeferred,
    /// A CSI recovered after a confirmed Kitty read-end Escape; never decodes
    /// as a second key (upstream PR #2046).
    KittyRecoveredCsi,
    /// A Kitty graphics APC reply (`_G<key>=...`) recovered after a confirmed
    /// Kitty read-end Escape (upstream PR #2046).
    KittyRecoveredApc { saw_esc: bool },
    /// After `ESC [ <`: an SGR mouse report in field `part` (0 to 2);
    /// `has_digit` when that field holds a digit.
    CsiSgrMouse { part: u8, has_digit: bool },
    /// An SGR mouse report held past the timeout until a byte that can
    /// continue it, or any other byte, arrives.
    CsiSgrMouseDeferred { part: u8, has_digit: bool },
    /// After `ESC [` and a numeric first parameter and `;`.
    CsiParametric(ParametricCsi),
    /// A parametric unit the timeout left waiting, because a flag in the
    /// protocol context says the rest of a reply may still come.
    CsiParametricDeferred(ParametricCsi),
    /// After `ESC [ ?`: the parameters of a private reply.
    CsiPrivateReply(PrivateReplyCsi),
    /// A private reply the timeout left waiting, because the protocol
    /// context says the rest of it may still come.
    CsiPrivateReplyDeferred(PrivateReplyCsi),
    /// Inside an OSC, DCS or APC string reply of `protocol`; `saw_esc` when
    /// the last byte read was ESC, so an `ESC \` split over pushes still
    /// ends it.
    StringReply {
        protocol: StdinResponseProtocol,
        saw_esc: bool,
    },
}

/// What a state method tells the scan loop.
pub(super) enum Step {
    /// Scan again from the current position and state.
    Continue,
    /// Stop scanning until more bytes arrive.
    Return,
}

impl StdinParser {
    /// Turns every complete unit in the pending bytes into an event:
    /// upstream `scanPending`.
    ///
    /// Every pass advances the cursor, consumes a unit, returns, or changes
    /// state ahead of an advance, so `3 * (pending length + 1)` passes are
    /// enough.
    pub(super) fn scan_pending(&mut self) {
        let bound = 4 * (self.pending.len() + 1);
        for pass in 0..=bound {
            debug_assert!(pass < bound, "scan_pending passed its bound of {bound}");
            // The body of a paste goes to `consume_paste_bytes`, not here.
            if self.paste.is_some() {
                return;
            }
            let len = self.pending.len();
            if self.state == ScanState::Ground && self.cursor >= len {
                self.pending.clear();
                self.cursor = 0;
                self.unit_start = 0;
                self.pending_since = None;
                self.force_flush = false;
                return;
            }

            let byte = self.pending.view().get(self.cursor).copied();
            let step = match self.state {
                ScanState::Ground => self.scan_ground(byte),
                ScanState::Utf8 { expected, seen } => self.scan_utf8(byte, expected, seen),
                ScanState::Esc => self.scan_esc(byte),
                ScanState::EscEsc => self.scan_esc_esc(byte),
                ScanState::EscEscCsi => self.scan_esc_esc_csi(byte),
                ScanState::EscUtf8 { expected, seen } => self.scan_esc_utf8(byte, expected, seen),
                ScanState::Ss3 => self.scan_ss3(byte),
                ScanState::EscRecovery => self.scan_esc_recovery(byte),
                ScanState::EscLessMouse => self.scan_esc_less_mouse(byte),
                ScanState::EscLessX10Mouse => self.scan_esc_less_x10_mouse(byte),
                ScanState::Csi => self.scan_csi(byte),
                ScanState::CsiX10Mouse { read } => self.scan_csi_x10_mouse(byte, read),
                ScanState::CsiPasteStartDeferred => self.scan_csi_paste_start_deferred(byte),
                ScanState::KittyRecoveredCsi => self.scan_kitty_recovered_csi(byte),
                ScanState::KittyRecoveredApc { saw_esc } => {
                    self.scan_kitty_recovered_apc(byte, saw_esc)
                }
                ScanState::CsiSgrMouse { part, has_digit } => {
                    self.scan_csi_sgr_mouse(byte, part, has_digit)
                }
                ScanState::CsiSgrMouseDeferred { part, has_digit } => {
                    self.scan_csi_sgr_mouse_deferred(byte, part, has_digit)
                }
                ScanState::CsiParametric(csi) => self.scan_csi_parametric(byte, csi),
                ScanState::CsiParametricDeferred(csi) => {
                    self.scan_csi_parametric_deferred(byte, csi)
                }
                ScanState::CsiPrivateReply(reply) => self.scan_csi_private_reply(byte, reply),
                ScanState::CsiPrivateReplyDeferred(reply) => {
                    self.scan_csi_private_reply_deferred(byte, reply)
                }
                ScanState::StringReply { protocol, saw_esc } => self.scan_string(
                    byte,
                    protocol,
                    protocol == StdinResponseProtocol::Osc,
                    saw_esc,
                ),
            };
            if matches!(step, Step::Return) {
                return;
            }
        }
    }

    /// The `ground` state: the first byte of a unit.
    fn scan_ground(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            return Step::Return;
        };
        self.unit_start = self.cursor;

        // After confirmed Kitty keyboard mode emitted a lone read-end Escape,
        // only a CSI that such a terminal sends (or a Kitty graphics APC reply)
        // joins the next read; typed text such as "OA", "[a", or "Please"
        // stays typed (upstream PR #2046).
        if self.just_flushed_kitty_esc {
            self.just_flushed_kitty_esc = false;
            let rest = self.pending.view().get(self.cursor..).unwrap_or_default();
            if byte == b'['
                && let Some(&next) = rest.get(1)
                && is_kitty_recovered_csi_lead(next)
            {
                self.cursor += 1;
                self.state = ScanState::KittyRecoveredCsi;
                return Step::Continue;
            } else if byte == b'_' && is_kitty_graphics_apc_prefix(rest) {
                self.cursor += 1;
                self.state = ScanState::KittyRecoveredApc { saw_esc: false };
                return Step::Continue;
            }
        }

        // After the timeout flushed a lone ESC, a `[` may start the rest of a
        // mouse report that arrived late. Any other byte clears the flag and
        // scans as usual.
        if self.just_flushed_esc {
            if byte == b'[' {
                self.just_flushed_esc = false;
                self.cursor += 1;
                self.state = ScanState::EscRecovery;
                return Step::Continue;
            }
            self.just_flushed_esc = false;
        }

        if byte == ESC {
            self.cursor += 1;
            self.state = ScanState::Esc;
            return Step::Continue;
        }

        if byte < 0x80 {
            let unit = [byte];
            self.emit_key_or_response(StdinResponseProtocol::Unknown, &unit);
            self.consume_prefix(self.cursor + 1);
            return Step::Continue;
        }

        // Not a UTF-8 lead: a legacy high byte. The last byte waits for more
        // input or the timeout.
        let expected = utf8_sequence_length(byte);
        if expected == 0 {
            if !self.force_flush && self.cursor + 1 == self.pending.len() {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_legacy_high_byte(byte);
            self.consume_prefix(self.cursor + 1);
            return Step::Continue;
        }

        self.cursor += 1;
        self.state = ScanState::Utf8 { expected, seen: 1 };
        Step::Continue
    }

    /// The `utf8` state: the continuation bytes of a character.
    fn scan_utf8(&mut self, byte: Option<u8>, expected: u8, seen: u8) -> Step {
        let lead = self.pending.view().get(self.unit_start).copied();
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            return self.end_utf8_at_lead(lead);
        };

        // Not a continuation byte: the lead is a legacy high byte and the
        // scan restarts after it.
        if !lead.is_some_and(|lead| utf8_continues(lead, seen, byte)) {
            return self.end_utf8_at_lead(lead);
        }

        let next_seen = seen + 1;
        self.cursor += 1;
        if next_seen < expected {
            self.state = ScanState::Utf8 {
                expected,
                seen: next_seen,
            };
            return Step::Continue;
        }

        let unit = self
            .pending
            .view()
            .get(self.unit_start..self.cursor)
            .map_or_default(<[u8]>::to_vec);
        self.emit_key_or_response(StdinResponseProtocol::Unknown, &unit);
        self.state = ScanState::Ground;
        self.consume_prefix(self.cursor);
        Step::Continue
    }

    /// Emits the lead byte of an unfinished character as a legacy high byte
    /// and scans again from the byte after it.
    fn end_utf8_at_lead(&mut self, lead: Option<u8>) -> Step {
        if let Some(lead) = lead {
            self.emit_legacy_high_byte(lead);
        }
        self.state = ScanState::Ground;
        self.consume_prefix(self.unit_start + 1);
        Step::Continue
    }
}

impl StdinParser {
    /// The `esc` state: the byte after an ESC.
    fn scan_esc(&mut self, byte: Option<u8>) -> Step {
        let context = self.protocol_context();
        let instant_escape = context.kitty_keyboard_confirmed && !context.expect_escape_prefix;
        let single_esc = self.cursor == self.unit_start + 1
            && self.pending.view().get(self.unit_start) == Some(&ESC);

        let Some(byte) = byte else {
            if !(self.force_flush || (instant_escape && single_esc)) {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_unit_key_or_response();
            self.just_flushed_esc = single_esc && !instant_escape;
            self.just_flushed_kitty_esc = single_esc && instant_escape;
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        };

        match byte {
            b'[' => {
                self.cursor += 1;
                self.state = ScanState::Csi;
            }
            b'O' => {
                self.cursor += 1;
                self.state = ScanState::Ss3;
            }
            b']' => self.enter_string(StdinResponseProtocol::Osc),
            b'P' => self.enter_string(StdinResponseProtocol::Dcs),
            b'_' => self.enter_string(StdinResponseProtocol::Apc),
            // Once Kitty keyboard push is confirmed without opt-in escape-prefix
            // grouping, a raw ESC followed by a non-sequence byte emits Escape
            // immediately and scans the following byte on its own (GH #66).
            _ if instant_escape && single_esc => {
                self.emit_unit_key_or_response();
                self.state = ScanState::Ground;
                self.consume_prefix(self.cursor);
            }
            // ESC ESC waits for a third byte: alone at timeout it is
            // Alt+Escape; followed by a CSI key it is Alt+key; followed by
            // anything else (mouse, paste, reply, another key, a third ESC)
            // the first ESC emits as Escape and the rest scans fresh.
            ESC => {
                self.cursor += 1;
                self.state = ScanState::EscEsc;
            }
            _ if utf8_sequence_length(byte) > 1 => {
                self.cursor += 1;
                self.state = ScanState::EscUtf8 {
                    expected: utf8_sequence_length(byte),
                    seen: 1,
                };
            }
            _ => {
                self.cursor += 1;
                self.emit_unit_key_or_response();
                self.state = ScanState::Ground;
                self.consume_prefix(self.cursor);
            }
        }
        Step::Continue
    }

    /// The `esc_esc` state: the byte after `ESC ESC`.
    fn scan_esc_esc(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_unit_key_or_response();
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        };

        if byte == b'[' {
            self.cursor += 1;
            self.state = ScanState::EscEscCsi;
            return Step::Continue;
        }

        // Anything after `ESC ESC` other than `[` means the first ESC is a
        // standalone Escape key and the second ESC begins a fresh sequence.
        self.emit_key_or_response(StdinResponseProtocol::Unknown, &[ESC]);
        self.state = ScanState::Ground;
        self.consume_prefix(self.unit_start + 1);
        Step::Continue
    }

    /// The `esc_utf8` state: continuation bytes of a multi-byte UTF-8 character
    /// following `ESC` (Alt+<non-ASCII char>).
    fn scan_esc_utf8(&mut self, byte: Option<u8>, expected: u8, seen: u8) -> Step {
        let lead = self.pending.view().get(self.unit_start + 1).copied();
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_key_or_response(StdinResponseProtocol::Unknown, &[ESC]);
            self.state = ScanState::Ground;
            self.consume_prefix(self.unit_start + 1);
            self.force_flush = true;
            return Step::Continue;
        };

        if !lead.is_some_and(|lead| utf8_continues(lead, seen, byte)) {
            self.emit_key_or_response(StdinResponseProtocol::Unknown, &[ESC]);
            self.state = ScanState::Ground;
            self.consume_prefix(self.unit_start + 1);
            return Step::Continue;
        }

        let next_seen = seen + 1;
        self.cursor += 1;
        if next_seen < expected {
            self.state = ScanState::EscUtf8 {
                expected,
                seen: next_seen,
            };
            return Step::Continue;
        }

        self.emit_unit_key_or_response();
        self.state = ScanState::Ground;
        self.consume_prefix(self.cursor);
        Step::Continue
    }

    /// The `ss3` state: the byte after `ESC O`.
    ///
    /// An SS3 unit cut by the timeout or by an ESC is a reply, not a key.
    fn scan_ss3(&mut self, byte: Option<u8>) -> Step {
        match byte {
            None if !self.force_flush => {
                self.mark_pending();
                return Step::Return;
            }
            None | Some(ESC) => self.emit_unit_opaque_response(),
            Some(_) => {
                self.cursor += 1;
                self.emit_unit_key_or_response();
            }
        }
        self.state = ScanState::Ground;
        self.consume_prefix(self.cursor);
        Step::Continue
    }

    /// The `esc_recovery` state: the byte after the `[` that followed a
    /// flushed ESC.
    ///
    /// `<` starts an SGR mouse report and `M` an X10 one; any other byte
    /// makes the `[` a key of its own.
    fn scan_esc_recovery(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_unit_key_or_response();
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        };

        match byte {
            b'<' => {
                self.cursor += 1;
                self.state = ScanState::EscLessMouse;
            }
            b'M' => {
                self.cursor += 1;
                self.state = ScanState::EscLessX10Mouse;
            }
            _ => {
                let unit = *b"[";
                self.emit_key_or_response(StdinResponseProtocol::Unknown, &unit);
                self.state = ScanState::Ground;
                self.consume_prefix(self.unit_start + 1);
            }
        }
        Step::Continue
    }

    /// The `esc_less_mouse` state: an SGR mouse report after `[<` whose ESC
    /// the timeout flushed.
    ///
    /// A valid report becomes a mouse event with the ESC put back. Bad or
    /// cut bytes become a reply, so they never become keys.
    fn scan_esc_less_mouse(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_unit_opaque_response();
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        };

        if byte.is_ascii_digit() || byte == b';' {
            self.cursor += 1;
            return Step::Continue;
        }

        if byte == b'M' || byte == b'm' {
            self.cursor += 1;
            let unit = self.unit_bytes();
            let prefixed = with_esc_prefix(&unit);
            if is_mouse_sgr_sequence(&prefixed) {
                self.emit_mouse(&prefixed, MouseEncoding::Sgr);
            } else {
                self.emit_opaque_response(StdinResponseProtocol::Unknown, &unit);
            }
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        }

        // The byte that does not fit is scanned again in the ground state.
        self.emit_unit_opaque_response();
        self.state = ScanState::Ground;
        self.consume_prefix(self.cursor);
        Step::Continue
    }

    /// The `esc_less_x10_mouse` state: the three bytes after `[M` whose ESC
    /// the timeout flushed.
    ///
    /// A whole report becomes a mouse event with the ESC put back. At the
    /// timeout or upon an interrupting `ESC`, a short report becomes a reply.
    fn scan_esc_less_x10_mouse(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_unit_opaque_response();
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        };

        if byte == ESC {
            self.emit_unit_opaque_response();
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        }

        self.cursor += 1;
        if self.cursor == self.unit_start + 5 {
            let unit = self.unit_bytes();
            self.emit_mouse(&with_esc_prefix(&unit), MouseEncoding::X10);
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
        }
        Step::Continue
    }

    fn enter_string(&mut self, protocol: StdinResponseProtocol) {
        self.cursor += 1;
        self.state = ScanState::StringReply {
            protocol,
            saw_esc: false,
        };
    }

    /// The `osc`, `dcs` and `apc` states: the body of a string reply.
    ///
    /// `ESC \` ends every string reply; BEL ends it when `bel_ends` (OSC
    /// only). The 8-bit terminator 0x9C is not accepted, as upstream: it is
    /// also a UTF-8 continuation byte (`Ü` is C3 9C), so a reply whose text
    /// holds such a character would end early and leak the rest as keys.
    ///
    /// At the timeout, or when an `ESC` inside the body is followed by a byte
    /// other than `\`, the held prefix is emitted as an `unknown` reply and
    /// scanning resumes from the interrupting `ESC` or the next read.
    fn scan_string(
        &mut self,
        byte: Option<u8>,
        protocol: StdinResponseProtocol,
        bel_ends: bool,
        saw_esc: bool,
    ) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.emit_unit_opaque_response();
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        };

        if saw_esc {
            if byte == b'\\' {
                return self.end_string(protocol);
            }
            // A non-ST escape interrupts the string before the ESC and
            // rescans starting at that ESC (issue 044).
            let end = self.cursor.saturating_sub(1);
            let unit = self
                .pending
                .view()
                .get(self.unit_start..end)
                .map_or_default(<[u8]>::to_vec);
            self.emit_opaque_response(StdinResponseProtocol::Unknown, &unit);
            self.state = ScanState::Ground;
            self.consume_prefix(end);
            return Step::Continue;
        }

        if bel_ends && byte == BEL {
            return self.end_string(protocol);
        }

        self.cursor += 1;
        if byte == ESC {
            self.state = ScanState::StringReply {
                protocol,
                saw_esc: true,
            };
        }
        Step::Continue
    }

    /// Emits the string reply that ends with the byte at the cursor.
    fn end_string(&mut self, protocol: StdinResponseProtocol) -> Step {
        self.cursor += 1;
        let unit = self.unit_bytes();
        self.emit_opaque_response(protocol, &unit);
        self.state = ScanState::Ground;
        self.consume_prefix(self.cursor);
        Step::Continue
    }

    /// A CSI recovered after a confirmed Kitty read-end Escape; completes as
    /// paste start, SGR mouse, or CSI response (never a second key).
    fn scan_kitty_recovered_csi(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            if self.force_flush {
                let context = self.protocol_context();
                if context.kitty_keyboard_confirmed && !context.expect_escape_prefix {
                    self.pending_since = None;
                    self.force_flush = false;
                    return Step::Return;
                }
                return self.abort_kitty_recovered_csi();
            }
            self.mark_pending();
            return Step::Return;
        };

        if byte == ESC {
            return self.abort_kitty_recovered_csi();
        }

        if (0x40..=0x7E).contains(&byte) {
            self.cursor += 1;
            let unit = self.unit_bytes();
            let prefixed = with_esc_prefix(&unit);
            if prefixed == super::stdin_paste::PASTE_START {
                self.paste = Some(super::stdin_paste::PasteCollector::default());
            } else if is_mouse_sgr_sequence(&prefixed) {
                self.emit_mouse(&prefixed, MouseEncoding::Sgr);
            } else {
                self.emit_opaque_response(StdinResponseProtocol::Csi, &prefixed);
            }
            self.state = ScanState::Ground;
            self.consume_prefix(self.cursor);
            return Step::Continue;
        }

        if (0x20..=0x3F).contains(&byte) {
            self.cursor += 1;
            return Step::Continue;
        }

        self.abort_kitty_recovered_csi()
    }

    fn abort_kitty_recovered_csi(&mut self) -> Step {
        let unit = self.unit_bytes();
        if let Some((&introducer, tail)) = unit.split_first() {
            self.emit_key_or_response(StdinResponseProtocol::Unknown, &[introducer]);
            if !tail.is_empty() {
                self.emit_opaque_response(StdinResponseProtocol::Unknown, tail);
            }
        }
        self.state = ScanState::Ground;
        self.consume_prefix(self.cursor);
        Step::Continue
    }

    /// A Kitty graphics APC reply (`_G<key>=...`) recovered after a confirmed
    /// Kitty read-end Escape; reinstates its leading ESC on completion.
    fn scan_kitty_recovered_apc(&mut self, byte: Option<u8>, saw_esc: bool) -> Step {
        let Some(byte) = byte else {
            if self.force_flush {
                self.pending_since = None;
                self.force_flush = false;
            } else {
                self.mark_pending();
            }
            return Step::Return;
        };

        if saw_esc {
            if byte == b'\\' {
                self.cursor += 1;
                let unit = self.unit_bytes();
                self.emit_opaque_response(StdinResponseProtocol::Apc, &with_esc_prefix(&unit));
                self.state = ScanState::Ground;
                self.consume_prefix(self.cursor);
                return Step::Continue;
            }
            self.state = ScanState::KittyRecoveredApc { saw_esc: false };
            return Step::Continue;
        }

        self.cursor += 1;
        if byte == ESC {
            self.state = ScanState::KittyRecoveredApc { saw_esc: true };
        }
        Step::Continue
    }

    /// The bytes of the unit being scanned, up to the cursor.
    fn unit_bytes(&self) -> Vec<u8> {
        self.pending
            .view()
            .get(self.unit_start..self.cursor)
            .map_or_default(<[u8]>::to_vec)
    }

    fn emit_unit_key_or_response(&mut self) {
        let unit = self.unit_bytes();
        self.emit_key_or_response(StdinResponseProtocol::Unknown, &unit);
    }

    fn emit_unit_opaque_response(&mut self) {
        let unit = self.unit_bytes();
        self.emit_opaque_response(StdinResponseProtocol::Unknown, &unit);
    }
}

/// `bytes` with an ESC in front: upstream `withEscPrefix`.
fn with_esc_prefix(bytes: &[u8]) -> Vec<u8> {
    let mut prefixed = Vec::with_capacity(bytes.len() + 1);
    prefixed.push(ESC);
    prefixed.extend_from_slice(bytes);
    prefixed
}

/// First byte after `[` that begins a CSI a confirmed-Kitty terminal sends
/// (SGR mouse `<`, digits, `?`, `>`, or key/focus letters `ABCDEFHIOPQS`;
/// upstream PR #2046).
const fn is_kitty_recovered_csi_lead(byte: u8) -> bool {
    matches!(
        byte,
        b'<' | b'0'..=b'9'
            | b'?'
            | b'>'
            | b'A'..=b'F'
            | b'H'
            | b'I'
            | b'O'
            | b'P'
            | b'Q'
            | b'S'
    )
}

/// Whether `bytes` begins with `_G<key>=`, a Kitty graphics reply prefix
/// (upstream PR #2046). Typed text like `_GitHub\r` returns `false`.
fn is_kitty_graphics_apc_prefix(bytes: &[u8]) -> bool {
    let Some(rest) = bytes.strip_prefix(b"_G") else {
        return false;
    };
    let key_len = rest
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    key_len > 0 && rest.get(key_len) == Some(&b'=')
}

//! The CSI states of the stdin parser's scanner (`stdin-parser.ts` in
//! `src/lib/` of `anomalyco/opentui`, core).
//!
//! The branch order inside each state stays as upstream.

use super::stdin_csi_rules::{
    ESC, ParametricCsi, PrivateReplyCsi, can_complete_deferred_parametric_csi,
    can_complete_deferred_private_reply_csi, can_defer_parametric_csi, can_defer_private_reply_csi,
    classify_parametric_csi_protocol, is_mouse_sgr_sequence, is_rxvt_dollar_csi,
    parse_kitty_first_field_codepoint, parse_positive_decimal_prefix,
    parse_pre_semicolon_parametric_csi,
};
use super::stdin_parser::StdinParser;
use super::stdin_paste::{PASTE_START, PasteCollector};
use super::stdin_scan::{ScanState, Step};
use super::stdin_types::{MouseEncoding, StdinResponseProtocol};

impl StdinParser {
    /// The `csi` state: the bytes after `ESC [` up to the final byte.
    pub(super) fn scan_csi(&mut self, byte: Option<u8>) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            // A cut bracketed-paste start (`ESC [`, `ESC [2`, `ESC [20`,
            // `ESC [200`) stays deferred past the timeout so a paste whose
            // marker was split arrives whole (upstream PR #2046).
            if self.is_paste_start_prefix() {
                self.state = ScanState::CsiPasteStartDeferred;
                self.pending_since = None;
                self.force_flush = false;
                return Step::Return;
            }
            // A Kitty CSI u key (or pending CPR/pixel reply) cut before its
            // first `;` stays waiting instead of flushing (upstream PR #2207).
            let ctx = self.protocol_context();
            let params = self
                .pending
                .view()
                .get(self.unit_start.saturating_add(2)..self.cursor)
                .unwrap_or_default();
            if let Some(csi) =
                parse_pre_semicolon_parametric_csi(params, ctx.kitty_keyboard_enabled)
                && can_defer_parametric_csi(csi, ctx)
            {
                self.state = ScanState::CsiParametricDeferred(csi);
                self.pending_since = None;
                self.force_flush = false;
                return Step::Return;
            }
            return self.end_unit_opaque(self.cursor);
        };

        // A new ESC cuts the unit short: the bytes before it are one reply,
        // and the scan restarts at the new ESC.
        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        // X10 mouse: `ESC [ M` and three payload bytes (button, x, y). Only an
        // `M` right after `ESC [` starts a report; a later `M` is a final byte.
        if byte == b'M' && self.cursor == self.unit_start + 2 {
            self.cursor += 1;
            self.state = ScanState::CsiX10Mouse { read: 0 };
            return Step::Continue;
        }

        if byte == b'$' {
            let candidate_end = self.cursor + 1;
            let candidate = self.unit_bytes_to(candidate_end);
            if is_rxvt_dollar_csi(&candidate) {
                self.emit_key_or_response(StdinResponseProtocol::Csi, &candidate);
                return self.finish_unit(candidate_end);
            }
            if !self.force_flush && candidate_end >= self.pending.len() {
                self.mark_pending();
                return Step::Return;
            }
        }

        // SGR mouse: `ESC [ <` starts a report.
        if byte == b'<' && self.cursor == self.unit_start + 2 {
            self.cursor += 1;
            self.state = ScanState::CsiSgrMouse {
                part: 0,
                has_digit: false,
            };
            return Step::Continue;
        }

        // Some terminals send `ESC [ [ A` to `E`, `ESC [ [ 5 ~` and
        // `ESC [ [ 6 ~`: a second `[` right after `ESC [` is not a final byte.
        if byte == b'[' && self.cursor == self.unit_start + 2 {
            self.cursor += 1;
            return Step::Continue;
        }

        // A private reply: `ESC [ ?` right after `ESC [`.
        if byte == b'?' && self.cursor == self.unit_start + 2 {
            self.cursor += 1;
            self.state = ScanState::CsiPrivateReply(PrivateReplyCsi::default());
            return Step::Continue;
        }

        // A numeric first parameter and `;` start a parametric unit. With
        // the kitty keyboard on, a first field like `97:65` counts too.
        if byte == b';' {
            let first_param = self.unit_bytes_to(self.cursor);
            let first_param = first_param.get(2..).unwrap_or_default();
            let first_param_value = parse_positive_decimal_prefix(first_param).or_else(|| {
                self.protocol_context()
                    .kitty_keyboard_enabled
                    .then(|| parse_kitty_first_field_codepoint(first_param))
                    .flatten()
            });
            if first_param_value.is_some() {
                self.cursor += 1;
                self.state = ScanState::CsiParametric(ParametricCsi {
                    semicolons: 1,
                    segments: 1,
                    has_digit: false,
                    first_param_value,
                });
                return Step::Continue;
            }
        }

        if (0x40..=0x7E).contains(&byte) {
            let end = self.cursor + 1;
            let unit = self.unit_bytes_to(end);
            // The paste start marker: the bytes after it are paste body.
            if unit == PASTE_START {
                self.paste = Some(PasteCollector::default());
                return self.finish_unit(end);
            }
            if is_mouse_sgr_sequence(&unit) {
                self.emit_mouse(&unit, MouseEncoding::Sgr);
            } else {
                self.emit_key_or_response(StdinResponseProtocol::Csi, &unit);
            }
            return self.finish_unit(end);
        }

        self.cursor += 1;
        Step::Continue
    }

    /// The `esc_esc_csi` state: scanning a CSI after `ESC ESC [`.
    ///
    /// If the inner CSI decodes to a recognized key (for example `ESC ESC [ A`
    /// for Alt+Up or `ESC ESC [ 1 ; 5 A` for Ctrl+Alt+Up), the whole sequence
    /// emits as one meta-modified key. If the inner CSI is a mouse report,
    /// paste start, terminal reply, unrecognized CSI, or cut short by another
    /// `ESC` or timeout, the first `ESC` emits as a standalone Escape key and
    /// scanning restarts at the second `ESC` (issue 044).
    pub(super) fn scan_esc_esc_csi(&mut self, byte: Option<u8>) -> Step {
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

        if byte == ESC {
            return self.split_leading_esc();
        }

        // SGR mouse, X10 mouse, private replies, and secondary DA replies can
        // never be Alt+CSI keys; split immediately so the inner CSI scans
        // normally without buffering mouse or reply payloads.
        if self.cursor == self.unit_start + 3 && matches!(byte, b'<' | b'M' | b'?' | b'>') {
            return self.split_leading_esc();
        }

        if self.cursor == self.unit_start + 3 && byte == b'[' {
            self.cursor += 1;
            return Step::Continue;
        }

        if byte == b'$' {
            let candidate_end = self.cursor + 1;
            let full = self.unit_bytes_to(candidate_end);
            let inner = full.get(1..).unwrap_or_default();
            if is_rxvt_dollar_csi(inner) && self.is_recognized_csi_key(&full) {
                self.emit_key_or_response(StdinResponseProtocol::Csi, &full);
                return self.finish_unit(candidate_end);
            }
            if !self.force_flush && candidate_end >= self.pending.len() {
                self.mark_pending();
                return Step::Return;
            }
            return self.split_leading_esc();
        }

        if (0x40..=0x7E).contains(&byte) {
            let end = self.cursor + 1;
            let full = self.unit_bytes_to(end);
            let inner = full.get(1..).unwrap_or_default();
            if inner != PASTE_START
                && !is_mouse_sgr_sequence(inner)
                && self.is_recognized_csi_key(&full)
            {
                self.emit_key_or_response(StdinResponseProtocol::Csi, &full);
                return self.finish_unit(end);
            }
            return self.split_leading_esc();
        }

        if (0x20..=0x3F).contains(&byte) {
            self.cursor += 1;
            return Step::Continue;
        }

        self.split_leading_esc()
    }

    /// Emits the leading `ESC` at `unit_start` as an Escape key and restarts
    /// scanning at `unit_start + 1`.
    fn split_leading_esc(&mut self) -> Step {
        self.emit_key_or_response(StdinResponseProtocol::Unknown, &[ESC]);
        self.state = ScanState::Ground;
        self.consume_prefix(self.unit_start + 1);
        Step::Continue
    }

    /// The `csi_x10_mouse` state: the three payload bytes after `ESC [ M`.
    ///
    /// An `ESC` inside the payload cuts the report short and restarts scanning
    /// at that `ESC` (issue 044). At the timeout a short report emits as an
    /// unknown reply.
    pub(super) fn scan_csi_x10_mouse(&mut self, byte: Option<u8>, read: u8) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            return self.end_unit_opaque(self.cursor);
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        self.cursor += 1;
        let next_read = read + 1;
        if next_read < 3 {
            self.state = ScanState::CsiX10Mouse { read: next_read };
            return Step::Continue;
        }

        let unit = self.unit_bytes_to(self.cursor);
        self.emit_mouse(&unit, MouseEncoding::X10);
        self.finish_unit(self.cursor)
    }

    /// Whether the current CSI unit is a proper prefix of [`PASTE_START`]
    /// (`ESC [`, `ESC [2`, `ESC [20`, or `ESC [200`) that owes no Escape key.
    fn is_paste_start_prefix(&self) -> bool {
        let Some(unit) = self.pending.view().get(self.unit_start..self.cursor) else {
            return false;
        };
        unit.len() >= 2 && unit.len() < PASTE_START.len() && PASTE_START.starts_with(unit)
    }

    /// The `csi_paste_start_deferred` state: a cut paste start held past the
    /// timeout. [`StdinParser::push`] resumes it into `Csi` when the next read
    /// begins with the rest of [`PASTE_START`] and more bytes; anything else
    /// flushes the held prefix as an unknown response.
    pub(super) fn scan_csi_paste_start_deferred(&mut self, byte: Option<u8>) -> Step {
        let Some(_byte) = byte else {
            self.pending_since = None;
            self.force_flush = false;
            return Step::Return;
        };
        self.end_unit_opaque(self.cursor)
    }

    /// The `csi_sgr_mouse` state: the fields of an SGR mouse report after
    /// `ESC [ <`.
    ///
    /// At the timeout the report is not flushed: it moves to the deferred
    /// state and waits for the next push, as upstream. A byte this state
    /// does not take hands the unit back to `csi`.
    pub(super) fn scan_csi_sgr_mouse(
        &mut self,
        byte: Option<u8>,
        part: u8,
        has_digit: bool,
    ) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            self.state = ScanState::CsiSgrMouseDeferred { part, has_digit };
            self.pending_since = None;
            self.force_flush = false;
            return Step::Return;
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        if byte.is_ascii_digit() {
            self.cursor += 1;
            self.state = ScanState::CsiSgrMouse {
                part,
                has_digit: true,
            };
            return Step::Continue;
        }

        if byte == b';' && has_digit && part < 2 {
            self.cursor += 1;
            self.state = ScanState::CsiSgrMouse {
                part: part + 1,
                has_digit: false,
            };
            return Step::Continue;
        }

        if (0x40..=0x7E).contains(&byte) {
            let end = self.cursor + 1;
            let unit = self.unit_bytes_to(end);
            if is_mouse_sgr_sequence(&unit) {
                self.emit_mouse(&unit, MouseEncoding::Sgr);
            } else {
                self.emit_key_or_response(StdinResponseProtocol::Csi, &unit);
            }
            return self.finish_unit(end);
        }

        self.state = ScanState::Csi;
        Step::Continue
    }

    /// The `csi_sgr_mouse_deferred` state: an SGR mouse report held past
    /// the timeout.
    ///
    /// Digits, `;`, `M` and `m` resume the report; ESC or any other byte
    /// ends the held bytes as a reply of protocol unknown.
    pub(super) fn scan_csi_sgr_mouse_deferred(
        &mut self,
        byte: Option<u8>,
        part: u8,
        has_digit: bool,
    ) -> Step {
        let Some(byte) = byte else {
            self.pending_since = None;
            self.force_flush = false;
            return Step::Return;
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        if byte.is_ascii_digit() || matches!(byte, b';' | b'M' | b'm') {
            self.state = ScanState::CsiSgrMouse { part, has_digit };
            return Step::Continue;
        }

        self.end_unit_opaque(self.cursor)
    }

    /// The `csi_parametric` state: the parameters after the first `;`.
    ///
    /// A byte this state does not take hands the unit back to `csi`.
    pub(super) fn scan_csi_parametric(&mut self, byte: Option<u8>, csi: ParametricCsi) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            // A flag in the context says the rest of a reply may still come:
            // the unit waits with no timeout instead of being emitted.
            if can_defer_parametric_csi(csi, self.protocol_context()) {
                self.state = ScanState::CsiParametricDeferred(csi);
                self.pending_since = None;
                self.force_flush = false;
                return Step::Return;
            }
            return self.end_unit_opaque(self.cursor);
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        if byte.is_ascii_digit() {
            self.cursor += 1;
            let first_param_value = if csi.semicolons == 0 && csi.segments == 1 {
                csi.first_param_value.map(|value| {
                    value
                        .saturating_mul(10)
                        .saturating_add(u32::from(byte - b'0'))
                })
            } else {
                csi.first_param_value
            };
            self.state = ScanState::CsiParametric(ParametricCsi {
                has_digit: true,
                first_param_value,
                ..csi
            });
            return Step::Continue;
        }

        if byte == b':'
            && csi.has_digit
            && csi.segments < 3
            && (csi.semicolons > 0 || self.protocol_context().kitty_keyboard_enabled)
        {
            self.cursor += 1;
            self.state = ScanState::CsiParametric(ParametricCsi {
                segments: csi.segments + 1,
                has_digit: false,
                ..csi
            });
            return Step::Continue;
        }

        if byte == b';' && csi.semicolons < 2 {
            self.cursor += 1;
            self.state = ScanState::CsiParametric(ParametricCsi {
                semicolons: csi.semicolons + 1,
                segments: 1,
                has_digit: false,
                ..csi
            });
            return Step::Continue;
        }

        if (0x40..=0x7E).contains(&byte) {
            let end = self.cursor + 1;
            let protocol = classify_parametric_csi_protocol(csi, byte);
            let unit = self.unit_bytes_to(end);
            self.emit_key_or_response(protocol, &unit);
            return self.finish_unit(end);
        }

        self.state = ScanState::Csi;
        Step::Continue
    }

    /// The `csi_parametric_deferred` state: a parametric unit the timeout
    /// left waiting. A parameter byte, or a final byte that completes the
    /// reply a flag waits for, resumes it; any other byte ends it.
    pub(super) fn scan_csi_parametric_deferred(
        &mut self,
        byte: Option<u8>,
        csi: ParametricCsi,
    ) -> Step {
        let Some(byte) = byte else {
            self.pending_since = None;
            self.force_flush = false;
            return Step::Return;
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        if byte.is_ascii_digit()
            || (byte == b':'
                && (csi.semicolons > 0 || self.protocol_context().kitty_keyboard_enabled))
            || byte == b';'
            || can_complete_deferred_parametric_csi(csi, byte, self.protocol_context())
        {
            self.state = ScanState::CsiParametric(csi);
            return Step::Continue;
        }

        self.end_unit_opaque(self.cursor)
    }

    /// The `csi_private_reply` state: the parameters of a private reply
    /// after `ESC [ ?`, such as `ESC [ ? 62 ; 4 c` or `ESC [ ? 2026 ; 2 $ y`.
    ///
    /// The final byte ends the unit as a reply, never a key. A byte this
    /// state does not take hands the unit back to `csi`.
    pub(super) fn scan_csi_private_reply(
        &mut self,
        byte: Option<u8>,
        reply: PrivateReplyCsi,
    ) -> Step {
        let Some(byte) = byte else {
            if !self.force_flush {
                self.mark_pending();
                return Step::Return;
            }
            // The application waits for private replies: the unit waits with
            // no timeout instead of being emitted.
            if can_defer_private_reply_csi(self.protocol_context()) {
                self.state = ScanState::CsiPrivateReplyDeferred(reply);
                self.pending_since = None;
                self.force_flush = false;
                return Step::Return;
            }
            return self.end_unit_opaque(self.cursor);
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        if byte.is_ascii_digit() {
            self.cursor += 1;
            self.state = ScanState::CsiPrivateReply(PrivateReplyCsi {
                has_digit: true,
                ..reply
            });
            return Step::Continue;
        }

        if byte == b';' {
            self.cursor += 1;
            self.state = ScanState::CsiPrivateReply(PrivateReplyCsi {
                semicolons: reply.semicolons.saturating_add(1),
                has_digit: false,
                saw_dollar: false,
            });
            return Step::Continue;
        }

        if byte == b'$' && reply.has_digit && !reply.saw_dollar {
            self.cursor += 1;
            self.state = ScanState::CsiPrivateReply(PrivateReplyCsi {
                saw_dollar: true,
                ..reply
            });
            return Step::Continue;
        }

        if (0x40..=0x7E).contains(&byte) {
            let end = self.cursor + 1;
            let unit = self.unit_bytes_to(end);
            self.emit_opaque_response(StdinResponseProtocol::Csi, &unit);
            return self.finish_unit(end);
        }

        self.state = ScanState::Csi;
        Step::Continue
    }

    /// The `csi_private_reply_deferred` state: a private reply the timeout
    /// left waiting. A parameter byte, or a final byte that completes the
    /// reply, resumes it; any other byte ends it.
    pub(super) fn scan_csi_private_reply_deferred(
        &mut self,
        byte: Option<u8>,
        reply: PrivateReplyCsi,
    ) -> Step {
        let Some(byte) = byte else {
            self.pending_since = None;
            self.force_flush = false;
            return Step::Return;
        };

        if byte == ESC {
            return self.end_unit_opaque(self.cursor);
        }

        if byte.is_ascii_digit()
            || byte == b';'
            || byte == b'$'
            || can_complete_deferred_private_reply_csi(reply, byte, self.protocol_context())
        {
            self.state = ScanState::CsiPrivateReply(reply);
            return Step::Continue;
        }

        self.end_unit_opaque(self.cursor)
    }

    /// The bytes of the unit being scanned, up to `end`.
    fn unit_bytes_to(&self, end: usize) -> Vec<u8> {
        self.pending
            .view()
            .get(self.unit_start..end)
            .map_or_default(<[u8]>::to_vec)
    }

    /// Queues the unit up to `end` as a reply of protocol unknown and
    /// returns to the ground state.
    pub(super) fn end_unit_opaque(&mut self, end: usize) -> Step {
        let unit = self.unit_bytes_to(end);
        self.emit_opaque_response(StdinResponseProtocol::Unknown, &unit);
        self.finish_unit(end)
    }

    /// Drops the unit up to `end` and returns to the ground state.
    fn finish_unit(&mut self, end: usize) -> Step {
        self.state = ScanState::Ground;
        self.consume_prefix(end);
        Step::Continue
    }
}

#[cfg(test)]
#[path = "stdin_parser_csi_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "stdin_parser_recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
#[path = "stdin_parser_reply_tests.rs"]
mod reply_tests;

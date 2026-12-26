//! The stdin parser: upstream `StdinParser` from `stdin-parser.ts` in
//! `src/lib/` of `anomalyco/opentui` (core).
//!
//! Bytes from stdin go in through [`StdinParser::push`]; complete units come
//! out as [`StdinEvent`]s through [`StdinParser::read`] or
//! [`StdinParser::drain`]. The scanner is in `stdin_scan.rs`.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt;
use std::time::Instant;

use super::buffer::InputBuffer;
use super::event::Event;
use super::keyboard::{KeyCode, KeyEvent, KeyModifiers};
use super::parse_keypress::{ParseKeypressOptions, ParsedKey, parse_keypress};
use super::parse_mouse::{
    MouseEventType, RawMouseEvent, RawMouseModifiers, RawScrollDirection, RawScrollInfo,
};
use super::parser::{InputParser, ParseError};
use super::stdin_csi_rules::{
    can_defer_parametric_csi, can_defer_private_reply_csi, can_still_be_pixel_resolution_prefix,
    parse_pre_semicolon_parametric_csi,
};
use super::stdin_paste::{PASTE_START, PasteCollector, index_of_bytes, skip_front};
use super::stdin_scan::ScanState;
use super::stdin_types::{
    MouseEncoding, StdinEvent, StdinParserContextPatch, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
};

/// Bytes held while a unit is incomplete: upstream `ByteQueue`.
///
/// Consumed bytes are skipped by a start offset, so taking one unit off the
/// front does not copy the rest. The buffer is compacted when the offset
/// passes half its length.
#[derive(Debug, Default)]
pub(super) struct PendingBytes {
    bytes: Vec<u8>,
    start: usize,
}

impl PendingBytes {
    /// The bytes not yet consumed.
    pub(super) fn view(&self) -> &[u8] {
        &self.bytes[self.start..]
    }

    /// Number of bytes not yet consumed.
    pub(super) fn len(&self) -> usize {
        self.bytes.len() - self.start
    }

    fn append(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
    }

    /// Drops the first `n` bytes not yet consumed.
    fn consume(&mut self, n: usize) {
        debug_assert!(n <= self.len(), "consume past the pending bytes");
        self.start += n.min(self.len());
        if self.start == self.bytes.len() {
            self.clear();
        } else if self.start > self.bytes.len() / 2 {
            self.bytes.drain(..self.start);
            self.start = 0;
        }
    }

    pub(super) fn clear(&mut self) {
        const MAX_RETAINED_BYTES: usize = 64 * 1024;
        if self.bytes.capacity() > MAX_RETAINED_BYTES {
            self.bytes = Vec::new();
        } else {
            self.bytes.clear();
        }
        self.start = 0;
    }

    /// Removes and returns the bytes not yet consumed.
    fn take(&mut self) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.bytes);
        bytes.drain(..self.start);
        self.start = 0;
        bytes
    }
}

/// The rest of a string reply whose head the pending bound flushed: its
/// bytes are dropped up to its terminator (written exception, see
/// [`StdinParser::drop_tail`]).
#[derive(Clone, Copy, Debug)]
struct TailDrop {
    /// BEL ends the reply (OSC only).
    bel_ends: bool,
    /// The last byte seen was ESC, so a `\` ends the reply.
    saw_esc: bool,
    /// When the head was flushed; the timeout after it ends the drop.
    since: Instant,
}

/// Splits terminal input into keys, mouse reports, pastes and replies:
/// upstream `StdinParser`.
pub struct StdinParser {
    options: StdinParserOptions,
    pub(super) pending: PendingBytes,
    pub(super) events: VecDeque<StdinEvent>,
    pub(super) state: ScanState,
    /// Scan position within the pending bytes.
    pub(super) cursor: usize,
    /// Start of the unit being scanned within the pending bytes.
    pub(super) unit_start: usize,
    /// When the incomplete unit was last left waiting; `None` when nothing
    /// waits.
    pub(super) pending_since: Option<Instant>,
    /// Set by the timeout: the next scan emits the incomplete unit as final.
    pub(super) force_flush: bool,
    /// Set when the timeout flushed a lone ESC: upstream `justFlushedEsc`.
    pub(super) just_flushed_esc: bool,
    /// Set when confirmed Kitty keyboard mode emitted a read-end lone ESC
    /// without a timeout (upstream PR #2046).
    pub(super) just_flushed_kitty_esc: bool,
    /// Bitmask of buttons `0..=2` currently held across SGR and X10 reports.
    mouse_pressed: u8,
    /// The paste being read; `Some` while in paste mode, where every byte
    /// goes to [`consume_paste_bytes`](Self::consume_paste_bytes).
    pub(super) paste: Option<PasteCollector>,
    /// Set while the rest of an overflowed string reply is dropped.
    dropping: Option<TailDrop>,
}

impl fmt::Debug for StdinParser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StdinParser")
            .field("options", &self.options)
            .field("pending", &self.pending.len())
            .field("events", &self.events.len())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl StdinParser {
    /// Creates a parser with `options`.
    #[must_use]
    pub fn new(options: StdinParserOptions) -> Self {
        Self {
            options,
            pending: PendingBytes::default(),
            events: VecDeque::new(),
            state: ScanState::Ground,
            cursor: 0,
            unit_start: 0,
            pending_since: None,
            force_flush: false,
            just_flushed_esc: false,
            just_flushed_kitty_esc: false,
            mouse_pressed: 0,
            paste: None,
            dropping: None,
        }
    }

    /// Adds bytes read from stdin and queues every unit they complete.
    ///
    /// An empty `data` does nothing. Upstream emits an empty key for it;
    /// this port does not (written exception).
    pub fn push(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        // A new batch never extends a unit whose timeout already fired.
        if self.force_flush {
            self.scan_pending();
        }
        // Every pass takes bytes from `remainder` or the pending store, or
        // leaves `remainder` empty; no two passes in a row do neither.
        let bound = 2 * (data.len() + self.pending.len() + 1);
        let mut remainder: Cow<'_, [u8]> = Cow::Borrowed(data);
        for pass in 0..=bound {
            debug_assert!(pass < bound, "push passed its bound of {bound}");
            if remainder.is_empty() {
                return;
            }
            if self.dropping.is_some() {
                let used = self.drop_tail(&remainder);
                remainder = skip_front(remainder, used);
                continue;
            }
            if self.paste.is_some() {
                let used = self.consume_paste_bytes(&remainder);
                remainder = skip_front(remainder, used);
                continue;
            }

            // A deferred paste start continues into a read that begins with the
            // rest of its marker and more bytes (upstream PR #2046); when the
            // read is only a prefix of the remaining marker, the cut prefix is
            // held and flushed so those bytes are typed; otherwise a Kitty key
            // or pending reply cut on the same prefix may continue (PR #2207).
            if self.state == ScanState::CsiPasteStartDeferred {
                let held_len = self.cursor.saturating_sub(self.unit_start);
                let rest = PASTE_START.get(held_len..).unwrap_or_default();
                if !rest.is_empty() && remainder.len() > rest.len() && remainder.starts_with(rest) {
                    self.state = ScanState::Csi;
                } else if !rest.is_empty() && rest.starts_with(&remainder) {
                    self.end_unit_opaque(self.cursor);
                } else if self.can_continue_paste_prefix_as_csi(&remainder) {
                    self.state = ScanState::Csi;
                } else {
                    self.end_unit_opaque(self.cursor);
                }
            }

            // In the ground state with nothing pending, append only through
            // a paste start marker, so the paste body skips the pending store.
            let append_end = if self.state == ScanState::Ground && self.pending.len() == 0 {
                index_of_bytes(&remainder, PASTE_START)
                    .map_or(remainder.len(), |start| start + PASTE_START.len())
            } else {
                remainder.len()
            };
            self.pending
                .append(remainder.get(..append_end).unwrap_or_default());
            remainder = skip_front(remainder, append_end);
            self.scan_pending();

            if self.paste.is_some() && self.pending.len() > 0 {
                // Only a whole append leaves bytes after the start marker.
                debug_assert!(remainder.is_empty(), "bytes left after a whole append");
                let taken = self.take_pending_bytes();
                let used = self.consume_paste_bytes(&taken);
                remainder = Cow::Owned(taken.get(used..).unwrap_or_default().to_vec());
            }

            // Upstream scans again after the flush and checks for a paste;
            // with nothing pending neither can do anything.
            if self.paste.is_none()
                && self.pending.len() > self.options.effective_max_pending_bytes()
            {
                self.flush_pending_overflow();
            }
        }
    }

    /// Takes the next queued event, or `None` when the queue is empty.
    ///
    /// When the queue is empty after [`flush_timeout`](Self::flush_timeout)
    /// found the timeout passed, the incomplete unit is first emitted as
    /// final.
    pub fn read(&mut self) -> Option<StdinEvent> {
        if self.events.is_empty() && self.force_flush {
            self.scan_pending();
        }
        self.events.pop_front()
    }

    /// Passes every queued event to `on_event` in order, then the events of
    /// a forced flush, as [`read`](Self::read) gives them.
    pub fn drain(&mut self, mut on_event: impl FnMut(StdinEvent)) {
        // A forced flush emits at most one event per pending byte.
        let bound = self.events.len() + self.pending.len() + 1;
        for _ in 0..bound {
            let Some(event) = self.read() else {
                return;
            };
            on_event(event);
        }
    }

    /// [`flush_timeout_at`](Self::flush_timeout_at) with the time of the
    /// clock in the options: upstream `flushTimeout()`.
    pub fn flush_timeout(&mut self) {
        let now = self.options.clock.now();
        self.flush_timeout_at(now);
    }

    /// Marks the incomplete unit for a forced flush when the timeout has
    /// passed by `now`: upstream `flushTimeout(now)`.
    ///
    /// Nothing is emitted here; the next [`read`](Self::read) or
    /// [`drain`](Self::drain) emits the unit. A `now` earlier than the time
    /// the unit was left waiting does nothing.
    ///
    /// The drop of an overflowed string reply ends when `now` is at least
    /// the timeout after the flush of its head.
    pub fn flush_timeout_at(&mut self, now: Instant) {
        if let Some(tail) = self.dropping
            && now
                .checked_duration_since(tail.since)
                .is_some_and(|waited| waited >= self.options.effective_timeout())
        {
            self.dropping = None;
        }
        if let Some(since) = self.pending_since {
            match now.checked_duration_since(since) {
                Some(waited) if waited >= self.options.effective_timeout() => {}
                _ => return,
            }
        }
        self.try_force_flush();
    }

    /// Sets the forced flush when bytes wait: upstream `tryForceFlush`.
    fn try_force_flush(&mut self) {
        if self.paste.is_some()
            || self.pending_since.is_none()
            || self.pending.len() == 0
            || matches!(self.state, ScanState::Utf8 { .. })
        {
            return;
        }
        self.force_flush = true;
    }

    /// Drops the pending bytes, the queued events, a paste being read, the
    /// drop of an overflowed reply and the held mouse buttons, and returns to
    /// the ground state.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.events.clear();
        self.state = ScanState::Ground;
        self.cursor = 0;
        self.unit_start = 0;
        self.pending_since = None;
        self.force_flush = false;
        self.just_flushed_esc = false;
        self.just_flushed_kitty_esc = false;
        self.paste = None;
        self.dropping = None;
        self.mouse_pressed = 0;
    }

    /// Forgets the mouse buttons held, so the next motion report is a move,
    /// not a drag: upstream `resetMouseState`.
    pub fn reset_mouse_state(&mut self) {
        self.mouse_pressed = 0;
    }

    /// Sets each flag `patch` names: upstream `updateProtocolContext`.
    ///
    /// A unit left waiting by a flag the patch turns off is queued at once
    /// as a reply of protocol unknown.
    pub fn update_protocol_context(&mut self, patch: StdinParserContextPatch) {
        self.options.protocol_context.apply(patch);
        self.reconcile_deferred();
    }

    /// Whether the pixel resolution query is active and the pending bytes
    /// can still be its reply, `ESC [ 4 ; height ; width t`: upstream
    /// `hasPendingPixelResolutionResponse`.
    #[must_use]
    pub fn has_pending_pixel_resolution_response(&self) -> bool {
        self.protocol_context().pixel_resolution_query_active
            && self.pending.len() > 0
            && can_still_be_pixel_resolution_prefix(self.pending.view())
    }

    /// Ends a waiting unit that no flag defers any more: upstream
    /// `reconcileDeferredStateWithProtocolContext`.
    fn reconcile_deferred(&mut self) {
        match self.state {
            ScanState::CsiParametricDeferred(csi)
                if !can_defer_parametric_csi(csi, self.protocol_context()) =>
            {
                self.end_unit_opaque(self.cursor);
            }
            ScanState::CsiPrivateReplyDeferred(_)
                if !can_defer_private_reply_csi(self.protocol_context()) =>
            {
                self.end_unit_opaque(self.cursor);
            }
            _ => {}
        }
    }

    /// Whether a single CSI sequence `raw` (starting with `ESC [`) decodes to a
    /// recognized key in the current parser configuration.
    pub(super) fn is_recognized_csi_key(&self, raw: &[u8]) -> bool {
        if parse_f3_csi_key(raw, self.protocol_context()).is_some() {
            return true;
        }
        let options =
            ParseKeypressOptions::default().with_kitty_keyboard(self.options.use_kitty_keyboard);
        parse_keypress(raw, &options).is_some_and(|parsed| !parsed.name.is_empty())
    }

    /// Queues `raw` as a key when [`parse_keypress`] reads one, else as a
    /// reply of `protocol`: upstream `emitKeyOrResponse`.
    pub(super) fn emit_key_or_response(&mut self, protocol: StdinResponseProtocol, raw: &[u8]) {
        if let Some((parsed, event)) = parse_f3_csi_key(raw, self.protocol_context()) {
            self.events.push_back(StdinEvent::Key {
                raw: raw.to_vec(),
                parsed,
                event,
            });
            return;
        }
        let options =
            ParseKeypressOptions::default().with_kitty_keyboard(self.options.use_kitty_keyboard);
        let is_csi = raw.starts_with(b"\x1b[") || raw.starts_with(b"\x1b\x1b[");
        let event = parse_keypress(raw, &options)
            .filter(|parsed| !(is_csi && parsed.name.is_empty()))
            .map_or_else(
                || StdinEvent::Response {
                    protocol,
                    sequence: raw.to_vec(),
                },
                |parsed| StdinEvent::Key {
                    raw: raw.to_vec(),
                    parsed,
                    event: key_event_for(raw),
                },
            );
        self.events.push_back(event);
    }

    /// Queues a byte in 0x80..=0xFF that does not start a UTF-8 character:
    /// upstream `emitLegacyHighByte`.
    ///
    /// [`parse_keypress`] reads one such byte as ESC plus the byte less 128,
    /// a meta key, so this is [`emit_key_or_response`](Self::emit_key_or_response)
    /// on the byte alone.
    pub(super) fn emit_legacy_high_byte(&mut self, byte: u8) {
        self.emit_key_or_response(StdinResponseProtocol::Unknown, &[byte]);
    }

    /// Queues the mouse report `raw`, or a reply of protocol unknown when
    /// it does not decode to a valid mouse event: upstream `emitMouse`.
    pub(super) fn emit_mouse(&mut self, raw: &[u8], encoding: MouseEncoding) {
        let Some(event) = self.decode_stdin_mouse(raw, encoding) else {
            self.emit_opaque_response(StdinResponseProtocol::Unknown, raw);
            return;
        };
        self.events.push_back(StdinEvent::Mouse {
            raw: raw.to_vec(),
            encoding,
            event,
        });
    }

    /// Decodes a complete SGR or X10 mouse report according to upstream's
    /// native parser rules.
    fn decode_stdin_mouse(&mut self, raw: &[u8], encoding: MouseEncoding) -> Option<RawMouseEvent> {
        match encoding {
            MouseEncoding::Sgr => self.decode_sgr_mouse(raw),
            MouseEncoding::X10 => self.decode_x10_mouse(raw),
        }
    }

    fn decode_sgr_mouse(&mut self, raw: &[u8]) -> Option<RawMouseEvent> {
        let [0x1B, b'[', b'<', body @ .., last] = raw else {
            return None;
        };
        let is_release = match last {
            b'M' => false,
            b'm' => true,
            _ => return None,
        };
        let text = std::str::from_utf8(body).ok()?;
        let mut parts = text.split(';');
        let cb: u32 = parts.next()?.parse().ok()?;
        let x: u32 = parts.next()?.parse().ok()?;
        let y: u32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let x = i32::try_from(x.checked_sub(1)?).ok()?;
        let y = i32::try_from(y.checked_sub(1)?).ok()?;

        let modifiers = RawMouseModifiers {
            shift: cb & 4 != 0,
            alt: cb & 8 != 0,
            ctrl: cb & 16 != 0,
        };
        let motion = cb & 32 != 0;
        let scroll = cb & 64 != 0;
        let extra = cb & 128 != 0;
        let low = (cb & 3) as u8;

        if scroll && !motion {
            // Wheel events have no release; `m` with the scroll bit is a
            // stray sequence and must not clear held buttons (issue 044).
            if is_release {
                return None;
            }
            let (direction, button) = match low {
                0 => (RawScrollDirection::Up, 0),
                1 => (RawScrollDirection::Down, 1),
                2 => (RawScrollDirection::Left, 2),
                _ => (RawScrollDirection::Right, 0),
            };
            return Some(RawMouseEvent {
                event_type: MouseEventType::Scroll,
                button,
                x,
                y,
                modifiers,
                scroll: Some(RawScrollInfo {
                    direction,
                    delta: 1,
                }),
            });
        }

        if motion {
            let (event_type, button) = if scroll {
                // URxvt wheel-bit motion (`cb & 96 == 96`).
                if self.mouse_pressed != 0 {
                    (
                        MouseEventType::Drag,
                        i32::try_from(self.mouse_pressed.trailing_zeros()).unwrap_or(0),
                    )
                } else {
                    (MouseEventType::Move, 0)
                }
            } else if !extra && low == 3 {
                (MouseEventType::Move, 0)
            } else {
                (MouseEventType::Drag, sgr_button_number(extra, low))
            };
            return Some(RawMouseEvent {
                event_type,
                button,
                x,
                y,
                modifiers,
                scroll: None,
            });
        }

        let (event_type, button) = if is_release || (!extra && low == 3) {
            if !extra && low == 3 {
                (MouseEventType::Up, self.release_lowest_pressed_button())
            } else {
                if !extra && low < 3 {
                    self.mouse_pressed &= !(1 << low);
                }
                (MouseEventType::Up, sgr_button_number(extra, low))
            }
        } else {
            if !extra && low < 3 {
                self.mouse_pressed |= 1 << low;
            }
            (MouseEventType::Down, sgr_button_number(extra, low))
        };

        Some(RawMouseEvent {
            event_type,
            button,
            x,
            y,
            modifiers,
            scroll: None,
        })
    }

    fn release_lowest_pressed_button(&mut self) -> i32 {
        if self.mouse_pressed == 0 {
            return 0;
        }
        let lowest = u8::try_from(self.mouse_pressed.trailing_zeros()).unwrap_or(0);
        self.mouse_pressed &= !(1 << lowest);
        i32::from(lowest)
    }

    fn decode_x10_mouse(&mut self, raw: &[u8]) -> Option<RawMouseEvent> {
        let [0x1B, b'[', b'M', cb_raw, cx_raw, cy_raw] = *raw else {
            return None;
        };
        let cb = cb_raw.checked_sub(32)?;
        // X10 coordinates wrap modulo 256 so byte 0 decodes as column/row 223.
        let x = i32::from(cx_raw.wrapping_sub(33));
        let y = i32::from(cy_raw.wrapping_sub(33));
        let modifiers = RawMouseModifiers {
            shift: cb & 4 != 0,
            alt: cb & 8 != 0,
            ctrl: cb & 16 != 0,
        };
        let low = cb & 3;
        let motion = cb & 32 != 0;
        let scroll = cb & 64 != 0;

        if scroll {
            let direction = match low {
                0 => RawScrollDirection::Up,
                1 => RawScrollDirection::Down,
                2 => RawScrollDirection::Left,
                _ => RawScrollDirection::Right,
            };
            return Some(RawMouseEvent {
                event_type: MouseEventType::Scroll,
                button: 0,
                x,
                y,
                modifiers,
                scroll: Some(RawScrollInfo {
                    direction,
                    delta: 1,
                }),
            });
        }

        if motion {
            let (event_type, button) = if low == 3 {
                (MouseEventType::Move, 0)
            } else {
                (MouseEventType::Drag, i32::from(low))
            };
            return Some(RawMouseEvent {
                event_type,
                button,
                x,
                y,
                modifiers,
                scroll: None,
            });
        }

        let (event_type, button) = if low == 3 {
            (MouseEventType::Up, self.release_lowest_pressed_button())
        } else {
            self.mouse_pressed |= 1 << low;
            (MouseEventType::Down, i32::from(low))
        };

        Some(RawMouseEvent {
            event_type,
            button,
            x,
            y,
            modifiers,
            scroll: None,
        })
    }

    /// Queues `raw` as a reply of `protocol` without reading it as a key:
    /// upstream `emitOpaqueResponse`.
    pub(super) fn emit_opaque_response(&mut self, protocol: StdinResponseProtocol, raw: &[u8]) {
        self.events.push_back(StdinEvent::Response {
            protocol,
            sequence: raw.to_vec(),
        });
    }

    /// Drops the first `end_exclusive` pending bytes, a finished unit, and
    /// rewinds the scan position: upstream `consumePrefix`.
    pub(super) fn consume_prefix(&mut self, end_exclusive: usize) {
        self.pending.consume(end_exclusive);
        self.cursor = 0;
        self.unit_start = 0;
        self.pending_since = None;
        self.force_flush = false;
    }

    /// Removes every pending byte, for the paste just started: upstream
    /// `takePendingBytes`.
    fn take_pending_bytes(&mut self) -> Vec<u8> {
        let bytes = self.pending.take();
        self.cursor = 0;
        self.unit_start = 0;
        self.pending_since = None;
        self.force_flush = false;
        bytes
    }

    /// Queues every held byte as one reply of protocol unknown and returns to
    /// the ground state: upstream `flushPendingOverflow`.
    ///
    /// When the held bytes are the head of an OSC, DCS or APC reply, the rest
    /// of that reply is then dropped up to its terminator (written
    /// exception): upstream scans it as keys.
    fn flush_pending_overflow(&mut self) {
        if self.pending.len() == 0 {
            return;
        }
        let held = self.pending.take();
        self.emit_opaque_response(StdinResponseProtocol::Unknown, &held);
        match self.state {
            ScanState::StringReply { protocol, .. } => {
                self.dropping = Some(TailDrop {
                    bel_ends: protocol == StdinResponseProtocol::Osc,
                    saw_esc: held.last() == Some(&0x1B),
                    since: self.options.clock.now(),
                });
            }
            ScanState::KittyRecoveredApc { .. } => {
                self.dropping = Some(TailDrop {
                    bel_ends: false,
                    saw_esc: held.last() == Some(&0x1B),
                    since: self.options.clock.now(),
                });
            }
            _ => {}
        }
        self.cursor = 0;
        self.unit_start = 0;
        self.pending_since = None;
        self.force_flush = false;
        self.state = ScanState::Ground;
    }

    /// Drops `bytes` up to and including the terminator of the reply whose
    /// head the pending bound flushed, and returns how many it dropped.
    ///
    /// `ESC \` ends any string reply and BEL an OSC. The 8-bit terminator
    /// 0x9C does not end the drop: it is also a UTF-8 byte, so text in the
    /// reply would end it early and the rest would become keys. Without the
    /// terminator every byte is dropped and the drop goes on, `saw_esc`
    /// included. Only a terminal sends these replies, so their bytes must
    /// never become keys.
    fn drop_tail(&mut self, bytes: &[u8]) -> usize {
        let Some(mut tail) = self.dropping else {
            return 0;
        };
        for (index, &byte) in bytes.iter().enumerate() {
            let after_esc = std::mem::replace(&mut tail.saw_esc, byte == 0x1B);
            if (after_esc && byte == b'\\') || (tail.bel_ends && byte == 0x07) {
                self.dropping = None;
                return index + 1;
            }
        }
        self.dropping = Some(tail);
        bytes.len()
    }

    /// Records when the incomplete unit was left waiting, for the timeout:
    /// upstream `markPending`.
    pub(super) fn mark_pending(&mut self) {
        self.pending_since = Some(self.options.clock.now());
    }

    /// Whether a deferred paste-start prefix (`ESC [`, `ESC [2`, `ESC [20`,
    /// `ESC [200`) may continue into `remainder` as a Kitty CSI u key or a
    /// pending parametric reply (upstream PR #2207).
    fn can_continue_paste_prefix_as_csi(&self, remainder: &[u8]) -> bool {
        let Some(&first) = remainder.first() else {
            return false;
        };
        let params = self
            .pending
            .view()
            .get(self.unit_start.saturating_add(2)..self.cursor)
            .unwrap_or_default();
        let ctx = self.protocol_context();
        if ctx.kitty_keyboard_enabled {
            if params.is_empty() {
                return first.is_ascii_digit() && remainder.len() >= 2;
            }
            return first.is_ascii_digit() || matches!(first, b':' | b';' | b'u');
        }
        if !params.is_empty()
            && let Some(csi) = parse_pre_semicolon_parametric_csi(params, false)
            && can_defer_parametric_csi(csi, ctx)
        {
            return first.is_ascii_digit() || first == b';';
        }
        false
    }

    /// The protocol state the terminal is in: upstream `protocolContext`.
    pub(super) fn protocol_context(&self) -> StdinParserProtocolContext {
        self.options.protocol_context
    }
}

const fn sgr_button_number(extra: bool, low: u8) -> i32 {
    if extra { 8 + low as i32 } else { low as i32 }
}

/// Parses legacy F3 CSI forms that overlap with cursor position reports:
/// bare `CSI R` (issue 197, legacy mode only) and xterm modified
/// `CSI 1 ; mod R` (issue 196, legacy mode with no CPR pending and
/// `2..=16`), plus their `ESC`-prefixed forms.
fn parse_f3_csi_key(
    raw: &[u8],
    context: StdinParserProtocolContext,
) -> Option<(ParsedKey, Option<KeyEvent>)> {
    if context.kitty_keyboard_enabled {
        return None;
    }
    let (double_esc, inner) = raw
        .strip_prefix(b"\x1b\x1b[")
        .map(|rest| (true, rest))
        .or_else(|| raw.strip_prefix(b"\x1b[").map(|rest| (false, rest)))?;
    let params = inner.strip_suffix(b"R")?;
    let modifier_field: Option<u64> = if params.is_empty() {
        // Bare `CSI R` is F3 in legacy keyboard mode even while CPR is pending.
        None
    } else {
        if context.explicit_width_cpr_active || context.startup_cursor_cpr_active {
            return None;
        }
        let mod_bytes = params.strip_prefix(b"1;")?;
        if mod_bytes.is_empty() || !mod_bytes.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let value = mod_bytes.iter().fold(0_u64, |acc, &digit| {
            acc.saturating_mul(10)
                .saturating_add(u64::from(digit - b'0'))
        });
        if !(2..=16).contains(&value) {
            return None;
        }
        Some(value)
    };

    let text = String::from_utf8_lossy(raw);
    let mut parsed = ParsedKey::unknown(&text);
    "f3".clone_into(&mut parsed.name);
    parsed.code = Some("[R".to_owned());
    let bits = modifier_field.map_or(0_u32, |field| field.wrapping_sub(1) as u32);
    parsed.shift = bits & 1 != 0;
    parsed.meta = double_esc || (bits & 2 != 0);
    parsed.option = double_esc || (bits & 2 != 0);
    parsed.ctrl = bits & 4 != 0;
    parsed.super_key = Some(bits & 8 != 0);
    parsed.hyper = Some(bits & 16 != 0);

    let mut mods = KeyModifiers::empty();
    if parsed.shift {
        mods |= KeyModifiers::SHIFT;
    }
    if parsed.option {
        mods |= KeyModifiers::ALT;
    }
    if parsed.ctrl {
        mods |= KeyModifiers::CTRL;
    }
    if parsed.super_key == Some(true) {
        mods |= KeyModifiers::SUPER;
    }
    if parsed.hyper == Some(true) {
        mods |= KeyModifiers::HYPER;
    }
    Some((parsed, Some(KeyEvent::new(KeyCode::F(3), mods))))
}

/// What [`InputParser`] reads from `bytes`: one key that takes every byte,
/// else `None`.
fn key_event_for(bytes: &[u8]) -> Option<KeyEvent> {
    match InputParser::new().parse(bytes) {
        Ok((Event::Key(key), used)) if used == bytes.len() => Some(key),
        // A held unit is a key only by the timeout rule of `InputBuffer`
        // (a lone ESC, or ESC ESC), which takes every byte.
        Err(ParseError::Incomplete) => {
            let mut parser = InputParser::new();
            let mut buffer = InputBuffer::new();
            let mut events = buffer.feed(bytes, &mut parser);
            events.extend(buffer.feed(&[], &mut parser));
            match events.as_slice() {
                [Event::Key(key)] => Some(*key),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "stdin_parser_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "stdin_parser_string_tests.rs"]
mod string_tests;

//! Cross-read accumulation for [`InputParser`].
//!
//! A terminal sequence can arrive split across two reads, and the parser
//! reports [`ParseError::Incomplete`] until the rest arrives. [`InputBuffer`]
//! owns the carry-over bytes so callers stop hand-rolling the same
//! accumulate/parse/drain loop.

use crate::input::event::Event;
use crate::input::keyboard::{KeyCode, KeyEvent, KeyModifiers};
use crate::input::parser::{InputParser, ParseError};

/// Accumulates bytes across reads and turns them into parsed [`Event`]s.
///
/// # The retry contract
///
/// A partial escape sequence — for example a lone `ESC` or an unterminated
/// CSI sequence — is held in the buffer across calls to
/// [`feed`](Self::feed) rather than discarded. It is resolved either by the
/// next feed that supplies the rest of the sequence, or by a timeout feed
/// (an empty `app_bytes` slice, paired with
/// [`Renderer::ingest`](crate::Renderer::ingest) on the caller's read-timeout
/// path) that forces the terminal layer to release whatever it is holding.
/// On a timeout feed, a held lone `ESC` is the Escape key, since no sequence
/// followed it; any other held partial sequence stays held.
///
/// # Overlong sequences
///
/// A CSI longer than 256 bytes or a DCS or OSC longer than 64 KiB, the parser's
/// limits, is dropped, so it cannot hold back the events after it. The drop
/// runs through the sequence's end: a CSI final byte (0x40 to 0x7E), `ESC \`
/// for a DCS, or `BEL` / `ESC \` for an OSC. When the end has not arrived yet,
/// later bytes are dropped until it does, or until a timeout feed. Dropped
/// bytes never become events. Upstream instead hands the held bytes over as one
/// unknown reply and reads what follows as keys.
#[derive(Clone, Debug, Default)]
pub struct InputBuffer {
    pending: Vec<u8>,
    /// Set while the rest of an overlong sequence is dropped.
    dropping: Option<OverlongDrop>,
    paste_overflows: usize,
}

/// The overlong sequence being dropped, and what ends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverlongDrop {
    /// A CSI, which ends at its final byte.
    Csi,
    /// A DCS, which ends at `ESC \`. `saw_esc` keeps an ESC whose `\` comes
    /// in the next feed.
    Dcs { saw_esc: bool },
    /// An OSC, which ends at `BEL` (`0x07`) or `ESC \`. `saw_esc` keeps an ESC
    /// whose `\` comes in the next feed.
    Osc { saw_esc: bool },
}

impl OverlongDrop {
    /// Returns the index just past the end of the sequence in `bytes`, or the
    /// state to carry into the next feed when the end is not there.
    fn end_in(self, bytes: &[u8]) -> Result<usize, Self> {
        match self {
            Self::Csi => bytes
                .iter()
                .position(|byte| (0x40..=0x7e).contains(byte))
                .map(|index| index + 1)
                .ok_or(self),
            Self::Dcs { mut saw_esc } => {
                for (index, &byte) in bytes.iter().enumerate() {
                    if saw_esc && byte == b'\\' {
                        return Ok(index + 1);
                    }
                    saw_esc = byte == 0x1b;
                }
                Err(Self::Dcs { saw_esc })
            }
            Self::Osc { mut saw_esc } => {
                for (index, &byte) in bytes.iter().enumerate() {
                    if (saw_esc && byte == b'\\') || byte == 0x07 {
                        return Ok(index + 1);
                    }
                    saw_esc = byte == 0x1b;
                }
                Err(Self::Osc { saw_esc })
            }
        }
    }
}

impl InputBuffer {
    /// Create an empty input buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub(super) fn clear_pending(&mut self) {
        self.pending.clear();
        self.dropping = None;
    }

    pub(super) fn pending_bytes(&self) -> &[u8] {
        &self.pending
    }

    /// Return and reset the number of oversized or overlong decoded pastes
    /// rejected since the last call. No discarded body bytes become keys.
    pub fn take_paste_overflows(&mut self) -> usize {
        std::mem::take(&mut self.paste_overflows)
    }

    /// Append `app_bytes` to the carried-over bytes, parse as many complete
    /// events as are available, and return them in wire order.
    ///
    /// Bytes left over after the last complete event stay in the buffer for
    /// the next call. Pass the output of
    /// [`Renderer::ingest`](crate::Renderer::ingest) (or an empty slice on a
    /// read timeout) as `app_bytes`.
    ///
    /// Complete but unrecognized sequences (such as opaque terminal replies)
    /// are stepped over and discarded. Call
    /// [`feed_with_unrecognized`](Self::feed_with_unrecognized) when those
    /// sequences are also needed.
    pub fn feed(&mut self, app_bytes: &[u8], parser: &mut InputParser) -> Vec<Event> {
        self.feed_inner(app_bytes, parser, None)
    }

    /// Append `app_bytes` to the carried-over bytes, parse all complete events,
    /// and collect every complete sequence that [`InputParser::parse`] reported
    /// as [`ParseError::UnrecognizedSequence`].
    ///
    /// Shares the parsing loop with [`feed`](Self::feed) so callers can observe
    /// opaque terminal replies (such as DA1, cursor position reports, Kitty
    /// flags replies, and OSC 10/11 replies) alongside normal input events in
    /// the same stream without losing either.
    #[must_use]
    pub fn feed_with_unrecognized(
        &mut self,
        app_bytes: &[u8],
        parser: &mut InputParser,
    ) -> (Vec<Event>, Vec<Vec<u8>>) {
        let mut unrecognized = Vec::new();
        let events = self.feed_inner(app_bytes, parser, Some(&mut unrecognized));
        (events, unrecognized)
    }

    fn feed_inner(
        &mut self,
        app_bytes: &[u8],
        parser: &mut InputParser,
        mut unrecognized: Option<&mut Vec<Vec<u8>>>,
    ) -> Vec<Event> {
        self.pending.extend_from_slice(app_bytes);

        let mut events = Vec::new();
        let mut offset = 0usize;
        if let Some(drop) = self.dropping {
            match drop.end_in(&self.pending) {
                Ok(end) => {
                    offset = end;
                    self.dropping = None;
                }
                Err(state) => {
                    offset = self.pending.len();
                    self.dropping = Some(state);
                }
            }
        }
        // A timeout ends the drop: the terminal stopped sending, so the next
        // byte is new input even if it looks like the end of the sequence.
        if app_bytes.is_empty() {
            self.dropping = None;
        }
        while offset < self.pending.len() {
            if parser.is_pasting() {
                // Earlier bytes already belong to the parser. Pass disjoint
                // chunks, including when a start marker occurs in the body.
                let discarding = parser.is_discarding_paste();
                let (result, used) = parser.parse_paste_chunk(&self.pending[offset..]);
                offset += used;
                match result {
                    Ok(event) if !discarding => events.push(event),
                    Err(ParseError::PasteBufferOverflow) => {
                        self.paste_overflows = self.paste_overflows.saturating_add(1);
                    }
                    _ => {}
                }
                continue;
            }
            match parser.parse(&self.pending[offset..]) {
                Ok((event, used)) => {
                    if used == 0 {
                        // A zero-advance parse would loop forever; treat it
                        // like an incomplete sequence and wait for more bytes.
                        break;
                    }
                    offset += used;
                    events.push(event);
                }
                // Need more bytes: hold the partial sequence in `pending` for
                // the next feed. Skipping here would eat the first byte of a
                // real escape sequence split across reads.
                Err(ParseError::Incomplete) if parser.is_pasting() => {
                    offset = self.pending.len();
                }
                Err(ParseError::Incomplete | ParseError::Empty) => break,
                // A complete but unrecognized sequence, or an invalid byte:
                // step over it and keep parsing, so one bad byte cannot wedge
                // every event behind it. Record the bytes only when the caller
                // asked for them via `feed_with_unrecognized`.
                Err(ParseError::UnrecognizedSequence(bytes)) => {
                    offset += bytes.len().max(1);
                    if let Some(sink) = unrecognized.as_mut() {
                        sink.push(bytes);
                    }
                }
                Err(ParseError::InvalidUtf8) => {
                    offset += 1;
                }
                // An overlong CSI, DCS, or OSC: drop it through its end when
                // the end is here, else drop everything held and the rest as it
                // comes.
                Err(ParseError::SequenceTooLong) => {
                    let held = &self.pending[offset..];
                    let drop = match held.get(1) {
                        Some(&b'P') => OverlongDrop::Dcs { saw_esc: false },
                        Some(&b']') => OverlongDrop::Osc { saw_esc: false },
                        _ => OverlongDrop::Csi,
                    };
                    match drop.end_in(held.get(2..).unwrap_or_default()) {
                        Ok(end) => offset += 2 + end,
                        Err(state) => {
                            offset = self.pending.len();
                            self.dropping = Some(state);
                        }
                    }
                }
                // An oversized bracketed paste: either the parser entered
                // discard mode (consuming all held bytes so later reads scan
                // for `ESC[201~`) or the end marker was already in `pending`
                // and we skip straight past `ESC[201~` so following input
                // parses normally without wedging.
                Err(ParseError::PasteBufferOverflow) => {
                    self.paste_overflows = self.paste_overflows.saturating_add(1);
                    if parser.is_discarding_paste() {
                        offset = self.pending.len();
                    } else {
                        const PASTE_END: &[u8] = b"\x1b[201~";
                        let held = &self.pending[offset..];
                        if let Some(pos) = held
                            .windows(PASTE_END.len())
                            .position(|window| window == PASTE_END)
                        {
                            offset += pos + PASTE_END.len();
                        } else {
                            offset = self.pending.len();
                        }
                    }
                }
                // The parser only rejects the dimensions after seeing the
                // final `t`. Holding this complete CSI would block every key
                // behind it and let pending input grow without a bound.
                Err(ParseError::InvalidResizeFormat) => {
                    let held = &self.pending[offset..];
                    let used = held
                        .iter()
                        .position(|&b| b == b't')
                        .map_or(held.len(), |i| i + 1);
                    if let Some(sink) = unrecognized.as_mut() {
                        sink.push(held[..used].to_vec());
                    }
                    offset += used;
                }
            }
        }
        // A timeout with only a lone ESC held: nothing followed it, so it is
        // the Escape key. A paste in progress has no timeout.
        if app_bytes.is_empty() && self.pending[offset..] == [0x1b] && !parser.is_pasting() {
            offset += 1;
            events.push(KeyEvent::key(KeyCode::Esc).into());
        }
        // A timeout with only "ESC ESC" held is Alt+Escape, as upstream
        // reports it.
        if app_bytes.is_empty() && self.pending[offset..] == [0x1b, 0x1b] && !parser.is_pasting() {
            offset += 2;
            events.push(KeyEvent::new(KeyCode::Esc, KeyModifiers::ALT).into());
        }
        self.pending.drain(..offset);
        if self.pending.is_empty() && self.pending.capacity() > 64 * 1024 {
            self.pending = Vec::new();
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::keyboard::KeyCode;
    use crate::terminal::{ColorScheme, MouseButton, MouseEvent};

    fn key_bytes(c: char) -> Vec<u8> {
        c.to_string().into_bytes()
    }

    fn arrow_up_bytes() -> Vec<u8> {
        b"\x1b[A".to_vec()
    }

    #[test]
    fn complete_sequence_in_one_feed_yields_the_event() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();

        let events = buffer.feed(&arrow_up_bytes(), &mut parser);

        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::Key(key) => assert_eq!(key.code, KeyCode::Up),
            other => panic!("expected a key event, got {other:?}"),
        }
    }

    #[test]
    fn sequence_split_across_two_feeds_yields_one_event_after_the_second() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let bytes = arrow_up_bytes();
        let (first_half, second_half) = bytes.split_at(2);
        assert_eq!(first_half, b"\x1b[");

        let events = buffer.feed(first_half, &mut parser);
        assert!(
            events.is_empty(),
            "a partial sequence must not yield an event yet"
        );

        let events = buffer.feed(second_half, &mut parser);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::Key(key) => assert_eq!(key.code, KeyCode::Up),
            other => panic!("expected a key event, got {other:?}"),
        }
    }

    #[test]
    fn timeout_feed_on_empty_buffer_drains_and_yields_nothing() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();

        let events = buffer.feed(&[], &mut parser);

        assert_eq!(events, Vec::new());
        assert_eq!(buffer.pending, Vec::<u8>::new());
        assert_eq!(buffer.dropping, None);

        // Subsequent input after an idle timeout still parses normally.
        let after = buffer.feed(b"a", &mut parser);
        assert_eq!(after, vec![Event::Key(KeyEvent::char('a'))]);
        assert_ne!(after, events);

        // Contrast: a timeout feed with a lone ESC held flushes Escape and drains pending.
        let held = buffer.feed(b"\x1b", &mut parser);
        assert_eq!(held, Vec::new());
        assert_eq!(buffer.pending, vec![0x1b]);
        let flushed = buffer.feed(&[], &mut parser);
        assert_eq!(flushed, vec![Event::Key(KeyEvent::key(KeyCode::Esc))]);
        assert_eq!(buffer.pending, Vec::<u8>::new());
        assert_ne!(flushed, events);
    }

    #[test]
    fn two_complete_sequences_in_one_feed_yield_two_events_in_order() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let mut bytes = key_bytes('a');
        bytes.extend_from_slice(&key_bytes('b'));

        let events = buffer.feed(&bytes, &mut parser);

        assert_eq!(events.len(), 2);
        match (&events[0], &events[1]) {
            (Event::Key(first), Event::Key(second)) => {
                assert_eq!(first.code, KeyCode::Char('a'));
                assert_eq!(second.code, KeyCode::Char('b'));
            }
            other => panic!("expected two key events, got {other:?}"),
        }
    }
    #[test]
    fn an_unrecognized_byte_does_not_wedge_later_events() {
        // A lone unparseable byte must be stepped over so a following real
        // key still surfaces; a genuinely incomplete sequence must NOT be
        // skipped (that is the split-read case, covered elsewhere).
        let mut buf = InputBuffer::new();
        let mut parser = InputParser::new();
        // 0xFF is invalid UTF-8; 'a' follows.
        let events = buf.feed(&[0xFF, b'a'], &mut parser);
        assert!(
            events.iter().any(|e| matches!(
                e,
                Event::Key(k) if k.code == KeyCode::Char('a')
            )),
            "a real key after a bad byte must still be delivered"
        );
    }

    /// `ESC [` followed by `count` parameter bytes `1`, with no final byte.
    fn csi_head(count: usize) -> Vec<u8> {
        let mut bytes = b"\x1b[".to_vec();
        bytes.extend(std::iter::repeat_n(b'1', count));
        bytes
    }

    fn chars(text: &str) -> Vec<Event> {
        text.chars().map(|c| KeyEvent::char(c).into()).collect()
    }

    //  a CSI past MAX_CSI_LENGTH is dropped through
    // its final byte, and the keys after it arrive, in this feed and later.
    #[test]
    fn overlong_csi_is_dropped_and_the_next_key_arrives() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let mut bytes = csi_head(300);
        bytes.extend_from_slice(b"ma");

        assert_eq!(buffer.feed(&bytes, &mut parser), chars("a"));
        assert_eq!(buffer.feed(b"b", &mut parser), chars("b"));
    }

    // ppqytb P2: when the final byte arrives in a later feed, the rest of the
    // sequence is dropped too and never becomes keys.
    #[test]
    fn overlong_csi_split_across_feeds_drops_its_tail() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let mut tail = vec![b'2'; 40];
        tail.extend_from_slice(b"mc");

        assert_eq!(buffer.feed(&csi_head(300), &mut parser), chars(""));
        assert_eq!(buffer.feed(&tail, &mut parser), chars("c"));
    }

    // ppqytb P3: a timeout feed ends the drop of an unterminated CSI, so the
    // next byte is a key even though it could be a CSI final byte.
    #[test]
    fn timeout_ends_the_drop_of_an_unterminated_csi() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();

        assert_eq!(buffer.feed(&csi_head(300), &mut parser), chars(""));
        assert_eq!(buffer.feed(&[], &mut parser), chars(""));
        assert_eq!(buffer.feed(b"d", &mut parser), chars("d"));
    }

    // ppqytb P4: a DCS past MAX_DCS_LENGTH is dropped through its ST, and the
    // keys after it arrive, in this feed and later.
    #[test]
    fn overlong_dcs_is_dropped_and_the_next_key_arrives() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let mut bytes = b"\x1bP".to_vec();
        bytes.extend(std::iter::repeat_n(b'q', 65_600));
        bytes.extend_from_slice(b"\x1b\\e");

        assert_eq!(buffer.feed(&bytes, &mut parser), chars("e"));
        assert_eq!(buffer.feed(b"h", &mut parser), chars("h"));
    }

    // ppqytb P5 (guard): a long CSI within the limit is skipped as before, and
    // the keys after it are kept, in this feed and later.
    #[test]
    fn long_legal_csi_keeps_the_keys_after_it() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let mut bytes = csi_head(200);
        bytes.extend_from_slice(b"mf");

        assert_eq!(buffer.feed(&bytes, &mut parser), chars("f"));
        assert_eq!(buffer.feed(b"i", &mut parser), chars("i"));
    }

    //  byte 0x9C inside a DCS is UTF-8 text, not ST.
    // The DCS ends at `ESC \`, and only the key after it is delivered.
    #[test]
    fn dcs_with_0x9c_in_its_text_is_one_sequence() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();

        let events = buffer.feed(b"\x1bP1$r\xc3\x9cz\x1b\\g", &mut parser);

        assert_eq!(events, vec![Event::from(KeyEvent::char('g'))]);
    }

    #[test]
    fn feed_with_unrecognized_captures_opaque_replies_alongside_events() {
        // Mixed stream: normal keys, typed DSR theme-mode reply (CSI ? 997 ; 1 n),
        // opaque DSR/CSI replies (unknown theme Ps, sync-output DSR, DA1, Kitty
        // flags, CPR, unknown CSIs), and OSC 10/11 replies (BEL and ST).
        let stream: &[u8] = concat!(
            "a",
            "\x1b[?997;1n",
            "\x1b[?997;3n",
            "\x1b[?1;2c",
            "b",
            "\x1b]11;rgb:0000/0000/0000\x07",
            "\x1b[A",
            "\x1b]10;rgb:ffff/ffff/ffff\x1b\\",
            "\x1b[?2026;2n",
            "c",
        )
        .as_bytes();

        let expected_events = vec![
            Event::from(KeyEvent::char('a')),
            Event::ColorScheme(ColorScheme::Dark),
            Event::from(KeyEvent::char('b')),
            Event::from(KeyEvent::key(KeyCode::Up)),
            Event::from(KeyEvent::char('c')),
        ];
        let expected_unrecognized = vec![
            b"\x1b[?997;3n".to_vec(),
            b"\x1b[?1;2c".to_vec(),
            b"\x1b]11;rgb:0000/0000/0000\x07".to_vec(),
            b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\".to_vec(),
            b"\x1b[?2026;2n".to_vec(),
        ];

        // One-read delivery captures both typed events and opaque replies in order.
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let (events, unrecognized) = buffer.feed_with_unrecognized(stream, &mut parser);
        assert_eq!(events, expected_events);
        assert_eq!(unrecognized, expected_unrecognized);

        // Byte-by-byte delivery yields identical events and opaque replies.
        let mut split_buf = InputBuffer::new();
        let mut split_parser = InputParser::new();
        let mut split_events = Vec::new();
        let mut split_unrecognized = Vec::new();
        for &byte in stream {
            let (ev, unrec) = split_buf.feed_with_unrecognized(&[byte], &mut split_parser);
            split_events.extend(ev);
            split_unrecognized.extend(unrec);
        }
        assert_eq!(split_events, expected_events);
        assert_eq!(split_unrecognized, expected_unrecognized);

        // Negative control 1: existing `feed()` keeps returning only events.
        let mut compat_buf = InputBuffer::new();
        let mut compat_parser = InputParser::new();
        let compat_events = compat_buf.feed(stream, &mut compat_parser);
        assert_eq!(compat_events, expected_events);

        // Negative control 2: valid keystrokes and typed replies never enter `unrecognized`.
        let (valid_events, valid_unrecognized) =
            buffer.feed_with_unrecognized(b"xy\x1b[A\x1b[?997;2n", &mut parser);
        assert_eq!(
            valid_events,
            vec![
                Event::from(KeyEvent::char('x')),
                Event::from(KeyEvent::char('y')),
                Event::from(KeyEvent::key(KeyCode::Up)),
                Event::ColorScheme(ColorScheme::Light),
            ]
        );
        assert_eq!(valid_unrecognized.len(), 0);
    }

    #[test]
    fn feed_with_unrecognized_matches_issue_1623_reply_rows() {
        type Issue1623Row<'a> = (&'a [u8], Vec<Event>, Vec<Vec<u8>>);
        let rows: [Issue1623Row<'_>; 7] = [
            // Row 4: ESC + Kitty flags reply
            (
                b"\x1b\x1b[?1u",
                vec![Event::from(KeyEvent::key(KeyCode::Esc))],
                vec![b"\x1b[?1u".to_vec()],
            ),
            // Row 6: ESC + OSC 11 reply
            (
                b"\x1b\x1b]11;rgb:0000/0000/0000\x07",
                vec![Event::from(KeyEvent::key(KeyCode::Esc))],
                vec![b"\x1b]11;rgb:0000/0000/0000\x07".to_vec()],
            ),
            // Row 7: ESC + cursor position report
            (
                b"\x1b\x1b[12;1R",
                vec![Event::from(KeyEvent::key(KeyCode::Esc))],
                vec![b"\x1b[12;1R".to_vec()],
            ),
            // Row 8: ESC + DA1 reply
            (
                b"\x1b\x1b[?62;22c",
                vec![Event::from(KeyEvent::key(KeyCode::Esc))],
                vec![b"\x1b[?62;22c".to_vec()],
            ),
            // Row 12: ESC + mouse, ESC + Kitty flags reply
            (
                b"\x1b\x1b[<0;1;1M\x1b\x1b[?1u",
                vec![
                    Event::from(KeyEvent::key(KeyCode::Esc)),
                    Event::Mouse(MouseEvent::press(0, 0, MouseButton::Left)),
                    Event::from(KeyEvent::key(KeyCode::Esc)),
                ],
                vec![b"\x1b[?1u".to_vec()],
            ),
            // Row 31: unrecognized CSI ESC [ < 0 M
            (b"\x1b[<0M", Vec::new(), vec![b"\x1b[<0M".to_vec()]),
            // Row 32: unrecognized CSI ESC [ h
            (b"\x1b[h", Vec::new(), vec![b"\x1b[h".to_vec()]),
        ];

        for (input, expected_events, expected_unrec) in rows {
            let mut buffer = InputBuffer::new();
            let mut parser = InputParser::new();
            let (mut events, mut unrec) = buffer.feed_with_unrecognized(input, &mut parser);
            let (timeout_events, timeout_unrec) = buffer.feed_with_unrecognized(&[], &mut parser);
            events.extend(timeout_events);
            unrec.extend(timeout_unrec);
            assert_eq!(events, expected_events, "whole events for {input:?}");
            assert_eq!(unrec, expected_unrec, "whole unrecognized for {input:?}");

            let mut split_buf = InputBuffer::new();
            let mut split_parser = InputParser::new();
            let mut split_events = Vec::new();
            let mut split_unrec = Vec::new();
            for &byte in input {
                let (ev, u) = split_buf.feed_with_unrecognized(&[byte], &mut split_parser);
                split_events.extend(ev);
                split_unrec.extend(u);
            }
            let (ev, u) = split_buf.feed_with_unrecognized(&[], &mut split_parser);
            split_events.extend(ev);
            split_unrec.extend(u);
            assert_eq!(split_events, expected_events, "split events for {input:?}");
            assert_eq!(
                split_unrec, expected_unrec,
                "split unrecognized for {input:?}"
            );
        }

        // Negative control (row 9): focus-in is modeled as a typed Event, not unrecognized.
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();
        let (events, unrec) = buffer.feed_with_unrecognized(b"\x1b\x1b[I", &mut parser);
        assert_eq!(
            events,
            vec![Event::from(KeyEvent::key(KeyCode::Esc)), Event::FocusGained]
        );
        assert_eq!(unrec.len(), 0);
    }

    #[test]
    fn overlong_osc_is_dropped_and_the_next_key_arrives() {
        let mut buffer = InputBuffer::new();
        let mut parser = InputParser::new();

        // Overlong BEL-terminated OSC is dropped without wedging the key after it.
        let mut bel_osc = b"\x1b]".to_vec();
        bel_osc.extend(std::iter::repeat_n(b'q', 65_600));
        bel_osc.extend_from_slice(b"\x07k");
        let (events, unrec) = buffer.feed_with_unrecognized(&bel_osc, &mut parser);
        assert_eq!(events, chars("k"));
        assert_eq!(unrec.len(), 0);

        // Overlong ST-terminated OSC split across feeds drops its tail cleanly.
        let mut head = b"\x1b]".to_vec();
        head.extend(std::iter::repeat_n(b'r', 65_600));
        head.push(0x1b);
        let (head_events, head_unrec) = buffer.feed_with_unrecognized(&head, &mut parser);
        assert_eq!(head_events, Vec::new());
        assert_eq!(head_unrec.len(), 0);
        let (tail_events, tail_unrec) = buffer.feed_with_unrecognized(b"\\m", &mut parser);
        assert_eq!(tail_events, chars("m"));
        assert_eq!(tail_unrec.len(), 0);

        // Negative control: a legal OSC within the limit is captured in `unrecognized`.
        let (ok_events, ok_unrec) =
            buffer.feed_with_unrecognized(b"\x1b]11;rgb:0000/0000/0000\x07n", &mut parser);
        assert_eq!(ok_events, chars("n"));
        assert_eq!(ok_unrec, vec![b"\x1b]11;rgb:0000/0000/0000\x07".to_vec()]);
    }
}

use super::*;

#[derive(Debug)]
struct ParserTestError(String);

impl std::fmt::Display for ParserTestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<ParseError> for ParserTestError {
    fn from(err: ParseError) -> Self {
        Self(format!("{err:?}"))
    }
}

impl From<&str> for ParserTestError {
    fn from(msg: &str) -> Self {
        Self(msg.to_owned())
    }
}

impl From<String> for ParserTestError {
    fn from(msg: String) -> Self {
        Self(msg)
    }
}

type ParserTestResult = Result<(), ParserTestError>;

#[test]
fn test_edge_multiple_modifiers_keyboard() -> ParserTestResult {
    let mut parser = InputParser::new();

    // Ctrl+Alt+Shift combinations on various keys
    // Format: ESC [ 1 ; modifier key
    // Modifier: 1=none, 2=shift, 3=alt, 4=shift+alt, 5=ctrl, 6=ctrl+shift, 7=ctrl+alt, 8=ctrl+alt+shift

    // Ctrl+Shift+Up (modifier 6)
    let (event, _) = parser.parse(b"\x1b[1;6A")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Up);
    assert!(key.ctrl(), "Ctrl should be set");
    assert!(key.shift(), "Shift should be set");
    assert!(!key.alt(), "Alt should not be set");

    // Ctrl+Alt+Down (modifier 7)
    let (event, _) = parser.parse(b"\x1b[1;7B")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Down);
    assert!(key.ctrl(), "Ctrl should be set");
    assert!(!key.shift(), "Shift should not be set");
    assert!(key.alt(), "Alt should be set");
    Ok(())
}

/// Upstream parity: anomalyco/opentui commit 8e129cb0.
///
/// Kitty alternate-key field 1 can contain colons, for example `97:65`.
/// Split prefixes must stay pending, and the completed `CSI u` sequence
/// should parse the leading codepoint plus modifier prefix.
#[test]
fn test_kitty_alt_key_timeout_split_parses_colon_field() -> ParserTestResult {
    let mut parser = InputParser::new();

    let r1 = parser.parse(b"\x1b[97:65;");
    assert!(
        matches!(r1, Err(ParseError::Incomplete)),
        "partial CSI without terminator must return Incomplete, got {r1:?}"
    );

    let r2 = parser.parse(b"\x1b[97:65;6:1");
    assert!(
        matches!(r2, Err(ParseError::Incomplete)),
        "still no terminator must return Incomplete, got {r2:?}"
    );

    let (event, consumed) = parser.parse(b"\x1b[97:65;6:1u")?;
    assert_eq!(consumed, 12);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('a'));
    assert!(key.ctrl(), "modifier 6 should include Ctrl");
    assert!(key.shift(), "modifier 6 should include Shift");
    assert!(!key.alt(), "modifier 6 should not include Alt");

    let (event, consumed) = parser.parse(b"\x1b[A")?;
    assert_eq!(consumed, 3);
    assert_eq!(event.key().ok_or("expected Up key")?.code, KeyCode::Up);
    Ok(())
}

// =========================================================================
// Upstream issue #1270: bracketed-paste invariants
// =========================================================================

/// #1270 invariant: an end marker split across read boundaries must stay
/// recognizable. Before this fix, a marker prefix absorbed as content in
/// one chunk made the paste unterminatable: input wedged forever.
#[test]
fn test_paste_end_marker_split_across_chunks() -> ParserTestResult {
    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Chunk ends in the middle of the end marker.
    let result = parser.parse(b"abc\x1b[20");
    assert_eq!(result, Err(ParseError::Incomplete));

    // Marker completes in the next chunk; content must exclude marker bytes.
    let (event, consumed) = parser.parse(b"1~x")?;
    assert_eq!(consumed, 2, "only the marker remainder is consumed");
    assert_eq!(event.paste().ok_or("expected paste event")?.content, "abc");
    assert!(!parser.in_paste);

    // The byte after the marker is normal input again.
    let (event, _) = parser.parse(b"x")?;
    assert_eq!(
        event.key().ok_or("expected key event")?.code,
        KeyCode::Char('x')
    );
    Ok(())
}

/// #1270 invariant: paste behavior must not depend on stdin chunk
/// boundaries — a complete paste below the limit emits exactly one
/// unchanged paste event no matter where the stream is split.
#[test]
fn test_paste_single_event_chunk_boundary_independence() -> ParserTestResult {
    let body = b"hello\x1b[201~";
    for split in 0..=body.len() {
        let mut parser = InputParser::new();
        let _ = parser.parse(b"\x1b[200~");
        let mut events = Vec::new();
        for chunk in [&body[..split], &body[split..]] {
            let mut offset = 0;
            for _ in 0..=chunk.len() {
                if offset >= chunk.len() {
                    break;
                }
                match parser.parse(&chunk[offset..]) {
                    Ok((event, consumed)) => {
                        events.push(event);
                        offset += consumed;
                    }
                    Err(ParseError::Incomplete) => break, // chunk absorbed
                    Err(e) => return Err(format!("split {split}: unexpected error {e:?}").into()),
                }
            }
        }
        assert_eq!(events.len(), 1, "split {split}: exactly one event");
        assert_eq!(
            events[0].paste().ok_or("expected paste event")?.content,
            "hello",
            "split {split}: content unchanged"
        );
    }
    Ok(())
}

/// Same-buffer retry contract: a caller that
/// keeps an accumulator re-feeds the buffer from the paste start on every
/// call. Absorbed content must not duplicate across re-feeds. Before this
/// fix the final call returned "helhello"-style doubled content.
#[test]
fn test_paste_same_buffer_retry_no_duplication() -> ParserTestResult {
    let mut parser = InputParser::new();

    // Paste start with partial content: enters paste mode.
    assert_eq!(parser.parse(b"\x1b[200~hel"), Err(ParseError::Incomplete));
    assert!(parser.in_paste);

    // Retry with the same grown buffer (still no end marker).
    assert_eq!(parser.parse(b"\x1b[200~hello"), Err(ParseError::Incomplete));

    // Retry once more with the completed buffer.
    let (event, consumed) = parser.parse(b"\x1b[200~hello\x1b[201~")?;
    assert_eq!(
        event.paste().ok_or("expected paste event")?.content,
        "hello"
    );
    assert_eq!(consumed, 17, "whole retried buffer is consumed");
    Ok(())
}

/// Same-buffer retry contract: a caller that keeps an accumulator re-feeds
/// the whole grown buffer on every read, so the parser must not redo the
/// work it already did. Re-scanning and re-copying the buffer from the
/// start on each retry costs work proportional to the square of the paste
/// size — a 10 MB paste in 4 KB reads was about 12.8 GB of copying, enough
/// to stall the input loop — and this test fails outright if that returns.
#[test]
fn test_paste_same_buffer_retry_cost_is_linear() -> ParserTestResult {
    const BODY_SIZE: usize = 1024 * 1024;
    const READ_SIZE: usize = 4096;
    const LINE: &[u8] = b"the quick brown fox jumps over the lazy dog\n";

    let repeats = BODY_SIZE.div_ceil(LINE.len());
    let mut body = Vec::with_capacity(repeats * LINE.len());
    for _ in 0..repeats {
        body.extend_from_slice(LINE);
    }

    let mut stream = Vec::with_capacity(PASTE_START.len() + body.len() + PASTE_END.len());
    stream.extend_from_slice(PASTE_START);
    stream.extend_from_slice(&body);
    stream.extend_from_slice(PASTE_END);

    // The caller's accumulator: one read appended per call, re-fed whole,
    // drained only by a reported consumed count.
    let mut parser = InputParser::new();
    let mut accumulator = Vec::new();
    let mut events = Vec::new();
    for read in stream.chunks(READ_SIZE) {
        accumulator.extend_from_slice(read);
        match parser.parse(&accumulator) {
            Ok((event, consumed)) => {
                events.push(event);
                accumulator.drain(..consumed);
            }
            Err(ParseError::Incomplete) => {}
            Err(e) => return Err(format!("unexpected error {e:?}").into()),
        }
    }

    assert_eq!(events.len(), 1, "one paste event for the whole stream");
    assert_eq!(
        events[0]
            .paste()
            .ok_or("expected paste event")?
            .content
            .as_bytes(),
        &body[..],
        "retries must deliver the body once, unchanged"
    );
    assert!(
        parser.paste_bytes_examined <= 2 * stream.len(),
        "examined {} bytes for a {} byte paste: the retry cost is not linear",
        parser.paste_bytes_examined,
        stream.len()
    );
    Ok(())
}

/// A retried buffer whose content changed under the parser must not be
/// stitched onto what was absorbed before: content comes from the retried
/// buffer alone, so a mismatch at the boundary falls back to reading the
/// whole buffer.
#[test]
fn test_paste_retry_with_changed_buffer_recomputes_content() -> ParserTestResult {
    let mut parser = InputParser::new();
    // First call enters paste mode; the retry absorbs "first".
    assert_eq!(parser.parse(b"\x1b[200~first"), Err(ParseError::Incomplete));
    assert_eq!(parser.parse(b"\x1b[200~first"), Err(ParseError::Incomplete));
    assert_eq!(parser.paste_buffer, b"first");

    // Same length prefix, different bytes: not the grown buffer.
    let (event, consumed) = parser.parse(b"\x1b[200~other body\x1b[201~")?;
    assert_eq!(
        event.paste().ok_or("expected paste event")?.content,
        "other body"
    );
    assert_eq!(consumed, 22, "whole retried buffer is consumed");
    Ok(())
}

/// A paste is capped at 10 MB of bytes, but each invalid UTF-8 byte
/// becomes a three-byte replacement character, so a lossy conversion could
/// hand over three times that while the buffer was still alive. The
/// delivered event is held to the same cap as the buffer.
#[test]
fn test_paste_invalid_utf8_delivered_content_is_bounded() -> ParserTestResult {
    // Under the cap after replacement: delivered, expanded threefold.
    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");
    let mut body = vec![0xFF_u8; 256 * 1024];
    body.extend_from_slice(PASTE_END);
    let (event, _) = parser.parse(&body)?;
    let content = &event.paste().ok_or("expected paste event")?.content;
    assert_eq!(content.len(), 3 * 256 * 1024, "each byte was replaced");
    assert!(content.len() <= MAX_PASTE_BUFFER_SIZE);

    // Over the cap after replacement: reported as an overflow rather than
    // delivered at triple size.
    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");
    let mut body = vec![0xFF_u8; MAX_PASTE_BUFFER_SIZE];
    body.extend_from_slice(PASTE_END);
    assert_eq!(parser.parse(&body), Err(ParseError::PasteBufferOverflow));
    assert!(!parser.in_paste, "the paste is over: state is reset");
    assert!(parser.paste_buffer.is_empty(), "the body is not retained");
    Ok(())
}

/// #1270 invariant: once a paste exceeds the byte cap, its remaining
/// bytes must not become key events — the parser keeps scanning for the
/// end marker without retaining the discarded body, then resumes normal
/// parsing.
#[test]
fn test_paste_overflow_then_end_marker_scan() -> ParserTestResult {
    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");

    // Oversized body without an end marker: overflow reported once.
    let oversized: Vec<u8> = vec![b'X'; MAX_PASTE_BUFFER_SIZE + 1];
    assert_eq!(
        parser.parse(&oversized),
        Err(ParseError::PasteBufferOverflow)
    );
    assert!(
        parser.paste_buffer.is_empty(),
        "discarded body is not retained"
    );

    // Later paste bytes are swallowed, not decoded as keys.
    assert_eq!(
        parser.parse(b"stray paste bytes"),
        Err(ParseError::Incomplete)
    );

    // The end marker finally arrives mid-chunk: one empty paste event
    // (the overflow was already reported) with an accurate consumed count.
    let (event, consumed) = parser.parse(b"tail\x1b[201~q")?;
    assert_eq!(event.paste().ok_or("expected paste event")?.content, "");
    assert_eq!(consumed, 10, "consumes through the end marker only");

    // Input after the marker parses normally.
    let (event, _) = parser.parse(b"q")?;
    assert_eq!(
        event.key().ok_or("expected key event")?.code,
        KeyCode::Char('q')
    );
    Ok(())
}

/// #1270 invariant: a marker prefix split across the size boundary must
/// remain recognizable while the oversized body is being discarded.
#[test]
fn test_paste_overflow_end_marker_split_across_reads() -> ParserTestResult {
    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");

    let oversized: Vec<u8> = vec![b'X'; MAX_PASTE_BUFFER_SIZE + 1];
    assert_eq!(
        parser.parse(&oversized),
        Err(ParseError::PasteBufferOverflow)
    );

    // The end marker straddles two discard-mode reads.
    assert_eq!(parser.parse(b"junk\x1b[20"), Err(ParseError::Incomplete));
    let (event, consumed) = parser.parse(b"1~z")?;
    assert_eq!(event.paste().ok_or("expected paste event")?.content, "");
    assert_eq!(consumed, 2, "only the marker remainder is consumed");

    let (event, _) = parser.parse(b"z")?;
    assert_eq!(
        event.key().ok_or("expected key event")?.code,
        KeyCode::Char('z')
    );
    Ok(())
}

// =========================================================================
// Upstream issue #1281: timeout-flushed "ESC [" mouse-continuation leak
// =========================================================================

/// #1281 exact repro: "ESC [" arrives alone and the caller flushes it on
/// timeout (drops the bytes). The SGR continuation `<65;68;29M` must be
/// reconstructed as one scroll-down mouse event at (67, 28), not leak as
/// ten literal keystrokes into focused text.
#[test]
fn test_csi_prefix_timeout_flush_sgr_mouse_recovery() -> ParserTestResult {
    let mut parser = InputParser::new();

    // Lone CSI introducer: pending, and recovery is armed.
    assert_eq!(parser.parse(b"\x1b["), Err(ParseError::Incomplete));

    // Caller flushed the prefix; only the continuation arrives.
    let (event, consumed) = parser.parse(b"<65;68;29M")?;
    assert_eq!(consumed, 10, "the whole continuation is consumed");
    let mouse = event.mouse().ok_or("must be a mouse event, not keys")?;
    assert_eq!(mouse.kind, MouseEventKind::ScrollDown);
    assert_eq!(mouse.x, 67);
    assert_eq!(mouse.y, 28);
    Ok(())
}

/// #1281: a continuation that is itself split across reads stays pending
/// (recovery remains armed) until the report completes.
#[test]
fn test_csi_prefix_recovery_survives_partial_continuation() -> ParserTestResult {
    let mut parser = InputParser::new();
    assert_eq!(parser.parse(b"\x1b["), Err(ParseError::Incomplete));

    // Partial continuation: no terminator yet.
    assert_eq!(parser.parse(b"<65;68"), Err(ParseError::Incomplete));

    // Grown continuation buffer completes the report.
    let (event, consumed) = parser.parse(b"<65;68;29M")?;
    assert_eq!(consumed, 10);
    assert_eq!(
        event.mouse().ok_or("expected mouse event")?.kind,
        MouseEventKind::ScrollDown
    );
    Ok(())
}

/// #1281: unrelated input after the flushed prefix clears the recovery
/// marker and parses normally — recovery must not linger and misparse
/// later typed text.
#[test]
fn test_csi_prefix_recovery_cleared_by_unrelated_input() -> ParserTestResult {
    let mut parser = InputParser::new();
    assert_eq!(parser.parse(b"\x1b["), Err(ParseError::Incomplete));

    // Ordinary typing disarms recovery.
    let (event, consumed) = parser.parse(b"hello")?;
    assert_eq!(consumed, 1);
    assert_eq!(
        event.key().ok_or("expected key event")?.code,
        KeyCode::Char('h')
    );

    // A later '<' is a literal character again.
    let (event, _) = parser.parse(b"<65;68;29M")?;
    assert_eq!(
        event.key().ok_or("expected key event")?.code,
        KeyCode::Char('<')
    );
    Ok(())
}

/// Accumulator-style callers keep the "ESC [" bytes and re-feed the grown
/// buffer; that path already produced one mouse event. Locked so the
/// recovery feature can never regress the normal path.
#[test]
fn test_csi_prefix_retained_buffer_still_parses_mouse() -> ParserTestResult {
    let mut parser = InputParser::new();
    assert_eq!(parser.parse(b"\x1b["), Err(ParseError::Incomplete));

    let (event, consumed) = parser.parse(b"\x1b[<65;68;29M")?;
    assert_eq!(consumed, 12);
    assert_eq!(
        event.mouse().ok_or("expected mouse event")?.kind,
        MouseEventKind::ScrollDown
    );
    Ok(())
}

// =========================================================================
// Upstream issue #1042: CSI-u split across ConPTY reads
// =========================================================================

/// #1042: ConPTY delivers kitty CSI-u sequences split at arbitrary read
/// boundaries. Every prefix must buffer as Incomplete (never drop or
/// misparse), and the completed sequence must yield the shifted letter —
/// otherwise Shift+letter is silently swallowed on Windows.
#[test]
fn test_kitty_csi_u_split_across_reads() -> ParserTestResult {
    let full = b"\x1b[97;2u"; // Shift+a as CSI-u
    let mut checked_splits = 0usize;
    for split in 1..full.len() {
        let mut parser = InputParser::new();
        let result = parser.parse(&full[..split]);
        assert_eq!(
            result,
            Err(ParseError::Incomplete),
            "split {split}: prefix must buffer, not drop"
        );

        // The grown buffer completes the key.
        let (event, consumed) = parser
            .parse(full)
            .map_err(|e| format!("split {split}: completed CSI-u failed: {e:?}"))?;
        assert_eq!(consumed, full.len());
        let key = event.key().ok_or("expected key event")?;
        assert_eq!(key.code, KeyCode::Char('A'), "split {split}: shifted char");
        assert!(key.shift(), "split {split}: shift preserved");
        checked_splits += 1;
    }
    assert_eq!(checked_splits, full.len() - 1);
    Ok(())
}

// =========================================================================
// Upstream issues #412 and #434: kitty keypad and modified Enter
// =========================================================================

/// #412: kitty keypad codepoints are in the private use area; unmapped
/// they leak into applications as garbage characters, so keypad +/- never
/// match key handlers. Mapping follows the kitty spec arithmetic cluster
/// (57412 KP_SUBTRACT, 57413 KP_ADD, 57414 KP_ENTER).
#[test]
fn test_kitty_keypad_arithmetic_cluster() -> ParserTestResult {
    let cases: [(&[u8], KeyCode); 7] = [
        (b"\x1b[57409u", KeyCode::Char('.')),
        (b"\x1b[57410u", KeyCode::Char('/')),
        (b"\x1b[57411u", KeyCode::Char('*')),
        (b"\x1b[57412u", KeyCode::Char('-')),
        (b"\x1b[57413u", KeyCode::Char('+')),
        (b"\x1b[57414u", KeyCode::Enter),
        (b"\x1b[57415u", KeyCode::Char('=')),
    ];
    for (input, expected) in cases {
        let mut parser = InputParser::new();
        let (event, consumed) = parser.parse(input)?;
        assert_eq!(consumed, input.len());
        let key = event.key().ok_or("expected key event")?;
        assert_eq!(key.code, expected, "input {input:?}");
        assert!(
            !matches!(key.code, KeyCode::Char(c) if c as u32 >= 57000),
            "private-use codepoint must not leak: {input:?}"
        );
    }
    Ok(())
}

/// With keypad reporting on, a Kitty keypad digit carries `KEYPAD`; with
/// it off, the same bytes give the plain digit. A keypad navigation key
/// never carries it (negative control).
#[test]
fn test_kitty_keypad_reporting_opt_in() -> ParserTestResult {
    let mut parser = InputParser::new();
    let (event, _) = parser.parse(b"\x1b[57399u")?;
    let key = *event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('0'));
    assert!(key.modifiers.is_empty(), "off by default: {key:?}");

    parser.set_report_keypad(true);
    let (event, _) = parser.parse(b"\x1b[57399u")?;
    let key = *event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('0'));
    assert_eq!(key.modifiers, KeyModifiers::KEYPAD);
    assert!(key.is_keypad());

    let (event, _) = parser.parse(b"\x1b[57417u")?;
    let key = *event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Left);
    assert!(
        !key.is_keypad(),
        "keypad Left must not carry KEYPAD: {key:?}"
    );
    Ok(())
}

/// #412: with shift as the sole modifier, kitty reports the base key
/// (`=` for `+` on US layouts); applications match on the typed char, so
/// the shifted codepoint (alternate field) or ASCII uppercase must win.
/// Chords with Ctrl keep the base key for stable keybinding matching.
#[test]
fn test_kitty_shift_normalization() -> ParserTestResult {
    let mut parser = InputParser::new();

    // Shift+= with alternate field: lands as '+'.
    let (event, _) = parser.parse(b"\x1b[61:43;2u")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('+'));
    assert!(key.shift());

    // Shift+a without alternate field (WezTerm/ConPTY form): uppercased.
    let (event, _) = parser.parse(b"\x1b[97;2u")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('A'));
    assert!(key.shift());

    // Ctrl+Shift chord keeps the base key.
    let (event, _) = parser.parse(b"\x1b[97:65;6u")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('a'));
    assert!(key.ctrl() && key.shift());
    Ok(())
}

/// #434: Shift+Enter must carry the shift modifier in every encoding a
/// terminal uses, or apps cannot distinguish it from plain Enter:
/// kitty CSI-u, xterm modifyOtherKeys, and the promoted keypad-Enter CSI
/// form (which previously misparsed as an X11 mouse report and ate the
/// following three bytes).
#[test]
fn test_modified_enter_carries_shift() -> ParserTestResult {
    // Kitty CSI-u: ESC [ 13 ; 2 u
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(b"\x1b[13;2u")?;
    assert_eq!(consumed, 7);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Enter, "CSI-u Enter must not stay '\\r'");
    assert!(key.shift(), "CSI-u form must carry shift");

    // xterm modifyOtherKeys: ESC [ 27 ; 2 ; 13 ~
    let (event, consumed) = parser.parse(b"\x1b[27;2;13~")?;
    assert_eq!(consumed, 10);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Enter);
    assert!(key.shift(), "modifyOtherKeys form must carry shift");

    // modifyOtherKeys codepoint 8 is Backspace, as upstream decodes it:
    // Ctrl+Backspace from a terminal whose Backspace key sends BS.
    assert_eq!(
        parser.parse(b"\x1b[27;5;8~"),
        Ok((Event::Key(KeyEvent::with_ctrl(KeyCode::Backspace)), 9))
    );

    // Promoted keypad Enter: ESC [ 1 ; 2 M — must not eat mouse bytes.
    let (event, consumed) = parser.parse(b"\x1b[1;2M")?;
    assert_eq!(consumed, 6);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Enter);
    assert!(key.shift(), "promoted CSI form must carry shift");

    // Following input parses normally (no swallowed payload bytes).
    let (event, _) = parser.parse(b"ok")?;
    assert_eq!(
        event.key().ok_or("expected key event")?.code,
        KeyCode::Char('o')
    );
    Ok(())
}

// =========================================================================
// Upstream PR #1302: fast end-marker scan for large pastes
// =========================================================================

/// PR #1302 class: the end-marker scan must stay correct on large pastes
/// whose bodies contain decoy ESC bytes and near-marker prefixes, fed in
/// small chunks. Exactly one event, content unchanged.
#[test]
fn test_large_paste_with_decoy_escapes() -> ParserTestResult {
    // ~1 MB body salted with sequences that share a prefix with the
    // end marker but never complete it.
    const UNIT: &[u8] = b"lorem ipsum \x1b[20x dolor \x1b[201z sit \x1b amet ";
    let repeats = 1_000_000usize.div_ceil(UNIT.len());
    let mut body = Vec::with_capacity(repeats * UNIT.len());
    for _ in 0..repeats {
        body.extend_from_slice(UNIT);
    }
    let expected = String::from_utf8_lossy(&body).into_owned();

    let mut parser = InputParser::new();
    let _ = parser.parse(b"\x1b[200~");

    let mut stream = body.clone();
    stream.extend_from_slice(b"\x1b[201~");

    let mut events = Vec::new();
    for chunk in stream.chunks(4096) {
        let mut offset = 0;
        for _ in 0..=chunk.len() {
            if offset >= chunk.len() {
                break;
            }
            match parser.parse(&chunk[offset..]) {
                Ok((event, consumed)) => {
                    events.push(event);
                    offset += consumed;
                }
                Err(ParseError::Incomplete) => break, // chunk absorbed
                Err(e) => return Err(format!("unexpected error {e:?}").into()),
            }
        }
    }

    assert_eq!(events.len(), 1, "one paste event for the whole stream");
    assert_eq!(
        events[0].paste().ok_or("expected paste event")?.content,
        expected
    );
    assert!(!parser.in_paste);
    Ok(())
}

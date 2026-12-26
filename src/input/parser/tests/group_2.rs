use super::*;

#[derive(Debug)]
struct TestError(String);

impl std::fmt::Display for TestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<ParseError> for TestError {
    fn from(err: ParseError) -> Self {
        Self(err.to_string())
    }
}

impl From<&str> for TestError {
    fn from(msg: &str) -> Self {
        Self(msg.to_owned())
    }
}

#[test]
fn test_paste_buffer_overflow_incremental() {
    eprintln!(
        "[TEST] test_paste_buffer_overflow_incremental: Testing overflow across multiple chunks"
    );
    let mut parser = InputParser::new();

    // Enter paste mode
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Fill the buffer close to the limit (leave room for just a few bytes)
    let almost_full: Vec<u8> = vec![b'A'; MAX_PASTE_BUFFER_SIZE - 10];
    let result = parser.parse(&almost_full);
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Should still be accumulating"
    );
    assert!(parser.in_paste, "Should still be in paste mode");

    // Now send more than the remaining 10 bytes (but without end sequence)
    let overflow_chunk: Vec<u8> = vec![b'B'; 20];
    let result = parser.parse(&overflow_chunk);

    eprintln!("[TEST] Result after overflow chunk: {:?}", result);
    assert_eq!(
        result,
        Err(ParseError::PasteBufferOverflow),
        "Should return PasteBufferOverflow"
    );
    assert!(!parser.in_paste, "Parser should exit paste mode");
    assert!(
        parser.paste_buffer.is_empty(),
        "Buffer should be cleared after overflow"
    );
    eprintln!("[TEST] PASS: Incremental overflow handled correctly");
}

#[test]
fn test_paste_buffer_overflow_with_end_sequence() {
    eprintln!(
        "[TEST] test_paste_buffer_overflow_with_end_sequence: Testing overflow when end sequence present"
    );
    let mut parser = InputParser::new();

    // Enter paste mode
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Fill buffer close to limit
    let almost_full: Vec<u8> = vec![b'X'; MAX_PASTE_BUFFER_SIZE - 5];
    let _ = parser.parse(&almost_full);

    // Send content that overflows even though end sequence is present
    let mut final_chunk = vec![b'Y'; 20]; // 20 bytes > remaining 5
    final_chunk.extend_from_slice(b"\x1b[201~"); // Add end sequence
    let result = parser.parse(&final_chunk);

    eprintln!("[TEST] Result: {:?}", result);
    assert_eq!(
        result,
        Err(ParseError::PasteBufferOverflow),
        "Should return overflow error even with end sequence"
    );
    assert!(!parser.in_paste, "Should exit paste mode");
    assert!(parser.paste_buffer.is_empty(), "Buffer should be cleared");
    eprintln!("[TEST] PASS: Overflow with end sequence handled correctly");
}

#[test]
fn test_paste_buffer_exactly_at_limit() -> Result<(), TestError> {
    eprintln!("[TEST] test_paste_buffer_exactly_at_limit: Testing paste exactly at size limit");
    let mut parser = InputParser::new();

    // Enter paste mode
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Fill buffer to exactly the limit
    let exact_limit: Vec<u8> = vec![b'E'; MAX_PASTE_BUFFER_SIZE];
    let result = parser.parse(&exact_limit);
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Should accept exactly at limit"
    );
    assert!(parser.in_paste, "Should still be in paste mode");

    // Now send end sequence
    let (event, consumed) = parser.parse(b"\x1b[201~")?;
    assert_eq!(consumed, 6, "End sequence should consume 6 bytes");
    let paste = event.paste().ok_or("Should be paste event")?;
    assert_eq!(
        paste.content.len(),
        MAX_PASTE_BUFFER_SIZE,
        "Content should be exactly at limit"
    );
    assert!(!parser.in_paste, "Should exit paste mode after completion");
    eprintln!("[TEST] PASS: Exactly at limit works correctly");
    Ok(())
}

#[test]
fn test_paste_buffer_overflow_resets_for_next_paste() -> Result<(), TestError> {
    eprintln!(
        "[TEST] test_paste_buffer_overflow_resets_for_next_paste: Testing recovery after overflow"
    );
    let mut parser = InputParser::new();

    // First paste: overflow
    let _ = parser.parse(b"\x1b[200~");
    let oversized: Vec<u8> = vec![b'X'; MAX_PASTE_BUFFER_SIZE + 100];
    let result = parser.parse(&oversized);
    assert_eq!(result, Err(ParseError::PasteBufferOverflow));
    assert!(!parser.in_paste, "Should exit paste mode after overflow");

    // Second paste: should work normally
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste, "Should enter paste mode again");

    let next_paste = b"normal paste content\x1b[201~";
    let (event, consumed) = parser.parse(next_paste)?;
    assert_eq!(consumed, next_paste.len());
    let paste = event.paste().ok_or("Should be paste event")?;
    assert_eq!(
        paste.content, "normal paste content",
        "Normal paste should work after previous overflow"
    );
    eprintln!("[TEST] PASS: Recovery after overflow works correctly");
    Ok(())
}

// =========================================================================
// Edge Case Tests - Comprehensive input parser robustness
// =========================================================================

#[test]
fn test_edge_partial_csi_sequence() {
    let mut parser = InputParser::new();

    // Partial CSI: ESC [ only (no terminator)
    let result = parser.parse(b"\x1b[");
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "ESC [ should be Incomplete"
    );

    // Partial CSI with parameter but no terminator
    let result = parser.parse(b"\x1b[1");
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "ESC [1 should be Incomplete"
    );

    // Partial CSI with semicolon but no terminator
    let result = parser.parse(b"\x1b[1;2");
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "ESC [1;2 should be Incomplete"
    );
}

#[test]
fn test_edge_partial_mouse_coordinates() {
    let mut parser = InputParser::new();

    // SGR mouse with incomplete coordinates
    let result = parser.parse(b"\x1b[<0;10");
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Truncated SGR mouse should be Incomplete"
    );

    // SGR mouse with partial terminator region
    let result = parser.parse(b"\x1b[<0;10;5");
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "SGR mouse without M/m should be Incomplete"
    );
}

/// Upstream parity: anomalyco/opentui commit `67b96dd0` (theme-mode DSR replies).
///
/// The upstream TS parser had a dedicated deferred-private-CSI state machine that
/// gated `n` as a valid final byte. Our Rust parser uses the general CSI final-byte
/// range (`0x40..=0x7e`), which already includes `0x6e = 'n'`. DSR replies like
/// `CSI ? 997 ; 1 n` therefore complete cleanly as `UnrecognizedSequence` (opaque
/// response) instead of sitting in the buffer as `Incomplete`.
///
/// This test locks in the behavior so a future parser refactor can't regress it.
#[test]
fn test_dsr_theme_mode_reply_completes() {
    let mut parser = InputParser::new();

    // CSI ? 997 ; 1 n — Ghostty / iTerm2 style DSR theme-mode reply. Since
    // 0.9.0-rc.8 it is a typed event rather than an opaque sequence, so an
    // application that owns stdin learns the scheme without a second reader.
    assert_eq!(
        parser.parse(b"\x1b[?997;1n"),
        Ok((Event::ColorScheme(ColorScheme::Dark), 9)),
        "DSR theme-mode reply must complete as a typed event, not Incomplete"
    );
    assert_eq!(
        parser.parse(b"\x1b[?997;2n"),
        Ok((Event::ColorScheme(ColorScheme::Light), 9)),
        "Ps 2 is the light scheme"
    );
    assert!(
        matches!(
            parser.parse(b"\x1b[?997;3n"),
            Err(ParseError::UnrecognizedSequence(_))
        ),
        "an unknown Ps stays opaque rather than guessing a scheme"
    );
    assert!(
        parser
            .parse(b"\x1b[?997;1n")
            .is_ok_and(|(event, _)| event.is_color_scheme()),
        "the accessor names the variant"
    );

    // CSI ? 2026 ; 2 n — synchronized-output state reply
    let result = parser.parse(b"\x1b[?2026;2n");
    assert!(
        matches!(result, Err(ParseError::UnrecognizedSequence(_))),
        "DSR sync-output state reply must complete as UnrecognizedSequence"
    );
}

#[test]
fn test_edge_invalid_csi_parameters() {
    let mut parser = InputParser::new();

    // CSI with non-numeric parameter (should be unrecognized)
    let result = parser.parse(b"\x1b[abc~");
    assert!(
        matches!(result, Err(ParseError::UnrecognizedSequence(_))),
        "CSI with non-numeric params should be unrecognized"
    );

    // CSI with empty parameter sections
    let result = parser.parse(b"\x1b[;A");
    // Empty parameter should still parse (defaults to 0)
    assert!(result.is_ok() || matches!(result, Err(ParseError::Incomplete)));
}

#[test]
fn test_edge_invalid_utf8_single_byte() {
    let mut parser = InputParser::new();

    // Invalid UTF-8 continuation byte (0x80-0xBF) without leading byte
    let result = parser.parse(&[0x80]);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "Lone continuation byte should be InvalidUtf8"
    );

    // Invalid byte 0xFF (never valid in UTF-8)
    let result = parser.parse(&[0xFF]);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "0xFF should be InvalidUtf8"
    );

    // Invalid byte 0xFE (never valid in UTF-8)
    let result = parser.parse(&[0xFE]);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "0xFE should be InvalidUtf8"
    );
}

#[test]
fn test_edge_truncated_utf8_sequence() {
    let mut parser = InputParser::new();

    // Two-byte UTF-8 sequence (0xC2 0xA9 = ©) with missing continuation
    let result = parser.parse(&[0xC2]);
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Truncated 2-byte UTF-8 should be Incomplete"
    );

    // Three-byte UTF-8 sequence with only first byte (日 = E6 97 A5)
    let result = parser.parse(&[0xE6]);
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Truncated 3-byte UTF-8 should be Incomplete"
    );

    // Three-byte with only two bytes
    let result = parser.parse(&[0xE6, 0x97]);
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Partial 3-byte UTF-8 should be Incomplete"
    );

    // Four-byte UTF-8 with only first byte (🎉 = F0 9F 8E 89)
    let result = parser.parse(&[0xF0]);
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Truncated 4-byte UTF-8 should be Incomplete"
    );
}

#[test]
fn test_edge_overlong_utf8_encoding() {
    let mut parser = InputParser::new();

    // Overlong encoding of 'A' (0x41) as 2-byte: C0 41 (invalid)
    // C0 and C1 are never valid UTF-8 leading bytes
    let result = parser.parse(&[0xC0, 0x41]);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "Overlong C0 encoding should be InvalidUtf8"
    );

    let result = parser.parse(&[0xC1, 0x80]);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "Overlong C1 encoding should be InvalidUtf8"
    );
}

#[test]
fn test_edge_garbage_after_valid_sequence() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Valid arrow key followed by garbage
    // The parser should consume the valid sequence first
    let (event, consumed) = parser.parse(b"\x1b[Agarbage")?;
    assert_eq!(consumed, 3, "Should only consume the arrow key sequence");
    let key = event.key().ok_or("Expected key event for arrow sequence")?;
    assert_eq!(key.code, KeyCode::Up);

    // The garbage should be parseable as individual chars
    let (event, consumed) = parser.parse(b"garbage")?;
    assert_eq!(consumed, 1, "Should parse one char at a time");
    let key = event.key().ok_or("Expected key event for ASCII char")?;
    assert_eq!(key.code, KeyCode::Char('g'));
    Ok(())
}

#[test]
fn test_edge_rapid_escape_sequences() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Multiple escape sequences in a row
    let input = b"\x1b[A\x1b[B\x1b[C\x1b[D";

    // Parse first: Up
    let (event, consumed) = parser.parse(input)?;
    assert_eq!(consumed, 3);
    assert_eq!(
        event.key().ok_or("Expected Up key event")?.code,
        KeyCode::Up
    );

    // Parse second: Down
    let (event, consumed) = parser.parse(&input[3..])?;
    assert_eq!(consumed, 3);
    assert_eq!(
        event.key().ok_or("Expected Down key event")?.code,
        KeyCode::Down
    );

    // Parse third: Right
    let (event, consumed) = parser.parse(&input[6..])?;
    assert_eq!(consumed, 3);
    assert_eq!(
        event.key().ok_or("Expected Right key event")?.code,
        KeyCode::Right
    );

    // Parse fourth: Left
    let (event, consumed) = parser.parse(&input[9..])?;
    assert_eq!(consumed, 3);
    assert_eq!(
        event.key().ok_or("Expected Left key event")?.code,
        KeyCode::Left
    );
    Ok(())
}

#[test]
fn test_edge_sgr_mouse_zero_coordinates() {
    let mut parser = InputParser::new();

    // SGR mouse coordinates are 1-indexed, so 0 underflows and is rejected
    // with the full offending sequence rather than wrapping.
    assert_eq!(
        parser.parse(b"\x1b[<0;0;0M"),
        Err(ParseError::UnrecognizedSequence(b"\x1b[<0;0;0M".to_vec())),
        "Zero x and y SGR coordinates must be rejected as unrecognized"
    );
    assert_eq!(
        parser.parse(b"\x1b[<0;1;0M"),
        Err(ParseError::UnrecognizedSequence(b"\x1b[<0;1;0M".to_vec())),
        "Zero y SGR coordinate must be rejected as unrecognized"
    );

    // Differential control: minimum valid 1-indexed coordinates (1, 1) map to (0, 0).
    assert_eq!(
        parser.parse(b"\x1b[<0;1;1M"),
        Ok((Event::Mouse(MouseEvent::press(0, 0, MouseButton::Left)), 9)),
        "1-indexed origin (1, 1) must parse to 0-indexed (0, 0)"
    );
}

#[test]
fn test_edge_empty_input_after_escape() {
    let mut parser = InputParser::new();

    // Empty input should return Empty
    let result = parser.parse(b"");
    assert_eq!(result, Err(ParseError::Empty));

    // Single escape needs more input
    let result = parser.parse(b"\x1b");
    assert_eq!(result, Err(ParseError::Incomplete));
}

#[test]
fn test_edge_mixed_valid_invalid_sequence() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Valid char, then valid escape sequence
    let (event, consumed) = parser.parse(b"a\x1b[A")?;
    assert_eq!(consumed, 1, "Should only consume 'a'");
    assert_eq!(
        event.key().ok_or("Expected char key event")?.code,
        KeyCode::Char('a')
    );

    // Now parse the escape sequence
    let (event, consumed) = parser.parse(b"\x1b[A")?;
    assert_eq!(consumed, 3);
    assert_eq!(
        event.key().ok_or("Expected Up key event")?.code,
        KeyCode::Up
    );
    Ok(())
}

#[test]
fn test_edge_function_key_range() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Test F1-F4 (SS3 format)
    for (expected, key_char) in [(1u8, 'P'), (2, 'Q'), (3, 'R'), (4, 'S')] {
        let input = format!("\x1bO{key_char}");
        let (event, consumed) = parser.parse(input.as_bytes())?;
        assert_eq!(consumed, 3);
        let key = event.key().ok_or("Expected SS3 function key event")?;
        assert_eq!(key.code, KeyCode::F(expected), "F{expected} key mismatch");
    }

    // Test F5-F12 (CSI format with ~)
    let f_keys = [
        (b"\x1b[15~".as_slice(), 5),
        (b"\x1b[17~".as_slice(), 6),
        (b"\x1b[18~".as_slice(), 7),
        (b"\x1b[19~".as_slice(), 8),
        (b"\x1b[20~".as_slice(), 9),
        (b"\x1b[21~".as_slice(), 10),
        (b"\x1b[23~".as_slice(), 11),
        (b"\x1b[24~".as_slice(), 12),
    ];

    for (input, expected_n) in f_keys {
        let (event, consumed) = parser.parse(input)?;
        assert_eq!(consumed, input.len());
        let key = event.key().ok_or("Expected CSI function key event")?;
        assert_eq!(
            key.code,
            KeyCode::F(expected_n),
            "F{expected_n} key mismatch"
        );
    }
    Ok(())
}

#[test]
fn test_edge_special_keys() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    let special_keys = [
        (b"\x1b[2~".as_slice(), KeyCode::Insert),
        (b"\x1b[3~".as_slice(), KeyCode::Delete),
        (b"\x1b[5~".as_slice(), KeyCode::PageUp),
        (b"\x1b[6~".as_slice(), KeyCode::PageDown),
        (b"\x1b[H".as_slice(), KeyCode::Home),
        (b"\x1b[F".as_slice(), KeyCode::End),
    ];

    for (input, expected_code) in special_keys {
        let (event, consumed) = parser.parse(input)?;
        assert_eq!(consumed, input.len());
        let key = event.key().ok_or("Expected special key event")?;
        assert_eq!(
            key.code, expected_code,
            "Special key {expected_code:?} mismatch"
        );
    }
    Ok(())
}

#[test]
fn test_edge_tab_and_enter() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Tab (0x09) - returns KeyCode::Tab
    let (event, consumed) = parser.parse(&[0x09])?;
    assert_eq!(consumed, 1);
    let key = event.key().ok_or("Expected key event for Tab")?;
    assert_eq!(key.code, KeyCode::Tab, "0x09 should be Tab");

    // Enter/CR (0x0D) - returns KeyCode::Enter
    let (event, consumed) = parser.parse(&[0x0D])?;
    assert_eq!(consumed, 1);
    let key = event.key().ok_or("Expected key event for CR")?;
    assert_eq!(key.code, KeyCode::Enter, "0x0D should be Enter");

    // LF (0x0A) - also returns KeyCode::Enter for consistency
    let (event, consumed) = parser.parse(&[0x0A])?;
    assert_eq!(consumed, 1);
    let key = event.key().ok_or("Expected key event for LF")?;
    assert_eq!(key.code, KeyCode::Enter, "0x0A should be Enter");
    Ok(())
}

#[test]
fn test_edge_null_byte() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Null byte (0x00) returns Ctrl+Null
    let (event, consumed) = parser.parse(&[0x00])?;
    assert_eq!(consumed, 1);
    let key = event.key().ok_or("Expected key event for null byte")?;
    assert_eq!(key.code, KeyCode::Null, "0x00 should return KeyCode::Null");
    assert_eq!(
        key.modifiers,
        KeyModifiers::CTRL,
        "0x00 should carry the CTRL modifier"
    );

    // Differential control: space (0x20) is an unmodified printable char
    let (space_event, space_consumed) = parser.parse(&[0x20])?;
    assert_eq!(space_consumed, 1);
    let space_key = space_event.key().ok_or("Expected key event for space")?;
    assert_ne!(space_key.code, key.code);
    assert_eq!(space_key.code, KeyCode::Char(' '));
    assert_eq!(space_key.modifiers, KeyModifiers::empty());
    Ok(())
}

#[test]
fn test_edge_esc_followed_by_printable() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // ESC followed by printable char (Alt+char)
    let (event, consumed) = parser.parse(b"\x1ba")?;
    assert_eq!(consumed, 2);
    let key = event.key().ok_or("Expected key event for Alt+a")?;
    assert_eq!(key.code, KeyCode::Char('a'));
    assert!(key.alt(), "Should have Alt modifier");
    assert_eq!(key.modifiers, KeyModifiers::ALT);
    Ok(())
}

#[test]
fn test_edge_x11_mouse_boundary_coordinates() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // X11 mouse at maximum representable coordinates (223-33=190 max in standard encoding)
    // Button 0, max x (223=0xDF), max y (223)
    let input = [0x1b, b'[', b'M', 32, 223, 223];
    let (event, consumed) = parser.parse(&input)?;
    assert_eq!(consumed, 6);
    let mouse = event.mouse().ok_or("Expected mouse event for X11 report")?;
    // X11 coords are 1-indexed, so 223-33=190
    assert_eq!(mouse.x, 190, "X11 max X should be 190");
    assert_eq!(mouse.y, 190, "X11 max Y should be 190");
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    Ok(())
}

#[test]
fn test_edge_sgr_mouse_button_4_and_5() {
    let mut parser = InputParser::new();

    // Button 4 (128 + 0 = 128) and button 5 (128 + 1 = 129): the parser
    // decodes the low 2 button bits, mapping 128 to Left and 129 to Middle.
    assert_eq!(
        parser.parse(b"\x1b[<128;10;10M"),
        Ok((Event::Mouse(MouseEvent::press(9, 9, MouseButton::Left)), 13)),
        "SGR button code 128 should parse at 0-indexed (9, 9) as Left press"
    );
    assert_eq!(
        parser.parse(b"\x1b[<129;10;10M"),
        Ok((
            Event::Mouse(MouseEvent::press(9, 9, MouseButton::Middle)),
            13
        )),
        "SGR button code 129 should parse at 0-indexed (9, 9) as Middle press"
    );
    assert_eq!(
        parser.parse(b"\x1b[<128;10;10m"),
        Ok((
            Event::Mouse(MouseEvent::release(9, 9, MouseButton::Left)),
            13
        )),
        "Lowercase 'm' terminator should decode as a Release event"
    );

    // Differential control: button codes past u8::MAX are rejected.
    assert_eq!(
        parser.parse(b"\x1b[<256;10;10M"),
        Err(ParseError::UnrecognizedSequence(
            b"\x1b[<256;10;10M".to_vec()
        )),
        "SGR button code above u8::MAX must be rejected as unrecognized"
    );
}

// =========================================================================
// Upstream #1623 vector audit: rows 6 and 21-30 on InputParser
// =========================================================================

#[test]
fn test_issue_1623_alt_non_ascii_and_8bit_meta_disposition() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Rows 22-24: Alt with multi-byte UTF-8 characters (2-byte Latin, 2-byte
    // Cyrillic, 3-byte CJK).
    for (input, expected_char) in [
        ("\x1bé".as_bytes(), 'é'),
        ("\x1bж".as_bytes(), 'ж'),
        ("\x1b中".as_bytes(), '中'),
    ] {
        // Every split prefix must report Incomplete.
        for split in 1..input.len() {
            assert_eq!(
                parser.parse(&input[..split]),
                Err(ParseError::Incomplete),
                "prefix len {split} of {input:?} must wait for remaining UTF-8 bytes"
            );
        }
        let (event, consumed) = parser.parse(input)?;
        assert_eq!(consumed, input.len());
        let key = event.key().ok_or("expected key event")?;
        assert_eq!(key.code, KeyCode::Char(expected_char));
        assert_eq!(key.modifiers, KeyModifiers::ALT);
    }

    // Negative control 1: an invalid UTF-8 continuation after ESC falls back to
    // bare Escape (consuming 1 byte) rather than manufacturing Alt+char.
    let (esc_event, esc_consumed) = parser.parse(&[0x1b, 0xc3, b'a'])?;
    assert_eq!(esc_consumed, 1);
    assert_eq!(esc_event, Event::Key(KeyEvent::key(KeyCode::Esc)));

    // Negative control 2 (row 21 disposition): InputParser enforces strict
    // UTF-8, so 0xC0 is rejected as InvalidUtf8 (legacy 8-bit Meta is handled
    // by StdinParser) while the trailing 'A' parses cleanly.
    assert_eq!(parser.parse(&[0xc0, b'A']), Err(ParseError::InvalidUtf8));
    let (after_meta, consumed) = parser.parse(b"A")?;
    assert_eq!(consumed, 1);
    assert_eq!(after_meta, Event::Key(KeyEvent::char('A')));
    Ok(())
}

#[test]
fn test_issue_1623_osc_replies_and_cut_short_osc() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Row 6: ESC followed by BEL-terminated OSC 11 reply.
    let row6 = b"\x1b\x1b]11;rgb:0000/0000/0000\x07";
    let (esc_event, esc_consumed) = parser.parse(row6)?;
    assert_eq!(esc_consumed, 1);
    assert_eq!(esc_event, Event::Key(KeyEvent::key(KeyCode::Esc)));
    assert_eq!(
        parser.parse(&row6[1..]),
        Err(ParseError::UnrecognizedSequence(row6[1..].to_vec()))
    );

    // ST-terminated OSC 10 reply completes cleanly and waits on a trailing ESC.
    let osc10 = b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\";
    assert_eq!(
        parser.parse(&osc10[..osc10.len() - 1]),
        Err(ParseError::Incomplete)
    );
    assert_eq!(
        parser.parse(osc10),
        Err(ParseError::UnrecognizedSequence(osc10.to_vec()))
    );

    // Row 30: OSC cut short by ESC [ A yields the prefix as UnrecognizedSequence
    // and leaves ESC [ A intact for the next call.
    let row30 = b"\x1b]foo\x1b[A";
    assert_eq!(
        parser.parse(row30),
        Err(ParseError::UnrecognizedSequence(b"\x1b]foo".to_vec()))
    );
    let (up_event, up_consumed) = parser.parse(&row30[5..])?;
    assert_eq!(up_consumed, 3);
    assert_eq!(up_event, Event::Key(KeyEvent::key(KeyCode::Up)));

    // Negative control 1: UTF-8 continuation byte 0x9C inside an OSC is never
    // treated as an 8-bit ST terminator.
    let utf8_osc = b"\x1b]0;\xc3\x9cz\x07";
    assert_eq!(
        parser.parse(utf8_osc),
        Err(ParseError::UnrecognizedSequence(utf8_osc.to_vec()))
    );

    // Negative control 2: an OSC exceeding MAX_DCS_LENGTH returns SequenceTooLong.
    let mut overlong = b"\x1b]".to_vec();
    overlong.extend(std::iter::repeat_n(b'x', MAX_DCS_LENGTH));
    overlong.push(0x07);
    assert_eq!(parser.parse(&overlong), Err(ParseError::SequenceTooLong));
    Ok(())
}

#[test]
fn test_issue_1623_sgr_wheel_release_is_unrecognized() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Rows 25-26: SGR wheel-up and wheel-down releases (lowercase `m` with the
    // scroll bit set and motion clear) are unrecognized stray reports.
    for seq in [
        b"\x1b[<64;11;6m".as_slice(),
        b"\x1b[<65;11;6m".as_slice(),
        b"\x1b[<68;11;6m".as_slice(),
    ] {
        assert_eq!(
            parser.parse(seq),
            Err(ParseError::UnrecognizedSequence(seq.to_vec())),
            "wheel release {seq:?} must not decode as MouseEventKind::Release"
        );
    }

    // Row 27: press, drag, wheel-up, stray wheel-up release, drag via InputBuffer.
    let mut buffer = crate::input::InputBuffer::new();
    let row27 = b"\x1b[<0;1;1M\x1b[<32;4;1M\x1b[<64;4;1M\x1b[<64;4;1m\x1b[<32;9;1M";
    let (events, unrec) = buffer.feed_with_unrecognized(row27, &mut parser);
    assert_eq!(
        events,
        vec![
            Event::Mouse(MouseEvent::press(0, 0, MouseButton::Left)),
            Event::Mouse(MouseEvent::new(
                3,
                0,
                MouseButton::Left,
                MouseEventKind::Move
            )),
            Event::Mouse(MouseEvent::new(
                3,
                0,
                MouseButton::None,
                MouseEventKind::ScrollUp
            )),
            Event::Mouse(MouseEvent::new(
                8,
                0,
                MouseButton::Left,
                MouseEventKind::Move
            )),
        ]
    );
    assert_eq!(unrec, vec![b"\x1b[<64;4;1m".to_vec()]);

    // Negative controls: wheel press (`M`) still emits ScrollUp/ScrollDown and
    // left-button release (`0;...m`) still emits Release.
    let (scroll_up, _) = parser.parse(b"\x1b[<64;11;6M")?;
    assert_eq!(
        scroll_up.mouse().ok_or("expected mouse event")?.kind,
        MouseEventKind::ScrollUp
    );
    let (release_left, _) = parser.parse(b"\x1b[<0;11;6m")?;
    assert_eq!(
        release_left,
        Event::Mouse(MouseEvent::release(10, 5, MouseButton::Left))
    );
    Ok(())
}

#[test]
fn test_issue_1623_x10_coord_zero_and_cut_short_report() -> Result<(), TestError> {
    let mut parser = InputParser::new();

    // Row 28: X10 press with coordinate byte 0 wraps modulo 256 to (223, 223).
    let row28 = [0x1b, b'[', b'M', 32, 0, 0];
    let (event, consumed) = parser.parse(&row28)?;
    assert_eq!(consumed, 6);
    assert_eq!(
        event,
        Event::Mouse(MouseEvent::press(223, 223, MouseButton::Left))
    );

    // Row 29: X10 report cut short by ESC [ A returns the prefix before ESC
    // and leaves ESC [ A to parse as Up.
    let row29 = b"\x1b[M \x1b[A";
    assert_eq!(
        parser.parse(row29),
        Err(ParseError::UnrecognizedSequence(b"\x1b[M ".to_vec()))
    );
    let (up_event, up_consumed) = parser.parse(&row29[4..])?;
    assert_eq!(up_consumed, 3);
    assert_eq!(up_event, Event::Key(KeyEvent::key(KeyCode::Up)));

    // Short X10 reports (< 6 bytes) without an interrupting ESC wait for bytes.
    assert_eq!(parser.parse(b"\x1b[M "), Err(ParseError::Incomplete));
    assert_eq!(parser.parse(b"\x1b[M !"), Err(ParseError::Incomplete));

    // Negative control: non-zero control bytes (1..=32) are rejected rather
    // than wrapping into bogus coordinates.
    let bad_coord = [0x1b, b'[', b'M', 32, 1, 33];
    assert_eq!(
        parser.parse(&bad_coord),
        Err(ParseError::UnrecognizedSequence(bad_coord.to_vec()))
    );
    Ok(())
}

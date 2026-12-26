use super::*;

#[derive(Debug)]
struct LocalTestError(String);

impl std::fmt::Display for LocalTestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&'static str> for LocalTestError {
    fn from(s: &'static str) -> Self {
        Self(s.to_string())
    }
}

impl From<String> for LocalTestError {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<ParseError> for LocalTestError {
    fn from(err: ParseError) -> Self {
        Self(err.to_string())
    }
}

#[test]
fn test_parse_sgr_mouse_motion() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_motion: Testing mouse motion (drag)");
    let mut parser = InputParser::new();

    // Motion with left button held: 32 (motion flag) + 0 (left) = 32
    let input = b"\x1b[<32;50;25M";
    eprintln!("[TEST] Input: {:?}", input);
    eprintln!("[TEST] Button byte: 32 (motion with left button)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!(
        "[TEST] Kind: {:?}, Button: {:?}, Position: ({}, {})",
        mouse.kind, mouse.button, mouse.x, mouse.y
    );
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.kind, MouseEventKind::Move);
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.x, 49);
    assert_eq!(mouse.y, 24);
    eprintln!("[TEST] PASS: Motion event detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_large_coordinates() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_large_coordinates: Testing large terminal coordinates");
    let mut parser = InputParser::new();

    // Large coordinates (common in high-res terminals)
    let input = b"\x1b[<0;999;500M";
    eprintln!("[TEST] Input: {:?}", input);
    eprintln!("[TEST] Testing coordinates (999, 500)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!("[TEST] Parsed coordinates: ({}, {})", mouse.x, mouse.y);
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.x, 998, "X should be 999-1=998 (0-indexed)");
    assert_eq!(mouse.y, 499, "Y should be 500-1=499 (0-indexed)");
    eprintln!("[TEST] PASS: Large coordinates handled correctly");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_all_buttons_release() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_all_buttons_release: Testing button release");
    let mut parser = InputParser::new();

    // Left release (lowercase m)
    let (event, _) = parser.parse(b"\x1b[<0;10;5m")?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!("[TEST] Left release: kind={:?}", mouse.kind);
    assert_eq!(mouse.kind, MouseEventKind::Release);
    assert_eq!(mouse.button, MouseButton::Left);

    // Middle release
    let (event, _) = parser.parse(b"\x1b[<1;10;5m")?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!("[TEST] Middle release: kind={:?}", mouse.kind);
    assert_eq!(mouse.kind, MouseEventKind::Release);
    assert_eq!(mouse.button, MouseButton::Middle);

    // Right release
    let (event, _) = parser.parse(b"\x1b[<2;10;5m")?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!("[TEST] Right release: kind={:?}", mouse.kind);
    assert_eq!(mouse.kind, MouseEventKind::Release);
    assert_eq!(mouse.button, MouseButton::Right);

    eprintln!("[TEST] PASS: All button releases detected");
    Ok(())
}

#[test]
fn test_parse_x11_mouse_basic() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_x11_mouse_basic: Testing legacy X11 mouse encoding");
    let mut parser = InputParser::new();

    // X11 encoding: ESC[M followed by button+32, x+33, y+33
    // The x and y values are 1-indexed in protocol, +32 to avoid control chars
    // We subtract 33 to get 0-indexed coords (consistent with SGR)
    // Left click at (10, 5) in 0-indexed coords: button=0+32=32=' ', x=10+33=43='+', y=5+33=38='&'
    let input = b"\x1b[M +&";
    eprintln!("[TEST] Input bytes: {:02x?}", input);
    eprintln!("[TEST] X11 encoding: button=' '(32), x='+'(43-33=10), y='&'(38-33=5)");

    let (event, consumed) = parser.parse(input)?;
    eprintln!("[TEST] Consumed: {} bytes", consumed);

    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!(
        "[TEST] Parsed: button={:?} at ({}, {})",
        mouse.button, mouse.x, mouse.y
    );

    // X11 now returns 0-indexed coords (consistent with SGR)
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.x, 10);
    assert_eq!(mouse.y, 5);
    eprintln!("[TEST] PASS: X11 mouse encoding parsed correctly");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_coordinate_boundary() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_coordinate_boundary: Testing coordinate edge cases");
    let mut parser = InputParser::new();

    // Minimum coordinates (1,1) -> (0,0)
    let (event, _) = parser.parse(b"\x1b[<0;1;1M")?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!("[TEST] Min coords (1,1) -> ({}, {})", mouse.x, mouse.y);
    assert_eq!(mouse.x, 0);
    assert_eq!(mouse.y, 0);

    // Very large coordinates
    let (event, _) = parser.parse(b"\x1b[<0;9999;9999M")?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!(
        "[TEST] Large coords (9999,9999) -> ({}, {})",
        mouse.x, mouse.y
    );
    assert_eq!(mouse.x, 9998);
    assert_eq!(mouse.y, 9998);

    eprintln!("[TEST] PASS: Coordinate boundaries handled correctly");
    Ok(())
}

// =========================================================================
// Additional Input Event Parsing Tests
// =========================================================================

#[test]
fn test_parse_ctrl_sequences_all() -> Result<(), LocalTestError> {
    // Test Ctrl+A through Ctrl+Z (bytes 0x01 to 0x1a)
    // Note: Some control characters have special key codes:
    // - 0x08 (Ctrl+H) -> Backspace with no modifiers, as upstream
    // - 0x09 (Ctrl+I) -> Tab
    // - 0x0A (Ctrl+J) -> Enter (LF)
    // - 0x0D (Ctrl+M) -> Enter (CR)
    let mut parser = InputParser::new();

    for (i, expected_char) in ('a'..='z').enumerate() {
        let ctrl_byte = (i + 1) as u8;
        let (event, consumed) = parser.parse(&[ctrl_byte])?;
        assert_eq!(consumed, 1);

        let key = event.key().ok_or("Should be key event")?;

        // Handle special cases
        match ctrl_byte {
            0x08 => {
                assert_eq!(key.code, KeyCode::Backspace, "0x08 should be Backspace");
                assert!(
                    key.modifiers.is_empty(),
                    "0x08 should carry no modifiers, got {:?}",
                    key.modifiers
                );
            }
            0x09 => assert_eq!(key.code, KeyCode::Tab, "0x09 should be Tab"),
            0x0A => assert_eq!(key.code, KeyCode::Enter, "0x0A should be Enter"),
            0x0D => assert_eq!(key.code, KeyCode::Enter, "0x0D should be Enter"),
            _ => {
                assert_eq!(key.code, KeyCode::Char(expected_char));
                assert!(
                    key.ctrl(),
                    "Ctrl modifier should be set for byte 0x{:02x}",
                    ctrl_byte
                );
            }
        }
    }
    Ok(())
}

#[test]
fn test_parse_function_keys_f1_f12() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();

    // F1-F4 use SS3 sequences (ESC O P/Q/R/S)
    let ss3_keys = [(b"P", 1), (b"Q", 2), (b"R", 3), (b"S", 4)];
    for (suffix, num) in ss3_keys {
        let mut input = vec![0x1b, b'O'];
        input.push(suffix[0]);
        let (event, _) = parser.parse(&input)?;
        let key = event.key().ok_or("Should be key event")?;
        assert_eq!(
            key.code,
            KeyCode::F(num),
            "F{} should be parsed from SS3",
            num
        );
    }

    // F5-F12 use CSI sequences with tilde
    let csi_keys = [
        (15, 5),
        (17, 6),
        (18, 7),
        (19, 8),
        (20, 9),
        (21, 10),
        (23, 11),
        (24, 12),
    ];
    for (num_code, f_num) in csi_keys {
        let input = format!("\x1b[{}~", num_code);
        let (event, _) = parser.parse(input.as_bytes())?;
        let key = event.key().ok_or("Should be key event")?;
        assert_eq!(
            key.code,
            KeyCode::F(f_num),
            "F{} should be parsed from CSI {}~",
            f_num,
            num_code
        );
    }
    Ok(())
}

#[test]
fn test_parse_special_keys_navigation() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();

    // Home, End via CSI H/F
    let (event, _) = parser.parse(b"\x1b[H")?;
    assert_eq!(
        event.key().ok_or("Should be key event")?.code,
        KeyCode::Home
    );

    let (event, _) = parser.parse(b"\x1b[F")?;
    assert_eq!(event.key().ok_or("Should be key event")?.code, KeyCode::End);

    // Insert, Delete, PageUp, PageDown via tilde sequences
    let tilde_keys = [
        (2, KeyCode::Insert),
        (3, KeyCode::Delete),
        (5, KeyCode::PageUp),
        (6, KeyCode::PageDown),
    ];
    for (num, expected_code) in tilde_keys {
        let input = format!("\x1b[{}~", num);
        let (event, _) = parser.parse(input.as_bytes())?;
        assert_eq!(
            event.key().ok_or("Should be key event")?.code,
            expected_code
        );
    }
    Ok(())
}

#[test]
fn test_parse_all_arrow_keys() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();

    let arrows = [
        (b'A', KeyCode::Up),
        (b'B', KeyCode::Down),
        (b'C', KeyCode::Right),
        (b'D', KeyCode::Left),
    ];

    for (char_code, expected_key) in arrows {
        let input = [0x1b, b'[', char_code];
        let (event, consumed) = parser.parse(&input)?;
        assert_eq!(consumed, 3);
        assert_eq!(event.key().ok_or("Should be key event")?.code, expected_key);
    }
    Ok(())
}

#[test]
fn test_parse_malformed_sequence() {
    let mut parser = InputParser::new();

    // Unknown CSI sequence
    let result = parser.parse(b"\x1b[999Z");
    assert!(matches!(result, Err(ParseError::UnrecognizedSequence(_))));

    // Unknown tilde sequence
    let result = parser.parse(b"\x1b[999~");
    assert!(matches!(result, Err(ParseError::UnrecognizedSequence(_))));
}

#[test]
fn test_parse_empty_input() {
    let mut parser = InputParser::new();
    let result = parser.parse(&[]);
    assert_eq!(result, Err(ParseError::Empty));
}

#[test]
fn test_parse_incomplete_csi() {
    let mut parser = InputParser::new();

    // Just ESC [
    let result = parser.parse(b"\x1b[");
    assert_eq!(result, Err(ParseError::Incomplete));

    // ESC [ with parameters but no terminator
    let result = parser.parse(b"\x1b[1;2");
    assert_eq!(result, Err(ParseError::Incomplete));
}

// =========================================================================
// Sequence Length Limit Tests
// =========================================================================

#[test]
fn test_csi_sequence_too_long() {
    let mut parser = InputParser::new();

    // Create a CSI sequence that exceeds MAX_CSI_LENGTH (256 bytes)
    // ESC [ followed by 300 digits (no terminator)
    let mut long_csi = vec![0x1b, b'['];
    long_csi.extend(std::iter::repeat_n(b'0', 300));

    let result = parser.parse(&long_csi);
    assert_eq!(
        result,
        Err(ParseError::SequenceTooLong),
        "CSI sequence exceeding MAX_CSI_LENGTH should return SequenceTooLong"
    );
}

#[test]
fn test_csi_sequence_at_limit() {
    let mut parser = InputParser::new();

    // Create a CSI sequence just under MAX_CSI_LENGTH (256 bytes)
    // ESC [ followed by 250 digits + terminator
    let mut valid_csi = vec![0x1b, b'['];
    valid_csi.extend(std::iter::repeat_n(b'9', 250));
    valid_csi.push(b'~'); // Valid terminator

    let result = parser.parse(&valid_csi);
    // Should return UnrecognizedSequence with the full sequence, NOT SequenceTooLong
    assert_ne!(
        result,
        Err(ParseError::SequenceTooLong),
        "CSI sequence under MAX_CSI_LENGTH should not return SequenceTooLong"
    );
    assert_eq!(result, Err(ParseError::UnrecognizedSequence(valid_csi)));

    // Exact maximum accepted parameter count (MAX_CSI_LENGTH - 1)
    let mut max_accepted = vec![0x1b, b'['];
    max_accepted.extend(std::iter::repeat_n(b'9', MAX_CSI_LENGTH - 1));
    max_accepted.push(b'~');
    let max_result = parser.parse(&max_accepted);
    assert_eq!(
        max_result,
        Err(ParseError::UnrecognizedSequence(max_accepted))
    );

    // One parameter byte past the accepted limit triggers SequenceTooLong
    let mut over_limit = vec![0x1b, b'['];
    over_limit.extend(std::iter::repeat_n(b'9', MAX_CSI_LENGTH));
    over_limit.push(b'~');
    assert_eq!(parser.parse(&over_limit), Err(ParseError::SequenceTooLong));
}

#[test]
fn test_dcs_sequence_too_long() {
    let mut parser = InputParser::new();

    // Create a DCS sequence that exceeds MAX_DCS_LENGTH (64KB)
    // ESC P followed by 70KB of data (no terminator)
    let mut long_dcs = vec![0x1b, b'P'];
    long_dcs.extend(std::iter::repeat_n(b'X', 70 * 1024));

    let result = parser.parse(&long_dcs);
    assert_eq!(
        result,
        Err(ParseError::SequenceTooLong),
        "DCS sequence exceeding MAX_DCS_LENGTH should return SequenceTooLong"
    );
}

#[test]
fn test_dcs_sequence_at_limit() {
    let mut parser = InputParser::new();

    // Create a DCS sequence under MAX_DCS_LENGTH (64KB) with terminator
    // ESC P followed by 60KB of data + ESC \
    let mut valid_dcs = vec![0x1b, b'P'];
    valid_dcs.extend(std::iter::repeat_n(b'X', 60 * 1024));
    valid_dcs.extend_from_slice(b"\x1b\\"); // ST terminator

    let result = parser.parse(&valid_dcs);
    // Should return UnrecognizedSequence (since we don't handle DCS content), not SequenceTooLong
    assert_ne!(
        result,
        Err(ParseError::SequenceTooLong),
        "DCS sequence under MAX_DCS_LENGTH should not return SequenceTooLong"
    );
    assert_eq!(result, Err(ParseError::UnrecognizedSequence(valid_dcs)));

    // Exact maximum accepted payload length (MAX_DCS_LENGTH - 1)
    let mut max_accepted = vec![0x1b, b'P'];
    max_accepted.extend(std::iter::repeat_n(b'X', MAX_DCS_LENGTH - 1));
    max_accepted.extend_from_slice(b"\x1b\\");
    let max_result = parser.parse(&max_accepted);
    assert_eq!(
        max_result,
        Err(ParseError::UnrecognizedSequence(max_accepted))
    );

    // One payload byte past the accepted limit triggers SequenceTooLong
    let mut over_limit = vec![0x1b, b'P'];
    over_limit.extend(std::iter::repeat_n(b'X', MAX_DCS_LENGTH));
    over_limit.extend_from_slice(b"\x1b\\");
    assert_eq!(parser.parse(&over_limit), Err(ParseError::SequenceTooLong));
}

#[test]
fn test_parse_invalid_utf8() {
    let mut parser = InputParser::new();

    // Invalid UTF-8 continuation byte without start
    let result = parser.parse(&[0x80]);
    assert!(matches!(result, Err(ParseError::InvalidUtf8)));

    // Incomplete UTF-8 (2-byte sequence with only first byte)
    let result = parser.parse(&[0xc3]); // Start of 2-byte sequence
    assert_eq!(result, Err(ParseError::Incomplete));
}

#[test]
fn test_parse_invalid_utf8_in_csi_params() {
    // Tests Standardize UTF-8 error handling in parser
    let mut parser = InputParser::new();

    // Invalid UTF-8 in arrow key modifiers (CSI params)
    // ESC [ <invalid-utf8> A  (Up arrow with invalid UTF-8 modifier params)
    let result = parser.parse(&[0x1b, b'[', 0x80, b'A']);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "Invalid UTF-8 in CSI arrow key params should return InvalidUtf8"
    );

    // Invalid UTF-8 in tilde sequence (e.g., F5 key)
    // ESC [ <invalid-utf8> ~
    let result = parser.parse(&[0x1b, b'[', 0x80, b'~']);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "Invalid UTF-8 in tilde key params should return InvalidUtf8"
    );

    // Invalid UTF-8 in resize sequence
    // ESC [ 8 ; <invalid-utf8> ; 80 t
    let result = parser.parse(&[0x1b, b'[', b'8', b';', 0x80, b';', b'8', b'0', b't']);
    assert_eq!(
        result,
        Err(ParseError::InvalidUtf8),
        "Invalid UTF-8 in resize params should return InvalidUtf8"
    );
}

#[test]
fn test_parse_null_character() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(&[0x00])?;
    let key = event.key().ok_or("Should be key event")?;
    assert_eq!(consumed, 1);
    assert_eq!(key.code, KeyCode::Null);
    assert_eq!(key.modifiers, KeyModifiers::CTRL);
    assert!(key.ctrl());
    assert!(!key.alt());
    assert!(!key.shift());
    Ok(())
}

#[test]
fn test_parse_double_escape() -> Result<(), LocalTestError> {
    // "ESC ESC" alone waits: the caller's timeout flush reports it as
    // Alt+Escape (upstream #1623 row 35). A third ESC makes the first
    // one a bare Escape (row 11).
    let mut parser = InputParser::new();
    assert_eq!(parser.parse(b"\x1b\x1b"), Err(ParseError::Incomplete));
    let (event, consumed) = parser.parse(b"\x1b\x1b\x1b")?;
    let key = event.key().ok_or("Should be key event")?;
    assert_eq!(consumed, 1);
    assert_eq!(key.code, KeyCode::Esc);
    assert_eq!(key.modifiers, KeyModifiers::empty());
    Ok(())
}

#[test]
fn test_parse_resize_event() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let input = b"\x1b[8;50;120t";
    let (event, consumed) = parser.parse(input)?;
    let resize = event.resize().ok_or("Expected Resize event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(resize.width, 120);
    assert_eq!(resize.height, 50);
    Ok(())
}

// =========================================================================
// Resize parsing error tests
// =========================================================================

#[test]
fn test_parse_resize_invalid_height() {
    let mut parser = InputParser::new();
    // Height with non-digit CSI parameter bytes should fail
    // Using '<' (0x3C) which is a valid CSI parameter byte but not a digit
    let result = parser.parse(b"\x1b[8;<10;120t");
    assert_eq!(
        result,
        Err(ParseError::InvalidResizeFormat),
        "Non-numeric height should return error"
    );
}

#[test]
fn test_parse_resize_invalid_width() {
    let mut parser = InputParser::new();
    // Width with non-digit CSI parameter bytes should fail
    let result = parser.parse(b"\x1b[8;50;>80t");
    assert_eq!(
        result,
        Err(ParseError::InvalidResizeFormat),
        "Non-numeric width should return error"
    );
}

#[test]
fn test_parse_resize_overflow_dimensions() {
    let mut parser = InputParser::new();
    // Dimensions that overflow u16 should return error
    let result = parser.parse(b"\x1b[8;99999;120t");
    assert_eq!(
        result,
        Err(ParseError::InvalidResizeFormat),
        "Overflow height should return error"
    );
}

#[test]
fn test_parse_resize_empty_values() {
    let mut parser = InputParser::new();
    // Empty height/width should return error
    let result = parser.parse(b"\x1b[8;;t");
    assert_eq!(
        result,
        Err(ParseError::InvalidResizeFormat),
        "Empty height/width should return error"
    );
}

#[test]
fn test_parse_resize_zero_dimensions() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    // Zero dimensions should be parsed as valid (terminal might report this)
    let input = b"\x1b[8;0;0t";
    let (event, consumed) = parser.parse(input)?;
    let resize = event.resize().ok_or("Expected Resize event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(resize.width, 0);
    assert_eq!(resize.height, 0);
    Ok(())
}

#[test]
fn test_parse_resize_large_dimensions() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    // Large valid dimensions should work
    let input = b"\x1b[8;1000;2000t";
    let (event, consumed) = parser.parse(input)?;
    let resize = event.resize().ok_or("Expected Resize event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(resize.width, 2000);
    assert_eq!(resize.height, 1000);
    Ok(())
}

#[test]
fn test_parse_keyboard_with_all_modifiers() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();

    // Ctrl+Shift+Alt+Up: ESC [ 1 ; 8 A (8 = 1 + 1(shift) + 2(alt) + 4(ctrl))
    let input = b"\x1b[1;8A";
    let (event, consumed) = parser.parse(input)?;
    let key = event.key().ok_or("Should be key event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(key.code, KeyCode::Up);
    assert_eq!(
        key.modifiers,
        KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CTRL
    );
    assert!(key.shift(), "Shift should be set");
    assert!(key.alt(), "Alt should be set");
    assert!(key.ctrl(), "Ctrl should be set");
    Ok(())
}

#[test]
fn test_x11_mouse_with_modifiers() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();

    // X11 with Shift: button=0 + shift(4) + offset(32) = 36
    // '$'=36, '+'=43, '&'=38
    let input = b"\x1b[M$+&";
    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    assert_eq!((mouse.x, mouse.y), (10, 5));
    assert!(
        mouse.shift,
        "Shift modifier should be detected in X11 encoding"
    );
    assert!(!mouse.alt);
    assert!(!mouse.ctrl);

    // X11 with Shift+Alt+Ctrl: button=0 + shift(4) + alt(8) + ctrl(16) + offset(32) = 60 ('<')
    let all_mods_input = b"\x1b[M<+&";
    let (all_event, all_consumed) = parser.parse(all_mods_input)?;
    let all_mouse = all_event.mouse().ok_or("Should be a mouse event")?;
    assert_eq!(all_consumed, all_mods_input.len());
    assert_eq!(
        *all_mouse,
        MouseEvent::new(10, 5, MouseButton::Left, MouseEventKind::Press)
            .with_modifiers(true, true, true)
    );
    assert_ne!(mouse, all_mouse);
    Ok(())
}

// =========================================================================
// Paste Buffer Overflow Tests
// =========================================================================

#[test]
fn test_paste_buffer_overflow_single_chunk() {
    eprintln!("[TEST] test_paste_buffer_overflow_single_chunk: Testing overflow in single chunk");
    let mut parser = InputParser::new();

    // Enter paste mode
    let result = parser.parse(b"\x1b[200~");
    assert_eq!(result, Err(ParseError::Incomplete));
    assert!(parser.in_paste, "Should be in paste mode");

    // Create content larger than MAX_PASTE_BUFFER_SIZE (4 MiB)
    let oversized_content: Vec<u8> = vec![b'X'; MAX_PASTE_BUFFER_SIZE + 1];
    let result = parser.parse(&oversized_content);

    eprintln!("[TEST] Result: {:?}", result);
    assert_eq!(
        result,
        Err(ParseError::PasteBufferOverflow),
        "Should return PasteBufferOverflow error"
    );
    assert!(
        !parser.in_paste,
        "Parser should exit paste mode after overflow"
    );
    assert!(
        parser.paste_buffer.is_empty(),
        "Paste buffer should be cleared after overflow"
    );
    eprintln!("[TEST] PASS: Single chunk overflow handled correctly");
}

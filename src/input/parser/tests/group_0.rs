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

impl From<ParseError> for LocalTestError {
    fn from(err: ParseError) -> Self {
        Self(err.to_string())
    }
}

#[test]
fn parse_modifiers_rejects_invalid_utf8() {
    let parser = InputParser::new();
    assert_eq!(
        parser.parse_modifiers(&[0xff]),
        Err(ParseError::InvalidUtf8)
    );
}

#[test]
fn take_paste_content_rejects_lossy_overflow() {
    let mut parser = InputParser::new();
    parser.paste_buffer = vec![0xff; MAX_PASTE_BUFFER_SIZE / 3 + 1];
    assert_eq!(
        parser.take_paste_content(),
        Err(ParseError::PasteBufferOverflow)
    );
}

#[test]
fn test_parse_char() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(b"a")?;
    assert_eq!(consumed, 1);
    assert_eq!(event, Event::Key(KeyEvent::char('a')));
    let (other, other_consumed) = parser.parse(b"b")?;
    assert_eq!(other_consumed, 1);
    assert_ne!(event, other);
    Ok(())
}

#[test]
fn test_parse_ctrl_c() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(&[0x03])?;
    assert_eq!(consumed, 1);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('c'));
    assert_eq!(key.modifiers, KeyModifiers::CTRL);
    assert!(key.is_ctrl_c());
    assert_eq!(event, Event::Key(KeyEvent::with_ctrl(KeyCode::Char('c'))));
    Ok(())
}

#[test]
fn test_parse_escape() {
    let mut parser = InputParser::new();
    let result = parser.parse(b"\x1b");
    assert_eq!(result, Err(ParseError::Incomplete));
}

#[test]
fn test_parse_arrow_up() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(b"\x1b[A")?;
    assert_eq!(consumed, 3);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Up);
    assert_eq!(key.modifiers, KeyModifiers::empty());
    assert_eq!(event, Event::Key(KeyEvent::key(KeyCode::Up)));
    Ok(())
}

#[test]
fn test_parse_arrow_with_modifiers() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    // Shift+Up: ESC [ 1 ; 2 A
    let input = b"\x1b[1;2A";
    let (event, consumed) = parser.parse(input)?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(key.code, KeyCode::Up);
    assert_eq!(key.modifiers, KeyModifiers::SHIFT);
    assert!(key.shift());
    assert!(!key.ctrl());
    assert!(!key.alt());
    Ok(())
}

#[test]
fn test_parse_f1() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(b"\x1bOP")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(consumed, 3);
    assert_eq!(key.code, KeyCode::F(1));
    assert_eq!(key.modifiers, KeyModifiers::empty());
    Ok(())
}

#[test]
fn test_parse_delete() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(b"\x1b[3~")?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(consumed, 4);
    assert_eq!(key.code, KeyCode::Delete);
    assert_eq!(key.modifiers, KeyModifiers::empty());
    Ok(())
}

#[test]
fn test_parse_alt_key() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(b"\x1bx")?;
    assert_eq!(consumed, 2);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('x'));
    assert_eq!(key.modifiers, KeyModifiers::ALT);
    assert!(key.alt());
    Ok(())
}

#[test]
fn test_parse_sgr_mouse() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    // Left click at (10, 5): ESC [ < 0 ; 11 ; 6 M
    let input = b"\x1b[<0;11;6M";
    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("expected mouse event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.x, 10);
    assert_eq!(mouse.y, 5);
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_release() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    // Left release at (10, 5): ESC [ < 0 ; 11 ; 6 m
    let input = b"\x1b[<0;11;6m";
    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("expected mouse event")?;
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.x, 10);
    assert_eq!(mouse.y, 5);
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.kind, MouseEventKind::Release);
    Ok(())
}

#[test]
fn test_parse_utf8() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse("日".as_bytes())?;
    assert_eq!(consumed, 3);
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(key.code, KeyCode::Char('日'));
    assert_eq!(key.modifiers, KeyModifiers::empty());
    assert_eq!(event, Event::Key(KeyEvent::char('日')));
    Ok(())
}

#[test]
fn test_parse_focus() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (gained, consumed_in) = parser.parse(b"\x1b[I")?;
    assert_eq!(consumed_in, 3);
    assert_eq!(gained, Event::FocusGained);

    let (lost, consumed_out) = parser.parse(b"\x1b[O")?;
    assert_eq!(consumed_out, 3);
    assert_eq!(lost, Event::FocusLost);
    assert_ne!(gained, lost);
    Ok(())
}

#[test]
fn test_parse_backspace() -> Result<(), LocalTestError> {
    let mut parser = InputParser::new();
    let (event, consumed) = parser.parse(&[0x7f])?;
    let key = event.key().ok_or("expected key event")?;
    assert_eq!(consumed, 1);
    assert_eq!(key.code, KeyCode::Backspace);

    // ESC DEL and ESC BS are one Alt+Backspace, as upstream parses them,
    // and the byte after the pair still parses on its own.
    let alt_backspace = Event::Key(KeyEvent::with_alt(KeyCode::Backspace));
    for input in [b"\x1b\x7fa", b"\x1b\x08a"] {
        assert_eq!(
            parser.parse(input),
            Ok((alt_backspace.clone(), 2)),
            "{input:?}"
        );
        assert_eq!(
            parser.parse(&input[2..]),
            Ok((Event::Key(KeyEvent::char('a')), 1)),
            "{input:?}"
        );
    }

    // A lone ESC held by InputBuffer joins a DEL from a later read, as
    // upstream joins them before its ESC timeout. After a timeout feed
    // the ESC is Escape and the later DEL is a plain Backspace.
    let mut held = crate::input::InputBuffer::new();
    assert!(
        held.feed(b"\x1b", &mut parser).is_empty(),
        "expected empty, got {:?}",
        held.feed(b"\x1b", &mut parser)
    );
    assert_eq!(held.feed(&[0x7f], &mut parser), vec![alt_backspace]);
    assert!(
        held.feed(b"\x1b", &mut parser).is_empty(),
        "expected empty, got {:?}",
        held.feed(b"\x1b", &mut parser)
    );
    assert_eq!(
        held.feed(&[], &mut parser),
        vec![Event::Key(KeyEvent::key(KeyCode::Esc))]
    );
    assert_eq!(
        held.feed(&[0x7f], &mut parser),
        vec![Event::Key(KeyEvent::key(KeyCode::Backspace))]
    );
    Ok(())
}

#[test]
fn test_bracketed_paste_simple() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_bracketed_paste_simple: Testing basic paste flow");
    let mut parser = InputParser::new();

    // Send paste start sequence: ESC [ 200 ~
    eprintln!("[TEST] Sending paste start sequence ESC[200~");
    let result = parser.parse(b"\x1b[200~");
    eprintln!("[TEST] Result after paste start: {result:?}");
    assert_eq!(
        result,
        Err(ParseError::Incomplete),
        "Paste start should return Incomplete"
    );
    assert!(parser.in_paste, "Parser should enter paste mode");

    // Send paste content with end sequence: hello ESC [ 201 ~
    eprintln!("[TEST] Sending paste content 'hello' with end sequence");
    let (event, consumed) = parser.parse(b"hello\x1b[201~")?;
    eprintln!("[TEST] Consumed {consumed} bytes, event: {event:?}");
    assert_eq!(consumed, 11); // 5 for "hello" + 6 for end sequence
    let paste = event.paste().ok_or("Should be a paste event")?;
    assert_eq!(paste.content, "hello");
    assert!(!parser.in_paste, "Parser should exit paste mode");
    eprintln!("[TEST] SUCCESS: Basic paste flow works correctly");
    Ok(())
}

#[test]
fn test_bracketed_paste_multiline() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_bracketed_paste_multiline: Testing multiline paste");
    let mut parser = InputParser::new();

    // Start paste mode
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Multi-line content
    let content = b"line1\nline2\nline3\x1b[201~";
    eprintln!(
        "[TEST] Sending multiline content: {:?}",
        String::from_utf8_lossy(&content[..15])
    );
    let (event, consumed) = parser.parse(content)?;
    let paste = event.paste().ok_or("Should be a paste event")?;
    eprintln!("[TEST] Received paste content: {:?}", paste.content);
    assert_eq!(consumed, content.len());
    assert_eq!(paste.content, "line1\nline2\nline3");
    assert!(!parser.in_paste);
    eprintln!("[TEST] SUCCESS: Multiline paste works correctly");
    Ok(())
}

#[test]
fn test_bracketed_paste_with_escapes() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_bracketed_paste_with_escapes: Testing paste with embedded escapes");
    let mut parser = InputParser::new();

    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Paste content containing escape characters (but not the end sequence)
    let content = b"text with \x1b escape\x1b[201~";
    eprintln!("[TEST] Sending content with embedded escape byte");
    let (event, consumed) = parser.parse(content)?;
    let paste = event.paste().ok_or("Should be a paste event")?;
    eprintln!("[TEST] Received paste content: {:?}", paste.content);
    assert_eq!(consumed, content.len());
    assert!(paste.content.contains('\x1b'));
    assert_eq!(paste.content, "text with \x1b escape");
    assert!(!parser.in_paste);
    eprintln!("[TEST] SUCCESS: Paste with embedded escapes works correctly");
    Ok(())
}

#[test]
fn test_bracketed_paste_chunked() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_bracketed_paste_chunked: Testing chunked paste delivery");
    let mut parser = InputParser::new();

    // Start paste
    eprintln!("[TEST] Sending paste start");
    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // First chunk (no end sequence)
    eprintln!("[TEST] Sending first chunk 'hello '");
    let result = parser.parse(b"hello ");
    eprintln!("[TEST] First chunk result: {result:?}");
    assert_eq!(result, Err(ParseError::Incomplete));
    assert!(parser.in_paste, "Should still be in paste mode");

    // Second chunk with end sequence
    eprintln!("[TEST] Sending second chunk 'world' with end sequence");
    let tail = b"world\x1b[201~";
    let (event, consumed) = parser.parse(tail)?;
    let paste = event.paste().ok_or("Should be a paste event")?;
    eprintln!("[TEST] Final paste content: {:?}", paste.content);
    assert_eq!(consumed, tail.len());
    assert_eq!(paste.content, "hello world");
    assert!(!parser.in_paste);
    eprintln!("[TEST] SUCCESS: Chunked paste works correctly");
    Ok(())
}

#[test]
fn test_bracketed_paste_empty() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_bracketed_paste_empty: Testing empty paste");
    let mut parser = InputParser::new();

    let start_result = parser.parse(b"\x1b[200~");
    assert_eq!(start_result, Err(ParseError::Incomplete));
    assert!(parser.in_paste);

    // Immediate end sequence (empty paste)
    eprintln!("[TEST] Sending immediate end sequence (empty paste)");
    let end_input = b"\x1b[201~";
    let (event, consumed) = parser.parse(end_input)?;
    let paste = event.paste().ok_or("Should be a paste event")?;
    eprintln!("[TEST] Paste content: {:?}", paste.content);
    assert_eq!(consumed, end_input.len());
    assert_eq!(paste.content, "");
    assert_eq!(event, Event::Paste(PasteEvent::new(String::new())));
    assert!(!parser.in_paste);

    // Subsequent bytes after an empty paste parse normally as ground input.
    let (next_event, next_consumed) = parser.parse(b"x")?;
    assert_eq!(next_consumed, 1);
    assert_eq!(next_event, Event::Key(KeyEvent::char('x')));
    assert_ne!(event, next_event);
    eprintln!("[TEST] SUCCESS: Empty paste works correctly");
    Ok(())
}

#[test]
fn test_bracketed_paste_with_unicode() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_bracketed_paste_with_unicode: Testing unicode paste");
    let mut parser = InputParser::new();

    let _ = parser.parse(b"\x1b[200~");
    assert!(parser.in_paste);

    // Unicode content
    let content = "日本語テスト🎉\x1b[201~".as_bytes();
    eprintln!("[TEST] Sending unicode content");
    let (event, consumed) = parser.parse(content)?;
    let paste = event.paste().ok_or("Should be a paste event")?;
    eprintln!("[TEST] Paste content: {:?}", paste.content);
    assert_eq!(consumed, content.len());
    assert_eq!(paste.content, "日本語テスト🎉");
    assert!(!parser.in_paste);
    eprintln!("[TEST] SUCCESS: Unicode paste works correctly");
    Ok(())
}

#[test]
fn test_bracketed_paste_clear_resets_state() {
    eprintln!("[TEST] test_bracketed_paste_clear_resets_state: Testing clear() resets paste state");
    let mut parser = InputParser::new();

    // Enter paste mode
    let _ = parser.parse(b"\x1b[200~");
    let _ = parser.parse(b"partial content");
    assert!(parser.in_paste);

    // Clear should reset state
    eprintln!("[TEST] Calling clear()");
    parser.clear();
    assert!(!parser.in_paste, "clear() should exit paste mode");
    eprintln!("[TEST] SUCCESS: clear() properly resets paste state");
}

#[test]
fn test_paste_end_without_start() {
    eprintln!("[TEST] test_paste_end_without_start: Testing paste end without start");
    let mut parser = InputParser::new();

    // Paste end sequence without being in paste mode (CSI 201~)
    eprintln!("[TEST] Sending paste end without being in paste mode");
    let result = parser.parse(b"\x1b[201~");
    eprintln!("[TEST] Result: {result:?}");
    // Should be unrecognized sequence since we're not in paste mode
    assert!(matches!(result, Err(ParseError::UnrecognizedSequence(_))));
    eprintln!("[TEST] SUCCESS: Paste end without start handled correctly");
}

#[test]
fn test_bracketed_paste_full_sequence_at_once() -> Result<(), LocalTestError> {
    eprintln!(
        "[TEST] test_bracketed_paste_full_sequence_at_once: Testing full paste sequence in single call"
    );
    let mut parser = InputParser::new();

    // A paste that arrives complete in one read is reported by that same
    // call: the caller contract stops at `Incomplete`, so returning it
    // here would hide the paste until the next read (see
    // tests/input_chunk_invariance.rs, which caught exactly that).
    let full_input = b"\x1b[200~hello world\x1b[201~";
    eprintln!("[TEST] Sending full paste sequence: {full_input:?}");

    let result = parser.parse(full_input);
    eprintln!("[TEST] Parse result: {result:?}");
    assert!(!parser.in_paste, "a completed paste leaves paste mode");

    let (event, consumed) = result?;
    let paste = event.paste().ok_or("Should be a paste event")?;

    eprintln!("[TEST] Paste content: {:?}", paste.content);
    eprintln!("[TEST] Consumed: {consumed} bytes");

    // Content should NOT include the start sequence
    assert_eq!(
        paste.content, "hello world",
        "Start sequence should be stripped"
    );
    assert!(
        !paste.content.contains("\x1b[200~"),
        "Content should not contain start sequence"
    );
    assert_eq!(consumed, full_input.len(), "Should consume entire input");

    eprintln!("[TEST] SUCCESS: Full sequence at once correctly strips start sequence");
    Ok(())
}

// =========================================================================
// Comprehensive Mouse Input Tests
// =========================================================================

#[test]
fn test_parse_sgr_mouse_middle_click() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_middle_click: Testing middle mouse button");
    let mut parser = InputParser::new();

    // Middle click: button=1
    let input = b"\x1b[<1;20;10M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 1 (middle)");

    let (event, consumed) = parser.parse(input)?;
    eprintln!("[TEST] Consumed: {consumed} bytes");

    let mouse = event.mouse().ok_or("Should be a mouse event")?;
    eprintln!(
        "[TEST] Mouse: button={:?} kind={:?} at ({}, {})",
        mouse.button, mouse.kind, mouse.x, mouse.y
    );

    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Middle);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    assert_eq!(mouse.x, 19); // 20 - 1 (0-indexed)
    assert_eq!(mouse.y, 9); // 10 - 1 (0-indexed)
    eprintln!("[TEST] PASS: Middle click detected correctly");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_right_click() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_right_click: Testing right mouse button");
    let mut parser = InputParser::new();

    // Right click: button=2
    let input = b"\x1b[<2;30;15M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 2 (right)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!(
        "[TEST] Mouse: button={:?} at ({}, {})",
        mouse.button, mouse.x, mouse.y
    );
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Right);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    assert_eq!(mouse.x, 29);
    assert_eq!(mouse.y, 14);
    eprintln!("[TEST] PASS: Right click detected correctly");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_with_shift() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_with_shift: Testing Shift modifier");
    let mut parser = InputParser::new();

    // Shift+Left click: button=0 + shift(4) = 4
    let input = b"\x1b[<4;10;5M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 4 = 0(left) + 4(shift)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!(
        "[TEST] Modifiers: shift={} ctrl={} alt={}",
        mouse.shift, mouse.ctrl, mouse.alt
    );
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.x, 9);
    assert_eq!(mouse.y, 4);
    assert!(mouse.shift, "Shift modifier should be set");
    assert!(!mouse.ctrl, "Ctrl should not be set");
    assert!(!mouse.alt, "Alt should not be set");
    eprintln!("[TEST] PASS: Shift modifier detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_with_ctrl() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_with_ctrl: Testing Ctrl modifier");
    let mut parser = InputParser::new();

    // Ctrl+Left click: button=0 + ctrl(16) = 16
    let input = b"\x1b[<16;30;15M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 16 = 0(left) + 16(ctrl)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!(
        "[TEST] Modifiers: shift={} ctrl={} alt={}",
        mouse.shift, mouse.ctrl, mouse.alt
    );
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.x, 29);
    assert_eq!(mouse.y, 14);
    assert!(mouse.ctrl, "Ctrl modifier should be set");
    assert!(!mouse.shift, "Shift should not be set");
    assert!(!mouse.alt, "Alt should not be set");
    eprintln!("[TEST] PASS: Ctrl modifier detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_with_alt() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_with_alt: Testing Alt modifier");
    let mut parser = InputParser::new();

    // Alt+Left click: button=0 + alt(8) = 8
    let input = b"\x1b[<8;20;10M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 8 = 0(left) + 8(alt)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!(
        "[TEST] Modifiers: shift={} ctrl={} alt={}",
        mouse.shift, mouse.ctrl, mouse.alt
    );
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    assert_eq!(mouse.x, 19);
    assert_eq!(mouse.y, 9);
    assert!(mouse.alt, "Alt modifier should be set");
    assert!(!mouse.shift, "Shift should not be set");
    assert!(!mouse.ctrl, "Ctrl should not be set");
    eprintln!("[TEST] PASS: Alt modifier detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_with_multiple_modifiers() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_with_multiple_modifiers: Testing combined modifiers");
    let mut parser = InputParser::new();

    // Ctrl+Shift+Left click: 0 + 4(shift) + 16(ctrl) = 20
    let input = b"\x1b[<20;15;8M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 20 = 0(left) + 4(shift) + 16(ctrl)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!(
        "[TEST] Modifiers: shift={} ctrl={} alt={}",
        mouse.shift, mouse.ctrl, mouse.alt
    );
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::Left);
    assert_eq!(mouse.kind, MouseEventKind::Press);
    assert_eq!(mouse.x, 14);
    assert_eq!(mouse.y, 7);
    assert!(mouse.shift, "Shift should be set");
    assert!(mouse.ctrl, "Ctrl should be set");
    assert!(!mouse.alt, "Alt should not be set");
    eprintln!("[TEST] PASS: Multiple modifiers detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_scroll_up() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_scroll_up: Testing scroll wheel up");
    let mut parser = InputParser::new();

    // Scroll up: 64
    let input = b"\x1b[<64;10;5M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 64 (scroll up)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!("[TEST] Event kind: {:?}", mouse.kind);
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::None);
    assert_eq!(mouse.x, 9);
    assert_eq!(mouse.y, 4);
    assert_eq!(mouse.kind, MouseEventKind::ScrollUp);
    assert!(mouse.is_scroll());
    eprintln!("[TEST] PASS: Scroll up detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_scroll_down() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_scroll_down: Testing scroll wheel down");
    let mut parser = InputParser::new();

    // Scroll down: 65
    let input = b"\x1b[<65;10;5M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 65 (scroll down)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!("[TEST] Event kind: {:?}", mouse.kind);
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::None);
    assert_eq!(mouse.x, 9);
    assert_eq!(mouse.y, 4);
    assert_eq!(mouse.kind, MouseEventKind::ScrollDown);
    assert!(mouse.is_scroll());
    eprintln!("[TEST] PASS: Scroll down detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_scroll_left() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_scroll_left: Testing horizontal scroll left");
    let mut parser = InputParser::new();

    // Scroll left: 66
    let input = b"\x1b[<66;10;5M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 66 (scroll left)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!("[TEST] Event kind: {:?}", mouse.kind);
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::None);
    assert_eq!(mouse.x, 9);
    assert_eq!(mouse.y, 4);
    assert_eq!(mouse.kind, MouseEventKind::ScrollLeft);
    assert!(mouse.is_scroll());
    eprintln!("[TEST] PASS: Scroll left detected");
    Ok(())
}

#[test]
fn test_parse_sgr_mouse_scroll_right() -> Result<(), LocalTestError> {
    eprintln!("[TEST] test_parse_sgr_mouse_scroll_right: Testing horizontal scroll right");
    let mut parser = InputParser::new();

    // Scroll right: 67
    let input = b"\x1b[<67;10;5M";
    eprintln!("[TEST] Input: {input:?}");
    eprintln!("[TEST] Button byte: 67 (scroll right)");

    let (event, consumed) = parser.parse(input)?;
    let mouse = event.mouse().ok_or("Should be a mouse event")?;

    eprintln!("[TEST] Event kind: {:?}", mouse.kind);
    assert_eq!(consumed, input.len());
    assert_eq!(mouse.button, MouseButton::None);
    assert_eq!(mouse.x, 9);
    assert_eq!(mouse.y, 4);
    assert_eq!(mouse.kind, MouseEventKind::ScrollRight);
    assert!(mouse.is_scroll());
    eprintln!("[TEST] PASS: Scroll right detected");
    Ok(())
}

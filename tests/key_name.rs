//! `KeyEvent::name` returns upstream opentui's key name.
//!
//! Expected names are literals copied from upstream `parse.keypress.ts` and
//! `parse.keypress-kitty.ts`.

use cellblit::input::{InputParser, KeyCode, KeyEvent, KeyModifiers};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn parsed(parser: &mut InputParser, bytes: &[u8]) -> Result<KeyEvent, Box<dyn std::error::Error>> {
    let (event, _) = parser.parse(bytes).map_err(|e| format!("{e:?}"))?;
    let key = event.key().ok_or("event is not a key")?;
    Ok(*key)
}

#[test]
fn named_keys_use_upstream_names() -> TestResult {
    let cases = [
        (KeyCode::Enter, "return"),
        (KeyCode::Esc, "escape"),
        (KeyCode::Char(' '), "space"),
        (KeyCode::Backspace, "backspace"),
        (KeyCode::Tab, "tab"),
        (KeyCode::Delete, "delete"),
        (KeyCode::Insert, "insert"),
        (KeyCode::Left, "left"),
        (KeyCode::Right, "right"),
        (KeyCode::Up, "up"),
        (KeyCode::Down, "down"),
        (KeyCode::PageUp, "pageup"),
        (KeyCode::PageDown, "pagedown"),
        (KeyCode::Home, "home"),
        (KeyCode::End, "end"),
        (KeyCode::F(1), "f1"),
        (KeyCode::F(12), "f12"),
        (KeyCode::CapsLock, "capslock"),
        (KeyCode::ScrollLock, "scrolllock"),
        (KeyCode::NumLock, "numlock"),
        (KeyCode::PrintScreen, "printscreen"),
        (KeyCode::Pause, "pause"),
        (KeyCode::Menu, "menu"),
    ];
    for (code, expected) in cases {
        assert_eq!(KeyEvent::key(code).name(), expected, "{code:?}");
    }
    assert_eq!(KeyEvent::key(KeyCode::BackTab).name(), "tab");
    assert_eq!(KeyEvent::key(KeyCode::KeypadBegin).name(), "clear");
    Ok(())
}

#[test]
fn letters_are_lowercase_and_other_characters_are_themselves() -> TestResult {
    assert_eq!(KeyEvent::char('a').name(), "a");
    assert_eq!(KeyEvent::char('A').name(), "a");
    assert_eq!(
        KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::SHIFT).name(),
        "z"
    );
    assert_eq!(KeyEvent::char('7').name(), "7");
    assert_eq!(KeyEvent::char('/').name(), "/");
    assert_eq!(KeyEvent::char('é').name(), "é");
    assert_eq!(KeyEvent::with_ctrl(KeyCode::Char('c')).name(), "c");
    Ok(())
}

#[test]
fn keypad_keys_use_kp_names_only_when_keypad_is_set() -> TestResult {
    let kp = KeyModifiers::KEYPAD;
    let cases = [
        (KeyCode::Enter, "kpenter", "return"),
        (KeyCode::Char('0'), "kp0", "0"),
        (KeyCode::Char('9'), "kp9", "9"),
        (KeyCode::Char('.'), "kpdecimal", "."),
        (KeyCode::Char('/'), "kpdivide", "/"),
        (KeyCode::Char('*'), "kpmultiply", "*"),
        (KeyCode::Char('-'), "kpminus", "-"),
        (KeyCode::Char('+'), "kpplus", "+"),
        (KeyCode::Char('='), "kpequal", "="),
        (KeyCode::Char(','), "kpseparator", ","),
        (KeyCode::Left, "kpleft", "left"),
        (KeyCode::Right, "kpright", "right"),
        (KeyCode::Up, "kpup", "up"),
        (KeyCode::Down, "kpdown", "down"),
        (KeyCode::PageUp, "kppageup", "pageup"),
        (KeyCode::PageDown, "kppagedown", "pagedown"),
        (KeyCode::Home, "kphome", "home"),
        (KeyCode::End, "kpend", "end"),
        (KeyCode::Insert, "kpinsert", "insert"),
        (KeyCode::Delete, "kpdelete", "delete"),
    ];
    for (code, keypad_name, main_name) in cases {
        assert_eq!(KeyEvent::new(code, kp).name(), keypad_name, "{code:?}");
        assert_eq!(KeyEvent::key(code).name(), main_name, "{code:?}");
    }
    // A key with no keypad form keeps its main name under KEYPAD.
    assert_eq!(KeyEvent::new(KeyCode::Esc, kp).name(), "escape");
    assert_eq!(KeyEvent::new(KeyCode::KeypadBegin, kp).name(), "clear");
    Ok(())
}

#[test]
fn super_accessor_reports_the_super_modifier() -> TestResult {
    let with_super = KeyEvent::new(KeyCode::Char('k'), KeyModifiers::SUPER);
    assert!(with_super.super_key());
    assert!(!KeyEvent::new(KeyCode::Char('k'), KeyModifiers::META).super_key());
    assert!(!KeyEvent::char('k').super_key());
    Ok(())
}

#[test]
fn parsed_legacy_bytes_give_upstream_names() -> TestResult {
    let mut parser = InputParser::new();
    assert_eq!(parsed(&mut parser, b"\r")?.name(), "return");
    assert_eq!(parsed(&mut parser, b"\t")?.name(), "tab");
    assert_eq!(parsed(&mut parser, b"\x7f")?.name(), "backspace");
    assert_eq!(parsed(&mut parser, b" ")?.name(), "space");
    assert_eq!(parsed(&mut parser, b"A")?.name(), "a");
    assert_eq!(parsed(&mut parser, b"\x1b[A")?.name(), "up");
    assert_eq!(parsed(&mut parser, b"\x1b[5~")?.name(), "pageup");
    assert_eq!(parsed(&mut parser, b"\x1bOP")?.name(), "f1");
    assert_eq!(parsed(&mut parser, b"\x1b[24~")?.name(), "f12");
    assert_eq!(parsed(&mut parser, b"\x1b[Z")?.name(), "tab");
    assert_eq!(parsed(&mut parser, b"\x00")?.name(), "space");
    Ok(())
}

#[test]
fn parsed_line_feed_is_named_return_not_linefeed() -> TestResult {
    // Departure: the Rust parser gives `\n` (and so Ctrl+J) the same
    // event as `\r`, so `name` cannot return upstream's "linefeed".
    let mut parser = InputParser::new();
    let line_feed = parsed(&mut parser, b"\n")?;
    let carriage_return = parsed(&mut parser, b"\r")?;
    assert_eq!(line_feed, carriage_return);
    assert_eq!(line_feed.name(), "return");
    Ok(())
}

#[test]
fn parsed_escape_gives_escape() -> TestResult {
    let mut parser = InputParser::new();
    // A lone `ESC ESC` waits for more bytes; a following byte ends it.
    assert_eq!(parsed(&mut parser, b"\x1b\x1bq")?.name(), "escape");
    assert_eq!(parsed(&mut parser, b"\x1b[27u")?.name(), "escape");
    Ok(())
}

#[test]
fn parsed_kitty_keypad_sequences_give_kp_names_when_reported() -> TestResult {
    let mut parser = InputParser::new();
    parser.set_report_keypad(true);
    assert_eq!(parsed(&mut parser, b"\x1b[57414u")?.name(), "kpenter");
    assert_eq!(parsed(&mut parser, b"\x1b[57399u")?.name(), "kp0");
    assert_eq!(parsed(&mut parser, b"\x1b[57413u")?.name(), "kpplus");
    assert_eq!(parsed(&mut parser, b"\x1b[57409u")?.name(), "kpdecimal");

    parser.set_report_keypad(false);
    assert_eq!(parsed(&mut parser, b"\x1b[57414u")?.name(), "return");
    assert_eq!(parsed(&mut parser, b"\x1b[57399u")?.name(), "0");
    Ok(())
}

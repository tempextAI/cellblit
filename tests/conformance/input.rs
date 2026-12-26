use super::{ArtifactLogger, FixtureCase};
use cellblit as opentui;
use opentui::terminal::{MouseButton, MouseEventKind};
use opentui::{Event, InputParser, KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use serde_json::Value;

pub fn run_input_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let bytes: Vec<u8> = case
        .input
        .get("bytes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_u64().map(|n| n as u8))
                .collect()
        })
        .unwrap_or_default();

    let mut parser = InputParser::new();

    // For paste events, the parser expects:
    // 1. First parse: start sequence ESC[200~ → Incomplete (enters paste mode)
    // 2. Second parse: content + end sequence → Paste event
    // So we need to split the input appropriately
    if case.name.contains("paste") && bytes.len() > 6 {
        // Check if it starts with paste start sequence ESC[200~
        if bytes.starts_with(&[27, 91, 50, 48, 48, 126]) {
            // First call with just the start sequence
            let _ = parser.parse(&bytes[..6]);
            // Second call with the rest (content + end sequence)
            let result = parser.parse(&bytes[6..]);
            return match result {
                Ok((event, _)) => verify_input_event(case, &event, logger),
                Err(e) => {
                    let actual = serde_json::json!({ "error": format!("{:?}", e) });
                    logger.log_case(&case.name, &case.expected_output, &actual);
                    false
                }
            };
        }
    }

    let result = parser.parse(&bytes);

    match result {
        Ok((event, _consumed)) => verify_input_event(case, &event, logger),
        Err(opentui::input::ParseError::Incomplete) => {
            let actual = serde_json::json!({ "error": "incomplete_sequence" });
            logger.log_case(&case.name, &case.expected_output, &actual);
            false
        }
        Err(e) => {
            let actual = serde_json::json!({ "error": format!("{:?}", e) });
            logger.log_case(&case.name, &case.expected_output, &actual);
            false
        }
    }
}

fn verify_input_event(case: &FixtureCase, event: &Event, logger: &ArtifactLogger) -> bool {
    let expected_type = case
        .expected_output
        .get("event_type")
        .and_then(Value::as_str)
        .unwrap_or("");

    let passed = match (expected_type, event) {
        ("key", Event::Key(key_event)) => verify_key_event(&case.expected_output, *key_event),
        ("mouse", Event::Mouse(mouse_event)) => {
            verify_mouse_event(&case.expected_output, *mouse_event)
        }
        ("focus", Event::FocusGained) => case
            .expected_output
            .get("gained")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        ("focus", Event::FocusLost) => !case
            .expected_output
            .get("gained")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        ("paste", Event::Paste(paste_event)) => {
            let expected_content = case
                .expected_output
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("");
            paste_event.content == expected_content
        }
        _ => false,
    };

    if !passed {
        let actual = serde_json::json!({ "event": format!("{:?}", event) });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn verify_key_event(expected: &Value, key_event: KeyEvent) -> bool {
    let expected_code = expected
        .get("key_code")
        .and_then(Value::as_str)
        .unwrap_or("");
    let expected_char = expected
        .get("char")
        .and_then(Value::as_str)
        .and_then(|s| s.chars().next());
    let expected_mods: Vec<&str> = expected
        .get("modifiers")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    key_code_matches(key_event.code, expected_code, expected_char)
        && key_modifiers_match(key_event.modifiers, &expected_mods)
}

fn key_code_matches(code: KeyCode, expected_code: &str, expected_char: Option<char>) -> bool {
    match code {
        KeyCode::F(n) => expected_code == format!("F{n}"),
        KeyCode::Char(c) => expected_code == "Char" && expected_char.is_none_or(|ec| ec == c),
        other => named_key_code(other) == Some(expected_code),
    }
}

const fn named_key_code(code: KeyCode) -> Option<&'static str> {
    match code {
        KeyCode::Up => Some("Up"),
        KeyCode::Down => Some("Down"),
        KeyCode::Left => Some("Left"),
        KeyCode::Right => Some("Right"),
        KeyCode::Home => Some("Home"),
        KeyCode::End => Some("End"),
        KeyCode::PageUp => Some("PageUp"),
        KeyCode::PageDown => Some("PageDown"),
        KeyCode::Insert => Some("Insert"),
        KeyCode::Delete => Some("Delete"),
        KeyCode::Backspace => Some("Backspace"),
        _ => None,
    }
}

fn key_modifiers_match(modifiers: KeyModifiers, expected_mods: &[&str]) -> bool {
    let has_ctrl = modifiers.contains(KeyModifiers::CTRL) == expected_mods.contains(&"Ctrl");
    let has_shift = modifiers.contains(KeyModifiers::SHIFT) == expected_mods.contains(&"Shift");
    let has_alt = modifiers.contains(KeyModifiers::ALT) == expected_mods.contains(&"Alt");
    has_ctrl && has_shift && has_alt
}

fn verify_mouse_event(expected: &Value, mouse_event: MouseEvent) -> bool {
    let expected_button = expected.get("button").and_then(Value::as_str).unwrap_or("");
    let expected_kind = expected.get("kind").and_then(Value::as_str).unwrap_or("");
    let expected_x = expected.get("x").and_then(Value::as_u64).unwrap_or(0) as u32;
    let expected_y = expected.get("y").and_then(Value::as_u64).unwrap_or(0) as u32;

    mouse_button_matches(mouse_event.button, expected_button)
        && mouse_kind_matches(mouse_event.kind, expected_kind)
        && mouse_event.x == expected_x
        && mouse_event.y == expected_y
}

fn mouse_button_matches(button: MouseButton, expected_button: &str) -> bool {
    match button {
        MouseButton::Left => expected_button == "Left" || expected_button.is_empty(),
        MouseButton::Right => expected_button == "Right",
        MouseButton::Middle => expected_button == "Middle",
        MouseButton::None => expected_button.is_empty() || expected_button == "None",
        // The parser never produces the wheel buttons; a wheel notch
        // arrives as a scroll kind with no button.
        MouseButton::WheelUp => expected_button == "WheelUp",
        MouseButton::WheelDown => expected_button == "WheelDown",
    }
}

fn mouse_kind_matches(kind: MouseEventKind, expected_kind: &str) -> bool {
    match kind {
        MouseEventKind::Press => expected_kind == "Press",
        MouseEventKind::Release => expected_kind == "Release",
        MouseEventKind::Move => expected_kind == "Move" || expected_kind == "Drag",
        MouseEventKind::ScrollUp => expected_kind == "ScrollUp",
        MouseEventKind::ScrollDown => expected_kind == "ScrollDown",
        MouseEventKind::ScrollLeft => expected_kind == "ScrollLeft",
        MouseEventKind::ScrollRight => expected_kind == "ScrollRight",
    }
}

// =============================================================================
// ANSI Tests
// =============================================================================

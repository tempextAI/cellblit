//! Key encoding for an embedded terminal child across legacy VT, Kitty
//! keyboard (`CSI u`), and xterm `modifyOtherKeys` level 2 modes (GH #76).

use std::fmt::Write as _;

use crate::input::{KeyCode, KeyEvent, KeyEventType, KeyModifiers, ParsedKey};

#[derive(Clone, Copy)]
struct KittyCharInfo {
    base: u32,
    shifted: Option<u32>,
    text: Option<u32>,
}

/// Encode a [`KeyEvent`] for the child's active keyboard protocol mode.
pub(super) fn encode_key_for_child(
    key: KeyEvent,
    application_cursor: bool,
    application_keypad: bool,
    kitty_flags: u8,
    modify_other_keys: u8,
) -> Vec<u8> {
    encode_key_with_info(
        key,
        None,
        application_cursor,
        application_keypad,
        kitty_flags,
        modify_other_keys,
    )
}

/// Encode a [`ParsedKey`] for the child's active keyboard protocol mode,
/// preserving both the unshifted key codepoint and shifted text across Kitty
/// disambiguate, alternate-key, and associated-text modes (upstream PR #2187).
pub(super) fn encode_parsed_key_for_child(
    key: &ParsedKey,
    application_cursor: bool,
    application_keypad: bool,
    kitty_flags: u8,
    modify_other_keys: u8,
) -> Vec<u8> {
    let Some((event, char_info)) = parsed_key_to_child_key(key) else {
        return Vec::new();
    };
    encode_key_with_info(
        event,
        char_info,
        application_cursor,
        application_keypad,
        kitty_flags,
        modify_other_keys,
    )
}

fn encode_key_with_info(
    key: KeyEvent,
    char_info: Option<KittyCharInfo>,
    application_cursor: bool,
    application_keypad: bool,
    kitty_flags: u8,
    modify_other_keys: u8,
) -> Vec<u8> {
    if key.event_type == KeyEventType::Release && (kitty_flags & 0b10) == 0 {
        return Vec::new();
    }
    if kitty_flags != 0 {
        return encode_kitty_key(key, char_info, kitty_flags, application_cursor);
    }
    if key.event_type == KeyEventType::Release {
        return Vec::new();
    }
    if key.modifiers == KeyModifiers::KEYPAD
        && application_keypad
        && let Some(bytes) = application_keypad_key(key.code)
    {
        return bytes;
    }
    if modify_other_keys >= 2
        && let Some(bytes) = encode_modify_other_key(key)
    {
        return bytes;
    }
    encode_legacy_key(key, application_cursor)
}

/// Convert a [`ParsedKey`] into a [`KeyEvent`] and optional Kitty alternate
/// key metadata suitable for embedded-terminal child encoding (GH #76 /
/// upstream #2020, #2022, #2187).
///
/// - Legacy host `linefeed` (bare LF from Ctrl+J) normalizes to `j` with Ctrl
///   (`J` with Shift) so legacy children get `\n`, Kitty children get
///   `CSI 106;5u`, and `modifyOtherKeys` level 2 children get `CSI 27;5;106~`.
/// - Kitty/raw `meta` and `option` map to [`KeyModifiers::ALT`], never `SUPER`.
/// - Shifted printable keys preserve their shifted text (`P`, `!`) while
///   retaining their unshifted base codepoint (`p`, `1`) for Kitty alternates.
fn parsed_key_to_child_key(key: &ParsedKey) -> Option<(KeyEvent, Option<KittyCharInfo>)> {
    let mut modifiers = KeyModifiers::empty();
    if key.shift {
        modifiers |= KeyModifiers::SHIFT;
    }
    if key.ctrl {
        modifiers |= KeyModifiers::CTRL;
    }
    if key.meta || key.option {
        modifiers |= KeyModifiers::ALT;
    }
    if key.super_key == Some(true) {
        modifiers |= KeyModifiers::SUPER;
    }

    let mut char_info = None;
    let code = match key.name.as_str() {
        "linefeed" => {
            modifiers |= KeyModifiers::CTRL;
            KeyCode::Char(if key.shift { 'J' } else { 'j' })
        }
        "return" | "enter" => KeyCode::Enter,
        "tab" => {
            if key.shift
                && !modifiers
                    .intersects(KeyModifiers::CTRL | KeyModifiers::ALT | KeyModifiers::SUPER)
            {
                KeyCode::BackTab
            } else {
                KeyCode::Tab
            }
        }
        "backspace" => KeyCode::Backspace,
        "escape" => KeyCode::Esc,
        "space" => KeyCode::Char(' '),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "insert" => KeyCode::Insert,
        "delete" => KeyCode::Delete,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        name if name.starts_with('f') && name.len() <= 3 => {
            if let Ok(number) = name[1..].parse::<u8>()
                && (1..=35).contains(&number)
            {
                KeyCode::F(number)
            } else {
                let (code, info) = single_char_code(name, &key.sequence, key.shift)?;
                char_info = info;
                code
            }
        }
        name => {
            let (code, info) = single_char_code(name, &key.sequence, key.shift)?;
            char_info = info;
            code
        }
    };

    Some((
        KeyEvent::new(code, modifiers).with_event_type(key.event_type),
        char_info,
    ))
}

fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(ch),
        _ => None,
    }
}

fn single_char_code(
    name: &str,
    sequence: &str,
    shift: bool,
) -> Option<(KeyCode, Option<KittyCharInfo>)> {
    let name_char = single_char(name);
    let seq_char = single_char(sequence).filter(|ch| !ch.is_control());
    if shift {
        let effective = seq_char
            .or_else(|| name_char.map(|ch| ch.to_ascii_uppercase()))
            .or(name_char)?;
        let base = name_char.map_or_else(
            || {
                if effective.is_ascii_uppercase() {
                    effective.to_ascii_lowercase()
                } else {
                    effective
                }
            },
            |ch| {
                if ch.is_ascii_uppercase() {
                    ch.to_ascii_lowercase()
                } else {
                    ch
                }
            },
        );
        let shifted = (effective != base).then_some(u32::from(effective));
        let info = KittyCharInfo {
            base: u32::from(base),
            shifted,
            text: Some(u32::from(effective)),
        };
        return Some((KeyCode::Char(effective), Some(info)));
    }
    let ch = name_char.or(seq_char)?;
    Some((KeyCode::Char(ch), None))
}

fn kitty_event_suffix(event_type: KeyEventType, report_events: bool) -> &'static str {
    if !report_events {
        return "";
    }
    match event_type {
        KeyEventType::Press => "",
        KeyEventType::Repeat => ":2",
        KeyEventType::Release => ":3",
    }
}

fn encode_kitty_csi_u(
    codepoint: u32,
    modifiers: KeyModifiers,
    event_type: KeyEventType,
    flags: u8,
) -> Vec<u8> {
    encode_kitty_csi_u_full(codepoint, None, None, modifiers, event_type, flags)
}

fn encode_kitty_csi_u_full(
    codepoint: u32,
    shifted: Option<u32>,
    text: Option<u32>,
    modifiers: KeyModifiers,
    event_type: KeyEventType,
    flags: u8,
) -> Vec<u8> {
    let param = modifier_parameter(modifiers);
    let report_events = (flags & 0b0010) != 0;
    let suffix = kitty_event_suffix(event_type, report_events);
    let mut out = String::with_capacity(24);
    out.push_str("\x1b[");
    let _ = write!(&mut out, "{codepoint}");
    if let Some(alt) = shifted {
        let _ = write!(&mut out, ":{alt}");
    }
    if let Some(text_cp) = text {
        if param == 1 && suffix.is_empty() {
            let _ = write!(&mut out, ";;{text_cp}u");
        } else {
            let _ = write!(&mut out, ";{param}{suffix};{text_cp}u");
        }
    } else if param == 1 && suffix.is_empty() {
        out.push('u');
    } else {
        let _ = write!(&mut out, ";{param}{suffix}u");
    }
    out.into_bytes()
}

fn encode_kitty_key(
    key: KeyEvent,
    char_info: Option<KittyCharInfo>,
    flags: u8,
    application_cursor: bool,
) -> Vec<u8> {
    let report_all = (flags & 0b1000) != 0;
    let disambiguate = (flags & 0b0001) != 0;
    let report_events = (flags & 0b0010) != 0;
    let report_alternates = (flags & 0b0100) != 0;
    let report_text = (flags & 0b1_0000) != 0;
    let non_press = key.event_type != KeyEventType::Press;
    let has_non_shift = key.modifiers.intersects(
        KeyModifiers::CTRL | KeyModifiers::ALT | KeyModifiers::META | KeyModifiers::SUPER,
    );

    match key.code {
        KeyCode::Char(ch) => {
            if has_non_shift || report_all || (report_events && non_press) {
                let info = char_info.unwrap_or_else(|| {
                    if ch.is_ascii_uppercase() && key.modifiers.contains(KeyModifiers::SHIFT) {
                        KittyCharInfo {
                            base: u32::from(ch.to_ascii_lowercase()),
                            shifted: Some(u32::from(ch)),
                            text: Some(u32::from(ch)),
                        }
                    } else {
                        KittyCharInfo {
                            base: u32::from(ch),
                            shifted: None,
                            text: Some(u32::from(ch)),
                        }
                    }
                });
                let shifted = if report_alternates {
                    info.shifted.filter(|&alt| alt != info.base)
                } else {
                    None
                };
                let text =
                    if report_text && !has_non_shift && key.event_type != KeyEventType::Release {
                        info.text
                    } else {
                        None
                    };
                encode_kitty_csi_u_full(
                    info.base,
                    shifted,
                    text,
                    key.modifiers,
                    key.event_type,
                    flags,
                )
            } else {
                ch.to_string().into_bytes()
            }
        }
        KeyCode::Esc => {
            if disambiguate
                || report_all
                || modifier_parameter(key.modifiers) > 1
                || (report_events && non_press)
            {
                encode_kitty_csi_u(27, key.modifiers, key.event_type, flags)
            } else {
                vec![0x1b]
            }
        }
        KeyCode::Enter => {
            if modifier_parameter(key.modifiers) > 1 || report_all || (report_events && non_press) {
                encode_kitty_csi_u(13, key.modifiers, key.event_type, flags)
            } else {
                vec![b'\r']
            }
        }
        KeyCode::Tab => {
            if modifier_parameter(key.modifiers) > 1 || report_all || (report_events && non_press) {
                encode_kitty_csi_u(9, key.modifiers, key.event_type, flags)
            } else {
                vec![b'\t']
            }
        }
        KeyCode::Backspace => {
            if modifier_parameter(key.modifiers) > 1 || report_all || (report_events && non_press) {
                encode_kitty_csi_u(127, key.modifiers, key.event_type, flags)
            } else {
                vec![0x7f]
            }
        }
        _ => encode_legacy_key(key, application_cursor),
    }
}

fn encode_modify_other_key(key: KeyEvent) -> Option<Vec<u8>> {
    let has_non_shift = key.modifiers.intersects(
        KeyModifiers::CTRL | KeyModifiers::ALT | KeyModifiers::META | KeyModifiers::SUPER,
    );
    let param = modifier_parameter(key.modifiers);
    if param <= 1 {
        return None;
    }
    let codepoint = match key.code {
        KeyCode::Char(ch) if has_non_shift => {
            if ch.is_ascii_uppercase() && key.modifiers.contains(KeyModifiers::SHIFT) {
                u32::from(ch)
            } else {
                u32::from(ch.to_ascii_lowercase())
            }
        }
        KeyCode::Enter => 13,
        KeyCode::Tab => 9,
        KeyCode::Backspace => 127,
        KeyCode::Esc => 27,
        _ => return None,
    };
    Some(format!("\x1b[27;{param};{codepoint}~").into_bytes())
}

/// VT100 application-keypad bytes (`ESC O <suffix>`) for an unmodified
/// keypad key. Keypad `=` and `,` have no such code and stay as text.
fn application_keypad_key(code: KeyCode) -> Option<Vec<u8>> {
    let suffix = match code {
        KeyCode::Char(digit @ '0'..='9') => b'p' + (digit as u8 - b'0'),
        KeyCode::Char('.') => b'n',
        KeyCode::Char('/') => b'o',
        KeyCode::Char('*') => b'j',
        KeyCode::Char('-') => b'm',
        KeyCode::Char('+') => b'k',
        KeyCode::Enter => b'M',
        _ => return None,
    };
    Some(vec![0x1b, b'O', suffix])
}

fn encode_legacy_key(key: KeyEvent, application_cursor: bool) -> Vec<u8> {
    let mut bytes = match key.code {
        KeyCode::Char(character) => encode_character(character, key.modifiers),
        KeyCode::Null => vec![0],
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => cursor_key(b'A', key.modifiers, application_cursor),
        KeyCode::Down => cursor_key(b'B', key.modifiers, application_cursor),
        KeyCode::Right => cursor_key(b'C', key.modifiers, application_cursor),
        KeyCode::Left => cursor_key(b'D', key.modifiers, application_cursor),
        KeyCode::Home => cursor_key(b'H', key.modifiers, application_cursor),
        KeyCode::End => cursor_key(b'F', key.modifiers, application_cursor),
        KeyCode::KeypadBegin => cursor_key(b'E', key.modifiers, application_cursor),
        KeyCode::Insert => tilde_key(2, key.modifiers),
        KeyCode::Delete => tilde_key(3, key.modifiers),
        KeyCode::PageUp => tilde_key(5, key.modifiers),
        KeyCode::PageDown => tilde_key(6, key.modifiers),
        KeyCode::F(number) => function_key(number, key.modifiers),
        KeyCode::CapsLock
        | KeyCode::ScrollLock
        | KeyCode::NumLock
        | KeyCode::PrintScreen
        | KeyCode::Pause
        | KeyCode::Menu => Vec::new(),
    };
    if key
        .modifiers
        .intersects(KeyModifiers::ALT | KeyModifiers::META | KeyModifiers::SUPER)
        && matches!(
            key.code,
            KeyCode::Backspace | KeyCode::Enter | KeyCode::Tab | KeyCode::Esc
        )
    {
        bytes.insert(0, 0x1b);
    }
    bytes
}

fn encode_character(character: char, modifiers: KeyModifiers) -> Vec<u8> {
    let mut bytes = if modifiers.contains(KeyModifiers::CTRL) {
        let lower = character.to_ascii_lowercase();
        match lower {
            '@' | ' ' => vec![0],
            'a'..='z' => vec![(lower as u8) - b'a' + 1],
            '[' => vec![0x1b],
            '\\' => vec![0x1c],
            ']' => vec![0x1d],
            '^' => vec![0x1e],
            '_' => vec![0x1f],
            '?' => vec![0x7f],
            _ => character.to_string().into_bytes(),
        }
    } else {
        character.to_string().into_bytes()
    };
    if modifiers.intersects(KeyModifiers::ALT | KeyModifiers::META | KeyModifiers::SUPER) {
        bytes.insert(0, 0x1b);
    }
    bytes
}

fn modifier_parameter(modifiers: KeyModifiers) -> u8 {
    1 + u8::from(modifiers.contains(KeyModifiers::SHIFT))
        // The key parser reports Alt as Meta, so Meta encodes as Alt and only
        // Super takes the Super bit, as upstream does since 1b25377b (#1594 / #2020).
        + 2 * u8::from(modifiers.intersects(KeyModifiers::ALT | KeyModifiers::META))
        + 4 * u8::from(modifiers.contains(KeyModifiers::CTRL))
        + 8 * u8::from(modifiers.contains(KeyModifiers::SUPER))
}

fn cursor_key(final_byte: u8, modifiers: KeyModifiers, application_cursor: bool) -> Vec<u8> {
    let parameter = modifier_parameter(modifiers);
    if parameter > 1 {
        return format!("\x1b[1;{parameter}{}", char::from(final_byte)).into_bytes();
    }
    vec![
        0x1b,
        if application_cursor { b'O' } else { b'[' },
        final_byte,
    ]
}

fn tilde_key(number: u8, modifiers: KeyModifiers) -> Vec<u8> {
    let parameter = modifier_parameter(modifiers);
    if parameter == 1 {
        format!("\x1b[{number}~").into_bytes()
    } else {
        format!("\x1b[{number};{parameter}~").into_bytes()
    }
}

/// F1-F4 use SS3, or `CSI 1 ; m P-S` with modifiers. Modified F3 uses
/// `CSI 13 ; m ~` instead, because `CSI 1 ; m R` is also the shape of a cursor
/// position report. F5-F25 use the xterm tilde codes from Ghostty's legacy
/// table. F26-F35 have no legacy code.
fn function_key(number: u8, modifiers: KeyModifiers) -> Vec<u8> {
    const TILDE_CODES: [u8; 21] = [
        15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34, 42, 43, 44, 45, 46,
    ];
    let parameter = modifier_parameter(modifiers);
    match number {
        1..=4 if parameter == 1 => vec![0x1b, b'O', b'P' + number - 1],
        3 => tilde_key(13, modifiers),
        1..=4 => format!("\x1b[1;{parameter}{}", char::from(b'P' + number - 1)).into_bytes(),
        5..=25 => tilde_key(TILDE_CODES[usize::from(number - 5)], modifiers),
        _ => Vec::new(),
    }
}

use super::{KeyCode, KeyEventType, KeyModifiers, MouseButton, MouseEventKind, PASTE_END};

pub(super) fn decode_x11_button(cb: u8) -> (MouseButton, MouseEventKind) {
    let low = cb & 0b0000_0011;
    let motion = cb & 0b0010_0000 != 0;
    let scroll = cb & 0b0100_0000 != 0;

    if scroll {
        let kind = match low {
            0 => MouseEventKind::ScrollUp,
            1 => MouseEventKind::ScrollDown,
            2 => MouseEventKind::ScrollLeft,
            3 => MouseEventKind::ScrollRight,
            _ => MouseEventKind::ScrollUp,
        };
        (MouseButton::None, kind)
    } else if motion {
        let button = match low {
            0 => MouseButton::Left,
            1 => MouseButton::Middle,
            2 => MouseButton::Right,
            _ => MouseButton::None,
        };
        (button, MouseEventKind::Move)
    } else {
        let button = match low {
            0 => MouseButton::Left,
            1 => MouseButton::Middle,
            2 => MouseButton::Right,
            3 => return (MouseButton::None, MouseEventKind::Release),
            _ => MouseButton::None,
        };
        (button, MouseEventKind::Press)
    }
}

/// Decode X11 mouse modifiers from button byte.
pub(super) fn decode_x11_modifiers(cb: u8) -> (bool, bool, bool) {
    let shift = cb & 0b0000_0100 != 0;
    let alt = cb & 0b0000_1000 != 0;
    let ctrl = cb & 0b0001_0000 != 0;
    (shift, alt, ctrl)
}

/// Decode SGR mouse button and event kind.
pub(super) fn decode_sgr_button(cb: u8) -> (MouseButton, MouseEventKind) {
    let low = cb & 0b0000_0011;
    let motion = cb & 0b0010_0000 != 0;
    let scroll = cb & 0b0100_0000 != 0;

    if scroll && !motion {
        let kind = match low {
            0 => MouseEventKind::ScrollUp,
            1 => MouseEventKind::ScrollDown,
            2 => MouseEventKind::ScrollLeft,
            3 => MouseEventKind::ScrollRight,
            _ => MouseEventKind::ScrollUp,
        };
        (MouseButton::None, kind)
    } else if motion {
        // URxvt wheel-bit motion (`cb & 96 == 96`, e.g. ESC[<96;x;yM) reports
        // motion with the last wheel button rather than a held button; leave
        // button as None so stateful mouse parsers map it to the lowest held
        // button or plain move (GH #57 / upstream PR #1917).
        let button = if scroll {
            MouseButton::None
        } else {
            match low {
                0 => MouseButton::Left,
                1 => MouseButton::Middle,
                2 => MouseButton::Right,
                _ => MouseButton::None,
            }
        };
        (button, MouseEventKind::Move)
    } else {
        let button = match low {
            0 => MouseButton::Left,
            1 => MouseButton::Middle,
            2 => MouseButton::Right,
            _ => MouseButton::None,
        };
        (button, MouseEventKind::Press)
    }
}

/// Decode SGR mouse modifiers.
pub(super) fn decode_sgr_modifiers(cb: u8) -> (bool, bool, bool) {
    let shift = cb & 0b0000_0100 != 0;
    let alt = cb & 0b0000_1000 != 0;
    let ctrl = cb & 0b0001_0000 != 0;
    (shift, alt, ctrl)
}

/// Locate the bracketed-paste end marker with an ESC-anchored scan.
///
/// Jumps from ESC byte to ESC byte instead of comparing a six-byte window at
/// every position (upstream PR #1302 class): paste bodies rarely contain ESC,
/// so a large paste costs close to one linear byte scan.
pub(super) fn find_paste_end(haystack: &[u8]) -> Option<usize> {
    if haystack.len() < PASTE_END.len() {
        return None;
    }
    let last_start = haystack.len() - PASTE_END.len();
    let mut from = 0;
    while from <= last_start {
        {
            let rel = haystack[from..=last_start]
                .iter()
                .position(|&b| b == 0x1b)?;
            let start = from + rel;
            if haystack[start..start + PASTE_END.len()] == *PASTE_END {
                return Some(start);
            }
            from = start + 1;
        }
    }
    None
}

pub(super) fn parse_decimal_field_prefix(field: &[u8]) -> Option<u32> {
    let prefix = field.split(|&b| b == b':').next()?;
    if prefix.is_empty() || !prefix.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(prefix).ok()?.parse().ok()
}

/// Extract the second colon-separated subfield of a Kitty field: the shifted
/// codepoint of `codepoint:shifted:base-layout`, or the event type of
/// `modifiers:event-type`, when present.
pub(super) fn parse_decimal_field_alternate(field: &[u8]) -> Option<u32> {
    let alt = field.split(|&b| b == b':').nth(1)?;
    if alt.is_empty() || !alt.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(alt).ok()?.parse().ok()
}

/// Decode a Kitty/modifyOtherKeys codepoint into a key code.
///
/// Functional codepoints map to real keys: the C0 legacy set (Enter, Tab,
/// Esc, Backspace) and the Kitty functional keys in the private-use range
/// 57344-57427 (see [`decode_kitty_functional_key`]). Without that map,
/// private-use codepoints such as 57413 (KP_ADD) or 57358 (CAPS_LOCK) leak
/// into applications as garbage characters (upstream issues #412 and #1648).
/// The Kitty media, volume and modifier keys (57428-57454) have no
/// [`KeyCode`], so they yield `None` and the caller steps over the sequence.
///
/// Shift normalization: a shift-only chord reports the *base* key codepoint,
/// but applications match on the typed character (`+`, `A`). When Shift is
/// the sole modifier, the shifted codepoint (or ASCII uppercase fallback) is
/// used. Chords with Ctrl/Alt keep the base key so keybinding matching stays
/// stable (locked by `test_kitty_alt_key_timeout_split_parses_colon_field`).
pub(super) fn decode_extended_key(
    codepoint: u32,
    shifted: Option<u32>,
    modifiers: KeyModifiers,
) -> Option<KeyCode> {
    match codepoint {
        9 => return Some(KeyCode::Tab),
        13 => return Some(KeyCode::Enter),
        27 => return Some(KeyCode::Esc),
        127 => return Some(KeyCode::Backspace),
        KITTY_FUNCTIONAL_FIRST..=KITTY_FUNCTIONAL_LAST => {
            return decode_kitty_functional_key(codepoint);
        }
        _ => {}
    }
    let mut c = char::from_u32(codepoint)?;
    if modifiers == KeyModifiers::SHIFT {
        if let Some(s) = shifted.and_then(char::from_u32) {
            c = s;
        } else if c.is_ascii_lowercase() {
            c = c.to_ascii_uppercase();
        }
    }
    Some(KeyCode::Char(c))
}

/// Decode a CSI 27 (`modifyOtherKeys`) codepoint.
///
/// Per GH #59 (upstream PR #1919), only Escape, Enter, Tab, and Backspace
/// stay functional in the CSI 27 form; private-use codepoints such as Nerd
/// Fonts Pomicons (`U+E000..=U+E06E`) remain typed characters.
pub(super) fn decode_modify_other_keys_codepoint(
    codepoint: u32,
    modifiers: KeyModifiers,
) -> Option<KeyCode> {
    match codepoint {
        8 | 127 => return Some(KeyCode::Backspace),
        9 => return Some(KeyCode::Tab),
        13 => return Some(KeyCode::Enter),
        27 => return Some(KeyCode::Esc),
        _ => {}
    }
    let mut c = char::from_u32(codepoint)?;
    if modifiers == KeyModifiers::SHIFT && c.is_ascii_lowercase() {
        c = c.to_ascii_uppercase();
    }
    Some(KeyCode::Char(c))
}

/// First codepoint of the Kitty functional-key block (57344, ESCAPE).
pub(super) const KITTY_FUNCTIONAL_FIRST: u32 = 57344;
/// Last codepoint of the Kitty functional-key block (57454, ISO_LEVEL5_SHIFT).
pub(super) const KITTY_FUNCTIONAL_LAST: u32 = 57454;

/// Map a Kitty functional-key codepoint (57344-57454) to a key code.
///
/// Codes follow the Kitty keyboard protocol table, as upstream's
/// `kittyKeyMap` names them. Keypad keys map to the key they type or
/// move by: digits and arithmetic to characters, navigation to the
/// arrow and page keys, KP_BEGIN to [`KeyCode::KeypadBegin`]. Media,
/// volume, modifier and ISO level-shift keys (57428-57454) have no
/// [`KeyCode`] and return `None`.
pub(super) fn decode_kitty_functional_key(codepoint: u32) -> Option<KeyCode> {
    let code = match codepoint {
        57344 => KeyCode::Esc,
        57345 | 57414 => KeyCode::Enter, // ENTER, KP_ENTER
        57346 => KeyCode::Tab,
        57347 => KeyCode::Backspace,
        57348 | 57425 => KeyCode::Insert,   // INSERT, KP_INSERT
        57349 | 57426 => KeyCode::Delete,   // DELETE, KP_DELETE
        57350 | 57417 => KeyCode::Left,     // LEFT, KP_LEFT
        57351 | 57418 => KeyCode::Right,    // RIGHT, KP_RIGHT
        57352 | 57419 => KeyCode::Up,       // UP, KP_UP
        57353 | 57420 => KeyCode::Down,     // DOWN, KP_DOWN
        57354 | 57421 => KeyCode::PageUp,   // PAGE_UP, KP_PAGE_UP
        57355 | 57422 => KeyCode::PageDown, // PAGE_DOWN, KP_PAGE_DOWN
        57356 | 57423 => KeyCode::Home,     // HOME, KP_HOME
        57357 | 57424 => KeyCode::End,      // END, KP_END
        57358 => KeyCode::CapsLock,
        57359 => KeyCode::ScrollLock,
        57360 => KeyCode::NumLock,
        57361 => KeyCode::PrintScreen,
        57362 => KeyCode::Pause,
        57363 => KeyCode::Menu,
        // F1-F35: 35 values, so the narrowing cannot fail.
        57364..=57398 => KeyCode::F(u8::try_from(codepoint - 57363).ok()?),
        // KP_0-KP_9.
        57399..=57408 => KeyCode::Char(char::from_digit(codepoint - 57399, 10)?),
        57409 => KeyCode::Char('.'), // KP_DECIMAL
        57410 => KeyCode::Char('/'), // KP_DIVIDE
        57411 => KeyCode::Char('*'), // KP_MULTIPLY
        57412 => KeyCode::Char('-'), // KP_SUBTRACT
        57413 => KeyCode::Char('+'), // KP_ADD
        57415 => KeyCode::Char('='), // KP_EQUAL
        57416 => KeyCode::Char(','), // KP_SEPARATOR
        57427 => KeyCode::KeypadBegin,
        _ => return None,
    };
    Some(code)
}

/// Whether CSI parameter bytes can belong to a key: digits and the `;` and
/// `:` separators only, never a private-reply marker such as `?` or `>`.
pub(super) fn is_key_parameters(params: &[u8]) -> bool {
    params
        .iter()
        .all(|&b| b.is_ascii_digit() || b == b';' || b == b':')
}

/// Decode a kitty event-type value: 1 press, 2 repeat, 3 release. Any other
/// value is a press, the protocol's default.
pub(super) fn kitty_event_type(value: u32) -> KeyEventType {
    match value {
        2 => KeyEventType::Repeat,
        3 => KeyEventType::Release,
        _ => KeyEventType::Press,
    }
}

pub(super) fn kitty_modifier_flags(value: u32) -> KeyModifiers {
    let encoded = value.saturating_sub(1);
    let mut modifiers = KeyModifiers::empty();
    if encoded & 1 != 0 {
        modifiers |= KeyModifiers::SHIFT;
    }
    if encoded & 2 != 0 {
        modifiers |= KeyModifiers::ALT;
    }
    if encoded & 4 != 0 {
        modifiers |= KeyModifiers::CTRL;
    }
    if encoded & 8 != 0 {
        modifiers |= KeyModifiers::SUPER;
    }
    if encoded & 16 != 0 {
        modifiers |= KeyModifiers::HYPER;
    }
    if encoded & 32 != 0 {
        modifiers |= KeyModifiers::META;
    }
    modifiers
}

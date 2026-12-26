//! Kitty keyboard protocol keys for `parse_keypress`.
//!
//! Ported from `parse.keypress-kitty.ts` in `src/lib/` of `anomalyco/opentui`
//! (core): `parseKittyKeyboard` (lines 304-470) with its special-key form
//! `parseKittySpecialKey` (lines 233-300) and the modifier bits
//! `fromKittyMods` (lines 165-186).

use super::parse_keypress::{ParsedKey, ParsedKeySource, decimal};
use crate::input::KeyEventType;

/// Upstream `kittyKeyMap` (lines 6-137) for code points 57344 to 57454, in
/// order.
const PRIVATE_USE_KEYS: [&str; 111] = [
    "escape",
    "return",
    "tab",
    "backspace",
    "insert",
    "delete",
    "left",
    "right",
    "up",
    "down",
    "pageup",
    "pagedown",
    "home",
    "end",
    "capslock",
    "scrolllock",
    "numlock",
    "printscreen",
    "pause",
    "menu",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
    "f13",
    "f14",
    "f15",
    "f16",
    "f17",
    "f18",
    "f19",
    "f20",
    "f21",
    "f22",
    "f23",
    "f24",
    "f25",
    "f26",
    "f27",
    "f28",
    "f29",
    "f30",
    "f31",
    "f32",
    "f33",
    "f34",
    "f35",
    "kp0",
    "kp1",
    "kp2",
    "kp3",
    "kp4",
    "kp5",
    "kp6",
    "kp7",
    "kp8",
    "kp9",
    "kpdecimal",
    "kpdivide",
    "kpmultiply",
    "kpminus",
    "kpplus",
    "kpenter",
    "kpequal",
    "kpseparator",
    "kpleft",
    "kpright",
    "kpup",
    "kpdown",
    "kppageup",
    "kppagedown",
    "kphome",
    "kpend",
    "kpinsert",
    "kpdelete",
    "clear",
    "mediaplay",
    "mediapause",
    "mediaplaypause",
    "mediareverse",
    "mediastop",
    "mediafastforward",
    "mediarewind",
    "medianext",
    "mediaprev",
    "mediarecord",
    "volumedown",
    "volumeup",
    "mute",
    "leftshift",
    "leftctrl",
    "leftalt",
    "leftsuper",
    "lefthyper",
    "leftmeta",
    "rightshift",
    "rightctrl",
    "rightalt",
    "rightsuper",
    "righthyper",
    "rightmeta",
    "iso_level3_shift",
    "iso_level5_shift",
];

/// Upstream `kittyKeyMap`: the name of a kitty key code point.
fn kitty_key_name(codepoint: i64) -> Option<&'static str> {
    match codepoint {
        9 => Some("tab"),
        13 => Some("return"),
        27 => Some("escape"),
        127 => Some("backspace"),
        57_344..=57_454 => usize::try_from(codepoint - 57_344)
            .ok()
            .and_then(|index| PRIVATE_USE_KEYS.get(index))
            .copied(),
        _ => None,
    }
}

/// Upstream `parseInt(s, 10)`: optional leading white space and sign, then
/// the leading decimal digits; `None` (NaN) when there are none. Large values
/// saturate.
fn js_parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    let (negative, unsigned) = s.strip_prefix('-').map_or_else(
        || (false, s.strip_prefix('+').unwrap_or(s)),
        |rest| (true, rest),
    );
    let digits = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    let value = i64::try_from(decimal(unsigned.as_bytes().get(..digits)?)).unwrap_or(i64::MAX);
    (digits > 0).then_some(if negative { -value } else { value })
}

/// Upstream `printableKeypadText` (KK:141-159): the text of a keypad key.
fn printable_keypad_text(name: &str) -> Option<&'static str> {
    Some(match name {
        "kp0" => "0",
        "kp1" => "1",
        "kp2" => "2",
        "kp3" => "3",
        "kp4" => "4",
        "kp5" => "5",
        "kp6" => "6",
        "kp7" => "7",
        "kp8" => "8",
        "kp9" => "9",
        "kpdecimal" => ".",
        "kpdivide" => "/",
        "kpmultiply" => "*",
        "kpminus" => "-",
        "kpplus" => "+",
        "kpequal" => "=",
        "kpseparator" => ",",
        _ => return None,
    })
}

/// Upstream `functionalKeyMap` (KK:188-199): `CSI 1 ; mods : type LETTER`.
fn functional_key_name(letter: &str) -> Option<&'static str> {
    Some(match letter {
        "A" => "up",
        "B" => "down",
        "C" => "right",
        "D" => "left",
        "H" => "home",
        "F" => "end",
        "E" => "clear",
        "P" => "f1",
        "Q" => "f2",
        "S" => "f4",
        _ => return None,
    })
}

/// Upstream `tildeKeyMap` (KK:202-225): `CSI number ; mods : type ~`.
fn tilde_key_name(number: &str) -> Option<&'static str> {
    Some(match number {
        "1" | "7" => "home",
        "2" => "insert",
        "3" => "delete",
        "4" | "8" => "end",
        "5" => "pageup",
        "6" => "pagedown",
        "11" => "f1",
        "12" => "f2",
        "13" => "f3",
        "14" => "f4",
        "15" => "f5",
        "17" => "f6",
        "18" => "f7",
        "19" => "f8",
        "20" => "f9",
        "21" => "f10",
        "23" => "f11",
        "24" => "f12",
        "29" => "menu",
        "57427" => "clear",
        _ => return None,
    })
}

/// A code point in `1..=0x10ffff` as a character; a lone surrogate, which
/// JavaScript strings can hold, becomes U+FFFD.
fn code_point_char(codepoint: i64) -> Option<char> {
    let scalar = u32::try_from(codepoint)
        .ok()
        .filter(|cp| (1..=0x10_ffff).contains(cp))?;
    Some(char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER))
}

/// Upstream's starting kitty record (KK:258-273, KK:320-335): the source is
/// kitty and Super, Hyper, Caps Lock and Num Lock are known to be off.
fn kitty_record(text: &str) -> ParsedKey {
    let mut key = ParsedKey::unknown(text);
    key.source = ParsedKeySource::Kitty;
    key.super_key = Some(false);
    key.hyper = Some(false);
    key.caps_lock = Some(false);
    key.num_lock = Some(false);
    key
}

/// Kitty modifier field (KK:165-186, KK:392-406): read only above 1, then
/// minus one; bit 1 shift, 2 Alt, 4 ctrl, 8 super, 16 hyper, 32 meta,
/// 64 Caps Lock, 128 Num Lock. Alt sets both `meta` and `option`.
fn set_kitty_modifiers(key: &mut ParsedKey, mask: i64) {
    if mask <= 1 {
        return;
    }
    let bits = (mask - 1) as u32;
    let has = |bit: u32| bits & bit != 0;
    key.shift = has(1);
    key.ctrl = has(4);
    key.meta = has(2) || has(32);
    key.option = has(2);
    key.super_key = Some(has(8));
    key.hyper = Some(has(16));
    key.caps_lock = Some(has(64));
    key.num_lock = Some(has(128));
}

/// Kitty event type (KK:291-298, KK:410-421): 2 is a press with `repeated`
/// set, 3 is a release, and anything else stays a press.
fn set_kitty_event_type(key: &mut ParsedKey, event_type: Option<&str>) {
    match event_type {
        Some("2") => key.repeated = Some(true),
        Some("3") => key.event_type = KeyEventType::Release,
        _ => {}
    }
}

/// Upstream `parseKittySpecialKey` (KK:233-300): `ESC [ digits ; digits :
/// digits` and then `~` or a capital letter. A letter needs the number 1.
fn parse_kitty_special_key(text: &str) -> Option<ParsedKey> {
    let body = text.strip_prefix("\x1b[")?;
    let (number, rest) = body.split_once(';')?;
    let (modifier, rest) = rest.split_once(':')?;
    let (event_type, terminator) = rest.split_at_checked(rest.len().checked_sub(1)?)?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if !digits(number) || !digits(modifier) || !digits(event_type) {
        return None;
    }
    let name = match terminator {
        "~" => tilde_key_name(number)?,
        _ if number == "1" => functional_key_name(terminator)?,
        _ => return None,
    };
    let mut key = kitty_record(text);
    name.clone_into(&mut key.name);
    if let Some(mask) = js_parse_int(modifier) {
        set_kitty_modifiers(&mut key, mask);
    }
    set_kitty_event_type(&mut key, Some(event_type));
    Some(key)
}

/// Upstream `parseKittyKeyboard` (KK:304-470): the special-key form first,
/// then `ESC [ code[:shifted[:base]] ; mods[:type] ; text u`. Returns `None`
/// when `text` is neither form or names no key.
pub(super) fn parse_kitty_keyboard(text: &str) -> Option<ParsedKey> {
    if let Some(key) = parse_kitty_special_key(text) {
        return Some(key);
    }
    let params = text.strip_prefix("\x1b[")?.strip_suffix('u')?;
    if params.is_empty() || params.contains('\x1b') {
        return None;
    }
    let mut fields = params.split(';');
    let mut field1 = fields.next()?.split(':');
    let codepoint = js_parse_int(field1.next()?)?;
    let shifted = field1
        .next()
        .and_then(js_parse_int)
        .and_then(code_point_char);
    let base = field1
        .next()
        .and_then(js_parse_int)
        .and_then(|cp| u32::try_from(cp).ok())
        .filter(|cp| (1..=0x10_ffff).contains(cp));

    let mut key = kitty_record(text);
    let known = kitty_key_name(codepoint);
    if let Some(name) = known {
        name.clone_into(&mut key.name);
        key.code = Some(format!("[{codepoint}u"));
    } else if codepoint != 0 {
        let c = code_point_char(codepoint)?;
        key.name = if c == ' ' {
            "space".to_owned()
        } else {
            c.to_string()
        };
        key.base_code = base;
    }

    // Field 2 is `modifiers:event-type`.
    if let Some(field) = fields.next().filter(|field| !field.is_empty()) {
        let mut parts = field.split(':');
        if let Some(mask) = parts.next().and_then(js_parse_int) {
            set_kitty_modifiers(&mut key, mask);
        }
        set_kitty_event_type(&mut key, parts.next());
    }

    // Field 3 is the text as code points joined by `:`.
    let mut typed: String = fields.next().map_or_default(|field| {
        field
            .split(':')
            .filter_map(|part| js_parse_int(part).and_then(code_point_char))
            .collect()
    });
    // GH #59 (upstream PR #1919): typed private-use characters in
    // U+E000..=U+E06E (for example Nerd Fonts Pomicons) must stay named by
    // their character rather than colliding with Kitty functional key names.
    let is_typed_pua = !typed.is_empty()
        && typed
            .chars()
            .all(|ch| ('\u{e000}'..='\u{e06e}').contains(&ch));
    if is_typed_pua {
        key.name.clone_from(&typed);
        key.code = None;
        key.sequence = typed;
        return Some(key);
    }
    if typed.is_empty() {
        printable_keypad_text(&key.name)
            .unwrap_or_default()
            .clone_into(&mut typed);
    }
    if typed.is_empty() && !key.name.is_empty() && known.is_none() {
        typed = match shifted {
            _ if codepoint == 32 => " ".to_owned(),
            Some(c) if key.shift => c.to_string(),
            _ if key.shift && key.name.encode_utf16().count() == 1 => key.name.to_uppercase(),
            _ => key.name.clone(),
        };
    }

    if typed.is_empty() {
        // Code point 0 is named by its text; without text it is no key.
        return (codepoint != 0).then_some(key);
    }
    if codepoint == 0 {
        key.name.clone_from(&typed);
    }
    key.sequence = typed;
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::super::parse_keypress::{ParseKeypressOptions, parse_keypress};
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn kitty(bytes: &[u8]) -> Option<ParsedKey> {
        parse_keypress(
            bytes,
            &ParseKeypressOptions::default().with_kitty_keyboard(true),
        )
    }

    #[test]
    fn kitty_map_key_gets_its_code() -> TestResult {
        let caps = kitty(b"\x1b[57358;1u").ok_or("missing record")?;
        assert_eq!(caps.name, "capslock");
        assert_eq!(caps.code.as_deref(), Some("[57358u"));
        assert_eq!(caps.source, ParsedKeySource::Kitty);
        assert_eq!(caps.caps_lock, Some(false));
        Ok(())
    }

    #[test]
    fn base_layout_code_point_comes_from_field_one() -> TestResult {
        let ctrl_c = kitty(b"\x1b[99:67:99;5u").ok_or("missing record")?;
        assert_eq!(ctrl_c.name, "c");
        assert!(ctrl_c.ctrl);
        assert_eq!(ctrl_c.base_code, Some(99));
        assert_eq!(ctrl_c.source, ParsedKeySource::Kitty);
        assert!(!ctrl_c.shift);
        assert_eq!(ctrl_c.code, None);
        Ok(())
    }

    #[test]
    fn typed_bom_and_pua_codepoints_preserve_characters_and_are_not_functional_keys() -> TestResult
    {
        use crate::input::{Event, InputParser, KeyCode};

        // GH #56: U+FEFF (BOM) via Kitty CSI 65279 u and raw UTF-8 EF BB BF.
        let bom_kitty = kitty(b"\x1b[65279u").ok_or("missing kitty BOM")?;
        assert_eq!(bom_kitty.name, "\u{feff}");
        assert_eq!(bom_kitty.sequence, "\u{feff}");
        let bom_raw = parse_keypress(b"\xef\xbb\xbf", &ParseKeypressOptions::default())
            .ok_or("missing raw BOM")?;
        assert_eq!(bom_raw.name, "\u{feff}");
        assert_eq!(bom_raw.sequence, "\u{feff}");

        let mut parser = InputParser::new();
        let (ev_k, _) = parser.parse(b"\x1b[65279u")?;
        assert!(matches!(ev_k, Event::Key(k) if k.code == KeyCode::Char('\u{feff}')));
        let (ev_r, _) = parser.parse(b"\xef\xbb\xbf")?;
        assert!(matches!(ev_r, Event::Key(k) if k.code == KeyCode::Char('\u{feff}')));

        // GH #59: PUA U+E000..=U+E06E colliding with Kitty functional numbers
        // must produce typed characters, not Escape/Return/Backspace.
        for (cp, ch) in [
            (57344_u32, '\u{e000}'),
            (57345_u32, '\u{e001}'),
            (57347_u32, '\u{e003}'),
        ] {
            let csi27 = format!("\x1b[27;1;{cp}~");
            let (ev, _) = parser.parse(csi27.as_bytes())?;
            assert!(
                matches!(ev, Event::Key(k) if k.code == KeyCode::Char(ch)),
                "CSI 27 for U+{cp:04X} must decode as Char, got {ev:?}"
            );

            let kitty_typed = format!("\x1b[{cp};1;{cp}u");
            let (ev_kt, _) = parser.parse(kitty_typed.as_bytes())?;
            assert!(
                matches!(ev_kt, Event::Key(k) if k.code == KeyCode::Char(ch)),
                "Kitty typed text for U+{cp:04X} must decode as Char, got {ev_kt:?}"
            );

            let parsed = kitty(kitty_typed.as_bytes()).ok_or("missing kitty PUA key")?;
            assert_eq!(parsed.name, ch.to_string());
            assert_eq!(parsed.sequence, ch.to_string());
            assert_eq!(parsed.code, None);
        }

        // Negative controls: real CSI 27 Enter and Kitty CapsLock stay functional.
        let (enter_ev, _) = parser.parse(b"\x1b[27;2;13~")?;
        assert!(matches!(enter_ev, Event::Key(k) if k.code == KeyCode::Enter));
        let (caps_ev, _) = parser.parse(b"\x1b[57358;1u")?;
        assert!(matches!(caps_ev, Event::Key(k) if k.code == KeyCode::CapsLock));
        Ok(())
    }

    #[test]
    fn caps_lock_and_num_lock_take_the_modifier_bits() -> TestResult {
        let none = kitty(b"\x1b[97;1u").ok_or("missing record")?;
        assert_eq!(none.caps_lock, Some(false));
        assert_eq!(none.num_lock, Some(false));

        let caps = kitty(b"\x1b[97;65u").ok_or("missing record")?;
        assert_eq!(caps.caps_lock, Some(true));
        assert_eq!(caps.num_lock, Some(false));

        let num = kitty(b"\x1b[97;129u").ok_or("missing record")?;
        assert_eq!(num.num_lock, Some(true));
        assert_eq!(num.caps_lock, Some(false));

        let both = kitty(b"\x1b[97;193u").ok_or("missing record")?;
        assert_eq!(both.caps_lock, Some(true));
        assert_eq!(both.num_lock, Some(true));
        assert!(!both.shift);
        Ok(())
    }

    #[test]
    fn repeat_is_a_press_with_repeated_and_release_leaves_it_unset() -> TestResult {
        let repeat = kitty(b"\x1b[97;1:2u").ok_or("missing record")?;
        assert_eq!(repeat.repeated, Some(true));
        assert_eq!(repeat.event_type, KeyEventType::Press);
        assert_eq!(repeat.name, "a");

        let release = kitty(b"\x1b[97;1:3u").ok_or("missing record")?;
        assert_eq!(release.event_type, KeyEventType::Release);
        assert_eq!(release.repeated, None);
        Ok(())
    }

    #[test]
    fn text_field_sets_the_sequence() -> TestResult {
        let shift_a = kitty(b"\x1b[97;2;65u").ok_or("missing record")?;
        assert_eq!(shift_a.sequence, "A");
        assert_eq!(shift_a.raw, "\u{1b}[97;2;65u");
        assert_eq!(shift_a.name, "a");
        assert!(shift_a.shift);
        Ok(())
    }

    #[test]
    fn same_key_from_raw_and_kitty_bytes_keeps_the_byte_source() -> TestResult {
        let from_kitty = kitty(b"\x1b[97;1u").ok_or("missing record")?;
        assert_eq!(from_kitty.name, "a");
        assert_eq!(from_kitty.source, ParsedKeySource::Kitty);
        assert_eq!(from_kitty.caps_lock, Some(false));

        let from_raw = kitty(b"a").ok_or("missing record")?;
        assert_eq!(from_raw.name, "a");
        assert_eq!(from_raw.source, ParsedKeySource::Raw);
        assert_eq!(from_raw.base_code, None);
        assert_eq!(from_raw.caps_lock, None);
        Ok(())
    }

    #[test]
    fn super_hyper_and_meta_bits_on_a_kitty_letter() -> TestResult {
        let z = kitty(b"\x1b[122;57u").ok_or("missing record")?;
        assert_eq!(z.name, "z");
        assert_eq!(z.super_key, Some(true));
        assert_eq!(z.hyper, Some(true));
        assert!(z.meta);
        assert!(!z.option);
        assert!(!z.shift);
        Ok(())
    }
}

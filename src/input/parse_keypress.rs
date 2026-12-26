//! Upstream opentui key record (`ParsedKey`) and `parseKeypress`.
//!
//! Ported from `parse.keypress.ts` in `src/lib/` of `anomalyco/opentui`
//! (core). [`parse_keypress`] reads the bytes of one key and returns the
//! record upstream builds for them. The flags come from the byte form, so
//! `ESC x` sets `meta` but not `option`, as upstream does.

use super::parse_keypress_kitty::parse_kitty_keyboard;
use crate::input::KeyEventType;

/// Where a [`ParsedKey`] came from: upstream `source` (`"raw"` or `"kitty"`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParsedKeySource {
    /// A legacy byte form: a character, a control byte or an ESC sequence.
    Raw,
    /// A kitty keyboard protocol sequence.
    Kitty,
}

/// Options for [`parse_keypress`]: upstream `ParseKeypressOptions`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParseKeypressOptions {
    /// Read kitty keyboard protocol sequences (upstream `useKittyKeyboard`).
    pub use_kitty_keyboard: bool,
}

impl ParseKeypressOptions {
    /// Returns these options with `use_kitty_keyboard` set to `enabled`.
    #[must_use]
    pub const fn with_kitty_keyboard(mut self, enabled: bool) -> Self {
        self.use_kitty_keyboard = enabled;
        self
    }
}

/// One parsed key: upstream `ParsedKey` (`parse.keypress.ts` lines 161-182).
///
/// The optional fields are `None` where upstream leaves them unset.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParsedKey {
    /// Key name, such as `"a"`, `"return"` or `"right"`; `""` when no rule
    /// matched the input.
    pub name: String,
    /// Ctrl was held.
    pub ctrl: bool,
    /// Meta was held. Alt sets this flag.
    pub meta: bool,
    /// Shift was held.
    pub shift: bool,
    /// Option (Alt) was held, as a CSI or kitty modifier field reports it.
    pub option: bool,
    /// The key is a digit.
    pub number: bool,
    /// The text of the key: the input, or the printable character of a
    /// keypad key.
    pub sequence: String,
    /// The input as text, invalid UTF-8 replaced with U+FFFD.
    pub raw: String,
    /// Press, repeat or release.
    pub event_type: KeyEventType,
    /// Legacy byte form or kitty protocol.
    pub source: ParsedKeySource,
    /// The key code of a CSI, SS3 or kitty key, such as `"[A"`.
    pub code: Option<String>,
    /// Super was held; set only by forms that carry a modifier field.
    pub super_key: Option<bool>,
    /// Hyper was held; set only by forms that carry a modifier field.
    pub hyper: Option<bool>,
    /// Caps Lock was on; set only by kitty sequences.
    pub caps_lock: Option<bool>,
    /// Num Lock was on; set only by kitty sequences.
    pub num_lock: Option<bool>,
    /// Kitty base-layout code point, such as 99 for `c`.
    pub base_code: Option<u32>,
    /// `Some(true)` for a kitty repeat event; upstream never sets `false`.
    pub repeated: Option<bool>,
}

/// Parses the bytes of one key into upstream's key record.
///
/// Returns `None` for input that is not a key: mouse reports, terminal
/// responses and paste markers. With `use_kitty_keyboard`, a kitty
/// `CSI ... u` key is read before the legacy forms.
#[must_use]
pub fn parse_keypress(
    input: impl AsRef<[u8]>,
    options: &ParseKeypressOptions,
) -> Option<ParsedKey> {
    let text = normalise(input.as_ref());
    if is_filtered(&text) {
        return None;
    }
    if options.use_kitty_keyboard
        && let Some(key) = parse_kitty_keyboard(&text)
    {
        return Some(key);
    }
    if let Some(key) = parse_modify_other_keys(&text) {
        return Some(key);
    }
    let mut key = ParsedKey::unknown(&text);
    // The raw branches read at most two characters and the function-key
    // form needs at least three, so only one of them can match.
    if !name_function_key(&mut key, &text) {
        name_raw_key(&mut key, &text);
    }
    Some(key)
}

const ESC: char = '\u{1b}';

/// Value of a run of ASCII digits; saturates instead of overflowing.
pub(super) fn decimal(digits: &[u8]) -> u64 {
    digits.iter().fold(0, |value: u64, digit| {
        value
            .saturating_mul(10)
            .saturating_add(u64::from(digit.saturating_sub(b'0')))
    })
}

fn leading_digits(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// Reads `count` runs of digits joined by `;` and returns the rest.
fn digit_runs(mut bytes: &[u8], count: usize) -> Option<&[u8]> {
    for index in 0..count {
        if index > 0 {
            bytes = bytes.strip_prefix(b";")?;
        }
        let digits = leading_digits(bytes);
        bytes = bytes.get(digits..).filter(|_| digits > 0)?;
    }
    Some(bytes)
}

/// Upstream's twelve `null` filters (K:229-289), as byte matchers that read
/// the input once from the front.
fn is_filtered(text: &str) -> bool {
    let bytes = text.as_bytes();
    // SGR mouse reports, complete or partial, with or without the ESC.
    let unescaped = bytes.strip_prefix(b"\x1b").unwrap_or(bytes);
    if let Some(body) = unescaped.strip_prefix(b"[<") {
        let complete = matches!(digit_runs(body, 3), Some(b"M" | b"m"));
        let partial = body.iter().all(|c| c.is_ascii_digit() || *c == b';');
        if complete || partial {
            return true;
        }
    }
    // X10 mouse reports: upstream compares the UTF-16 length.
    if bytes.starts_with(b"\x1b[M") && text.encode_utf16().nth(5).is_some() {
        return true;
    }
    if let Some(csi) = bytes.strip_prefix(b"\x1b[") {
        // Window size and cursor position reports.
        if matches!(digit_runs(csi, 3), Some(b"t")) || matches!(digit_runs(csi, 2), Some(b"R")) {
            return true;
        }
        // Device attributes and mode reports.
        if let Some(query) = csi.strip_prefix(b"?") {
            let run = query
                .iter()
                .take_while(|c| c.is_ascii_digit() || **c == b';')
                .count();
            if run > 0 && matches!(query.get(run..), Some(b"c" | b"$y")) {
                return true;
            }
        }
        // Focus in and out, and the bracketed paste markers.
        if matches!(csi, b"I" | b"O" | b"200~" | b"201~") {
            return true;
        }
    }
    is_osc_response(text)
}

/// OSC response (K:282-284): `ESC ]`, a digit or `;`, any characters but
/// line ends, then `ESC \` or BEL.
fn is_osc_response(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("\x1b]") else {
        return false;
    };
    let mut chars = rest.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_digit() || c == ';') {
        return false;
    }
    let tail = chars.as_str();
    tail.strip_suffix('\x07')
        .or_else(|| tail.strip_suffix("\x1b\\"))
        .is_some_and(|body| !body.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
}

/// Terminal modifier field minus one (K:440-448): bit 1 shift, 2 Alt (meta
/// and option), 4 ctrl, 8 super, 16 hyper. Upstream's `&` reads the value as
/// a 32-bit integer, so a field of 0 sets every flag.
fn set_modifier_bits(key: &mut ParsedKey, field: u64) {
    let bits = field.wrapping_sub(1) as u32;
    let has = |bit: u32| bits & bit != 0;
    key.shift |= has(1);
    key.meta |= has(2);
    key.option |= has(2);
    key.ctrl |= has(4);
    key.super_key = Some(has(8));
    key.hyper = Some(has(16));
}

/// modifyOtherKeys, `ESC [ 27 ; modifier ; code ~` (K:320-356).
fn parse_modify_other_keys(text: &str) -> Option<ParsedKey> {
    let body = text.strip_prefix("\x1b[27;")?.strip_suffix('~')?;
    let (modifier, code) = body.split_once(';')?;
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if !all_digits(modifier) || !all_digits(code) {
        return None;
    }
    let mut key = ParsedKey::unknown(text);
    set_modifier_bits(&mut key, decimal(modifier.as_bytes()));
    let char_code = decimal(code.as_bytes());
    let name = match char_code {
        13 => "return",
        27 => "escape",
        9 => "tab",
        32 => "space",
        127 | 8 => "backspace",
        _ => {
            // `String.fromCharCode` keeps the low 16 bits.
            let unit = (char_code % 65_536) as u32;
            let c = char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER);
            key.sequence = c.to_string();
            key.number = (48..=57).contains(&char_code);
            key.name = c.to_string();
            return Some(key);
        }
    };
    name.clone_into(&mut key.name);
    Some(key)
}

/// Upstream `fnKeyRe` (K:7): one or more ESC, a prefix (`O`, `N`, `[` or
/// `[[`), then digits, an optional `;modifier` and one of `~ ^ $`, or an
/// optional `1;`, optional modifier digits and a letter. The expression has
/// no end anchor, so text after the match is ignored. Returns the key code
/// (K:435: no ESC, no `1;`, no modifier) and the modifier digits.
fn match_function_key(bytes: &[u8]) -> Option<(String, &[u8])> {
    let escapes = bytes.iter().take_while(|c| **c == 0x1b).count();
    let rest = bytes.get(escapes..)?;
    let prefix_len = match rest {
        _ if escapes == 0 => return None,
        [b'[', b'[', ..] => 2,
        [b'O' | b'N' | b'[', ..] => 1,
        _ => return None,
    };
    let (prefix, body) = rest.split_at_checked(prefix_len)?;
    let mut code = String::from_utf8_lossy(prefix).into_owned();

    let (number, after) = body.split_at(leading_digits(body));
    if !number.is_empty() {
        let (modifier, after) = match after {
            [b';', more @ ..] if leading_digits(more) > 0 => more.split_at(leading_digits(more)),
            _ => (&[][..], after),
        };
        if let Some(end @ (b'~' | b'^' | b'$')) = after.first() {
            code.push_str(&String::from_utf8_lossy(number));
            code.push(char::from(*end));
            return Some((code, modifier));
        }
    }

    let body = body.strip_prefix(b"1;").unwrap_or(body);
    let (modifier, after) = body.split_at(leading_digits(body));
    let letter = after.first().filter(|c| c.is_ascii_alphabetic())?;
    code.push(char::from(*letter));
    Some((code, modifier))
}

/// The CSI and SS3 branch of upstream `parseKeypress` (K:425-465). Returns
/// false when the input is not of that form.
fn name_function_key(key: &mut ParsedKey, text: &str) -> bool {
    let Some((code, modifier)) = match_function_key(text.as_bytes()) else {
        return false;
    };
    if text.starts_with("\x1b\x1b") {
        key.option = true;
        key.meta = true;
    }
    set_modifier_bits(
        key,
        if modifier.is_empty() {
            1
        } else {
            decimal(modifier)
        },
    );
    let Some(name) = function_key_name(&code) else {
        // The form matched but names no key: the unknown record.
        key.name.clear();
        key.code = None;
        return true;
    };
    name.clone_into(&mut key.name);
    key.shift |= SHIFT_CODES.contains(&code.as_str());
    key.ctrl |= CTRL_CODES.contains(&code.as_str());
    // SS3 keypad keys (`ss3NumpadPrintable`) type their own name.
    if matches!(code.as_bytes(), [b'O', b'j'..=b'y' | b'X']) {
        name.clone_into(&mut key.sequence);
        key.number = name.bytes().all(|c| c.is_ascii_digit());
    }
    key.code = Some(code);
    true
}

/// Codes upstream reads as shifted (`isShiftKey`, K:131-133).
const SHIFT_CODES: [&str; 12] = [
    "[a", "[b", "[c", "[d", "[e", "[2$", "[3$", "[5$", "[6$", "[7$", "[8$", "[Z",
];

/// Codes upstream reads as ctrl (`isCtrlKey`, K:135-137).
const CTRL_CODES: [&str; 11] = [
    "Oa", "Ob", "Oc", "Od", "Oe", "[2^", "[3^", "[5^", "[6^", "[7^", "[8^",
];

/// Upstream `keyName` (K:9-123), grouped by name.
fn function_key_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "OP" | "[11~" | "[[A" | "[P" => "f1",
        "OQ" | "[12~" | "[[B" | "[Q" => "f2",
        "OR" | "[13~" | "[[C" => "f3",
        "OS" | "[14~" | "[[D" | "[S" => "f4",
        "[[E" | "[15~" => "f5",
        "[17~" => "f6",
        "[18~" => "f7",
        "[19~" => "f8",
        "[20~" => "f9",
        "[21~" => "f10",
        "[23~" => "f11",
        "[24~" => "f12",
        "[29~" => "menu",
        "[57427~" | "[E" | "OE" | "[e" | "Oe" => "clear",
        "[A" | "OA" | "[a" | "p" | "Oa" => "up",
        "[B" | "OB" | "[b" | "n" | "Ob" => "down",
        "[C" | "OC" | "[c" | "f" | "Oc" => "right",
        "[D" | "OD" | "[d" | "b" | "Od" => "left",
        "[F" | "OF" | "[4~" | "[8~" | "[8$" | "[8^" => "end",
        "[H" | "OH" | "[1~" | "[7~" | "[7$" | "[7^" => "home",
        "OM" => "return",
        "Oj" => "*",
        "Ok" => "+",
        "Ol" => ",",
        "Om" => "-",
        "On" => ".",
        "Oo" => "/",
        "Op" => "0",
        "Oq" => "1",
        "Or" => "2",
        "Os" => "3",
        "Ot" => "4",
        "Ou" => "5",
        "Ov" => "6",
        "Ow" => "7",
        "Ox" => "8",
        "Oy" => "9",
        "OX" => "=",
        "[2~" | "[2$" | "[2^" => "insert",
        "[3~" | "[3$" | "[3^" => "delete",
        "[5~" | "[[5~" | "[5$" | "[5^" => "pageup",
        "[6~" | "[[6~" | "[6$" | "[6^" => "pagedown",
        "[Z" => "tab",
        _ => return None,
    })
}

/// Upstream reads one byte above 127 as ESC plus the byte minus 128
/// (K:217-221); any other input is decoded as UTF-8 with replacement.
fn normalise(bytes: &[u8]) -> String {
    match bytes {
        [high] if *high > 127 => [ESC, char::from(high - 128)].iter().collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Upstream `getCtrlKeyName` (K:143-157): Ctrl+A..Ctrl+Z arrive as 0x01..0x1a
/// and Ctrl+\\..Ctrl+_ as 0x1c..0x1f.
fn ctrl_key_name(c: char) -> Option<&'static str> {
    const LETTERS: &str = "abcdefghijklmnopqrstuvwxyz";
    const PUNCTUATION: &str = "\\]^_";
    let code = c as usize;
    match code {
        0 => Some("space"),
        1..=26 => LETTERS.get(code - 1..code),
        28..=31 => PUNCTUATION.get(code - 28..code - 27),
        _ => None,
    }
}

/// The raw branches of upstream `parseKeypress` (K:359-423), in order.
/// Input that matches none of them keeps the unknown record.
fn name_raw_key(key: &mut ParsedKey, text: &str) {
    let mut chars = text.chars();
    let (first, second, third) = (chars.next(), chars.next(), chars.next());
    // Upstream compares `s.length` (UTF-16 units); one char of any width is
    // its "single character" case.
    let single = if second.is_none() { first } else { None };
    let esc_pair = match (first, second, third) {
        (Some(ESC), Some(c), None) => Some(c),
        _ => None,
    };
    let prefixed = esc_pair.is_some();

    match text {
        "\r" | "\x1b\r" => set_name(key, "return", prefixed),
        "\n" | "\x1b\n" => set_name(key, "linefeed", prefixed),
        "\t" => set_name(key, "tab", false),
        "\x08" | "\x1b\x08" | "\x7f" | "\x1b\x7f" => set_name(key, "backspace", prefixed),
        "\x1b" | "\x1b\x1b" => set_name(key, "escape", prefixed),
        " " | "\x1b " => set_name(key, "space", prefixed),
        _ => {
            if let Some(name) = single.and_then(ctrl_key_name) {
                name.clone_into(&mut key.name);
                key.ctrl = true;
            } else if let Some(c) = single {
                name_single_char(key, c);
            } else if let Some(name) = esc_pair.and_then(ctrl_key_name) {
                key.meta = true;
                key.ctrl = true;
                name.clone_into(&mut key.name);
            } else if let Some(c) = esc_pair.filter(|&c| c != '\u{fffd}') {
                key.meta = true;
                key.name = match c {
                    'F' => "right".to_owned(),
                    'B' => "left".to_owned(),
                    _ => {
                        key.shift = c.is_ascii_uppercase();
                        c.to_string()
                    }
                };
            }
        }
    }
}

fn set_name(key: &mut ParsedKey, name: &str, meta: bool) {
    name.clone_into(&mut key.name);
    key.meta = meta;
}

/// Digits set `number`, capitals are named in lower case with `shift`, and
/// any other character is its own name (K:387-400).
fn name_single_char(key: &mut ParsedKey, c: char) {
    if c.is_ascii_uppercase() {
        key.name = c.to_ascii_lowercase().to_string();
        key.shift = true;
    } else {
        key.name = c.to_string();
        key.number = c.is_ascii_digit();
    }
}

impl ParsedKey {
    /// Upstream's default record (K:293-306): no name, every flag false.
    pub(super) fn unknown(text: &str) -> Self {
        Self {
            name: String::new(),
            ctrl: false,
            meta: false,
            shift: false,
            option: false,
            number: false,
            sequence: text.to_owned(),
            raw: text.to_owned(),
            event_type: KeyEventType::Press,
            source: ParsedKeySource::Raw,
            code: None,
            super_key: None,
            hyper: None,
            caps_lock: None,
            num_lock: None,
            base_code: None,
            repeated: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn key(bytes: &[u8]) -> Option<ParsedKey> {
        parse_keypress(bytes, &ParseKeypressOptions::default())
    }

    #[test]
    fn plain_keys_take_name_and_flags_from_the_byte() -> TestResult {
        let a = key(b"a").ok_or("missing record")?;
        assert_eq!(a.name, "a");
        assert_eq!(a.sequence, "a");
        assert_eq!(a.raw, "a");
        assert!(!a.ctrl);
        assert!(!a.meta);
        assert!(!a.shift);
        assert!(!a.option);
        assert!(!a.number);
        assert_eq!(a.event_type, KeyEventType::Press);
        assert_eq!(a.source, ParsedKeySource::Raw);
        assert_eq!(a.code, None);

        let upper = key(b"A").ok_or("missing record")?;
        assert_eq!(upper.name, "a");
        assert!(upper.shift);
        assert_eq!(upper.sequence, "A");

        let five = key(b"5").ok_or("missing record")?;
        assert_eq!(five.name, "5");
        assert!(five.number);

        let etx = key(&[0x03]).ok_or("missing record")?;
        assert_eq!(etx.name, "c");
        assert!(etx.ctrl);

        let nul = key(&[0x00]).ok_or("missing record")?;
        assert_eq!(nul.name, "space");
        assert!(nul.ctrl);
        Ok(())
    }

    #[test]
    fn enter_linefeed_backspace_tab_and_space_read_the_esc_prefix() -> TestResult {
        let cr = key(b"\r").ok_or("missing record")?;
        assert_eq!(cr.name, "return");
        assert!(!cr.meta);
        let esc_cr = key(b"\x1b\r").ok_or("missing record")?;
        assert_eq!(esc_cr.name, "return");
        assert!(esc_cr.meta);

        let lf = key(b"\n").ok_or("missing record")?;
        assert_eq!(lf.name, "linefeed");
        assert!(!lf.meta);

        let del = key(&[0x7f]).ok_or("missing record")?;
        assert_eq!(del.name, "backspace");
        assert!(!del.meta);
        let esc_del = key(&[0x1b, 0x7f]).ok_or("missing record")?;
        assert_eq!(esc_del.name, "backspace");
        assert!(esc_del.meta);

        let tab = key(b"\t").ok_or("missing record")?;
        assert_eq!(tab.name, "tab");

        let space = key(b" ").ok_or("missing record")?;
        assert_eq!(space.name, "space");
        assert!(!space.meta);
        let esc_space = key(b"\x1b ").ok_or("missing record")?;
        assert_eq!(esc_space.name, "space");
        assert!(esc_space.meta);
        Ok(())
    }

    #[test]
    fn escape_alone_doubled_and_before_a_letter() -> TestResult {
        let esc = key(b"\x1b").ok_or("missing record")?;
        assert_eq!(esc.name, "escape");
        assert!(!esc.meta);

        let esc_esc = key(b"\x1b\x1b").ok_or("missing record")?;
        assert_eq!(esc_esc.name, "escape");
        assert!(esc_esc.meta);

        let esc_b = key(b"\x1bb").ok_or("missing record")?;
        assert_eq!(esc_b.name, "b");
        assert!(esc_b.meta);
        assert!(!esc_b.option);
        assert!(!esc_b.shift);
        Ok(())
    }

    #[test]
    fn meta_capital_f_and_b_are_arrows_and_esc_control_sets_ctrl() -> TestResult {
        let esc_f = key(b"\x1bF").ok_or("missing record")?;
        assert_eq!(esc_f.name, "right");
        assert!(esc_f.meta);

        let esc_b = key(b"\x1bB").ok_or("missing record")?;
        assert_eq!(esc_b.name, "left");
        assert!(esc_b.meta);

        let esc_a = key(b"\x1bA").ok_or("missing record")?;
        assert_eq!(esc_a.name, "A");
        assert!(esc_a.meta);
        assert!(esc_a.shift);

        let esc_etx = key(&[0x1b, 0x03]).ok_or("missing record")?;
        assert_eq!(esc_etx.name, "c");
        assert!(esc_etx.meta);
        assert!(esc_etx.ctrl);
        Ok(())
    }

    #[test]
    fn unknown_input_empty_input_and_single_high_byte() -> TestResult {
        let ab = key(b"ab").ok_or("missing record")?;
        assert_eq!(ab.name, "");
        assert_eq!(ab.sequence, "ab");
        assert_eq!(ab.raw, "ab");

        let empty = key(b"").ok_or("missing record")?;
        assert_eq!(empty.name, "");
        assert_eq!(empty.sequence, "");

        let high = key(&[0xe1]).ok_or("missing record")?;
        assert_eq!(high.name, "a");
        assert!(high.meta);
        assert_eq!(high.sequence, "\x1ba");
        Ok(())
    }

    #[test]
    fn utf8_characters_keep_their_text_as_the_name() -> TestResult {
        let e_acute = key(&[0xc3, 0xa9]).ok_or("missing record")?;
        assert_eq!(e_acute.name, "é");
        assert_eq!(e_acute.sequence, "é");
        assert!(!e_acute.shift);

        let grin = key(&[0xf0, 0x9f, 0x98, 0x80]).ok_or("missing record")?;
        assert_eq!(grin.name, "😀");
        assert_eq!(grin.sequence, "😀");
        assert!(!grin.meta);
        Ok(())
    }

    #[test]
    fn raw_letter_leaves_every_optional_field_unset() -> TestResult {
        let a = key(b"a").ok_or("missing record")?;
        assert_eq!(a.name, "a");
        assert_eq!(a.raw, "a");
        assert_eq!(a.sequence, "a");
        assert_eq!(a.source, ParsedKeySource::Raw);
        assert_eq!(a.event_type, KeyEventType::Press);
        assert!(!a.ctrl);
        assert!(!a.meta);
        assert!(!a.shift);
        assert!(!a.option);
        assert!(!a.number);
        assert_eq!(a.caps_lock, None);
        assert_eq!(a.num_lock, None);
        assert_eq!(a.repeated, None);
        assert_eq!(a.super_key, None);
        assert_eq!(a.hyper, None);
        assert_eq!(a.code, None);
        assert_eq!(a.base_code, None);
        Ok(())
    }

    #[test]
    fn digit_sets_number() -> TestResult {
        let seven = key(b"7").ok_or("missing record")?;
        assert!(seven.number);
        assert_eq!(seven.name, "7");
        assert_eq!(seven.sequence, "7");
        Ok(())
    }

    #[test]
    fn esc_letter_sets_meta_without_option() -> TestResult {
        let esc_x = key(b"\x1bx").ok_or("missing record")?;
        assert!(esc_x.meta);
        assert!(!esc_x.option);
        assert!(!esc_x.ctrl);
        assert_eq!(esc_x.raw, "\u{1b}x");
        assert_eq!(esc_x.name, "x");
        Ok(())
    }

    #[test]
    fn invalid_utf8_gives_the_unknown_record_with_replacement_text() -> TestResult {
        let bad = key(&[0xff, 0x61]).ok_or("missing record")?;
        assert_eq!(bad.name, "");
        assert_eq!(bad.raw, "\u{fffd}a");
        assert_eq!(bad.sequence, "\u{fffd}a");
        assert!(!bad.meta);
        Ok(())
    }

    #[test]
    fn csi_arrow_keys_take_code_and_modifier_bits() -> TestResult {
        let up = key(b"\x1b[A").ok_or("missing record")?;
        assert_eq!(up.name, "up");
        assert_eq!(up.code.as_deref(), Some("[A"));
        assert!(!up.ctrl);
        assert!(!up.meta);
        assert!(!up.shift);
        assert!(!up.option);
        assert_eq!(up.super_key, Some(false));
        assert_eq!(up.hyper, Some(false));

        let ctrl_up = key(b"\x1b[1;5A").ok_or("missing record")?;
        assert_eq!(ctrl_up.name, "up");
        assert!(ctrl_up.ctrl);
        assert_eq!(ctrl_up.code.as_deref(), Some("[A"));

        let shift_up = key(b"\x1b[1;2A").ok_or("missing record")?;
        assert!(shift_up.shift);

        let alt_up = key(b"\x1b[1;3A").ok_or("missing record")?;
        assert!(alt_up.meta);
        assert!(alt_up.option);
        Ok(())
    }

    #[test]
    fn csi_and_ss3_function_keys_use_upstream_names_and_codes() -> TestResult {
        let back_tab = key(b"\x1b[Z").ok_or("missing record")?;
        assert_eq!(back_tab.name, "tab");
        assert!(back_tab.shift);
        assert_eq!(back_tab.code.as_deref(), Some("[Z"));

        let delete = key(b"\x1b[3~").ok_or("missing record")?;
        assert_eq!(delete.name, "delete");
        assert_eq!(delete.code.as_deref(), Some("[3~"));

        let f1 = key(b"\x1bOP").ok_or("missing record")?;
        assert_eq!(f1.name, "f1");
        assert_eq!(f1.code.as_deref(), Some("OP"));
        Ok(())
    }

    #[test]
    fn double_esc_prefix_sets_option_and_meta() -> TestResult {
        let up = key(b"\x1b\x1b[A").ok_or("missing record")?;
        assert_eq!(up.name, "up");
        assert!(up.option);
        assert!(up.meta);
        Ok(())
    }

    #[test]
    fn unknown_csi_key_keeps_flags_and_drops_the_code() -> TestResult {
        let unknown = key(b"\x1b[99~").ok_or("missing record")?;
        assert_eq!(unknown.name, "");
        assert_eq!(unknown.code, None);
        assert_eq!(unknown.sequence, "\x1b[99~");
        // K:447 sets `super` before the name lookup fails.
        assert_eq!(unknown.super_key, Some(false));
        Ok(())
    }

    #[test]
    fn mouse_reports_terminal_responses_and_paste_markers_are_filtered() -> TestResult {
        let filtered: [&[u8]; 13] = [
            b"\x1b[<0;10;5M",
            b"\x1b[<0;10;5m",
            b"\x1b[<0;1",
            b"[<0;10;5M",
            b"\x1b[M !!",
            b"\x1b[8;24;80t",
            b"\x1b[12;40R",
            b"\x1b[?1;2c",
            b"\x1b[I",
            b"\x1b[O",
            b"\x1b[200~",
            b"\x1b[201~",
            b"\x1b]0;t\x07",
        ];
        for bytes in filtered {
            assert_eq!(key(bytes), None, "bytes {bytes:?}");
        }
        Ok(())
    }

    #[test]
    fn kitty_csi_u_needs_the_kitty_option() -> TestResult {
        let plain = key(b"\x1b[97;5u").ok_or("missing record")?;
        assert_eq!(plain.name, "");
        assert_eq!(plain.source, ParsedKeySource::Raw);

        let options = ParseKeypressOptions::default().with_kitty_keyboard(true);
        let kitty = parse_keypress(b"\x1b[97;5u", &options).ok_or("missing record")?;
        assert_eq!(kitty.name, "a");
        assert!(kitty.ctrl);
        assert_eq!(kitty.source, ParsedKeySource::Kitty);
        Ok(())
    }

    #[test]
    fn ss3_keypad_key_gives_its_printable_character() -> TestResult {
        let zero = key(b"\x1bOp").ok_or("missing record")?;
        assert_eq!(zero.name, "0");
        assert!(zero.number);
        assert_eq!(zero.sequence, "0");
        assert_eq!(zero.code.as_deref(), Some("Op"));
        Ok(())
    }

    #[test]
    fn kitty_non_latin_third_colon_subfield_populates_base_code() -> TestResult {
        let kitty_opts = ParseKeypressOptions::default().with_kitty_keyboard(true);

        // Cyrillic 'с' (1089) with empty shifted subfield and base layout 'c' (99).
        let cyrillic =
            parse_keypress(b"\x1b[1089::99;5u", &kitty_opts).ok_or("missing cyrillic record")?;
        assert_eq!(cyrillic.name, "с");
        assert!(cyrillic.ctrl);
        assert_eq!(cyrillic.base_code, Some(99));
        assert_eq!(cyrillic.source, ParsedKeySource::Kitty);

        // Korean 'ㅊ' (12618) with explicit shifted and base-layout subfields.
        let korean = parse_keypress(b"\x1b[12618:12618:99;5u", &kitty_opts)
            .ok_or("missing korean record")?;
        assert_eq!(korean.name, "ㅊ");
        assert!(korean.ctrl);
        assert_eq!(korean.base_code, Some(99));

        // Negative controls: without kitty option, without third subfield, or with zero base.
        let disabled = key(b"\x1b[1089::99;5u").ok_or("missing raw fallback record")?;
        assert_eq!(disabled.base_code, None);
        assert_eq!(disabled.source, ParsedKeySource::Raw);

        let no_base =
            parse_keypress(b"\x1b[1089:1057;5u", &kitty_opts).ok_or("missing two-field record")?;
        assert_eq!(no_base.base_code, None);

        let zero_base =
            parse_keypress(b"\x1b[1089::0;5u", &kitty_opts).ok_or("missing zero-base record")?;
        assert_eq!(zero_base.base_code, None);
        Ok(())
    }
}

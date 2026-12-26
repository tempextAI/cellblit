//! Upstream opentui key names for [`KeyEvent`].
//!
//! [`KeyEvent::name`] returns the `name` that upstream opentui gives the same
//! key, so binding tables written for upstream match Rust events. The names
//! come from two upstream files in `src/lib/` of `anomalyco/opentui` (core):
//!
//! - `parse.keypress.ts`: `return`, `escape`, `tab`, `space`, `backspace`
//!   (lines 337-347 and 360-382); `f1`-`f12`, `menu`, `up`, `down`, `right`,
//!   `left`, `clear`, `end`, `home`, `insert`, `delete`, `pageup`, `pagedown`
//!   (the `keyName` table, lines 9-123); `[Z` (Shift+Tab) is `tab` (line 122);
//!   Ctrl+Space (byte 0) is `space` (line 145); a lowercase letter is itself
//!   and an uppercase ASCII letter is its lowercase form with shift set (lines
//!   391-397); any other single character is itself (lines 398-400).
//! - `parse.keypress-kitty.ts`: `capslock`, `scrolllock`, `numlock`,
//!   `printscreen`, `pause`, `menu` (lines 28-33); `f13` and up (from line
//!   36); the keypad names `kp0`-`kp9`, `kpdecimal`, `kpdivide`,
//!   `kpmultiply`, `kpminus`, `kpplus`, `kpenter`, `kpequal`, `kpseparator`,
//!   `kpleft`, `kpright`, `kpup`, `kpdown`, `kppageup`, `kppagedown`,
//!   `kphome`, `kpend`, `kpinsert`, `kpdelete` (lines 73-100); and 57427,
//!   which Rust parses as [`KeyCode::KeypadBegin`], is `clear` (line 101).
//!
//! A `kp*` name needs [`KeyModifiers::KEYPAD`]. Without it, a keypad key has
//! its main-keyboard name, as upstream's `defaultKeyAliases` maps it
//! (`keybinding.internal.ts` lines 20-51).
//!
//! Departures from upstream:
//!
//! - The Rust parser gives `\n` (0x0a, which is also Ctrl+J) the same
//!   [`KeyCode::Enter`] event as `\r`, so both are named `return`. Upstream
//!   names `\n` `linefeed` (`parse.keypress.ts` lines 364-367). A kitty
//!   Ctrl+J (`CSI 106 ; 5 u`) is `j` with Ctrl, as upstream names it.
//! - The parser sets [`KeyModifiers::KEYPAD`] only on the kitty keypad keys
//!   that type text (57399-57416) and only after
//!   [`InputParser::set_report_keypad`](super::InputParser::set_report_keypad).
//!   Kitty keypad navigation keys (57417-57426) therefore come out with
//!   their main-keyboard names, where upstream says `kpleft` and so on. An
//!   event built with `KEYPAD` on a navigation key does get the `kp*` name.
//! - [`KeyCode::Null`] is named `space`, upstream's name for byte 0. Upstream
//!   has no separate key code for it.

use super::{KeyCode, KeyEvent, KeyModifiers};

impl KeyEvent {
    /// Upstream opentui's name for this key: `return`, `escape`, `space`,
    /// `pageup`, `f1`, a lowercase letter, `kpenter`, and so on.
    ///
    /// Modifiers other than [`KeyModifiers::KEYPAD`] do not change the name;
    /// an uppercase ASCII letter is named by its lowercase form, as upstream
    /// names it with shift set. See the module documentation for the source
    /// lines and the departures.
    #[must_use]
    pub fn name(&self) -> String {
        if self.modifiers.contains(KeyModifiers::KEYPAD)
            && let Some(name) = keypad_name(self.code)
        {
            return name.to_owned();
        }
        match self.code {
            KeyCode::Char(c) => char_name(c),
            KeyCode::F(n) => format!("f{n}"),
            code => main_name(code).to_owned(),
        }
    }

    /// Check if Super is held.
    #[must_use]
    pub fn super_key(&self) -> bool {
        self.modifiers.contains(KeyModifiers::SUPER)
    }
}

/// The name of a character key without the keypad flag.
fn char_name(c: char) -> String {
    match c {
        ' ' => "space".to_owned(),
        'A'..='Z' => c.to_ascii_lowercase().to_string(),
        _ => c.to_string(),
    }
}

/// The name of a non-character, non-function key without the keypad flag.
fn main_name(code: KeyCode) -> &'static str {
    match code {
        KeyCode::Backspace => "backspace",
        KeyCode::Enter => "return",
        KeyCode::Left => "left",
        KeyCode::Right => "right",
        KeyCode::Up => "up",
        KeyCode::Down => "down",
        KeyCode::Home => "home",
        KeyCode::End => "end",
        KeyCode::PageUp => "pageup",
        KeyCode::PageDown => "pagedown",
        KeyCode::Tab | KeyCode::BackTab => "tab",
        KeyCode::Delete => "delete",
        KeyCode::Insert => "insert",
        KeyCode::Esc => "escape",
        KeyCode::CapsLock => "capslock",
        KeyCode::ScrollLock => "scrolllock",
        KeyCode::NumLock => "numlock",
        KeyCode::PrintScreen => "printscreen",
        KeyCode::Pause => "pause",
        KeyCode::Menu => "menu",
        KeyCode::KeypadBegin => "clear",
        KeyCode::Null | KeyCode::Char(' ') => "space",
        // Handled by the caller; listed so the match stays exhaustive.
        KeyCode::Char(_) | KeyCode::F(_) => "",
    }
}

/// The kitty `kp*` name for a key that carries the keypad flag, or `None`
/// when the key has no keypad form.
fn keypad_name(code: KeyCode) -> Option<&'static str> {
    let name = match code {
        KeyCode::Char('0') => "kp0",
        KeyCode::Char('1') => "kp1",
        KeyCode::Char('2') => "kp2",
        KeyCode::Char('3') => "kp3",
        KeyCode::Char('4') => "kp4",
        KeyCode::Char('5') => "kp5",
        KeyCode::Char('6') => "kp6",
        KeyCode::Char('7') => "kp7",
        KeyCode::Char('8') => "kp8",
        KeyCode::Char('9') => "kp9",
        KeyCode::Char('.') => "kpdecimal",
        KeyCode::Char('/') => "kpdivide",
        KeyCode::Char('*') => "kpmultiply",
        KeyCode::Char('-') => "kpminus",
        KeyCode::Char('+') => "kpplus",
        KeyCode::Enter => "kpenter",
        KeyCode::Char('=') => "kpequal",
        KeyCode::Char(',') => "kpseparator",
        KeyCode::Left => "kpleft",
        KeyCode::Right => "kpright",
        KeyCode::Up => "kpup",
        KeyCode::Down => "kpdown",
        KeyCode::PageUp => "kppageup",
        KeyCode::PageDown => "kppagedown",
        KeyCode::Home => "kphome",
        KeyCode::End => "kpend",
        KeyCode::Insert => "kpinsert",
        KeyCode::Delete => "kpdelete",
        _ => return None,
    };
    Some(name)
}

//! Keyboard event types.

use bitflags::bitflags;

bitflags! {
    /// Keyboard modifier flags.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct KeyModifiers: u8 {
        /// Shift key.
        const SHIFT = 0b0000_0001;
        /// Alt/Option key.
        const ALT = 0b0000_0010;
        /// Control key.
        const CTRL = 0b0000_0100;
        /// Super/Meta/Windows key (not widely supported).
        const SUPER = 0b0000_1000;
        /// Hyper key (rarely used).
        const HYPER = 0b0001_0000;
        /// Meta key (rarely used, distinct from Alt on some systems).
        const META = 0b0010_0000;
        /// The key came from the numeric keypad. Set only when the parser's
        /// keypad reporting is on (`InputParser::set_report_keypad`);
        /// otherwise keypad keys look like their main-keyboard equivalents.
        const KEYPAD = 0b0100_0000;
    }
}

/// A key code representing a keyboard key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    /// Backspace key.
    Backspace,
    /// Enter/Return key.
    Enter,
    /// Left arrow key.
    Left,
    /// Right arrow key.
    Right,
    /// Up arrow key.
    Up,
    /// Down arrow key.
    Down,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Tab key.
    Tab,
    /// Shift+Tab (backtab).
    BackTab,
    /// Delete key.
    Delete,
    /// Insert key.
    Insert,
    /// Function key (F1-F24).
    F(u8),
    /// A character key (includes space).
    Char(char),
    /// Escape key.
    Esc,
    /// Caps Lock key (rarely reported).
    CapsLock,
    /// Scroll Lock key.
    ScrollLock,
    /// Num Lock key.
    NumLock,
    /// Print Screen key.
    PrintScreen,
    /// Pause key.
    Pause,
    /// Menu key.
    Menu,
    /// Keypad Begin (numpad 5 without numlock).
    KeypadBegin,
    /// Null (Ctrl+Space or Ctrl+@).
    Null,
}

impl KeyCode {
    /// Check if this is a function key.
    #[must_use]
    pub fn is_function_key(&self) -> bool {
        matches!(self, Self::F(_))
    }

    /// Check if this is a character key.
    #[must_use]
    pub fn is_char(&self) -> bool {
        matches!(self, Self::Char(_))
    }

    /// Check if this is a navigation key (arrows, home, end, page up/down).
    #[must_use]
    pub fn is_navigation(&self) -> bool {
        matches!(
            self,
            Self::Left
                | Self::Right
                | Self::Up
                | Self::Down
                | Self::Home
                | Self::End
                | Self::PageUp
                | Self::PageDown
        )
    }

    /// Get the character if this is a character key.
    #[must_use]
    pub fn char(&self) -> Option<char> {
        match self {
            Self::Char(c) => Some(*c),
            _ => None,
        }
    }
}

/// Whether a key went down, repeated while held, or came up.
///
/// Terminals report repeats and releases only when the application turns on
/// the kitty keyboard protocol's event-type flag. Every other key sequence is
/// a press, so a repeat without that flag arrives as another press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyEventType {
    /// The key went down.
    #[default]
    Press,
    /// The key is held and the terminal repeated it.
    Repeat,
    /// The key came up.
    Release,
}

/// A keyboard event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// The key code.
    pub code: KeyCode,
    /// Modifier keys held.
    pub modifiers: KeyModifiers,
    /// Press, repeat or release; a press unless the terminal reported otherwise.
    pub event_type: KeyEventType,
    /// Kitty keyboard protocol base-layout code point (the third colon
    /// subfield of `codepoint:shifted:base-layout` in `CSI ... u`), or `None`
    /// when the terminal did not report one.
    pub base_code: Option<u32>,
}

impl KeyEvent {
    /// Create a new key press.
    #[must_use]
    pub fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self {
            code,
            modifiers,
            event_type: KeyEventType::Press,
            base_code: None,
        }
    }

    /// The same key with a different event type.
    #[must_use]
    pub fn with_event_type(self, event_type: KeyEventType) -> Self {
        Self { event_type, ..self }
    }

    /// The same key with a Kitty base-layout code point.
    #[must_use]
    pub const fn with_base_code(mut self, code: Option<u32>) -> Self {
        self.base_code = code;
        self
    }

    /// Create a key event with no modifiers.
    #[must_use]
    pub fn key(code: KeyCode) -> Self {
        Self::new(code, KeyModifiers::empty())
    }

    /// Create a character key event.
    #[must_use]
    pub fn char(c: char) -> Self {
        Self::key(KeyCode::Char(c))
    }

    /// Create a Ctrl+key event.
    #[must_use]
    pub fn with_ctrl(code: KeyCode) -> Self {
        Self::new(code, KeyModifiers::CTRL)
    }

    /// Create an Alt+key event.
    #[must_use]
    pub fn with_alt(code: KeyCode) -> Self {
        Self::new(code, KeyModifiers::ALT)
    }

    /// Check if Shift is held.
    #[must_use]
    pub fn shift(&self) -> bool {
        self.modifiers.contains(KeyModifiers::SHIFT)
    }

    /// Check if Ctrl is held.
    #[must_use]
    pub fn ctrl(&self) -> bool {
        self.modifiers.contains(KeyModifiers::CTRL)
    }

    /// Check if Alt is held.
    #[must_use]
    pub fn alt(&self) -> bool {
        self.modifiers.contains(KeyModifiers::ALT)
    }

    /// Check if this matches a specific key with optional modifiers, whatever
    /// its event type.
    #[must_use]
    pub fn matches(&self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        self.code == code && self.modifiers == modifiers
    }

    /// Check if this is Ctrl+C.
    #[must_use]
    pub fn is_ctrl_c(&self) -> bool {
        self.matches(KeyCode::Char('c'), KeyModifiers::CTRL)
    }

    /// Check if this is Ctrl+D.
    #[must_use]
    pub fn is_ctrl_d(&self) -> bool {
        self.matches(KeyCode::Char('d'), KeyModifiers::CTRL)
    }

    /// Check if this is Escape.
    #[must_use]
    pub fn is_esc(&self) -> bool {
        self.code == KeyCode::Esc
    }

    /// Check if this is Enter.
    #[must_use]
    pub fn is_enter(&self) -> bool {
        self.code == KeyCode::Enter
    }

    /// Check if the key came from the numeric keypad.
    ///
    /// True only when the parser's keypad reporting is on; see
    /// [`KeyModifiers::KEYPAD`].
    #[must_use]
    pub fn is_keypad(&self) -> bool {
        self.modifiers.contains(KeyModifiers::KEYPAD)
    }
}

impl From<char> for KeyEvent {
    fn from(c: char) -> Self {
        Self::char(c)
    }
}

impl From<KeyCode> for KeyEvent {
    fn from(code: KeyCode) -> Self {
        Self::key(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_event_creation() {
        let event = KeyEvent::char('a');
        assert_eq!(event.code, KeyCode::Char('a'));
        assert!(event.modifiers.is_empty());
    }

    #[test]
    fn test_key_event_modifiers() {
        let event = KeyEvent::with_ctrl(KeyCode::Char('c'));
        assert!(event.ctrl());
        assert!(!event.shift());
        assert!(!event.alt());
        assert!(event.is_ctrl_c());
    }

    #[test]
    fn test_key_code_checks() {
        assert!(KeyCode::F(1).is_function_key());
        assert!(KeyCode::Char('x').is_char());
        assert!(KeyCode::Up.is_navigation());
        assert!(!KeyCode::Enter.is_navigation());
    }

    #[test]
    fn test_key_event_from_char() {
        let event: KeyEvent = 'z'.into();
        assert_eq!(event.code, KeyCode::Char('z'));
        assert_eq!(event.base_code, None);
    }

    #[test]
    fn test_key_event_base_code_builder_and_equality() {
        let plain = KeyEvent::with_ctrl(KeyCode::Char('с'));
        assert_eq!(plain.base_code, None);

        let with_base = plain.with_base_code(Some(u32::from('c')));
        assert_eq!(with_base.base_code, Some(99));
        assert_eq!(with_base.code, KeyCode::Char('с'));
        assert!(with_base.ctrl());

        let repeated = with_base.with_event_type(KeyEventType::Repeat);
        assert_eq!(repeated.base_code, Some(99));
        assert_eq!(repeated.event_type, KeyEventType::Repeat);

        // Negative controls: clearing base_code restores equality with plain,
        // and events with differing base_code do not compare equal.
        assert_ne!(with_base, plain);
        assert_eq!(with_base.with_base_code(None), plain);
        assert!(with_base.matches(KeyCode::Char('с'), KeyModifiers::CTRL));
        assert!(!with_base.matches(KeyCode::Char('c'), KeyModifiers::CTRL));
    }
}

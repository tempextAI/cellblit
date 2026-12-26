//! Key alias table, binding merge and lookup, and the default textarea
//! bindings ( pieces 3 and 4).
//!
//! Ports two files of `anomalyco/opentui` (core):
//!
//! - `src/lib/keybinding.internal.ts`: `defaultKeyAliases` (lines 20-51),
//!   `mergeKeyAliases` and `mergeKeyBindings` (lines 53-71),
//!   `getKeyBindingAction` and `matchesKeyBinding` (lines 114-131),
//!   `buildKeyBindingsMap` (lines 133-157) and `keyBindingToString` (lines
//!   159-182). `getKeyBindingKey` is [`KeyBinding::key`].
//! - `src/renderables/Textarea.ts`: `defaultTextareaKeyBindings` (lines
//!   58-127), as [`default_textarea_key_bindings`].
//!
//! # How a key event is looked up
//!
//! An event's identity is `name:ctrl:shift:meta:super`, as for a binding. The
//! name is [`KeyEvent::name`]. The flags are:
//!
//! - ctrl: [`KeyModifiers::CTRL`].
//! - shift: [`KeyModifiers::SHIFT`], or the key is an ASCII uppercase
//!   [`KeyCode::Char`].
//! - meta: [`KeyModifiers::ALT`] or [`KeyModifiers::META`]. Upstream sets an
//!   event's `meta` when Alt or Meta is held: `src/lib/parse.keypress.ts`
//!   line 330 and `src/lib/parse.keypress-kitty.ts` line 282 ("Alt/Option
//!   sets meta"). A binding has no `alt` flag, so Alt+F reaches a `meta` F
//!   binding.
//! - super: [`KeyModifiers::SUPER`].
//!
//! The uppercase rule exists because the Rust parser does not always set
//! SHIFT on an uppercase letter. A legacy byte `A` is `Char('A')` with no
//! modifier, and `ESC A` is `Char('A')` with ALT only. A kitty Shift+a is
//! `Char('A')` with SHIFT. Upstream legacy parsing names an uppercase letter
//! by its lowercase form and sets `shift` (`parse.keypress.ts` lines
//! 391-397); [`KeyEvent::name`] already gives the lowercase name, and this
//! rule gives the shift flag.
//!
//! # Departures from upstream
//!
//! - The `linefeed` binding in [`default_textarea_key_bindings`] is kept for
//!   parity, but no parsed Rust event reaches it. The parser names `\n`
//!   `return`, a departure documented with [`KeyEvent::name`].
//! - [`KeyBindingMap`] is a type of its own rather than a bare map, so that
//!   only [`build_key_bindings_map`] fills it.

use std::collections::HashMap;

use super::key_binding::{KeyBinding, TextareaAction};
use crate::input::{KeyCode, KeyEvent, KeyModifiers};

/// Key name aliases: an alias name mapped to the name it stands for.
///
/// Upstream `KeyAliasMap`.
pub type KeyAliasMap = HashMap<String, String>;

/// Upstream `TextareaKeyAliasMap` (`Textarea.ts:56`): the same map as
/// [`KeyAliasMap`], under the name the text area uses.
pub type TextareaKeyAliasMap = KeyAliasMap;

/// Upstream `defaultKeyAliases`, in upstream order.
const DEFAULT_KEY_ALIASES: [(&str, &str); 30] = [
    ("enter", "return"),
    ("esc", "escape"),
    ("kp0", "0"),
    ("kp1", "1"),
    ("kp2", "2"),
    ("kp3", "3"),
    ("kp4", "4"),
    ("kp5", "5"),
    ("kp6", "6"),
    ("kp7", "7"),
    ("kp8", "8"),
    ("kp9", "9"),
    ("kpdecimal", "."),
    ("kpdivide", "/"),
    ("kpmultiply", "*"),
    ("kpminus", "-"),
    ("kpplus", "+"),
    ("kpenter", "enter"),
    ("kpequal", "="),
    ("kpseparator", ","),
    ("kpleft", "left"),
    ("kpright", "right"),
    ("kpup", "up"),
    ("kpdown", "down"),
    ("kppageup", "pageup"),
    ("kppagedown", "pagedown"),
    ("kphome", "home"),
    ("kpend", "end"),
    ("kpinsert", "insert"),
    ("kpdelete", "delete"),
];

/// One upstream default textarea binding: name, ctrl, shift, meta, super and
/// action.
type BindingRow = (&'static str, bool, bool, bool, bool, TextareaAction);

/// Upstream `defaultTextareaKeyBindings`, in upstream order.
const DEFAULT_TEXTAREA_KEY_BINDINGS: [BindingRow; 65] = [
    ("left", false, false, false, false, TextareaAction::MoveLeft),
    (
        "right",
        false,
        false,
        false,
        false,
        TextareaAction::MoveRight,
    ),
    ("up", false, false, false, false, TextareaAction::MoveUp),
    ("down", false, false, false, false, TextareaAction::MoveDown),
    (
        "left",
        false,
        true,
        false,
        false,
        TextareaAction::SelectLeft,
    ),
    (
        "right",
        false,
        true,
        false,
        false,
        TextareaAction::SelectRight,
    ),
    ("up", false, true, false, false, TextareaAction::SelectUp),
    (
        "down",
        false,
        true,
        false,
        false,
        TextareaAction::SelectDown,
    ),
    (
        "home",
        false,
        false,
        false,
        false,
        TextareaAction::BufferHome,
    ),
    ("end", false, false, false, false, TextareaAction::BufferEnd),
    (
        "home",
        false,
        true,
        false,
        false,
        TextareaAction::SelectBufferHome,
    ),
    (
        "end",
        false,
        true,
        false,
        false,
        TextareaAction::SelectBufferEnd,
    ),
    ("a", true, false, false, false, TextareaAction::LineHome),
    ("e", true, false, false, false, TextareaAction::LineEnd),
    (
        "a",
        true,
        true,
        false,
        false,
        TextareaAction::SelectLineHome,
    ),
    ("e", true, true, false, false, TextareaAction::SelectLineEnd),
    (
        "a",
        false,
        false,
        true,
        false,
        TextareaAction::VisualLineHome,
    ),
    (
        "e",
        false,
        false,
        true,
        false,
        TextareaAction::VisualLineEnd,
    ),
    (
        "a",
        false,
        true,
        true,
        false,
        TextareaAction::SelectVisualLineHome,
    ),
    (
        "e",
        false,
        true,
        true,
        false,
        TextareaAction::SelectVisualLineEnd,
    ),
    ("f", true, false, false, false, TextareaAction::MoveRight),
    ("b", true, false, false, false, TextareaAction::MoveLeft),
    (
        "w",
        true,
        false,
        false,
        false,
        TextareaAction::DeleteWordBackward,
    ),
    (
        "backspace",
        true,
        false,
        false,
        false,
        TextareaAction::DeleteWordBackward,
    ),
    (
        "d",
        false,
        false,
        true,
        false,
        TextareaAction::DeleteWordForward,
    ),
    (
        "delete",
        false,
        false,
        true,
        false,
        TextareaAction::DeleteWordForward,
    ),
    (
        "delete",
        true,
        false,
        false,
        false,
        TextareaAction::DeleteWordForward,
    ),
    ("d", true, true, false, false, TextareaAction::DeleteLine),
    (
        "k",
        true,
        false,
        false,
        false,
        TextareaAction::DeleteToLineEnd,
    ),
    (
        "u",
        true,
        false,
        false,
        false,
        TextareaAction::DeleteToLineStart,
    ),
    (
        "backspace",
        false,
        false,
        false,
        false,
        TextareaAction::Backspace,
    ),
    (
        "backspace",
        false,
        true,
        false,
        false,
        TextareaAction::Backspace,
    ),
    ("d", true, false, false, false, TextareaAction::Delete),
    ("delete", false, false, false, false, TextareaAction::Delete),
    ("delete", false, true, false, false, TextareaAction::Delete),
    (
        "return",
        false,
        false,
        false,
        false,
        TextareaAction::Newline,
    ),
    (
        "kpenter",
        false,
        false,
        false,
        false,
        TextareaAction::Newline,
    ),
    (
        "linefeed",
        false,
        false,
        false,
        false,
        TextareaAction::Newline,
    ),
    ("return", false, false, true, false, TextareaAction::Submit),
    ("kpenter", false, false, true, false, TextareaAction::Submit),
    ("-", true, false, false, false, TextareaAction::Undo),
    (".", true, false, false, false, TextareaAction::Redo),
    ("z", false, false, false, true, TextareaAction::Undo),
    ("z", false, true, false, true, TextareaAction::Redo),
    ("f", false, false, true, false, TextareaAction::WordForward),
    ("b", false, false, true, false, TextareaAction::WordBackward),
    (
        "right",
        false,
        false,
        true,
        false,
        TextareaAction::WordForward,
    ),
    (
        "left",
        false,
        false,
        true,
        false,
        TextareaAction::WordBackward,
    ),
    (
        "right",
        true,
        false,
        false,
        false,
        TextareaAction::WordForward,
    ),
    (
        "left",
        true,
        false,
        false,
        false,
        TextareaAction::WordBackward,
    ),
    (
        "f",
        false,
        true,
        true,
        false,
        TextareaAction::SelectWordForward,
    ),
    (
        "b",
        false,
        true,
        true,
        false,
        TextareaAction::SelectWordBackward,
    ),
    (
        "right",
        false,
        true,
        true,
        false,
        TextareaAction::SelectWordForward,
    ),
    (
        "left",
        false,
        true,
        true,
        false,
        TextareaAction::SelectWordBackward,
    ),
    (
        "backspace",
        false,
        false,
        true,
        false,
        TextareaAction::DeleteWordBackward,
    ),
    (
        "backspace",
        false,
        false,
        false,
        true,
        TextareaAction::DeleteToLineStart,
    ),
    (
        "left",
        false,
        false,
        false,
        true,
        TextareaAction::VisualLineHome,
    ),
    (
        "right",
        false,
        false,
        false,
        true,
        TextareaAction::VisualLineEnd,
    ),
    ("up", false, false, false, true, TextareaAction::BufferHome),
    ("down", false, false, false, true, TextareaAction::BufferEnd),
    (
        "left",
        false,
        true,
        false,
        true,
        TextareaAction::SelectVisualLineHome,
    ),
    (
        "right",
        false,
        true,
        false,
        true,
        TextareaAction::SelectVisualLineEnd,
    ),
    (
        "up",
        false,
        true,
        false,
        true,
        TextareaAction::SelectBufferHome,
    ),
    (
        "down",
        false,
        true,
        false,
        true,
        TextareaAction::SelectBufferEnd,
    ),
    ("a", false, false, false, true, TextareaAction::SelectAll),
];

/// The upstream default key aliases (`defaultKeyAliases`): `enter` is
/// `return`, `esc` is `escape`, and each kitty keypad name is its
/// main-keyboard name.
#[must_use]
pub fn default_key_aliases() -> KeyAliasMap {
    DEFAULT_KEY_ALIASES
        .iter()
        .map(|(alias, name)| ((*alias).to_owned(), (*name).to_owned()))
        .collect()
}

/// Merge two alias tables; an entry in `custom` replaces the default entry
/// with the same alias name.
///
/// Upstream `mergeKeyAliases`.
#[must_use]
#[allow(
    clippy::implicit_hasher,
    reason = "KeyAliasMap is the one alias table type of this module"
)]
pub fn merge_key_aliases(defaults: &KeyAliasMap, custom: &KeyAliasMap) -> KeyAliasMap {
    let mut merged = defaults.clone();
    merged.extend(custom.iter().map(|(k, v)| (k.clone(), v.clone())));
    merged
}

/// Merge two binding lists by identity ([`KeyBinding::key`]).
///
/// Upstream `mergeKeyBindings`, which fills a JavaScript `Map`: each
/// identity keeps the position of its first binding, a later binding with
/// the same identity replaces that binding in place, and a new identity is
/// appended. A custom binding therefore replaces a default one.
#[must_use]
pub fn merge_key_bindings(defaults: &[KeyBinding], custom: &[KeyBinding]) -> Vec<KeyBinding> {
    let mut merged: Vec<KeyBinding> = Vec::with_capacity(defaults.len() + custom.len());
    let mut position: HashMap<String, usize> = HashMap::with_capacity(merged.capacity());
    for binding in defaults.iter().chain(custom) {
        let key = binding.key();
        if let Some(slot) = position.get(&key).and_then(|&index| merged.get_mut(index)) {
            *slot = binding.clone();
        } else {
            position.insert(key, merged.len());
            merged.push(binding.clone());
        }
    }
    merged
}

/// A lookup table from binding identity to editor action.
///
/// Upstream `Map<string, Action>`, as `buildKeyBindingsMap` returns it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyBindingMap {
    actions: HashMap<String, TextareaAction>,
}

impl KeyBindingMap {
    /// The action bound to an identity string such as `"return:0:0:1:0"`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<TextareaAction> {
        self.actions.get(key).copied()
    }

    /// The number of identities in the table, alias entries included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.actions.len()
    }

    /// Whether the table holds no identity.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }
}

/// Build the lookup table for `bindings`.
///
/// Upstream `buildKeyBindingsMap`. Every binding is first entered by its
/// identity; a later binding with the same identity wins. Then, for each
/// binding whose name has an alias in `aliases` that differs from the name,
/// the identity with the aliased name is set to that binding's action,
/// overwriting any entry there. The alias is one way: a `kpenter` binding
/// also answers `enter`, but an `enter` key does not reach a `kpenter`
/// binding through it.
#[must_use]
#[allow(
    clippy::implicit_hasher,
    reason = "KeyAliasMap is the one alias table type of this module"
)]
pub fn build_key_bindings_map(
    bindings: &[KeyBinding],
    aliases: Option<&KeyAliasMap>,
) -> KeyBindingMap {
    let mut actions: HashMap<String, TextareaAction> = HashMap::with_capacity(bindings.len());
    for binding in bindings {
        actions.insert(binding.key(), binding.action());
    }
    if let Some(aliases) = aliases {
        for binding in bindings {
            if let Some(normalized) = aliases.get(binding.name())
                && normalized != binding.name()
            {
                let aliased = KeyBinding::new(normalized.clone(), binding.action())
                    .with_ctrl(binding.ctrl())
                    .with_shift(binding.shift())
                    .with_meta(binding.meta())
                    .with_super(binding.super_key());
                actions.insert(aliased.key(), binding.action());
            }
        }
    }
    KeyBindingMap { actions }
}

/// Format a binding identity from a key name and the modifier flags of `event`.
fn event_key_with_name(name: &str, event: &KeyEvent) -> String {
    let modifiers = event.modifiers;
    let upper = matches!(event.code, KeyCode::Char(c) if c.is_ascii_uppercase());
    let ctrl = modifiers.contains(KeyModifiers::CTRL);
    let shift = modifiers.contains(KeyModifiers::SHIFT) || upper;
    let meta = modifiers.intersects(KeyModifiers::ALT | KeyModifiers::META);
    let super_key = modifiers.contains(KeyModifiers::SUPER);
    format!(
        "{name}:{}:{}:{}:{}",
        u8::from(ctrl),
        u8::from(shift),
        u8::from(meta),
        u8::from(super_key),
    )
}

/// The identity string of a key event, as [`KeyBinding::key`] forms it.
///
/// See the module documentation for the flag rules.
pub(super) fn event_key(event: &KeyEvent) -> String {
    event_key_with_name(&event.name(), event)
}

/// The fallback identity string built from [`KeyEvent::base_code`], when the
/// terminal reported a Kitty base-layout code point (upstream
/// `keybinding.internal.ts` lines 77-113).
fn base_event_key(event: &KeyEvent) -> Option<String> {
    let ch = event.base_code.and_then(char::from_u32)?;
    let name = match ch {
        ' ' => "space".to_owned(),
        'A'..='Z' => ch.to_ascii_lowercase().to_string(),
        _ => ch.to_string(),
    };
    Some(event_key_with_name(&name, event))
}

/// The action that `map` binds to `event`, or `None`.
///
/// Upstream `getKeyBindingAction`: checks the event's primary key identity
/// first, then falls back to its Kitty base-layout code point
/// ([`KeyEvent::base_code`]) when present.
#[must_use]
pub fn key_binding_action(map: &KeyBindingMap, event: &KeyEvent) -> Option<TextareaAction> {
    map.get(&event_key(event))
        .or_else(|| base_event_key(event).and_then(|key| map.get(&key)))
}

/// Whether `event` has the identity of `binding`, checking its primary key
/// name and falling back to [`KeyEvent::base_code`].
///
/// Upstream `matchesKeyBinding`.
#[must_use]
pub fn matches_key_binding(event: &KeyEvent, binding: &KeyBinding) -> bool {
    let target = binding.key();
    event_key(event) == target || base_event_key(event).is_some_and(|base| base == target)
}

/// A readable form of a binding, such as `"ctrl+shift+y"` or `"escape"`.
///
/// Upstream `keyBindingToString`: the set modifiers in the order ctrl,
/// shift, meta, super, then the key name, joined by `+`.
#[must_use]
pub fn key_binding_to_string(binding: &KeyBinding) -> String {
    let flags = [
        (binding.ctrl(), "ctrl"),
        (binding.shift(), "shift"),
        (binding.meta(), "meta"),
        (binding.super_key(), "super"),
    ];
    let mut parts: Vec<&str> = flags
        .iter()
        .filter(|(set, _)| *set)
        .map(|(_, part)| *part)
        .collect();
    parts.push(binding.name());
    parts.join("+")
}

/// The upstream default textarea bindings (`defaultTextareaKeyBindings`),
/// 65 entries in upstream order.
#[must_use]
pub fn default_textarea_key_bindings() -> Vec<KeyBinding> {
    DEFAULT_TEXTAREA_KEY_BINDINGS
        .iter()
        .map(|&(name, ctrl, shift, meta, super_key, action)| {
            KeyBinding::new(name, action)
                .with_ctrl(ctrl)
                .with_shift(shift)
                .with_meta(meta)
                .with_super(super_key)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn default_map_binds_super_backspace_to_delete_to_line_start() {
        let map = build_key_bindings_map(&default_textarea_key_bindings(), None);
        let super_bs = KeyEvent::new(KeyCode::Backspace, KeyModifiers::SUPER);
        assert_eq!(
            key_binding_action(&map, &super_bs),
            Some(TextareaAction::DeleteToLineStart),
            "GH #72: super+backspace must resolve to DeleteToLineStart"
        );
        // Negative control: plain backspace remains Backspace.
        let plain_bs = KeyEvent::new(KeyCode::Backspace, KeyModifiers::empty());
        assert_eq!(
            key_binding_action(&map, &plain_bs),
            Some(TextareaAction::Backspace)
        );
    }

    #[test]
    fn base_code_fallback_matches_non_latin_key_bindings() {
        let map = build_key_bindings_map(&default_textarea_key_bindings(), None);

        // Cyrillic 'а' with Ctrl and Latin 'a' (97) base_code resolves to LineHome (ctrl+a).
        let ctrl_cyrillic_a =
            KeyEvent::with_ctrl(KeyCode::Char('а')).with_base_code(Some(u32::from('a')));
        assert_eq!(
            key_binding_action(&map, &ctrl_cyrillic_a),
            Some(TextareaAction::LineHome)
        );
        let ctrl_a_binding = KeyBinding::new("a", TextareaAction::LineHome).with_ctrl(true);
        assert!(matches_key_binding(&ctrl_cyrillic_a, &ctrl_a_binding));

        // Explicit binding on the primary character wins over base_code fallback.
        let custom = vec![KeyBinding::new("а", TextareaAction::SelectAll).with_ctrl(true)];
        let custom_map = build_key_bindings_map(
            &merge_key_bindings(&default_textarea_key_bindings(), &custom),
            None,
        );
        assert_eq!(
            key_binding_action(&custom_map, &ctrl_cyrillic_a),
            Some(TextareaAction::SelectAll)
        );

        // Negative controls: without base_code, with wrong modifiers, or with surrogate code point.
        let without_base = KeyEvent::with_ctrl(KeyCode::Char('а'));
        assert_eq!(key_binding_action(&map, &without_base), None);
        assert!(!matches_key_binding(&without_base, &ctrl_a_binding));

        let wrong_mods = KeyEvent::char('а').with_base_code(Some(u32::from('a')));
        assert_eq!(key_binding_action(&map, &wrong_mods), None);
        assert!(!matches_key_binding(&wrong_mods, &ctrl_a_binding));

        let invalid_base = KeyEvent::with_ctrl(KeyCode::Char('а')).with_base_code(Some(0xD800));
        assert_eq!(key_binding_action(&map, &invalid_base), None);
    }
}

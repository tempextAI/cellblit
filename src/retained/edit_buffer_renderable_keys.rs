//! The stored key bindings of
//! [`EditBufferRenderable`](super::EditBufferRenderable) and the body of its
//! `handle_key_press`, kept apart so that the trait file stays small.
//!
//! Upstream builds `_keyBindingsMap` in the `TextareaRenderable` constructor
//! and again in the `keyBindings` and `keyAliasMap` setters
//! (`src/renderables/Textarea.ts` of `anomalyco/opentui`). Here the table is
//! built on the first key press after a change, from the same inputs.

use super::{EditBufferRenderable, EditorCapture};
use crate::input::{KeyCode, KeyEvent, KeyEventType, KeyModifiers};
use crate::retained::key_binding::{KeyBinding, TextareaAction};
use crate::retained::key_binding_map::{
    KeyAliasMap, KeyBindingMap, build_key_bindings_map, default_key_aliases,
    default_textarea_key_bindings, key_binding_action, merge_key_aliases, merge_key_bindings,
};

/// Which editor the default bindings are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyDefaults {
    /// The text area defaults (upstream `defaultTextareaKeyBindings`).
    Textarea,
    /// The text area defaults, then `return`, `kpenter` and `linefeed` bound
    /// to `submit` before the custom bindings, as upstream's
    /// `InputRenderable` constructor passes them (`src/renderables/Input.ts`).
    Input,
}

/// The custom bindings, the custom aliases, and the table built from them.
#[derive(Debug, Default)]
pub struct EditorKeyBindings {
    custom: Vec<KeyBinding>,
    aliases: KeyAliasMap,
    /// `None` until the first lookup after a change.
    map: Option<KeyBindingMap>,
}

impl EditorKeyBindings {
    pub fn bindings(&self) -> &[KeyBinding] {
        &self.custom
    }

    pub fn aliases(&self) -> &KeyAliasMap {
        &self.aliases
    }

    pub fn set_bindings(&mut self, bindings: Vec<KeyBinding>) {
        self.custom = bindings;
        self.map = None;
    }

    pub fn set_aliases(&mut self, aliases: KeyAliasMap) {
        self.aliases = aliases;
        self.map = None;
    }

    /// The action bound to `key`, building the table first when a binding or
    /// an alias changed since the last lookup.
    pub fn action(&mut self, defaults: KeyDefaults, key: &KeyEvent) -> Option<TextareaAction> {
        let map = self.map.get_or_insert_with(|| {
            let mut custom = match defaults {
                KeyDefaults::Textarea => Vec::with_capacity(self.custom.len()),
                KeyDefaults::Input => ["return", "kpenter", "linefeed"]
                    .into_iter()
                    .map(|name| KeyBinding::new(name, TextareaAction::Submit))
                    .collect(),
            };
            custom.extend(self.custom.iter().cloned());
            let merged = merge_key_bindings(&default_textarea_key_bindings(), &custom);
            let aliases = merge_key_aliases(&default_key_aliases(), &self.aliases);
            build_key_bindings_map(&merged, Some(&aliases))
        });
        key_binding_action(map, key)
    }
}

/// The modifiers that keep a key from the printable fallback. Upstream checks
/// `ctrl`, `meta`, `super` and `hyper`; its `meta` is Alt or Meta here.
const COMMAND_MODIFIERS: KeyModifiers = KeyModifiers::CTRL
    .union(KeyModifiers::ALT)
    .union(KeyModifiers::META)
    .union(KeyModifiers::SUPER)
    .union(KeyModifiers::HYPER);

/// Map a bound editor action to its [`EditorCapture`] group, if any.
const fn action_capture_group(action: TextareaAction) -> Option<EditorCapture> {
    match action {
        TextareaAction::Submit => Some(EditorCapture::Submit),
        TextareaAction::MoveLeft
        | TextareaAction::MoveRight
        | TextareaAction::MoveUp
        | TextareaAction::MoveDown
        | TextareaAction::SelectLeft
        | TextareaAction::SelectRight
        | TextareaAction::SelectUp
        | TextareaAction::SelectDown
        | TextareaAction::LineHome
        | TextareaAction::LineEnd
        | TextareaAction::SelectLineHome
        | TextareaAction::SelectLineEnd
        | TextareaAction::VisualLineHome
        | TextareaAction::VisualLineEnd
        | TextareaAction::SelectVisualLineHome
        | TextareaAction::SelectVisualLineEnd
        | TextareaAction::BufferHome
        | TextareaAction::BufferEnd
        | TextareaAction::SelectBufferHome
        | TextareaAction::SelectBufferEnd
        | TextareaAction::WordForward
        | TextareaAction::WordBackward
        | TextareaAction::SelectWordForward
        | TextareaAction::SelectWordBackward => Some(EditorCapture::Navigate),
        _ => None,
    }
}

/// Map a key event and its resolved binding to its [`EditorCapture`] group, if
/// the key falls into one of the four capturable key groups.
fn key_capture_group(key: &KeyEvent, bound: Option<TextareaAction>) -> Option<EditorCapture> {
    if let Some(group) = bound.and_then(action_capture_group) {
        return Some(group);
    }
    match key.code {
        KeyCode::Esc => Some(EditorCapture::Escape),
        KeyCode::Tab | KeyCode::BackTab => Some(EditorCapture::Tab),
        code if code.is_navigation() => Some(EditorCapture::Navigate),
        _ => None,
    }
}

/// Upstream `handleKeyPress` after the binding lookup: `bound` is the action
/// that the bindings give `key`, or `None`.
///
/// Honors [`EditorTraits::suspend`](super::EditorTraits::suspend) (when true,
/// bound edit and navigation actions and captured non-printable keys are
/// ignored while printable characters still insert) and
/// [`EditorTraits::capture`](super::EditorTraits::capture) (when `Some`,
/// keys in the four [`EditorCapture`] groups are handled only when their group
/// is listed in `capture`).
pub fn handle_key_press<E>(editor: &mut E, bound: Option<TextareaAction>, key: &KeyEvent) -> bool
where
    E: EditBufferRenderable + ?Sized,
{
    if key.event_type == KeyEventType::Release {
        return false;
    }
    let suspended = editor.traits().is_suspended();
    if let Some(group) = key_capture_group(key, bound)
        && editor.traits().capture.is_some()
    {
        if suspended || !editor.traits().captures(group) {
            return false;
        }
        return bound.is_none_or(|action| editor.apply_action(action));
    }
    if !suspended && let Some(action) = bound {
        return editor.apply_action(action);
    }
    if key.modifiers.intersects(COMMAND_MODIFIERS) {
        return false;
    }
    match key.code {
        KeyCode::Char(ch) if ch >= ' ' && ch != '\x7f' => {
            let mut text = [0u8; 4];
            editor.insert(ch.encode_utf8(&mut text));
            true
        }
        _ => false,
    }
}

//! Generic action key bindings.
//!
//! Ports the generic form of upstream `anomalyco/opentui` (core)
//! `src/lib/keybinding.internal.ts`: `KeyBinding<Action>` (lines 8-10),
//! `mergeKeyBindings` (lines 57-71), `getKeyBindingKey` (lines 73-75),
//! `getKeyBindingAction` (lines 114-127) and `buildKeyBindingsMap` (lines
//! 133-157). Upstream controls other than the textarea, such as Select and
//! TabSelect, name their own action types through this one generic binding.
//!
//! [`KeyBinding`](super::KeyBinding) and
//! [`KeyBindingMap`](super::KeyBindingMap) are fixed to
//! [`TextareaAction`](super::TextareaAction); making them generic would change
//! public types. This module adds the generic types beside them. The merge,
//! alias and lookup rules are the same as in
//! [`key_binding_map`](super::key_binding_map), and the event identity uses
//! the same flag rules, so the two tables answer a key event the same way.
//! The alias table is [`KeyAliasMap`], unchanged.
//!
//! Upstream also looks an event up by kitty's base-layout code point; Rust
//! key events carry no such code, so only the parsed name is tried, as in
//! [`key_binding_map`](super::key_binding_map).

use std::collections::HashMap;

use super::key_binding_map::{KeyAliasMap, event_key};
use crate::input::KeyEvent;

/// One key, with its modifier flags, bound to one action of type `A`.
///
/// Upstream `KeyBinding<Action>` (`KeyBindingLike` plus `action`). Upstream
/// keeps `alt` out of a binding; so does this type. Each flag is `false`
/// unless a builder sets it, as an absent upstream flag is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ActionKeyBinding<A> {
    name: String,
    ctrl: bool,
    shift: bool,
    meta: bool,
    super_key: bool,
    action: A,
}

impl<A> ActionKeyBinding<A> {
    /// A binding of the key `name`, with no modifier flags, to `action`.
    #[must_use]
    pub fn new(name: impl Into<String>, action: A) -> Self {
        Self {
            name: name.into(),
            ctrl: false,
            shift: false,
            meta: false,
            super_key: false,
            action,
        }
    }

    /// This binding with the Ctrl flag set to `ctrl`.
    #[must_use]
    pub fn with_ctrl(mut self, ctrl: bool) -> Self {
        self.ctrl = ctrl;
        self
    }

    /// This binding with the Shift flag set to `shift`.
    #[must_use]
    pub fn with_shift(mut self, shift: bool) -> Self {
        self.shift = shift;
        self
    }

    /// This binding with the Meta flag set to `meta`.
    #[must_use]
    pub fn with_meta(mut self, meta: bool) -> Self {
        self.meta = meta;
        self
    }

    /// This binding with the Super flag set to `super_key`.
    #[must_use]
    pub fn with_super(mut self, super_key: bool) -> Self {
        self.super_key = super_key;
        self
    }

    /// The key name, as upstream key events name keys (for example `"k"` or
    /// `"return"`).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the binding needs Ctrl.
    #[must_use]
    pub const fn ctrl(&self) -> bool {
        self.ctrl
    }

    /// Whether the binding needs Shift.
    #[must_use]
    pub const fn shift(&self) -> bool {
        self.shift
    }

    /// Whether the binding needs Meta.
    #[must_use]
    pub const fn meta(&self) -> bool {
        self.meta
    }

    /// Whether the binding needs Super (upstream `super`, a Rust keyword).
    #[must_use]
    pub const fn super_key(&self) -> bool {
        self.super_key
    }

    /// The identity string of this binding.
    ///
    /// Upstream `getKeyBindingKey`: `name:ctrl:shift:meta:super`, where each
    /// flag is `1` or `0`, as [`KeyBinding::key`](super::KeyBinding::key)
    /// forms it. The action is not part of it, so two bindings of the same
    /// key and flags have the same identity.
    #[must_use]
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            self.name,
            u8::from(self.ctrl),
            u8::from(self.shift),
            u8::from(self.meta),
            u8::from(self.super_key),
        )
    }
}

impl<A: Copy> ActionKeyBinding<A> {
    /// The action this binding runs.
    #[must_use]
    pub const fn action(&self) -> A {
        self.action
    }
}

/// A lookup table from binding identity to action.
///
/// Upstream `Map<string, Action>`, as `buildKeyBindingsMap` returns it. Only
/// [`build_action_key_bindings_map`] fills it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionKeyBindingMap<A> {
    actions: HashMap<String, A>,
}

impl<A> Default for ActionKeyBindingMap<A> {
    fn default() -> Self {
        Self {
            actions: HashMap::new(),
        }
    }
}

impl<A: Copy> ActionKeyBindingMap<A> {
    /// The action bound to an identity string such as `"up:0:1:0:0"`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<A> {
        self.actions.get(key).copied()
    }
}

impl<A> ActionKeyBindingMap<A> {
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

/// Merge two binding lists by identity ([`ActionKeyBinding::key`]).
///
/// Upstream `mergeKeyBindings`, which fills a JavaScript `Map`: each
/// identity keeps the position of its first binding, a later binding with
/// the same identity replaces that binding in place, and a new identity is
/// appended. A custom binding therefore replaces a default one. This is the
/// rule of [`merge_key_bindings`](super::merge_key_bindings).
#[must_use]
pub fn merge_action_key_bindings<A: Clone>(
    defaults: &[ActionKeyBinding<A>],
    custom: &[ActionKeyBinding<A>],
) -> Vec<ActionKeyBinding<A>> {
    let mut merged: Vec<ActionKeyBinding<A>> = Vec::with_capacity(defaults.len() + custom.len());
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

/// Build the lookup table for `bindings`.
///
/// Upstream `buildKeyBindingsMap`, with the rules of
/// [`build_key_bindings_map`](super::build_key_bindings_map). Every binding
/// is first entered by its identity; a later binding with the same identity
/// wins. Then, for each binding whose name has an alias in `aliases` that
/// differs from the name, the identity with the aliased name is set to that
/// binding's action, overwriting any entry there. The alias is one way: an
/// `enter` binding also answers `return`, but a `return` binding does not
/// answer `enter` through it.
#[must_use]
#[allow(
    clippy::implicit_hasher,
    reason = "KeyAliasMap is the one alias table type of the key binding modules"
)]
pub fn build_action_key_bindings_map<A: Copy>(
    bindings: &[ActionKeyBinding<A>],
    aliases: Option<&KeyAliasMap>,
) -> ActionKeyBindingMap<A> {
    let mut actions: HashMap<String, A> = HashMap::with_capacity(bindings.len());
    for binding in bindings {
        actions.insert(binding.key(), binding.action());
    }
    if let Some(aliases) = aliases {
        for binding in bindings {
            if let Some(normalized) = aliases.get(binding.name())
                && normalized != binding.name()
            {
                let aliased = ActionKeyBinding::new(normalized.clone(), binding.action())
                    .with_ctrl(binding.ctrl())
                    .with_shift(binding.shift())
                    .with_meta(binding.meta())
                    .with_super(binding.super_key());
                actions.insert(aliased.key(), binding.action());
            }
        }
    }
    ActionKeyBindingMap { actions }
}

/// The action that `map` binds to `event`, or `None`.
///
/// Upstream `getKeyBindingAction`, without the base-layout lookup. The
/// event identity follows the flag rules of
/// [`key_binding_map`](super::key_binding_map): an ASCII uppercase
/// character sets the shift flag, and Alt or Meta sets the meta flag.
#[must_use]
pub fn action_key_binding_lookup<A: Copy>(
    map: &ActionKeyBindingMap<A>,
    event: &KeyEvent,
) -> Option<A> {
    map.get(&event_key(event))
}

//! Keys and focus of [`TabSelectRenderable`](super::TabSelectRenderable):
//! upstream `handleKeyPress`, the `keyBindings` and `keyAliasMap` setters
//! (`TabSelect.ts:311-329`, `:436-446`) and the base `focus` and `blur`
//! (`Renderable.ts:399-464`). Line numbers refer to `TabSelect.ts` in
//! `@opentui/core` 0.5.14 unless they name another file.

use crate::input::KeyEvent;
use crate::retained::action_key_binding::{
    ActionKeyBindingMap, action_key_binding_lookup, build_action_key_bindings_map,
    merge_action_key_bindings,
};
use crate::retained::base::Renderable;
use crate::retained::key_binding_map::{KeyAliasMap, default_key_aliases, merge_key_aliases};
use crate::retained::select_keys::{
    TabSelectAction, TabSelectKeyBinding, default_tab_select_key_bindings,
};

impl super::TabSelectRenderable {
    /// Upstream `handleKeyPress` (:311-329): run the action bound to `key`
    /// and return whether the key was bound.
    ///
    /// `move-left` runs [`move_left`](Self::move_left), `move-right` runs
    /// [`move_right`](Self::move_right) and `select-current` runs
    /// [`select_current`](Self::select_current). Every bound key returns
    /// `true`, even when the move is blocked and nothing is reported; any
    /// other key returns `false`. The focus flag is not checked, as upstream
    /// does not check it. Upstream keys reach a focused node through the
    /// renderer; here the application calls this method (written exception
    /// R106).
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        match action_key_binding_lookup(&self.key_bindings_map, key) {
            Some(TabSelectAction::MoveLeft) => {
                self.move_left();
                true
            }
            Some(TabSelectAction::MoveRight) => {
                self.move_right();
                true
            }
            Some(TabSelectAction::SelectCurrent) => {
                self.select_current();
                true
            }
            None => false,
        }
    }

    /// Replace the custom key bindings and rebuild the lookup table from the
    /// defaults, these bindings and the stored aliases (:436-440). A binding
    /// with the same key and flags as a default binding replaces it.
    pub fn set_key_bindings(&mut self, bindings: Vec<TabSelectKeyBinding>) {
        self.key_bindings = bindings;
        self.key_bindings_map = bindings_map(&self.key_bindings, &self.key_alias_map);
    }

    /// Replace the custom key aliases, merged over the default aliases, and
    /// rebuild the lookup table from the stored bindings (:442-446).
    pub fn set_key_alias_map(&mut self, aliases: KeyAliasMap) {
        self.key_alias_map = merge_key_aliases(&default_key_aliases(), &aliases);
        self.key_bindings_map = bindings_map(&self.key_bindings, &self.key_alias_map);
    }

    /// Draw with the focused colors from now on (`Renderable.ts:399-430`).
    /// A destroyed or already focused node is left as it is.
    ///
    /// This does not take focus from another node and emits no event,
    /// because nothing in the retained tree tracks focus (written exception
    /// R001).
    pub fn focus(&mut self) {
        if self.is_destroyed() || self.focused {
            return;
        }
        self.focused = true;
        self.mark_dirty();
    }

    /// Draw with the plain colors from now on (`Renderable.ts:445-464`). A
    /// node that is not focused is left as it is.
    pub fn blur(&mut self) {
        if !self.focused {
            return;
        }
        self.focused = false;
        self.mark_dirty();
    }

    /// Whether the node draws with the focused colors. A new node is not
    /// focused.
    #[must_use]
    pub const fn is_focused(&self) -> bool {
        self.focused
    }
}

/// Upstream `mergeKeyBindings(defaultTabSelectKeybindings, bindings)` then
/// `buildKeyBindingsMap(merged, aliases)` (:122-123).
pub(super) fn bindings_map(
    bindings: &[TabSelectKeyBinding],
    aliases: &KeyAliasMap,
) -> ActionKeyBindingMap<TabSelectAction> {
    let merged = merge_action_key_bindings(&default_tab_select_key_bindings(), bindings);
    build_action_key_bindings_map(&merged, Some(aliases))
}

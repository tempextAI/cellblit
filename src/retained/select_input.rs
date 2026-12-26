//! Keys and focus for [`SelectRenderable`](super::SelectRenderable):
//! upstream `handleKeyPress` and the `keyBindings` and `keyAliasMap`
//! setters (`Select.ts:338-362`, :514-524), and the base `focus`, `blur`
//! and `visible` setter (`Renderable.ts:346-366`, :399-464) in
//! `@opentui/core` 0.5.14.
//!
//! # Keys
//!
//! The node keeps the custom bindings and the merged alias table, and a
//! lookup table built from the default bindings
//! ([`default_select_key_bindings`]) with the custom ones merged over them by
//! key identity (:154-157). The application calls
//! [`SelectRenderable::handle_key_press`] with a key it routes to the node;
//! keys do not reach the node through the tree (written exception R106).
//! Upstream does not check focus there, and neither does this port.
//!
//! # Focus
//!
//! [`SelectRenderable::focus`] and [`SelectRenderable::blur`] set one flag
//! that changes only the drawing: while focused the node fills with the
//! focused background and draws the names of entries that are not selected
//! in the focused text color (:174, :201). The flag starts `false`, as
//! upstream's does. There is no focus manager and no focused or blurred
//! event (written exception R001); focus is an input the application gives,
//! as for [`InputRenderable`](crate::retained::InputRenderable).

use crate::input::KeyEvent;
use crate::retained::action_key_binding::{
    action_key_binding_lookup, build_action_key_bindings_map, merge_action_key_bindings,
};
use crate::retained::base::Renderable;
use crate::retained::key_binding_map::{KeyAliasMap, default_key_aliases, merge_key_aliases};
use crate::retained::select_keys::{SelectAction, SelectKeyBinding, default_select_key_bindings};

impl super::SelectRenderable {
    /// Run the action bound to `key` and return `true`, or return `false`
    /// when no binding matches: upstream `handleKeyPress` (:338-362).
    ///
    /// `move-up` and `move-down` move one entry, the fast moves move by the
    /// fast step, and `select-current` chooses the selected entry. Every
    /// bound action returns `true`, also when nothing moves or, on an empty
    /// list, nothing is chosen. Focus is not checked.
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        let Some(action) = action_key_binding_lookup(&self.key_bindings_map, key) else {
            return false;
        };
        match action {
            SelectAction::MoveUp => self.move_up(1),
            SelectAction::MoveDown => self.move_down(1),
            SelectAction::MoveUpFast => self.move_up(self.fast_scroll_step),
            SelectAction::MoveDownFast => self.move_down(self.fast_scroll_step),
            SelectAction::SelectCurrent => self.select_current(),
        }
        true
    }

    /// Replace the custom key bindings and rebuild the lookup table with the
    /// stored aliases (:514-518). An entry with the same key identity as a
    /// default replaces it.
    pub fn set_key_bindings(&mut self, bindings: Vec<SelectKeyBinding>) {
        self.key_bindings = bindings;
        self.rebuild_key_map();
    }

    /// Merge `aliases` over the default aliases, store the result and
    /// rebuild the lookup table with the stored bindings (:520-524).
    pub fn set_key_alias_map(&mut self, aliases: KeyAliasMap) {
        self.key_alias_map = merge_key_aliases(&default_key_aliases(), &aliases);
        self.rebuild_key_map();
    }

    /// Draw with the focused colors (`Renderable.ts:399-404`). A destroyed
    /// node stays unfocused. This takes focus from nothing: focus was removed
    /// from the retained tree (written exception R001), so the application
    /// calls `focus` and `blur` itself.
    pub fn focus(&mut self) {
        if self.state.destroyed || self.focused {
            return;
        }
        self.focused = true;
        self.mark_dirty();
    }

    /// Draw with the unfocused colors again (`Renderable.ts:445-449`).
    pub fn blur(&mut self) {
        if self.focused {
            self.focused = false;
            self.mark_dirty();
        }
    }

    /// Whether the node draws with the focused colors.
    #[must_use]
    pub const fn is_focused(&self) -> bool {
        self.focused
    }

    /// Build the lookup table from the default bindings with the custom
    /// bindings merged over them, and the stored aliases (:155-157).
    pub(super) fn rebuild_key_map(&mut self) {
        let merged = merge_action_key_bindings(&default_select_key_bindings(), &self.key_bindings);
        self.key_bindings_map = build_action_key_bindings_map(&merged, Some(&self.key_alias_map));
    }

    /// Store the visible flag like the base method. A change while focused
    /// also blurs the node (`Renderable.ts:346`, :362-364).
    pub(super) fn store_visible(&mut self, v: bool) {
        if self.state.visible != v {
            self.state.visible = v;
            self.mark_dirty();
            self.blur();
        }
    }
}

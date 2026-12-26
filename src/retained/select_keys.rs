//! Select and tab-select actions and default key bindings (
//! piece 1b).
//!
//! Ports from upstream `anomalyco/opentui` (core):
//!
//! - `src/renderables/Select.ts`: `SelectAction` (line 24),
//!   `SelectKeyBinding` (line 26) and `defaultSelectKeybindings` (lines
//!   28-37).
//! - `src/renderables/TabSelect.ts`: `TabSelectAction` (line 23),
//!   `TabSelectKeyBinding` (line 25) and `defaultTabSelectKeybindings`
//!   (lines 27-34).
//!
//! The bindings are [`ActionKeyBinding`] values; build a lookup table with
//! [`build_action_key_bindings_map`](super::build_action_key_bindings_map)
//! and answer a key event with
//! [`action_key_binding_lookup`](super::action_key_binding_lookup).
//!
//! # Departure from upstream
//!
//! Both default lists keep the upstream `linefeed` entry for parity, but no
//! parsed Rust event reaches it: [`KeyEvent::name`](crate::input::KeyEvent::name)
//! names `\n` `return`, as documented in
//! [`key_binding_map`](super::key_binding_map).

use std::fmt;

use super::action_key_binding::ActionKeyBinding;

/// An action of the select control.
///
/// Upstream `SelectAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SelectAction {
    /// Move the selection up one item (upstream `"move-up"`).
    MoveUp,
    /// Move the selection down one item (upstream `"move-down"`).
    MoveDown,
    /// Move the selection up by the fast scroll step (upstream
    /// `"move-up-fast"`).
    MoveUpFast,
    /// Move the selection down by the fast scroll step (upstream
    /// `"move-down-fast"`).
    MoveDownFast,
    /// Select the current item (upstream `"select-current"`).
    SelectCurrent,
}

impl SelectAction {
    /// The upstream string name of this action.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MoveUp => "move-up",
            Self::MoveDown => "move-down",
            Self::MoveUpFast => "move-up-fast",
            Self::MoveDownFast => "move-down-fast",
            Self::SelectCurrent => "select-current",
        }
    }

    /// The action with the upstream string name `name`, if there is one.
    ///
    /// The match is exact and case-sensitive, as in upstream.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "move-up" => Some(Self::MoveUp),
            "move-down" => Some(Self::MoveDown),
            "move-up-fast" => Some(Self::MoveUpFast),
            "move-down-fast" => Some(Self::MoveDownFast),
            "select-current" => Some(Self::SelectCurrent),
            _ => None,
        }
    }
}

impl fmt::Display for SelectAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An action of the tab-select control.
///
/// Upstream `TabSelectAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TabSelectAction {
    /// Move the selection one tab left (upstream `"move-left"`).
    MoveLeft,
    /// Move the selection one tab right (upstream `"move-right"`).
    MoveRight,
    /// Select the current tab (upstream `"select-current"`).
    SelectCurrent,
}

impl TabSelectAction {
    /// The upstream string name of this action.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MoveLeft => "move-left",
            Self::MoveRight => "move-right",
            Self::SelectCurrent => "select-current",
        }
    }

    /// The action with the upstream string name `name`, if there is one.
    ///
    /// The match is exact and case-sensitive, as in upstream.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "move-left" => Some(Self::MoveLeft),
            "move-right" => Some(Self::MoveRight),
            "select-current" => Some(Self::SelectCurrent),
            _ => None,
        }
    }
}

impl fmt::Display for TabSelectAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One select key binding.
///
/// Upstream `SelectKeyBinding`.
pub type SelectKeyBinding = ActionKeyBinding<SelectAction>;

/// One tab-select key binding.
///
/// Upstream `TabSelectKeyBinding`.
pub type TabSelectKeyBinding = ActionKeyBinding<TabSelectAction>;

/// The upstream default select bindings, in upstream order.
///
/// Upstream `defaultSelectKeybindings`.
#[must_use]
pub fn default_select_key_bindings() -> Vec<SelectKeyBinding> {
    vec![
        SelectKeyBinding::new("up", SelectAction::MoveUp),
        SelectKeyBinding::new("k", SelectAction::MoveUp),
        SelectKeyBinding::new("down", SelectAction::MoveDown),
        SelectKeyBinding::new("j", SelectAction::MoveDown),
        SelectKeyBinding::new("up", SelectAction::MoveUpFast).with_shift(true),
        SelectKeyBinding::new("down", SelectAction::MoveDownFast).with_shift(true),
        SelectKeyBinding::new("return", SelectAction::SelectCurrent),
        SelectKeyBinding::new("kpenter", SelectAction::SelectCurrent),
        SelectKeyBinding::new("linefeed", SelectAction::SelectCurrent),
    ]
}

/// The upstream default tab-select bindings, in upstream order.
///
/// Upstream `defaultTabSelectKeybindings`.
#[must_use]
pub fn default_tab_select_key_bindings() -> Vec<TabSelectKeyBinding> {
    vec![
        TabSelectKeyBinding::new("left", TabSelectAction::MoveLeft),
        TabSelectKeyBinding::new("[", TabSelectAction::MoveLeft),
        TabSelectKeyBinding::new("right", TabSelectAction::MoveRight),
        TabSelectKeyBinding::new("]", TabSelectAction::MoveRight),
        TabSelectKeyBinding::new("return", TabSelectAction::SelectCurrent),
        TabSelectKeyBinding::new("kpenter", TabSelectAction::SelectCurrent),
        TabSelectKeyBinding::new("linefeed", TabSelectAction::SelectCurrent),
    ]
}

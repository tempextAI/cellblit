//! Textarea editor actions and the key binding type that names them.
//!
//! Ports upstream `anomalyco/opentui` `Textarea.ts` lines 17-55
//! (`TextareaAction`, and `KeyBinding = BaseKeyBinding<TextareaAction>`) and
//! `keybinding.internal.ts` lines 1-80 (`KeyBindingLike`, `KeyBinding<Action>`
//! and `getKeyBindingKey`). Upstream `Input.ts` declares
//! `InputAction = TextareaAction`, so one concrete action type serves both
//! editors and [`KeyBinding`] is not generic.
//!
//! This table maps one key, with its modifier flags, to one editor action, and
//! two bindings are the same binding when their identity strings
//! ([`KeyBinding::key`]) are equal. The keymap in [`crate::input`] is a different
//! system: it maps an application's named commands to the keys that run them.
//! The two do not share types.
//!
//! This module holds only the action names and the binding type. The key
//! alias table, the merge rules and the lookup come in later pieces
//! ( pieces 3 and 4). No field is added to `KeyEvent`,
//! `InputOptions` or `TextareaOptions`.

use std::fmt;

/// An editing action that a textarea or input key binding can name.
///
/// Upstream `TextareaAction`. The variants are in upstream order. Upstream
/// `InputAction` is the same type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextareaAction {
    /// Move the cursor one cell left (upstream `"move-left"`).
    MoveLeft,
    /// Move the cursor one cell right (upstream `"move-right"`).
    MoveRight,
    /// Move the cursor one line up (upstream `"move-up"`).
    MoveUp,
    /// Move the cursor one line down (upstream `"move-down"`).
    MoveDown,
    /// Extend the selection one cell left (upstream `"select-left"`).
    SelectLeft,
    /// Extend the selection one cell right (upstream `"select-right"`).
    SelectRight,
    /// Extend the selection one line up (upstream `"select-up"`).
    SelectUp,
    /// Extend the selection one line down (upstream `"select-down"`).
    SelectDown,
    /// Move to the start of the logical line (upstream `"line-home"`).
    LineHome,
    /// Move to the end of the logical line (upstream `"line-end"`).
    LineEnd,
    /// Select to the start of the logical line (upstream `"select-line-home"`).
    SelectLineHome,
    /// Select to the end of the logical line (upstream `"select-line-end"`).
    SelectLineEnd,
    /// Move to the start of the visual line (upstream `"visual-line-home"`).
    VisualLineHome,
    /// Move to the end of the visual line (upstream `"visual-line-end"`).
    VisualLineEnd,
    /// Select to the start of the visual line (upstream `"select-visual-line-home"`).
    SelectVisualLineHome,
    /// Select to the end of the visual line (upstream `"select-visual-line-end"`).
    SelectVisualLineEnd,
    /// Move to the start of the buffer (upstream `"buffer-home"`).
    BufferHome,
    /// Move to the end of the buffer (upstream `"buffer-end"`).
    BufferEnd,
    /// Select to the start of the buffer (upstream `"select-buffer-home"`).
    SelectBufferHome,
    /// Select to the end of the buffer (upstream `"select-buffer-end"`).
    SelectBufferEnd,
    /// Delete the current line (upstream `"delete-line"`).
    DeleteLine,
    /// Delete from the cursor to the line end (upstream `"delete-to-line-end"`).
    DeleteToLineEnd,
    /// Delete from the line start to the cursor (upstream `"delete-to-line-start"`).
    DeleteToLineStart,
    /// Delete the character before the cursor (upstream `"backspace"`).
    Backspace,
    /// Delete the character after the cursor (upstream `"delete"`).
    Delete,
    /// Insert a line break (upstream `"newline"`).
    Newline,
    /// Undo the last edit (upstream `"undo"`).
    Undo,
    /// Redo the last undone edit (upstream `"redo"`).
    Redo,
    /// Move the cursor one word forward (upstream `"word-forward"`).
    WordForward,
    /// Move the cursor one word backward (upstream `"word-backward"`).
    WordBackward,
    /// Extend the selection one word forward (upstream `"select-word-forward"`).
    SelectWordForward,
    /// Extend the selection one word backward (upstream `"select-word-backward"`).
    SelectWordBackward,
    /// Delete the word after the cursor (upstream `"delete-word-forward"`).
    DeleteWordForward,
    /// Delete the word before the cursor (upstream `"delete-word-backward"`).
    DeleteWordBackward,
    /// Select the whole buffer (upstream `"select-all"`).
    SelectAll,
    /// Submit the editor content (upstream `"submit"`).
    Submit,
}

impl TextareaAction {
    /// The upstream string name of this action.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MoveLeft => "move-left",
            Self::MoveRight => "move-right",
            Self::MoveUp => "move-up",
            Self::MoveDown => "move-down",
            Self::SelectLeft => "select-left",
            Self::SelectRight => "select-right",
            Self::SelectUp => "select-up",
            Self::SelectDown => "select-down",
            Self::LineHome => "line-home",
            Self::LineEnd => "line-end",
            Self::SelectLineHome => "select-line-home",
            Self::SelectLineEnd => "select-line-end",
            Self::VisualLineHome => "visual-line-home",
            Self::VisualLineEnd => "visual-line-end",
            Self::SelectVisualLineHome => "select-visual-line-home",
            Self::SelectVisualLineEnd => "select-visual-line-end",
            Self::BufferHome => "buffer-home",
            Self::BufferEnd => "buffer-end",
            Self::SelectBufferHome => "select-buffer-home",
            Self::SelectBufferEnd => "select-buffer-end",
            Self::DeleteLine => "delete-line",
            Self::DeleteToLineEnd => "delete-to-line-end",
            Self::DeleteToLineStart => "delete-to-line-start",
            Self::Backspace => "backspace",
            Self::Delete => "delete",
            Self::Newline => "newline",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::WordForward => "word-forward",
            Self::WordBackward => "word-backward",
            Self::SelectWordForward => "select-word-forward",
            Self::SelectWordBackward => "select-word-backward",
            Self::DeleteWordForward => "delete-word-forward",
            Self::DeleteWordBackward => "delete-word-backward",
            Self::SelectAll => "select-all",
            Self::Submit => "submit",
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
            "move-up" => Some(Self::MoveUp),
            "move-down" => Some(Self::MoveDown),
            "select-left" => Some(Self::SelectLeft),
            "select-right" => Some(Self::SelectRight),
            "select-up" => Some(Self::SelectUp),
            "select-down" => Some(Self::SelectDown),
            "line-home" => Some(Self::LineHome),
            "line-end" => Some(Self::LineEnd),
            "select-line-home" => Some(Self::SelectLineHome),
            "select-line-end" => Some(Self::SelectLineEnd),
            "visual-line-home" => Some(Self::VisualLineHome),
            "visual-line-end" => Some(Self::VisualLineEnd),
            "select-visual-line-home" => Some(Self::SelectVisualLineHome),
            "select-visual-line-end" => Some(Self::SelectVisualLineEnd),
            "buffer-home" => Some(Self::BufferHome),
            "buffer-end" => Some(Self::BufferEnd),
            "select-buffer-home" => Some(Self::SelectBufferHome),
            "select-buffer-end" => Some(Self::SelectBufferEnd),
            "delete-line" => Some(Self::DeleteLine),
            "delete-to-line-end" => Some(Self::DeleteToLineEnd),
            "delete-to-line-start" => Some(Self::DeleteToLineStart),
            "backspace" => Some(Self::Backspace),
            "delete" => Some(Self::Delete),
            "newline" => Some(Self::Newline),
            "undo" => Some(Self::Undo),
            "redo" => Some(Self::Redo),
            "word-forward" => Some(Self::WordForward),
            "word-backward" => Some(Self::WordBackward),
            "select-word-forward" => Some(Self::SelectWordForward),
            "select-word-backward" => Some(Self::SelectWordBackward),
            "delete-word-forward" => Some(Self::DeleteWordForward),
            "delete-word-backward" => Some(Self::DeleteWordBackward),
            "select-all" => Some(Self::SelectAll),
            "submit" => Some(Self::Submit),
            _ => None,
        }
    }
}

impl fmt::Display for TextareaAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One key, with its modifier flags, bound to one editor action.
///
/// Upstream `KeyBinding<TextareaAction>` (`KeyBindingLike` plus `action`).
/// The type is concrete because upstream Input and Textarea share one action
/// type. Upstream keeps `alt` out of a binding; so does this type. Each flag
/// is `false` unless a builder sets it, as an absent upstream flag is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyBinding {
    name: String,
    ctrl: bool,
    shift: bool,
    meta: bool,
    super_key: bool,
    action: TextareaAction,
}

impl KeyBinding {
    /// A binding of the key `name`, with no modifier flags, to `action`.
    #[must_use]
    pub fn new(name: impl Into<String>, action: TextareaAction) -> Self {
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

    /// The key name, as upstream key events name keys (for example `"a"` or
    /// `"return"`).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The action this binding runs.
    #[must_use]
    pub const fn action(&self) -> TextareaAction {
        self.action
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
    /// flag is `1` or `0`. The action is not part of it, so two bindings of
    /// the same key and flags have the same identity.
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

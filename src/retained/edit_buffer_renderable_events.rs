//! The change events and callbacks of
//! [`EditBufferRenderable`](super::EditBufferRenderable), kept apart so that
//! the trait file stays small. They are re-exported from the parent module.

use super::EditorTraits;
use crate::retained::input::InputValueEvents;
use crate::text::EditorView;
use crate::unicode::{display_width_with_method, graphemes_with_method};

/// The cursor position that an editor reports after a cursor change.
///
/// Upstream `CursorChangeEvent`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CursorChangeEvent {
    /// The logical line of the cursor, from 0.
    pub line: usize,
    /// The display column of the cursor in its logical line, from 0.
    ///
    /// This is a count of terminal cells, not of characters. A wide grapheme
    /// counts two cells, and a tab extends to the next tab stop.
    pub visual_column: usize,
}

impl CursorChangeEvent {
    /// The event for the cursor of `editor`.
    fn of(editor: &EditorView) -> Self {
        let edit = editor.edit_buffer();
        let cursor = edit.cursor();
        let buffer = edit.buffer();
        let rope = buffer.rope();
        let line_start = rope.line_to_char(cursor.row);
        let prefix = rope
            .slice(line_start..cursor.offset.max(line_start))
            .to_string();
        let method = buffer.width_method();
        let tab_width = usize::from(buffer.tab_width().max(1));
        let mut visual_column = 0usize;
        for grapheme in graphemes_with_method(&prefix, method) {
            let width = if grapheme == "\t" {
                tab_width - visual_column % tab_width
            } else {
                display_width_with_method(grapheme, method)
            };
            // A width override can make a grapheme any `usize` wide.
            visual_column = visual_column.saturating_add(width);
        }
        Self {
            line: cursor.row,
            visual_column,
        }
    }
}

/// The event that an editor reports after its text changes.
///
/// Upstream `ContentChangeEvent`, which has no payload. Read the text from the
/// editor after the editing call returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ContentChangeEvent {}

/// The event that a text area reports when it is submitted.
///
/// Upstream `SubmitEvent`, which has no payload. Read the text from the editor
/// after [`submit`](super::EditBufferRenderable::submit) returns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct SubmitEvent {}

/// Callback for
/// [`EditBufferRenderable::set_on_cursor_change`](super::EditBufferRenderable::set_on_cursor_change).
pub type CursorChangeCallback = Box<dyn FnMut(&CursorChangeEvent)>;
/// Callback for
/// [`EditBufferRenderable::set_on_content_change`](super::EditBufferRenderable::set_on_content_change).
pub type ContentChangeCallback = Box<dyn FnMut(&ContentChangeEvent)>;
/// Callback for
/// [`EditBufferRenderable::set_on_traits_change`](super::EditBufferRenderable::set_on_traits_change).
/// It gets the new traits first and the previous traits second.
pub type TraitsChangeCallback = Box<dyn FnMut(&EditorTraits, &EditorTraits)>;
/// Callback for
/// [`EditBufferRenderable::set_on_submit`](super::EditBufferRenderable::set_on_submit).
pub type SubmitCallback = Box<dyn FnMut(&SubmitEvent)>;

/// The traits and the change callbacks of one editor.
#[derive(Default)]
pub(in crate::retained) struct EditorEvents {
    pub(super) traits: EditorTraits,
    pub(super) on_cursor_change: Option<CursorChangeCallback>,
    pub(super) on_content_change: Option<ContentChangeCallback>,
    pub(super) on_traits_change: Option<TraitsChangeCallback>,
    pub(super) on_submit: Option<SubmitCallback>,
    /// The minimum length and the value callbacks of an input.
    pub(in crate::retained) input: InputValueEvents,
}

impl EditorEvents {
    /// Replace the traits, and report them if they differ from the current traits.
    pub(super) fn set_traits(&mut self, traits: EditorTraits) {
        if self.traits == traits {
            return;
        }
        let previous = std::mem::replace(&mut self.traits, traits);
        if let Some(callback) = self.on_traits_change.as_mut() {
            callback(&self.traits, &previous);
        }
    }

    /// Clear the traits, as upstream does at the start of `destroy`.
    pub(in crate::retained) fn clear_traits(&mut self) {
        self.set_traits(EditorTraits::default());
    }

    /// Report the cursor of `editor`.
    pub(in crate::retained) fn cursor_changed(&mut self, editor: &EditorView) {
        if let Some(callback) = self.on_cursor_change.as_mut() {
            callback(&CursorChangeEvent::of(editor));
        }
    }

    /// Report an edit: the cursor of `editor`, the content, and then the
    /// value of an input.
    pub(in crate::retained) fn edited(&mut self, editor: &EditorView) {
        self.content_changed(editor);
        self.input.edited(editor);
    }

    /// Report the cursor of `editor` and the content, but not the value of
    /// an input: upstream's `maxLength` setter changes the text without an
    /// `input` event.
    pub(in crate::retained) fn content_changed(&mut self, editor: &EditorView) {
        self.cursor_changed(editor);
        if let Some(callback) = self.on_content_change.as_mut() {
            callback(&ContentChangeEvent {});
        }
    }

    /// Call the submit callback, if there is one.
    pub(super) fn submitted(&mut self) {
        if let Some(callback) = self.on_submit.as_mut() {
            callback(&SubmitEvent {});
        }
    }
}

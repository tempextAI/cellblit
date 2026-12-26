//! Cursor and content callbacks of an [`EditBuffer`], as upstream's
//! `edit-buffer.ts` emits `cursor-changed` and `content-changed`.
//!
//! The event names belong to `EventEmitter`, which the compatibility plan
//! gives to the TypeScript compatibility layer, so this crate offers callbacks. They run
//! at once, inside the method that caused them, because this crate has no
//! event loop.

use super::{CursorPosition, EditBuffer};

/// Callback for [`EditBuffer::set_on_cursor_change`]. It receives the cursor
/// after the change.
pub type EditCursorCallback = Box<dyn FnMut(&CursorPosition) + Send>;

/// Callback for [`EditBuffer::set_on_content_change`].
pub type EditContentCallback = Box<dyn FnMut() + Send>;

/// The callbacks of one edit buffer, and whether a composite edit holds them
/// back until it ends.
#[derive(Default)]
pub(super) struct EditEvents {
    on_cursor_change: Option<EditCursorCallback>,
    on_content_change: Option<EditContentCallback>,
    held: bool,
}

impl EditEvents {
    /// Hold the callbacks back, and return whether they were already held.
    pub(super) fn hold(&mut self) -> bool {
        std::mem::replace(&mut self.held, true)
    }

    /// End a hold that [`hold`](Self::hold) started; `was_held` is its result.
    pub(super) fn release(&mut self, was_held: bool) {
        self.held = was_held;
    }
}

impl EditBuffer {
    /// Set the callback that runs when the cursor moves or an edit changes
    /// the text, as upstream's `cursor-changed` event. `None` removes it.
    ///
    /// A cursor move reports only when the cursor ends at a different row,
    /// column or offset. An edit reports the cursor and then the content,
    /// and only when the text changed. Changes made through
    /// [`buffer_mut`](Self::buffer_mut) or
    /// [`highlighted_buffer_mut`](Self::highlighted_buffer_mut) report
    /// nothing. Retained editors keep their own callbacks; this one is not
    /// joined to them.
    pub fn set_on_cursor_change(&mut self, callback: Option<EditCursorCallback>) {
        self.events.on_cursor_change = callback;
    }

    /// Set the callback that runs when an edit changes the text, as
    /// upstream's `content-changed` event. `None` removes it.
    ///
    /// It runs after the cursor callback of the same edit. An edit that
    /// changes nothing, such as [`delete_backward`](Self::delete_backward) at
    /// the start of the text, reports nothing.
    pub fn set_on_content_change(&mut self, callback: Option<EditContentCallback>) {
        self.events.on_content_change = callback;
    }

    /// Report the cursor, unless a composite edit holds the callbacks back.
    pub(super) fn cursor_changed(&mut self) {
        if self.events.held {
            return;
        }
        let position = self.get_cursor_position();
        if let Some(callback) = self.events.on_cursor_change.as_mut() {
            callback(&position);
        }
    }

    /// Report the cursor when it differs from `before`.
    pub(super) fn cursor_moved_from(&mut self, before: super::Cursor) {
        if self.cursor != before {
            self.cursor_changed();
        }
    }

    /// Report an edit: the cursor and then the content.
    pub(super) fn edited(&mut self) {
        if self.events.held {
            return;
        }
        self.cursor_changed();
        if let Some(callback) = self.events.on_content_change.as_mut() {
            callback();
        }
    }
}

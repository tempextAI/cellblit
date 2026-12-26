//! Minimum length, focus and the input, change and enter callbacks of
//! [`InputRenderable`], after `minLength`, `focus`, `blur`, `submit` and the
//! `input`, `change` and `enter` events in `src/renderables/Input.ts` of
//! `anomalyco/opentui`.
//!
//! The input keeps the last committed value. It is the value at creation;
//! [`InputRenderable::focus`] records it again, and a change that
//! [`InputRenderable::blur`] or the submit reports records the new value.
//!
//! The input callback runs after each edit that changes the text, as the
//! content-change callback does. Upstream's `input` event also fires after a
//! delete or an undo that changes nothing; this crate keeps its rule that an
//! edit that changes nothing reports nothing.

use std::error::Error;
use std::fmt;

use super::InputRenderable;
use crate::retained::base::Renderable;
use crate::text::EditorView;

/// Callback for [`InputRenderable::set_on_input`],
/// [`InputRenderable::set_on_change`] and [`InputRenderable::set_on_enter`].
/// It gets the value of the input.
pub type InputValueCallback = Box<dyn FnMut(&str)>;

/// The error that [`InputRenderable::set_min_length`] returns when the
/// minimum is greater than the maximum length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct InputLengthError {
    /// The minimum length that was refused, in characters.
    pub min: usize,
    /// The maximum length in force, in characters.
    pub max: usize,
}

impl fmt::Display for InputLengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "minimum length {} is greater than maximum length {}",
            self.min, self.max
        )
    }
}

impl Error for InputLengthError {}

/// The minimum length, the last committed value and the value callbacks of
/// one input. A text area keeps the default and never uses it.
#[derive(Default)]
pub(in crate::retained) struct InputValueEvents {
    min_length: usize,
    last_committed: String,
    on_input: Option<InputValueCallback>,
    on_change: Option<InputValueCallback>,
    on_enter: Option<InputValueCallback>,
}

impl InputValueEvents {
    /// Call the input callback with the text of `editor`, after an edit that
    /// changed it.
    pub(in crate::retained) fn edited(&mut self, editor: &EditorView) {
        if let Some(callback) = self.on_input.as_mut() {
            callback(&editor.edit_buffer().text());
        }
    }

    /// Record `value` as committed and call the change callback, if `value`
    /// differs from the last committed value.
    fn commit(&mut self, value: String) {
        if value == self.last_committed {
            return;
        }
        self.last_committed = value;
        if let Some(callback) = self.on_change.as_mut() {
            callback(&self.last_committed);
        }
    }
}

impl InputRenderable {
    /// Record the value at creation as the last committed value.
    pub(in crate::retained) fn record_initial_value(&mut self) {
        self.core.events.input.last_committed = self.core.text();
    }

    /// Direct input at this field: draw the caret, and record the value as
    /// the last committed value, as upstream `focus` does.
    ///
    /// This does not take focus from anything, because nothing here tracks
    /// focus. See the [module documentation](super).
    pub fn focus(&mut self) {
        if !self.core.focused {
            self.core.focused = true;
            self.mark_dirty();
        }
        self.core.events.input.last_committed = self.core.text();
    }

    /// Stop drawing the caret. First, if the value differs from the last
    /// committed value, record it and call the change callback, as upstream
    /// `blur` does. A destroyed input reports no change.
    pub fn blur(&mut self) {
        if !self.state.destroyed {
            let value = self.core.text();
            self.core.events.input.commit(value);
        }
        if self.core.focused {
            self.core.focused = false;
            self.mark_dirty();
        }
    }

    /// The minimum value length in characters that a submit accepts. The
    /// default is 0.
    #[must_use]
    pub fn min_length(&self) -> usize {
        self.core.events.input.min_length
    }

    /// The maximum value length in characters, or `None` for no maximum.
    #[must_use]
    pub fn max_length(&self) -> Option<usize> {
        self.core.max_length
    }

    /// Set the minimum value length in characters that a submit accepts.
    ///
    /// # Errors
    ///
    /// Returns [`InputLengthError`] and keeps the current minimum when `min`
    /// is greater than the maximum length, as upstream's `minLength` setter
    /// refuses it.
    pub fn set_min_length(&mut self, min: usize) -> Result<(), InputLengthError> {
        if let Some(max) = self.core.max_length
            && min > max
        {
            return Err(InputLengthError { min, max });
        }
        self.core.events.input.min_length = min;
        Ok(())
    }

    /// Set or remove the callback that gets the value after each edit that
    /// changes it (upstream's `input` event).
    pub fn set_on_input(&mut self, callback: Option<InputValueCallback>) {
        self.core.events.input.on_input = callback;
    }

    /// Set or remove the callback that gets the value when a blur or a submit
    /// commits a value that differs from the last committed value (upstream's
    /// `change` event).
    pub fn set_on_change(&mut self, callback: Option<InputValueCallback>) {
        self.core.events.input.on_change = callback;
    }

    /// Set or remove the callback that gets the value on each accepted submit
    /// (upstream's `enter` event).
    pub fn set_on_enter(&mut self, callback: Option<InputValueCallback>) {
        self.core.events.input.on_enter = callback;
    }

    /// The submit of the shared editor trait, as upstream's `submit`. A value
    /// with fewer characters than the minimum is refused: return `false` and
    /// call nothing. Otherwise commit the value, call the enter callback and
    /// return `true`.
    pub(in crate::retained) fn submit_value(&mut self) -> bool {
        if self.core.char_count() < self.core.events.input.min_length {
            return false;
        }
        let value = self.core.text();
        let events = &mut self.core.events.input;
        events.commit(value);
        if let Some(callback) = events.on_enter.as_mut() {
            callback(&events.last_committed);
        }
        true
    }
}

#[cfg(test)]
#[path = "input_events_tests.rs"]
mod tests;

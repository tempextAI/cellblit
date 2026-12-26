//! The one-time initial value of [`TextareaRenderable`].
//!
//! Port of upstream's `initialValue` setter on `TextareaRenderable`
//! (`src/renderables/Textarea.ts` of `anomalyco/opentui`, lines 156,
//! 196-199 and 388-393).

use super::TextareaRenderable;

impl TextareaRenderable {
    /// Set the text once (upstream `initialValue`).
    ///
    /// The first call replaces the text as [`set_text`](Self::set_text)
    /// does, and every later call does nothing. A non-empty
    /// `InputOptions::value` in [`new`](Self::new) counts as the first call;
    /// an empty one does not. `set_text` does not count as a call. An empty
    /// `value` through this method does count.
    pub fn set_initial_value(&mut self, value: &str) {
        if !self.initial_value_set {
            self.set_text(value);
            self.initial_value_set = true;
        }
    }
}

//! Key and paste records for the key listeners of [`CliRenderer`].
//!
//! A caller that parsed a key with
//! [`parse_keypress`](crate::input::parse_keypress), or kept the bytes of a
//! paste, dispatches the record here. The listeners run as they do for
//! [`CliRenderer::dispatch_key`] and [`CliRenderer::dispatch_paste`], and also
//! read the record through [`KeyInputEvent`](crate::retained::KeyInputEvent).

use super::CliRenderer;
use crate::input::{KeyEvent, ParsedKey, PasteRecord};
use crate::retained::key_input::{KeyDispatch, KeyInput, KeyInputRecord};

impl CliRenderer {
    /// Run the key listeners for one key and its parsed record.
    ///
    /// Listeners see `event` through `KeyInputEvent::key` and `parsed`
    /// through `KeyInputEvent::parsed_key`. Order, `prevent_default` and
    /// `stop_propagation` are those of [`dispatch_key`](Self::dispatch_key).
    pub fn dispatch_key_record(&mut self, event: KeyEvent, parsed: ParsedKey) -> KeyDispatch {
        self.key_listeners
            .dispatch_record(KeyInput::Key(event), KeyInputRecord::Key(parsed))
    }

    /// Run the key listeners for one paste record, as
    /// [`dispatch_key_record`](Self::dispatch_key_record) does for a key.
    ///
    /// Listeners see the decoded text through `KeyInputEvent::paste` and the
    /// record through `KeyInputEvent::paste_record`.
    pub fn dispatch_paste_record(&mut self, record: PasteRecord) -> KeyDispatch {
        let input = KeyInput::Paste(record.event.clone());
        self.key_listeners
            .dispatch_record(input, KeyInputRecord::Paste(record))
    }
}

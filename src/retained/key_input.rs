//! Renderer-level key events: upstream's `renderer.keyInput`.
//!
//! The application still reads the terminal and still owns focus (see
//! `retained/input.rs`). What the renderer adds is a place to hand key and
//! paste events to, and listeners that see them in registration order:
//! [`CliRenderer::dispatch_key`](super::CliRenderer::dispatch_key),
//! [`CliRenderer::dispatch_paste`](super::CliRenderer::dispatch_paste), or raw
//! bytes through [`CliRenderer::feed_input`](super::CliRenderer::feed_input).
//!
//! Upstream parity (`@opentui/core` 0.5.14, `src/lib/KeyHandler.ts`): global
//! `keyInput` listeners run first, in registration order, and
//! `stop_propagation` ends the run. `prevent_default` does not stop the
//! remaining listeners; it tells the stage after them to leave the key alone.
//! Upstream that stage is the focused renderable. Here it is the application's
//! own key handling, which reads [`KeyDispatch::default_prevented`] from the
//! dispatch call and skips the key when it is set.

use super::base::ListenerId;
use super::mouse::MouseDispatch;
use crate::input::{Event, KeyEvent, ParsedKey, PasteEvent, PasteRecord};
use crate::terminal::MouseEvent;

/// The input a [`KeyInputEvent`] carries.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyInput {
    /// A key press, repeat or release; [`KeyEvent::event_type`] tells which.
    Key(KeyEvent),
    /// A bracketed paste.
    Paste(PasteEvent),
}

/// The record a record dispatch carries next to its [`KeyInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum KeyInputRecord {
    Key(ParsedKey),
    Paste(PasteRecord),
}

/// One key or paste event as a listener sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInputEvent {
    input: KeyInput,
    record: Option<KeyInputRecord>,
    default_prevented: bool,
    propagation_stopped: bool,
}

impl KeyInputEvent {
    const fn new(input: KeyInput, record: Option<KeyInputRecord>) -> Self {
        Self {
            input,
            record,
            default_prevented: false,
            propagation_stopped: false,
        }
    }

    /// The key or paste.
    #[must_use]
    pub const fn input(&self) -> &KeyInput {
        &self.input
    }

    /// The key, when this is a key event.
    #[must_use]
    pub const fn key(&self) -> Option<&KeyEvent> {
        match &self.input {
            KeyInput::Key(key) => Some(key),
            KeyInput::Paste(_) => None,
        }
    }

    /// The paste, when this is a paste event.
    #[must_use]
    pub const fn paste(&self) -> Option<&PasteEvent> {
        match &self.input {
            KeyInput::Paste(paste) => Some(paste),
            KeyInput::Key(_) => None,
        }
    }

    /// The parsed key, when the event came from
    /// [`CliRenderer::dispatch_key_record`](super::CliRenderer::dispatch_key_record).
    #[must_use]
    pub const fn parsed_key(&self) -> Option<&ParsedKey> {
        match &self.record {
            Some(KeyInputRecord::Key(parsed)) => Some(parsed),
            Some(KeyInputRecord::Paste(_)) | None => None,
        }
    }

    /// The paste record, when the event came from
    /// [`CliRenderer::dispatch_paste_record`](super::CliRenderer::dispatch_paste_record).
    #[must_use]
    pub const fn paste_record(&self) -> Option<&PasteRecord> {
        match &self.record {
            Some(KeyInputRecord::Paste(record)) => Some(record),
            Some(KeyInputRecord::Key(_)) | None => None,
        }
    }

    /// Ask the application's own key handling to leave this event alone.
    ///
    /// The remaining listeners still run; only
    /// [`stop_propagation`](Self::stop_propagation) ends the run.
    pub const fn prevent_default(&mut self) {
        self.default_prevented = true;
    }

    /// Run no further listeners for this event.
    pub const fn stop_propagation(&mut self) {
        self.propagation_stopped = true;
    }

    /// Whether a listener called [`prevent_default`](Self::prevent_default).
    #[must_use]
    pub const fn default_prevented(&self) -> bool {
        self.default_prevented
    }

    /// Whether a listener called [`stop_propagation`](Self::stop_propagation).
    #[must_use]
    pub const fn propagation_stopped(&self) -> bool {
        self.propagation_stopped
    }
}

/// What the listeners decided about one dispatched event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyDispatch {
    /// A listener called [`KeyInputEvent::prevent_default`]: the application's
    /// own handling, such as the focused editor, should skip this event.
    pub default_prevented: bool,
    /// A listener called [`KeyInputEvent::stop_propagation`].
    pub propagation_stopped: bool,
}

/// One event [`CliRenderer::feed_input`](super::CliRenderer::feed_input)
/// parsed, with what dispatching it decided.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputOutcome {
    /// A key or paste, after the key listeners ran. The application's own key
    /// handling skips it when `dispatch.default_prevented` is set.
    KeyInput {
        /// The key or paste.
        input: KeyInput,
        /// What the listeners decided.
        dispatch: KeyDispatch,
    },
    /// A mouse report, after mouse dispatch through the retained tree.
    Mouse {
        /// The report as parsed, before any split-footer translation.
        event: MouseEvent,
        /// What mouse dispatch did.
        dispatch: MouseDispatch,
    },
    /// An event the renderer does not dispatch, such as a resize, a focus
    /// change or a colour-scheme report.
    Other(Event),
}

type KeyListener = Box<dyn FnMut(&mut KeyInputEvent)>;

/// The renderer's key listeners, in registration order.
#[derive(Default)]
pub(super) struct KeyListeners {
    listeners: Vec<(ListenerId, KeyListener)>,
}

impl KeyListeners {
    pub(super) fn add(&mut self, listener: KeyListener) -> ListenerId {
        let id = ListenerId::next();
        self.listeners.push((id, listener));
        id
    }

    pub(super) fn remove(&mut self, id: ListenerId) -> bool {
        let before = self.listeners.len();
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
        self.listeners.len() != before
    }

    pub(super) fn dispatch(&mut self, input: KeyInput) -> KeyDispatch {
        self.run(KeyInputEvent::new(input, None))
    }

    /// Dispatch `input` with the record a listener reads through
    /// [`KeyInputEvent::parsed_key`] or [`KeyInputEvent::paste_record`].
    pub(super) fn dispatch_record(
        &mut self,
        input: KeyInput,
        record: KeyInputRecord,
    ) -> KeyDispatch {
        self.run(KeyInputEvent::new(input, Some(record)))
    }

    fn run(&mut self, mut event: KeyInputEvent) -> KeyDispatch {
        for (_, listener) in &mut self.listeners {
            listener(&mut event);
            if event.propagation_stopped {
                break;
            }
        }
        KeyDispatch {
            default_prevented: event.default_prevented,
            propagation_stopped: event.propagation_stopped,
        }
    }
}

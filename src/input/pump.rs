//! Non-blocking terminal input pump with probe filtering and lone-ESC release.
//!
//! Applications that read stdin directly can use [`InputPump`] instead of
//! re-implementing non-blocking polling, capability probe reply filtering
//! (upstream `anomalyco/opentui` #1034), partial escape-sequence accumulation,
//! and lone-`ESC` timeout disambiguation.

#![forbid(unsafe_code)]

use std::io::{self, Read};
use std::time::{Duration, Instant};

use crate::input::{Event, InputBuffer, InputParser, KeyCode, KeyEvent, StdinLog};
use crate::renderer::{Renderer, ThreadedRenderer};
use crate::retained::CliRenderer;
use crate::terminal::CapabilityQueryState;

/// How long a lone `ESC` waits before it is emitted as [`KeyCode::Esc`].
///
/// Terminals write a complete escape sequence at once, so a real sequence does
/// not pause this long between its first and second byte.
pub const LONE_ESC_DELAY: Duration = Duration::from_millis(30);

/// Input source for distinguishing real stdin input from synthetic events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputSource {
    /// Real input read from stdin or an external byte stream.
    Real,
    /// Synthetic input injected programmatically (for tours, scripts, or tests).
    Synthetic,
}

/// An input [`Event`] tagged with its [`InputSource`].
#[derive(Clone, Debug)]
pub struct TaggedEvent {
    /// The parsed or injected event.
    pub event: Event,
    /// Where the event came from.
    pub source: InputSource,
}

impl TaggedEvent {
    /// Create a tagged real event.
    #[must_use]
    pub const fn real(event: Event) -> Self {
        Self {
            event,
            source: InputSource::Real,
        }
    }

    /// Create a tagged synthetic event.
    #[must_use]
    pub const fn synthetic(event: Event) -> Self {
        Self {
            event,
            source: InputSource::Synthetic,
        }
    }
}

/// Terminal probe filter an [`InputPump`] routes stdin bytes through before
/// parsing keystrokes.
///
/// The renderer does not read stdin; applications do. Capability probe replies
/// (DA1, DA2, XTVERSION, pixel size, kitty keyboard, OSC 10/11) arrive on
/// stdin interleaved with user input, so routing every chunk through a
/// `ProbeFilter` keeps probe replies out of the event stream (upstream #1034).
pub trait ProbeFilter {
    /// Whether a debugging session may record the next raw read. Return
    /// false before handling sensitive input to stop capture for this pump.
    fn allows_stdin_logging(&self) -> bool {
        true
    }

    /// Remove probe replies from a chunk read from stdin and return the
    /// application-visible bytes.
    fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8>;

    /// Release bytes held mid-sequence when a read returned nothing.
    fn take_pending_input(&mut self) -> Vec<u8>;
}

impl ProbeFilter for Renderer {
    fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        Self::filter_input(self, bytes)
    }

    fn take_pending_input(&mut self) -> Vec<u8> {
        Self::take_pending_input(self)
    }
}

impl ProbeFilter for CliRenderer {
    fn allows_stdin_logging(&self) -> bool {
        !self.has_secure_input()
    }

    fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        Self::filter_input(self, bytes)
    }

    fn take_pending_input(&mut self) -> Vec<u8> {
        Self::take_pending_input(self)
    }
}

impl ProbeFilter for ThreadedRenderer {
    fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        Self::filter_input(self, bytes).unwrap_or_default()
    }

    fn take_pending_input(&mut self) -> Vec<u8> {
        Self::take_pending_input(self).unwrap_or_default()
    }
}

impl ProbeFilter for CapabilityQueryState {
    fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.feed(bytes).passthrough
    }

    fn take_pending_input(&mut self) -> Vec<u8> {
        self.take_pending()
    }
}

/// Non-blocking input pump that reads from stdin, filters probe replies,
/// accumulates partial escape sequences, and emits structured [`TaggedEvent`]s.
pub struct InputPump {
    parser: InputParser,
    accumulator: InputBuffer,
    scratch: [u8; 1024],
    synthetic_queue: Vec<Event>,
    stdin_log: Option<StdinLog>,
    lone_esc_since: Option<Instant>,
}

impl InputPump {
    /// Create a pump that honors the opt-in `OTUI_STDIN_LOG` setting.
    #[must_use]
    pub fn new() -> Self {
        Self {
            stdin_log: StdinLog::from_env(),
            ..Self::new_private()
        }
    }

    /// Never open a raw stdin log, even if the environment requests one.
    /// Use this for sessions that may receive secrets, including pastes that
    /// change focus and enter text in the same read.
    #[must_use]
    pub fn new_private() -> Self {
        Self {
            parser: InputParser::new(),
            accumulator: InputBuffer::new(),
            scratch: [0u8; 1024],
            synthetic_queue: Vec::new(),
            stdin_log: None,
            lone_esc_since: None,
        }
    }

    /// Queue a synthetic event to be returned on the next poll or drain.
    pub fn inject_synthetic(&mut self, event: Event) {
        self.synthetic_queue.push(event);
    }

    /// Number of queued synthetic events waiting to be drained.
    #[must_use]
    pub const fn pending_synthetic_len(&self) -> usize {
        self.synthetic_queue.len()
    }

    /// Drain all queued synthetic events without touching stdin.
    pub fn drain_synthetic(&mut self) -> Vec<TaggedEvent> {
        self.synthetic_queue
            .drain(..)
            .map(TaggedEvent::synthetic)
            .collect()
    }

    /// Unparsed trailing bytes currently held in the accumulator.
    #[must_use]
    pub fn pending_bytes(&self) -> &[u8] {
        self.accumulator.pending_bytes()
    }

    /// Return and reset the number of rejected pastes, counting an oversized
    /// paste only once even if its end marker arrives in a later read.
    pub fn take_paste_overflows(&mut self) -> usize {
        self.accumulator.take_paste_overflows()
    }

    fn record_input(log: &mut Option<StdinLog>, bytes: &[u8], filter: &dyn ProbeFilter) {
        if let Some(active) = log {
            if filter.allows_stdin_logging() {
                active.record(bytes);
            } else {
                *log = None;
            }
        }
    }

    /// Filter raw bytes through `filter`, accumulate them, and return every
    /// complete [`TaggedEvent`] parsed.
    pub fn ingest_filtered(
        &mut self,
        bytes: &[u8],
        filter: &mut dyn ProbeFilter,
    ) -> Vec<TaggedEvent> {
        let mut events = Vec::new();
        Self::record_input(&mut self.stdin_log, bytes, filter);
        let application_input = filter.filter_input(bytes);
        self.ingest(&application_input, &mut events);
        events
    }

    /// Ask `filter` for bytes held mid-sequence on an idle read and parse any
    /// resulting events.
    pub fn flush_pending(&mut self, filter: &mut dyn ProbeFilter) -> Vec<TaggedEvent> {
        let mut events = Vec::new();
        let released = filter.take_pending_input();
        if !released.is_empty() {
            self.ingest(&released, &mut events);
        }
        events
    }

    /// Release a lone buffered `ESC` as [`KeyCode::Esc`] once [`LONE_ESC_DELAY`]
    /// has elapsed at `now` with no further input.
    pub fn release_lone_escape_at(&mut self, now: Instant, read_any: bool) -> Vec<TaggedEvent> {
        let mut events = Vec::new();
        self.release_lone_escape_inner(now, read_any, &mut events);
        events
    }

    /// Poll stdin for input events up to `timeout`.
    ///
    /// Every byte read passes through `filter` before parsing so terminal probe
    /// replies never become keystrokes. When a poll reads no bytes, any bytes
    /// held mid-sequence by `filter` are released and a lone buffered `ESC`
    /// older than [`LONE_ESC_DELAY`] is emitted as [`KeyCode::Esc`].
    ///
    /// # Errors
    ///
    /// Returns an error if polling or reading stdin fails (excluding
    /// `WouldBlock` and `Interrupted`).
    pub fn poll(
        &mut self,
        timeout: Duration,
        filter: &mut dyn ProbeFilter,
    ) -> io::Result<Vec<TaggedEvent>> {
        let mut events = self.drain_synthetic();
        let mut read_any = false;

        if crate::terminal::poll_stdin(timeout)? {
            match io::stdin().read(&mut self.scratch) {
                Ok(n) if n > 0 => {
                    Self::record_input(&mut self.stdin_log, &self.scratch[..n], filter);
                    read_any = true;
                    let application_input = filter.filter_input(&self.scratch[..n]);
                    self.ingest(&application_input, &mut events);
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
        }

        if !read_any {
            let released = filter.take_pending_input();
            if !released.is_empty() {
                self.ingest(&released, &mut events);
            }
        }

        self.release_lone_escape_inner(Instant::now(), read_any, &mut events);
        Ok(events)
    }

    /// Accumulate already-filtered bytes and append every complete event into
    /// `events`.
    pub fn ingest(&mut self, bytes: &[u8], events: &mut Vec<TaggedEvent>) {
        // A read boundary must never discard the paste terminator or later
        // keys. Empty reads do not bypass the separate lone-ESC timer.
        for chunk in bytes.chunks(64 * 1024) {
            events.extend(
                self.accumulator
                    .feed(chunk, &mut self.parser)
                    .into_iter()
                    .map(TaggedEvent::real),
            );
        }
    }

    /// Discard partial application input held by both the pump and its probe
    /// filter. Use this instead of `clear()` after filtered input. Terminal
    /// reply bodies that the filter must quarantine stay with the filter.
    pub fn clear_filtered(&mut self, filter: &mut dyn ProbeFilter) {
        drop(filter.take_pending_input());
        self.clear();
    }

    /// Cancel only the pump's pending paste and control sequences. With
    /// filtered input, use [`Self::clear_filtered`] to cancel both buffers.
    pub fn clear(&mut self) {
        self.accumulator.clear_pending();
        self.parser = InputParser::new();
        self.lone_esc_since = None;
    }

    fn release_lone_escape_inner(
        &mut self,
        now: Instant,
        read_any: bool,
        events: &mut Vec<TaggedEvent>,
    ) {
        if !read_any && self.pending_bytes().is_empty() {
            // Idle input ends overlong control discard. Paste discard belongs
            // to the parser and must continue through its terminator.
            self.accumulator.clear_pending();
        }
        if self.pending_bytes() != b"\x1b" {
            self.lone_esc_since = None;
            return;
        }
        let since = *self.lone_esc_since.get_or_insert(now);
        if !read_any && now.saturating_duration_since(since) >= LONE_ESC_DELAY {
            self.accumulator.clear_pending();
            self.lone_esc_since = None;
            events.push(TaggedEvent::real(KeyEvent::key(KeyCode::Esc).into()));
        }
    }
}

impl Default for InputPump {
    fn default() -> Self {
        Self::new()
    }
}

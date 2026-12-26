//! Records of the upstream opentui stdin parser.
//!
//! Ported from `stdin-parser.ts` in `src/lib/` of `anomalyco/opentui`
//! (core): the event union, the response protocol tags, the protocol
//! context and the parser options with their defaults.

use std::fmt;
use std::time::Duration;

use crate::clock::{Clock, SystemClock};
use crate::input::{KeyEvent, ParsedKey, PasteMetadata, RawMouseEvent};

/// Time a split escape sequence waits for its next byte (upstream
/// `DEFAULT_TIMEOUT_MS`).
const DEFAULT_TIMEOUT: Duration = Duration::from_millis(20);

/// Most bytes the parser holds while a unit is incomplete (upstream
/// `DEFAULT_MAX_PENDING_BYTES`).
const DEFAULT_MAX_PENDING_BYTES: usize = 64 * 1024;

/// Protocol of a terminal reply: upstream `StdinResponseProtocol`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StdinResponseProtocol {
    /// A CSI reply that is not a cursor position report.
    Csi,
    /// A cursor position report, `CSI row ; column R`.
    Cpr,
    /// An OSC string reply.
    Osc,
    /// A DCS string reply.
    Dcs,
    /// An APC string reply.
    Apc,
    /// A unit that is neither a key nor a known reply.
    Unknown,
}

impl StdinResponseProtocol {
    /// The upstream tag: `"csi"`, `"cpr"`, `"osc"`, `"dcs"`, `"apc"` or
    /// `"unknown"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Csi => "csi",
            Self::Cpr => "cpr",
            Self::Osc => "osc",
            Self::Dcs => "dcs",
            Self::Apc => "apc",
            Self::Unknown => "unknown",
        }
    }
}

/// Wire encoding of a mouse report: upstream `"sgr"` or `"x10"`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseEncoding {
    /// `CSI < b ; x ; y M` or `m`.
    Sgr,
    /// `CSI M` followed by three bytes.
    X10,
}

impl MouseEncoding {
    /// The upstream tag: `"sgr"` or `"x10"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sgr => "sgr",
            Self::X10 => "x10",
        }
    }
}

/// Terminal protocols the application has turned on: upstream
/// `StdinParserProtocolContext`.
///
/// Each flag decides how the parser treats an incomplete sequence at the
/// timeout. All flags are off by default.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StdinParserProtocolContext {
    /// The kitty keyboard protocol is on.
    pub kitty_keyboard_enabled: bool,
    /// The active Kitty keyboard push was confirmed by a `CSI ? flags u` reply
    /// with disambiguate or report-all enabled, so lone Escape emits without
    /// waiting for the timeout unless [`expect_escape_prefix`](Self::expect_escape_prefix)
    /// is set (GH #66 / upstream PR #1948).
    pub kitty_keyboard_confirmed: bool,
    /// Opt-in escape-prefix mode (`OT_INPUT_EXPECT_ESCAPE_PREFIX`): retain the
    /// Escape timeout and `ESC + key -> Alt+key` grouping even when Kitty is confirmed.
    pub expect_escape_prefix: bool,
    /// The application waits for private capability replies (`CSI ?`).
    pub private_capability_replies_active: bool,
    /// The application waits for a pixel resolution reply.
    pub pixel_resolution_query_active: bool,
    /// The application waits for an explicit-width cursor position report.
    pub explicit_width_cpr_active: bool,
    /// The application waits for the startup cursor position report.
    pub startup_cursor_cpr_active: bool,
}

impl StdinParserProtocolContext {
    /// Set each flag the patch names; keep the others.
    pub fn apply(&mut self, patch: StdinParserContextPatch) {
        if let Some(on) = patch.kitty_keyboard_enabled {
            self.kitty_keyboard_enabled = on;
        }
        if let Some(on) = patch.kitty_keyboard_confirmed {
            self.kitty_keyboard_confirmed = on;
        }
        if let Some(on) = patch.expect_escape_prefix {
            self.expect_escape_prefix = on;
        }
        if let Some(on) = patch.private_capability_replies_active {
            self.private_capability_replies_active = on;
        }
        if let Some(on) = patch.pixel_resolution_query_active {
            self.pixel_resolution_query_active = on;
        }
        if let Some(on) = patch.explicit_width_cpr_active {
            self.explicit_width_cpr_active = on;
        }
        if let Some(on) = patch.startup_cursor_cpr_active {
            self.startup_cursor_cpr_active = on;
        }
    }
}

/// A change to some flags of a [`StdinParserProtocolContext`]; `None`
/// keeps the current value.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StdinParserContextPatch {
    /// New value of `kitty_keyboard_enabled`.
    pub kitty_keyboard_enabled: Option<bool>,
    /// New value of `kitty_keyboard_confirmed`.
    pub kitty_keyboard_confirmed: Option<bool>,
    /// New value of `expect_escape_prefix`.
    pub expect_escape_prefix: Option<bool>,
    /// New value of `private_capability_replies_active`.
    pub private_capability_replies_active: Option<bool>,
    /// New value of `pixel_resolution_query_active`.
    pub pixel_resolution_query_active: Option<bool>,
    /// New value of `explicit_width_cpr_active`.
    pub explicit_width_cpr_active: Option<bool>,
    /// New value of `startup_cursor_cpr_active`.
    pub startup_cursor_cpr_active: Option<bool>,
}

/// Options of the stdin parser: upstream `StdinParserOptions`.
#[non_exhaustive]
pub struct StdinParserOptions {
    /// Time a split escape sequence waits for its next byte; 20 ms by
    /// default. Zero falls back to 20 ms.
    pub timeout: Duration,
    /// Most bytes held while a unit is incomplete; 65,536 by default. Zero
    /// falls back to 65,536.
    pub max_pending_bytes: usize,
    /// Read kitty keyboard protocol sequences as keys; on by default.
    pub use_kitty_keyboard: bool,
    /// Protocols on at the start; all off by default.
    pub protocol_context: StdinParserProtocolContext,
    /// Time source for the timeout; [`SystemClock`] by default.
    pub clock: Box<dyn Clock>,
}

impl Default for StdinParserOptions {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            max_pending_bytes: DEFAULT_MAX_PENDING_BYTES,
            use_kitty_keyboard: true,
            protocol_context: StdinParserProtocolContext::default(),
            clock: Box::new(SystemClock::new()),
        }
    }
}

impl fmt::Debug for StdinParserOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StdinParserOptions")
            .field("timeout", &self.timeout)
            .field("max_pending_bytes", &self.max_pending_bytes)
            .field("use_kitty_keyboard", &self.use_kitty_keyboard)
            .field("protocol_context", &self.protocol_context)
            .finish_non_exhaustive()
    }
}

impl StdinParserOptions {
    /// Returns these options with `timeout` set.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns these options with `max_pending_bytes` set.
    #[must_use]
    pub fn with_max_pending_bytes(mut self, max: usize) -> Self {
        self.max_pending_bytes = max;
        self
    }

    /// Returns these options with `use_kitty_keyboard` set.
    #[must_use]
    pub fn with_use_kitty_keyboard(mut self, on: bool) -> Self {
        self.use_kitty_keyboard = on;
        self
    }

    /// Returns these options with `protocol_context` set.
    #[must_use]
    pub fn with_protocol_context(mut self, context: StdinParserProtocolContext) -> Self {
        self.protocol_context = context;
        self
    }

    /// Returns these options with `clock` set.
    #[must_use]
    pub fn with_clock(mut self, clock: Box<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The timeout the parser uses: `timeout`, or 20 ms when it is zero.
    pub(super) fn effective_timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// The pending bound the parser uses: `max_pending_bytes`, or 65,536
    /// when it is zero.
    pub(super) fn effective_max_pending_bytes(&self) -> usize {
        if self.max_pending_bytes == 0 {
            DEFAULT_MAX_PENDING_BYTES
        } else {
            self.max_pending_bytes
        }
    }
}

/// One unit of terminal input: upstream `StdinEvent`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum StdinEvent {
    /// A key.
    #[non_exhaustive]
    Key {
        /// The bytes of the unit.
        raw: Vec<u8>,
        /// The upstream key record.
        parsed: ParsedKey,
        /// What [`InputParser`](crate::input::InputParser) reads from the
        /// same bytes; `None` when it reads no key.
        event: Option<KeyEvent>,
    },
    /// A mouse report.
    #[non_exhaustive]
    Mouse {
        /// The bytes of the report.
        raw: Vec<u8>,
        /// Wire encoding of the report.
        encoding: MouseEncoding,
        /// The decoded report.
        event: RawMouseEvent,
    },
    /// A bracketed paste.
    #[non_exhaustive]
    Paste {
        /// The pasted bytes, without the start and end markers.
        bytes: Vec<u8>,
        /// The paste's MIME type or kind, when known.
        metadata: Option<PasteMetadata>,
    },
    /// A bracketed paste passed the 10 MiB cap and was dropped.
    PasteOverflow,
    /// A terminal reply.
    #[non_exhaustive]
    Response {
        /// Protocol of the reply.
        protocol: StdinResponseProtocol,
        /// The bytes of the reply.
        sequence: Vec<u8>,
    },
}

//! Types and options for the opt-in host clipboard service.

use crate::terminal::{ClipboardTarget, Osc52Support};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Default cooperative deadline for host clipboard operations (1 second,
/// matching upstream OpenTUI `#2038`).
pub const DEFAULT_CLIPBOARD_TIMEOUT: Duration = Duration::from_millis(1_000);

/// Default maximum read payload size (16 MiB).
pub const DEFAULT_MAX_READ_BYTES: usize = 16 * 1024 * 1024;

/// Default maximum write payload size (16 MiB).
pub const DEFAULT_MAX_WRITE_BYTES: usize = 16 * 1024 * 1024;

/// Clipboard selection target supported by host and terminal operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClipboardSelection {
    /// Standard system clipboard (`c` in OSC 52).
    #[default]
    Clipboard,
    /// Primary selection (`p` in OSC 52, supported on Wayland/X11).
    Primary,
}

impl ClipboardSelection {
    /// Convert to the corresponding OSC 52 [`ClipboardTarget`].
    #[must_use]
    pub const fn as_target(self) -> ClipboardTarget {
        match self {
            Self::Clipboard => ClipboardTarget::Clipboard,
            Self::Primary => ClipboardTarget::Primary,
        }
    }
}

/// Content returned by a successful host clipboard read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardRepresentation {
    /// Canonical lowercase MIME type (for example `"text/plain"`).
    pub mime_type: String,
    /// Caller-owned payload bytes.
    pub bytes: Vec<u8>,
}

impl ClipboardRepresentation {
    /// View the payload as UTF-8 text.
    pub fn as_utf8(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.bytes)
    }
}

/// Cooperative cancellation token shared across a clipboard operation.
#[derive(Clone, Debug, Default)]
pub struct ClipboardCancelToken {
    cancelled: Arc<AtomicBool>,
}

impl ClipboardCancelToken {
    /// Create a fresh, uncancelled token.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Signal cancellation to any operation observing this token.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Return whether cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Options for reading from the host clipboard.
#[derive(Clone, Debug)]
pub struct ClipboardReadOptions {
    /// Accepted MIME types in preference order. Must be non-empty.
    pub preferred_types: Vec<String>,
    /// Selection to read (`Clipboard` by default).
    pub selection: ClipboardSelection,
    /// Optional per-call byte limit overriding [`HostClipboardOptions::max_read_bytes`].
    pub max_bytes: Option<usize>,
    /// Optional per-call deadline overriding [`HostClipboardOptions::timeout`].
    pub timeout: Option<Duration>,
    /// Optional cooperative cancellation token.
    pub cancel: Option<ClipboardCancelToken>,
}

impl Default for ClipboardReadOptions {
    fn default() -> Self {
        Self::text()
    }
}

impl ClipboardReadOptions {
    /// Read plain UTF-8 text from the standard clipboard.
    #[must_use]
    pub fn text() -> Self {
        Self {
            preferred_types: vec!["text/plain".to_owned()],
            selection: ClipboardSelection::Clipboard,
            max_bytes: None,
            timeout: None,
            cancel: None,
        }
    }

    /// Select which clipboard selection to read.
    #[must_use]
    pub const fn with_selection(mut self, selection: ClipboardSelection) -> Self {
        self.selection = selection;
        self
    }

    /// Override the maximum accepted byte count.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }

    /// Override the cooperative deadline.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Attach a cooperative cancellation token.
    #[must_use]
    pub fn with_cancel(mut self, cancel: ClipboardCancelToken) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

/// Outcome of a host clipboard read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardReadResult {
    /// Read succeeded with a representation matching `preferred_types`.
    Read(ClipboardRepresentation),
    /// The selection is currently empty.
    Empty,
    /// No usable host clipboard backend is available for this platform or selection.
    Unsupported,
    /// The operation was cancelled via [`ClipboardCancelToken`].
    Cancelled,
    /// The platform operation did not complete before the configured deadline.
    TimedOut,
    /// The clipboard payload exceeded `max_bytes`.
    LimitExceeded,
    /// The request was invalid or the platform backend failed unexpectedly.
    Failed(String),
}

/// Per-operation options for host clipboard writes and clears.
#[derive(Clone, Debug, Default)]
pub struct HostClipboardOperationOptions {
    /// Selection to mutate (`Clipboard` by default).
    pub selection: ClipboardSelection,
    /// Optional per-call deadline overriding [`HostClipboardOptions::timeout`].
    pub timeout: Option<Duration>,
    /// Optional cooperative cancellation token.
    pub cancel: Option<ClipboardCancelToken>,
}

impl HostClipboardOperationOptions {
    /// Select which clipboard selection to mutate.
    #[must_use]
    pub const fn with_selection(mut self, selection: ClipboardSelection) -> Self {
        self.selection = selection;
        self
    }

    /// Override the cooperative deadline.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Attach a cooperative cancellation token.
    #[must_use]
    pub fn with_cancel(mut self, cancel: ClipboardCancelToken) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

/// Configuration for [`crate::clipboard::HostClipboardService`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostClipboardOptions {
    /// Default cooperative deadline for host clipboard operations.
    pub timeout: Duration,
    /// Maximum accepted read size in bytes.
    pub max_read_bytes: usize,
    /// Maximum accepted write size in bytes.
    pub max_write_bytes: usize,
}

impl Default for HostClipboardOptions {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_CLIPBOARD_TIMEOUT,
            max_read_bytes: DEFAULT_MAX_READ_BYTES,
            max_write_bytes: DEFAULT_MAX_WRITE_BYTES,
        }
    }
}

/// Outcome of a host clipboard write.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostClipboardWriteResult {
    /// Text was written to the host clipboard.
    Written,
    /// No usable host clipboard backend is available for this platform or selection.
    Unsupported,
    /// The operation was cancelled via [`ClipboardCancelToken`].
    Cancelled,
    /// The platform write did not complete before the configured deadline.
    TimedOut,
    /// The caller supplied empty text, a NUL byte, or text exceeding `max_write_bytes`.
    InvalidInput(String),
    /// The platform backend failed unexpectedly.
    Failed(String),
}

/// Outcome of a host clipboard clear.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostClipboardClearResult {
    /// The platform clear operation completed.
    Cleared,
    /// No usable host clipboard backend is available for this platform or selection.
    Unsupported,
    /// The operation was cancelled via [`ClipboardCancelToken`].
    Cancelled,
    /// The platform clear did not complete before the configured deadline.
    TimedOut,
    /// The platform backend failed unexpectedly.
    Failed(String),
}

/// Destination policy for composed clipboard writes and clears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ClipboardWriteDestination {
    /// Emit OSC 52 to the terminal only.
    TerminalOnly,
    /// Mutate the process host clipboard only.
    HostOnly,
    /// Prefer host locally (falling back to OSC 52 on `Unsupported`/`Failed`),
    /// and prefer OSC 52 in remote sessions.
    #[default]
    BestAvailable,
    /// Wait for the host mutation to settle first, then emit OSC 52 so the
    /// terminal copy is never overwritten by a slower host write (`#2028`).
    AllAvailable,
}

/// Options for composed clipboard writes and clears.
#[derive(Clone, Debug, Default)]
pub struct ClipboardWriteOptions {
    /// Destination policy (`BestAvailable` by default).
    pub destination: ClipboardWriteDestination,
    /// Selection target (`Clipboard` by default).
    pub selection: ClipboardSelection,
    /// Allow host clipboard mutation even when running inside a remote session.
    pub allow_remote_host: bool,
    /// Optional per-call deadline overriding [`HostClipboardOptions::timeout`].
    pub timeout: Option<Duration>,
    /// Optional cooperative cancellation token.
    pub cancel: Option<ClipboardCancelToken>,
}

impl ClipboardWriteOptions {
    /// Construct options for a given destination policy.
    #[must_use]
    pub fn new(destination: ClipboardWriteDestination) -> Self {
        Self {
            destination,
            ..Self::default()
        }
    }

    /// Select which clipboard selection to target.
    #[must_use]
    pub const fn with_selection(mut self, selection: ClipboardSelection) -> Self {
        self.selection = selection;
        self
    }

    /// Permit host operations even inside a remote session.
    #[must_use]
    pub const fn with_allow_remote_host(mut self, allow: bool) -> Self {
        self.allow_remote_host = allow;
        self
    }

    /// Override the cooperative deadline.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Attach a cooperative cancellation token.
    #[must_use]
    pub fn with_cancel(mut self, cancel: ClipboardCancelToken) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

/// Dispatch status of a terminal OSC 52 operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalClipboardStatus {
    /// The OSC 52 sequence was written locally without I/O error.
    Attempted,
    /// Writing the OSC 52 sequence failed locally.
    LocalFailure,
    /// No terminal write was attempted.
    NotAttempted,
}

/// Result of the terminal (OSC 52) side of a composed clipboard operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalClipboardOperationResult {
    /// Local dispatch outcome.
    pub status: TerminalClipboardStatus,
    /// Known OSC 52 support state at the time of the operation.
    pub capability: Osc52Support,
}

impl TerminalClipboardOperationResult {
    /// Convenience constant for skipped terminal operations.
    #[must_use]
    pub const fn not_attempted(capability: Osc52Support) -> Self {
        Self {
            status: TerminalClipboardStatus::NotAttempted,
            capability,
        }
    }
}

/// Host outcome inside a composed [`ClipboardWriteResult`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardHostWriteOutcome {
    /// Host clipboard was not attempted under the active destination/remote policy.
    NotAttempted,
    /// Host clipboard write ran and settled with this result.
    Result(HostClipboardWriteResult),
}

/// Host outcome inside a composed [`ClipboardClearResult`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardHostClearOutcome {
    /// Host clipboard was not attempted under the active destination/remote policy.
    NotAttempted,
    /// Host clipboard clear ran and settled with this result.
    Result(HostClipboardClearResult),
}

/// Result of [`crate::clipboard::ClipboardService::write_text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardWriteResult {
    /// Host side outcome.
    pub host: ClipboardHostWriteOutcome,
    /// Terminal OSC 52 side outcome.
    pub terminal: TerminalClipboardOperationResult,
}

/// Result of [`crate::clipboard::ClipboardService::clear`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardClearResult {
    /// Host side outcome.
    pub host: ClipboardHostClearOutcome,
    /// Terminal OSC 52 side outcome.
    pub terminal: TerminalClipboardOperationResult,
}

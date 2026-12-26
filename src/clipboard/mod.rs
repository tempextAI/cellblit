//! Opt-in native host clipboard service with bounded deadlines and OSC 52
//! composition (enabled via the `host-clipboard` Cargo feature).

mod backend;
mod process;
mod service;
mod types;

pub use backend::{
    ClipboardCommandSpec, CommandHostClipboardBackend, SystemHostClipboardBackend,
    resolve_linux_backend_order, resolve_linux_write_backend_order,
};
pub use service::{
    ClipboardService, HostClipboardBackend, HostClipboardService, TerminalClipboardAdapter,
    detect_remote_session,
};
pub use types::{
    ClipboardCancelToken, ClipboardClearResult, ClipboardHostClearOutcome,
    ClipboardHostWriteOutcome, ClipboardReadOptions, ClipboardReadResult, ClipboardRepresentation,
    ClipboardSelection, ClipboardWriteDestination, ClipboardWriteOptions, ClipboardWriteResult,
    DEFAULT_CLIPBOARD_TIMEOUT, DEFAULT_MAX_READ_BYTES, DEFAULT_MAX_WRITE_BYTES,
    HostClipboardClearResult, HostClipboardOperationOptions, HostClipboardOptions,
    HostClipboardWriteResult, TerminalClipboardOperationResult, TerminalClipboardStatus,
};

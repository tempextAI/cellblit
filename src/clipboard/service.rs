//! Host and composed clipboard services with `#2028`/`#2035` write ordering.

use super::backend::SystemHostClipboardBackend;
use super::types::{
    ClipboardCancelToken, ClipboardClearResult, ClipboardHostClearOutcome,
    ClipboardHostWriteOutcome, ClipboardReadOptions, ClipboardReadResult, ClipboardSelection,
    ClipboardWriteDestination, ClipboardWriteOptions, ClipboardWriteResult,
    HostClipboardClearResult, HostClipboardOperationOptions, HostClipboardOptions,
    HostClipboardWriteResult, TerminalClipboardOperationResult, TerminalClipboardStatus,
};
use crate::renderer::Renderer;
use crate::retained::CliRenderer;
use crate::terminal::{Osc52Support, Terminal};
use std::io::Write;
use std::time::Duration;

/// Detect whether the current process appears to be running in a remote session
/// (such as SSH).
#[must_use]
pub fn detect_remote_session() -> bool {
    ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"]
        .into_iter()
        .any(|key| std::env::var(key).is_ok_and(|value| !value.is_empty()))
}

fn validate_write_text(text: &str, max_write_bytes: usize) -> Result<(), String> {
    if text.is_empty() {
        return Err("clipboard text must not be empty; use clear() instead".to_owned());
    }
    if text.as_bytes().contains(&0) {
        return Err("clipboard text must not contain NUL bytes".to_owned());
    }
    if text.len() > max_write_bytes {
        return Err(format!(
            "clipboard text length {} exceeds max_write_bytes {}",
            text.len(),
            max_write_bytes
        ));
    }
    Ok(())
}

/// Platform or custom backend implementing bounded host clipboard I/O.
pub trait HostClipboardBackend: Send + Sync {
    /// Read the first matching representation from `selection` within `timeout`.
    fn read(
        &self,
        selection: ClipboardSelection,
        preferred_types: &[String],
        max_bytes: usize,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> ClipboardReadResult;

    /// Write validated non-empty UTF-8 text (without NUL bytes) within `timeout`.
    fn write_text(
        &self,
        text: &str,
        selection: ClipboardSelection,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardWriteResult;

    /// Clear `selection` within `timeout`.
    fn clear(
        &self,
        selection: ClipboardSelection,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardClearResult;

    /// Human-readable backend identifier for diagnostics.
    fn backend_name(&self) -> &'static str;
}

/// Host clipboard service enforcing validation, limits, cancellation, and deadlines.
pub struct HostClipboardService {
    backend: Box<dyn HostClipboardBackend>,
    options: HostClipboardOptions,
}

impl HostClipboardService {
    /// Create a host clipboard service backed by [`SystemHostClipboardBackend`].
    #[must_use]
    pub fn new(options: HostClipboardOptions) -> Self {
        Self::with_backend(Box::new(SystemHostClipboardBackend::new()), options)
    }

    /// Create a host clipboard service with an explicit backend (useful for
    /// custom adapters and deterministic testing).
    #[must_use]
    pub fn with_backend(
        backend: Box<dyn HostClipboardBackend>,
        options: HostClipboardOptions,
    ) -> Self {
        Self { backend, options }
    }

    /// Maximum accepted write size in bytes.
    #[must_use]
    pub const fn max_write_bytes(&self) -> usize {
        self.options.max_write_bytes
    }

    /// Maximum accepted read size in bytes.
    #[must_use]
    pub const fn max_read_bytes(&self) -> usize {
        self.options.max_read_bytes
    }

    /// Default operation deadline.
    #[must_use]
    pub const fn timeout(&self) -> Duration {
        self.options.timeout
    }

    /// Backend name reported by the underlying implementation.
    #[must_use]
    pub fn backend_name(&self) -> &'static str {
        self.backend.backend_name()
    }

    /// Read from the process host clipboard.
    #[must_use]
    pub fn read(&self, options: &ClipboardReadOptions) -> ClipboardReadResult {
        if options.preferred_types.is_empty() {
            return ClipboardReadResult::Failed(
                "preferred_types must contain at least one MIME type".to_owned(),
            );
        }
        if options
            .cancel
            .as_ref()
            .is_some_and(ClipboardCancelToken::is_cancelled)
        {
            return ClipboardReadResult::Cancelled;
        }
        let max_bytes = options.max_bytes.unwrap_or(self.options.max_read_bytes);
        let timeout = options.timeout.unwrap_or(self.options.timeout);
        self.backend.read(
            options.selection,
            &options.preferred_types,
            max_bytes,
            timeout,
            options.cancel.as_ref(),
        )
    }

    /// Write text to the process host clipboard.
    #[must_use]
    pub fn write_text(
        &self,
        text: &str,
        options: &HostClipboardOperationOptions,
    ) -> HostClipboardWriteResult {
        if let Err(reason) = validate_write_text(text, self.options.max_write_bytes) {
            return HostClipboardWriteResult::InvalidInput(reason);
        }
        if options
            .cancel
            .as_ref()
            .is_some_and(ClipboardCancelToken::is_cancelled)
        {
            return HostClipboardWriteResult::Cancelled;
        }
        let timeout = options.timeout.unwrap_or(self.options.timeout);
        self.backend
            .write_text(text, options.selection, timeout, options.cancel.as_ref())
    }

    /// Clear the process host clipboard.
    #[must_use]
    pub fn clear(&self, options: &HostClipboardOperationOptions) -> HostClipboardClearResult {
        if options
            .cancel
            .as_ref()
            .is_some_and(ClipboardCancelToken::is_cancelled)
        {
            return HostClipboardClearResult::Cancelled;
        }
        let timeout = options.timeout.unwrap_or(self.options.timeout);
        self.backend
            .clear(options.selection, timeout, options.cancel.as_ref())
    }
}

/// Terminal-side (OSC 52) adapter paired with [`HostClipboardService`].
pub trait TerminalClipboardAdapter {
    /// Whether the terminal session is remote (for example SSH).
    fn is_remote(&self) -> bool;

    /// Known OSC 52 support state.
    fn osc52_support(&self) -> Osc52Support;

    /// Emit an OSC 52 write for `selection`.
    fn write_text(
        &mut self,
        text: &str,
        selection: ClipboardSelection,
    ) -> TerminalClipboardOperationResult;

    /// Emit an OSC 52 clear for `selection`.
    fn clear(&mut self, selection: ClipboardSelection) -> TerminalClipboardOperationResult;
}

impl<W: Write> TerminalClipboardAdapter for &mut Terminal<W> {
    fn is_remote(&self) -> bool {
        detect_remote_session()
    }

    fn osc52_support(&self) -> Osc52Support {
        Terminal::osc52_support(self)
    }

    fn write_text(
        &mut self,
        text: &str,
        selection: ClipboardSelection,
    ) -> TerminalClipboardOperationResult {
        let capability = Terminal::osc52_support(self);
        if capability == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(capability);
        }
        let status = match Terminal::write_clipboard(self, selection.as_target(), text) {
            Ok(()) => TerminalClipboardStatus::Attempted,
            Err(_) => TerminalClipboardStatus::LocalFailure,
        };
        TerminalClipboardOperationResult { status, capability }
    }

    fn clear(&mut self, selection: ClipboardSelection) -> TerminalClipboardOperationResult {
        let capability = Terminal::osc52_support(self);
        if capability == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(capability);
        }
        let status = match Terminal::clear_clipboard(self, selection.as_target()) {
            Ok(()) => TerminalClipboardStatus::Attempted,
            Err(_) => TerminalClipboardStatus::LocalFailure,
        };
        TerminalClipboardOperationResult { status, capability }
    }
}

impl TerminalClipboardAdapter for &mut Renderer {
    fn is_remote(&self) -> bool {
        detect_remote_session()
    }

    fn osc52_support(&self) -> Osc52Support {
        Renderer::osc52_support(self)
    }

    fn write_text(
        &mut self,
        text: &str,
        selection: ClipboardSelection,
    ) -> TerminalClipboardOperationResult {
        let capability = Renderer::osc52_support(self);
        if capability == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(capability);
        }
        let status = match Renderer::write_clipboard(self, selection.as_target(), text) {
            Ok(()) => TerminalClipboardStatus::Attempted,
            Err(_) => TerminalClipboardStatus::LocalFailure,
        };
        TerminalClipboardOperationResult { status, capability }
    }

    fn clear(&mut self, selection: ClipboardSelection) -> TerminalClipboardOperationResult {
        let capability = Renderer::osc52_support(self);
        if capability == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(capability);
        }
        let status = match Renderer::clear_clipboard(self, selection.as_target()) {
            Ok(()) => TerminalClipboardStatus::Attempted,
            Err(_) => TerminalClipboardStatus::LocalFailure,
        };
        TerminalClipboardOperationResult { status, capability }
    }
}

impl TerminalClipboardAdapter for &mut CliRenderer {
    fn is_remote(&self) -> bool {
        detect_remote_session()
    }

    fn osc52_support(&self) -> Osc52Support {
        CliRenderer::osc52_support(self)
    }

    fn write_text(
        &mut self,
        text: &str,
        selection: ClipboardSelection,
    ) -> TerminalClipboardOperationResult {
        let capability = CliRenderer::osc52_support(self);
        if capability == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(capability);
        }
        let status = match CliRenderer::write_clipboard(self, selection.as_target(), text) {
            Ok(()) => TerminalClipboardStatus::Attempted,
            Err(_) => TerminalClipboardStatus::LocalFailure,
        };
        TerminalClipboardOperationResult { status, capability }
    }

    fn clear(&mut self, selection: ClipboardSelection) -> TerminalClipboardOperationResult {
        let capability = CliRenderer::osc52_support(self);
        if capability == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(capability);
        }
        let status = match CliRenderer::clear_clipboard(self, selection.as_target()) {
            Ok(()) => TerminalClipboardStatus::Attempted,
            Err(_) => TerminalClipboardStatus::LocalFailure,
        };
        TerminalClipboardOperationResult { status, capability }
    }
}

/// Composed clipboard service coordinating host and terminal (OSC 52) operations.
///
/// Under [`ClipboardWriteDestination::AllAvailable`], host mutations always
/// settle before OSC 52 is written so a slower host write cannot overwrite the
/// terminal's copy on last-writer-wins compositors (`#2028`, `#2035`), and a
/// failed or timed-out host mutation still emits OSC 52.
pub struct ClipboardService<T: TerminalClipboardAdapter> {
    host: HostClipboardService,
    terminal: T,
}

impl<T: TerminalClipboardAdapter> ClipboardService<T> {
    /// Create a composed clipboard service from a host service and terminal adapter.
    #[must_use]
    pub const fn new(host: HostClipboardService, terminal: T) -> Self {
        Self { host, terminal }
    }

    /// Access the underlying host service.
    #[must_use]
    pub const fn host(&self) -> &HostClipboardService {
        &self.host
    }

    /// Access the underlying terminal adapter.
    #[must_use]
    pub const fn terminal(&self) -> &T {
        &self.terminal
    }

    /// Mutably access the underlying terminal adapter.
    #[must_use]
    pub const fn terminal_mut(&mut self) -> &mut T {
        &mut self.terminal
    }

    /// Read from the process host clipboard.
    #[must_use]
    pub fn read(&self, options: &ClipboardReadOptions) -> ClipboardReadResult {
        self.host.read(options)
    }

    /// Write text according to [`ClipboardWriteOptions::destination`].
    #[must_use]
    pub fn write_text(
        &mut self,
        text: &str,
        options: &ClipboardWriteOptions,
    ) -> ClipboardWriteResult {
        let capability = self.terminal.osc52_support();
        let not_attempted_terminal = TerminalClipboardOperationResult::not_attempted(capability);

        if let Err(reason) = validate_write_text(text, self.host.max_write_bytes()) {
            return ClipboardWriteResult {
                host: ClipboardHostWriteOutcome::Result(HostClipboardWriteResult::InvalidInput(
                    reason,
                )),
                terminal: not_attempted_terminal,
            };
        }
        if options
            .cancel
            .as_ref()
            .is_some_and(ClipboardCancelToken::is_cancelled)
        {
            return ClipboardWriteResult {
                host: ClipboardHostWriteOutcome::NotAttempted,
                terminal: not_attempted_terminal,
            };
        }

        let can_use_host = !self.terminal.is_remote() || options.allow_remote_host;
        let host_options = HostClipboardOperationOptions {
            selection: options.selection,
            timeout: options.timeout,
            cancel: options.cancel.clone(),
        };

        match options.destination {
            ClipboardWriteDestination::TerminalOnly => ClipboardWriteResult {
                host: ClipboardHostWriteOutcome::NotAttempted,
                terminal: self.terminal.write_text(text, options.selection),
            },
            ClipboardWriteDestination::HostOnly => {
                if !can_use_host {
                    return ClipboardWriteResult {
                        host: ClipboardHostWriteOutcome::NotAttempted,
                        terminal: not_attempted_terminal,
                    };
                }
                ClipboardWriteResult {
                    host: ClipboardHostWriteOutcome::Result(
                        self.host.write_text(text, &host_options),
                    ),
                    terminal: not_attempted_terminal,
                }
            }
            ClipboardWriteDestination::BestAvailable => {
                if self.terminal.is_remote() {
                    return ClipboardWriteResult {
                        host: ClipboardHostWriteOutcome::NotAttempted,
                        terminal: self.terminal.write_text(text, options.selection),
                    };
                }
                let host_result = self.host.write_text(text, &host_options);
                let terminal_result = match &host_result {
                    HostClipboardWriteResult::Unsupported | HostClipboardWriteResult::Failed(_)
                        if !options
                            .cancel
                            .as_ref()
                            .is_some_and(ClipboardCancelToken::is_cancelled) =>
                    {
                        self.terminal.write_text(text, options.selection)
                    }
                    _ => not_attempted_terminal,
                };
                ClipboardWriteResult {
                    host: ClipboardHostWriteOutcome::Result(host_result),
                    terminal: terminal_result,
                }
            }
            ClipboardWriteDestination::AllAvailable => {
                if !can_use_host {
                    return ClipboardWriteResult {
                        host: ClipboardHostWriteOutcome::NotAttempted,
                        terminal: self.terminal.write_text(text, options.selection),
                    };
                }
                // Wait for host write to settle before emitting OSC 52 (#2028 / #2035).
                let host_result = self.host.write_text(text, &host_options);
                let terminal_result = self.terminal.write_text(text, options.selection);
                ClipboardWriteResult {
                    host: ClipboardHostWriteOutcome::Result(host_result),
                    terminal: terminal_result,
                }
            }
        }
    }

    /// Clear clipboard according to [`ClipboardWriteOptions::destination`].
    #[must_use]
    pub fn clear(&mut self, options: &ClipboardWriteOptions) -> ClipboardClearResult {
        let capability = self.terminal.osc52_support();
        let not_attempted_terminal = TerminalClipboardOperationResult::not_attempted(capability);

        if options
            .cancel
            .as_ref()
            .is_some_and(ClipboardCancelToken::is_cancelled)
        {
            return ClipboardClearResult {
                host: ClipboardHostClearOutcome::NotAttempted,
                terminal: not_attempted_terminal,
            };
        }

        let can_use_host = !self.terminal.is_remote() || options.allow_remote_host;
        let host_options = HostClipboardOperationOptions {
            selection: options.selection,
            timeout: options.timeout,
            cancel: options.cancel.clone(),
        };

        match options.destination {
            ClipboardWriteDestination::TerminalOnly => ClipboardClearResult {
                host: ClipboardHostClearOutcome::NotAttempted,
                terminal: self.terminal.clear(options.selection),
            },
            ClipboardWriteDestination::HostOnly => {
                if !can_use_host {
                    return ClipboardClearResult {
                        host: ClipboardHostClearOutcome::NotAttempted,
                        terminal: not_attempted_terminal,
                    };
                }
                ClipboardClearResult {
                    host: ClipboardHostClearOutcome::Result(self.host.clear(&host_options)),
                    terminal: not_attempted_terminal,
                }
            }
            ClipboardWriteDestination::BestAvailable => {
                if self.terminal.is_remote() {
                    return ClipboardClearResult {
                        host: ClipboardHostClearOutcome::NotAttempted,
                        terminal: self.terminal.clear(options.selection),
                    };
                }
                let host_result = self.host.clear(&host_options);
                let terminal_result = match &host_result {
                    HostClipboardClearResult::Unsupported | HostClipboardClearResult::Failed(_)
                        if !options
                            .cancel
                            .as_ref()
                            .is_some_and(ClipboardCancelToken::is_cancelled) =>
                    {
                        self.terminal.clear(options.selection)
                    }
                    _ => not_attempted_terminal,
                };
                ClipboardClearResult {
                    host: ClipboardHostClearOutcome::Result(host_result),
                    terminal: terminal_result,
                }
            }
            ClipboardWriteDestination::AllAvailable => {
                if !can_use_host {
                    return ClipboardClearResult {
                        host: ClipboardHostClearOutcome::NotAttempted,
                        terminal: self.terminal.clear(options.selection),
                    };
                }
                let host_result = self.host.clear(&host_options);
                let terminal_result = self.terminal.clear(options.selection);
                ClipboardClearResult {
                    host: ClipboardHostClearOutcome::Result(host_result),
                    terminal: terminal_result,
                }
            }
        }
    }
}

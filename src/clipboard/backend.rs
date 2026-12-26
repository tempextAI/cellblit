//! Platform and command-backed host clipboard backends.

use super::process::{ProcessOutcome, run_command};
use super::service::HostClipboardBackend;
use super::types::{
    ClipboardCancelToken, ClipboardReadResult, ClipboardRepresentation, ClipboardSelection,
    HostClipboardClearResult, HostClipboardWriteResult,
};
use std::time::Duration;
#[cfg(any(test, all(unix, not(target_os = "macos")), target_os = "windows"))]
use std::time::Instant;

#[cfg(all(unix, not(target_os = "macos")))]
use std::collections::HashSet;
#[cfg(all(unix, not(target_os = "macos")))]
use std::sync::{Mutex, OnceLock};

/// Explicit external command specification for a host clipboard operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardCommandSpec {
    /// Executable program name or path.
    pub program: String,
    /// Arguments passed to the executable.
    pub args: Vec<String>,
    /// Additional environment key-value pairs.
    pub env: Vec<(String, String)>,
}

impl ClipboardCommandSpec {
    /// Create a command specification with no extra environment variables.
    #[must_use]
    pub fn new(
        program: impl Into<String>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            env: Vec::new(),
        }
    }

    /// Append an environment variable to the command.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

fn accepts_plain_text(preferred_types: &[String]) -> Option<String> {
    preferred_types.iter().find_map(|mime| {
        let normalized = mime.trim().to_ascii_lowercase();
        if normalized == "text/plain"
            || normalized.starts_with("text/plain;")
            || normalized == "text/*"
            || normalized == "*/*"
        {
            Some("text/plain".to_owned())
        } else {
            None
        }
    })
}

fn stderr_indicates_empty_selection(stderr: &[u8]) -> bool {
    let lower = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    lower.contains("nothing is copied")
        || lower.contains("no selection")
        || lower.contains("target string not available")
        || lower.contains("cannot convert selection")
        || lower.contains("is empty")
}

fn execute_read_spec(
    spec: &ClipboardCommandSpec,
    preferred_types: &[String],
    max_bytes: usize,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
) -> ClipboardReadResult {
    let Some(mime_type) = accepts_plain_text(preferred_types) else {
        return ClipboardReadResult::Unsupported;
    };

    match run_command(spec, None, true, max_bytes, timeout, cancel) {
        ProcessOutcome::Exited {
            status,
            stdout,
            stderr,
        } => {
            if status.success() {
                if stdout.is_empty() {
                    ClipboardReadResult::Empty
                } else {
                    ClipboardReadResult::Read(ClipboardRepresentation {
                        mime_type,
                        bytes: stdout,
                    })
                }
            } else if stdout.is_empty() && stderr_indicates_empty_selection(&stderr) {
                ClipboardReadResult::Empty
            } else {
                let detail = String::from_utf8_lossy(&stderr).trim().to_owned();
                let msg = if detail.is_empty() {
                    format!("{} exited with {status}", spec.program)
                } else {
                    format!("{} exited with {status}: {detail}", spec.program)
                };
                ClipboardReadResult::Failed(msg)
            }
        }
        ProcessOutcome::NotFound => ClipboardReadResult::Unsupported,
        ProcessOutcome::TimedOut => ClipboardReadResult::TimedOut,
        ProcessOutcome::Cancelled => ClipboardReadResult::Cancelled,
        ProcessOutcome::LimitExceeded => ClipboardReadResult::LimitExceeded,
        ProcessOutcome::IoError(err) => ClipboardReadResult::Failed(err.to_string()),
    }
}

fn execute_write_spec(
    spec: &ClipboardCommandSpec,
    text: &str,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
) -> HostClipboardWriteResult {
    match run_command(spec, Some(text.as_bytes()), false, 0, timeout, cancel) {
        ProcessOutcome::Exited { status, .. } => {
            if status.success() {
                HostClipboardWriteResult::Written
            } else {
                HostClipboardWriteResult::Failed(format!("{} exited with {status}", spec.program))
            }
        }
        ProcessOutcome::NotFound => HostClipboardWriteResult::Unsupported,
        ProcessOutcome::TimedOut => HostClipboardWriteResult::TimedOut,
        ProcessOutcome::Cancelled => HostClipboardWriteResult::Cancelled,
        ProcessOutcome::LimitExceeded => {
            HostClipboardWriteResult::Failed("unexpected output limit on write".to_owned())
        }
        ProcessOutcome::IoError(err) => HostClipboardWriteResult::Failed(err.to_string()),
    }
}

fn execute_clear_spec(
    spec: &ClipboardCommandSpec,
    stdin_empty: bool,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
) -> HostClipboardClearResult {
    let stdin = if stdin_empty {
        Some(b"".as_slice())
    } else {
        None
    };
    match run_command(spec, stdin, false, 0, timeout, cancel) {
        ProcessOutcome::Exited { status, .. } => {
            if status.success() {
                HostClipboardClearResult::Cleared
            } else {
                HostClipboardClearResult::Failed(format!("{} exited with {status}", spec.program))
            }
        }
        ProcessOutcome::NotFound => HostClipboardClearResult::Unsupported,
        ProcessOutcome::TimedOut => HostClipboardClearResult::TimedOut,
        ProcessOutcome::Cancelled => HostClipboardClearResult::Cancelled,
        ProcessOutcome::LimitExceeded => {
            HostClipboardClearResult::Failed("unexpected output limit on clear".to_owned())
        }
        ProcessOutcome::IoError(err) => HostClipboardClearResult::Failed(err.to_string()),
    }
}

/// Command-driven host clipboard backend with bounded deadlines and cancellation.
#[derive(Clone, Debug)]
pub struct CommandHostClipboardBackend {
    name: &'static str,
    read_cmd: Option<ClipboardCommandSpec>,
    write_cmd: Option<ClipboardCommandSpec>,
    clear_cmd: Option<ClipboardCommandSpec>,
}

impl CommandHostClipboardBackend {
    /// Construct a command-driven backend.
    #[must_use]
    pub const fn new(
        name: &'static str,
        read_cmd: Option<ClipboardCommandSpec>,
        write_cmd: Option<ClipboardCommandSpec>,
        clear_cmd: Option<ClipboardCommandSpec>,
    ) -> Self {
        Self {
            name,
            read_cmd,
            write_cmd,
            clear_cmd,
        }
    }
}

impl HostClipboardBackend for CommandHostClipboardBackend {
    fn read(
        &self,
        _selection: ClipboardSelection,
        preferred_types: &[String],
        max_bytes: usize,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> ClipboardReadResult {
        let Some(spec) = &self.read_cmd else {
            return ClipboardReadResult::Unsupported;
        };
        execute_read_spec(spec, preferred_types, max_bytes, timeout, cancel)
    }

    fn write_text(
        &self,
        text: &str,
        _selection: ClipboardSelection,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardWriteResult {
        let Some(spec) = &self.write_cmd else {
            return HostClipboardWriteResult::Unsupported;
        };
        execute_write_spec(spec, text, timeout, cancel)
    }

    fn clear(
        &self,
        _selection: ClipboardSelection,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardClearResult {
        let Some(spec) = &self.clear_cmd else {
            return HostClipboardClearResult::Unsupported;
        };
        execute_clear_spec(spec, false, timeout, cancel)
    }

    fn backend_name(&self) -> &'static str {
        self.name
    }
}

/// Resolve the ordered Linux backend probe names for a given session environment.
///
/// Order:
/// 1. `"wl-clipboard"` when `WAYLAND_DISPLAY` is set
/// 2. `"wsl"` when running under WSL/WSLg for the standard clipboard
/// 3. `"xclip"` and `"xsel"` when `DISPLAY` is set
#[must_use]
pub fn resolve_linux_backend_order(
    wayland_display: Option<&str>,
    display: Option<&str>,
    wsl: bool,
    selection: ClipboardSelection,
) -> Vec<&'static str> {
    let mut order = Vec::with_capacity(4);
    if wayland_display.is_some_and(|value| !value.is_empty()) {
        order.push("wl-clipboard");
    }
    if wsl && selection == ClipboardSelection::Clipboard {
        order.push("wsl");
    }
    if display.is_some_and(|value| !value.is_empty()) {
        order.push("xclip");
        order.push("xsel");
    }
    order
}

/// Resolve the ordered Linux host clipboard backends for write and clear
/// operations.
///
/// On WSL, taking an X11 selection crashes WSLg's compositor
/// (`microsoft/wslg#1519`, upstream PR #2277), so write and clear paths must
/// avoid X11 helpers while reads may still query X11.
#[must_use]
pub fn resolve_linux_write_backend_order(
    wayland_display: Option<&str>,
    display: Option<&str>,
    wsl: bool,
    selection: ClipboardSelection,
) -> Vec<&'static str> {
    let mut order = Vec::with_capacity(4);
    if wayland_display.is_some_and(|value| !value.is_empty()) {
        order.push("wl-clipboard");
    }
    if wsl && selection == ClipboardSelection::Clipboard {
        order.push("wsl");
    }
    if !wsl && display.is_some_and(|value| !value.is_empty()) {
        order.push("xclip");
        order.push("xsel");
    }
    order
}

/// Native system clipboard backend across macOS, Linux (Wayland/WSLg/X11), and Windows.
///
/// Each operation runs a short-lived platform helper bounded by the caller's
/// deadline and cancellation token so no idle Wayland/X11 connection remains
/// open after a read (`#1825`) and hung OS calls settle as `TimedOut` (`#1923`, `#2038`).
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemHostClipboardBackend;

impl SystemHostClipboardBackend {
    /// Create the default platform backend.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[cfg(target_os = "macos")]
fn macos_spec(program: &str) -> ClipboardCommandSpec {
    ClipboardCommandSpec::new(program, std::iter::empty::<&str>())
        .with_env("LANG", "en_US.UTF-8")
        .with_env("LC_CTYPE", "UTF-8")
}

#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
fn powershell_read_spec(program: &str) -> ClipboardCommandSpec {
    ClipboardCommandSpec::new(
        program,
        [
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; $c=Get-Clipboard -Raw; if ($null -ne $c) { [Console]::Out.Write($c) }",
        ],
    )
}

#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
fn powershell_write_spec(program: &str) -> ClipboardCommandSpec {
    ClipboardCommandSpec::new(
        program,
        [
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Console]::InputEncoding=[System.Text.Encoding]::UTF8; $t=[Console]::In.ReadToEnd(); Set-Clipboard -Value $t",
        ],
    )
}

#[cfg(any(test, target_os = "windows", all(unix, not(target_os = "macos"))))]
fn powershell_clear_spec(program: &str) -> ClipboardCommandSpec {
    ClipboardCommandSpec::new(
        program,
        [
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Set-Clipboard -Value $null",
        ],
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn log_linux_backend_failure_once(backend: &'static str, reason: &str) {
    static LOGGED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let set = LOGGED.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock() {
        if guard.insert(backend) {
            tracing::debug!("host clipboard backend {backend} unavailable: {reason}");
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_env_order(selection: ClipboardSelection) -> Vec<&'static str> {
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let display = std::env::var("DISPLAY").ok();
    let wsl =
        std::env::var_os("WSL_DISTRO_NAME").is_some() || std::env::var_os("WSL_INTEROP").is_some();
    resolve_linux_backend_order(wayland.as_deref(), display.as_deref(), wsl, selection)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_env_write_order(selection: ClipboardSelection) -> Vec<&'static str> {
    let wayland = std::env::var("WAYLAND_DISPLAY").ok();
    let display = std::env::var("DISPLAY").ok();
    let wsl =
        std::env::var_os("WSL_DISTRO_NAME").is_some() || std::env::var_os("WSL_INTEROP").is_some();
    resolve_linux_write_backend_order(wayland.as_deref(), display.as_deref(), wsl, selection)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_read_spec(backend: &str, selection: ClipboardSelection) -> Option<ClipboardCommandSpec> {
    match backend {
        "wl-clipboard" => {
            let mut args = vec!["--no-newline"];
            if selection == ClipboardSelection::Primary {
                args.push("--primary");
            }
            Some(ClipboardCommandSpec::new("wl-paste", args))
        }
        "wsl" => Some(powershell_read_spec("powershell.exe")),
        "xclip" => {
            let sel = match selection {
                ClipboardSelection::Clipboard => "clipboard",
                ClipboardSelection::Primary => "primary",
            };
            Some(ClipboardCommandSpec::new(
                "xclip",
                ["-o", "-selection", sel],
            ))
        }
        "xsel" => {
            let sel = match selection {
                ClipboardSelection::Clipboard => "--clipboard",
                ClipboardSelection::Primary => "--primary",
            };
            Some(ClipboardCommandSpec::new("xsel", [sel, "--output"]))
        }
        _ => None,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_write_spec(backend: &str, selection: ClipboardSelection) -> Option<ClipboardCommandSpec> {
    match backend {
        "wl-clipboard" => {
            let args: &[&str] = match selection {
                ClipboardSelection::Clipboard => &[],
                ClipboardSelection::Primary => &["--primary"],
            };
            Some(ClipboardCommandSpec::new("wl-copy", args.iter().copied()))
        }
        "wsl" => Some(powershell_write_spec("powershell.exe")),
        "xclip" => {
            let sel = match selection {
                ClipboardSelection::Clipboard => "clipboard",
                ClipboardSelection::Primary => "primary",
            };
            Some(ClipboardCommandSpec::new(
                "xclip",
                ["-i", "-selection", sel],
            ))
        }
        "xsel" => {
            let sel = match selection {
                ClipboardSelection::Clipboard => "--clipboard",
                ClipboardSelection::Primary => "--primary",
            };
            Some(ClipboardCommandSpec::new("xsel", [sel, "--input"]))
        }
        _ => None,
    }
}

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn linux_clear_spec(
    backend: &str,
    selection: ClipboardSelection,
) -> Option<(ClipboardCommandSpec, bool)> {
    match backend {
        "wl-clipboard" => {
            let args: &[&str] = match selection {
                ClipboardSelection::Clipboard => &["--clear"],
                ClipboardSelection::Primary => &["--primary", "--clear"],
            };
            Some((
                ClipboardCommandSpec::new("wl-copy", args.iter().copied()),
                false,
            ))
        }
        "wsl" => Some((powershell_clear_spec("powershell.exe"), false)),
        "xclip" => {
            let sel = match selection {
                ClipboardSelection::Clipboard => "clipboard",
                ClipboardSelection::Primary => "primary",
            };
            Some((
                ClipboardCommandSpec::new("xclip", ["-i", "-selection", sel]),
                true,
            ))
        }
        "xsel" => {
            let sel = match selection {
                ClipboardSelection::Clipboard => "--clipboard",
                ClipboardSelection::Primary => "--primary",
            };
            Some((ClipboardCommandSpec::new("xsel", [sel, "--clear"]), false))
        }
        _ => None,
    }
}

#[cfg(any(test, all(unix, not(target_os = "macos")), target_os = "windows"))]
fn try_read_specs(
    specs: impl IntoIterator<Item = (&'static str, ClipboardCommandSpec)>,
    preferred_types: &[String],
    max_bytes: usize,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
    mut on_failure: impl FnMut(&'static str, &str),
) -> ClipboardReadResult {
    let deadline = Instant::now() + timeout;
    for (backend, spec) in specs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !timeout.is_zero() && remaining.is_zero() {
            return ClipboardReadResult::TimedOut;
        }
        match execute_read_spec(&spec, preferred_types, max_bytes, remaining, cancel) {
            ClipboardReadResult::Unsupported => {
                on_failure(backend, "helper not found or unsupported");
            }
            ClipboardReadResult::Failed(reason) => {
                on_failure(backend, &reason);
            }
            other => return other,
        }
    }
    ClipboardReadResult::Unsupported
}

#[cfg(any(test, all(unix, not(target_os = "macos")), target_os = "windows"))]
fn try_write_specs(
    specs: impl IntoIterator<Item = (&'static str, ClipboardCommandSpec)>,
    text: &str,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
    mut on_failure: impl FnMut(&'static str, &str),
) -> HostClipboardWriteResult {
    let deadline = Instant::now() + timeout;
    for (backend, spec) in specs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !timeout.is_zero() && remaining.is_zero() {
            return HostClipboardWriteResult::TimedOut;
        }
        match execute_write_spec(&spec, text, remaining, cancel) {
            HostClipboardWriteResult::Unsupported => {
                on_failure(backend, "helper not found or unsupported");
            }
            HostClipboardWriteResult::Failed(reason) => {
                on_failure(backend, &reason);
            }
            other => return other,
        }
    }
    HostClipboardWriteResult::Unsupported
}

#[cfg(any(test, all(unix, not(target_os = "macos")), target_os = "windows"))]
fn try_clear_specs(
    specs: impl IntoIterator<Item = (&'static str, ClipboardCommandSpec, bool)>,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
    mut on_failure: impl FnMut(&'static str, &str),
) -> HostClipboardClearResult {
    let deadline = Instant::now() + timeout;
    for (backend, spec, stdin_empty) in specs {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !timeout.is_zero() && remaining.is_zero() {
            return HostClipboardClearResult::TimedOut;
        }
        match execute_clear_spec(&spec, stdin_empty, remaining, cancel) {
            HostClipboardClearResult::Unsupported => {
                on_failure(backend, "helper not found or unsupported");
            }
            HostClipboardClearResult::Failed(reason) => {
                on_failure(backend, &reason);
            }
            other => return other,
        }
    }
    HostClipboardClearResult::Unsupported
}

impl HostClipboardBackend for SystemHostClipboardBackend {
    #[cfg_attr(not(any(unix, windows)), allow(unused_variables))]
    fn read(
        &self,
        selection: ClipboardSelection,
        preferred_types: &[String],
        max_bytes: usize,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> ClipboardReadResult {
        #[cfg(target_os = "macos")]
        {
            if selection == ClipboardSelection::Primary {
                return ClipboardReadResult::Unsupported;
            }
            let spec = macos_spec("/usr/bin/pbpaste");
            execute_read_spec(&spec, preferred_types, max_bytes, timeout, cancel)
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let specs = linux_env_order(selection)
                .into_iter()
                .filter_map(|backend| Some((backend, linux_read_spec(backend, selection)?)));
            try_read_specs(
                specs,
                preferred_types,
                max_bytes,
                timeout,
                cancel,
                log_linux_backend_failure_once,
            )
        }

        #[cfg(target_os = "windows")]
        {
            if selection == ClipboardSelection::Primary {
                return ClipboardReadResult::Unsupported;
            }
            let specs = ["powershell.exe", "pwsh.exe"]
                .into_iter()
                .map(|program| (program, powershell_read_spec(program)));
            try_read_specs(
                specs,
                preferred_types,
                max_bytes,
                timeout,
                cancel,
                |_, _| {},
            )
        }

        #[cfg(not(any(unix, windows)))]
        {
            ClipboardReadResult::Unsupported
        }
    }

    #[cfg_attr(not(any(unix, windows)), allow(unused_variables))]
    fn write_text(
        &self,
        text: &str,
        selection: ClipboardSelection,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardWriteResult {
        #[cfg(target_os = "macos")]
        {
            if selection == ClipboardSelection::Primary {
                return HostClipboardWriteResult::Unsupported;
            }
            let spec = macos_spec("/usr/bin/pbcopy");
            execute_write_spec(&spec, text, timeout, cancel)
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let specs = linux_env_write_order(selection)
                .into_iter()
                .filter_map(|backend| Some((backend, linux_write_spec(backend, selection)?)));
            try_write_specs(specs, text, timeout, cancel, log_linux_backend_failure_once)
        }

        #[cfg(target_os = "windows")]
        {
            if selection == ClipboardSelection::Primary {
                return HostClipboardWriteResult::Unsupported;
            }
            let specs = ["powershell.exe", "pwsh.exe"]
                .into_iter()
                .map(|program| (program, powershell_write_spec(program)));
            try_write_specs(specs, text, timeout, cancel, |_, _| {})
        }

        #[cfg(not(any(unix, windows)))]
        {
            HostClipboardWriteResult::Unsupported
        }
    }

    #[cfg_attr(not(any(unix, windows)), allow(unused_variables))]
    fn clear(
        &self,
        selection: ClipboardSelection,
        timeout: Duration,
        cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardClearResult {
        #[cfg(target_os = "macos")]
        {
            if selection == ClipboardSelection::Primary {
                return HostClipboardClearResult::Unsupported;
            }
            let spec = macos_spec("/usr/bin/pbcopy");
            execute_clear_spec(&spec, true, timeout, cancel)
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let specs = linux_env_write_order(selection)
                .into_iter()
                .filter_map(|backend| {
                    let (spec, stdin_empty) = linux_clear_spec(backend, selection)?;
                    Some((backend, spec, stdin_empty))
                });
            try_clear_specs(specs, timeout, cancel, log_linux_backend_failure_once)
        }

        #[cfg(target_os = "windows")]
        {
            if selection == ClipboardSelection::Primary {
                return HostClipboardClearResult::Unsupported;
            }
            let specs = ["powershell.exe", "pwsh.exe"]
                .into_iter()
                .map(|program| (program, powershell_clear_spec(program), false));
            try_clear_specs(specs, timeout, cancel, |_, _| {})
        }

        #[cfg(not(any(unix, windows)))]
        {
            HostClipboardClearResult::Unsupported
        }
    }

    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            "macos-pbpaste"
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            "unix-clipboard"
        }
        #[cfg(target_os = "windows")]
        {
            "windows-powershell"
        }
        #[cfg(not(any(unix, windows)))]
        {
            "unsupported"
        }
    }
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;

#![cfg(feature = "host-clipboard")]

use cellblit::clipboard::{
    ClipboardCancelToken, ClipboardCommandSpec, ClipboardHostClearOutcome,
    ClipboardHostWriteOutcome, ClipboardReadOptions, ClipboardReadResult, ClipboardSelection,
    ClipboardService, ClipboardWriteDestination, ClipboardWriteOptions,
    CommandHostClipboardBackend, HostClipboardBackend, HostClipboardClearResult,
    HostClipboardOperationOptions, HostClipboardOptions, HostClipboardService,
    HostClipboardWriteResult, SystemHostClipboardBackend, TerminalClipboardAdapter,
    TerminalClipboardOperationResult, TerminalClipboardStatus, resolve_linux_backend_order,
};
use cellblit::retained::create_headless_renderer;
use cellblit::{ClipboardTarget, Osc52Support, Renderer, Terminal};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct RecordingBackend {
    events: Arc<Mutex<Vec<&'static str>>>,
    write_delay: Duration,
    write_result: HostClipboardWriteResult,
    clear_result: HostClipboardClearResult,
}

impl HostClipboardBackend for RecordingBackend {
    fn read(
        &self,
        _selection: ClipboardSelection,
        _preferred_types: &[String],
        _max_bytes: usize,
        _timeout: Duration,
        _cancel: Option<&ClipboardCancelToken>,
    ) -> ClipboardReadResult {
        ClipboardReadResult::Empty
    }

    fn write_text(
        &self,
        _text: &str,
        _selection: ClipboardSelection,
        _timeout: Duration,
        _cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardWriteResult {
        if let Ok(mut log) = self.events.lock() {
            log.push("host_write_start");
        }
        if !self.write_delay.is_zero() {
            std::thread::sleep(self.write_delay);
        }
        if let Ok(mut log) = self.events.lock() {
            log.push("host_write_done");
        }
        self.write_result.clone()
    }

    fn clear(
        &self,
        _selection: ClipboardSelection,
        _timeout: Duration,
        _cancel: Option<&ClipboardCancelToken>,
    ) -> HostClipboardClearResult {
        if let Ok(mut log) = self.events.lock() {
            log.push("host_clear_done");
        }
        self.clear_result.clone()
    }

    fn backend_name(&self) -> &'static str {
        "recording"
    }
}

struct RecordingTerminal {
    events: Arc<Mutex<Vec<&'static str>>>,
    remote: bool,
    support: Osc52Support,
    writes: Vec<(ClipboardSelection, String)>,
    clears: Vec<ClipboardSelection>,
}

impl TerminalClipboardAdapter for RecordingTerminal {
    fn is_remote(&self) -> bool {
        self.remote
    }

    fn osc52_support(&self) -> Osc52Support {
        self.support
    }

    fn write_text(
        &mut self,
        text: &str,
        selection: ClipboardSelection,
    ) -> TerminalClipboardOperationResult {
        if let Ok(mut log) = self.events.lock() {
            log.push("terminal_write");
        }
        if self.support == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(self.support);
        }
        self.writes.push((selection, text.to_owned()));
        TerminalClipboardOperationResult {
            status: TerminalClipboardStatus::Attempted,
            capability: self.support,
        }
    }

    fn clear(&mut self, selection: ClipboardSelection) -> TerminalClipboardOperationResult {
        if let Ok(mut log) = self.events.lock() {
            log.push("terminal_clear");
        }
        if self.support == Osc52Support::Unsupported {
            return TerminalClipboardOperationResult::not_attempted(self.support);
        }
        self.clears.push(selection);
        TerminalClipboardOperationResult {
            status: TerminalClipboardStatus::Attempted,
            capability: self.support,
        }
    }
}

struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut out) = self.0.lock() {
            out.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn osc52_clear_emits_empty_payload_across_terminal_and_renderers() {
    let term_bytes = Arc::new(Mutex::new(Vec::new()));
    let mut terminal = Terminal::new(SharedWriter(Arc::clone(&term_bytes)));
    terminal
        .clear_clipboard(ClipboardTarget::Clipboard)
        .expect("terminal clear_clipboard must succeed");
    terminal
        .clear_clipboard(ClipboardTarget::Primary)
        .expect("terminal primary clear_clipboard must succeed");
    assert_eq!(
        *term_bytes.lock().expect("lock terminal bytes"),
        b"\x1b]52;c;\x07\x1b]52;p;\x07",
        "OSC 52 clear must emit empty base64 payload for each target"
    );

    let renderer_bytes = Arc::new(Mutex::new(Vec::new()));
    let mut renderer = Renderer::new_unmanaged_with_writer(
        20,
        5,
        Box::new(SharedWriter(Arc::clone(&renderer_bytes))),
    )
    .expect("create unmanaged renderer");
    renderer
        .clear_clipboard(ClipboardTarget::Clipboard)
        .expect("renderer clear_clipboard must succeed");
    assert_eq!(
        *renderer_bytes.lock().expect("lock renderer bytes"),
        b"\x1b]52;c;\x07",
        "Renderer::clear_clipboard must forward OSC 52 clear bytes"
    );
    assert_eq!(renderer.osc52_support(), Osc52Support::Unknown);

    let mut headless = create_headless_renderer(20, 5);
    headless
        .clear_clipboard(ClipboardTarget::Clipboard)
        .expect("headless clear_clipboard must be a clean no-op");
    assert_eq!(headless.osc52_support(), Osc52Support::Unknown);
}

#[test]
fn host_clipboard_validates_inputs_limits_and_cancellation() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = HostClipboardService::with_backend(
        Box::new(RecordingBackend {
            events: Arc::clone(&events),
            write_delay: Duration::ZERO,
            write_result: HostClipboardWriteResult::Written,
            clear_result: HostClipboardClearResult::Cleared,
        }),
        HostClipboardOptions {
            timeout: Duration::from_millis(500),
            max_read_bytes: 64,
            max_write_bytes: 8,
        },
    );

    let op = HostClipboardOperationOptions::default();
    assert!(
        matches!(
            service.write_text("", &op),
            HostClipboardWriteResult::InvalidInput(_)
        ),
        "empty text must be rejected as InvalidInput"
    );
    assert!(
        matches!(
            service.write_text("abc\0def", &op),
            HostClipboardWriteResult::InvalidInput(_)
        ),
        "NUL bytes must be rejected as InvalidInput"
    );
    assert!(
        matches!(
            service.write_text("0123456789", &op),
            HostClipboardWriteResult::InvalidInput(_)
        ),
        "text exceeding max_write_bytes must be rejected as InvalidInput"
    );

    let mut bad_read = ClipboardReadOptions::text();
    bad_read.preferred_types.clear();
    assert!(
        matches!(service.read(&bad_read), ClipboardReadResult::Failed(_)),
        "empty preferred_types must fail validation"
    );

    let token = ClipboardCancelToken::new();
    token.cancel();
    assert_eq!(
        service.write_text("ok", &op.clone().with_cancel(token.clone())),
        HostClipboardWriteResult::Cancelled,
        "pre-cancelled write must return Cancelled before calling backend"
    );
    assert_eq!(
        service.clear(&op.with_cancel(token.clone())),
        HostClipboardClearResult::Cancelled,
        "pre-cancelled clear must return Cancelled before calling backend"
    );
    assert_eq!(
        service.read(&ClipboardReadOptions::text().with_cancel(token)),
        ClipboardReadResult::Cancelled,
        "pre-cancelled read must return Cancelled before calling backend"
    );

    let recorded = events.lock().expect("lock events").clone();
    assert_eq!(
        recorded,
        Vec::<&str>::new(),
        "invalid or pre-cancelled requests must never invoke the backend"
    );
}

#[cfg(unix)]
#[test]
fn command_backend_round_trip_read_write_clear_and_limit_exceeded() {
    let dir = std::env::temp_dir().join(format!(
        "cellblit-clip-rt-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let store = dir.join("clip.txt");
    let store_path = store.to_string_lossy().into_owned();

    let backend = CommandHostClipboardBackend::new(
        "temp-file-shell",
        Some(
            ClipboardCommandSpec::new(
                "/bin/sh",
                [
                    "-c",
                    "if [ -f \"$CLIP_STORE\" ]; then cat \"$CLIP_STORE\"; fi",
                ],
            )
            .with_env("CLIP_STORE", &store_path),
        ),
        Some(
            ClipboardCommandSpec::new("/bin/sh", ["-c", "cat > \"$CLIP_STORE\""])
                .with_env("CLIP_STORE", &store_path),
        ),
        Some(
            ClipboardCommandSpec::new("/bin/sh", ["-c", "rm -f \"$CLIP_STORE\""])
                .with_env("CLIP_STORE", &store_path),
        ),
    );
    let service = HostClipboardService::with_backend(
        Box::new(backend),
        HostClipboardOptions {
            timeout: Duration::from_secs(2),
            max_read_bytes: 1024,
            max_write_bytes: 1024,
        },
    );

    let payload = "hello OpenTUI 🚀\nline two — 日本語";
    assert_eq!(
        service.write_text(payload, &HostClipboardOperationOptions::default()),
        HostClipboardWriteResult::Written,
        "command backend write must succeed"
    );

    match service.read(&ClipboardReadOptions::text()) {
        ClipboardReadResult::Read(repr) => {
            assert_eq!(repr.mime_type, "text/plain");
            assert_eq!(repr.as_utf8(), Ok(payload));
        }
        other => panic!("expected Read with UTF-8 payload, got {other:?}"),
    }

    assert_eq!(
        service.read(&ClipboardReadOptions::text().with_max_bytes(8)),
        ClipboardReadResult::LimitExceeded,
        "read larger than max_bytes must return LimitExceeded"
    );

    assert_eq!(
        service.clear(&HostClipboardOperationOptions::default()),
        HostClipboardClearResult::Cleared,
        "command backend clear must succeed"
    );
    assert_eq!(
        service.read(&ClipboardReadOptions::text()),
        ClipboardReadResult::Empty,
        "read after clear must return Empty"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn command_backend_enforces_deadline_timeout_and_midflight_cancel() {
    let slow_cmd = ClipboardCommandSpec::new("/bin/sh", ["-c", "sleep 5"]);
    let backend = CommandHostClipboardBackend::new(
        "slow-shell",
        Some(slow_cmd.clone()),
        Some(slow_cmd.clone()),
        Some(slow_cmd),
    );
    let service = HostClipboardService::with_backend(
        Box::new(backend),
        HostClipboardOptions {
            timeout: Duration::from_millis(60),
            max_read_bytes: 1024,
            max_write_bytes: 1024,
        },
    );

    let start_read = Instant::now();
    assert_eq!(
        service.read(&ClipboardReadOptions::text()),
        ClipboardReadResult::TimedOut,
        "hung read must return TimedOut at deadline"
    );
    assert!(
        start_read.elapsed() < Duration::from_millis(600),
        "read timeout took too long: {:?}",
        start_read.elapsed()
    );

    let start_write = Instant::now();
    assert_eq!(
        service.write_text("stuck", &HostClipboardOperationOptions::default()),
        HostClipboardWriteResult::TimedOut,
        "hung write must return TimedOut at deadline (#2038)"
    );
    assert!(
        start_write.elapsed() < Duration::from_millis(600),
        "write timeout took too long: {:?}",
        start_write.elapsed()
    );

    let start_clear = Instant::now();
    assert_eq!(
        service.clear(&HostClipboardOperationOptions::default()),
        HostClipboardClearResult::TimedOut,
        "hung clear must return TimedOut at deadline"
    );
    assert!(
        start_clear.elapsed() < Duration::from_millis(600),
        "clear timeout took too long: {:?}",
        start_clear.elapsed()
    );

    let cancel = ClipboardCancelToken::new();
    let cancel_trigger = cancel.clone();
    let trigger_thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(35));
        cancel_trigger.cancel();
    });
    let start_cancel = Instant::now();
    let cancel_result = service.read(
        &ClipboardReadOptions::text()
            .with_timeout(Duration::from_secs(3))
            .with_cancel(cancel),
    );
    trigger_thread.join().expect("join cancel trigger");
    assert_eq!(
        cancel_result,
        ClipboardReadResult::Cancelled,
        "mid-flight cancellation must interrupt blocked read promptly"
    );
    assert!(
        start_cancel.elapsed() < Duration::from_millis(600),
        "mid-flight cancel took too long: {:?}",
        start_cancel.elapsed()
    );
}

#[test]
fn clipboard_service_all_available_waits_for_host_before_osc52_and_handles_fallback() {
    // 1. AllAvailable waits for host write to settle before OSC 52 (#2028 / #2035).
    let events = Arc::new(Mutex::new(Vec::new()));
    let host = HostClipboardService::with_backend(
        Box::new(RecordingBackend {
            events: Arc::clone(&events),
            write_delay: Duration::from_millis(15),
            write_result: HostClipboardWriteResult::Written,
            clear_result: HostClipboardClearResult::Cleared,
        }),
        HostClipboardOptions::default(),
    );
    let terminal = RecordingTerminal {
        events: Arc::clone(&events),
        remote: false,
        support: Osc52Support::Supported,
        writes: Vec::new(),
        clears: Vec::new(),
    };
    let mut service = ClipboardService::new(host, terminal);
    let outcome = service.write_text(
        "ordered-copy",
        &ClipboardWriteOptions::new(ClipboardWriteDestination::AllAvailable),
    );
    assert_eq!(
        outcome.host,
        ClipboardHostWriteOutcome::Result(HostClipboardWriteResult::Written)
    );
    assert_eq!(outcome.terminal.status, TerminalClipboardStatus::Attempted);
    assert_eq!(
        *events.lock().expect("lock events"),
        vec!["host_write_start", "host_write_done", "terminal_write"],
        "host write must finish before terminal OSC 52 write is emitted"
    );

    // 2. AllAvailable still emits OSC 52 after a failed or timed-out host write.
    let fail_events = Arc::new(Mutex::new(Vec::new()));
    let fail_host = HostClipboardService::with_backend(
        Box::new(RecordingBackend {
            events: Arc::clone(&fail_events),
            write_delay: Duration::ZERO,
            write_result: HostClipboardWriteResult::TimedOut,
            clear_result: HostClipboardClearResult::Failed("display gone".to_owned()),
        }),
        HostClipboardOptions::default(),
    );
    let fail_terminal = RecordingTerminal {
        events: Arc::clone(&fail_events),
        remote: false,
        support: Osc52Support::Unknown,
        writes: Vec::new(),
        clears: Vec::new(),
    };
    let mut fail_service = ClipboardService::new(fail_host, fail_terminal);
    let fail_write = fail_service.write_text(
        "fallback-copy",
        &ClipboardWriteOptions::new(ClipboardWriteDestination::AllAvailable),
    );
    assert_eq!(
        fail_write.host,
        ClipboardHostWriteOutcome::Result(HostClipboardWriteResult::TimedOut)
    );
    assert_eq!(
        fail_write.terminal.status,
        TerminalClipboardStatus::Attempted,
        "OSC 52 must still be emitted after a timed-out host write"
    );
    assert_eq!(
        *fail_events.lock().expect("lock fail events"),
        vec!["host_write_start", "host_write_done", "terminal_write"]
    );

    let fail_clear = fail_service.clear(&ClipboardWriteOptions::new(
        ClipboardWriteDestination::BestAvailable,
    ));
    assert_eq!(
        fail_clear.host,
        ClipboardHostClearOutcome::Result(HostClipboardClearResult::Failed(
            "display gone".to_owned()
        ))
    );
    assert_eq!(
        fail_clear.terminal.status,
        TerminalClipboardStatus::Attempted,
        "BestAvailable clear must fall back to OSC 52 when host fails"
    );

    // 3. Remote sessions skip host writes unless allow_remote_host is true.
    let remote_events = Arc::new(Mutex::new(Vec::new()));
    let remote_host = HostClipboardService::with_backend(
        Box::new(RecordingBackend {
            events: Arc::clone(&remote_events),
            write_delay: Duration::ZERO,
            write_result: HostClipboardWriteResult::Written,
            clear_result: HostClipboardClearResult::Cleared,
        }),
        HostClipboardOptions::default(),
    );
    let remote_terminal = RecordingTerminal {
        events: Arc::clone(&remote_events),
        remote: true,
        support: Osc52Support::Supported,
        writes: Vec::new(),
        clears: Vec::new(),
    };
    let mut remote_service = ClipboardService::new(remote_host, remote_terminal);
    let remote_host_only = remote_service.write_text(
        "ssh-text",
        &ClipboardWriteOptions::new(ClipboardWriteDestination::HostOnly),
    );
    assert_eq!(
        remote_host_only.host,
        ClipboardHostWriteOutcome::NotAttempted
    );
    assert_eq!(
        remote_host_only.terminal.status,
        TerminalClipboardStatus::NotAttempted
    );

    let remote_best = remote_service.write_text(
        "ssh-text",
        &ClipboardWriteOptions::new(ClipboardWriteDestination::BestAvailable),
    );
    assert_eq!(remote_best.host, ClipboardHostWriteOutcome::NotAttempted);
    assert_eq!(
        remote_best.terminal.status,
        TerminalClipboardStatus::Attempted
    );

    let remote_allowed = remote_service.write_text(
        "ssh-text",
        &ClipboardWriteOptions::new(ClipboardWriteDestination::HostOnly)
            .with_allow_remote_host(true),
    );
    assert_eq!(
        remote_allowed.host,
        ClipboardHostWriteOutcome::Result(HostClipboardWriteResult::Written)
    );
}

#[test]
fn linux_backend_probe_order_covers_wayland_wslg_and_x11_without_primary_on_wsl() {
    assert_eq!(
        resolve_linux_backend_order(
            Some("wayland-0"),
            Some(":0"),
            false,
            ClipboardSelection::Clipboard
        ),
        vec!["wl-clipboard", "xclip", "xsel"]
    );
    assert_eq!(
        resolve_linux_backend_order(
            Some("wayland-0"),
            Some(":0"),
            true,
            ClipboardSelection::Clipboard
        ),
        vec!["wl-clipboard", "wsl", "xclip", "xsel"]
    );
    assert_eq!(
        resolve_linux_backend_order(
            Some("wayland-0"),
            Some(":0"),
            true,
            ClipboardSelection::Primary
        ),
        vec!["wl-clipboard", "xclip", "xsel"]
    );
    assert_eq!(
        resolve_linux_backend_order(None, Some(":0"), false, ClipboardSelection::Primary),
        vec!["xclip", "xsel"]
    );
    assert_eq!(
        resolve_linux_backend_order(None, None, true, ClipboardSelection::Clipboard),
        vec!["wsl"]
    );
    assert_eq!(
        resolve_linux_backend_order(None, None, false, ClipboardSelection::Clipboard),
        Vec::<&str>::new()
    );

    let system = SystemHostClipboardBackend::new();
    assert_ne!(system.backend_name(), "stub");
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        assert_eq!(
            system.read(
                ClipboardSelection::Primary,
                &["text/plain".to_owned()],
                1024,
                Duration::from_millis(200),
                None,
            ),
            ClipboardReadResult::Unsupported,
            "Primary selection must report Unsupported on macOS and Windows"
        );
    }
}

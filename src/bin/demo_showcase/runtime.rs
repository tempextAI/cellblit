use super::{
    App, Arc, Config, HELP_TEXT, Mutex, OnceLock, OpentuiLogLevel, ParseResult, Section, VecDeque,
    content, frames, io, run_headless, run_headless_check, run_interactive, set_log_callback,
};

/// Install a panic hook that attempts to restore terminal state.
///
/// This is belt-and-suspenders cleanup. Even though `Renderer` and `RawModeGuard`
/// try to restore state on Drop, a panic (especially with `panic = "abort"` in
/// release profile) can leave the terminal in a bad state.
pub fn install_panic_hook() {
    let original_hook = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |panic_info| {
        if let Err(error) = attempt_terminal_cleanup() {
            eprintln!("[demo_showcase] terminal cleanup failed: {error}");
        }

        // Print recovery instructions for safety.
        let _ = std::io::Write::write_all(
            &mut std::io::stderr(),
            b"\n\x1b[0m[demo_showcase] If your terminal is broken, run: reset\n\
              Or: stty sane && clear\n\n",
        );

        // Chain to the original panic handler (preserves panic info).
        original_hook(panic_info);
    }));
}

/// Attempt to restore terminal state after a panic.
///
/// Writes ANSI reset sequences and attempts to restore termios settings.
pub fn attempt_terminal_cleanup() -> io::Result<()> {
    use std::io::Write;

    // Write ANSI sequences directly to stderr (bypasses stdout buffering).
    let mut stderr = std::io::stderr().lock();
    let mut failure = None;
    let restore_sequences: [&[u8]; 7] = [
        b"\x1b[0m",     // Reset text attributes.
        b"\x1b[?25h",   // Show cursor.
        b"\x1b[?1049l", // Exit alternate screen.
        b"\x1b[?1006l", // Disable SGR mouse tracking.
        b"\x1b[?1003l", // Disable any-event mouse tracking.
        b"\x1b[?1000l", // Disable normal mouse tracking.
        b"\x1b[?2004l", // Disable bracketed paste.
    ];
    for sequence in restore_sequences {
        if let Err(error) = stderr.write_all(sequence)
            && failure.is_none()
        {
            failure = Some(error);
        }
    }
    if let Err(error) = stderr.flush()
        && failure.is_none()
    {
        failure = Some(error);
    }

    // Attempt to restore termios (raw mode → cooked mode).
    restore_cooked_mode();

    failure.map_or(Ok(()), Err)
}

/// Best-effort restoration of terminal cooked mode via termios.
///
/// This directly manipulates termios since we can't rely on `RawModeGuard`
/// being in scope during a panic.
#[cfg(unix)]
pub fn restore_cooked_mode() {
    // SAFETY: `termios` is a plain C struct of integers and arrays, so the
    // all-zero bit pattern is a valid value.
    let mut termios: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: STDIN_FILENO is a valid descriptor number and `termios` is a
    // live, writable struct for the call to fill.
    if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &raw mut termios) } == 0 {
        // Re-enable canonical mode, echo, and signal processing.
        termios.c_lflag |= libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG;
        termios.c_iflag |= libc::IXON | libc::ICRNL;
        termios.c_oflag |= libc::OPOST;
        // SAFETY: STDIN_FILENO is a valid descriptor number and `termios` is
        // a live struct that tcgetattr filled above.
        let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw const termios) };
    }
}

/// Raw mode is never entered off Unix, so there is nothing to restore.
#[cfg(not(unix))]
pub const fn restore_cooked_mode() {}

// ============================================================================
// Event/Log Routing (OpenTUI → Demo Logs Panel)
// ============================================================================

/// Maximum entries in the log queue before oldest entries are dropped.
pub const LOG_QUEUE_CAPACITY: usize = 500;

/// Counter for dropped log entries (thread-safe).
pub fn dropped_log_count() -> &'static std::sync::atomic::AtomicUsize {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    &COUNT
}

/// Thread-safe log queue for routing `OpenTUI` events to the demo logs panel.
pub fn log_queue() -> &'static Arc<Mutex<VecDeque<content::LogEntry>>> {
    static QUEUE: OnceLock<Arc<Mutex<VecDeque<content::LogEntry>>>> = OnceLock::new();
    QUEUE.get_or_init(|| Arc::new(Mutex::new(VecDeque::with_capacity(LOG_QUEUE_CAPACITY))))
}

/// Reclaim excess capacity from the demo log queue when idle.
pub fn trim_idle_log_queue() {
    if let Ok(mut queue) = log_queue().lock()
        && queue.is_empty()
        && queue.capacity() > LOG_QUEUE_CAPACITY
    {
        queue.shrink_to(LOG_QUEUE_CAPACITY);
    }
}

/// Install `OpenTUI` event/log callbacks that route to the demo's log queue.
///
/// Call this at demo startup. The callbacks push entries to a bounded queue,
/// which is drained into `App.logs` each frame via `drain_log_queue()`.
pub fn install_log_routing() {
    let queue = log_queue().clone();

    set_log_callback(move |level, message| {
        let demo_level = match level {
            OpentuiLogLevel::Debug => content::LogLevel::Debug,
            OpentuiLogLevel::Info => content::LogLevel::Info,
            OpentuiLogLevel::Warn => content::LogLevel::Warn,
            OpentuiLogLevel::Error => content::LogLevel::Error,
        };

        let entry = content::LogEntry::new_runtime(
            current_timestamp(),
            demo_level,
            "opentui".to_string(),
            message.to_string(),
        );

        if let Ok(mut q) = queue.lock() {
            q.push_back(entry);
            // Keep queue bounded to avoid unbounded memory growth.
            // Track dropped entries so we can notify the user.
            while q.len() > LOG_QUEUE_CAPACITY {
                q.pop_front();
                dropped_log_count().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    });
}

/// Get current timestamp in HH:MM:SS format.
pub fn current_timestamp() -> String {
    use std::time::SystemTime;

    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();

    let secs = now.as_secs();
    let hours = (secs / 3600) % 24;
    let mins = (secs / 60) % 60;
    let seconds = secs % 60;

    format!("{hours:02}:{mins:02}:{seconds:02}")
}

/// Drain queued log entries into the app's log list.
///
/// Call this once per frame to move runtime log entries from the shared queue
/// into `App.logs` for display in the logs panel.
pub fn drain_log_queue(app: &mut App) {
    // Check for dropped logs and report them
    let dropped = dropped_log_count().swap(0, std::sync::atomic::Ordering::Relaxed);
    if dropped > 0 {
        app.add_log(content::LogEntry::new_runtime(
            current_timestamp(),
            content::LogLevel::Warn,
            "logs".to_string(),
            format!("{dropped} log entries dropped (queue overflow)"),
        ));
    }

    if let Ok(mut queue) = log_queue().lock() {
        for entry in queue.drain(..) {
            app.add_log(entry);
        }
    }
    trim_idle_log_queue();
}

// ============================================================================
// Entry Point
// ============================================================================

pub fn main() -> io::Result<()> {
    // Install panic hook for robust terminal cleanup on crash.
    install_panic_hook();

    // Install OpenTUI event/log routing to demo's logs panel.
    install_log_routing();

    match Config::from_args(std::env::args_os()) {
        ParseResult::Config(config) => {
            if config.check_updates {
                let update_cfg = cellblit::update_check::resolve_update_config(
                    config.update_manifest.as_deref(),
                    config.update_channel.as_deref(),
                )
                .map_err(|err| io::Error::other(err.to_string()))?;
                let report = cellblit::update_check::check_for_updates(&update_cfg)
                    .map_err(|err| io::Error::other(err.to_string()))?;
                if config.check_updates_json {
                    println!("{}", report.to_json());
                } else {
                    print!("{}", report.to_human_summary());
                }
                Ok(())
            } else if config.headless && config.headless_frames_json {
                // `--headless-frames-json`: print every frame as JSON.
                println!("{}", frames::frames_json(&frames::collect_frames(&config)));
                Ok(())
            } else if config.headless {
                run_headless(&config)
            } else if let Some(ref check_name) = config.headless_check {
                run_headless_check(&config, check_name);
                Ok(())
            } else {
                run_interactive(&config)
            }
        }
        ParseResult::Help => {
            std::io::Write::write_all(&mut std::io::stdout(), HELP_TEXT.as_bytes())?;
            Ok(())
        }
        ParseResult::ListSections => {
            // One name per line, nothing else, so the page-by-page validation
            // can read it directly.
            for section in Section::ALL {
                println!("{}", section.name());
            }
            Ok(())
        }
        ParseResult::Error(msg) => {
            eprintln!("Error: {msg}");
            eprintln!("Run with --help for usage information.");
            std::process::exit(1);
        }
    }
}

// ============================================================================
// Headless EndToEnd Test
// ============================================================================

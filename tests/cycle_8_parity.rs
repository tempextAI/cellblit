//! Behavioral parity tests for Cycle 8 (GH #46 / upstream PRs #1858, #1881, #1872, #1893):
//! - Cross-platform background stdout writer thread so slow links (e.g. 48 KB/s) do not stall input.
//! - One-frame-in-flight pacing and coalescing so intermediate frames fold into the next diff.
//! - Progress-tracked slow-link close that drops queued output on stall/max-wait timeout and
//!   guarantees terminal restoration (leave alt screen, disable mouse, show cursor).
//! - `OTUI_STDOUT_THREAD=0` opt-out and runtime enable/disable round-trip.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cellblit::color::Rgba;
use cellblit::renderer::{
    CloseOutputStatus, Renderer, RendererOptions, STDOUT_THREAD_ENV, StdoutThreadState,
};
use cellblit::retained::{
    CliRenderer, CliRendererConfig, ExternalOutputMode, Renderable, RenderableOptions,
    TextRenderable,
};
use cellblit::style::Style;
use cellblit::terminal::ColorSupport;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Writer that simulates a bandwidth-throttled link (e.g. 48 KB/s or 16 KB/s)
/// by pacing writes in small chunks and recording every emitted byte.
#[derive(Clone)]
struct ThrottledWriter {
    bytes_per_sec: usize,
    output: Arc<Mutex<Vec<u8>>>,
    total_written: Arc<AtomicUsize>,
    stall_after: Option<usize>,
    stalled_once: Arc<AtomicBool>,
}

impl ThrottledWriter {
    fn new(bytes_per_sec: usize) -> Self {
        Self {
            bytes_per_sec: bytes_per_sec.max(1),
            output: Arc::new(Mutex::new(Vec::new())),
            total_written: Arc::new(AtomicUsize::new(0)),
            stall_after: None,
            stalled_once: Arc::new(AtomicBool::new(false)),
        }
    }

    fn with_stall_after(mut self, bytes: usize) -> Self {
        self.stall_after = Some(bytes);
        self
    }

    fn snapshot_string(&self) -> String {
        let guard = self
            .output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&guard).into_owned()
    }

    fn total_bytes(&self) -> usize {
        self.total_written.load(Ordering::Acquire)
    }
}

impl Write for ThrottledWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(limit) = self.stall_after {
            let written = self.total_written.load(Ordering::Acquire);
            if written >= limit && !self.stalled_once.swap(true, Ordering::AcqRel) {
                // Model one blocked write, not a stall on every restore write.
                thread::sleep(Duration::from_millis(250));
            }
        }
        // Pace in small slices to model a real link's throughput.
        let delay_nanos =
            (buf.len() as u128).saturating_mul(1_000_000_000) / (self.bytes_per_sec as u128).max(1);
        if delay_nanos > 0 {
            thread::sleep(Duration::from_nanos(
                u64::try_from(delay_nanos).unwrap_or(u64::MAX),
            ));
        }
        self.output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        self.total_written.fetch_add(buf.len(), Ordering::AcqRel);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fill_colorful_frame(renderer: &mut Renderer, tag: &str, seed: u8) {
    let (w, h) = renderer.size();
    let buf = renderer.buffer();
    for y in 0..h {
        let r = seed.wrapping_add((y as u8).wrapping_mul(11));
        let g = seed.wrapping_mul(3).wrapping_add((y as u8).wrapping_mul(7));
        let b = seed.wrapping_mul(7).wrapping_add((y as u8).wrapping_mul(5));
        let line = format!(
            "{tag}-row-{y:02}-{}",
            char::from(b'A' + ((seed.wrapping_add(y as u8)) % 26))
                .to_string()
                .repeat(w.saturating_sub(16) as usize)
        );
        buf.draw_text(
            0,
            y,
            &line,
            Style::fg(Rgba::from_rgb_u8(r, g, b)).with_bg(Rgba::from_rgb_u8(b / 2, r / 2, g / 2)),
        );
    }
}

#[test]
fn throttled_48kbps_link_does_not_stall_input_with_stdout_thread_and_coalesces_frames() -> TestResult
{
    const LINK_48_KBPS: usize = 48 * 1024;

    // Negative control: synchronous path (stdout thread disabled) blocks the caller
    // thread on the 48 KB/s link for >150 ms while presenting 6 colorful 80x24 frames.
    let sync_writer = ThrottledWriter::new(LINK_48_KBPS);
    let mut sync_renderer =
        Renderer::new_unmanaged_with_writer(80, 24, Box::new(sync_writer.clone()))?;
    sync_renderer.capabilities_mut().color = ColorSupport::TrueColor;
    assert!(!sync_renderer.stdout_thread_enabled());
    let sync_start = Instant::now();
    for i in 0..6_u8 {
        fill_colorful_frame(&mut sync_renderer, &format!("SYNC{i}"), i.wrapping_mul(19));
        sync_renderer.present()?;
    }
    let sync_elapsed = sync_start.elapsed();
    let sync_bytes = sync_writer.total_bytes();
    assert!(
        sync_elapsed >= Duration::from_millis(120),
        "negative control: 48 KB/s synchronous writes must visibly stall caller ({sync_elapsed:?}, {sync_bytes} bytes)"
    );

    // Threaded path: enable background stdout writer thread on a CliRenderer over
    // the same 48 KB/s link. Interleave rapid frames with key events and assert
    // input latency stays low while intermediate frames coalesce.
    let async_writer = ThrottledWriter::new(LINK_48_KBPS);
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 80,
            height: 24,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            use_kitty_keyboard: None,
            use_mouse: false,
            ..CliRendererConfig::default()
        },
        20,
        Box::new(async_writer.clone()),
    )?;
    let _ = cli.filter_input(b"\x1b[1;1R");
    cli.set_stdout_thread_enabled(true)?;
    assert!(cli.stdout_thread_enabled());

    let keys_handled = Arc::new(AtomicUsize::new(0));
    let keys_cb = Arc::clone(&keys_handled);
    cli.on_key_input(move |_| {
        keys_cb.fetch_add(1, Ordering::AcqRel);
    });

    let mut max_step_latency = Duration::ZERO;
    let mut saw_in_flight = false;
    for i in 0..8_u8 {
        let label = if i == 7 {
            "FINAL_FRAME_SENTINEL".to_owned()
        } else {
            format!("FRAME_{i:02}_PAYLOAD_{}", "Z".repeat(60))
        };
        let step_start = Instant::now();
        // Replace content with a fresh colorful block each step.
        cli.root().clear_children();
        for row in 0..18_i32 {
            cli.root().add(Box::new(TextRenderable::new(
                format!("r-{i}-{row}"),
                format!("{label}-{row:02}"),
                RenderableOptions {
                    left: 0,
                    top: row,
                    width: Some(78),
                    height: Some(1),
                    fg: Some(Rgba::from_rgb_u8(
                        i.wrapping_mul(29),
                        (row as u8).wrapping_mul(13),
                        180,
                    )),
                    bg: Some(Rgba::from_rgb_u8(10, 20, i.wrapping_mul(17))),
                    ..RenderableOptions::default()
                },
            )));
        }
        cli.render_frame()?;
        if cli.stdout_thread_state() == StdoutThreadState::InFlight {
            saw_in_flight = true;
        }
        let _ = cli.feed_input(b"a");
        let step_elapsed = step_start.elapsed();
        if step_elapsed > max_step_latency {
            max_step_latency = step_elapsed;
        }
    }

    assert_eq!(keys_handled.load(Ordering::Acquire), 8);
    assert!(
        saw_in_flight,
        "48 KB/s link must report StdoutThreadState::InFlight during rapid frames"
    );
    assert!(
        max_step_latency < Duration::from_millis(60),
        "input + render loop must not stall on 48 KB/s link (max latency {max_step_latency:?})"
    );
    assert!(
        cli.coalesced_frames() > 0,
        "intermediate frames while writer is busy must coalesce instead of queuing"
    );

    // Wait for the background thread + final coalesced diff to finish.
    cli.flush_stdout_thread()?;
    assert_eq!(cli.stdout_thread_state(), StdoutThreadState::Idle);
    let output = async_writer.snapshot_string();
    assert!(
        output.contains("FINAL_FRAME_SENTINEL"),
        "final coalesced frame must reach the terminal intact"
    );
    Ok(())
}

#[test]
fn slow_link_close_drops_queued_output_on_timeout_and_always_restores_terminal() -> TestResult {
    // 16 KB/s throttled link (matching GH #46 comment: 40-row quit at 16 KB/s).
    const LINK_16_KBPS: usize = 16 * 1024;
    let writer = ThrottledWriter::new(LINK_16_KBPS);
    let mut renderer = Renderer::new_with_writer(
        80,
        40,
        RendererOptions {
            use_alt_screen: true,
            hide_cursor: true,
            enable_mouse: true,
            query_capabilities: false,
        },
        Box::new(writer.clone()),
    )?;
    renderer.capabilities_mut().color = ColorSupport::TrueColor;
    renderer.set_stdout_thread_enabled(true)?;
    renderer.set_stdout_close_timeouts(Duration::from_millis(120), Duration::from_millis(200));

    // Submit a heavy 40-row colorful frame (~20+ KB -> >1.2 s at 16 KB/s) plus a
    // second coalesced frame behind it, then quit immediately.
    fill_colorful_frame(&mut renderer, "HEAVY1", 7);
    renderer.present()?;
    fill_colorful_frame(&mut renderer, "HEAVY2", 41);
    renderer.present()?;

    let close_start = Instant::now();
    let status = renderer.cleanup_with_close_status()?;
    let close_elapsed = close_start.elapsed();

    assert_eq!(
        status,
        CloseOutputStatus::DroppedQueuedAfterTimeout,
        "16 KB/s quit past max_wait must report DroppedQueuedAfterTimeout"
    );
    assert!(
        close_elapsed < Duration::from_millis(900),
        "slow-link close must abort past max_wait instead of draining whole backlog ({close_elapsed:?})"
    );

    let out = writer.snapshot_string();
    assert!(
        out.contains("\x1b[?1049l"),
        "terminal MUST leave alternate screen on slow-link quit"
    );
    assert!(
        out.contains("\x1b[?1003l\x1b[?1006l"),
        "terminal MUST disable mouse tracking on slow-link quit"
    );
    assert!(
        out.contains("\x1b[?25h"),
        "terminal MUST restore visible cursor on slow-link quit"
    );

    // Positive control: fast link drains cleanly and reports CloseOutputStatus::Drained.
    let fast_writer = ThrottledWriter::new(10 * 1024 * 1024);
    let mut fast_renderer = Renderer::new_with_writer(
        20,
        4,
        RendererOptions {
            use_alt_screen: true,
            hide_cursor: true,
            enable_mouse: true,
            query_capabilities: false,
        },
        Box::new(fast_writer.clone()),
    )?;
    fast_renderer.set_stdout_thread_enabled(true)?;
    fast_renderer
        .buffer()
        .draw_text(0, 0, "FAST_OK", Style::NONE);
    fast_renderer.present()?;
    let fast_status = fast_renderer.cleanup_with_close_status()?;
    assert_eq!(fast_status, CloseOutputStatus::Drained);
    let fast_out = fast_writer.snapshot_string();
    assert!(fast_out.contains("FAST_OK"));
    assert!(fast_out.contains("\x1b[?1049l"));
    Ok(())
}

#[test]
fn stalled_link_close_triggers_stall_timeout_and_closes_sync_output_before_restore() -> TestResult {
    // The writer accepts the first 4 KiB, then stalls on one write.
    let writer = ThrottledWriter::new(256 * 1024).with_stall_after(4_096);
    let mut renderer = Renderer::new_with_writer(
        80,
        30,
        RendererOptions {
            use_alt_screen: true,
            hide_cursor: true,
            enable_mouse: true,
            query_capabilities: false,
        },
        Box::new(writer.clone()),
    )?;
    renderer.capabilities_mut().color = ColorSupport::TrueColor;
    renderer.set_synchronized_output(Some(true));
    renderer.set_stdout_thread_enabled(true)?;
    renderer.set_stdout_close_timeouts(Duration::from_millis(80), Duration::from_secs(2));

    fill_colorful_frame(&mut renderer, "STALL", 13);
    renderer.present()?;
    // Give the worker thread a moment to enter the stalled chunk.
    thread::sleep(Duration::from_millis(30));

    let close_start = Instant::now();
    let status = renderer.cleanup_with_close_status()?;
    let close_elapsed = close_start.elapsed();
    assert!(writer.stalled_once.load(Ordering::Acquire));
    assert_eq!(status, CloseOutputStatus::DroppedQueuedAfterTimeout);
    assert!(
        close_elapsed < Duration::from_secs(2),
        "stall_timeout (80ms) must trigger well before max_wait (2s), took {close_elapsed:?}"
    );

    let out = writer.snapshot_string();
    // Synchronized output was opened (`\x1b[?2026h`); aborting mid-frame MUST close it (`\x1b[?2026l`).
    assert!(
        out.contains("\x1b[?2026h"),
        "expected sync output begin in frame"
    );
    let sync_end_pos = out
        .find("\x1b[?2026l")
        .expect("aborting a synchronized frame on close must emit sync output end before restore");
    let alt_off_pos = out
        .find("\x1b[?1049l")
        .expect("terminal must leave alt screen on stalled-link close");
    assert!(
        sync_end_pos < alt_off_pos,
        "sync output end must precede terminal restore sequences"
    );
    assert!(out.contains("\x1b[?25h"));
    Ok(())
}

#[test]
fn stdout_thread_env_toggle_and_drop_queued_stdout_work_cleanly() -> TestResult {
    assert_eq!(STDOUT_THREAD_ENV, "OTUI_STDOUT_THREAD");

    let writer = ThrottledWriter::new(32 * 1024);
    let mut renderer = Renderer::new_unmanaged_with_writer(40, 12, Box::new(writer.clone()))?;
    renderer.capabilities_mut().color = ColorSupport::TrueColor;
    renderer.set_stdout_thread_enabled(true)?;
    assert!(renderer.stdout_thread_enabled());

    // Frame 1 goes in flight; Frame 2 coalesces; drop_queued_stdout discards Frame 2.
    fill_colorful_frame(&mut renderer, "KEEP_ONE", 3);
    renderer.present()?;
    fill_colorful_frame(&mut renderer, "DROP_TWO", 9);
    renderer.present()?;
    renderer.drop_queued_stdout();
    renderer.flush_stdout_thread()?;
    let after_drop = writer.snapshot_string();
    assert!(after_drop.contains("KEEP_ONE"));
    assert!(
        !after_drop.contains("DROP_TWO"),
        "drop_queued_stdout must discard unsent coalesced frame"
    );

    // Disable stdout thread -> reclaims writer cleanly and continues synchronously.
    renderer.set_stdout_thread_enabled(false)?;
    assert!(!renderer.stdout_thread_enabled());
    renderer
        .buffer()
        .draw_text(0, 0, "BACK_TO_SYNC_OK", Style::NONE);
    renderer.present()?;
    assert!(writer.snapshot_string().contains("BACK_TO_SYNC_OK"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn real_pty_auto_enables_stdout_thread_honors_opt_out_and_restores_on_quit() -> TestResult {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::io::Read;

    const CHILD_MODE: &str = "GENESIS_CYCLE8_PTY_CHILD";
    if let Ok(mode) = std::env::var(CHILD_MODE) {
        let mut renderer = Renderer::new_with_options(
            40,
            10,
            RendererOptions {
                use_alt_screen: true,
                hide_cursor: true,
                enable_mouse: true,
                query_capabilities: false,
            },
        )?;
        let expected_enabled = mode == "default";
        assert_eq!(
            renderer.stdout_thread_enabled(),
            expected_enabled,
            "real PTY auto-enable mismatch for mode {mode}"
        );
        renderer
            .buffer()
            .draw_text(0, 0, &format!("PTY_{mode}_OK"), Style::NONE);
        renderer.present()?;
        let status = renderer.cleanup_with_close_status()?;
        assert_eq!(status, CloseOutputStatus::Drained);
        return Ok(());
    }

    let test_name = "real_pty_auto_enables_stdout_thread_honors_opt_out_and_restores_on_quit";
    for (mode, env_val) in [("default", None), ("opt_out", Some("0"))] {
        let pty = native_pty_system().openpty(PtySize {
            rows: 10,
            cols: 40,
            pixel_width: 0,
            pixel_height: 0,
        })?;
        let mut cmd = CommandBuilder::new(std::env::current_exe()?);
        cmd.args(["--exact", test_name, "--nocapture"]);
        cmd.env(CHILD_MODE, mode);
        match env_val {
            Some(v) => cmd.env(STDOUT_THREAD_ENV, v),
            None => cmd.env_remove(STDOUT_THREAD_ENV),
        }
        let mut child = pty.slave.spawn_command(cmd)?;
        drop(pty.slave);

        let mut reader = pty.master.try_clone_reader()?;
        let reader_thread = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            bytes
        });

        let status = child.wait()?;
        drop(pty.master);
        let bytes = reader_thread.join().expect("pty reader thread");
        let output = String::from_utf8_lossy(&bytes);
        assert!(
            status.success(),
            "PTY child ({mode}) failed with {status:?}\noutput: {output}"
        );
        assert!(
            output.contains(&format!("PTY_{mode}_OK")),
            "PTY child ({mode}) missing frame text"
        );
        assert!(
            output.contains("\x1b[?1049l")
                && output.contains("\x1b[?1003l\x1b[?1006l")
                && output.contains("\x1b[?25h"),
            "PTY child ({mode}) must emit full terminal restore sequences on quit"
        );
    }
    Ok(())
}

#[test]
fn fifo_control_ordering_and_reuse_clean_frames_with_verify_diff_and_replay_reset() -> TestResult {
    // 1. Strict FIFO ordering: control writes issued immediately after `present()`
    // must ALWAYS emit after that frame's bytes, never jumping ahead.
    let fifo_writer = ThrottledWriter::new(64 * 1024);
    let mut renderer = Renderer::new_unmanaged_with_writer(60, 12, Box::new(fifo_writer.clone()))?;
    renderer.set_stdout_thread_enabled(true)?;
    fill_colorful_frame(&mut renderer, "FIFO_FRAME", 5);
    renderer.present()?;
    renderer.set_title("FIFO_TITLE_AFTER_FRAME")?;
    renderer.set_cursor(3, 2, true)?;
    renderer.flush_stdout_thread()?;
    let out = fifo_writer.snapshot_string();
    let frame_pos = out
        .rfind("FIFO_FRAME")
        .expect("frame payload must be written");
    let title_pos = out
        .find("FIFO_TITLE_AFTER_FRAME")
        .expect("title control write must be written");
    let cursor_pos = out
        .rfind("\x1b[3;4H")
        .expect("cursor control write must be written");
    assert!(
        frame_pos < title_pos && title_pos < cursor_pos,
        "FIFO order broken: frame={frame_pos}, title={title_pos}, cursor={cursor_pos}"
    );

    // 2. Idle period longer than `stall_timeout` followed by a zero-byte control
    // flush must NOT falsely time out on a healthy link.
    renderer.set_stdout_close_timeouts(Duration::from_millis(40), Duration::from_secs(1));
    thread::sleep(Duration::from_millis(70));
    renderer.set_title("HEALTHY_AFTER_IDLE")?;
    let status = renderer.cleanup_with_close_status()?;
    assert_eq!(status, CloseOutputStatus::Drained);
    assert!(fifo_writer.snapshot_string().contains("HEALTHY_AFTER_IDLE"));

    // 3. `CliRenderer` with `reuse_clean_frames(true)` + `verify_frame_diff(true)`
    // while Frame 2 coalesces must not falsely fail diff verification on Frame 3.
    let reuse_writer = ThrottledWriter::new(48 * 1024);
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 60,
            height: 20,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            use_kitty_keyboard: None,
            use_mouse: false,
            ..CliRendererConfig::default()
        },
        16,
        Box::new(reuse_writer.clone()),
    )?;
    let _ = cli.filter_input(b"\x1b[1;1R");
    cli.set_reuse_clean_frames(true);
    cli.set_verify_frame_diff(true);
    cli.set_stdout_thread_enabled(true)?;

    for step in 0..2_u8 {
        cli.root().clear_children();
        for row in 0..14_i32 {
            cli.root().add(Box::new(TextRenderable::new(
                format!("reuse-{step}-{row}"),
                format!("REUSE_STEP_{step}_ROW_{row:02}_{}", "Q".repeat(30)),
                RenderableOptions {
                    left: 0,
                    top: row,
                    width: Some(58),
                    height: Some(1),
                    fg: Some(Rgba::from_rgb_u8(step.wrapping_mul(80), 200, 120)),
                    ..RenderableOptions::default()
                },
            )));
        }
        cli.render_frame()?;
    }
    assert!(cli.coalesced_frames() >= 1);
    // Clean frame while Frame 2 is still coalesced must not fail `verify_frame_diff`.
    cli.render_frame()?;
    cli.flush_stdout_thread()?;
    assert!(reuse_writer.snapshot_string().contains("REUSE_STEP_1"));

    // 4. `reset_split_footer_for_replay` must drop any stale coalesced frame so
    // it does not paint onto the cleared replay screen afterward.
    cli.root().clear_children();
    for row in 0..14_i32 {
        cli.root().add(Box::new(TextRenderable::new(
            format!("pre-reset-a-{row}"),
            format!("PRE_RESET_INFLIGHT_{row:02}_{}", "M".repeat(30)),
            RenderableOptions {
                left: 0,
                top: row,
                width: Some(58),
                height: Some(1),
                fg: Some(Rgba::from_rgb_u8(120, 40, 220)),
                ..RenderableOptions::default()
            },
        )));
    }
    cli.render_frame()?;
    cli.root().clear_children();
    cli.root().add(Box::new(TextRenderable::new(
        "stale-coalesced",
        "STALE_COALESCED_MUST_NOT_APPEAR",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(58),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));
    cli.render_frame()?;
    cli.reset_split_footer_for_replay(false)?;
    cli.flush_stdout_thread()?;
    assert!(
        !reuse_writer
            .snapshot_string()
            .contains("STALE_COALESCED_MUST_NOT_APPEAR"),
        "reset_split_footer_for_replay must discard stale coalesced frame"
    );
    Ok(())
}

#[test]
fn panicking_custom_writer_does_not_deadlock_stdout_thread_shutdown() -> TestResult {
    struct PanicOnceWriter {
        panicked: AtomicBool,
    }
    impl Write for PanicOnceWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            assert!(
                self.panicked.swap(true, Ordering::AcqRel),
                "intentional custom writer panic for deadlock control"
            );
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut renderer = Renderer::new_unmanaged_with_writer(
        20,
        4,
        Box::new(PanicOnceWriter {
            panicked: AtomicBool::new(false),
        }),
    )?;
    renderer.set_stdout_thread_enabled(true)?;
    renderer.buffer().draw_text(0, 0, "PANIC_TEST", Style::NONE);
    renderer.present()?;
    // Must return an error promptly instead of deadlocking forever.
    let flush_result = renderer.flush_stdout_thread();
    assert!(
        flush_result.is_err(),
        "panicking worker must surface an error instead of deadlocking"
    );
    let _ = renderer.cleanup_with_close_status()?;
    Ok(())
}

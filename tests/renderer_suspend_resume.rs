//! Behavioral tests for renderer-level suspend and resume.
//!
//! Verifies that a suspended `Renderer` or `CliRenderer` emits zero bytes on
//! `present()` / `render_frame()`, retains the frame drawn while suspended, and
//! repaints the entire screen after `resume()`.

#![cfg(unix)]

use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard};

use cellblit::ansi::sequences;
use cellblit::color::Rgba;
use cellblit::renderer::{Renderer, RendererOptions};
use cellblit::retained::{
    CliRenderer, CliRendererConfig, Renderable, RenderableOptions, TextRenderable,
};
use cellblit::style::Style;

/// Serialize tests in this binary because `Terminal::resume` sets a process-wide
/// pending-resume flag consumed by the next `present()` or `render_frame()`.
static SUSPEND_TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_suspend_tests() -> MutexGuard<'static, ()> {
    SUSPEND_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Clone, Default)]
struct SharedWriter {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl SharedWriter {
    fn clear(&self) {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn take(&self) -> Vec<u8> {
        let mut guard = self
            .bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let taken = std::mem::take(&mut *guard);
        drop(guard);
        taken
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const fn managed_options() -> RendererOptions {
    RendererOptions {
        use_alt_screen: true,
        hide_cursor: true,
        enable_mouse: false,
        query_capabilities: false,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    find_subslice(haystack, needle).is_some()
}

#[test]
fn renderer_suspend_suppresses_present_and_resume_repaints_full() -> io::Result<()> {
    let _lock = lock_suspend_tests();
    let width = 40_u32;
    let height = 4_u32;
    let total_cells = (width as usize) * (height as usize);
    let sink = SharedWriter::default();

    let mut renderer =
        Renderer::new_with_writer(width, height, managed_options(), Box::new(sink.clone()))?;
    sink.clear();

    // Negative control: an unsuspended renderer writes frame 1 bytes.
    renderer
        .buffer()
        .draw_text(0, 0, "BEFORE_SUSPEND", Style::fg(Rgba::WHITE));
    renderer
        .buffer()
        .draw_text(0, 1, "UNCHANGED_ROW", Style::fg(Rgba::WHITE));
    renderer.present()?;
    let before_bytes = sink.take();
    assert!(
        !before_bytes.is_empty(),
        "negative control: unsuspended Renderer must emit frame bytes"
    );
    assert!(
        contains_subslice(&before_bytes, b"BEFORE_SUSPEND"),
        "negative control: frame 1 output must contain BEFORE_SUSPEND"
    );
    assert!(
        contains_subslice(&before_bytes, b"UNCHANGED_ROW"),
        "negative control: frame 1 output must contain UNCHANGED_ROW"
    );
    assert!(!renderer.terminal().is_suspended());

    // Suspend hands the terminal back and clears captured suspend sequences.
    renderer.suspend()?;
    assert!(renderer.terminal().is_suspended());
    let suspend_bytes = sink.take();
    assert!(
        contains_subslice(&suspend_bytes, sequences::ALT_SCREEN_OFF.as_bytes()),
        "suspend must emit alternate-screen leave sequence"
    );

    // Draw frame 2 while suspended and present twice: zero bytes may be emitted.
    renderer
        .buffer()
        .draw_text(0, 0, "WHILE_SUSPENDED", Style::fg(Rgba::WHITE));
    renderer
        .buffer()
        .draw_text(0, 1, "UNCHANGED_ROW", Style::fg(Rgba::WHITE));
    renderer.present()?;
    renderer.present()?;
    let while_suspended = sink.take();
    let suspended_len = while_suspended.len();
    assert!(
        while_suspended.is_empty(),
        "suspended Renderer must emit 0 bytes across present() calls, got {suspended_len} bytes"
    );

    // Resume restores terminal modes and arms a full repaint for the next present.
    renderer.resume()?;
    assert!(!renderer.terminal().is_suspended());
    let resume_bytes = sink.take();
    assert!(
        contains_subslice(&resume_bytes, sequences::ALT_SCREEN_ON.as_bytes()),
        "resume must re-enter alternate screen"
    );
    assert!(
        !contains_subslice(&resume_bytes, b"WHILE_SUSPENDED"),
        "resume itself must only restore terminal modes, not paint frame cells"
    );

    // Present without redrawing frame 2: the held frame must repaint in full,
    // including rows identical to frame 1.
    renderer.present()?;
    let repaint_bytes = sink.take();
    assert!(
        contains_subslice(&repaint_bytes, b"WHILE_SUSPENDED"),
        "first present after resume must paint held frame WHILE_SUSPENDED"
    );
    assert!(
        contains_subslice(&repaint_bytes, b"UNCHANGED_ROW"),
        "first present after resume must repaint unchanged rows in full"
    );
    assert_eq!(
        renderer.throughput_stats().last_frame_cells,
        total_cells,
        "first present after resume must repaint every cell in the grid"
    );

    let mut vt = vt100::Parser::new(
        std::num::NonZeroU16::new(height as u16).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(width as u16).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    vt.process(&repaint_bytes);
    let screen = vt.screen().contents();
    assert!(
        screen.contains("WHILE_SUSPENDED"),
        "terminal screen after resume repaint must show WHILE_SUSPENDED, got: {screen:?}"
    );
    assert!(
        screen.contains("UNCHANGED_ROW"),
        "terminal screen after resume repaint must show UNCHANGED_ROW, got: {screen:?}"
    );
    assert!(
        !screen.contains("BEFORE_SUSPEND"),
        "terminal screen after resume repaint must not retain BEFORE_SUSPEND, got: {screen:?}"
    );

    renderer.cleanup()?;
    Ok(())
}

#[test]
fn cli_renderer_suspend_suppresses_render_and_resume_repaints_full() -> io::Result<()> {
    let _lock = lock_suspend_tests();
    let width = 40_u32;
    let height = 4_u32;
    let total_cells = (width as usize) * (height as usize);
    let sink = SharedWriter::default();

    let config = CliRendererConfig {
        width,
        height,
        background_color: Rgba::BLACK,
        use_mouse: false,
        use_kitty_keyboard: None,
        testing: true,
        ..CliRendererConfig::default()
    };
    let mut cli = CliRenderer::with_terminal_config_and_writer(config, Box::new(sink.clone()))?;
    sink.clear();

    cli.root().add(Box::new(TextRenderable::new(
        "status",
        "CLI_BEFORE",
        RenderableOptions {
            left: 0,
            top: 0,
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    )));
    cli.root().add(Box::new(TextRenderable::new(
        "static",
        "CLI_STATIC_ROW",
        RenderableOptions {
            left: 0,
            top: 1,
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    )));

    // Negative control: an unsuspended CliRenderer emits rendered text bytes.
    cli.render_frame()?;
    let before_bytes = sink.take();
    assert!(
        !before_bytes.is_empty(),
        "negative control: unsuspended CliRenderer must emit frame bytes"
    );
    assert!(
        contains_subslice(&before_bytes, b"CLI_BEFORE"),
        "negative control: initial render must contain CLI_BEFORE"
    );
    assert!(
        contains_subslice(&before_bytes, b"CLI_STATIC_ROW"),
        "negative control: initial render must contain CLI_STATIC_ROW"
    );

    // Suspend and clear the teardown sequence bytes.
    cli.suspend()?;
    let suspend_bytes = sink.take();
    assert!(
        contains_subslice(&suspend_bytes, sequences::ALT_SCREEN_OFF.as_bytes()),
        "CliRenderer::suspend must emit alternate-screen leave sequence"
    );

    // Update the text node while suspended and render: zero bytes may be emitted.
    cli.root().remove("status");
    cli.root().add(Box::new(TextRenderable::new(
        "status",
        "CLI_SUSPENDED",
        RenderableOptions {
            left: 0,
            top: 0,
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    )));
    cli.render_frame()?;
    cli.render_frame()?;
    let while_suspended = sink.take();
    let suspended_len = while_suspended.len();
    assert!(
        while_suspended.is_empty(),
        "suspended CliRenderer must emit 0 bytes on render_frame(), got {suspended_len} bytes"
    );

    // Resume and clear the mode-restore sequence bytes.
    cli.resume()?;
    let resume_bytes = sink.take();
    assert!(
        contains_subslice(&resume_bytes, sequences::ALT_SCREEN_ON.as_bytes()),
        "CliRenderer::resume must re-enter alternate screen"
    );
    assert!(
        !contains_subslice(&resume_bytes, b"CLI_SUSPENDED"),
        "CliRenderer::resume must not paint frame cells before render_frame()"
    );

    // Render after resume without mutating the tree again: full repaint must occur.
    cli.render_frame()?;
    let repaint_bytes = sink.take();
    assert!(
        contains_subslice(&repaint_bytes, b"CLI_SUSPENDED"),
        "render_frame() after resume must paint CLI_SUSPENDED"
    );
    assert!(
        contains_subslice(&repaint_bytes, b"CLI_STATIC_ROW"),
        "render_frame() after resume must repaint unchanged CLI_STATIC_ROW in full"
    );
    assert_eq!(
        cli.throughput_stats().last_frame_cells,
        total_cells,
        "render_frame() after resume must repaint every cell in the grid"
    );

    let mut vt = vt100::Parser::new(
        std::num::NonZeroU16::new(height as u16).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(width as u16).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    vt.process(&repaint_bytes);
    let screen = vt.screen().contents();
    assert!(
        screen.contains("CLI_SUSPENDED"),
        "terminal screen after resume must show CLI_SUSPENDED, got: {screen:?}"
    );
    assert!(
        screen.contains("CLI_STATIC_ROW"),
        "terminal screen after resume must show CLI_STATIC_ROW, got: {screen:?}"
    );
    assert!(
        !screen.contains("CLI_BEFORE"),
        "terminal screen after resume must not retain CLI_BEFORE, got: {screen:?}"
    );

    cli.try_destroy()?;
    Ok(())
}

#[cfg(all(unix, feature = "pty-tests"))]
#[test]
fn renderer_suspend_resume_pty_contract() -> io::Result<()> {
    use std::fs::File;
    use std::io::Read;
    use std::sync::Condvar;
    use std::thread;
    use std::time::{Duration, Instant};

    use portable_pty::{PtySize, native_pty_system};

    const SUSPEND_START: &[u8] = b"__SUSPEND_START__";
    const SUSPEND_END: &[u8] = b"__SUSPEND_END__";
    const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

    let _lock = lock_suspend_tests();
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 6,
            cols: 40,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| io::Error::other(err.to_string()))?;
    let master = pair.master;
    let pty_slave = pair.slave;
    let slave_name = master
        .tty_name()
        .ok_or_else(|| io::Error::other("PTY slave tty name unavailable"))?;
    let renderer_slave = File::options().read(true).write(true).open(&slave_name)?;
    let mut marker_slave = renderer_slave.try_clone()?;
    // Release the portable_pty slave handle so EOF arrives as soon as the
    // renderer and marker handle drop.
    drop(pty_slave);

    // Drain the master concurrently so kernel PTY output buffers never block writes.
    let mut master_reader = master
        .try_clone_reader()
        .map_err(|err| io::Error::other(err.to_string()))?;
    let capture = Arc::new((Mutex::new((Vec::<u8>::new(), false)), Condvar::new()));
    let reader_capture = Arc::clone(&capture);
    let reader_thread = thread::spawn(move || {
        let mut chunk = [0_u8; 4096];
        loop {
            match master_reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let (lock, cvar) = &*reader_capture;
                    let mut state = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    state.0.extend_from_slice(&chunk[..count]);
                    drop(state);
                    cvar.notify_all();
                }
            }
        }
        let (lock, cvar) = &*reader_capture;
        let mut state = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.1 = true;
        drop(state);
        cvar.notify_all();
    });

    let mut renderer =
        Renderer::new_with_writer(40, 6, managed_options(), Box::new(renderer_slave))?;

    // Frame 1 (negative control): unsuspended present reaches the PTY master.
    renderer
        .buffer()
        .draw_text(0, 0, "PTY_BEFORE", Style::fg(Rgba::WHITE));
    renderer
        .buffer()
        .draw_text(0, 1, "PTY_STATIC_ROW", Style::fg(Rgba::WHITE));
    renderer.present()?;

    // Suspend, bracket suspended presents with direct slave markers, then resume.
    renderer.suspend()?;
    marker_slave.write_all(SUSPEND_START)?;
    marker_slave.flush()?;

    renderer
        .buffer()
        .draw_text(0, 0, "PTY_DURING_SUSPEND", Style::fg(Rgba::WHITE));
    renderer
        .buffer()
        .draw_text(0, 1, "PTY_STATIC_ROW", Style::fg(Rgba::WHITE));
    renderer.present()?;
    renderer.present()?;

    marker_slave.write_all(SUSPEND_END)?;
    marker_slave.flush()?;

    renderer.resume()?;
    renderer.present()?;
    renderer.cleanup()?;

    // Drop every slave writer so the PTY master observes clean EOF.
    drop(renderer);
    drop(marker_slave);

    let deadline = Instant::now() + DRAIN_TIMEOUT;
    let (lock, cvar) = &*capture;
    let mut state = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    while !state.1 {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        let (next_state, wait_result) = cvar
            .wait_timeout(state, remaining)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state = next_state;
        if wait_result.timed_out() && !state.1 {
            break;
        }
    }
    let eof_reached = state.1;
    let stream = std::mem::take(&mut state.0);
    drop(state);
    drop(master);

    let captured_len = stream.len();
    assert!(
        eof_reached,
        "PTY master reader did not reach EOF within timeout (captured {captured_len} bytes)"
    );
    reader_thread
        .join()
        .map_err(|_| io::Error::other("PTY master reader thread panicked"))?;

    let start_pos = find_subslice(&stream, SUSPEND_START)
        .ok_or_else(|| io::Error::other("missing __SUSPEND_START__ marker in PTY stream"))?;
    let end_pos = find_subslice(&stream, SUSPEND_END)
        .ok_or_else(|| io::Error::other("missing __SUSPEND_END__ marker in PTY stream"))?;
    assert!(
        start_pos < end_pos,
        "suspend start marker ({start_pos}) must precede suspend end marker ({end_pos})"
    );

    let before_suspend = &stream[..start_pos];
    assert!(
        contains_subslice(before_suspend, b"PTY_BEFORE"),
        "negative control: PTY stream before suspend must contain PTY_BEFORE"
    );
    assert!(
        contains_subslice(before_suspend, sequences::ALT_SCREEN_OFF.as_bytes()),
        "suspend teardown sequence must be flushed before __SUSPEND_START__"
    );

    let during_suspend = &stream[start_pos + SUSPEND_START.len()..end_pos];
    let leaked_len = during_suspend.len();
    let leaked_preview = String::from_utf8_lossy(during_suspend);
    assert_eq!(
        during_suspend, b"",
        "expected 0 bytes between __SUSPEND_START__ and __SUSPEND_END__, got {leaked_len} bytes: {leaked_preview:?}"
    );

    let after_suspend = &stream[end_pos + SUSPEND_END.len()..];
    assert!(
        contains_subslice(after_suspend, sequences::ALT_SCREEN_ON.as_bytes()),
        "resume must re-enter alternate screen after __SUSPEND_END__"
    );
    assert!(
        contains_subslice(after_suspend, b"PTY_DURING_SUSPEND"),
        "present after resume must emit PTY_DURING_SUSPEND on the PTY"
    );
    assert!(
        contains_subslice(after_suspend, b"PTY_STATIC_ROW"),
        "present after resume must repaint PTY_STATIC_ROW in full on the PTY"
    );

    Ok(())
}

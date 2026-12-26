use super::{
    App, Config, Duration, Event, ExitReason, InputPump, InspectorData, Instant, MouseButton,
    Renderer, drain_log_queue, draw_frame, emit_nonterminal_stderr, io, is_tty,
    set_stdin_nonblocking, terminal_size,
};

#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(unix)]
static SIGWINCH_RECEIVED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
// SAFETY: The C ABI matches `sigaction`; this handler uses only a lock-free atomic store.
extern "C" fn handle_sigwinch(_: libc::c_int) {
    SIGWINCH_RECEIVED.store(true, Ordering::Release);
}

#[cfg(unix)]
fn sigwinch_handler_address(handler: extern "C" fn(libc::c_int)) -> libc::sighandler_t {
    handler as libc::sighandler_t
}

/// Watches `SIGWINCH` while an interactive session runs and restores the
/// previous signal disposition on drop.
#[cfg(unix)]
pub struct SigwinchWatcher {
    previous: Option<libc::sigaction>,
}

#[cfg(unix)]
impl SigwinchWatcher {
    /// Install a `SIGWINCH` handler that records resize signals until dropped.
    ///
    /// If installing the handler fails, the watcher degrades to a no-op.
    #[must_use]
    pub fn install() -> Self {
        SIGWINCH_RECEIVED.store(false, Ordering::Release);

        // SAFETY: `libc::sigaction` is a plain C struct for which all-zero
        // bytes are a valid initial value before fields are assigned.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = sigwinch_handler_address(handle_sigwinch);
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: `action.sa_mask` is a valid, aligned `sigset_t` on the stack.
        let empty_rc = unsafe { libc::sigemptyset(&raw mut action.sa_mask) };
        if empty_rc != 0 {
            return Self { previous: None };
        }

        // SAFETY: `libc::sigaction` is a plain C struct populated by `sigaction`.
        let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
        let install_rc = {
            // SAFETY: `handle_sigwinch` uses the C ABI and performs only a lock-free
            // atomic store; `action` and `previous` are valid stack values.
            unsafe { libc::sigaction(libc::SIGWINCH, &raw const action, &raw mut previous) }
        };
        if install_rc == 0 {
            Self {
                previous: Some(previous),
            }
        } else {
            Self { previous: None }
        }
    }

    /// Return whether `SIGWINCH` arrived since the last check and clear the flag.
    #[must_use]
    pub fn take_pending(&self) -> bool {
        self.previous.is_some() && SIGWINCH_RECEIVED.swap(false, Ordering::AcqRel)
    }
}

#[cfg(unix)]
impl Drop for SigwinchWatcher {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            // SAFETY: `previous` was populated by `libc::sigaction` during `install`
            // and remains valid to restore as the `SIGWINCH` disposition.
            let restore_rc = unsafe {
                libc::sigaction(libc::SIGWINCH, &raw const previous, std::ptr::null_mut())
            };
            if restore_rc != 0 {
                emit_nonterminal_stderr(format_args!("Failed to restore SIGWINCH disposition"));
            }
            SIGWINCH_RECEIVED.store(false, Ordering::Release);
        }
    }
}

/// No-op `SIGWINCH` watcher on platforms without POSIX resize signals.
#[cfg(not(unix))]
pub struct SigwinchWatcher;

#[cfg(not(unix))]
impl SigwinchWatcher {
    /// Create a no-op resize signal watcher.
    #[must_use]
    pub const fn install() -> Self {
        Self
    }

    /// Always returns `false` on platforms without `SIGWINCH`.
    #[must_use]
    #[allow(clippy::unused_self)]
    pub const fn take_pending(&self) -> bool {
        false
    }
}

/// Apply an interactive terminal resize if dimensions changed or a resize signal arrived.
///
/// Returns `true` when the renderer was resized and the application state was
/// notified, or `false` when the resize was skipped or failed.
pub fn apply_interactive_resize_with_signal(
    renderer: &mut Renderer,
    app: &mut App,
    last_handled_raw_size: &mut (u32, u32),
    width: u32,
    height: u32,
    resize_signaled: bool,
) -> bool {
    if !resize_signaled && *last_handled_raw_size == (width, height) {
        return false;
    }
    if let Err(error) = renderer.resize(width, height) {
        app.toast_error("Terminal resize failed");
        emit_nonterminal_stderr(format_args!("Resize error: {error}"));
        return false;
    }
    *last_handled_raw_size = (width, height);
    let (effective_width, effective_height) = renderer.size();
    app.handle_resize(effective_width, effective_height);
    true
}

#[cfg(test)]
pub fn apply_interactive_resize(
    renderer: &mut Renderer,
    app: &mut App,
    last_handled_raw_size: &mut (u32, u32),
    width: u32,
    height: u32,
) {
    apply_interactive_resize_with_signal(
        renderer,
        app,
        last_handled_raw_size,
        width,
        height,
        false,
    );
}

/// Checks that stdout is a terminal, enters raw mode through the renderer,
/// and runs the input, update and draw loop until the user quits.
///
/// Returns an error when stdout is not a terminal or terminal setup fails.
pub fn run_interactive(config: &Config) -> io::Result<()> {
    // Check for TTY
    if !is_tty() {
        eprintln!("Error: stdout is not a terminal");
        eprintln!();
        eprintln!("demo_showcase requires an interactive terminal to run.");
        eprintln!("For non-interactive use, try: demo_showcase --headless");
        std::process::exit(1);
    }

    // Watch SIGWINCH before querying the initial size so a shrink-and-restore
    // burst between startup and the first frame still triggers a repaint.
    let sigwinch = SigwinchWatcher::install();

    // Determine terminal size, fall back to 80x24.
    let (width, height) = terminal_size().unwrap_or((80, 24));

    // Create renderer with options.
    let mut renderer = Renderer::new_with_options(
        u32::from(width),
        u32::from(height),
        config.renderer_options(),
    )?;
    let mut last_handled_raw_size = (u32::from(width), u32::from(height));

    // Enable raw mode through the renderer's terminal, which must own the
    // guard for the suspend handler to restore the saved settings. The handler
    // leaves raw mode and the alternate screen on SIGTSTP and re-enters both
    // on SIGCONT, then the renderer repaints the full frame.
    renderer.enter_raw_mode()?;
    renderer.install_suspend_handler()?;

    // Set up non-blocking stdin.
    set_stdin_nonblocking()?;

    // Initialize app state.
    let mut app = App::new(config);
    if let Some(review) = app.review.as_mut() {
        let (effective_width, effective_height) = renderer.size();
        review.resize(effective_width, effective_height);
    }

    // Apply capability gating based on detected terminal capabilities, and
    // push the result into the renderer so the preset changes what is emitted.
    app.sync_capabilities(&mut renderer);

    // Initialize input pump for event handling.
    let mut input_pump = InputPump::new();

    // Main loop.
    let frame_duration = config.frame_duration();

    // Poll timeout: use shorter timeout for smoother rendering.
    let input_timeout = Duration::from_millis(1);

    while !app.should_quit {
        let frame_start = Instant::now();

        let resize_signaled = sigwinch.take_pending();
        if let Ok((observed_width, observed_height)) = terminal_size() {
            apply_interactive_resize_with_signal(
                &mut renderer,
                &mut app,
                &mut last_handled_raw_size,
                u32::from(observed_width),
                u32::from(observed_height),
                resize_signaled,
            );
        } else if resize_signaled {
            let (last_width, last_height) = last_handled_raw_size;
            apply_interactive_resize_with_signal(
                &mut renderer,
                &mut app,
                &mut last_handled_raw_size,
                last_width,
                last_height,
                true,
            );
        }

        // --- Input phase ---
        // Poll for events using the input pump.
        match input_pump.poll(input_timeout, &mut renderer) {
            Ok(events) => {
                for tagged_event in events {
                    match &tagged_event.event {
                        // Handle resize events specially - need to resize renderer
                        Event::Resize(resize) => {
                            let new_w = u32::from(resize.width);
                            let new_h = u32::from(resize.height);
                            apply_interactive_resize_with_signal(
                                &mut renderer,
                                &mut app,
                                &mut last_handled_raw_size,
                                new_w,
                                new_h,
                                true,
                            );
                        }
                        // Handle mouse events with hit testing
                        Event::Mouse(mouse) => {
                            // Only process left-button clicks
                            if !app.review_visible()
                                && mouse.button == MouseButton::Left
                                && let Some(hit_id) = renderer.hit_test(mouse.x, mouse.y)
                            {
                                let action = App::hit_to_action(hit_id, mouse.kind);
                                app.apply_action(&action);
                            }
                        }
                        // Clear held partial escape or paste bytes when focus leaves.
                        Event::FocusLost => {
                            input_pump.clear_filtered(&mut renderer);
                        }
                        // Other events processed below
                        _ => {}
                    }
                    // Process all events through normal handling
                    app.handle_event(&tagged_event.event);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                // EINTR, continue
            }
            Err(e) => {
                // Log error but continue (non-fatal).
                eprintln!("Input error: {e}");
            }
        }

        // --- Log routing phase ---
        // Drain queued log entries from OpenTUI callbacks into app.logs.
        drain_log_queue(&mut app);

        // --- Review reload phase ---
        // A review source reload runs on a worker thread; apply its result here.
        if let Some(review) = app.review.as_mut() {
            review.poll_reload();
        }

        // --- Update phase ---
        // Capture force_redraw before tick() clears it
        let needs_full_redraw = app.force_redraw;
        app.tick();

        // --- Render phase ---
        // Force full redraw if requested (Ctrl+R or resize)
        if needs_full_redraw {
            renderer.invalidate();
        }

        // Gather inspector data if debug overlay is enabled
        let inspector = if app.show_debug {
            Some(InspectorData::gather(
                renderer.stats(),
                renderer.capabilities(),
                &app,
                config.threaded,
                config.fps_cap,
            ))
        } else {
            None
        };
        draw_frame(&mut renderer, &app, inspector.as_ref());

        // --- Present ---
        renderer.present()?;

        // --- Frame pacing ---
        let elapsed = frame_start.elapsed();
        if let Some(remaining) = frame_duration.checked_sub(elapsed) {
            std::thread::sleep(remaining);
        }
    }

    // Print exit summary for deterministic termination modes
    if app.exit_reason == ExitReason::MaxFrames {
        let last_dirty_cells = renderer.stats().last_frame_cells;
        println!(
            "EXIT_OK reason=max_frames frames={} last_dirty_cells={}",
            app.frame_count, last_dirty_cells
        );
    }

    Ok(())
}

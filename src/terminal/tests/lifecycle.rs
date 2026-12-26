use std::sync::{Arc, Mutex};

#[cfg(unix)]
use super::super::suspend;
use super::super::{MODIFY_OTHER_KEYS_OFF, MouseTrackingLevel, Terminal, Write, io, sequences};

/// Every test here builds a `Terminal`, and its `cleanup` (run by `Drop`)
/// clears the process-wide signal-handler flags. The tests that set those
/// flags and read them back would see that from a parallel test, so all of
/// them take the one lock the suspend tests take.
pub(super) fn lock_handler_state() -> std::sync::MutexGuard<'static, ()> {
    #[cfg(unix)]
    let guard = suspend::lock_globals();
    #[cfg(not(unix))]
    let guard = {
        static STATE: Mutex<()> = Mutex::new(());
        STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    guard
}

/// What a [`ProbeWriter`] recorded.
#[derive(Default)]
pub(super) struct Probe {
    pub(super) output: Vec<u8>,
    /// Fail the next `write`, once. Models an EIO or EPIPE part way
    /// through a restore.
    pub(super) fail_next_write: bool,
    /// Whether the signal handlers were still armed when `flush` ran.
    #[cfg(unix)]
    pub(super) armed_at_flush: Option<bool>,
}

/// A writer that records what reached it and can fail on demand. On
/// Unix its `flush` also records whether the signal handlers are armed.
pub(super) struct ProbeWriter(pub(super) Arc<Mutex<Probe>>);

pub(super) fn probe(shared: &Arc<Mutex<Probe>>) -> std::sync::MutexGuard<'_, Probe> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Write for ProbeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = probe(&self.0);
        if state.fail_next_write {
            state.fail_next_write = false;
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "probe failure"));
        }
        state.output.extend_from_slice(buf);
        drop(state);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            let armed = suspend::is_armed() && suspend::terminate_armed();
            probe(&self.0).armed_at_flush = Some(armed);
        }
        Ok(())
    }
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_cleanup_finishes_every_restore_step_after_a_write_fails() -> TestResult {
    let _guard = lock_handler_state();
    // A dropped SSH session or a closed pty makes one write fail. Bailing
    // out there would leave mouse tracking, focus reporting, and the
    // alternate screen on, and `Drop` throws the error away, so the leak
    // would never be reported. Every step must still run, and the caller
    // must still be told.
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.hide_cursor()?;
    terminal.enable_mouse()?;
    terminal.enable_focus_reporting()?;
    terminal.enter_alt_screen()?;

    {
        let mut state = probe(&shared);
        state.output.clear();
        // Fails the first write `cleanup` makes, which is CURSOR_SHOW.
        state.fail_next_write = true;
    }

    let Err(error) = terminal.cleanup() else {
        return Err("cleanup must report the write that failed".into());
    };
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);

    let written = probe(&shared).output.clone();
    let text = String::from_utf8_lossy(&written);
    for expected in [
        sequences::MOUSE_OFF,
        sequences::FOCUS_OFF,
        sequences::ALT_SCREEN_OFF,
    ] {
        assert!(
            text.contains(expected),
            "a failed write must not stop cleanup from emitting {expected:?}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn test_cleanup_keeps_the_handlers_armed_until_the_restore_is_flushed() -> TestResult {
    // Disarming first opens a window: a SIGTERM arriving after the handlers
    // are disarmed but before the alternate screen is left writes nothing,
    // and the process dies with raw mode and mouse tracking still on. The
    // handlers may only stand down once the restore bytes have actually
    // been flushed.
    let _guard = suspend::lock_globals();
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.enable_mouse()?;
    terminal.enter_alt_screen()?;

    suspend::force_armed_for_test();
    terminal.restore_armed = true;
    terminal.cleanup()?;

    assert_eq!(
        probe(&shared).armed_at_flush,
        Some(true),
        "the handlers must still be armed while the restore is being flushed"
    );
    assert!(
        !suspend::is_armed() && !suspend::terminate_armed(),
        "a flushed restore hands ownership back, so the handlers stand down"
    );
    assert!(!terminal.restore_armed);
    Ok(())
}

#[cfg(unix)]
#[test]
fn test_cleanup_leaves_the_handlers_armed_when_the_flush_fails() -> TestResult {
    // Nothing has restored the terminal yet, so the signal handlers are the
    // only thing left that can. Standing them down here would guarantee the
    // modes are never turned off.
    let _guard = suspend::lock_globals();
    struct FailingFlush;
    impl Write for FailingFlush {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    let mut terminal = Terminal::new(FailingFlush);
    terminal.enable_mouse()?;
    suspend::force_armed_for_test();
    terminal.restore_armed = true;

    let Err(error) = terminal.cleanup() else {
        return Err("a failed flush must be reported".into());
    };
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert!(
        suspend::is_armed() && suspend::terminate_armed(),
        "an unflushed restore must leave the signal handlers in charge"
    );

    suspend::disarm();
    suspend::disarm_terminate();
    Ok(())
}

#[test]
fn test_terminal_basic() {
    let _guard = lock_handler_state();
    let terminal = Terminal::new(Vec::new());
    assert!(!terminal.alt_screen);
    assert!(!terminal.mouse_enabled);
    assert!(!terminal.mouse_enabled());
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::Off);
    assert!(!terminal.is_raw_mode());
}

#[test]
fn test_terminal_alt_screen() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.enter_alt_screen()?;
        assert!(terminal.alt_screen);
        terminal.leave_alt_screen()?;
        assert!(!terminal.alt_screen);
    }
    let rendered = String::from_utf8_lossy(&output);
    assert!(rendered.contains(sequences::ALT_SCREEN_ON));
    assert!(rendered.contains(sequences::ALT_SCREEN_OFF));
    Ok(())
}

#[test]
fn test_save_cursor_sequence() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.save_cursor()?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(
        s.starts_with("\x1b7"),
        "Output should start with save cursor sequence"
    );
    assert!(!s.starts_with("\x1b8"));
    Ok(())
}

#[test]
fn test_restore_cursor_sequence() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.restore_cursor()?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(
        s.starts_with("\x1b8"),
        "Output should start with restore cursor sequence"
    );
    assert!(!s.starts_with("\x1b7"));
    Ok(())
}

#[test]
fn test_save_restore_round_trip() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);

        // Save, move, restore pattern
        terminal.save_cursor()?;
        terminal.move_cursor(10, 5)?;
        terminal.restore_cursor()?;
    }

    let s = String::from_utf8_lossy(&output);
    let save_pos = s.find("\x1b7").ok_or("missing save sequence")?;
    let move_pos = s.find("\x1b[6;11H").ok_or("missing cursor move sequence")?;
    let restore_pos = s.find("\x1b8").ok_or("missing restore sequence")?;
    assert!(save_pos < move_pos && move_pos < restore_pos);
    Ok(())
}

#[test]
fn test_cursor_color_sequence() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        let color = crate::color::Rgba::from_rgb_u8(255, 128, 0);
        terminal.set_cursor_color(color)?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(
        s.starts_with("\x1b]12;#ff8000\x07"),
        "Output should start with cursor color sequence"
    );
    assert!(!s.contains("\x1b]12;#000000"));
    Ok(())
}

#[test]
fn test_cursor_color_reset() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.reset_cursor_color()?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(
        s.starts_with("\x1b]112\x07"),
        "Output should start with cursor color reset sequence"
    );
    assert!(!s.starts_with("\x1b]12;"));
    Ok(())
}

#[test]
fn test_set_title_basic() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.set_title("Hello World")?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(s.starts_with("\x1b]0;Hello World\x1b\\"));
    assert!(!s.contains('\x07'));
    Ok(())
}

#[test]
fn test_set_title_sanitizes_control_chars() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        // Try to inject an escape sequence via the title
        // \x1b (ESC) and \x07 (BEL) should be filtered out
        terminal.set_title("Evil\x1b[2JTitle\x07Injected")?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(
        s.contains("\x1b]0;Evil[2JTitleInjected\x1b\\"),
        "Control characters should be filtered from title"
    );
    let title_start = s.find("\x1b]0;").ok_or("missing OSC 0 prefix")? + 4;
    let title_end = s[title_start..]
        .find("\x1b\\")
        .ok_or("missing ST terminator")?
        + title_start;
    let title_content = &s[title_start..title_end];
    assert!(
        !title_content.contains('\x1b'),
        "Title should not contain ESC character"
    );
    assert!(
        !title_content.contains('\x07'),
        "Title should not contain BEL character"
    );
    Ok(())
}

#[test]
fn test_set_title_preserves_unicode() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.set_title("Hello \u{1F600} World \u{4E2D}\u{6587}")?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(s.contains("\u{1F600}"), "Emoji should be preserved");
    assert!(
        s.contains("\u{4E2D}\u{6587}"),
        "Chinese characters should be preserved"
    );
    assert!(s.starts_with("\x1b]0;Hello \u{1F600} World \u{4E2D}\u{6587}\x1b\\"));
    Ok(())
}

#[test]
fn test_set_title_filters_c1_controls() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        // \u{009B} is CSI (Control Sequence Introducer) in C1 controls
        terminal.set_title("Safe\u{009B}Title")?;
    }

    let s = String::from_utf8_lossy(&output);
    assert!(
        s.contains("\x1b]0;SafeTitle\x1b\\"),
        "C1 control char should be filtered"
    );
    assert!(!s.contains('\u{009B}'), "Output should not contain CSI");
    Ok(())
}

// ============================================================
// Desktop notifications (OSC 9 / OSC 777)
// ============================================================

#[test]
fn test_notify_writes_nothing_without_capability() -> TestResult {
    let _guard = lock_handler_state();
    // Detection runs against the real environment, so the flag is set
    // explicitly here; a terminal without it prints the sequence as text,
    // which is worse than showing no notification at all.
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.capabilities_mut().notifications = false;
        terminal.notify("", "body")?;
        terminal.notify("Build", "body")?;
    }

    // Teardown on drop writes its own bytes; what must be absent is any
    // trace of the notifications.
    let s = String::from_utf8_lossy(&output);
    assert!(
        !s.contains("\x1b]9;") && !s.contains("\x1b]777;"),
        "an unsupporting terminal must receive no notification bytes: {s:?}"
    );
    assert!(!s.contains("body"), "no notification text may be written");
    Ok(())
}

#[test]
fn test_notify_picks_the_form_from_the_title() -> TestResult {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.capabilities_mut().notifications = true;
        terminal.notify("", "Build finished")?;
    }
    assert!(
        output.starts_with(b"\x1b]9;Build finished\x1b\\"),
        "no title means the single-field OSC 9 form: {:?}",
        String::from_utf8_lossy(&output)
    );

    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.capabilities_mut().notifications = true;
        terminal.notify("Build", "finished in 3.2s")?;
    }
    assert!(
        output.starts_with(b"\x1b]777;notify;Build;finished in 3.2s\x1b\\"),
        "a title means the two-field OSC 777 form: {:?}",
        String::from_utf8_lossy(&output)
    );
    Ok(())
}

#[test]
fn test_notify_sanitizes_like_set_title() -> TestResult {
    let _guard = lock_handler_state();
    // The injection sample used by the title tests: the ESC would start a
    // clear-screen sequence and the BEL would close the OSC string early.
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.capabilities_mut().notifications = true;
        terminal.notify("Evil\x1b[2JTitle\x07Injected", "done\x1b\\\x1b]0;pwned\x07")?;
    }

    // Teardown on drop appends its own sequences, so only the notification
    // itself is compared.
    let notification = b"\x1b]777;notify;Evil [2JTitle Injected;done \\ ]0 pwned \x1b\\";
    assert!(
        output.starts_with(notification),
        "no control character from caller text may survive: {:?}",
        String::from_utf8_lossy(&output)
    );
    let emitted = String::from_utf8_lossy(&output[..notification.len()]);
    assert_eq!(
        emitted.matches('\x1b').count(),
        2,
        "only the OSC introducer and the ST terminator carry ESC"
    );
    Ok(())
}

// ============================================================
// Teardown ordering (upstream #904 / PR #905, #1112, PR #1181)
// ============================================================

/// Writer that records writes and flushes in the order they happen.
#[derive(Default)]
struct TeardownLog {
    events: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Write for TeardownLog {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.events
            .borrow_mut()
            .push(format!("write:{}", String::from_utf8_lossy(buf)));
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.events.borrow_mut().push("flush".to_string());
        Ok(())
    }
}

pub(super) fn cleanup_events() -> Vec<String> {
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let mut terminal = Terminal::new(TeardownLog {
            events: std::rc::Rc::clone(&events),
        });
        terminal.enter_alt_screen().unwrap();
        terminal.enable_mouse().unwrap();
        terminal.enable_focus_reporting().unwrap();
        terminal.enable_color_scheme_updates().unwrap();
        terminal.enable_modify_other_keys().unwrap();
        terminal.hide_cursor().unwrap();
        events.borrow_mut().clear();
        terminal.cleanup().unwrap();
    }
    events.borrow().clone()
}

pub(super) fn position_of(events: &[String], needle: &str) -> usize {
    events
        .iter()
        .position(|event| event.contains(needle))
        .unwrap_or_else(|| panic!("expected {needle:?} during cleanup, got {events:?}"))
}

#[test]
fn test_cleanup_disables_mouse_before_leaving_the_alt_screen() {
    let _guard = lock_handler_state();
    // Upstream #904: a mouse report generated after the application has
    // given the screen back is echoed into the shell as text.
    let events = cleanup_events();
    assert!(
        position_of(&events, sequences::MOUSE_OFF)
            < position_of(&events, sequences::ALT_SCREEN_OFF),
        "mouse tracking must be disabled first: {events:?}"
    );
}

#[test]
fn test_cleanup_flushes_after_every_mode_is_disabled() -> TestResult {
    let _guard = lock_handler_state();
    // The bug in upstream #904 is not only the order of the calls but the
    // order in which the bytes arrive: stdout is line buffered and frame
    // output has no newlines, so anything written and not flushed is still
    // in the buffer when cooked mode — and echo — come back. cleanup()
    // therefore ends with a flush and nothing written after it, and only
    // then drops the raw-mode guard.
    let events = cleanup_events();
    let last_flush = events
        .iter()
        .rposition(|event| event == "flush")
        .ok_or("cleanup must flush")?;
    let last_write = events
        .iter()
        .rposition(|event| event.starts_with("write:"))
        .ok_or("cleanup must write")?;
    assert!(
        last_write < last_flush,
        "no mode change may be left unflushed when raw mode is restored: {events:?}"
    );
    assert_eq!(events.last().map(String::as_str), Some("flush"));
    assert!(events.iter().any(|e| e.contains(sequences::ALT_SCREEN_OFF)));
    Ok(())
}

#[test]
fn test_cleanup_resets_modify_other_keys() {
    let _guard = lock_handler_state();
    // modifyOtherKeys is terminal state like mouse tracking: left raised,
    // it changes how the shell sees keystrokes after exit.
    let events = cleanup_events();
    assert!(
        events
            .iter()
            .any(|event| event.contains(MODIFY_OTHER_KEYS_OFF)),
        "cleanup must reset modifyOtherKeys: {events:?}"
    );
}

#[test]
fn test_cleanup_is_idempotent() -> TestResult {
    let _guard = lock_handler_state();
    // Drop runs cleanup again after an explicit call. The second pass must
    // not re-emit mode changes the terminal has already been told about.
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(TeardownLog {
        events: std::rc::Rc::clone(&events),
    });
    terminal.enable_mouse()?;
    terminal.cleanup()?;
    events.borrow_mut().clear();
    terminal.cleanup()?;

    let second = events.borrow().clone();
    assert!(
        !second
            .iter()
            .any(|event| event.contains(sequences::MOUSE_OFF)),
        "a second cleanup must not repeat mode changes: {second:?}"
    );
    Ok(())
}

#[test]
fn test_drop_restores_the_terminal() -> TestResult {
    let _guard = lock_handler_state();
    // PR #1181: restore must be guaranteed on exit, including the unwind
    // path, so an early return or a panic cannot leave mouse tracking on.
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let mut terminal = Terminal::new(TeardownLog {
            events: std::rc::Rc::clone(&events),
        });
        terminal.enable_mouse()?;
        terminal.enter_alt_screen()?;
        events.borrow_mut().clear();
    }
    let dropped = events.borrow().clone();
    assert!(
        dropped
            .iter()
            .any(|event| event.contains(sequences::MOUSE_OFF)),
        "Drop must disable mouse tracking: {dropped:?}"
    );
    assert!(
        dropped
            .iter()
            .any(|event| event.contains(sequences::ALT_SCREEN_OFF)),
        "Drop must leave the alternate screen: {dropped:?}"
    );
    Ok(())
}

#[test]
fn test_drop_restores_the_terminal_during_unwind() {
    let _guard = lock_handler_state();
    // The same guarantee while a panic is unwinding. Release builds abort
    // instead of unwinding, which is why install_panic_hook exists as
    // well; this locks the debug/unwind half.
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = std::rc::Rc::clone(&events);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut terminal = Terminal::new(TeardownLog { events: sink });
        terminal.enable_mouse().unwrap();
        panic!("simulated application panic");
    }));

    assert!(result.is_err(), "the panic must propagate");
    let dropped = events.borrow().clone();
    assert!(
        dropped
            .iter()
            .any(|event| event.contains(sequences::MOUSE_OFF)),
        "unwinding must still disable mouse tracking: {dropped:?}"
    );
}

#[test]
fn test_restore_is_armed_by_default() {
    let _guard = lock_handler_state();
    // Release builds set `panic = "abort"`, so no destructor runs on a
    // panic. With this off, a program that never called
    // `install_panic_hook` has no restore path at all and any panic
    // anywhere in the process leaves the user at a dead shell. Flipping
    // this default back to opt-in must be a deliberate act, not a
    // side effect. `tests/terminal_restore_pty.rs` proves the arming
    // itself against a real tty; nothing here can enter raw mode.
    let mut terminal = Terminal::new(Vec::new());
    assert!(terminal.auto_restore());
    terminal.set_auto_restore(false);
    assert!(
        !terminal.auto_restore(),
        "a program that means to own its own signal handling must be able \
             to say so"
    );
    terminal.set_auto_restore(true);
    assert!(terminal.auto_restore());
}

#[test]
fn test_enable_mouse_clicks_only_emits_1000_and_1006_without_motion() -> TestResult {
    let _guard = lock_handler_state();
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.set_restore_on_drop(false);

    terminal.enable_mouse_clicks_only()?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::ClicksOnly);
    assert!(terminal.mouse_enabled());
    // Re-enabling the same level is a no-op.
    terminal.enable_mouse_clicks_only()?;

    let enable_text = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    assert_eq!(enable_text, sequences::MOUSE_CLICKS_ON);
    assert!(enable_text.contains("?1000h"));
    assert!(enable_text.contains("?1006h"));
    // Negative controls: motion tracking modes must not be emitted.
    assert!(!enable_text.contains("?1003h"));
    assert!(!enable_text.contains("?1002h"));
    assert!(!enable_text.contains(sequences::MOUSE_ON));

    probe(&shared).output.clear();
    terminal.disable_mouse()?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::Off);
    assert!(!terminal.mouse_enabled());

    let disable_text = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    assert_eq!(disable_text, sequences::MOUSE_CLICKS_OFF);
    assert!(disable_text.contains("?1000l"));
    assert!(disable_text.contains("?1006l"));
    // Negative control: disabling clicks-only must not emit 1003l.
    assert!(!disable_text.contains("?1003l"));
    assert!(!disable_text.contains(sequences::MOUSE_OFF));
    Ok(())
}

#[test]
fn test_cleanup_and_drop_disable_clicks_only_mouse_tracking() -> TestResult {
    let _guard = lock_handler_state();

    // Explicit cleanup disables ClicksOnly with 1000l+1006l before leaving alt screen.
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let mut terminal = Terminal::new(TeardownLog {
            events: std::rc::Rc::clone(&events),
        });
        terminal.enter_alt_screen()?;
        terminal.enable_mouse_clicks_only()?;
        events.borrow_mut().clear();
        terminal.cleanup()?;

        let first = events.borrow().clone();
        assert!(
            position_of(&first, sequences::MOUSE_CLICKS_OFF)
                < position_of(&first, sequences::ALT_SCREEN_OFF),
            "cleanup must disable click-only mouse tracking before leaving alt screen: {first:?}"
        );
        assert!(
            !first
                .iter()
                .any(|event| event.contains(sequences::MOUSE_OFF)),
            "cleanup of ClicksOnly must not emit 1003l: {first:?}"
        );

        // Second cleanup is idempotent.
        events.borrow_mut().clear();
        terminal.cleanup()?;
        let second = events.borrow().clone();
        assert!(
            !second.iter().any(|event| {
                event.contains(sequences::MOUSE_CLICKS_OFF) || event.contains(sequences::MOUSE_OFF)
            }),
            "a second cleanup must not repeat mouse disable sequences: {second:?}"
        );
    }

    // Drop disables ClicksOnly with 1000l+1006l as well.
    let drop_events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    {
        let mut terminal = Terminal::new(TeardownLog {
            events: std::rc::Rc::clone(&drop_events),
        });
        terminal.enable_mouse_clicks_only()?;
        terminal.enter_alt_screen()?;
        drop_events.borrow_mut().clear();
    }
    let dropped = drop_events.borrow().clone();
    assert!(
        position_of(&dropped, sequences::MOUSE_CLICKS_OFF)
            < position_of(&dropped, sequences::ALT_SCREEN_OFF),
        "Drop must disable click-only mouse tracking before leaving alt screen: {dropped:?}"
    );
    assert!(
        !dropped
            .iter()
            .any(|event| event.contains(sequences::MOUSE_OFF)),
        "Drop of ClicksOnly must not emit 1003l: {dropped:?}"
    );
    Ok(())
}

#[test]
fn test_mouse_tracking_transitions_clicks_only_to_all_events_to_off() -> TestResult {
    let _guard = lock_handler_state();
    assert_eq!(MouseTrackingLevel::Off.enable_sequence(), None);
    assert_eq!(MouseTrackingLevel::Off.disable_sequence(), None);
    assert!(!MouseTrackingLevel::Off.is_enabled());
    assert_eq!(
        MouseTrackingLevel::ClicksOnly.enable_sequence(),
        Some(sequences::MOUSE_CLICKS_ON)
    );
    assert_eq!(
        MouseTrackingLevel::ClicksOnly.disable_sequence(),
        Some(sequences::MOUSE_CLICKS_OFF)
    );
    assert!(MouseTrackingLevel::ClicksOnly.is_enabled());
    assert_eq!(
        MouseTrackingLevel::AllEvents.enable_sequence(),
        Some(sequences::MOUSE_ON)
    );
    assert_eq!(
        MouseTrackingLevel::AllEvents.disable_sequence(),
        Some(sequences::MOUSE_OFF)
    );
    assert!(MouseTrackingLevel::AllEvents.is_enabled());

    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.set_restore_on_drop(false);

    // Off -> ClicksOnly
    terminal.set_mouse_tracking(MouseTrackingLevel::ClicksOnly)?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::ClicksOnly);
    assert_eq!(
        String::from_utf8_lossy(&probe(&shared).output).as_ref(),
        sequences::MOUSE_CLICKS_ON
    );

    // ClicksOnly -> AllEvents disables 1000 before enabling 1003.
    probe(&shared).output.clear();
    terminal.set_mouse_tracking(MouseTrackingLevel::AllEvents)?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::AllEvents);
    let to_all = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    assert_eq!(
        to_all,
        format!("{}{}", sequences::MOUSE_CLICKS_OFF, sequences::MOUSE_ON)
    );
    let off_pos = to_all
        .find(sequences::MOUSE_CLICKS_OFF)
        .ok_or("transition must disable ClicksOnly first")?;
    let on_pos = to_all
        .find(sequences::MOUSE_ON)
        .ok_or("transition must enable AllEvents")?;
    assert!(off_pos < on_pos);

    // AllEvents -> ClicksOnly disables 1003 before enabling 1000.
    probe(&shared).output.clear();
    terminal.set_mouse_tracking(MouseTrackingLevel::ClicksOnly)?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::ClicksOnly);
    let to_clicks = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    assert_eq!(
        to_clicks,
        format!("{}{}", sequences::MOUSE_OFF, sequences::MOUSE_CLICKS_ON)
    );

    // ClicksOnly -> Off disables 1000 without emitting 1003l.
    probe(&shared).output.clear();
    terminal.set_mouse_tracking(MouseTrackingLevel::Off)?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::Off);
    assert!(!terminal.mouse_enabled());
    let to_off = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    assert_eq!(to_off, sequences::MOUSE_CLICKS_OFF);
    assert!(!to_off.contains(sequences::MOUSE_OFF));
    Ok(())
}

#[cfg(unix)]
#[test]
fn test_explicit_suspend_and_resume_preserve_clicks_only_mouse_tracking() -> TestResult {
    let _guard = lock_handler_state();
    let shared = Arc::new(Mutex::new(Probe::default()));
    let mut terminal = Terminal::new(ProbeWriter(Arc::clone(&shared)));
    terminal.enter_alt_screen()?;
    terminal.enable_mouse_clicks_only()?;

    probe(&shared).output.clear();
    terminal.suspend()?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::ClicksOnly);
    let suspended = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    let clicks_off = suspended
        .find(sequences::MOUSE_CLICKS_OFF)
        .ok_or("suspend must disable ClicksOnly with MOUSE_CLICKS_OFF")?;
    let alt_off = suspended
        .find(sequences::ALT_SCREEN_OFF)
        .ok_or("suspend must leave alt screen")?;
    assert!(clicks_off < alt_off);
    assert!(!suspended.contains(sequences::MOUSE_OFF));
    assert!(!suspended.contains(sequences::MOUSE_ON));

    probe(&shared).output.clear();
    terminal.resume()?;
    assert_eq!(terminal.mouse_tracking(), MouseTrackingLevel::ClicksOnly);
    let resumed = String::from_utf8_lossy(&probe(&shared).output).into_owned();
    let alt_on = resumed
        .find(sequences::ALT_SCREEN_ON)
        .ok_or("resume must re-enter alt screen")?;
    let clicks_on = resumed
        .find(sequences::MOUSE_CLICKS_ON)
        .ok_or("resume must restore ClicksOnly with MOUSE_CLICKS_ON")?;
    assert!(alt_on < clicks_on);
    assert!(!resumed.contains(sequences::MOUSE_ON));
    assert!(!resumed.contains(sequences::MOUSE_OFF));

    terminal.cleanup()?;
    Ok(())
}

// Unix-only: the restore handlers need termios and signals; elsewhere

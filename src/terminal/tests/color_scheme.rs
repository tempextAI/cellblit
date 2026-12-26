#[cfg(unix)]
use super::super::RawModeGuard;
use super::super::{ColorScheme, SuspendState, Terminal, sequences};
use super::lifecycle::{cleanup_events, lock_handler_state};
use std::io;

// ============================================================

#[test]
fn test_color_scheme_subscribe_and_unsubscribe_emit_mode_2031() -> io::Result<()> {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        assert!(!terminal.color_scheme_updates_enabled());
        terminal.enable_color_scheme_updates()?;
        assert!(terminal.color_scheme_updates_enabled());
        terminal.disable_color_scheme_updates()?;
        assert!(!terminal.color_scheme_updates_enabled());
    }
    let expected = format!(
        "{}{}",
        sequences::COLOR_SCHEME_UPDATES_ON,
        sequences::COLOR_SCHEME_UPDATES_OFF
    );
    let written = String::from_utf8_lossy(&output);
    assert_eq!(
        written.get(..expected.len()),
        Some(expected.as_str()),
        "subscribe then unsubscribe must emit 2031h then 2031l: {written:?}"
    );
    Ok(())
}

#[test]
fn test_color_scheme_subscription_is_idempotent() -> io::Result<()> {
    let _guard = lock_handler_state();
    let mut output = Vec::new();
    {
        let mut terminal = Terminal::new(&mut output);
        terminal.enable_color_scheme_updates()?;
        terminal.enable_color_scheme_updates()?;
        terminal.disable_color_scheme_updates()?;
        terminal.disable_color_scheme_updates()?;
    }
    let written = String::from_utf8_lossy(&output);
    assert_eq!(
        written.matches(sequences::COLOR_SCHEME_UPDATES_ON).count(),
        1,
        "2031h must be emitted once: {written:?}"
    );
    assert_eq!(
        written.matches(sequences::COLOR_SCHEME_UPDATES_OFF).count(),
        1,
        "2031l must be emitted once: {written:?}"
    );
    Ok(())
}

#[test]
fn test_color_scheme_notification_sets_capability_and_scheme() {
    let _guard = lock_handler_state();
    // Only a terminal that implements mode 2031 sends this, so the notice
    // is itself the evidence for the capability flag. Dark is Ps=1 and
    // light is Ps=2; getting them backwards inverts every consumer palette.
    let mut terminal = Terminal::new(Vec::new());
    assert_eq!(terminal.color_scheme(), ColorScheme::Unknown);
    assert!(!terminal.capabilities().color_scheme_updates);

    let passthrough = terminal.feed_capability_input(b"\x1b[?997;1nhello");
    assert_eq!(
        passthrough, b"hello",
        "the notice must not reach the application"
    );
    assert_eq!(terminal.color_scheme(), ColorScheme::Dark);
    assert!(terminal.capabilities().color_scheme_updates);

    terminal.feed_capability_input(b"\x1b[?997;2n");
    assert_eq!(
        terminal.color_scheme(),
        ColorScheme::Light,
        "a later switch must be tracked, not only the first notice"
    );
}

#[test]
fn test_every_color_scheme_flip_requests_a_repaint() {
    let _guard = lock_handler_state();
    // A light/dark switch restyles cells the frame diff sees as unchanged,
    // so a consumer that repaints only on the first notice shows the old
    // theme's colors for the rest of the run — the failure mode mode 2031
    // exists to prevent. `Capabilities::color_scheme` mirrors the scheme,
    // so every flip changes `capabilities`, not only the first notice.
    let mut terminal = Terminal::new(Vec::new());

    terminal.feed_capability_input(b"\x1b[?997;1n");
    assert!(
        terminal.take_capabilities_changed(),
        "the first notice must ask for a repaint"
    );

    terminal.feed_capability_input(b"\x1b[?997;2n");
    assert!(
        terminal.take_capabilities_changed(),
        "dark -> light must ask for a repaint"
    );

    terminal.feed_capability_input(b"\x1b[?997;1n");
    assert!(
        terminal.take_capabilities_changed(),
        "light -> dark must ask for a repaint"
    );

    // Reporting stays once-per-change: a notice repeating the scheme
    // already in force changes nothing and must not cost a full repaint.
    terminal.feed_capability_input(b"\x1b[?997;1n");
    assert!(!terminal.take_capabilities_changed());
}

#[test]
fn test_color_scheme_notification_is_honored_without_a_subscription() {
    let _guard = lock_handler_state();
    // PR #1213: replies are honored however late they arrive. The terminal
    // may also volunteer a notice before the subscription round-trips, so
    // there is deliberately no gate that would drop it.
    let mut terminal = Terminal::new(Vec::new());
    assert!(!terminal.color_scheme_updates_enabled());
    terminal.feed_capability_input(b"\x1b[?997;2n");
    assert_eq!(terminal.color_scheme(), ColorScheme::Light);
    assert!(terminal.capabilities().color_scheme_updates);
}

#[test]
fn test_cleanup_unsubscribes_color_scheme_updates_before_flushing() -> io::Result<()> {
    let _guard = lock_handler_state();
    // Mode 2031 left set means the terminal keeps sending CSI ? 997 notices
    // to whatever owns the terminal after exit.
    let events = cleanup_events();
    let unsubscribe = events
        .iter()
        .position(|event| event.contains(sequences::COLOR_SCHEME_UPDATES_OFF))
        .ok_or_else(|| io::Error::other("cleanup must unsubscribe mode 2031"))?;
    let alt_screen_off = events
        .iter()
        .position(|event| event.contains(sequences::ALT_SCREEN_OFF))
        .ok_or_else(|| io::Error::other("cleanup must leave alternate screen"))?;
    assert!(
        unsubscribe < alt_screen_off,
        "mode 2031 must be reset before the alternate screen is left: {events:?}"
    );
    let last_flush = events
        .iter()
        .rposition(|event| event == "flush")
        .ok_or_else(|| io::Error::other("cleanup must flush"))?;
    assert!(
        unsubscribe < last_flush,
        "the unsubscribe must reach the terminal before raw mode is restored: {events:?}"
    );
    assert_eq!(events.last().map(String::as_str), Some("flush"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.contains(sequences::COLOR_SCHEME_UPDATES_OFF))
            .count(),
        1
    );
    Ok(())
}

#[test]
fn test_suspend_state_tracks_focus_and_color_scheme() -> io::Result<()> {
    let _guard = lock_handler_state();
    // The signal handler restores from this published copy, so a mode the
    // struct does not carry is a mode Ctrl+Z leaves on.
    let mut terminal = Terminal::new(Vec::new());
    assert_eq!(terminal.suspend_state(), SuspendState::default());

    terminal.enable_focus_reporting()?;
    terminal.enable_color_scheme_updates()?;
    let state = terminal.suspend_state();
    assert_eq!(
        state,
        SuspendState {
            focus: true,
            color_scheme_updates: true,
            ..SuspendState::default()
        }
    );
    assert!(state.focus, "focus reporting must be published");
    assert!(
        state.color_scheme_updates,
        "the 2031 subscription must be published"
    );

    terminal.disable_focus_reporting()?;
    terminal.disable_color_scheme_updates()?;
    assert_eq!(terminal.suspend_state(), SuspendState::default());
    Ok(())
}

#[test]
fn test_is_control_behavior() {
    let _guard = lock_handler_state();
    assert!('\u{0000}'.is_control()); // C0
    assert!('\u{001F}'.is_control()); // C0
    assert!('\u{007F}'.is_control()); // DEL
    assert!('\u{0080}'.is_control()); // C1
    assert!('\u{009F}'.is_control()); // C1
    assert!('\u{009B}'.is_control()); // CSI
    assert!(!' '.is_control());
    assert!(!'A'.is_control());
}

#[cfg(unix)]
fn open_pty() -> io::Result<(portable_pty::PtyPair, std::fs::File)> {
    use portable_pty::{PtySize, native_pty_system};

    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 1,
            cols: 1,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| io::Error::other(err.to_string()))?;
    let slave_name = pair
        .master
        .tty_name()
        .ok_or_else(|| io::Error::other("pty slave name unavailable"))?;
    let slave = std::fs::File::options()
        .read(true)
        .write(true)
        .open(slave_name)?;
    Ok((pair, slave))
}

#[cfg(unix)]
#[test]
fn exit_raw_mode_returns_the_error_when_the_terminal_cannot_be_put_back() -> io::Result<()> {
    let _guard = lock_handler_state();
    use std::os::unix::io::AsRawFd;
    let (pair, slave) = open_pty()?;
    let mut terminal = Terminal::new(Vec::new());
    terminal.set_restore_on_drop(false);

    terminal.raw_mode_guard = Some(RawModeGuard::new(&slave)?);
    assert!(terminal.is_raw_mode());
    terminal.exit_raw_mode()?;
    assert!(!terminal.is_raw_mode());

    terminal.raw_mode_guard = Some(RawModeGuard::new(&slave)?);
    // Reuse the slave's descriptor number for /dev/null, so the restore
    // meets a descriptor that is no longer a terminal. Opening the file
    // after the slave drops uses its now-lowest available descriptor.
    let slave_fd = slave.as_raw_fd();
    drop(slave);
    let null = std::fs::File::open("/dev/null")?;
    assert_eq!(null.as_raw_fd(), slave_fd);
    drop(pair);

    let Err(error) = terminal.exit_raw_mode() else {
        return Err(io::Error::other("restoring over /dev/null must fail"));
    };
    // Linux reports ENOTTY for /dev/null and macOS reports ENODEV.
    assert!(matches!(
        error.raw_os_error(),
        Some(libc::ENOTTY | libc::ENODEV)
    ));
    assert!(!terminal.is_raw_mode());
    Ok(())
}

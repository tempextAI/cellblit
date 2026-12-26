use super::*;

fn all_on() -> SuspendState {
    SuspendState {
        mouse: true,
        focus: true,
        alt_screen: true,
        modify_other_keys: true,
        kitty_keyboard: 0,
        cursor_hidden: true,
        color_scheme_updates: true,
        unicode_grapheme_mode: true,
        scroll_region: true,
    }
}

fn index_of(haystack: &[u8], needle: &str) -> Option<usize> {
    String::from_utf8_lossy(haystack).find(needle)
}

#[test]
fn test_suspend_restores_every_feature_it_turned_on() {
    // Anything left on at suspend time is a mode the shell inherits.
    let bytes = suspend_sequence(all_on());
    for expected in [
        sequences::MOUSE_OFF,
        sequences::FOCUS_OFF,
        sequences::COLOR_SCHEME_UPDATES_OFF,
        sequences::UNICODE_GRAPHEME_OFF,
        MODIFY_OTHER_KEYS_OFF,
        sequences::CURSOR_SHOW,
        sequences::ALT_SCREEN_OFF,
        SCROLL_REGION_RESET,
    ] {
        assert!(
            String::from_utf8_lossy(&bytes).contains(expected),
            "suspend must emit {expected:?}"
        );
    }
}

#[test]
fn test_suspend_emits_nothing_when_no_feature_is_on() {
    // An application that never enabled these modes must not have them
    // disabled on its behalf; that would clobber the user's own settings.
    assert!(
        suspend_sequence(SuspendState::default()).is_empty(),
        "expected empty, got {:?}",
        suspend_sequence(SuspendState::default())
    );
    assert!(
        resume_sequence(SuspendState::default()).is_empty(),
        "expected empty, got {:?}",
        resume_sequence(SuspendState::default())
    );
}

#[test]
fn test_resume_reverses_focus_and_color_scheme_too() {
    // Exact reverse order, for the same reason as mouse tracking: nothing
    // may report while the shell still owns the screen.
    let bytes = resume_sequence(all_on());
    let alt = index_of(&bytes, sequences::ALT_SCREEN_ON);
    let focus = index_of(&bytes, sequences::FOCUS_ON);
    let scheme = index_of(&bytes, sequences::COLOR_SCHEME_UPDATES_ON);
    assert!(
        alt.zip(focus).is_some_and(|(a, b)| a < b),
        "the alternate screen must be restored before focus reporting: alt={alt:?} focus={focus:?}"
    );
    assert!(
        alt.zip(scheme).is_some_and(|(a, b)| a < b),
        "the alternate screen must be restored before mode 2031: alt={alt:?} scheme={scheme:?}"
    );
}

#[test]
fn test_terminate_restores_the_same_state_a_suspend_would() -> Result<(), &'static str> {
    // An external `kill -INT` or `kill -TERM` never reaches the
    // application's quit path, so the handler owes the terminal exactly
    // what a suspend owes it: every mode that makes the terminal send
    // something off first, the alternate screen last.
    let _guard = lock_globals();
    publish(all_on());
    ARMED.store(true, Ordering::Release);
    TERMINATE_ARMED.store(true, Ordering::Release);

    let result = terminate_sequence();

    ARMED.store(false, Ordering::Release);
    TERMINATE_ARMED.store(false, Ordering::Release);
    publish(SuspendState::default());

    let buf = result.ok_or("an armed handler must restore the terminal")?;
    let bytes = buf.as_slice();
    assert_eq!(bytes, suspend_sequence(all_on()));
    let mouse_off = index_of(bytes, sequences::MOUSE_OFF);
    let alt_off = index_of(bytes, sequences::ALT_SCREEN_OFF);
    assert_eq!(mouse_off, Some(0));
    assert!(
        mouse_off.zip(alt_off).is_some_and(|(a, b)| a < b),
        "mouse tracking must be disabled before the alternate screen is left: mouse={mouse_off:?} alt={alt_off:?}"
    );
    Ok(())
}

#[test]
fn test_terminate_writes_nothing_once_cleanup_owns_the_restore() {
    // After `disarm` the terminal has already been restored by ordinary
    // cleanup. A second set of mode-off bytes — including a second
    // alternate-screen exit — would land on the shell's screen.
    let _guard = lock_globals();
    publish(all_on());
    TERMINATE_ARMED.store(true, Ordering::Release);
    ARMED.store(false, Ordering::Release);
    assert!(terminate_sequence().is_none());

    // And nothing is written when the handlers were never installed.
    ARMED.store(true, Ordering::Release);
    TERMINATE_ARMED.store(false, Ordering::Release);
    assert!(terminate_sequence().is_none());

    ARMED.store(false, Ordering::Release);
    publish(SuspendState::default());
}

#[test]
fn test_terminate_arm_and_disarm_track_installation() {
    // `disarm_terminate` must put the default disposition back so a later
    // signal kills the process as usual.
    let _guard = lock_globals();
    assert!(!terminate_armed());
    arm_terminate(Claim::Always);
    assert!(terminate_armed());
    disarm_terminate();
    assert!(!terminate_armed());
}

#[test]
fn test_a_polite_claim_leaves_a_handler_the_program_installed() {
    // Arming happens on its own now, from `Terminal::enter_raw_mode`. A
    // program that installed its own SIGTERM handler before entering raw
    // mode meant to own SIGTERM; taking it away would swap its shutdown
    // path for ours. `terminate_armed` must stay false so the handler is
    // not merely installed-and-idle but never installed at all.
    extern "C" fn program_handler(_: libc::c_int) {}

    let _guard = lock_globals();
    assert!(!terminate_armed());
    // SAFETY: installing and then removing a trivial handler in the test
    // binary; SIGTERM is not raised anywhere in this suite.
    let previous = unsafe { libc::signal(libc::SIGTERM, handler_address(program_handler)) };

    arm_terminate(Claim::IfUnclaimed);
    assert!(
        !terminate_armed(),
        "arming by default must not take a signal the program already handles"
    );

    // And an explicit `install_terminate_handler` still gets what it asked
    // for: the program named the handler, so it wins.
    arm_terminate(Claim::Always);
    assert!(terminate_armed());

    disarm_terminate();
    // SAFETY: restoring the disposition this test found in place.
    unsafe {
        libc::signal(libc::SIGTERM, previous);
    }
}

#[test]
fn test_register_resume_handler_cannot_replace_the_armed_one() {
    // The failure this guards: `register_resume_handler` is public and
    // `Once`-guarded, so a first call landing after the terminal armed used
    // to overwrite the SIGCONT handler that re-enters raw mode with one
    // that only sets a repaint flag. Ctrl+Z then `fg` came back to a cooked
    // terminal. It was enforced by a `debug_assert!` on install order,
    // which release builds compile out; the ownership flag cannot be
    // compiled out.
    extern "C" fn weaker_handler(_: libc::c_int) {}

    let _guard = lock_globals();
    let previous = set_sigcont_owner_for_test(true);
    assert!(
        !install_sigcont_unless_owned(handler_address(weaker_handler)),
        "the weaker SIGCONT handler must not replace the terminal's"
    );
    set_sigcont_owner_for_test(previous);
}

/// Every combination of the eight flags.
fn all_states() -> impl Iterator<Item = SuspendState> {
    (0u16..256).map(|bits| SuspendState {
        mouse: bits & 1 != 0,
        focus: bits & 2 != 0,
        alt_screen: bits & 4 != 0,
        modify_other_keys: bits & 8 != 0,
        kitty_keyboard: 0,
        cursor_hidden: bits & 16 != 0,
        color_scheme_updates: bits & 32 != 0,
        unicode_grapheme_mode: bits & 128 != 0,
        scroll_region: bits & 64 != 0,
    })
}

/// The suspend sequence as it was built before the handlers moved to a
/// stack buffer: a heap `Vec`, grown one constant at a time.
///
/// Kept here, in the tests only, as the reference the handler path must
/// still match byte for byte.
fn suspend_reference(state: SuspendState) -> Vec<u8> {
    let mut bytes = Vec::new();
    if state.mouse {
        bytes.extend_from_slice(sequences::MOUSE_OFF.as_bytes());
    }
    if state.focus {
        bytes.extend_from_slice(sequences::FOCUS_OFF.as_bytes());
    }
    if state.color_scheme_updates {
        bytes.extend_from_slice(sequences::COLOR_SCHEME_UPDATES_OFF.as_bytes());
    }
    if state.unicode_grapheme_mode {
        bytes.extend_from_slice(sequences::UNICODE_GRAPHEME_OFF.as_bytes());
    }
    if state.modify_other_keys {
        bytes.extend_from_slice(MODIFY_OTHER_KEYS_OFF.as_bytes());
    }
    if state.cursor_hidden {
        bytes.extend_from_slice(sequences::CURSOR_SHOW.as_bytes());
    }
    if state.alt_screen {
        bytes.extend_from_slice(sequences::ALT_SCREEN_OFF.as_bytes());
    }
    if state.scroll_region {
        bytes.extend_from_slice(b"\x1b7\x1b[r\x1b8");
    }
    bytes
}

/// The resume sequence as it was built before the move to a stack buffer.
fn resume_reference(state: SuspendState) -> Vec<u8> {
    let mut bytes = Vec::new();
    if state.alt_screen {
        bytes.extend_from_slice(sequences::ALT_SCREEN_ON.as_bytes());
    }
    if state.cursor_hidden {
        bytes.extend_from_slice(sequences::CURSOR_HIDE.as_bytes());
    }
    if state.modify_other_keys {
        bytes.extend_from_slice(MODIFY_OTHER_KEYS_ON.as_bytes());
    }
    if state.color_scheme_updates {
        bytes.extend_from_slice(sequences::COLOR_SCHEME_UPDATES_ON.as_bytes());
    }
    if state.unicode_grapheme_mode {
        bytes.extend_from_slice(sequences::UNICODE_GRAPHEME_ON.as_bytes());
    }
    if state.focus {
        bytes.extend_from_slice(sequences::FOCUS_ON.as_bytes());
    }
    if state.mouse {
        bytes.extend_from_slice(sequences::MOUSE_ON.as_bytes());
    }
    bytes
}

#[test]
fn test_handler_buffer_matches_the_heap_built_sequence() {
    // The handlers stopped building their output on the heap because
    // `malloc` is not async-signal-safe and re-entering it from a handler
    // deadlocks the process. What the terminal receives must not have
    // changed: same bytes, same order, for every combination of modes.
    for state in all_states() {
        assert_eq!(
            suspend_bytes(state).as_slice(),
            suspend_reference(state),
            "suspend bytes changed for {state:?}"
        );
        assert_eq!(
            resume_bytes(state).as_slice(),
            resume_reference(state),
            "resume bytes changed for {state:?}"
        );
    }
}

#[test]
fn test_the_stack_buffer_holds_every_sequence_whole() {
    // `SequenceBuf::push` drops bytes rather than panicking when it runs
    // out of room, because a panic in a signal handler is worse than a
    // short write. That trade is only safe while the buffer cannot
    // overflow: a truncated sequence would leave a mode switched on.
    for state in all_states() {
        assert_eq!(
            suspend_bytes(state).len,
            suspend_reference(state).len(),
            "suspend sequence truncated for {state:?}"
        );
        assert_eq!(
            resume_bytes(state).len,
            resume_reference(state).len(),
            "resume sequence truncated for {state:?}"
        );
    }
}

#[test]
fn test_published_state_round_trips() {
    // The handler cannot read the Terminal struct, so it works from this
    // published copy; a stale copy would leave a mode enabled.
    let _guard = lock_globals();
    let state = SuspendState {
        mouse: true,
        focus: true,
        alt_screen: false,
        modify_other_keys: true,
        kitty_keyboard: 5,
        cursor_hidden: false,
        color_scheme_updates: true,
        unicode_grapheme_mode: true,
        scroll_region: true,
    };
    publish(state);
    assert_eq!(current(), state);
    publish(SuspendState::default());
    assert_eq!(current(), SuspendState::default());
}

#[test]
fn test_suspend_and_resume_clicks_only_mouse_tracking() -> Result<(), &'static str> {
    let state = all_on();
    let suspended = suspend_sequence_with_mouse(state, MouseTrackingLevel::ClicksOnly);
    let suspended_text = String::from_utf8_lossy(&suspended);
    let clicks_off = index_of(&suspended, sequences::MOUSE_CLICKS_OFF)
        .ok_or("suspend must emit MOUSE_CLICKS_OFF for ClicksOnly")?;
    let alt_off =
        index_of(&suspended, sequences::ALT_SCREEN_OFF).ok_or("suspend must leave alt screen")?;
    assert_eq!(clicks_off, 0);
    assert!(clicks_off < alt_off);
    assert!(!suspended_text.contains(sequences::MOUSE_OFF));
    assert!(!suspended_text.contains(sequences::MOUSE_CLICKS_ON));
    assert_eq!(
        suspended.len(),
        suspend_reference(state).len() - sequences::MOUSE_OFF.len()
            + sequences::MOUSE_CLICKS_OFF.len(),
        "ClicksOnly suspend sequence must not be truncated"
    );

    let resumed = resume_sequence_with_mouse(state, MouseTrackingLevel::ClicksOnly);
    let resumed_text = String::from_utf8_lossy(&resumed);
    let alt_on =
        index_of(&resumed, sequences::ALT_SCREEN_ON).ok_or("resume must re-enter alt screen")?;
    let clicks_on = index_of(&resumed, sequences::MOUSE_CLICKS_ON)
        .ok_or("resume must emit MOUSE_CLICKS_ON for ClicksOnly")?;
    assert!(alt_on < clicks_on);
    assert!(!resumed_text.contains(sequences::MOUSE_ON));
    assert!(!resumed_text.contains(sequences::MOUSE_CLICKS_OFF));
    assert_eq!(
        resumed.len(),
        resume_reference(state).len() - sequences::MOUSE_ON.len()
            + sequences::MOUSE_CLICKS_ON.len(),
        "ClicksOnly resume sequence must not be truncated"
    );

    // Negative control: Off emits no mouse sequences in either direction.
    assert_eq!(
        suspend_sequence_with_mouse(SuspendState::default(), MouseTrackingLevel::Off),
        [] as [u8; 0]
    );
    assert_eq!(
        resume_sequence_with_mouse(SuspendState::default(), MouseTrackingLevel::Off),
        [] as [u8; 0]
    );
    Ok(())
}

#[test]
fn test_terminate_and_published_state_preserve_clicks_only_mouse_tracking()
-> Result<(), &'static str> {
    let _guard = lock_globals();
    let initial = SuspendState {
        mouse: true,
        alt_screen: true,
        ..SuspendState::default()
    };
    publish_mouse_tracking(MouseTrackingLevel::ClicksOnly);
    publish(initial);
    assert_eq!(current_mouse_tracking(), MouseTrackingLevel::ClicksOnly);

    // Publishing another mode change while mouse stays enabled must preserve ClicksOnly.
    publish(SuspendState {
        focus: true,
        ..initial
    });
    assert_eq!(current_mouse_tracking(), MouseTrackingLevel::ClicksOnly);

    ARMED.store(true, Ordering::Release);
    TERMINATE_ARMED.store(true, Ordering::Release);
    let result = terminate_sequence();

    ARMED.store(false, Ordering::Release);
    TERMINATE_ARMED.store(false, Ordering::Release);
    publish(SuspendState::default());
    assert_eq!(current_mouse_tracking(), MouseTrackingLevel::Off);

    let buf = result.ok_or("armed terminate handler must emit restore bytes")?;
    let bytes = buf.as_slice();
    let text = String::from_utf8_lossy(bytes);
    let clicks_off =
        index_of(bytes, sequences::MOUSE_CLICKS_OFF).ok_or("terminate must emit 1000l+1006l")?;
    let alt_off =
        index_of(bytes, sequences::ALT_SCREEN_OFF).ok_or("terminate must leave alt screen")?;
    assert_eq!(clicks_off, 0);
    assert!(clicks_off < alt_off);
    assert!(!text.contains(sequences::MOUSE_OFF));
    assert!(!text.contains("?1003l"));
    Ok(())
}

#[test]
fn test_resume_handler_preserves_thread_errno() {
    let _guard = lock_globals();
    let prev_armed = ARMED.swap(true, Ordering::AcqRel);
    let prev_fd = TTY_FD.swap(999_999, Ordering::AcqRel);
    let mut dummy = unsafe { std::mem::zeroed::<libc::termios>() };
    let prev_cooked = COOKED_TERMIOS.swap(&raw mut dummy, Ordering::AcqRel);
    let prev_sig = unsafe { libc::signal(libc::SIGTSTP, libc::SIG_DFL) };

    // Set errno to a known sentinel before invoking resume_handler, whose
    // `tcsetattr(999_999, ...)` fails with EBADF and would clobber errno
    // without an async-signal-safe save/restore guard.
    set_errno_for_test(libc::ENOENT);
    resume_handler(libc::SIGCONT);
    let after = get_errno_for_test();

    unsafe {
        libc::signal(libc::SIGTSTP, prev_sig);
    }
    COOKED_TERMIOS.store(prev_cooked, Ordering::Release);
    TTY_FD.store(prev_fd, Ordering::Release);
    ARMED.store(prev_armed, Ordering::Release);

    assert_eq!(
        after,
        libc::ENOENT,
        "resume_handler must preserve thread errno across syscalls"
    );
}

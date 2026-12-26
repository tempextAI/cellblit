use super::*;
#[test]
fn clean_shell_after_normal_exit() {
    // Upstream #904 / PR #905. `cleanup` must flush the mode-disabling bytes
    // itself. Stdout is line buffered and control sequences carry no newline,
    // so without that flush the bytes would sit in the buffer until process
    // exit — that is, until after the unbuffered PROBE_CLEANUP_DONE marker,
    // and after cooked mode (with echo) had already come back.
    let mut session = ProbeSession::start(&["--mode", "exit"]);
    let ready = session.wait_for(b"PROBE_READY exit");

    // The setup itself must be on the wire before the fixture reports ready.
    session.expect_at_or_after(sequences::ALT_SCREEN_ON.as_bytes(), 0, "setup");
    session.expect_at_or_after(sequences::MOUSE_ON.as_bytes(), 0, "setup");

    session.send(b"q");
    let done = session.wait_for_from(b"PROBE_CLEANUP_DONE", ready);
    let status = session.wait_exit();
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );

    let mouse_off = assert_teardown_order(&session, ready, "normal exit");
    assert!(
        mouse_off < done,
        "cleanup must flush the mode-disabling bytes before it returns; \
         they arrived after PROBE_CLEANUP_DONE, which is the unflushed-buffer \
         failure of upstream #904"
    );
    // The fixture never sets a terminal background, so exit must leave the
    // one the user chose (upstream PR #1548).
    let bg_reset = sequences::TERMINAL_BG_COLOR_RESET.as_bytes();
    assert!(
        !session
            .captured()
            .windows(bg_reset.len())
            .any(|window| window == bg_reset),
        "normal exit sent OSC 111 although the fixture never set a background"
    );
    session.expect_at_or_after(sequences::RESET.as_bytes(), ready, "normal exit");
}

#[test]
fn clean_shell_after_ctrl_c() {
    // Raw mode clears ISIG, so Ctrl+C reaches a TUI as the byte 0x03 rather
    // than as SIGINT: the application's own quit path is the restore path, and
    // it has to leave the terminal exactly as a normal exit does.
    let mut session = ProbeSession::start(&["--mode", "exit"]);
    let ready = session.wait_for(b"PROBE_READY exit");

    session.send(&[0x03]);
    let quit = session.wait_for_from(b"PROBE_QUIT reason=ctrl_c", ready);
    let done = session.wait_for_from(b"PROBE_CLEANUP_DONE", quit);
    let status = session.wait_exit();
    assert!(
        status.success(),
        "fixture exited unsuccessfully after Ctrl+C: {status:?}"
    );

    let mouse_off = assert_teardown_order(&session, quit, "ctrl+c exit");
    assert!(
        mouse_off < done,
        "cleanup must flush the mode-disabling bytes before it returns"
    );
}

#[test]
fn suspend_and_resume_restores_and_rearms_the_terminal() {
    // Upstream #906 / PR #907. SIGTSTP is delivered to the PTY child, never
    // raised here: raising it would stop the test runner. The handler must
    // hand the terminal back before the process stops, and SIGCONT must put
    // the application's modes back.
    //
    // The fixture also calls `register_resume_handler` *after* arming the
    // terminal, which is the install order that used to lose the raw-mode
    // re-entry: the renderer's SIGCONT handler only sets a repaint flag, and it
    // replaced the terminal's. The rule was carried by a `debug_assert!`, which
    // release builds compile out. If that ever regresses, the alternate screen
    // never comes back below.
    let mut session = ProbeSession::start(&["--mode", "exit"]);
    let ready = session.wait_for(b"PROBE_READY exit");

    session.signal(libc::SIGTSTP);
    let alt_off = session.wait_for_from(sequences::ALT_SCREEN_OFF.as_bytes(), ready);
    assert_teardown_order(&session, ready, "suspend");

    // The handler restores the terminal and then re-raises SIGTSTP with the
    // default disposition, so the process is stopped by the time the teardown
    // bytes have been written.
    let state = session.process_state();
    assert!(
        state.starts_with('T'),
        "the fixture should be stopped after its suspend handler re-raised \
         SIGTSTP; ps reported state {state:?}"
    );

    session.signal(libc::SIGCONT);
    let alt_on = session.wait_for_from(sequences::ALT_SCREEN_ON.as_bytes(), alt_off);
    let cursor_hide =
        session.expect_at_or_after(sequences::CURSOR_HIDE.as_bytes(), alt_on, "resume");
    let modify_on =
        session.expect_at_or_after(MODIFY_OTHER_KEYS_ON.as_bytes(), cursor_hide, "resume");
    let mouse_on = session.wait_for_from(sequences::MOUSE_ON.as_bytes(), modify_on);
    assert!(
        alt_on < mouse_on,
        "the alternate screen must be back before mouse tracking resumes, or \
         the shell's screen sees the reports"
    );

    // A second cycle proves the resume handler re-installed the stop handler
    // that the first suspend reset to SIG_DFL before re-raising. Without that,
    // this SIGTSTP would stop the process with no teardown at all.
    session.signal(libc::SIGTSTP);
    let second_alt_off = session.wait_for_from(sequences::ALT_SCREEN_OFF.as_bytes(), mouse_on);
    assert_teardown_order(&session, mouse_on, "second suspend");
    session.signal(libc::SIGCONT);
    session.wait_for_from(sequences::ALT_SCREEN_ON.as_bytes(), second_alt_off);

    // The application is still alive and still owns the terminal.
    session.send(b"q");
    session.wait_for_from(b"PROBE_CLEANUP_DONE", second_alt_off);
    let status = session.wait_exit();
    assert!(
        status.success(),
        "fixture exited unsuccessfully after suspend and resume: {status:?}"
    );
}

#[test]
fn sigint_restores_the_terminal_and_keeps_the_wait_status() {
    // 128 + SIGINT(2) = the 130 a shell reports for an interrupted program.
    let status = terminate_leaves_a_clean_stream(libc::SIGINT);
    assert_eq!(
        status.signal(),
        Some(libc::SIGINT),
        "handler must re-raise SIGINT with default disposition; got {status:?}"
    );
    assert_eq!(
        status.code(),
        None,
        "handler must not turn SIGINT into an ordinary exit code; got {status:?}"
    );
}

#[test]
fn sigterm_restores_the_terminal_and_keeps_the_wait_status() {
    let status = terminate_leaves_a_clean_stream(libc::SIGTERM);
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "handler must re-raise SIGTERM with default disposition; got {status:?}"
    );
    assert_eq!(
        status.code(),
        None,
        "handler must not turn SIGTERM into an ordinary exit code; got {status:?}"
    );
}

#[test]
fn panic_restores_the_terminal() {
    // Upstream PR #1181 / #1112. The fixture leaks its Terminal before
    // panicking, so no destructor can restore anything and the panic hook is
    // the only remaining path — which is the situation a release build is
    // always in, since `panic = "abort"` means Drop never runs. This test
    // binary unwinds, so what it proves is that the hook restores the terminal
    // without help from Drop, and does so before the panic message is printed.
    let mut session = ProbeSession::start(&["--mode", "panic"]);
    let ready = session.wait_for(b"PROBE_READY panic");

    session.send(b"p");
    session.wait_for_from(b"PROBE_PANIC_NOW", ready);
    let panicked = session.wait_for_from(b"panicked", ready);

    let mouse_off = assert_teardown_order(&session, ready, "panic");
    assert!(
        mouse_off < panicked,
        "the panic hook must restore the terminal before the panic message is \
         printed, so the message lands on a usable screen"
    );

    let status = session.wait_exit();
    assert!(
        !status.success(),
        "a panicking fixture must not report success: {status:?}"
    );
}

#[test]
fn panic_restores_the_terminal_with_nothing_installed_by_hand() {
    // The default matters more than the opt-in does. Release builds set
    // `panic = "abort"`, so no destructor runs on a panic; a program that never
    // called `install_panic_hook` used to have no restore path at all, and any
    // panic anywhere in the process left the user at a shell with echo off and
    // mouse reports printing as text. `enter_raw_mode` now arms the restore
    // paths itself, and this fixture calls no `install_*` method at all: every
    // teardown byte below was produced by something the program never asked
    // for.
    let mut session = ProbeSession::start(&["--mode", "default"]);
    let ready = session.wait_for(b"PROBE_READY default");

    session.send(b"p");
    session.wait_for_from(b"PROBE_PANIC_NOW", ready);
    let panicked = session.wait_for_from(b"panicked", ready);

    let mouse_off = assert_teardown_order(&session, ready, "default panic");
    assert!(
        mouse_off < panicked,
        "the terminal must be restored before the panic message is printed, so \
         the message lands on a usable screen"
    );

    let status = session.wait_exit();
    assert!(
        !status.success(),
        "a panicking fixture must not report success: {status:?}"
    );
}

#[test]
fn sigterm_restores_the_terminal_with_nothing_installed_by_hand() {
    // The other half of the default: an external `kill -TERM` never reaches the
    // application's quit path, and the fixture installed no handler for it. The
    // wait status still has to be the one the signal produces on its own, or
    // arming by default would quietly break every script testing for 128+15.
    let mut session = ProbeSession::start(&["--mode", "default"]);
    let ready = session.wait_for(b"PROBE_READY default");

    session.signal(libc::SIGTERM);
    session.wait_for_from(sequences::ALT_SCREEN_OFF.as_bytes(), ready);
    assert_teardown_order(&session, ready, "default terminate");

    let status = session.wait_exit();
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "the handler must re-raise with the default disposition, so a program \
         that never asked for it cannot tell the difference in its exit status. \
         got {status:?}"
    );
}

#[test]
fn probe_replies_never_reach_the_application() {
    // Upstream #1034. A capability reply that reaches the application also
    // reaches the shell after teardown, where zsh runs it as a command. The
    // reply must be consumed and applied; ordinary keystrokes in the same
    // stream must pass through untouched.
    let mut session = ProbeSession::start(&["--mode", "probe"]);
    let ready = session.wait_for(b"PROBE_READY probe");
    session.expect_at_or_after(all_queries().as_bytes(), 0, "capability queries");
    let captured = session.captured();
    assert!(
        find_from(&captured, b"PROBE_SIXEL_BEFORE=false", 0).is_some(),
        "sixel must start out unsupported so the DA1 reply is what turns it on: {}",
        readable(&captured)
    );

    // A DA1 reply advertising sixel (parameter 4), then real typing in a
    // separate read, so the two are not merged into one chunk by accident.
    session.send(b"\x1b[?62;4c");
    session.send(b"abq");

    let hex_at = session.wait_for_from(b"PROBE_APP_INPUT_HEX=", ready);
    session.wait_for_from(b"PROBE_CLEANUP_DONE", hex_at);
    let status = session.wait_exit();
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );

    let captured = session.captured();
    let app_input = marker_value(&captured, b"PROBE_APP_INPUT_HEX=", hex_at);
    assert_eq!(
        app_input, "616271",
        "the application must receive exactly the typed bytes `abq`; got {app_input}"
    );
    assert_eq!(
        marker_value(&captured, b"PROBE_SIXEL_AFTER=", ready),
        "true",
        "the DA1 reply must be applied, not merely dropped"
    );
    assert_eq!(
        marker_value(&captured, b"PROBE_CAPS_CHANGED=", ready),
        "true",
        "a capability change from a probe reply must be reported so the \
         renderer can repaint (upstream PR #877)"
    );
}

#[test]
fn recorded_ctrl_c_session_replays_against_a_fresh_child() -> Result<(), serde_json::Error> {
    // The same scenario as `clean_shell_after_ctrl_c`, driven once through the
    // recorder and then replayed into a second child from the stored
    // recording. What this proves is that a PTY scenario can be captured as
    // data — input bytes, a resize, and named checkpoints — carried across a
    // round trip through its stored form, and re-run against a fresh process
    // with the same assertions holding. Ported design, not code, from upstream
    // anomalyco/opentui PR #1176.
    let mut live = ProbeSession::start(&["--mode", "exit"]);
    let recorded = {
        let mut recorder = Recorder::new(&mut live, "terminal_restore_probe --mode exit");
        recorder.wait_for(b"PROBE_READY exit");
        recorder.checkpoint("ready");
        recorder.resize(120, 40);
        recorder.send(&[0x03]);
        recorder.wait_for(b"PROBE_QUIT reason=ctrl_c");
        recorder.checkpoint("quit");
        recorder.wait_for(b"PROBE_CLEANUP_DONE");
        recorder.checkpoint("cleanup_done");
        recorder.finish()
    };
    let status = live.wait_exit();
    assert!(
        status.success(),
        "the recorded run must itself be a passing scenario: {status:?}"
    );

    // A recording that cannot survive being stored is a builder, not a
    // recording.
    let stored = recorded.to_json()?;
    let session = Session::from_json(&stored)?;
    assert_eq!(session, recorded, "the stored recording must round trip");

    let mut fresh = ProbeSession::start(&["--mode", "exit"]);
    let replayed = replay(&session, &mut fresh);
    let status = fresh.wait_exit();
    assert!(
        status.success(),
        "the replayed session exited unsuccessfully: {status:?}"
    );

    let ready = replayed.checkpoint("ready");
    let quit = replayed.checkpoint("quit");
    let done = replayed.checkpoint("cleanup_done");
    assert!(
        ready < quit && quit < done,
        "replay checkpoints must be reached in the recorded order: \
         ready={ready} quit={quit} cleanup_done={done}"
    );
    let mouse_off = assert_teardown_order(&fresh, ready, "recorded ctrl+c replay");
    assert!(
        mouse_off < done,
        "cleanup must flush the mode-disabling bytes before it returns"
    );

    // The exported skeleton is the recorder's third job: a recorded session
    // that cannot be turned back into a test is a debugging aid, not a
    // regression test.
    let skeleton = export_test_skeleton(&session, "replayed_ctrl_c");
    for expected in [
        "fn replayed_ctrl_c()",
        "wait_for(b\"PROBE_READY exit\")",
        "resize(120, 40)",
        "send(b\"\\x03\")",
        "checkpoint(\"cleanup_done\")",
    ] {
        assert!(
            skeleton.contains(expected),
            "the exported skeleton must contain {expected:?}:\n{skeleton}"
        );
    }
    Ok(())
}

#[test]
fn profile_populates_from_real_probe_replies_through_the_kernel_pty() {
    // PTY proof of the bounded TerminalProfile integration. The fixture's
    // `--mode profile` enters raw mode, sets the cell grid, sends the real
    // capability queries, then prints every profile field. This test sends
    // controlled DA1 + XTVERSION + pixel-size + both XTSMGRAPHICS replies
    // through the kernel PTY/input loop, asserts every relevant profile
    // field is Reported with the right value, and verifies ordinary typed
    // bytes still reach the application.
    let mut session = ProbeSession::start(&["--mode", "profile"]);
    let ready = session.wait_for(b"PROFILE_READY");
    // The fixture wrote the same capability queries the existing probe test
    // checks; just confirm it really sent them.
    session.expect_at_or_after(all_queries().as_bytes(), 0, "capability queries");

    // Controlled replies. Numbers chosen to be unmistakable: 800x480 pixels
    // against a 100x24 cell grid gives a clean 8x20 per-cell size, and the
    // XTSM numbers are far from any default.
    session.send(b"\x1b[?62;4;6c"); // DA1 with sixel bit (param 4)
    session.send(b"\x1bP>|foot 1.15.3\x1b\\"); // XTVERSION
    session.send(b"\x1b[4;480;800t"); // pixel size: height=480 width=800
    session.send(b"\x1b[?1;0;256S"); // XTSM color registers = 256
    session.send(b"\x1b[?2;0;4096;4096S"); // XTSM max geometry = 4096x4096

    // Ordinary typed bytes interleaved with the replies. The fixture exits
    // on 'q'.
    session.send(b"abq");

    let cleanup_at = session.wait_for_from(b"PROFILE_CLEANUP_DONE", ready);
    let status = session.wait_exit();
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );

    let captured = session.captured();

    // Ordinary typed bytes survive: PROFILE_APP_INPUT_HEX must be "616271"
    // (hex for "abq") — none of the probe replies leaked into the app.
    let app_input = marker_value(&captured, b"PROFILE_APP_INPUT_HEX=", ready);
    assert_eq!(
        app_input,
        "616271",
        "the application must receive exactly the typed bytes `abq`; got {app_input}\n--- captured ---\n{}",
        readable(&captured)
    );

    // Every profile field must be Reported with the right value.
    assert_eq!(marker_value(&captured, b"PROFILE_SIXEL=", ready), "true");
    assert_eq!(
        marker_value(&captured, b"PROFILE_TERMINAL_NAME=", ready),
        "foot",
        "the XTVERSION reply must populate terminal_name"
    );
    assert_eq!(
        marker_value(&captured, b"PROFILE_TERMINAL_VERSION=", ready),
        "1.15.3"
    );
    assert_eq!(marker_value(&captured, b"PROFILE_PIXEL_W=", ready), "800");
    assert_eq!(marker_value(&captured, b"PROFILE_PIXEL_H=", ready), "480");
    assert_eq!(
        marker_value(&captured, b"PROFILE_COLOR_REGISTERS=", ready),
        "256"
    );
    assert_eq!(
        marker_value(&captured, b"PROFILE_MAX_IMAGE_GEOMETRY_W=", ready),
        "4096"
    );
    assert_eq!(
        marker_value(&captured, b"PROFILE_MAX_IMAGE_GEOMETRY_H=", ready),
        "4096"
    );

    // Sanity: the cleanup marker is past the typed bytes, proving the
    // child consumed input and exited normally.
    let app_input_at = session.expect_at_or_after(
        b"PROFILE_APP_INPUT_HEX=",
        ready,
        "fixture should have printed the app input marker",
    );
    assert!(
        app_input_at < cleanup_at,
        "the cleanup marker must follow the app-input marker"
    );
}

#[test]
fn renderer_auto_restore_off_leaves_terminate_unarmed() {
    // A `Renderer` user must be able to keep `enter_raw_mode` from arming the
    // restore paths. The fixture turns auto restore off through the renderer
    // and reports what `enter_raw_mode` installed.
    let mut session = ProbeSession::start(&["--mode", "renderer-no-auto"]);
    session.wait_for(b"PROBE_DONE renderer-no-auto");
    let captured = session.captured();
    let installed = marker_value(&captured, b"PROBE_TERMINATE_INSTALLED=", 0);
    assert_eq!(
        installed,
        "false",
        "with auto restore off, enter_raw_mode must not arm the SIGINT and \
         SIGTERM handler\n--- captured terminal output ---\n{}",
        readable(&captured)
    );

    let status = session.wait_exit();
    assert!(
        status.success(),
        "the fixture must exit cleanly: {status:?}"
    );
}

#[test]
fn renderer_remove_terminate_handler_lets_sigterm_kill_plainly() {
    // After the renderer stands the handlers down, a `SIGTERM` must kill the
    // process with the default action: nothing is written, and the wait status
    // is the signal's own.
    let mut session = ProbeSession::start(&["--mode", "renderer-remove"]);
    let ready = session.wait_for(b"PROBE_READY renderer-remove");
    let installed = marker_value(&session.captured(), b"PROBE_TERMINATE_INSTALLED=", 0);
    assert_eq!(
        installed,
        "false",
        "remove_terminate_handler must return SIGINT and SIGTERM to the \
         default action; the fixture reported the handler installed={installed}\n--- captured terminal output ---\n{}",
        readable(&session.captured())
    );

    session.signal(libc::SIGTERM);
    let status = session.wait_exit();
    assert!(
        !session.captured()[ready..].contains(&0x1b),
        "no handler may write control bytes once the handlers are removed\n--- captured terminal output ---\n{}",
        readable(&session.captured())
    );
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "with the handlers removed, SIGTERM must kill the process itself. got {status:?}"
    );
}

#[test]
fn renderer_install_terminate_handler_claims_a_taken_signal() {
    // The fixture takes SIGTERM before raw mode, so the default arming leaves
    // it alone. `install_terminate_handler` names the handler, so it must take
    // the signal anyway, restore the terminal and keep the wait status.
    let mut session = ProbeSession::start(&["--mode", "renderer-claim"]);
    let ready = session.wait_for(b"PROBE_READY renderer-claim");

    session.signal(libc::SIGTERM);
    let status = session.wait_exit();
    let captured = session.captured();
    assert!(
        find_from(&captured, b"PROBE_OWN_SIGTERM", ready).is_none(),
        "the fixture's own SIGTERM handler ran: install_terminate_handler did \
         not claim the signal\n--- captured terminal output ---\n{}",
        readable(&captured)
    );
    assert!(
        find_from(&captured, sequences::CURSOR_SHOW.as_bytes(), ready).is_some(),
        "the claimed handler must show the hidden cursor again\n--- captured \
         terminal output ---\n{}",
        readable(&captured)
    );
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "the claimed handler must re-raise with the default action. got {status:?}"
    );
}

#[test]
fn cli_renderer_raw_mode_restores_the_split_footer_on_panic() {
    // The fixture enters raw mode through `CliRenderer::enter_raw_mode`,
    // draws one frame, and leaks the renderer before it panics, so no
    // destructor runs. The scroll-region reset can come only from the panic
    // restore path that entering raw mode armed.
    let mut session = ProbeSession::start(&["--mode", "split-footer-panic"]);
    let ready = session.wait_for(b"PROBE_READY split-footer-panic");

    session.send(b"p");
    session.wait_for_from(b"PROBE_PANIC_NOW", ready);
    let panicked = session.wait_for_from(b"panicked", ready);

    let mouse_off =
        session.expect_at_or_after(sequences::MOUSE_OFF.as_bytes(), ready, "split-footer panic");
    let reset = session.expect_at_or_after(SPLIT_FOOTER_REGION_RESET, ready, "split-footer panic");
    assert!(
        mouse_off < reset,
        "mouse tracking must be disabled before the scroll region is reset"
    );
    assert!(
        reset < panicked,
        "the scroll region must be reset before the panic message is printed, \
         so the message lands on a usable screen"
    );

    let status = session.wait_exit();
    assert!(
        !status.success(),
        "a panicking fixture must not report success: {status:?}"
    );
}

#[test]
fn cli_renderer_raw_mode_restores_the_split_footer_on_sigterm() {
    // Same fixture as the panic test, stopped by an external `kill -TERM`,
    // which never reaches the application's quit path.
    let mut session = ProbeSession::start(&["--mode", "split-footer-panic"]);
    let ready = session.wait_for(b"PROBE_READY split-footer-panic");

    session.signal(libc::SIGTERM);
    let reset = session.wait_for_from(SPLIT_FOOTER_REGION_RESET, ready);
    let mouse_off = session.expect_at_or_after(
        sequences::MOUSE_OFF.as_bytes(),
        ready,
        "split-footer terminate",
    );
    assert!(
        mouse_off < reset,
        "mouse tracking must be disabled before the scroll region is reset"
    );

    let status = session.wait_exit();
    assert_eq!(
        status.signal(),
        Some(libc::SIGTERM),
        "the handler must re-raise with the default disposition so the process \
         dies of the signal itself. got {status:?}"
    );
    assert_eq!(
        status.code(),
        None,
        "a handler that called exit() instead of re-raising would give the \
         parent an ordinary exit code. got {status:?}"
    );
}

#[test]
fn explicit_suspend_hands_back_a_cooked_terminal() {
    // Approved test L1. The terminal echoes
    // typed bytes only in cooked mode, so the echo proves raw mode is off.
    let (mut session, ready, suspended) = explicitly_suspended();
    let mouse_off = assert_teardown_order(&session, ready, "explicit suspend");
    let alt_off = find_from(
        &session.captured(),
        sequences::ALT_SCREEN_OFF.as_bytes(),
        mouse_off,
    );
    assert!(
        mouse_off < suspended,
        "the teardown must start before suspend returns"
    );
    assert!(
        alt_off.is_some_and(|at| at < suspended),
        "the teardown must be complete, with the alternate screen left, \
         before suspend returns"
    );

    session.send(b"abc");
    session.wait_for_from(b"abc", suspended);
}

#[test]
fn explicit_resume_rearms_raw_mode_and_modes() {
    // Approved test L2.
    let (mut session, _, suspended) = explicitly_suspended();
    session.send(b"abc");
    session.wait_for_from(b"abc", suspended);
    session.send(b"\nr\n");
    let resumed = session.wait_for_from(b"PROBE_RESUMED", suspended);
    let captured = session.captured();
    let alt_on = find_from(&captured, sequences::ALT_SCREEN_ON.as_bytes(), suspended);
    let mouse_on = alt_on.and_then(|at| find_from(&captured, sequences::MOUSE_ON.as_bytes(), at));
    assert!(
        alt_on.is_some_and(|at| at < resumed),
        "the alternate screen must be back before resume returns"
    );
    assert!(
        mouse_on.is_some_and(|at| at < resumed),
        "mouse tracking must be back, after the alternate screen, before \
         resume returns"
    );

    // Raw mode is back, so the terminal neither buffers until newline nor echoes.
    // Waiting for `PROBE_QUIT` and `PROBE_CLEANUP_DONE` after sending `xyz` then
    // `q` proves both: the child received `q` without a newline (non-canonical),
    // and the PTY drained any echo of `xyz` before teardown.
    session.send(b"xyz");
    session.send(b"q");
    let quit = session.wait_for_from(b"PROBE_QUIT reason=quit", resumed);
    let done = session.wait_for_from(b"PROBE_CLEANUP_DONE", quit);
    let status = session.wait_exit();
    assert!(
        status.success(),
        "fixture exited unsuccessfully after an explicit suspend and resume: {status:?}"
    );
    assert_eq!(status.code(), Some(0));
    let final_captured = session.captured();
    assert_eq!(
        find_from(&final_captured, b"xyz", resumed),
        None,
        "input after the resume was echoed, so raw mode is still off"
    );
    assert!(
        resumed < quit && quit < done,
        "quit ({quit}) must follow resume ({resumed}) and precede cleanup ({done})"
    );
}

use super::*;
/// Approved row T2 for requirement R014: on a renderer built
/// with a terminal, a cancel does not change `Unsupported`, and neither does
/// a request for another transport.
#[test]
fn an_unsupported_file_state_survives_cancel_and_switch() {
    let mut session = ProbeSession::start(&["--mode", "kitty-status"]);
    let ready = session.wait_for(b"PROBE_READY kitty-status");
    session.send(b"fcp");
    let (cancelled, after_cancel) = next_marker(&session, b"KITTY=", ready);
    session.send(b"rp");
    let (switched, _) = next_marker(&session, b"KITTY=", after_cancel);
    session.send(b"q");
    let status = session.wait_exit();

    assert_eq!(
        cancelled, "File,Raw,Unsupported,None",
        "a cancel leaves Unsupported"
    );
    assert_eq!(
        switched, "Raw,Raw,Unsupported,None",
        "a switch keeps the file state"
    );
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row T1
/// (`post-process-fns-tests-2026-10-31.md`): a post-process function changes
/// the frame a terminal-backed renderer writes, and stops after its removal.
#[test]
fn a_post_process_fn_reaches_the_terminal() {
    let mut session = ProbeSession::start(&["--mode", "post-process"]);
    let ready = session.wait_for(b"PROBE_READY post-process");
    session.send(b"af");
    let (with_fn, first_end) = between(&session, b"PROBE_FRAME\r", b"PROBE_FRAMED", ready);
    session.send(b"xf");
    let (without_fn, _) = between(&session, b"PROBE_FRAME\r", b"PROBE_FRAMED", first_end);
    session.send(b"q");
    let status = session.wait_exit();
    let paint: &[u8] = b"48;2;51;68;85";

    assert_eq!(
        count_of(&with_fn, paint),
        1,
        "the function painted cell (0, 0)"
    );
    assert_eq!(
        count_of(&without_fn, paint),
        0,
        "the removed function no longer paints"
    );
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn the_pixel_query_leaves_the_width_method_alone() {
    let mut session = ProbeSession::start_with_env_removed(
        &["--mode", "cell-pixel"],
        &[
            ("TERM_PROGRAM", "ghostty"),
            ("TERM_PROGRAM_VERSION", "1.3.0"),
        ],
        &[
            "SSH_CONNECTION",
            "SSH_CLIENT",
            "SSH_TTY",
            "MOSH_CONNECTION",
            "ZELLIJ",
            "ZELLIJ_SESSION_NAME",
            "ZELLIJ_PANE_ID",
        ],
    );
    let ready = session.wait_for(b"PROBE_READY cell-pixel");
    let before = session.captured();
    assert_eq!(marker_value(&before, b"EARLY=", 0).trim(), "false");
    assert_eq!(count_of(&before[..ready], PIXEL_QUERY), 0, "no early query");
    session.send(b"c");
    let (query, query_end) = between(&session, b"PROBE_QUERY\r", b"PROBE_QUERIED", ready);
    session.send(b"\x1b[4;480;800tpwq");
    let (cell, after_cell) = next_marker(&session, b"CELL=", query_end);
    let (width, after_width) = next_marker(&session, b"WIDTH=", after_cell);
    let (detected, _) = next_marker(&session, b"DETECTED=", after_width);
    let status = session.wait_exit();
    assert_eq!(
        count_of(&query, PIXEL_QUERY),
        1,
        "the query writes CSI 14 t"
    );
    assert_eq!(count_of(&query, b"\x1b[c"), 0, "the query writes no DA1");
    assert_eq!(
        count_of(&query, b"\x1b[>0q"),
        0,
        "the query writes no XTVERSION"
    );
    assert_eq!(marker_value(&session.captured(), b"QUERY=", ready), "true");
    assert_eq!(cell, "8x20");
    assert_eq!(detected, "UnicodeWide");
    assert_eq!(
        width, "WcWidth",
        "the pixel query leaves the width method alone"
    );
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn the_cell_size_comes_back_after_a_resize() {
    let mut session = ProbeSession::start(&["--mode", "cell-pixel"]);
    let ready = session.wait_for(b"PROBE_READY cell-pixel");
    session.send(b"c");
    let (_, query_end) = between(&session, b"PROBE_QUERY\r", b"PROBE_QUERIED", ready);
    session.send(b"\x1b[4;480;800tp");
    let (first, after_first) = next_marker(&session, b"CELL=", query_end);
    session.send(b"rp");
    let (resize, resize_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", after_first);
    let (cleared, after_cleared) = next_marker(&session, b"CELL=", resize_end);
    session.send(b"\x1b[4;600;800tp");
    let (refilled, _) = next_marker(&session, b"CELL=", after_cleared);
    session.send(b"q");
    let status = session.wait_exit();
    assert_eq!(first, "8x20");
    assert_eq!(count_of(&resize, PIXEL_QUERY), 1, "the resize queries once");
    assert_eq!(cleared, "none");
    assert_eq!(refilled, "8x20");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn a_queried_renderer_refills_the_cell_size_after_a_resize() {
    let mut session = ProbeSession::start(&["--mode", "cell-pixel-queried"]);
    let ready = session.wait_for(b"PROBE_READY cell-pixel-queried");
    assert!(
        count_of(&session.captured()[..ready], PIXEL_QUERY) >= 1,
        "startup probes pixels"
    );
    session.send(b"\x1b[4;480;800tp");
    session.send(b"p");
    let (first, after_first) = next_marker(&session, b"CELL=", ready);
    session.send(b"rp");
    let (resize, resize_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", after_first);
    let (cleared, after_cleared) = next_marker(&session, b"CELL=", resize_end);
    session.send(b"\x1b[4;600;800tp");
    let (refilled, _) = next_marker(&session, b"CELL=", after_cleared);
    session.send(b"q");
    let status = session.wait_exit();
    assert_eq!(first, "8x20");
    assert_eq!(count_of(&resize, PIXEL_QUERY), 1, "the resize queries once");
    assert_eq!(cleared, "none");
    assert_eq!(refilled, "8x20");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn a_reply_from_before_a_resize_never_fills_the_cell_size() {
    let mut session = ProbeSession::start(&["--mode", "cell-pixel-queried"]);
    let ready = session.wait_for(b"PROBE_READY cell-pixel-queried");
    session.send(b"r");
    let (resize, resize_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", ready);
    session.send(b"\x1b[4;480;800tp");
    let (first, after_first) = next_marker(&session, b"CELL=", resize_end);
    let requery = count_of(&session.captured()[resize_end..after_first], PIXEL_QUERY);
    session.send(b"\x1b[4;600;800tp");
    let (last, _) = next_marker(&session, b"CELL=", after_first);
    session.send(b"q");
    let status = session.wait_exit();
    assert_eq!(
        count_of(&resize, PIXEL_QUERY),
        0,
        "the waiting query suppresses resize output"
    );
    assert_eq!(requery, 1, "the stale reply sends a new query");
    assert_eq!(first, "none", "the stale reply never fills the cell size");
    assert_eq!(last, "8x20");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn the_resume_query_refills_the_cell_size() {
    let mut session = ProbeSession::start(&["--mode", "cell-pixel-retained"]);
    let ready = session.wait_for(b"PROBE_READY cell-pixel-retained");
    session.send(b"\x1b[4;480;800tp");
    session.send(b"c");
    let (query, query_end) = between(&session, b"PROBE_QUERY\r", b"PROBE_QUERIED", ready);
    session.send(b"\x1b[4;480;800tp");
    let (first, after_first) = next_marker(&session, b"CELL=", query_end);
    let query_result = marker_value(&session.captured(), b"QUERY=", ready);
    if query_result.trim() != "true" {
        session.send(b"q");
        let status = session.wait_exit();
        assert!(
            status.success(),
            "fixture exited unsuccessfully: {status:?}"
        );
        assert_eq!(
            query_result.trim(),
            "true",
            "the explicit query writes once"
        );
        return;
    }
    session.send(b"s");
    let suspended = session.wait_for_from(b"PROBE_SUSPENDED", after_first);
    session.send(b"r\n");
    let (resize, resize_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", suspended);
    session.send(b"c\n");
    let (second_query, second_query_end) =
        between(&session, b"PROBE_QUERY\r", b"PROBE_QUERIED", resize_end);
    session.send(b"u\n");
    let (resume, resume_end) = between(
        &session,
        b"PROBE_RESUME\r",
        b"PROBE_RESUMED",
        second_query_end,
    );
    session.send(b"p");
    let (cleared, after_cleared) = next_marker(&session, b"CELL=", resume_end);
    session.send(b"\x1b[4;600;800tp");
    let (refilled, _) = next_marker(&session, b"CELL=", after_cleared);
    session.send(b"q");
    let status = session.wait_exit();
    assert_eq!(marker_value(&session.captured(), b"QUERY=", ready), "true");
    assert_eq!(
        count_of(&query, PIXEL_QUERY),
        1,
        "the explicit query writes once"
    );
    assert_eq!(first, "8x20");
    assert_eq!(
        count_of(&resize, PIXEL_QUERY),
        0,
        "no query while suspended"
    );
    assert_eq!(
        count_of(&second_query, PIXEL_QUERY),
        0,
        "no explicit query while suspended"
    );
    assert_eq!(
        marker_value(&session.captured(), b"QUERY=", second_query_end).trim(),
        "false"
    );
    assert_eq!(
        count_of(&resume, PIXEL_QUERY),
        1,
        "resume writes the owed query"
    );
    assert_eq!(cleared, "none");
    assert_eq!(refilled, "8x20");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn the_threaded_renderer_keeps_the_cell_size_after_a_resize() {
    let mut session = ProbeSession::start(&["--mode", "cell-pixel-threaded"]);
    let ready = session.wait_for(b"PROBE_READY cell-pixel-threaded");
    session.send(b"c");
    let (query, query_end) = between(&session, b"PROBE_QUERY\r", b"PROBE_QUERIED", ready);
    session.send(b"\x1b[4;480;800tp");
    let (first, after_first) = next_marker(&session, b"CELL=", query_end);
    session.send(b"rp");
    let (resize, resize_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", after_first);
    let (cleared, after_cleared) = next_marker(&session, b"CELL=", resize_end);
    session.send(b"\x1b[4;600;800tp");
    let (refilled, _) = next_marker(&session, b"CELL=", after_cleared);
    session.send(b"q");
    let status = session.wait_exit();
    assert_eq!(marker_value(&session.captured(), b"QUERY=", ready), "true");
    assert_eq!(
        count_of(&query, PIXEL_QUERY),
        1,
        "the explicit query writes once"
    );
    assert_eq!(first, "8x20");
    assert_eq!(count_of(&resize, PIXEL_QUERY), 1, "the resize queries once");
    assert_eq!(cleared, "none");
    assert_eq!(refilled, "8x20");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// GH #89 (upstream PR #2181): resuming after explicit suspend or SIGTSTP/SIGCONT
/// adopts a new terminal size set while suspended; when the terminal did not
/// resize, an explicit app resize while suspended wins.
#[test]
fn resume_adopts_terminal_resize_while_suspended_and_preserves_app_resize() {
    const MAX_STOP_POLLS: usize = 500;
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");

    // 1. Explicit suspend -> PTY resize to 120x32 -> explicit resume -> must adopt 120x32.
    session.send(b"s");
    let suspended = session.wait_for_from(b"PROBE_SUSPENDED", ready);
    session.resize(120, 32);
    session.send(b"u\n");
    let resumed = session.wait_for_from(b"PROBE_RESUMED", suspended);
    session.send(b"z");
    let (after_term_resize, pos1) = next_marker(&session, b"SIZE=", resumed);

    // 2. Negative control: explicit suspend -> NO PTY resize -> app resizes (`r` -> 100x30)
    //    -> explicit resume -> app size 100x30 must win over unchanged 120x32 PTY.
    session.send(b"s");
    let suspended2 = session.wait_for_from(b"PROBE_SUSPENDED", pos1);
    session.send(b"r\n");
    let app_resized = session.wait_for_from(b"PROBE_RESIZED", suspended2);
    session.send(b"u\n");
    let resumed2 = session.wait_for_from(b"PROBE_RESUMED", app_resized);
    session.send(b"z");
    let (after_app_resize, pos2) = next_marker(&session, b"SIZE=", resumed2);

    // 3. Real job-control stop (SIGTSTP) -> PTY resize to 90x26 -> SIGCONT -> first frame
    //    must adopt 90x26.
    session.signal(libc::SIGTSTP);
    let alt_off = session.wait_for_from(sequences::ALT_SCREEN_OFF.as_bytes(), pos2);
    let stop_deadline = Instant::now() + WAIT;
    let mut stopped = session.process_state().contains('T');
    for _ in 0..=MAX_STOP_POLLS {
        if stopped || Instant::now() > stop_deadline {
            break;
        }
        thread::yield_now();
        stopped = session.process_state().contains('T');
    }
    assert!(stopped, "child never entered stopped state T after SIGTSTP");
    session.resize(90, 26);
    session.signal(libc::SIGCONT);
    let alt_on = session.wait_for_from(sequences::ALT_SCREEN_ON.as_bytes(), alt_off);
    session.send(b"f");
    let (after_sigcont, _) = next_marker(&session, b"SIZE=", alt_on);

    session.send(b"q");
    let status = session.wait_exit();

    assert!(
        alt_off >= pos2 && alt_on > alt_off,
        "SIGCONT alt-screen re-entry ({alt_on}) must follow SIGTSTP exit ({alt_off})"
    );
    assert_eq!(
        after_term_resize, "120x32",
        "explicit resume must adopt PTY resize made while suspended"
    );
    assert_eq!(
        after_app_resize, "100x30",
        "app-set size while suspended must win when PTY did not resize"
    );
    assert_eq!(
        after_sigcont, "90x26",
        "first frame after SIGCONT must adopt PTY resize made while stopped"
    );
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
    assert_eq!(status.code(), Some(0));
}

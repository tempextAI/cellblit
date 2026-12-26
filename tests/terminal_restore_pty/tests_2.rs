use super::*;
#[test]
fn cli_renderer_requests_kitty_keyboard_and_releases_it() {
    // Approved test K2. Upstream passes the
    // flags to terminal setup (`renderer.ts:3225` at `891bb88`).
    let mut session = ProbeSession::start(&["--mode", "kitty-default"]);
    let ready = session.wait_for(b"PROBE_READY kitty-default");
    let captured = session.captured();
    let frame = find_from(&captured, KITTY_FRAME_BACKGROUND, 0);
    let push = find_from(&captured, KITTY_PUSH_DEFAULT, 0);
    assert!(
        frame.is_some(),
        "first frame: expected {}\n--- captured terminal output ---\n{}",
        readable(KITTY_FRAME_BACKGROUND),
        readable(&captured)
    );
    assert!(
        push.is_some(),
        "kitty keyboard push: expected {}\n--- captured terminal output ---\n{}",
        readable(KITTY_PUSH_DEFAULT),
        readable(&captured)
    );
    assert!(
        push < frame,
        "the Kitty keyboard push must reach the terminal before the first frame"
    );

    let (destroy, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
    session.wait_for_from(KITTY_POP, destroy);
}

#[test]
fn kitty_keyboard_events_flag_reaches_the_terminal() {
    // Approved test K3 `events: true` adds
    // the event-type bit, 2, to the default 5.
    let mut session = ProbeSession::start(&["--mode", "kitty-events"]);
    let ready = session.wait_for(b"PROBE_READY kitty-events");
    let captured = session.captured();
    assert!(
        find_from(&captured, b"\x1b[>7u", 0).is_some(),
        "kitty keyboard push with events: expected {}\n--- captured terminal \
         output ---\n{}",
        readable(b"\x1b[>7u"),
        readable(&captured)
    );

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn kitty_keyboard_none_sends_nothing() {
    // Approved test K4, a guard: `None`
    // turns the protocol off, so neither a push nor a pop is written.
    let mut session = ProbeSession::start(&["--mode", "kitty-none"]);
    let ready = session.wait_for(b"PROBE_READY kitty-none");
    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );

    let captured = session.captured();
    assert!(
        !has_kitty_push(&captured),
        "use_kitty_keyboard: None must not push the Kitty keyboard protocol\n--- \
         captured terminal output ---\n{}",
        readable(&captured)
    );
    assert!(
        find_from(&captured, KITTY_POP, 0).is_none(),
        "use_kitty_keyboard: None must not pop the Kitty keyboard protocol\n--- \
         captured terminal output ---\n{}",
        readable(&captured)
    );
}

#[test]
fn suspend_pops_and_resume_pushes_kitty_keyboard() {
    // Approved test K5. A stopped process
    // writes nothing, so a pop found once the fixture is stopped was written
    // before the stop.
    const MAX_STOP_POLLS: usize = 500;
    let mut session = ProbeSession::start(&["--mode", "kitty-default"]);
    let ready = session.wait_for(b"PROBE_READY kitty-default");

    session.signal(libc::SIGTSTP);
    let deadline = Instant::now() + WAIT;
    let mut stopped = session.process_state().starts_with('T');
    for _ in 0..=MAX_STOP_POLLS {
        if stopped || Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(20));
        stopped = session.process_state().starts_with('T');
    }
    assert!(stopped, "the fixture did not stop after SIGTSTP");
    let pop = session.wait_for_from(KITTY_POP, ready);

    session.signal(libc::SIGCONT);
    let push = session.wait_for_from(KITTY_PUSH_DEFAULT, pop + KITTY_POP.len());

    let captured = session.captured();
    assert_eq!(
        captured.get(pop..pop + KITTY_POP.len()),
        Some(KITTY_POP),
        "suspend must write the Kitty keyboard pop sequence"
    );
    assert_eq!(
        captured.get(push..push + KITTY_PUSH_DEFAULT.len()),
        Some(KITTY_PUSH_DEFAULT),
        "resume must re-push the default Kitty keyboard flags"
    );
    assert!(
        pop >= ready && push > pop,
        "Kitty keyboard pop ({pop}) must follow ready ({ready}) and precede resume push ({push})"
    );

    let (_, status) = destroy_kitty_fixture(&mut session, push);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

#[test]
fn panic_pops_kitty_keyboard() {
    // Approved test K6. The fixture leaks the
    // renderer before it panics, so only the panic restore path can pop.
    let mut session = ProbeSession::start(&["--mode", "kitty-default"]);
    let ready = session.wait_for(b"PROBE_READY kitty-default");

    session.send(b"p");
    let panic_now = session.wait_for_from(b"PROBE_PANIC_NOW", ready);
    let status = session.wait_exit();
    assert!(
        !status.success(),
        "a panicking fixture must not report success: {status:?}"
    );
    let captured = session.captured();
    assert!(
        find_from(&captured, KITTY_POP, panic_now).is_some(),
        "panic restore: expected {} at or after byte {panic_now}\n--- captured \
         terminal output ---\n{}",
        readable(KITTY_POP),
        readable(&captured)
    );
}

/// S1 a direct placement in a split footer goes
/// where the footer draws the surface's cells. The 4-row footer of the
/// 24-row pty starts at row 20, so the surface at footer (2, 3) is placed at
/// terminal row 23 (`ESC[24;3H`) and cut to its first row.
#[test]
fn split_footer_direct_placement_lands_on_the_footer_rows() {
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-split"], &[("GENTERM_ENV", "1")]);
    let ready = session.wait_for(b"PROBE_READY surface-split");
    let captured = session.captured();
    let before = &captured[..ready];
    let placements = surface_placements(before);
    let first = placements.first().copied().unwrap_or(0);
    let (row, column) = cursor_before_command(before, first).unzip();
    let height = placement_field(before, first, "h");
    let rows = placement_field(before, first, "r");
    let seen = format!(
        "placements {placements:?}, cursor {row:?};{column:?}, h={height:?}, r={rows:?}\n--- \
         captured terminal output ---\n{}",
        readable(before)
    );

    assert_eq!(placements.len(), 1, "one placement of image 7: {seen}");
    assert_eq!(row, Some(24), "placement row: {seen}");
    assert_eq!(column, Some(3), "placement column: {seen}");
    assert_eq!(height, Some(10), "placement source height: {seen}");
    assert_eq!(rows, Some(1), "placement rows: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// G1, a guard: a full-screen direct placement
/// keeps its screen row and its whole source. The surface at (2, 2) is
/// placed at `ESC[3;3H` once over two frames.
#[test]
fn full_screen_direct_placement_keeps_its_screen_row() {
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-full"], &[("GENTERM_ENV", "1")]);
    let ready = session.wait_for(b"PROBE_READY surface-full");
    let captured = session.captured();
    let before = &captured[..ready];
    let placements = surface_placements(before);
    let first = placements.first().copied().unwrap_or(0);
    let (row, column) = cursor_before_command(before, first).unzip();
    let height = placement_field(before, first, "h");
    let rows = placement_field(before, first, "r");
    let seen = format!(
        "placements {placements:?}, cursor {row:?};{column:?}, h={height:?}, r={rows:?}\n--- \
         captured terminal output ---\n{}",
        readable(before)
    );

    assert_eq!(placements.len(), 1, "one placement of image 7: {seen}");
    assert_eq!(row, Some(3), "placement row: {seen}");
    assert_eq!(column, Some(3), "placement column: {seen}");
    assert_eq!(height, Some(20), "placement source height: {seen}");
    assert_eq!(rows, Some(2), "placement rows: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// S1 a surface added before a split-footer
/// renderer's first frame reaches the terminal. Frame 1 ends inside the
/// 120 ms cursor reply hold, so it writes nothing; its transfer and
/// placement of image 7 must still go out once each, the transfer first,
/// before the ready marker.
#[test]
fn split_footer_image_added_before_the_first_frame_reaches_the_terminal() {
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-split-early"], &[("GENTERM_ENV", "1")]);
    let ready = session.wait_for(b"PROBE_READY surface-split-early");
    let captured = session.captured();
    let before = &captured[..ready];
    let hold_ms = marker_value(before, b"PROBE_HOLD_MS ", 0)
        .trim()
        .parse::<u64>()
        .unwrap_or(u64::MAX);
    let transfers = surface_transfers(before);
    let placements = surface_placements(before);
    let in_order = transfers
        .first()
        .zip(placements.first())
        .map(|(transfer, placement)| transfer < placement);
    let seen = format!(
        "PROBE_HOLD_MS {hold_ms}, transfers {transfers:?}, placements {placements:?}\n--- \
         captured terminal output ---\n{}",
        readable(before)
    );

    assert!(hold_ms < 120, "frame 1 ended inside the hold: {seen}");
    assert_eq!(transfers.len(), 1, "one transfer of image 7: {seen}");
    assert_eq!(placements.len(), 1, "one placement of image 7: {seen}");
    assert_eq!(in_order, Some(true), "transfer before placement: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// G1, a guard: frames that are not held write
/// the transfer once. `surface-full` draws two frames after it adds the
/// surface, and the second must not repeat the transfer or the placement.
#[test]
fn unheld_frames_write_the_transfer_once() {
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-full"], &[("GENTERM_ENV", "1")]);
    let ready = session.wait_for(b"PROBE_READY surface-full");
    let captured = session.captured();
    let before = &captured[..ready];
    let transfers = surface_transfers(before);
    let placements = surface_placements(before);
    let seen = format!(
        "transfers {transfers:?}, placements {placements:?}\n--- captured terminal output \
         ---\n{}",
        readable(before)
    );

    assert_eq!(transfers.len(), 1, "one transfer of image 7: {seen}");
    assert_eq!(placements.len(), 1, "one placement of image 7: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// T1 a surface moved while the renderer is
/// suspended reaches the terminal again once after the resume. Between
/// `PROBE_RESUMED` and the ready marker there is one transfer of image 7,
/// then one placement at its new cells, (5, 2), so `ESC[3;6H`.
#[test]
fn resumed_surface_moved_while_suspended_is_sent_again_once() {
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-suspend"], &[("GENTERM_ENV", "1")]);
    let shown = session.wait_for(b"PROBE_SHOWN");
    session.send(b"s");
    let suspended = session.wait_for_from(b"PROBE_SUSPENDED", shown);
    session.send(b"\nm\n");
    session.send(b"r\n");
    let resumed = session.wait_for_from(b"PROBE_RESUMED", suspended);
    let ready = session.wait_for_from(b"PROBE_READY surface-suspend", resumed);
    let captured = session.captured();
    let after = &captured[resumed..ready];
    let transfers = surface_transfers(after);
    let placements = surface_placements(after);
    let in_order = transfers
        .first()
        .zip(placements.first())
        .map(|(transfer, placement)| transfer < placement);
    let first = placements.first().copied().unwrap_or(0);
    let (row, column) = cursor_before_command(after, first).unzip();
    let seen = format!(
        "transfers {transfers:?}, placements {placements:?}, cursor {row:?};{column:?}\n--- \
         captured terminal output after PROBE_RESUMED ---\n{}",
        readable(after)
    );

    assert_eq!(transfers.len(), 1, "one transfer of image 7: {seen}");
    assert_eq!(placements.len(), 1, "one placement of image 7: {seen}");
    assert_eq!(in_order, Some(true), "transfer before placement: {seen}");
    assert_eq!(row, Some(3), "placement row: {seen}");
    assert_eq!(column, Some(6), "placement column: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// T2 a surface removed while the renderer is
/// suspended is deleted once after the resume. Between `PROBE_RESUMED` and
/// the ready marker there is one delete of image 7 and no transfer or
/// placement of it.
#[test]
fn surface_removed_while_suspended_is_deleted_after_resume() {
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-suspend"], &[("GENTERM_ENV", "1")]);
    let shown = session.wait_for(b"PROBE_SHOWN");
    session.send(b"s");
    let suspended = session.wait_for_from(b"PROBE_SUSPENDED", shown);
    session.send(b"\nx\n");
    session.send(b"r\n");
    let resumed = session.wait_for_from(b"PROBE_RESUMED", suspended);
    let ready = session.wait_for_from(b"PROBE_READY surface-suspend", resumed);
    let captured = session.captured();
    let after = &captured[resumed..ready];
    let deletes = surface_deletes(after);
    let transfers = surface_transfers(after);
    let placements = surface_placements(after);
    let seen = format!(
        "deletes {deletes:?}, transfers {transfers:?}, placements {placements:?}\n--- \
         captured terminal output after PROBE_RESUMED ---\n{}",
        readable(after)
    );

    assert_eq!(deletes.len(), 1, "one delete of image 7: {seen}");
    assert_eq!(transfers.len(), 0, "no transfer of image 7: {seen}");
    assert_eq!(placements.len(), 0, "no placement of image 7: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// T3 after a job-control stop and continue, the
/// surface reaches the terminal again. After the `ESC[?1049h` that follows
/// the stop, and before the ready marker, there is one transfer of image 7,
/// then one placement at its cells, (2, 2), so `ESC[3;3H`.
#[test]
fn surface_is_sent_again_after_a_job_control_stop() {
    const MAX_STOP_POLLS: usize = 500;
    let mut session =
        ProbeSession::start_with_env(&["--mode", "surface-suspend"], &[("GENTERM_ENV", "1")]);
    let shown = session.wait_for(b"PROBE_SHOWN");

    session.signal(libc::SIGTSTP);
    let deadline = Instant::now() + WAIT;
    let mut stopped = session.process_state().starts_with('T');
    for _ in 0..=MAX_STOP_POLLS {
        if stopped || Instant::now() > deadline {
            break;
        }
        thread::sleep(Duration::from_millis(20));
        stopped = session.process_state().starts_with('T');
    }
    let alt_off = session.wait_for_from(sequences::ALT_SCREEN_OFF.as_bytes(), shown);

    session.signal(libc::SIGCONT);
    let alt_on = session.wait_for_from(sequences::ALT_SCREEN_ON.as_bytes(), alt_off);
    session.send(b"c");
    let ready = session.wait_for_from(b"PROBE_READY surface-suspend", alt_on);
    let captured = session.captured();
    let after = &captured[alt_on..ready];
    let transfers = surface_transfers(after);
    let placements = surface_placements(after);
    let in_order = transfers
        .first()
        .zip(placements.first())
        .map(|(transfer, placement)| transfer < placement);
    let first = placements.first().copied().unwrap_or(0);
    let (row, column) = cursor_before_command(after, first).unzip();
    let seen = format!(
        "stopped {stopped}, transfers {transfers:?}, placements {placements:?}, cursor \
         {row:?};{column:?}\n--- captured terminal output after the resume ---\n{}",
        readable(after)
    );

    assert!(stopped, "the fixture did not stop after SIGTSTP: {seen}");
    assert_eq!(transfers.len(), 1, "one transfer of image 7: {seen}");
    assert_eq!(placements.len(), 1, "one placement of image 7: {seen}");
    assert_eq!(in_order, Some(true), "transfer before placement: {seen}");
    assert_eq!(row, Some(3), "placement row: {seen}");
    assert_eq!(column, Some(3), "placement column: {seen}");

    let (_, status) = destroy_kitty_fixture(&mut session, ready);
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row P1 for requirement R019
/// (`pixel-resolution-tests-2026-10-30.md`): the first reply to the startup
/// query sets the resolution, and a second reply does not change it.
#[test]
fn the_first_pixel_reply_wins() {
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");
    let startup_queries = count_of(&session.captured()[..ready], PIXEL_QUERY);
    session.send(b"\x1b[4;480;800tp");
    let (first, after_first) = next_marker(&session, b"RES=", ready);
    session.send(b"\x1b[4;240;400tp");
    let (second, _) = next_marker(&session, b"RES=", after_first);
    session.send(b"q");
    let status = session.wait_exit();

    assert!(
        startup_queries >= 1,
        "the startup probe asks for the pixel size"
    );
    assert_eq!(first, "800x480", "the first reply is stored");
    assert_eq!(second, "800x480", "a second reply is ignored");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row P2 for requirement R019: a reply of 0 by 0
/// pixels is stored, and the reply after it is ignored.
#[test]
fn a_zero_pixel_reply_is_kept() {
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");
    session.send(b"\x1b[4;0;0tp");
    let (first, after_first) = next_marker(&session, b"RES=", ready);
    session.send(b"\x1b[4;480;800tp");
    let (second, _) = next_marker(&session, b"RES=", after_first);
    session.send(b"q");
    let status = session.wait_exit();

    assert_eq!(first, "0x0", "a zero reply is stored");
    assert_eq!(second, "0x0", "the reply after it is ignored");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row P3 for requirement R019: a resize to the same
/// size keeps the resolution and sends nothing; a resize to a new size clears
/// it and asks again, and the reply sets it.
#[test]
fn a_resize_to_a_new_size_asks_again() {
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");
    session.send(b"\x1b[4;480;800tp");
    let (_, stored) = next_marker(&session, b"RES=", ready);
    session.send(b"Rp");
    let (same_size, same_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", stored);
    let (kept, after_kept) = next_marker(&session, b"RES=", same_end);
    session.send(b"rp");
    let (new_size, new_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", after_kept);
    let (cleared, after_cleared) = next_marker(&session, b"RES=", new_end);
    session.send(b"\x1b[4;600;1000tp");
    let (refilled, _) = next_marker(&session, b"RES=", after_cleared);
    session.send(b"q");
    let status = session.wait_exit();

    assert_eq!(
        count_of(&same_size, PIXEL_QUERY),
        0,
        "a same-size resize asks nothing"
    );
    assert_eq!(kept, "800x480", "a same-size resize keeps the resolution");
    assert_eq!(count_of(&new_size, PIXEL_QUERY), 1, "a new size asks once");
    assert_eq!(cleared, "none", "a new size clears the resolution");
    assert_eq!(refilled, "1000x600", "the reply to the new query is stored");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row P4 for requirement R019: a resize while a
/// query waits asks nothing at once; the reply to the old query is dropped
/// and a new query goes out, and the reply to that one is stored.
#[test]
fn a_reply_to_a_superseded_query_is_dropped() {
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");
    session.send(b"\x1b[4;480;800tp");
    let (_, stored) = next_marker(&session, b"RES=", ready);
    session.send(b"r");
    let (first_resize, first_end) = between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", stored);
    session.send(b"r");
    let (second_resize, second_end) =
        between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", first_end + 1);
    session.send(b"\x1b[4;111;222tp");
    let (dropped, after_dropped) = next_marker(&session, b"RES=", second_end);
    let requery = count_of(&session.captured()[second_end..after_dropped], PIXEL_QUERY);
    session.send(b"\x1b[4;333;444tp");
    let (stored_last, _) = next_marker(&session, b"RES=", after_dropped);
    session.send(b"q");
    let status = session.wait_exit();

    assert_eq!(
        count_of(&first_resize, PIXEL_QUERY),
        1,
        "the first resize asks"
    );
    assert_eq!(
        count_of(&second_resize, PIXEL_QUERY),
        0,
        "the second waits for the reply"
    );
    assert_eq!(requery, 1, "the superseded reply sends a new query");
    assert_eq!(dropped, "none", "the superseded reply is dropped");
    assert_eq!(
        stored_last, "444x333",
        "the reply to the new query is stored"
    );
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row P5 for requirement R019: `destroy` keeps the
/// last resolution.
#[test]
fn the_resolution_survives_destroy() {
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");
    session.send(b"\x1b[4;480;800tp");
    let (before, after_before) = next_marker(&session, b"RES=", ready);
    session.send(b"d");
    let destroyed = session.wait_for_from(b"PROBE_DESTROYED", after_before);
    // The terminal is back in cooked mode, so each command needs a newline.
    session.send(b"p\n");
    let (after, _) = next_marker(&session, b"RES=", destroyed);
    session.send(b"q\n");
    let status = session.wait_exit();

    assert_eq!(before, "800x480", "the reply is stored");
    assert!(
        destroyed > after_before,
        "the renderer was destroyed after the first read"
    );
    assert_eq!(after, "800x480", "destroy keeps the resolution");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row P6 for requirement R019: a resize while
/// suspended asks nothing until the resume, and the resume asks.
#[test]
fn a_resize_while_suspended_asks_after_resume() {
    let mut session = ProbeSession::start(&["--mode", "resolution"]);
    let ready = session.wait_for(b"PROBE_READY resolution");
    session.send(b"\x1b[4;480;800tp");
    let (_, stored) = next_marker(&session, b"RES=", ready);
    session.send(b"s");
    let suspended = session.wait_for_from(b"PROBE_SUSPENDED", stored);
    session.send(b"r\n");
    let (suspended_resize, resize_end) =
        between(&session, b"PROBE_RESIZE\r", b"PROBE_RESIZED", suspended);
    session.send(b"u\n");
    let (resume, resume_end) = between(&session, b"PROBE_RESUME\r", b"PROBE_RESUMED", resize_end);
    session.send(b"\x1b[4;600;1000tp");
    let (refilled, _) = next_marker(&session, b"RES=", resume_end);
    session.send(b"q");
    let status = session.wait_exit();

    assert_eq!(
        count_of(&suspended_resize, PIXEL_QUERY),
        0,
        "no query while suspended"
    );
    assert_eq!(count_of(&resume, PIXEL_QUERY), 1, "the resume asks once");
    assert_eq!(refilled, "1000x600", "the reply after the resume is stored");
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

/// Approved row T1 for requirement R014
/// (`kitty-transport-status-tests-2026-10-30.md`): on a terminal-backed
/// renderer where Kitty file transport is unsupported (here a remote SSH
/// `GenTerm` pane; local non-tmux Kitty panes probe `t=f` since
/// ), a file request reports `Unsupported` with no
/// fallback until a transfer, and the PNG transfer then reports `Png` and
/// `Unavailable`.
#[test]
fn a_file_request_on_a_terminal_is_unsupported() {
    let mut session = ProbeSession::start_with_env(
        &["--mode", "kitty-status"],
        &[
            ("GENTERM_ENV", "1"),
            ("SSH_CONNECTION", "127.0.0.1 12345 127.0.0.1 22"),
        ],
    );
    let ready = session.wait_for(b"PROBE_READY kitty-status");
    session.send(b"fp");
    let (before, after_before) = next_marker(&session, b"KITTY=", ready);
    session.send(b"i");
    let (frame, framed) = between(&session, b"PROBE_FRAME\r", b"PROBE_FRAMED", after_before);
    let transfers = surface_transfers(&frame);
    let format = transfers
        .first()
        .and_then(|&at| placement_field(&frame, at + 3, "f"));
    session.send(b"p");
    let (after, _) = next_marker(&session, b"KITTY=", framed);
    session.send(b"q");
    let status = session.wait_exit();

    assert_eq!(before, "File,Raw,Unsupported,None", "before any transfer");
    assert_eq!(transfers.len(), 1, "one transfer of image 7 in the frame");
    assert_eq!(format, Some(100), "the transfer sends the PNG unchanged");
    assert_eq!(
        after, "File,Png,Unsupported,Unavailable",
        "after the transfer"
    );
    assert!(
        status.success(),
        "fixture exited unsuccessfully: {status:?}"
    );
}

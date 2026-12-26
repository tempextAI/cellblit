//! Input filtering and terminal-command tests.

#[cfg(unix)]
use super::super::arm_terminal;
use super::super::{
    RenderCommand, RenderReply, TerminalArm, ThreadedRenderStats, ThreadedRenderer,
    filter_terminal_input,
};
use super::support::{CapturingWriter, disconnected_test_renderer, test_threaded_renderer};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::terminal::{ColorScheme, ScannedInput, Terminal, TerminalResponse};
use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Instant;

/// Upstream #1034: probe replies delivered to the application were typed
/// into it and, after teardown, into the shell.
#[test]
fn filter_terminal_input_keeps_probe_replies_out_of_application_bytes() {
    let mut terminal = Terminal::new(CapturingWriter(Rc::new(RefCell::new(Vec::new()))));
    // Run as outside tmux even if the test shell is in tmux, where DA1 is ignored.
    terminal.capabilities_mut().tmux = false;

    // "a", a DA1 reply, Up arrow, "b" — one read, as a terminal delivers it.
    let scanned = filter_terminal_input(&mut terminal, b"a\x1b[?62;4c\x1b[Ab", false);

    assert_eq!(scanned.passthrough, b"a\x1b[Ab");
    assert_eq!(scanned.responses.len(), 1);
    assert!(
        terminal.take_capabilities_changed(),
        "the DA1 reply reports sixel support, which must force a repaint"
    );
}

#[test]
fn filter_terminal_input_releases_a_lone_escape_on_timeout() {
    let mut terminal = Terminal::new(CapturingWriter(Rc::new(RefCell::new(Vec::new()))));

    // A lone ESC could still become a probe reply, so it is held back.
    let held = filter_terminal_input(&mut terminal, b"\x1b", false);
    assert!(
        held.passthrough.is_empty(),
        "expected empty, got {:?}",
        held.passthrough
    );
    // On a read timeout no terminator is coming; the key must be released.
    assert_eq!(
        filter_terminal_input(&mut terminal, b"", true).passthrough,
        b"\x1b"
    );
}

fn send_reply(tx: &mpsc::SyncSender<RenderReply>, reply: RenderReply) -> io::Result<()> {
    tx.send(reply)
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "queue render thread reply"))
}

fn recv_cmd(rx: &mpsc::Receiver<RenderCommand>) -> io::Result<RenderCommand> {
    rx.recv()
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "receive render thread command"))
}

#[test]
fn filter_input_round_trips_through_the_render_thread() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut renderer = ThreadedRenderer {
        tx,
        rx,
        handle: None,
        back_buffer: Some(OptimizedBuffer::new(1, 1)),
        grapheme_pool: GraphemePool::new(),
        link_pool: LinkPool::new(),
        width: 1,
        height: 1,
        background: Rgba::BLACK,
        stats: ThreadedRenderStats::default(),
        throughput: crate::renderer::RenderThroughputStats::default(),
        last_present_at: Instant::now(),
        sync_output_override: None,
        remote_override: None,
        scroll_optimization: false,
    };
    send_reply(
        &render_tx,
        RenderReply::InputFiltered(ScannedInput {
            responses: vec![TerminalResponse::ColorSchemeChange { dark: true }],
            passthrough: b"a".to_vec(),
        }),
    )?;

    let mut responses = Vec::new();
    let filtered = renderer.filter_input_with_responses(b"a\x1b[?62;4c", |response| {
        responses.push(response.clone());
    })?;

    assert_eq!(filtered, b"a");
    assert_eq!(
        responses,
        vec![TerminalResponse::ColorSchemeChange { dark: true }]
    );
    let RenderCommand::FeedInput {
        bytes,
        release_pending,
    } = recv_cmd(&render_rx)?
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected FeedInput command",
        ));
    };
    assert_eq!(bytes, b"a\x1b[?62;4c");
    assert!(!release_pending);
    Ok(())
}

#[test]
fn palette_query_round_trips_through_the_render_thread() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut renderer = disconnected_test_renderer(tx, rx);
    send_reply(&render_tx, RenderReply::TerminalQueryComplete(Ok(())))?;

    renderer.request_terminal_palette(16)?;

    let RenderCommand::RequestPalette { size: first_size } = recv_cmd(&render_rx)? else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected RequestPalette command",
        ));
    };
    assert_eq!(first_size, 16);

    // Differential check: distinct size and render-thread write error survive the round trip.
    send_reply(
        &render_tx,
        RenderReply::TerminalQueryComplete(Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "palette write blocked",
        ))),
    )?;

    let Err(error) = renderer.request_terminal_palette(256) else {
        return Err(io::Error::other(
            "expected render thread write error to propagate",
        ));
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);

    let RenderCommand::RequestPalette { size: second_size } = recv_cmd(&render_rx)? else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected second RequestPalette",
        ));
    };
    assert_eq!(second_size, 256);
    assert_ne!(first_size, second_size);
    Ok(())
}

#[test]
fn theme_mode_state_is_observable_after_actual_render_thread_filtering() -> io::Result<()> {
    let mut renderer = test_threaded_renderer(1, 1);
    let mut responses = Vec::new();
    let filtered =
        renderer.filter_input_with_responses(b"a\x1b]11;#ffffff\x1b\\b", |response| {
            responses.push(response.clone());
        })?;

    assert_eq!(filtered, b"ab");
    assert!(matches!(
        responses.as_slice(),
        [TerminalResponse::Color { index: 11, .. }]
    ));
    assert_eq!(renderer.color_scheme()?, ColorScheme::Light);
    renderer.shutdown()?;
    Ok(())
}

/// The arming request has to reach the render thread's real terminal.
/// Reaching it is what the [`io::ErrorKind::InvalidInput`] proves: that
/// error comes from the terminal refusing to arm without the raw-mode
/// guard, not from a stub that reports failure unconditionally.
// Unix-only: the restore handlers need termios and signals; elsewhere
// arming reports `Unsupported` instead of `InvalidInput`.
#[cfg(unix)]
#[test]
fn arm_terminal_dispatches_to_the_render_threads_terminal() -> io::Result<()> {
    let mut terminal = Terminal::new(CapturingWriter(Rc::new(RefCell::new(Vec::new()))));

    assert!(!terminal.is_raw_mode());
    let Err(error) = arm_terminal(&mut terminal, TerminalArm::SuspendHandler) else {
        return Err(io::Error::other(
            "arming without the raw-mode guard cannot succeed",
        ));
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    Ok(())
}

#[test]
fn install_suspend_handler_round_trips_to_the_render_thread() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut renderer = disconnected_test_renderer(tx, rx);
    send_reply(
        &render_tx,
        RenderReply::TerminalArmed(Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "raw mode is not active",
        ))),
    )?;

    let Err(error) = renderer.install_suspend_handler() else {
        return Err(io::Error::other(
            "render thread reported raw mode is not active",
        ));
    };

    // The terminal's own error kind survives the channel round trip, so a
    // caller can tell "raw mode is not active" from "thread is gone".
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    let RenderCommand::ArmTerminal(arm) = recv_cmd(&render_rx)? else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected ArmTerminal command",
        ));
    };
    assert_eq!(arm, TerminalArm::SuspendHandler);
    Ok(())
}

#[test]
fn is_raw_mode_round_trips_to_the_render_thread() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let renderer = disconnected_test_renderer(tx, rx);
    send_reply(&render_tx, RenderReply::RawMode(true))?;

    let raw = renderer.is_raw_mode()?;
    assert!(raw);
    assert!(matches!(recv_cmd(&render_rx)?, RenderCommand::QueryRawMode));

    send_reply(&render_tx, RenderReply::RawMode(false))?;
    let not_raw = renderer.is_raw_mode()?;
    assert!(!not_raw);
    assert_ne!(raw, not_raw);
    assert!(matches!(recv_cmd(&render_rx)?, RenderCommand::QueryRawMode));
    Ok(())
}

#[test]
fn arming_reports_broken_pipe_when_the_render_thread_is_gone() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    drop(render_rx);
    let (_render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let mut renderer = disconnected_test_renderer(tx, rx);

    let Err(error) = renderer.install_panic_hook() else {
        return Err(io::Error::other("there is no render thread to arm"));
    };
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    Ok(())
}

//! Statistics, frame, and present round-trip tests.

use super::super::{
    RenderCommand, RenderReply, ThreadedRenderStats, ThreadedRenderer, render_diff, render_full,
};
use super::support::CapturingWriter;
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::{BufferDiff, FrameSideband, RendererOptions};
use crate::terminal::Terminal;
use crate::{Cell, Style};
use std::cell::RefCell;
use std::io;
use std::mem;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn test_stats_default() {
    let stats = ThreadedRenderStats::default();
    assert_eq!(stats.frames, 0);
    assert_eq!(stats.last_frame_cells, 0);
    assert_eq!(stats.last_frame_time, Duration::ZERO);
    assert!(stats.fps.abs() < f32::EPSILON);
}

#[test]
fn test_stats_clone() {
    let stats = ThreadedRenderStats {
        frames: 100,
        fps: 60.0,
        last_frame_cells: 1920,
        last_frame_time: Duration::from_millis(16),
    };

    let cloned = stats.clone();
    assert_eq!(cloned.frames, 100);
    assert!((cloned.fps - 60.0).abs() < f32::EPSILON);
    assert_eq!(cloned.last_frame_cells, 1920);
    assert_eq!(cloned.last_frame_time, Duration::from_millis(16));
}

#[test]
fn test_stats_debug() {
    let stats = ThreadedRenderStats::default();
    let debug_str = format!("{stats:?}");
    assert!(debug_str.contains("ThreadedRenderStats"));
    assert!(debug_str.contains("frames"));
    assert!(debug_str.contains("fps"));
}

#[test]
fn test_render_command_sizes() {
    // Verify enum variants don't cause unexpected memory bloat.
    // The enum should be reasonable in size (buffers are large but that's expected).
    use std::mem::size_of;

    // Commands contain full buffers, so they're necessarily large.
    // This test documents the current size rather than asserting a specific limit.
    let cmd_size = size_of::<RenderCommand>();
    eprintln!("[TEST] RenderCommand size: {cmd_size} bytes");
    // Should be dominated by OptimizedBuffer + GraphemePool + LinkPool
    assert!(cmd_size > 0);

    let reply_size = size_of::<RenderReply>();
    eprintln!("[TEST] RenderReply size: {reply_size} bytes");
    assert!(reply_size > 0);
}

#[test]
fn test_render_options_default() {
    let opts = RendererOptions::default();
    assert!(opts.use_alt_screen);
    assert!(opts.hide_cursor);
    assert!(opts.enable_mouse);
    assert!(opts.query_capabilities);
}

#[test]
fn test_render_options_custom() {
    let opts = RendererOptions {
        use_alt_screen: false,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: false,
    };
    assert!(!opts.use_alt_screen);
    assert!(!opts.hide_cursor);
    assert!(!opts.enable_mouse);
    assert!(!opts.query_capabilities);
}

#[test]
fn test_render_full_uses_terminal_writer() -> io::Result<()> {
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(CapturingWriter(Rc::clone(&output)));
    terminal.capabilities_mut().sync_output = true;

    let mut buffer = OptimizedBuffer::new(1, 1);
    buffer.set(0, 0, Cell::new('X', Style::NONE));
    let sideband = FrameSideband::new(b"before".to_vec(), b"after".to_vec());
    render_full(
        &mut terminal,
        &mut Vec::new(),
        &mut Vec::new(),
        &buffer,
        &GraphemePool::new(),
        &LinkPool::new(),
        Some(&sideband),
        true,
    )?;

    let captured = output.borrow();
    let begin = crate::ansi::sequences::sync::BEGIN.as_bytes();
    let end = crate::ansi::sequences::sync::END.as_bytes();
    assert!(captured.starts_with(begin));
    assert!(captured.ends_with(end));
    let frame = &captured[begin.len()..captured.len() - end.len()];
    assert!(frame.starts_with(b"before"));
    assert!(frame.ends_with(b"after"));
    assert!(frame[b"before".len()..frame.len() - b"after".len()].contains(&b'X'));
    Ok(())
}

#[test]
fn render_full_honors_forced_synchronized_over_detection() -> io::Result<()> {
    // The synchronized decision is a parameter, not a read of the
    // terminal's detected capability. A consumer forcing it on through
    // ThreadedRenderer::set_synchronized_output must bracket the frame even
    // when detection says off (cellblit: threaded sync override).
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(CapturingWriter(Rc::clone(&output)));
    terminal.capabilities_mut().sync_output = false; // detection: off

    let mut buffer = OptimizedBuffer::new(1, 1);
    buffer.set(0, 0, Cell::new('X', Style::NONE));

    render_full(
        &mut terminal,
        &mut Vec::new(),
        &mut Vec::new(),
        &buffer,
        &GraphemePool::new(),
        &LinkPool::new(),
        None,
        true, // forced on despite detection
    )?;

    let captured = output.borrow();
    let begin = crate::ansi::sequences::sync::BEGIN.as_bytes();
    let end = crate::ansi::sequences::sync::END.as_bytes();
    assert!(
        captured.starts_with(begin),
        "forced synchronized=true did not emit the begin bracket"
    );
    assert!(
        captured.ends_with(end),
        "forced synchronized=true did not emit the end bracket"
    );
    Ok(())
}

#[test]
fn test_render_diff_emits_sideband_for_unchanged_cells() -> io::Result<()> {
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(CapturingWriter(Rc::clone(&output)));
    terminal.capabilities_mut().sync_output = false;
    let sideband = FrameSideband::new(b"before".to_vec(), b"after".to_vec());

    render_diff(
        &mut terminal,
        &mut Vec::new(),
        &mut Vec::new(),
        &OptimizedBuffer::new(1, 1),
        &GraphemePool::new(),
        &LinkPool::new(),
        &BufferDiff::with_capacity(0),
        Some(&sideband),
        false,
    )?;

    let captured = output.borrow();
    assert!(captured.starts_with(b"before"));
    assert!(captured.ends_with(b"after"));
    Ok(())
}

/// An unchanged frame on the render thread must put no bytes on the
/// terminal: no cursor home, no reset, no synchronized-output brackets.
///
/// Each frame does what the render thread does for a present that neither
/// scrolls nor repaints in full: diff the presented buffer against the
/// front buffer, write the diff, swap the two. The application draws the
/// same cell every frame, as an immediate-mode caller does.
#[test]
fn unchanged_frames_write_nothing_after_settling() -> io::Result<()> {
    fn frame(
        terminal: &mut Terminal<CapturingWriter>,
        front: &mut OptimizedBuffer,
        back: &mut OptimizedBuffer,
        diff: &mut BufferDiff,
    ) -> io::Result<()> {
        diff.compute_into(front, back).map_err(io::Error::from)?;
        render_diff(
            terminal,
            &mut Vec::new(),
            &mut Vec::new(),
            back,
            &GraphemePool::new(),
            &LinkPool::new(),
            diff,
            None,
            true,
        )?;
        mem::swap(front, back);
        Ok(())
    }

    let output = Rc::new(RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(CapturingWriter(Rc::clone(&output)));
    let mut front = OptimizedBuffer::new(4, 2);
    let mut back = OptimizedBuffer::new(4, 2);
    let mut diff = BufferDiff::with_capacity(0);
    let drawn = Cell::new('Z', Style::NONE);

    for _ in 0..3 {
        back.set(0, 0, drawn);
        frame(&mut terminal, &mut front, &mut back, &mut diff)?;
    }
    let settled = output.borrow().len();
    assert!(settled > 0, "the frame that drew should have written bytes");

    for _ in 0..10 {
        back.set(0, 0, drawn);
        frame(&mut terminal, &mut front, &mut back, &mut diff)?;
    }
    let idle_bytes = output.borrow()[settled..].len();
    assert_eq!(idle_bytes, 0, "ten unchanged frames must write no bytes");

    back.set(0, 0, drawn);
    back.set(1, 0, Cell::new('Y', Style::NONE));
    frame(&mut terminal, &mut front, &mut back, &mut diff)?;
    assert!(
        output.borrow()[settled..].contains(&b'Y'),
        "a frame with a changed cell must still draw it"
    );
    Ok(())
}

#[test]
fn test_public_present_methods_dispatch_optional_sideband() -> io::Result<()> {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
    let handle = thread::spawn(move || {
        for expect_sideband in [false, true] {
            let Ok(command) = render_rx.recv() else {
                return;
            };
            let RenderCommand::Present {
                buffer,
                grapheme_pool,
                link_pool,
                sideband,
                ..
            } = command
            else {
                return;
            };
            let matches_expected = if expect_sideband {
                sideband.as_ref().is_some_and(|output| {
                    output.before_cells() == b"before" && output.after_cells() == b"after"
                })
            } else {
                sideband.is_none()
            };
            let result = if matches_expected {
                Ok(0)
            } else {
                Err(io::Error::other("unexpected frame sideband"))
            };
            let _ = render_tx.send(RenderReply::FrameComplete {
                buffer,
                grapheme_pool,
                link_pool,
                bytes_written: 0,
                result,
            });
        }
    });
    let mut renderer = ThreadedRenderer {
        tx,
        rx,
        handle: Some(handle),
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
    let grapheme_id = renderer.grapheme_pool.alloc("👩‍💻");
    let link_id = renderer.link_pool.alloc("https://example.com");

    renderer.present()?;
    renderer.present_with_sideband(FrameSideband::new(b"before".to_vec(), b"after".to_vec()))?;
    if let Some(handle) = renderer.handle.take() {
        handle
            .join()
            .map_err(|_| io::Error::other("test render thread panicked"))?;
    }
    assert_eq!(renderer.stats.frames, 2);
    assert_eq!(renderer.grapheme_pool.get(grapheme_id), Some("👩‍💻"));
    assert_eq!(renderer.link_pool.get(link_id), Some("https://example.com"));
    Ok(())
}

#[test]
fn test_present_restores_resources_when_render_thread_is_disconnected() {
    let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
    drop(render_rx);
    let (_render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);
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
    let grapheme_id = renderer.grapheme_pool.alloc("👩‍💻");
    let link_id = renderer.link_pool.alloc("https://example.com");
    renderer.buffer().set(0, 0, Cell::new('X', Style::NONE));

    let result =
        renderer.present_with_sideband(FrameSideband::new(b"before".to_vec(), b"after".to_vec()));

    assert!(matches!(
        result,
        Err(ref error) if error.kind() == io::ErrorKind::BrokenPipe
    ));
    assert_eq!(
        renderer
            .buffer()
            .get(0, 0)
            .and_then(|cell| cell.content.as_char()),
        Some('X')
    );
    assert_eq!(renderer.grapheme_pool.get(grapheme_id), Some("👩‍💻"));
    assert_eq!(renderer.link_pool.get(link_id), Some("https://example.com"));
    assert_eq!(renderer.stats.frames, 0);
}

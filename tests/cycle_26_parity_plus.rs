//! Cycle 26 Parity+ end-to-end verification tests (ordered by estate impact).
//!
//! Covers:
//! - P26-1: Atomic synchronized split-footer replay reset (`anomalyco/opentui`
//!   issue #1631) — zero unsynchronized blank-screen flash and single-frame
//!   replay drain.
//! - P26-2: Multi-screen selection drag auto-scroll across `ScrollBoxRenderable`
//!   and `TerminalRenderable` plus idempotent `CliRenderer::request_selection_update`
//!   (`anomalyco/opentui` issues #1930 and #1757).
//! - P26-3: Word-wrapped `EditorView` and `TextareaRenderable` preserve trailing
//!   spaces past the wrap edge and advance the cursor instead of clamping it
//!   (`anomalyco/opentui` issue #1789).
//! - P26-4: Complete `TextTableRenderable` multi-cell word/line selection bounds,
//!   untouched neighbor isolation, and interior whitespace preservation
//!   (`anomalyco/opentui` PR #2310).
//! - P26-5: Exposed `tab_width` and `first_line_indent` (positive first-line and
//!   negative hanging indent) across `TextBufferView`, `EditorView`, `CodeView`,
//!   `TextRenderable`, `CodeRenderable`, and `TextareaRenderable`
//!   (`anomalyco/opentui` issue #2077).

use std::error::Error;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::input::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::renderer::{
    Rect, ScreenMode, SplitFooterReplayResetOptions, SynchronizedOutputMode,
};
use cellblit::retained::{
    CliRenderer, CliRendererConfig, CodeOptions, CodeRenderable, ExternalOutputMode, InputOptions,
    Renderable, RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility,
    TextRenderable, TextTableOptions, TextTableRenderable, TextareaOptions, TextareaRenderable,
    create_headless_renderer,
};
use cellblit::text::{
    CodeView, EditBuffer, EditorView, SelectionBehavior, TextBuffer, TextBufferView, TextChunk,
    WrapMode,
};
use cellblit::{CellContent, OptimizedBuffer};

type TestResult = Result<(), Box<dyn Error>>;

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>, Arc<std::sync::atomic::AtomicBool>);

impl SharedWriter {
    fn take_bytes(&self) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| io::Error::other("writer mutex poisoned"))?;
        Ok(std::mem::take(&mut *guard))
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // Exercise short writes. A requested failure comes after a partial prefix.
        let mut bytes = self
            .0
            .lock()
            .map_err(|_| io::Error::other("writer mutex poisoned"))?;
        if !bytes.is_empty() && self.1.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return Err(io::Error::other("injected write failure"));
        }
        let count = buf.len().min(7);
        bytes.extend_from_slice(&buf[..count]);
        drop(bytes);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn plain_chunk(text: &str) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: None,
    }
}

fn row_chars(buffer: &OptimizedBuffer, y: u32, width: u32) -> String {
    let mut out = String::new();
    for x in 0..width {
        if let Some(cell) = buffer.get(x, y) {
            match cell.content {
                CellContent::Char(ch) => out.push(ch),
                CellContent::Empty => out.push(' '),
                _ => out.push('?'),
            }
        }
    }
    out
}

/// P26-1 (`anomalyco/opentui` issue #1631):
/// Deferred split-footer replay reset holds the screen clear until the next
/// frame so the erase, all replayed scrollback rows (even beyond the 64-commit
/// steady-state batch cap), and the footer emit atomically inside a single
/// `ESC[?2026h ... ESC[?2026l]` synchronized update with zero bare bytes
/// outside sync brackets.
#[test]
fn p26_1_synchronized_atomic_split_footer_replay() -> TestResult {
    const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
    const SYNC_END: &[u8] = b"\x1b[?2026l";

    let sink = SharedWriter::default();
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 40,
            height: 10,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        3,
        Box::new(sink.clone()),
    )?;
    cli.set_synchronized_output_mode(SynchronizedOutputMode::On);
    cli.root().add(Box::new(TextRenderable::new(
        "footer",
        "FOOTER-READY",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));
    cli.render_frame()?;
    let _ = sink.take_bytes()?;

    // Write initial scrollback and drain it.
    cli.capture_stdout_to_scrollback("old-0\nold-1\n")?;
    cli.render_frame()?;
    let _ = sink.take_bytes()?;

    // 1. Deferred atomic replay: reset emits ZERO bytes until the replay frame renders.
    cli.reset_split_footer_for_replay_with(
        SplitFooterReplayResetOptions::new()
            .with_clear_saved_lines(true)
            .with_defer_until_next_frame(true),
    )?;
    let immediate_bytes = sink.take_bytes()?;
    assert!(
        immediate_bytes.is_empty(),
        "deferred split-footer replay reset must emit zero bare bytes before the replay frame; got {} bytes",
        immediate_bytes.len()
    );

    // Queue 70 distinct replay commits (exceeds the 64-commit per-frame cap).
    for idx in 0..70 {
        cli.capture_stdout_to_scrollback(&format!("replay-row-{idx:02}\n"))?;
    }
    cli.render_frame()?;
    assert!(
        cli.scrollback_queue().is_empty(),
        "deferred replay frame must drain all 70 replay commits in one frame"
    );

    let frame_bytes = sink.take_bytes()?;
    assert!(
        frame_bytes.starts_with(SYNC_BEGIN),
        "deferred replay frame must start with ESC[?2026h"
    );
    assert!(
        frame_bytes.ends_with(SYNC_END),
        "deferred replay frame must end with ESC[?2026l]"
    );
    assert_eq!(
        frame_bytes
            .windows(SYNC_BEGIN.len())
            .filter(|w| *w == SYNC_BEGIN)
            .count(),
        1,
        "deferred replay must emit inside a single synchronized update block"
    );
    assert_eq!(
        frame_bytes
            .windows(SYNC_END.len())
            .filter(|w| *w == SYNC_END)
            .count(),
        1,
        "deferred replay must end the synchronized update exactly once"
    );
    assert!(
        find_bytes(&frame_bytes, b"\x1b[2J").is_some(),
        "deferred replay frame must contain ESC[2J screen clear"
    );
    assert!(
        find_bytes(&frame_bytes, b"\x1b[3J").is_some(),
        "deferred replay with clear_saved_lines must contain ESC[3J"
    );
    let mut rows = frame_bytes
        .windows(b"replay-row-00".len())
        .filter(|row| row.starts_with(b"replay-row-"));
    for idx in 0..70 {
        let expected = format!("replay-row-{idx:02}");
        assert_eq!(
            rows.next(),
            Some(expected.as_bytes()),
            "expected {expected}"
        );
    }
    assert_eq!(rows.next(), None, "unexpected extra replay row");
    assert!(find_bytes(&frame_bytes, b"FOOTER-READY").is_some());

    // 2. Immediate replay reset (default defer_until_next_frame=false) still writes
    // immediately AND wraps the erase in ESC[?2026h ... ESC[?2026l] when sync is on.
    cli.reset_split_footer_for_replay(false)?;
    let sync_immediate = sink.take_bytes()?;
    assert!(
        sync_immediate.starts_with(SYNC_BEGIN)
            && sync_immediate.ends_with(SYNC_END)
            && find_bytes(&sync_immediate, b"\x1b[2J").is_some(),
        "immediate replay reset with synchronized output enabled must bracket its erase in DEC 2026"
    );

    // 3. Negative control: when synchronized output is explicitly Off, deferred replay
    // still lands in one frame without emitting DEC 2026 brackets.
    cli.set_synchronized_output_mode(SynchronizedOutputMode::Off);
    cli.reset_split_footer_for_replay_with(
        SplitFooterReplayResetOptions::new().with_defer_until_next_frame(true),
    )?;
    assert_eq!(sink.take_bytes()?, b"");
    cli.capture_stdout_to_scrollback("unsync-row-0\n")?;
    cli.render_frame()?;
    let unsync_frame = sink.take_bytes()?;
    assert!(
        find_bytes(&unsync_frame, SYNC_BEGIN).is_none()
            && find_bytes(&unsync_frame, SYNC_END).is_none()
            && find_bytes(&unsync_frame, b"\x1b[2J").is_some()
            && find_bytes(&unsync_frame, b"unsync-row-0").is_some(),
        "deferred replay with sync Off must emit no DEC 2026 brackets while keeping clear + rows atomic"
    );

    // 4. Closing before the next frame must erase only the displayed footer.
    let mut vt = vt100::Parser::new(10_u16.try_into()?, 40_u16.try_into()?, 0);
    vt.process(&unsync_frame);
    cli.capture_stdout_to_scrollback("keep-this-row\n")?;
    cli.render_frame()?;
    vt.process(&sink.take_bytes()?);
    let before = vt.screen().contents();
    assert!(before.contains("keep-this-row") && before.contains("FOOTER-READY"));

    cli.set_synchronized_output_mode(SynchronizedOutputMode::On);
    cli.reset_split_footer_for_replay_with(
        SplitFooterReplayResetOptions::new()
            .with_clear_saved_lines(true)
            .with_defer_until_next_frame(true),
    )?;
    assert_eq!(sink.take_bytes()?, b"");
    cli.try_destroy()?;
    let cleanup = sink.take_bytes()?;
    assert!(find_bytes(&cleanup, b"\x1b[2J").is_none());
    assert!(find_bytes(&cleanup, b"\x1b[3J").is_none());
    vt.process(&cleanup);
    assert_eq!(
        vt.screen().contents(),
        "unsync-row-0\nkeep-this-row",
        "cancelling replay must preserve output above the last displayed footer"
    );

    Ok(())
}

#[test]
fn deferred_replay_transports_preserve_order_and_retry_after_write_error() -> TestResult {
    use cellblit::Style;
    use cellblit::renderer::{Renderer, RendererOptions, ThreadedRenderer};

    let options = RendererOptions::default().with_query_capabilities(false);
    let a = SharedWriter::default();
    let b = SharedWriter::default();
    let mut direct =
        Renderer::new_split_footer_with_writer(40, 10, 2, options, Box::new(a.clone()))?;
    let mut worker =
        ThreadedRenderer::new_split_footer_with_writer(40, 10, 2, options, Box::new(b.clone()))?;
    direct.set_synchronized_output_mode(SynchronizedOutputMode::On);
    worker.set_synchronized_output_mode(SynchronizedOutputMode::On)?;
    let reset = SplitFooterReplayResetOptions::new().with_defer_until_next_frame(true);
    for count in [0, 1, 64, 65, 70] {
        if count == 64 {
            direct.resize(42, 11)?;
            worker.resize(42, 11)?;
        }
        a.take_bytes()?;
        b.take_bytes()?;
        direct.reset_split_footer_for_replay_with(reset)?;
        worker.reset_split_footer_for_replay_with(reset)?;
        for index in 0..count {
            let mut row = OptimizedBuffer::new(40, 1);
            row.draw_text(0, 0, &format!("row-{index:02}"), Style::NONE);
            direct.append_above_footer(row.clone(), vec![6], true, true)?;
            worker.append_above_footer(row, vec![6], true, true)?;
        }
        direct.buffer().draw_text(0, 0, "READY", Style::NONE);
        worker.buffer().draw_text(0, 0, "READY", Style::NONE);
        for sink in [&a, &b] {
            assert_eq!(sink.take_bytes()?, b"");
            sink.1
                .store(count == 65, std::sync::atomic::Ordering::Relaxed);
        }
        if count == 65 {
            assert!(direct.present().is_err());
            assert!(worker.present().is_err());
            for sink in [&a, &b] {
                let partial = sink.take_bytes()?;
                assert_ne!(partial, b"");
                assert!(find_bytes(&partial, b"row-").is_none());
            }
        }
        direct.present()?;
        worker.present()?;
        for bytes in [a.take_bytes()?, b.take_bytes()?] {
            assert!(bytes.starts_with(b"\x1b[?2026h") && bytes.ends_with(b"\x1b[?2026l"));
            for tag in [
                b"\x1b[?2026h".as_slice(),
                b"\x1b[?2026l",
                b"\x1b[2J",
                b"READY",
            ] {
                assert_eq!(
                    bytes.windows(tag.len()).filter(|w| *w == tag).count(),
                    1,
                    "{count} rows, tag {tag:?}"
                );
            }
            let mut rows = bytes.windows(6).filter(|w| w.starts_with(b"row-"));
            for index in 0..count {
                assert_eq!(rows.next(), Some(format!("row-{index:02}").as_bytes()));
            }
            assert!(rows.next().is_none());
        }
    }
    // Brackets plus this sideband alone fill the entire frame. A permanent
    // hold would never send it or report it, even on an unchanged frame.
    direct.set_max_frame_bytes(Some(1024));
    direct.reset_split_footer_for_replay_with(reset)?;
    direct.present_with_sideband(cellblit::renderer::FrameSideband::new(
        vec![b'Z'; 1008],
        Vec::new(),
    ))?;
    let mut output = a.take_bytes()?;
    for _ in 0..2 {
        direct.present()?;
        output.extend(a.take_bytes()?);
    }
    let delivered = output.windows(1008).any(|w| w == [b'Z'; 1008]);
    assert_eq!(u64::from(delivered) + direct.dropped_frames(), 1);

    // Reject an oversized payload without consuming the worker's fitting row.
    let mut retained = OptimizedBuffer::new(40, 1);
    retained.draw_text(0, 0, "retained", Style::NONE);
    worker.append_above_footer(retained, vec![8], true, true)?;
    let oversized = cellblit::renderer::FrameSideband::new(
        vec![b'Z'; cellblit::renderer::DEFAULT_MAX_FRAME_BYTES],
        Vec::new(),
    );
    assert!(worker.present_with_sideband(oversized.clone()).is_err());
    assert_eq!(b.take_bytes()?, b"");
    worker.present()?;
    assert!(find_bytes(&b.take_bytes()?, b"retained").is_some());
    // The same limit applies after the last queued row has drained.
    assert!(worker.present_with_sideband(oversized).is_err());
    assert_eq!(b.take_bytes()?.len(), 0);

    for sink in [&a, &b] {
        sink.1.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    assert!(direct.reset_split_footer_for_replay(false).is_err());
    assert!(worker.reset_split_footer_for_replay(false).is_err());
    for sink in [&a, &b] {
        assert!(sink.take_bytes()?.ends_with(b"\x1b[?2026l"));
    }
    direct.reset_split_footer_for_replay_with(reset)?;
    worker.reset_split_footer_for_replay_with(reset)?;
    let mut row = OptimizedBuffer::new(40, 1);
    row.draw_text(0, 0, "cancelled", Style::NONE);
    direct.append_above_footer(row.clone(), vec![9], true, true)?;
    worker.append_above_footer(row, vec![9], true, true)?;
    direct.cleanup()?;
    worker.shutdown()?;
    for bytes in [a.take_bytes()?, b.take_bytes()?] {
        assert!(find_bytes(&bytes, b"cancelled").is_none());
        assert!(find_bytes(&bytes, b"\x1b[2J").is_none());
    }
    Ok(())
}

#[test]
fn deferred_replay_respects_frame_limit_and_accounts_for_rows() -> TestResult {
    use cellblit::Style;
    use cellblit::renderer::{Renderer, RendererOptions};

    let reset = SplitFooterReplayResetOptions::new().with_defer_until_next_frame(true);
    // Only the second append moves the footer. Retrying the first append
    // alone must not charge it for an unnecessary 512-cell repaint.
    let output = SharedWriter::default();
    let mut direct = Renderer::new_split_footer_with_writer(
        512,
        10,
        1,
        RendererOptions::default().with_query_capabilities(false),
        Box::new(output.clone()),
    )?;
    direct.set_synchronized_output_mode(SynchronizedOutputMode::On);
    direct.set_max_frame_bytes(Some(1024));
    for top in [2, 1] {
        direct.reset_split_footer_for_replay_with(reset)?;
        if top == 2 {
            direct.append_above_footer(OptimizedBuffer::new(1, 1), vec![0], false, true)?;
        }
        // Start with the same background that present leaves in the next buffer.
        direct.clear();
        direct.present()?;
        output.take_bytes()?;
        let mut body = OptimizedBuffer::new(512, 1);
        body.draw_text(0, 0, &"X".repeat(500), Style::NONE);
        direct.append_above_footer(body, vec![500], false, false)?;
        let mut tail = OptimizedBuffer::new(1, 1);
        tail.draw_text(0, 0, "Y", Style::NONE);
        direct.append_above_footer(tail, vec![1], false, true)?;
        direct.present()?;
        let first = output.take_bytes()?;
        assert!(first.len() <= 1024);
        assert!(
            find_bytes(&first, &[b'X'; 500]).is_some(),
            "footer top {top}"
        );
        assert!(find_bytes(&first, b"Y").is_none());
        direct.present()?;
        assert!(find_bytes(&output.take_bytes()?, b"Y").is_some());
        assert_eq!(direct.dropped_frames(), 0);
    }
    // A dropped moving append cannot leave placement bytes for the old rows.
    direct.set_max_frame_bytes(Some(256));
    direct.append_above_footer(OptimizedBuffer::new(1, 1), vec![0], false, true)?;
    direct.present_with_sideband(cellblit::renderer::FrameSideband::new(
        Vec::new(),
        b"old-placement".to_vec(),
    ))?;
    assert_eq!(direct.dropped_frames(), 1);
    assert_eq!(output.take_bytes()?, b"");
    direct.set_max_frame_bytes(Some(1024));
    direct.present()?;
    assert!(find_bytes(&output.take_bytes()?, b"old-placement").is_none());

    // On a fresh footer there is no previous frame to estimate repaint bytes.
    // Each row fits with the repaint, but the pair does not.
    let wide_sink = SharedWriter::default();
    let mut wide = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 512,
            height: 10,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            testing: true,
            ..CliRendererConfig::default()
        },
        1,
        Box::new(wide_sink.clone()),
    )?;
    wide.set_synchronized_output_mode(SynchronizedOutputMode::On);
    wide.set_max_frame_bytes(Some(1024));
    wide.reset_split_footer_for_replay_with(reset)?;
    let payloads = ["A".repeat(256), "B".repeat(256)];
    for payload in &payloads {
        wide.capture_stdout_to_scrollback(&format!("{payload}\n"))?;
    }
    for (index, payload) in payloads.iter().enumerate() {
        wide.render_frame()?;
        let bytes = wide_sink.take_bytes()?;
        assert_eq!(
            wide.dropped_frames(),
            0,
            "lost a fitting row on a wide footer"
        );
        assert!(bytes.len() <= 1024);
        assert_eq!(find_bytes(&bytes, b"\x1b[2J").is_some(), index == 0);
        assert!(find_bytes(&bytes, payload.as_bytes()).is_some());
        assert!(find_bytes(&bytes, payloads[1 - index].as_bytes()).is_none());
        if index == 0 {
            assert!(wide.needs_redraw(), "the deferred row needs another frame");
        }
    }
    // A reset that cannot fit must wait for a budget change, not request
    // more frames at the same limit just because a row is still queued.
    wide.set_max_frame_bytes(Some(256));
    wide.reset_split_footer_for_replay_with(reset)?;
    wide.capture_stdout_to_scrollback("waiting\n")?;
    let _ = wide.take_render_request();
    wide.render_frame()?;
    assert_eq!(wide_sink.take_bytes()?, b"");
    assert!(!wide.take_render_request());
    wide.set_max_frame_bytes(Some(1024));
    assert!(wide.take_render_request());
    wide.render_frame()?;
    assert!(find_bytes(&wide_sink.take_bytes()?, b"waiting").is_some());
    wide.try_destroy()?;

    let sink = SharedWriter::default();
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 40,
            height: 10,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            testing: true,
            ..CliRendererConfig::default()
        },
        2,
        Box::new(sink.clone()),
    )?;
    cli.set_synchronized_output_mode(SynchronizedOutputMode::On);
    cli.render_frame()?;
    sink.take_bytes()?;
    cli.set_max_frame_bytes(Some(1024));
    cli.reset_split_footer_for_replay_with(reset)?;
    for index in 0..70 {
        cli.capture_stdout_to_scrollback(&format!("bounded-{index:02}-example-row\n"))?;
    }
    let mut transcript = Vec::new();
    while !cli.scrollback_queue().is_empty() {
        let before = cli.scrollback_queue().len();
        cli.render_frame()?;
        let bytes = sink.take_bytes()?;
        assert!(bytes.len() <= 1024);
        assert!(cli.scrollback_queue().len() < before);
        assert_eq!(cli.dropped_frames(), 0, "lost rows in batch of {before}");
        assert!(bytes.starts_with(b"\x1b[?2026h") && bytes.ends_with(b"\x1b[?2026l"));
        assert_eq!(
            find_bytes(&bytes, b"\x1b[2J").is_some(),
            transcript.is_empty()
        );
        transcript.extend(bytes);
    }
    assert!(transcript.len() > 1024);
    let mut rows = transcript
        .windows(10)
        .filter(|w| w.starts_with(b"bounded-"));
    for index in 0..70 {
        assert_eq!(rows.next(), Some(format!("bounded-{index:02}").as_bytes()));
    }
    assert!(rows.next().is_none());
    // Only the reset and footer fit. Keep the first row for a later frame.
    cli.reset_split_footer_for_replay_with(reset)?;
    cli.render_frame()?;
    let reset_size = sink.take_bytes()?.len();
    cli.set_max_frame_bytes(Some(reset_size));
    cli.reset_split_footer_for_replay_with(reset)?;
    cli.capture_stdout_to_scrollback("retained-first-row\n")?;
    cli.render_frame()?;
    let clear = sink.take_bytes()?;
    assert!(find_bytes(&clear, b"\x1b[2J").is_some());
    assert_eq!(cli.scrollback_queue().len(), 1);
    cli.set_max_frame_bytes(Some(1024));
    cli.render_frame()?;
    assert!(find_bytes(&sink.take_bytes()?, b"retained-first-row").is_some());
    assert_eq!(cli.dropped_frames(), 0);
    cli.set_max_frame_bytes(Some(8));
    cli.reset_split_footer_for_replay_with(reset)?;
    cli.capture_stdout_to_scrollback("report-this-drop\n")?;
    cli.render_frame()?;
    assert_eq!(sink.take_bytes()?, b"");
    assert!(cli.scrollback_queue().is_empty());
    assert!(cli.dropped_frames() > 0);
    cli.set_max_frame_bytes(Some(1024));
    cli.render_frame()?;
    assert!(find_bytes(&sink.take_bytes()?, b"report-this-drop").is_none());

    // Switching away cancels the special replay drain, even after returning.
    cli.set_max_frame_bytes(None);
    cli.reset_split_footer_for_replay_with(reset)?;
    cli.set_screen_mode(ScreenMode::AlternateScreen)?;
    cli.set_screen_mode(ScreenMode::SplitFooter { footer_height: 2 })?;
    for index in 0..65 {
        cli.capture_stdout_to_scrollback(&format!("ordinary-{index}\n"))?;
    }
    cli.render_frame()?;
    assert_eq!(cli.scrollback_queue().len(), 1);
    cli.try_destroy()?;
    Ok(())
}

/// P26-2 (`anomalyco/opentui` issues #1930 and #1757):
/// Dragging a selection past a `ScrollBoxRenderable` viewport edge auto-scrolls
/// the box so selection spans multiple screens (including items scrolled above
/// the viewport), and `request_selection_update()` is idempotent over repeated
/// calls with a still pointer on a non-selectable sibling outside the viewport.
#[test]
fn p26_2_selection_drag_autoscroll_and_idempotent_update() -> TestResult {
    let mut renderer = create_headless_renderer(24, 10);

    let mut scroll_box = ScrollBoxRenderable::new(
        "chat-scroll",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(24),
            height: Some(4),
            ..RenderableOptions::default()
        },
        ScrollBoxOptions {
            content_width: 24,
            content_height: 12,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..ScrollBoxOptions::default()
        },
    );
    for row in 0..12u32 {
        scroll_box.add(Box::new(TextRenderable::new(
            format!("item-{row:02}"),
            format!("row-{row:02}-content"),
            RenderableOptions {
                left: 0,
                top: row as i32,
                width: Some(20),
                height: Some(1),
                ..RenderableOptions::default()
            },
        )));
    }
    renderer.root().add(Box::new(scroll_box));

    // Non-selectable status rule below the scrollbox (exact #1757 setup).
    let mut footer_rule = TextRenderable::new(
        "status-rule",
        "--- more below ---",
        RenderableOptions {
            left: 0,
            top: 5,
            width: Some(24),
            height: Some(1),
            ..RenderableOptions::default()
        },
    );
    footer_rule.set_selectable(false);
    renderer.root().add(Box::new(footer_rule));
    renderer.render_frame()?;

    // 1. Negative control: dragging strictly inside the ScrollBox must NOT auto-scroll.
    let _ = renderer.dispatch_mouse(&MouseEvent::press(0, 0, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        6,
        2,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    assert!(
        !renderer.step_selection_autoscroll(0.25),
        "pointer inside ScrollBox viewport must not trigger selection auto-scroll"
    );
    let scroll_top_inside = renderer
        .root()
        .get_as::<ScrollBoxRenderable>("chat-scroll")
        .map_or(u32::MAX, ScrollBoxRenderable::scroll_top);
    assert_eq!(scroll_top_inside, 0);

    // 2. Drag below the ScrollBox onto the non-selectable status rule (y=5) and step auto-scroll.
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        10,
        5,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    renderer.request_selection_update();
    assert!(
        !renderer
            .selected_text()
            .unwrap_or_default()
            .contains("row-04")
    );
    assert!(
        renderer.step_selection_autoscroll(0.1),
        "dragging below ScrollBox must auto-scroll on step_selection_autoscroll"
    );
    let scroll_top_after = renderer
        .root()
        .get_as::<ScrollBoxRenderable>("chat-scroll")
        .map_or(0, ScrollBoxRenderable::scroll_top);
    assert!(
        scroll_top_after >= 4,
        "auto-scroll must move past the first 4-row screen; scroll_top={scroll_top_after}"
    );
    renderer.render_frame()?;

    let multi_screen = renderer.selected_text().unwrap_or_default();
    assert!(
        multi_screen.contains("row-00-content")
            && multi_screen.contains("row-04-content")
            && multi_screen.contains("row-07-content"),
        "multi-screen selection must retain scrolled-off anchor rows through newly visible rows; got: {multi_screen:?}"
    );

    // 3. Issue #1757: calling request_selection_update() repeatedly while pointer sits
    // on the non-selectable sibling outside the ScrollBox must be idempotent and never empty selection.
    let baseline = renderer.selected_text().unwrap_or_default();
    assert!(!baseline.contains("row-11"));
    for step in 0..5 {
        renderer.request_selection_update();
        let after = renderer.selected_text().unwrap_or_default();
        assert_eq!(
            after, baseline,
            "request_selection_update call #{step} must stay idempotent without widening away selection"
        );
    }

    // 4. Issue #1757 ordering: calling request_selection_update() before content scrolls
    // and then rendering picks up the moved rows on that render.
    renderer.request_selection_update();
    if let Some(sb) = renderer
        .root()
        .get_as_mut::<ScrollBoxRenderable>("chat-scroll")
    {
        sb.set_scroll_top(8);
    }
    renderer.render_frame()?;
    let after_programmatic_scroll = renderer.selected_text().unwrap_or_default();
    assert!(
        after_programmatic_scroll.contains("row-00-content")
            && after_programmatic_scroll.contains("row-11-content"),
        "post-scroll render after request_selection_update must extend selection to row-11; got: {after_programmatic_scroll:?}"
    );

    // 5. Negative control: after releasing the drag, step_selection_autoscroll is a no-op.
    let _ = renderer.dispatch_mouse(&MouseEvent::release(10, 5, MouseButton::Left));
    assert!(
        !renderer.step_selection_autoscroll(0.25),
        "step_selection_autoscroll must return false once drag has ended"
    );

    Ok(())
}

/// P26-3 (`anomalyco/opentui` issue #1789):
/// Word-wrapped `EditorView` and `TextareaRenderable` keep trailing spaces typed
/// past the end of a full visual row visible on the continuation row and advance
/// the visual cursor instead of clamping it to the previous row edge.
#[test]
fn p26_3_textarea_word_wrap_trailing_spaces_and_cursor() -> TestResult {
    // 1. Direct EditorView repro matching issue #1789 (width=18, WrapMode::Word).
    let mut editor = EditorView::new(EditBuffer::with_text("abcde fghij klmno."));
    editor.set_wrap_mode(WrapMode::Word);
    editor.edit_buffer_mut().set_cursor_by_offset(18);
    editor.edit_buffer_mut().insert("    ");

    assert_eq!(
        editor.virtual_line_count(18, 6),
        2,
        "4 trailing spaces after a full 18-col line must create a second visual row"
    );
    let vc_after_spaces = editor.visual_cursor(18, 6);
    assert_eq!(
        (vc_after_spaces.visual_row, vc_after_spaces.visual_col),
        (1, 4),
        "visual cursor must advance onto continuation row col 4 after 4 trailing spaces"
    );

    // Backspace deletes one trailing space and moves cursor left on row 1.
    editor.edit_buffer_mut().delete_backward();
    let vc_after_bs = editor.visual_cursor(18, 6);
    assert_eq!(
        (vc_after_bs.visual_row, vc_after_bs.visual_col),
        (1, 3),
        "backspace must visibly step cursor from col 4 to col 3 on row 1"
    );

    // Typing ' ' then 'X' draws 'X' at col 4 of row 1 (after the 4 spaces), not col 0.
    editor.edit_buffer_mut().insert(" X");
    let mut buf = OptimizedBuffer::new(18, 4);
    editor.render_to(&mut buf, 0, 0, 18, 4);
    let row0 = row_chars(&buf, 0, 18);
    let row1 = row_chars(&buf, 1, 18);
    assert_eq!(row0, "abcde fghij klmno.");
    assert!(
        row1.starts_with("    X"),
        "continuation row must preserve the 4 leading spaces before 'X'; got: {row1:?}"
    );
    let vc_after_x = editor.visual_cursor(18, 6);
    assert_eq!((vc_after_x.visual_row, vc_after_x.visual_col), (1, 5));

    // 2. TextareaRenderable end-to-end check.
    let mut area = TextareaRenderable::new(
        "p26-area",
        RenderableOptions {
            width: Some(18),
            height: Some(4),
            ..Default::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: "abcde fghij klmno.    X".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.set_wrap_mode(WrapMode::Word);
    let mut area_buf = OptimizedBuffer::new(18, 4);
    area.render(&mut area_buf, 0.0);
    assert!(
        row_chars(&area_buf, 1, 18).starts_with("    X"),
        "TextareaRenderable must render trailing spaces before 'X' on continuation row"
    );

    // 3. Negative control: default read-only TextBufferView still omits trailing wrap
    // whitespace for prose layout parity, while preserve_wrap_whitespace(true) keeps it.
    let tb = TextBuffer::with_text("aaaa ");
    let default_view = TextBufferView::new(&tb)
        .viewport(0, 0, 4, 4)
        .wrap_mode(WrapMode::Word);
    assert_eq!(
        default_view.virtual_line_count(),
        1,
        "read-only TextBufferView default must keep prose trailing-space elision"
    );
    let preserved_view = TextBufferView::new(&tb)
        .viewport(0, 0, 4, 4)
        .wrap_mode(WrapMode::Word)
        .preserve_wrap_whitespace(true);
    assert!(preserved_view.preserves_wrap_whitespace());
    assert_eq!(
        preserved_view.virtual_line_count(),
        2,
        "preserve_wrap_whitespace(true) must keep trailing space on row 1"
    );

    Ok(())
}

/// P26-4 (`anomalyco/opentui` PR #2310):
/// Multi-cell word/line drags in `TextTableRenderable` snap endpoint cells by
/// word/line, preserve interior cells verbatim with `SelectionBehavior::Cell`,
/// never leak into untouched neighbor cells on endpoint rows, and clear rows
/// when retracting back onto borders.
#[test]
fn p26_4_text_table_multicell_word_line_bounds() -> TestResult {
    let mut table_opts = TextTableOptions::default();
    table_opts.renderable = RenderableOptions {
        id: Some("p26-table".into()),
        left: 0,
        top: 0,
        width: Some(46),
        height: Some(7),
        ..Default::default()
    };
    table_opts.content = vec![
        vec![
            Some(vec![plain_chunk("alpha beta")]),
            Some(vec![plain_chunk("  keep  ")]),
            Some(vec![plain_chunk("gamma delta")]),
        ],
        vec![
            Some(vec![plain_chunk("one two")]),
            Some(vec![plain_chunk("three four")]),
            Some(vec![plain_chunk("five six")]),
        ],
    ];
    let table = TextTableRenderable::new(table_opts);
    let table_handle = table.handle();

    let mut renderer = create_headless_renderer(50, 10);
    let _ = renderer.root().add(Box::new(table));
    let frame = renderer.render_frame_headless();

    // Measure exact cell column indices from the painted table (char indices, not UTF-8 byte offsets).
    let row0_str = row_chars(frame, 1, 46);
    let col_of = |needle: &str| -> Result<u32, Box<dyn Error>> {
        let byte_idx = row0_str
            .find(needle)
            .ok_or_else(|| format!("missing {needle:?} in row 0: {row0_str:?}"))?;
        let col = row0_str[..byte_idx].chars().count();
        Ok(u32::try_from(col)?)
    };
    let col0_beta = col_of("beta")?;
    let col1_keep = col_of("keep")?;
    let col2_gamma = col_of("gamma")?;

    // 1. Word-mode drag on row 0 from col 0 into col 1:
    // col 1 must snap the full word "keep", and untouched col 2 must NOT be selected.
    renderer.start_selection(table_handle, col0_beta, 1, SelectionBehavior::Word);
    renderer.update_selection(col1_keep + 1, 1);
    let sel_two_cols = renderer.selected_text().unwrap_or_default();
    assert!(
        sel_two_cols.contains("keep"),
        "endpoint col 1 must snap word 'keep' on Word drag; got: {sel_two_cols:?}"
    );
    assert!(
        !sel_two_cols.contains("gamma") && !sel_two_cols.contains("delta"),
        "untouched neighbor col 2 must not leak into Word drag; got: {sel_two_cols:?}"
    );

    // 2. Extend the Word drag across col 1 into col 2 ('g' of "gamma"):
    // Interior col 1 must use Cell behavior preserving its surrounding spaces ("  keep  "),
    // while endpoint col 2 snaps the full word "gamma" without pulling in "delta".
    renderer.update_selection(col2_gamma + 1, 1);
    let sel_three_cols = renderer.selected_text().unwrap_or_default();
    assert!(
        sel_three_cols.contains("  keep  "),
        "interior swept col 1 must keep leading/trailing spaces verbatim; got: {sel_three_cols:?}"
    );
    assert!(
        sel_three_cols.contains("gamma") && !sel_three_cols.contains("delta"),
        "endpoint col 2 must snap full word 'gamma' only; got: {sel_three_cols:?}"
    );

    // 3. Drag down into row 1 (y=3), then retract onto the horizontal border (y=2):
    // Row 1 must clear cleanly when retracted back onto the separator border.
    renderer.update_selection(col1_keep, 3);
    let with_row1 = renderer.selected_text().unwrap_or_default();
    assert!(
        with_row1.contains("one two") || with_row1.contains("three"),
        "dragging into row 1 must select row 1 cells; got: {with_row1:?}"
    );
    renderer.update_selection(col1_keep, 2);
    let after_retract = renderer.selected_text().unwrap_or_default();
    assert!(
        !after_retract.contains("one")
            && !after_retract.contains("three")
            && !after_retract.contains("five"),
        "retracting focus onto horizontal border must clear row 1 selection; got: {after_retract:?}"
    );

    // 4. Negative control: Cell-behavior drag from col2_gamma..col2_gamma+1 selects
    // exact characters without snapping to the whole word "gamma".
    renderer.clear_selection();
    renderer.start_selection(table_handle, col2_gamma, 1, SelectionBehavior::Cell);
    renderer.update_selection(col2_gamma + 1, 1);
    let cell_sel = renderer.selected_text().unwrap_or_default();
    assert!(
        !cell_sel.contains("gamma"),
        "Cell-behavior drag of 2 chars must not expand to full word 'gamma'; got: {cell_sel:?}"
    );

    Ok(())
}

/// P26-5 (`anomalyco/opentui` issue #2077):
/// Expose `tab_width` and `first_line_indent` (positive = first-line indent,
/// negative = hanging indent) across `TextBufferView`, `EditorView`, `CodeView`,
/// `TextRenderable`, `CodeRenderable`, and `TextareaRenderable`.
#[test]
fn p26_5_text_tab_width_and_first_line_indent() -> TestResult {
    // 1. TextBufferView: positive first-line indent + negative hanging indent + negative controls.
    let tb = TextBuffer::with_text("alpha beta gamma");
    let pos_view = TextBufferView::new(&tb)
        .viewport(0, 0, 12, 4)
        .wrap_mode(WrapMode::Word)
        .first_line_indent(4);
    assert_eq!(pos_view.get_first_line_indent(), 4);
    let mut buf = OptimizedBuffer::new(12, 4);
    pos_view.render_to(&mut buf, 0, 0);
    assert!(
        row_chars(&buf, 0, 12).starts_with("    alpha"),
        "positive first_line_indent(4) must indent row 0 by 4 cols; got: {:?}",
        row_chars(&buf, 0, 12)
    );
    assert!(
        !row_chars(&buf, 1, 12).starts_with("    "),
        "positive first_line_indent(4) must leave continuation row 1 at col 0; got: {:?}",
        row_chars(&buf, 1, 12)
    );
    assert_eq!(
        pos_view.visual_position_for_offset(0),
        (0, 4),
        "visual position for offset 0 must include positive first_line_indent"
    );

    let hang_view = TextBufferView::new(&tb)
        .viewport(0, 0, 12, 4)
        .wrap_mode(WrapMode::Word)
        .first_line_indent(-3);
    assert_eq!(hang_view.get_first_line_indent(), -3);
    let mut hang_buf = OptimizedBuffer::new(12, 4);
    hang_view.render_to(&mut hang_buf, 0, 0);
    assert!(
        row_chars(&hang_buf, 0, 12).starts_with("alpha"),
        "negative first_line_indent(-3) must keep row 0 at col 0; got: {:?}",
        row_chars(&hang_buf, 0, 12)
    );
    assert!(
        row_chars(&hang_buf, 1, 12).starts_with("   "),
        "negative first_line_indent(-3) must indent continuation row 1 by 3 cols; got: {:?}",
        row_chars(&hang_buf, 1, 12)
    );

    // Negative control: indent >= wrap_width clamps safely to 0 without panicking.
    let clamped_view = TextBufferView::new(&tb)
        .viewport(0, 0, 10, 4)
        .wrap_mode(WrapMode::Word)
        .first_line_indent(20);
    let mut clamped_buf = OptimizedBuffer::new(10, 4);
    clamped_view.render_to(&mut clamped_buf, 0, 0);
    assert!(
        row_chars(&clamped_buf, 0, 10).starts_with("alpha"),
        "first_line_indent >= wrap_width must fall back to 0 so text stays visible"
    );

    // 2. EditorView: tab_width + first_line_indent alignment with visual cursor & hit-testing.
    let mut editor = EditorView::new(EditBuffer::with_text("\tx"));
    editor.set_tab_width(8);
    assert_eq!(editor.tab_width(), 8);
    editor.set_first_line_indent(2);
    assert_eq!(editor.first_line_indent(), 2);
    let mut ed_buf = OptimizedBuffer::new(20, 2);
    editor.render_to(&mut ed_buf, 0, 0, 20, 2);
    // Row 0: pad_cols=2, then '\t' expands to 8 cols -> 'x' sits at col 10.
    assert_eq!(
        row_chars(&ed_buf, 0, 12).chars().nth(10),
        Some('x'),
        "EditorView tab_width(8) + first_line_indent(2) must place 'x' at col 10; row={:?}",
        row_chars(&ed_buf, 0, 12)
    );
    editor.edit_buffer_mut().set_cursor_by_offset(0);
    assert_eq!(editor.visual_cursor(20, 2).visual_col, 2);
    assert_eq!(editor.offset_at_cell(2, 0, 20, 2), Some(0));
    assert_eq!(editor.local_selection_offset(2, 0, 20, 2), Some(0));

    // Zero tab_width clamps safely to 1.
    editor.set_tab_width(0);
    assert_eq!(editor.tab_width(), 1);

    // 3. TextRenderable: tab_width + first_line_indent.
    let mut text = TextRenderable::new(
        "p26-text",
        "\tZ",
        RenderableOptions {
            width: Some(16),
            height: Some(2),
            ..Default::default()
        },
    );
    text.set_tab_width(6);
    text.set_first_line_indent(2);
    assert_eq!(text.tab_width(), 6);
    assert_eq!(text.first_line_indent(), 2);
    let mut text_buf = OptimizedBuffer::new(16, 2);
    text.render(&mut text_buf, 0.0);
    assert_eq!(
        row_chars(&text_buf, 0, 16).chars().nth(8),
        Some('Z'),
        "TextRenderable tab_width(6) + first_line_indent(2) must place 'Z' at col 8; row={:?}",
        row_chars(&text_buf, 0, 16)
    );

    // 4. TextareaRenderable: tab_width + first_line_indent.
    let mut area = TextareaRenderable::new(
        "p26-ta",
        RenderableOptions {
            width: Some(16),
            height: Some(3),
            ..Default::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: "\tQ".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.set_wrap_mode(WrapMode::Word);
    area.set_tab_width(5);
    area.set_first_line_indent(3);
    assert_eq!(area.tab_width(), 5);
    assert_eq!(area.first_line_indent(), 3);
    let mut ta_buf = OptimizedBuffer::new(16, 3);
    area.render(&mut ta_buf, 0.0);
    assert_eq!(
        row_chars(&ta_buf, 0, 16).chars().nth(8),
        Some('Q'),
        "TextareaRenderable tab_width(5) + first_line_indent(3) must place 'Q' at col 8; row={:?}",
        row_chars(&ta_buf, 0, 16)
    );

    // 5. CodeView and CodeRenderable: tab_width + first_line_indent (positive & hanging).
    let mut cv = CodeView::new("\tK", Rect::new(0, 0, 16, 3));
    cv.set_show_line_numbers(false);
    cv.set_tab_width(6);
    cv.set_first_line_indent(2);
    assert_eq!(cv.tab_width(), 6);
    assert_eq!(cv.first_line_indent(), 2);
    let mut cv_buf = OptimizedBuffer::new(16, 3);
    cv.render(&mut cv_buf);
    assert_eq!(
        row_chars(&cv_buf, 0, 16).chars().nth(8),
        Some('K'),
        "CodeView tab_width(6) + first_line_indent(2) must place 'K' at col 8; row={:?}",
        row_chars(&cv_buf, 0, 16)
    );

    let mut code = CodeRenderable::new(
        "p26-code",
        CodeOptions {
            content: "alpha beta gamma".into(),
            show_line_numbers: false,
            wrap_mode: WrapMode::Word,
            renderable: RenderableOptions {
                width: Some(12),
                height: Some(3),
                ..Default::default()
            },
            ..CodeOptions::default()
        },
    );
    code.set_tab_width(3);
    code.set_first_line_indent(-2);
    assert_eq!(code.tab_width(), 3);
    assert_eq!(code.first_line_indent(), -2);
    let mut code_buf = OptimizedBuffer::new(12, 3);
    code.render(&mut code_buf, 0.0);
    assert!(
        row_chars(&code_buf, 0, 12).starts_with("alpha"),
        "CodeRenderable hanging indent(-2) keeps row 0 at col 0; got: {:?}",
        row_chars(&code_buf, 0, 12)
    );
    assert!(
        row_chars(&code_buf, 1, 12).starts_with("  "),
        "CodeRenderable hanging indent(-2) must indent continuation row 1 by 2 cols; got: {:?}",
        row_chars(&code_buf, 1, 12)
    );

    Ok(())
}

/// P26-2b (`anomalyco/opentui` issue #1930):
/// `CliRenderer::step_selection_autoscroll` also drives `TerminalRenderable`
/// scrollback auto-scroll when a drag pointer moves above the embedded terminal.
#[cfg(feature = "terminal-embed")]
#[test]
fn p26_2b_terminal_renderable_cli_autoscroll() -> TestResult {
    use cellblit::retained::{TerminalOptions, TerminalRenderable};

    let mut renderer = create_headless_renderer(24, 10);
    let mut terminal = TerminalRenderable::new(
        "p26-term",
        TerminalOptions {
            cols: Some(20),
            rows: Some(4),
            max_scrollback: 100,
            ..TerminalOptions::default()
        },
    )?;
    terminal.state.top = 3;
    for i in 0..20_u32 {
        terminal.write(format!("LINE-{i:02}\r\n"));
    }
    renderer.root().add(Box::new(terminal));
    renderer.render_frame()?;

    // Negative control: dragging strictly inside the terminal does not auto-scroll.
    let _ = renderer.dispatch_mouse(&MouseEvent::press(0, 6, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        6,
        4,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    assert!(
        !renderer.step_selection_autoscroll(0.2),
        "dragging inside TerminalRenderable must not trigger auto-scroll"
    );

    // Drag above the terminal (y=1 < top=3) and advance auto-scroll into scrollback.
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        6,
        1,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    let mut moved = false;
    for _ in 0..4 {
        moved |= renderer.step_selection_autoscroll(0.1);
    }
    assert!(
        moved,
        "dragging above TerminalRenderable must auto-scroll via CliRenderer::step_selection_autoscroll"
    );
    let selected = renderer.selected_text().unwrap_or_default();
    assert!(
        selected.contains("LINE-10")
            || selected.contains("LINE-11")
            || selected.contains("LINE-12"),
        "auto-scrolled TerminalRenderable selection must reach scrollback history; got: {selected:?}"
    );
    Ok(())
}

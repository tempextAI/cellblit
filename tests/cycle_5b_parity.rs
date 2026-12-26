//! Cycle 5B upstream parity behavioral tests (GH #73).
//!
//! Covers:
//! - PR #1929 (`f98c3f19`): captured stdout measures and wraps with the renderer's active `WidthMethod`.
//! - PR #2084 (`a6fda96f`): split-footer frames drain at most 64 captured stdout rows per frame and keep `render_requested` set while rows remain.
//! - PR #2067 (`3486e402`): unfinished trailing captured stdout row carries across writes so split combining marks / VS16 attach cleanly.
//! - PR #2042 (`aece65d5`, GH #73): split-footer growth moves top rows into scrollback without `CSI S`.
//! - PR #2041 (`ac356c79`, GH #73): split-footer placement and history survive an alternate-screen round trip, while resize or `MainScreen` drops parked state.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::cell::CellContent;
use cellblit::renderer::{Renderer, RendererOptions, ScreenMode};
use cellblit::retained::{
    CliRenderer, CliRendererConfig, ExternalOutputMode, RenderableOptions, ScrollbackRenderContext,
    ScrollbackSnapshot, TextRenderable,
};
use cellblit::style::Style;
use cellblit::terminal::Capabilities;
use cellblit::unicode::WidthMethod;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn snapshot(&self) -> Vec<u8> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Write for SharedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn capturing_headless(width: u32, height: u32, width_method: WidthMethod) -> CliRenderer {
    let mut renderer = CliRenderer::from_config_headless(CliRendererConfig {
        width,
        height,
        external_output_mode: ExternalOutputMode::CaptureStdout,
        ..CliRendererConfig::default()
    });
    let mut caps = Capabilities::default();
    caps.width_method = width_method;
    renderer.set_headless_capabilities(caps);
    renderer
}

fn contains_csi_scroll_up(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let mut rest = text.as_ref();
    while let Some(pos) = rest.find("\x1b[") {
        let after = &rest[pos + 2..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if after.as_bytes().get(digits) == Some(&b'S') {
            return true;
        }
        rest = &rest[pos + 2..];
    }
    false
}

#[test]
fn captured_stdout_measures_with_renderer_width_method() -> TestResult {
    // Family ZWJ emoji: 6 cells under NoZwj (3 x 2), 2 cells under WcWidth.
    let zwj_line = "👨‍👩‍👧abcd\n";

    // Under NoZwj at width 8, 6 + 4 = 10 cells -> must wrap into 2 commits (first row 8 cells, second 2 cells).
    let mut no_zwj = capturing_headless(8, 10, WidthMethod::NoZwj);
    no_zwj.capture_stdout_to_scrollback(zwj_line)?;
    let commits_no_zwj = no_zwj.take_scrollback_commits();
    assert_eq!(
        commits_no_zwj.len(),
        2,
        "under NoZwj at width 8, 10-cell ZWJ line must wrap into 2 commits, got widths: {:?}",
        commits_no_zwj
            .iter()
            .map(cellblit::retained::ScrollbackCommit::row_widths)
            .collect::<Vec<_>>()
    );
    assert_eq!(commits_no_zwj[0].row_widths(), vec![8]);
    assert_eq!(commits_no_zwj[1].row_widths(), vec![2]);

    // Negative control: under WcWidth at width 8, 2 + 4 = 6 cells -> stays in 1 commit of width 6.
    let mut wcwidth = capturing_headless(8, 10, WidthMethod::WcWidth);
    wcwidth.capture_stdout_to_scrollback(zwj_line)?;
    let commits_wcwidth = wcwidth.take_scrollback_commits();
    assert_eq!(
        commits_wcwidth.len(),
        1,
        "under WcWidth at width 8, 6-cell ZWJ line must fit in 1 commit"
    );
    assert_eq!(commits_wcwidth[0].row_widths(), vec![6]);
    Ok(())
}

#[test]
fn split_footer_drains_at_most_64_captured_stdout_commits_per_frame() -> TestResult {
    let writer = SharedWriter::default();
    let mut renderer = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 30,
            height: 10,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            ..CliRendererConfig::default()
        },
        2,
        Box::new(writer),
    )?;
    // Seed startup cursor so the first frame renders immediately instead of waiting 120 ms.
    let _ = renderer.filter_input(b"\x1b[1;1R");
    let _ = renderer.take_render_request();

    // Queue 100 captured stdout rows.
    for i in 0..100 {
        renderer.capture_stdout_to_scrollback(&format!("row-{i}\n"))?;
    }
    assert_eq!(renderer.scrollback_queue().len(), 100);

    // Frame 1 must drain at most 64 commits and keep render_requested = true for the remaining 36.
    renderer.render_frame()?;
    assert_eq!(
        renderer.scrollback_queue().len(),
        36,
        "first split-footer frame must drain at most 64 queued stdout rows"
    );
    assert!(
        renderer.take_render_request(),
        "renderer must request another frame while queued stdout rows remain"
    );

    // Frame 2 drains the remaining 36 rows and clears the queue.
    renderer.render_frame()?;
    assert_eq!(
        renderer.scrollback_queue().len(),
        0,
        "second split-footer frame must drain the remaining 36 rows"
    );
    assert!(
        !renderer.take_render_request(),
        "no further render request should remain once the queue is drained"
    );

    // Negative control: 10 rows drain in a single frame with zero leftovers.
    for i in 0..10 {
        renderer.capture_stdout_to_scrollback(&format!("small-{i}\n"))?;
    }
    renderer.render_frame()?;
    assert_eq!(renderer.scrollback_queue().len(), 0);
    assert!(!renderer.take_render_request());
    Ok(())
}

#[test]
fn captured_stdout_carries_unfinished_row_across_writes_for_combining_marks_and_vs16() -> TestResult
{
    let mut renderer = capturing_headless(20, 10, WidthMethod::WcWidth);

    // 1) Base letter 'e' then combining acute accent U+0301 in next write -> 1 commit, width 1.
    renderer.capture_stdout_to_scrollback("e")?;
    renderer.capture_stdout_to_scrollback("\u{0301}\n")?;
    let commits = renderer.take_scrollback_commits();
    assert_eq!(
        commits.len(),
        1,
        "split combining mark must join into a single commit"
    );
    assert_eq!(
        commits[0].row_widths(),
        vec![1],
        "e + U+0301 must occupy 1 display cell"
    );
    assert!(
        matches!(
            commits[0].snapshot.get(0, 0).map(|c| c.content),
            Some(CellContent::Grapheme(_))
        ),
        "cell 0 must store combined grapheme e+U+0301, not bare 'e'"
    );

    // 2) Heart U+2764 then VS16 U+FE0F in next write -> 1 commit, width 2.
    renderer.capture_stdout_to_scrollback("\u{2764}")?;
    renderer.capture_stdout_to_scrollback("\u{fe0f}\n")?;
    let heart = renderer.take_scrollback_commits();
    assert_eq!(heart.len(), 1, "split VS16 must join into a single commit");
    assert_eq!(
        heart[0].row_widths(),
        vec![2],
        "U+2764 + U+FE0F must occupy 2 display cells when joined across writes"
    );

    // 3) Carriage return in the next write overwrites the held unfinished row.
    renderer.capture_stdout_to_scrollback("stale")?;
    renderer.capture_stdout_to_scrollback("\rOK\n")?;
    let cr = renderer.take_scrollback_commits();
    assert_eq!(cr.len(), 1);
    assert_eq!(cr[0].row_widths(), vec![2]);

    // 4) Application write_to_scrollback flushes any held unfinished stdout row first, preserving order.
    renderer.capture_stdout_to_scrollback("held")?;
    assert_eq!(renderer.pending_scrollback_tail_column(), 4);
    renderer.write_to_scrollback(|ctx: &ScrollbackRenderContext| {
        assert_eq!(ctx.tail_column, 4);
        ScrollbackSnapshot::new(Box::new(TextRenderable::new(
            "app",
            "APP",
            RenderableOptions::default(),
        )))
        .with_height(1)
    })?;
    let interleaved = renderer.take_scrollback_commits();
    assert_eq!(interleaved.len(), 2);
    assert_eq!(interleaved[0].row_widths(), vec![4]);
    assert_eq!(interleaved[1].row_widths(), vec![3]);

    // 5) Negative control: flushing between "e" and "\u{0301}\n" commits them separately.
    renderer.capture_stdout_to_scrollback("e")?;
    let flushed_first = renderer.take_scrollback_commits();
    assert_eq!(flushed_first.len(), 1);
    assert!(matches!(
        flushed_first[0].snapshot.get(0, 0).map(|c| c.content),
        Some(CellContent::Char('e'))
    ));
    renderer.capture_stdout_to_scrollback("\u{0301}\n")?;
    let flushed_second = renderer.take_scrollback_commits();
    assert_eq!(flushed_second.len(), 1);
    Ok(())
}

#[test]
fn split_footer_cli_renderer_handles_pending_stdout_across_redraw_mode_switch_and_replay()
-> TestResult {
    let writer = SharedWriter::default();
    let mut renderer = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 30,
            height: 8,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            ..CliRendererConfig::default()
        },
        2,
        Box::new(writer),
    )?;
    let _ = renderer.filter_input(b"\x1b[1;1R");
    renderer.render_frame()?;
    assert!(!renderer.needs_redraw());

    // Holding a partial stdout line must mark needs_redraw() true even though scrollback_queue is empty.
    renderer.capture_stdout_to_scrollback("prompt> ")?;
    assert_eq!(renderer.scrollback_queue().len(), 0);
    assert!(
        renderer.needs_redraw(),
        "needs_redraw() must be true while pending_stdout_row holds an uncommitted partial line"
    );

    // Switching SplitFooter -> AlternateScreen -> SplitFooter must flush the held partial line
    // and preserve scrollback_tail_column (8) across the round trip.
    renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
    renderer.set_screen_mode(ScreenMode::SplitFooter { footer_height: 2 })?;
    assert_eq!(
        renderer.scrollback_tail_column(),
        8,
        "returning from AlternateScreen to parked split footer must preserve scrollback_tail_column"
    );
    assert_eq!(renderer.pending_scrollback_tail_column(), 8);

    // Hold another partial line, then reset_split_footer_for_replay: no stale bytes may survive.
    renderer.capture_stdout_to_scrollback("stale")?;
    renderer.reset_split_footer_for_replay(false)?;
    assert_eq!(renderer.scrollback_tail_column(), 0);
    assert_eq!(renderer.pending_scrollback_tail_column(), 0);
    assert_eq!(renderer.take_scrollback_commits().len(), 0);
    Ok(())
}

#[test]
fn split_footer_growth_scrolls_history_into_scrollback_without_csi_s() -> TestResult {
    let writer = SharedWriter::default();
    let options = RendererOptions {
        use_alt_screen: false,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: true,
    };
    let mut renderer =
        Renderer::new_split_footer_with_writer(20, 6, 2, options, Box::new(writer.clone()))?;
    // Seed startup cursor at row 0 (1-based row 1).
    let _ = renderer.filter_input(b"\x1b[1;1R");
    renderer.buffer().draw_text(0, 0, "FOOTER", Style::NONE);
    renderer.present()?;

    // Append 5 history lines so the footer pins to rows 4..6 and rows 0..4 hold h2..h5 (h1 in scrollback).
    for i in 1..=5 {
        let mut row = cellblit::buffer::OptimizedBuffer::new(20, 1);
        row.draw_text(0, 0, &format!("hist-{i}"), Style::NONE);
        renderer.append_above_footer(row, vec![6], true, true)?;
    }
    renderer.present()?;
    assert_eq!(
        renderer.footer_top(),
        Some(4),
        "2-row footer on a 6-row screen must pin at row 4 after 5 history lines"
    );
    let before_grow = writer.snapshot();
    let mut before_parser = vt100::Parser::new(
        std::num::NonZeroU16::new(6).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(20).unwrap_or(std::num::NonZeroU16::MIN),
        100,
    );
    before_parser.process(&before_grow);
    before_parser.screen_mut().set_scrollback(usize::MAX);
    let scrollback_before = before_parser.screen().scrollback();

    // Grow footer from 2 rows to 4 rows -> must scroll 2 more top history rows into scrollback without CSI S.
    renderer.set_footer_height(4)?;
    renderer
        .buffer()
        .draw_text(0, 0, "GROWN-FOOTER", Style::NONE);
    renderer.present()?;
    assert_eq!(
        renderer.footer_top(),
        Some(2),
        "4-row footer on a 6-row screen must sit at row 2 after growth"
    );

    let all_bytes = writer.snapshot();
    let grow_bytes = &all_bytes[before_grow.len()..];
    assert!(
        !contains_csi_scroll_up(grow_bytes),
        "footer growth must not emit CSI S (xterm.js discards scrollback): {:?}",
        String::from_utf8_lossy(grow_bytes)
    );

    let mut after_parser = vt100::Parser::new(
        std::num::NonZeroU16::new(6).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(20).unwrap_or(std::num::NonZeroU16::MIN),
        100,
    );
    after_parser.process(&all_bytes);
    assert!(
        after_parser.screen().contents().contains("GROWN-FOOTER"),
        "grown footer text must remain visible on screen"
    );
    after_parser.screen_mut().set_scrollback(usize::MAX);
    let scrollback_after = after_parser.screen().scrollback();
    assert_ne!(scrollback_after, scrollback_before);
    assert_eq!(
        scrollback_after.saturating_sub(scrollback_before),
        2,
        "growing footer by 2 rows must move exactly 2 additional history rows into scrollback (before={scrollback_before}, after={scrollback_after})"
    );
    Ok(())
}

#[test]
fn split_footer_preserves_placement_and_history_across_alt_screen_round_trip() -> TestResult {
    let writer = SharedWriter::default();
    let options = RendererOptions {
        use_alt_screen: false,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: true,
    };
    let mut renderer =
        Renderer::new_split_footer_with_writer(20, 8, 2, options, Box::new(writer.clone()))?;
    // Seed cursor at row 0 and present initial footer.
    let _ = renderer.filter_input(b"\x1b[1;1R");
    renderer.buffer().draw_text(0, 0, "FOOT-1", Style::NONE);
    renderer.present()?;

    // Append 3 history rows above the footer.
    for i in 1..=3 {
        let mut row = cellblit::buffer::OptimizedBuffer::new(20, 1);
        row.draw_text(0, 0, &format!("hist-{i}"), Style::NONE);
        renderer.append_above_footer(row, vec![6], true, true)?;
    }
    renderer.present()?;
    let placed_top = renderer
        .footer_top()
        .ok_or("split footer must be placed after first frame")?;
    assert_eq!(
        placed_top, 4,
        "footer must sit directly below the 3 history rows, got top={placed_top}"
    );

    // Switch to AlternateScreen and draw full-screen alt content.
    renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
    renderer.buffer().draw_text(0, 0, "ALT-VIEW", Style::NONE);
    renderer.present()?;

    // Switch back to SplitFooter with a taller height (3): placement must survive without re-seeding.
    renderer.set_screen_mode(ScreenMode::SplitFooter { footer_height: 3 })?;
    assert_eq!(
        renderer.footer_top(),
        Some(placed_top),
        "returning from AlternateScreen must preserve split-footer placement"
    );

    // Append a 4th history row and repaint the footer.
    let mut row4 = cellblit::buffer::OptimizedBuffer::new(20, 1);
    row4.draw_text(0, 0, "hist-4", Style::NONE);
    renderer.append_above_footer(row4, vec![6], true, true)?;
    renderer.buffer().draw_text(0, 0, "FOOT-2", Style::NONE);
    renderer.present()?;

    // Verify in vt100 that hist-1..hist-4 all survive intact above FOOT-2.
    let mut parser = vt100::Parser::new(
        std::num::NonZeroU16::new(8).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(20).unwrap_or(std::num::NonZeroU16::MIN),
        100,
    );
    parser.process(&writer.snapshot());
    let screen = parser.screen().contents();
    for expected in ["hist-1", "hist-2", "hist-3", "hist-4", "FOOT-2"] {
        assert!(
            screen.contains(expected),
            "primary screen after alt-screen round trip must contain {expected:?}, got:\n{screen}"
        );
    }

    // Negative control 1: resize while on AlternateScreen drops the parked split-footer state.
    renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
    renderer.resize(24, 10)?;
    renderer.set_screen_mode(ScreenMode::SplitFooter { footer_height: 2 })?;
    assert_eq!(
        renderer.footer_top(),
        None,
        "resizing while on AlternateScreen must discard parked split-footer placement"
    );

    // Negative control 2: SplitFooter -> AlternateScreen -> MainScreen -> SplitFooter drops parked state.
    let _ = renderer.filter_input(b"\x1b[1;1R");
    renderer.present()?;
    assert!(renderer.footer_top().is_some());
    renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
    renderer.set_screen_mode(ScreenMode::MainScreen)?;
    renderer.set_screen_mode(ScreenMode::SplitFooter { footer_height: 2 })?;
    assert_eq!(
        renderer.footer_top(),
        None,
        "switching AlternateScreen -> MainScreen must discard parked split-footer state"
    );

    // Negative control 3: cleanup() while parked on AlternateScreen leaves alt screen and erases parked footer cleanly (idempotent on second call).
    let _ = renderer.filter_input(b"\x1b[1;1R");
    renderer.present()?;
    renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
    renderer.cleanup()?;
    renderer.cleanup()?;
    Ok(())
}

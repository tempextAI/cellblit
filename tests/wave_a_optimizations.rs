//! Behavioral regression tests for Wave A (2026-11-25):
//! - A1: `ThreadedRenderer::render_diff` right-edge pending-wrap cursor resync
//! - A2: `ScrollBoxRenderable` lazy, viewport-bounded backing buffer sizing
//! - A3: `DiffRenderable` batch gutter/annotation layout and `measure()` parity
//! - A4: `MarkdownRenderable::append_content` settled-prefix `inline_hook_cache` retention

use std::io::{self, Write};
#[cfg(feature = "markdown")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
#[cfg(feature = "markdown")]
use cellblit::markdown::MarkdownInlineHook;
use cellblit::renderer::{Renderer, ThreadedRenderer};
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, DiffOptions, DiffRenderable, DiffView, Renderable,
    RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility, TextRenderable,
};
#[cfg(feature = "markdown")]
use cellblit::retained::{MarkdownOptions, MarkdownRenderable};
use cellblit::style::Style;
use cellblit::text::WrapMode;

#[derive(Clone, Default)]
struct SharedSink {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl SharedSink {
    fn snapshot(&self) -> Vec<u8> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Write for SharedSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn buffer_row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn vt_cell(parser: &vt100::Parser, row: u16, col: u16) -> String {
    parser
        .screen()
        .cell(row, col)
        .map_or_default(|cell| cell.contents().to_owned())
}

/// A1: Updating rightmost-column cells across adjacent rows in `ThreadedRenderer`
/// must resynchronize the pending-wrap cursor so cells land on column `width - 1`,
/// matching single-threaded `Renderer`.
#[test]
fn a1_threaded_render_diff_resyncs_right_edge_pending_wrap() -> io::Result<()> {
    let width = 10u32;
    let height = 4u32;

    // Negative control: single-threaded Renderer resyncs pending wrap after col 9.
    let direct_sink = SharedSink::default();
    let mut direct =
        Renderer::new_unmanaged_with_writer(width, height, Box::new(direct_sink.clone()))?;
    direct.clear();
    direct.present()?;
    let direct_frame1_len = direct_sink.snapshot().len();
    direct.clear();
    direct.buffer().draw_text(9, 0, "A", Style::fg(Rgba::WHITE));
    direct.buffer().draw_text(9, 1, "B", Style::fg(Rgba::WHITE));
    direct.buffer().draw_text(9, 2, "C", Style::fg(Rgba::WHITE));
    direct.present()?;
    let direct_bytes = direct_sink.snapshot();
    let direct_frame2 = &direct_bytes[direct_frame1_len..];

    // Subject under test: ThreadedRenderer incremental diff on rightmost column.
    let threaded_sink = SharedSink::default();
    let mut threaded = ThreadedRenderer::new_unmanaged_with_writer(
        width,
        height,
        Box::new(threaded_sink.clone()),
    )?;
    threaded.clear();
    threaded.present()?;
    let threaded_frame1_len = threaded_sink.snapshot().len();
    threaded.clear();
    threaded
        .buffer()
        .draw_text(9, 0, "A", Style::fg(Rgba::WHITE));
    threaded
        .buffer()
        .draw_text(9, 1, "B", Style::fg(Rgba::WHITE));
    threaded
        .buffer()
        .draw_text(9, 2, "C", Style::fg(Rgba::WHITE));
    threaded.present()?;
    drop(threaded);
    let threaded_bytes = threaded_sink.snapshot();
    let threaded_frame2 = &threaded_bytes[threaded_frame1_len..];

    assert_eq!(
        threaded_frame2, direct_frame2,
        "ThreadedRenderer::render_diff must emit identical pending-wrap resync bytes to Renderer"
    );
    assert!(
        !threaded_frame2.contains(&0x08),
        "ThreadedRenderer::render_diff must not emit relative BS (0x08) after a rightmost-column write: {:?}",
        String::from_utf8_lossy(threaded_frame2)
    );

    let mut threaded_vt = vt100::Parser::new(
        std::num::NonZeroU16::new(height as u16).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(width as u16).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    threaded_vt.process(&threaded_bytes);
    assert_eq!(vt_cell(&threaded_vt, 0, 9), "A", "row 0 col 9");
    assert_eq!(vt_cell(&threaded_vt, 1, 9), "B", "row 1 col 9");
    assert_eq!(vt_cell(&threaded_vt, 2, 9), "C", "row 2 col 9");
    assert_ne!(vt_cell(&threaded_vt, 1, 8), "B");
    assert_ne!(vt_cell(&threaded_vt, 2, 8), "C");
    Ok(())
}

/// A2: `ScrollBoxRenderable` must keep its offscreen buffer lazy before render and
/// capped to the visible window for bounded children at `scroll_top == 0`, while
/// still drawing stretched (`height: None`) container borders identically.
#[test]
fn a2_scroll_box_backing_buffer_stays_lazy_and_viewport_bounded() {
    let mut scroll = ScrollBoxRenderable::new(
        "scroll",
        RenderableOptions {
            width: Some(32),
            height: Some(8),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 32,
            content_height: 4_000,
            vertical_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    assert_eq!(
        scroll.backing_buffer_size(),
        (1, 1),
        "scroll box must not eagerly allocate 4,000 rows before first render"
    );

    for row in 0..4_000u32 {
        scroll.add(Box::new(TextRenderable::new(
            format!("r{row}"),
            format!("line-{row}"),
            RenderableOptions {
                top: row as i32,
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
    }

    let mut frame = OptimizedBuffer::new(32, 8);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(buffer_row_text(&frame, 0), "line-0");
    assert_eq!(buffer_row_text(&frame, 7), "line-7");
    assert!(
        scroll.backing_buffer_size().1 <= 8,
        "at scroll_top=0, backing height should stay capped to viewport (got {:?})",
        scroll.backing_buffer_size()
    );

    // Growing content_height while scrolled at top must not allocate full content_height.
    scroll.set_content_size(32, 6_000);
    scroll.render_recursive(&mut frame, 0.0);
    assert!(
        scroll.backing_buffer_size().1 <= 8,
        "growing content_height at scroll_top=0 must stay viewport-bounded (got {:?})",
        scroll.backing_buffer_size()
    );

    // Scrolling to row 200 renders rows 200..208 accurately, and scrolling back to 0 shrinks back.
    scroll.set_scroll_top(200);
    frame.clear(Rgba::TRANSPARENT);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(buffer_row_text(&frame, 0), "line-200");
    assert_eq!(buffer_row_text(&frame, 7), "line-207");

    scroll.set_scroll_top(0);
    frame.clear(Rgba::TRANSPARENT);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(buffer_row_text(&frame, 0), "line-0");
    assert!(
        scroll.backing_buffer_size().1 <= 8,
        "scrolling back to top must truncate backing height back to viewport (got {:?})",
        scroll.backing_buffer_size()
    );

    // Negative control: a bordered BoxRenderable with height: None must NOT draw its
    // bottom border inside the top viewport when content_height > viewport_height.
    let mut stretched = ScrollBoxRenderable::new(
        "stretched",
        RenderableOptions {
            width: Some(12),
            height: Some(5),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 12,
            content_height: 20,
            vertical_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    stretched.add(Box::new(BoxRenderable::new(
        "panel",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(12),
            height: None,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
        BoxWidgetOptions::default(),
    )));
    let mut box_frame = OptimizedBuffer::new(12, 5);
    stretched.render_recursive(&mut box_frame, 0.0);
    assert!(
        !buffer_row_text(&box_frame, 4).contains('└'),
        "bottom border of a height:None child belongs at row 19, not viewport row 4"
    );
}

/// A3: `DiffRenderable::measure` and split/unified wrapped layout must stay exact
/// across widths when gutter annotations are applied in one batch without extra passes.
#[test]
fn a3_diff_renderable_wrapped_split_measure_matches_rendered_layout() {
    let mut patch = String::from("--- a/sample.rs\n+++ b/sample.rs\n@@ -1,40 +1,40 @@\n");
    for i in 1..=40 {
        if i % 4 == 0 {
            patch.push_str(&format!(
                "-let old_value_{i} = \"a long removed line that wraps across narrow split diff panes\";\n"
            ));
            patch.push_str(&format!(
                "+let new_value_{i} = \"a much longer replacement line that wraps across multiple narrow split diff pane rows\";\n"
            ));
        } else {
            patch.push_str(&format!(" let ctx_{i} = {i};\n"));
        }
    }

    for width in [40u32, 60, 80] {
        let mut diff = DiffRenderable::new(
            "diff",
            DiffOptions {
                diff: patch.clone(),
                view: DiffView::Split,
                filetype: Some("rust".to_owned()),
                show_line_numbers: true,
                renderable: RenderableOptions {
                    width: Some(width),
                    height: Some(30),
                    ..Default::default()
                },
                ..DiffOptions::default()
            },
        );
        diff.set_wrap_mode(WrapMode::Word);

        let measured = diff.measure(width) as usize;
        let laid_out = diff.row_count();
        assert_eq!(
            measured, laid_out,
            "measure({width}) must equal split wrapped row_count()"
        );
        assert!(
            measured > 40,
            "wrapped split diff at width {width} must exceed logical line count 40 (got {measured})"
        );
        // Negative control: measuring at a wider width must produce fewer or equal rows.
        let wider = diff.measure(width + 80) as usize;
        assert!(
            wider < measured,
            "measuring at wider width ({}) must wrap into fewer rows than {width} ({wider} vs {measured})",
            width + 80
        );

        let mut frame = OptimizedBuffer::new(width, 30);
        diff.render_recursive(&mut frame, 0.0);
        let row0 = buffer_row_text(&frame, 0);
        assert!(
            row0.contains("ctx_1"),
            "rendered split diff row 0 must contain ctx_1 (got {row0:?})"
        );
    }
}

/// A4: `MarkdownRenderable::append_content` must preserve cached `inline_hook`
/// outputs for settled prefix blocks while still invalidating on new reference
/// definitions.
#[cfg(feature = "markdown")]
#[test]
fn a4_markdown_append_content_keeps_settled_inline_hook_cache() {
    let alpha_calls = Arc::new(AtomicUsize::new(0));
    let beta_calls = Arc::new(AtomicUsize::new(0));
    let alpha_counter = Arc::clone(&alpha_calls);
    let beta_counter = Arc::clone(&beta_calls);

    let hook = MarkdownInlineHook::new(move |mut spans, ctx| {
        if ctx.source.contains("ALPHA") {
            alpha_counter.fetch_add(1, Ordering::Relaxed);
            for span in &mut spans {
                span.text = span.text.replace("ALPHA", "[ALPHA]");
            }
        }
        if ctx.source.contains("BETA") {
            beta_counter.fetch_add(1, Ordering::Relaxed);
        }
        spans
    });

    let mut md = MarkdownRenderable::new(
        "stream-md",
        MarkdownOptions {
            content: "ALPHA settled paragraph with [ref].\n\nBETA start".to_owned(),
            streaming: true,
            renderable: RenderableOptions {
                width: Some(60),
                height: Some(12),
                ..Default::default()
            },
            ..MarkdownOptions::default()
        },
    );
    md.set_inline_hook(Some(hook));

    let mut frame = OptimizedBuffer::new(60, 12);
    md.render_recursive(&mut frame, 0.0);
    assert_eq!(alpha_calls.load(Ordering::Relaxed), 1);
    assert_eq!(beta_calls.load(Ordering::Relaxed), 1);
    assert!(buffer_row_text(&frame, 0).contains("[ALPHA]"));

    // Stream two ordinary text chunks into the trailing paragraph.
    md.append_content(" chunk one");
    frame.clear(Rgba::TRANSPARENT);
    md.render_recursive(&mut frame, 0.0);

    md.append_content(" chunk two");
    frame.clear(Rgba::TRANSPARENT);
    md.render_recursive(&mut frame, 0.0);

    assert_eq!(
        alpha_calls.load(Ordering::Relaxed),
        1,
        "settled prefix block ALPHA must hit inline_hook_cache across streaming appends"
    );
    assert_eq!(
        beta_calls.load(Ordering::Relaxed),
        3,
        "trailing block BETA must re-run the hook for each streamed update"
    );
    assert!(buffer_row_text(&frame, 0).contains("[ALPHA]"));
    let rendered_lines: Vec<String> = (0..12).map(|y| buffer_row_text(&frame, y)).collect();
    assert!(
        rendered_lines
            .iter()
            .any(|row| row.contains("BETA start chunk one chunk two")),
        "expected BETA line in rendered markdown: {rendered_lines:?}"
    );

    // Negative control: appending a link reference definition must invalidate settled
    // blocks so `[ref]` resolves to its new link destination.
    md.append_content("\n\n[ref]: https://example.com/resolved\n");
    frame.clear(Rgba::TRANSPARENT);
    md.render_recursive(&mut frame, 0.0);
    assert_eq!(
        alpha_calls.load(Ordering::Relaxed),
        2,
        "new reference definition must invalidate settled prefix cache entries"
    );
}

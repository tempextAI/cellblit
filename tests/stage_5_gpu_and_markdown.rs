//! Stage 5 tests covering:
//!
//! 1. Transparent `[0; 4]` background culling (`omit_transparent_backgrounds`),
//!    `GpuFrameFeatures::TRANSPARENT_BG`, and exact interval-scoped partial
//!    damage export in `GpuFrameExport` (inspired by `anomalyco/rune #3566`).
//! 2. `MarkdownTextLink` and `MarkdownInlineHook::from_text_links` for
//!    app-defined custom text link patterns outside code spans, code blocks,
//!    and existing links. Direct and retained frame exports resolve link
//!    destinations; terminal-backed retained frames also emit OSC 8.

use cellblit::cell::Cell;
use cellblit::color::Rgba;
#[cfg(feature = "markdown")]
use cellblit::link::LinkPool;
#[cfg(feature = "markdown")]
use cellblit::markdown::{
    MarkdownInlineHook, MarkdownRenderer, MarkdownStyle, MarkdownTextLink,
};
#[cfg(feature = "markdown")]
use cellblit::renderer::GpuFrameExport;
use cellblit::renderer::{
    DamageRect, GpuExportOptions, GpuFrameFeatures, GpuFrameMetadata, Renderer, RendererOptions,
    export_buffer_frame,
};
#[cfg(feature = "markdown")]
use cellblit::retained::{
    CliRenderer, CliRendererConfig, MarkdownOptions, MarkdownRenderable, Renderable,
    RenderableOptions, TextTableRenderable,
};
use cellblit::style::Style;
#[cfg(feature = "markdown")]
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[cfg(feature = "markdown")]
fn find_issue_links(text: &str) -> Vec<MarkdownTextLink> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 4 < bytes.len() {
        if &bytes[i..i + 4] == b"GEN-" {
            let mut end = i + 4;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > i + 4 {
                let id = &text[i..end];
                out.push(
                    MarkdownTextLink::new(i..end, format!("https://tracker.example/{id}"))
                        .with_target(format!("issue:{id}")),
                );
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[test]
fn s5_t1_gpu_export_culls_transparent_backgrounds_and_exports_sparse_damage() -> TestResult {
    let mut renderer = Renderer::new_with_writer(
        20,
        4,
        RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
        Box::new(Vec::new()),
    )?;

    // Row 0: fully transparent background cells (`[0, 0, 0, 0]`) with text "HUD".
    // Row 1: opaque BLACK background cells (clear color) + one semi-transparent pill + one solid accent cell.
    // Row 2: opaque BLACK cells with untouched text "STATIC".
    {
        let buf = renderer.buffer();
        buf.clear(Rgba::BLACK);
        for x in 0..10 {
            let ch = match x {
                0 => 'H',
                1 => 'U',
                2 => 'D',
                _ => ' ',
            };
            buf.set(
                x,
                0,
                Cell::new(ch, Style::fg(Rgba::WHITE).with_bg(Rgba::TRANSPARENT)),
            );
        }
        buf.set(
            2,
            1,
            Cell::new(
                'A',
                Style::fg(Rgba::WHITE).with_bg(Rgba::from_rgba_u8(20, 40, 80, 128)),
            ),
        );
        buf.set(
            5,
            1,
            Cell::new(
                'B',
                Style::fg(Rgba::WHITE).with_bg(Rgba::from_rgb_u8(10, 90, 30)),
            ),
        );
        buf.draw_text(0, 2, "STATIC", Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK));
    }

    let full_opts = GpuExportOptions::full()
        .with_omit_default_background(Rgba::BLACK)
        .with_omit_transparent_backgrounds(true);
    let export = renderer.export_frame(full_opts)?;

    assert!(
        export
            .features_used
            .contains(GpuFrameFeatures::TRANSPARENT_BG),
        "transparent [0; 4] cells must set GpuFrameFeatures::TRANSPARENT_BG"
    );
    assert!(
        export.features_used.contains(GpuFrameFeatures::ALPHA),
        "transparent/translucent cells must set GpuFrameFeatures::ALPHA"
    );
    assert!(
        export.background_runs.iter().all(|run| run.color.a > 0.0),
        "omit_transparent_backgrounds must omit alpha==0 background quads: {:?}",
        export.background_runs
    );
    assert_eq!(
        export.background_runs.len(),
        2,
        "only the translucent pill (2,1) and solid accent (5,1) should remain: {:?}",
        export.background_runs
    );
    assert!(
        export
            .text_runs
            .iter()
            .any(|run| run.y == 0 && run.text == "HUD"),
        "text over transparent background must still export: {:?}",
        export.text_runs
    );

    // Negative control: with omit_transparent_backgrounds(false), transparent
    // background runs are preserved when omit_default_background is opaque BLACK.
    let kept = renderer.snapshot_front_frame(
        GpuExportOptions::full()
            .with_omit_default_background(Rgba::BLACK)
            .with_omit_transparent_backgrounds(false),
    );
    assert!(
        kept.background_runs
            .iter()
            .any(|run| run.y == 0 && run.color.a == 0.0),
        "default omit_transparent_backgrounds=false must retain transparent runs"
    );

    // Sparse partial damage on row 1 col [2..3) and col [5..6) only: must
    // export ONLY those two damaged intervals and ignore row 0 and row 2.
    let sparse = export_buffer_frame(
        renderer.front_buffer(),
        None,
        None,
        GpuFrameMetadata::new(
            100,
            &[DamageRect::new(2, 1, 1, 1), DamageRect::new(5, 1, 1, 1)],
        ),
        GpuExportOptions::damaged_only()
            .with_omit_default_background(Rgba::BLACK)
            .with_omit_transparent_backgrounds(true),
    );
    assert_eq!(sparse.background_runs.len(), 2);
    assert_eq!(sparse.text_runs.len(), 2);
    assert_eq!(sparse.text_runs[0].text, "A");
    assert_eq!(sparse.text_runs[0].x, 2);
    assert_eq!(sparse.text_runs[1].text, "B");
    assert_eq!(sparse.text_runs[1].x, 5);
    assert!(
        !sparse
            .features_used
            .contains(GpuFrameFeatures::TRANSPARENT_BG),
        "sparse damage with no transparent cells must not set TRANSPARENT_BG"
    );

    Ok(())
}

#[cfg(feature = "markdown")]
#[test]
fn s5_t2_markdown_text_links_match_prose_skip_code_and_existing_links_and_flow_to_gpu() -> TestResult
{
    let hook = MarkdownInlineHook::from_text_links(|text, _ctx| find_issue_links(text));

    let source = concat!(
        "Fix GEN-42 and see [GEN-99](https://existing.example/99) or `GEN-77`.\n\n",
        "```text\nGEN-88\n```\n"
    );

    let mut buf = cellblit::OptimizedBuffer::new(80, 8);
    buf.clear(Rgba::BLACK);
    let mut links = LinkPool::new();
    let mut md = MarkdownRenderer::new(MarkdownStyle::default());
    let _ =
        md.render_to_with_links_and_inline_hook(&mut buf, (0, 0), source, &mut links, &hook, None);

    let damage = [DamageRect::new(0, 0, 80, 8)];
    let mut meta = GpuFrameMetadata::new(1, &damage);
    meta.full_redraw = true;
    let export = export_buffer_frame(&buf, None, Some(&links), meta, GpuExportOptions::full());
    assert!(
        export.features_used.contains(GpuFrameFeatures::HYPERLINKS),
        "custom text links must emit OSC 8 hyperlinks into GpuFrameExport"
    );

    let gen42 = export
        .text_runs
        .iter()
        .find(|run| run.text.contains("GEN-42"))
        .expect("GEN-42 run");
    assert_eq!(
        gen42.link_url.as_deref(),
        Some("https://tracker.example/GEN-42"),
        "prose match GEN-42 must get custom link URL"
    );

    // Negative control 1: existing Markdown link must retain its original URL.
    let gen99 = export
        .text_runs
        .iter()
        .find(|run| run.text.contains("GEN-99"))
        .expect("GEN-99 run");
    assert_eq!(
        gen99.link_url.as_deref(),
        Some("https://existing.example/99"),
        "existing Markdown link must not be overwritten by text_links"
    );

    // Negative control 2: inline code span must NOT be linked.
    let gen77 = export
        .text_runs
        .iter()
        .find(|run| run.text.contains("GEN-77"))
        .expect("GEN-77 run");
    assert_eq!(
        gen77.link_url, None,
        "inline code span must never be linked by text_links"
    );

    // Negative control 3: fenced code block must NOT be linked.
    let gen88 = export
        .text_runs
        .iter()
        .find(|run| run.text.contains("GEN-88"))
        .expect("GEN-88 run");
    assert_eq!(
        gen88.link_url, None,
        "fenced code block must never be linked by text_links"
    );

    Ok(())
}

#[cfg(feature = "markdown")]
const RETAINED_SOURCE: &str = concat!(
    "Fix GEN-42 and see [GEN-99](https://existing.example/prose) or `GEN-77`.\n\n",
    "```text\nGEN-88\n```\n\n",
    "| Ticket | Existing | Code |\n",
    "| --- | --- | --- |\n",
    "| GEN-43 | [Table docs](https://existing.example/table) | `GEN-78` |\n",
    "| GEN-12 | GEN-13 | GEN-14 |\n",
);

#[cfg(feature = "markdown")]
fn add_hosted_markdown(cli: &mut CliRenderer) {
    let mut md = MarkdownRenderable::new(
        "retained-links",
        MarkdownOptions {
            content: RETAINED_SOURCE.to_owned(),
            block_children: true,
            ..MarkdownOptions::default()
        },
    );
    md.state.width = Some(90);
    md.state.height = Some(18);
    md.set_buffered(true);
    md.set_inline_hook(Some(MarkdownInlineHook::from_text_links(|text, _ctx| {
        find_issue_links(text)
            .into_iter()
            .map(|link| match &text[link.range.clone()] {
                "GEN-12" => MarkdownTextLink::new(link.range, "javascript:rejected")
                    .with_label("DISALLOWED"),
                "GEN-13" => MarkdownTextLink::new(link.range, "https://rejected.example/\x1b")
                    .with_label("CONTROL"),
                "GEN-14" => MarkdownTextLink::new(
                    link.range,
                    format!("https://too-long.example/{}", "x".repeat(512)),
                )
                .with_label("TOO-LONG"),
                _ => link,
            })
            .collect()
    })));
    cli.root().add(Box::new(md));
}

#[cfg(feature = "markdown")]
const RETAINED_URLS: [(&str, &str); 4] = [
    ("GEN-42", "https://tracker.example/GEN-42"),
    ("GEN-99", "https://existing.example/prose"),
    ("GEN-43", "https://tracker.example/GEN-43"),
    ("Table docs", "https://existing.example/table"),
];

#[cfg(feature = "markdown")]
fn assert_retained_links(frame: &GpuFrameExport, enabled: bool) -> Vec<u32> {
    assert_eq!(
        frame.features_used.contains(GpuFrameFeatures::HYPERLINKS),
        enabled
    );
    let mut ids = Vec::new();
    for (label, url) in RETAINED_URLS {
        let run = frame
            .text_runs
            .iter()
            .find(|run| run.text.contains(label))
            .unwrap_or_else(|| panic!("missing link label {label}"));
        assert_eq!(run.link_url.as_deref(), enabled.then_some(url), "{label}");
        assert_eq!(run.link_id.is_some(), enabled, "{label}");
        ids.extend(run.link_id);
    }
    for label in [
        "GEN-77",
        "GEN-88",
        "GEN-78",
        "DISALLOWED",
        "CONTROL",
        "TOO-LONG",
    ] {
        let run = frame
            .text_runs
            .iter()
            .find(|run| run.text.contains(label))
            .unwrap_or_else(|| panic!("missing unlinked label {label}"));
        assert_eq!(run.link_url, None, "{label}");
        assert_eq!(run.link_id, None, "{label}");
    }
    ids
}

#[cfg(feature = "markdown")]
#[test]
fn s5_retained_headless_links_resolve_and_repaint_when_capability_changes() -> TestResult {
    let mut cli = CliRenderer::new(90, 18);
    cli.set_reuse_clean_frames(true);
    add_hosted_markdown(&mut cli);
    let options = GpuExportOptions::full();
    assert_retained_links(&cli.render_frame_export(options)?, false);
    let markdown = cli.root().children()[0]
        .as_any()
        .and_then(|node| node.downcast_ref::<MarkdownRenderable>())
        .ok_or("missing Markdown")?;
    assert!(
        markdown
            .children()
            .iter()
            .any(|child| child.downcast_ref::<TextTableRenderable>().is_some())
    );

    cli.capabilities_mut().hyperlinks = true;
    let ids = assert_retained_links(&cli.render_frame_export(options)?, true);
    assert_eq!(
        assert_retained_links(&cli.render_frame_export(options)?, true),
        ids
    );
    cli.capabilities_mut().hyperlinks = false;
    assert_retained_links(&cli.render_frame_export(options)?, false);
    Ok(())
}

#[cfg(feature = "markdown")]
#[test]
fn s5_retained_streaming_keeps_linked_prefix_and_resolves_appended_links() -> TestResult {
    let mut cli = CliRenderer::new(70, 12);
    cli.capabilities_mut().hyperlinks = true;
    cli.set_band_repaint(true);
    cli.set_verify_frame_diff(true);
    let md = MarkdownRenderable::new(
        "streaming-links",
        MarkdownOptions {
            content: "[Settled](https://stream.example/settled)\n\nTail".into(),
            streaming: true,
            ..MarkdownOptions::default()
        },
    );
    cli.root().add(Box::new(md));

    let options = GpuExportOptions::full();
    let first = cli.render_frame_export(options)?;
    let first_id = first
        .text_runs
        .iter()
        .find(|run| {
            run.text == "Settled"
                && run.link_url.as_deref() == Some("https://stream.example/settled")
        })
        .and_then(|run| run.link_id)
        .ok_or("missing settled link")?;

    let md = cli
        .root()
        .find_descendant_mut("streaming-links")
        .and_then(|node| node.as_any_mut())
        .and_then(|node| node.downcast_mut::<MarkdownRenderable>())
        .ok_or("missing Markdown")?;
    md.append_content(" [Appended](https://stream.example/appended)");
    assert!(md.measured_height(70).is_some_and(|height| height >= 2));
    let appended = cli.render_frame_export(options)?;
    assert!(appended.text_runs.iter().any(|run| {
        run.text == "Settled"
            && run.link_id == Some(first_id)
            && run.link_url.as_deref() == Some("https://stream.example/settled")
    }));
    assert!(appended.text_runs.iter().any(|run| {
        run.text == "Appended"
            && run.link_id.is_some_and(|id| id != first_id)
            && run.link_url.as_deref() == Some("https://stream.example/appended")
    }));
    Ok(())
}

#[cfg(feature = "markdown")]
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

#[cfg(feature = "markdown")]
impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("capture lock"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(feature = "markdown")]
fn primitive_markdown(capture: Capture) -> Result<CliRenderer, io::Error> {
    let mut cli = CliRenderer::with_terminal_unmanaged_writer(
        CliRendererConfig {
            width: 90,
            height: 18,
            ..CliRendererConfig::default()
        },
        Box::new(capture),
    )?;
    cli.capabilities_mut().hyperlinks = true;
    add_hosted_markdown(&mut cli);
    Ok(cli)
}

#[cfg(feature = "markdown")]
#[test]
fn s5_retained_primitive_gpu_and_osc8_use_presenting_pool_ids() -> TestResult {
    let capture = Capture::default();
    let mut cli = primitive_markdown(capture.clone())?;
    let pool = cli.link_pool().ok_or("missing primitive pool")?;
    let reserved = pool.alloc("https://unrelated.example");
    let table_id = pool.alloc(RETAINED_URLS[2].1);
    let ids = assert_retained_links(&cli.render_frame_export(GpuExportOptions::full())?, true);
    assert!(capture.0.lock().map_err(|_| "capture lock")?.is_empty());
    assert!(!ids.contains(&reserved));
    assert_eq!(ids[2], table_id);

    let pool = cli.link_pool().ok_or("missing primitive pool")?;
    assert_eq!(
        pool.active_count(),
        5,
        "rejected URLs must not consume slots"
    );
    for (&id, (_, url)) in ids.iter().zip(RETAINED_URLS) {
        assert_eq!(pool.get(id), Some(url));
    }

    // This API can paint headlessly even when the renderer has a terminal.
    // Returning to primitive export must restore the presenting pool's IDs.
    cli.set_reuse_clean_frames(true);
    cli.set_headless_capabilities(cli.capabilities().clone());
    let _ = cli.render_frame_headless();
    assert_eq!(
        assert_retained_links(&cli.render_frame_export(GpuExportOptions::full())?, true),
        ids
    );
    cli.render_frame()?;
    let bytes = std::mem::take(&mut *capture.0.lock().map_err(|_| "capture lock")?);
    let output = String::from_utf8_lossy(&bytes);
    for (&id, (_, url)) in ids.iter().zip(RETAINED_URLS) {
        assert!(
            output.contains(&format!("\x1b]8;id={id};{url}\x1b\\")),
            "missing OSC 8 opener for {url}"
        );
    }
    assert!(output.contains("\x1b]8;;\x1b\\"), "missing OSC 8 closer");
    for rejected in [
        "javascript:rejected",
        "rejected.example",
        "too-long.example",
        "unrelated.example",
        "tracker.example/GEN-77",
        "tracker.example/GEN-78",
        "tracker.example/GEN-88",
    ] {
        assert!(
            !output.contains(rejected),
            "unexpected OSC 8 target {rejected}"
        );
    }

    let pool = cli.link_pool().ok_or("missing primitive pool")?;
    pool.clear();
    pool.alloc("https://unrelated.example");
    assert_eq!(pool.alloc("https://recycled.example"), table_id);
    let repainted =
        assert_retained_links(&cli.render_frame_export(GpuExportOptions::full())?, true);
    assert!(!repainted.contains(&table_id));
    Ok(())
}

#[cfg(feature = "markdown")]
#[test]
fn s5_t3_markdown_text_links_handle_labels_overlaps_and_bad_ranges_safely() -> TestResult {
    // Matcher intentionally returns:
    // - an out-of-bounds range
    // - an inverted/empty range
    // - a non-UTF-8-boundary range inside multi-byte emoji
    // - two overlapping matches (earliest/longest wins)
    // - a valid match with a replacement display label
    let hook = MarkdownInlineHook::from_text_links(|text, _ctx| {
        let mut links = Vec::new();
        links.push(MarkdownTextLink::new(999..1005, "https://bad.example/oob"));
        links.push(MarkdownTextLink::new(3..3, "https://bad.example/empty"));
        links.push(MarkdownTextLink::new(1..2, "https://bad.example/mid-utf8"));
        if let Some(pos) = text.find("ABCDEF") {
            // Shorter overlap starting at same byte + later overlap starting inside it.
            links.push(MarkdownTextLink::new(pos..pos + 3, "https://short.example"));
            links.push(
                MarkdownTextLink::new(pos..pos + 6, "https://long.example").with_label("#LONG"),
            );
            links.push(MarkdownTextLink::new(
                pos + 2..pos + 5,
                "https://overlap.example",
            ));
        }
        links
    });

    // Retained export preserves the chosen label, style, and URL.
    let mut cli = CliRenderer::new(40, 4);
    cli.capabilities_mut().hyperlinks = true;
    let mut md = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            renderable: RenderableOptions {
                width: Some(40),
                height: Some(4),
                ..RenderableOptions::default()
            },
            content: "🚀 ABCDEF done".to_string(),
            ..MarkdownOptions::default()
        },
    );
    md.set_inline_hook(Some(hook.clone()));
    cli.root().add(Box::new(md));

    let retained_export = cli.render_frame_export(GpuExportOptions::full())?;
    let retained_replaced = retained_export
        .text_runs
        .iter()
        .find(|run| run.text.contains("#LONG"))
        .expect("longest valid match must render replacement label #LONG");
    assert!(
        retained_replaced
            .attributes
            .contains(cellblit::style::TextAttributes::UNDERLINE),
        "custom text link must inherit link underline styling"
    );
    assert_eq!(
        retained_replaced.link_url.as_deref(),
        Some("https://long.example")
    );

    // With an explicit LinkPool, OSC 8 URLs resolve onto GpuTextRun and skipped
    //    overlaps / bad ranges never emit links.
    let mut buf = cellblit::OptimizedBuffer::new(40, 4);
    buf.clear(Rgba::BLACK);
    let mut links = LinkPool::new();
    let mut md_renderer = MarkdownRenderer::new(MarkdownStyle::default());
    let _ = md_renderer.render_to_with_links_and_inline_hook(
        &mut buf,
        (0, 0),
        "🚀 ABCDEF done",
        &mut links,
        &hook,
        None,
    );

    let damage = [DamageRect::new(0, 0, 40, 4)];
    let mut meta = GpuFrameMetadata::new(2, &damage);
    meta.full_redraw = true;
    let export = export_buffer_frame(&buf, None, Some(&links), meta, GpuExportOptions::full());
    let replaced = export
        .text_runs
        .iter()
        .find(|run| run.text.contains("#LONG"))
        .expect("longest valid match must render replacement label #LONG");
    assert_eq!(replaced.link_url.as_deref(), Some("https://long.example"));
    assert!(
        export
            .text_runs
            .iter()
            .all(|run| run.link_url.as_deref() != Some("https://overlap.example")),
        "overlapping match must be skipped"
    );
    assert!(
        export
            .text_runs
            .iter()
            .all(|run| run.link_url.as_deref() != Some("https://bad.example/mid-utf8")),
        "non-UTF-8 boundary range must be ignored without panicking"
    );

    Ok(())
}

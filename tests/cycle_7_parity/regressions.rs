use std::sync::{Arc, Mutex};

use cellblit::color::Rgba;
use cellblit::renderer::{Renderer, RendererOptions};
#[cfg(feature = "image")]
use cellblit::retained::{
    CliRenderer, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions, SurfacePlacement,
};
use cellblit::retained::{
    Renderable, RenderableOptions, ScrollbackRenderContext, ScrollbackSnapshot, TextRenderable,
};
#[cfg(feature = "image")]
use cellblit::terminal::Capabilities;

#[cfg(feature = "image")]
use crate::kitty_and_budget::noisy_image;
use crate::{SharedWriter, TestResult, split_footer_capturing};

#[test]
fn verifier_regressions_stdout_escape_bounds_split_footer_roundtrip_and_drop_recovery() -> TestResult
{
    use cellblit::ScreenMode;
    use cellblit::renderer::FrameSideband;

    // Regression 5a + 5b + 5c + 8:
    // - Completed SGR escape followed by newline-less flood MUST stay bounded.
    // - Split OSC sequence across render_frame() MUST NOT leak escape payload text.
    // - pending_scrollback_tail_column() MUST ignore ANSI escape width.
    // - Shrinking captured_stdout_max_bytes() MUST stay <= new cap with marker.
    let (mut renderer, sink) = split_footer_capturing(40, 10, 3);
    let cap = 24 * 1024;
    renderer.set_captured_stdout_max_bytes(cap);

    // 5c: Pending partial line with SGR escape counts only visible columns ("hi" = 2).
    assert!(renderer.capture_stdout_to_scrollback_checked("\x1b[31mhi")?);
    assert_eq!(renderer.pending_scrollback_tail_column(), 2);
    renderer.reset_scrollback();

    // 5b: Split OSC across a render_frame() boundary must not leak "tle".
    assert!(renderer.capture_stdout_bytes_to_scrollback(b"pre\x1b]0;win-ti")?);
    let _ = sink.take_bytes();
    renderer.render_frame()?;
    let mid = sink.take_string();
    assert!(
        mid.contains("pre") && !mid.contains("win-ti"),
        "prefix before incomplete escape should flush while escape stays held: {mid:?}"
    );
    assert!(renderer.capture_stdout_bytes_to_scrollback(b"tle\x1b\\post\n")?);
    renderer.render_frame()?;
    let after = sink.take_string();
    assert!(
        after.contains("post") && !after.contains("tle"),
        "completed OSC across render_frame must not leak tail bytes: {after:?}"
    );

    // 5a: Newline-less flood starting with completed SGR must flush and stay bounded.
    let flood = format!("\x1b[32m{}", "X".repeat(64 * 1024));
    let accepted = renderer.capture_stdout_to_scrollback_checked(&flood)?;
    assert!(
        !accepted,
        "newline-less flood with completed SGR must trigger backpressure"
    );
    assert!(
        renderer.captured_stdout_queued_bytes() <= cap,
        "newline-less flood exceeded cap {cap}: {}",
        renderer.captured_stdout_queued_bytes()
    );
    assert!(
        renderer.captured_stdout_dropped_lines() > 0,
        "newline-less flood must drop excess rows"
    );

    // 8: Shrinking max_bytes below current bytes keeps queued_bytes <= new_cap.
    let small_cap = 7_500;
    renderer.set_captured_stdout_max_bytes(small_cap);
    assert!(
        renderer.captured_stdout_queued_bytes() <= small_cap,
        "shrinking max_bytes to {small_cap} exceeded cap: {}",
        renderer.captured_stdout_queued_bytes()
    );

    // Regression 3: SplitFooter -> AlternateScreen -> SplitFooter must NOT duplicate flushed rows.
    renderer.reset_scrollback();
    renderer.set_captured_stdout_max_bytes(64 * 1024);
    renderer.render_frame()?;
    let _ = sink.take_bytes();
    renderer.capture_stdout_to_scrollback("UNIQUE_ROUNDTRIP_ROW\n")?;
    renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
    let alt_out = sink.take_string();
    assert_eq!(
        alt_out.matches("UNIQUE_ROUNDTRIP_ROW").count(),
        1,
        "leaving split-footer must flush pending row once: {alt_out:?}"
    );
    renderer.set_screen_mode(ScreenMode::SplitFooter { footer_height: 3 })?;
    let _ = sink.take_bytes();
    renderer.render_frame()?;
    let return_out = sink.take_string();
    assert_eq!(
        return_out.matches("UNIQUE_ROUNDTRIP_ROW").count(),
        0,
        "returning to split-footer must not re-emit already flushed row: {return_out:?}"
    );

    // Regression 2: A commit that fits `limit` alone while `commit + footer > limit`
    // must NOT permanently freeze subsequent frames.
    renderer.root().add(Box::new(TextRenderable::new(
        "footer-ok",
        "FOOTER_ALIVE_TOKEN",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(20),
            height: Some(1),
            fg: Some(Rgba::from_rgb_u8(200, 120, 80)),
            bg: Some(Rgba::from_rgb_u8(15, 25, 35)),
            ..RenderableOptions::default()
        },
    )));
    renderer.set_max_frame_bytes(Some(65_536));
    renderer.render_frame()?;
    let _ = sink.take_bytes();

    // Footer full repaint is ~250 B; set limit to 450 B and queue a ~320 B commit
    // (fits 450 alone, exceeds 450 when combined with the footer!).
    renderer.set_max_frame_bytes(Some(450));
    let medium_body = (0..8)
        .map(|i| format!("MED_COMMIT_ROW_{i:02}_0123456789ABCDEF01234"))
        .collect::<Vec<_>>()
        .join("\n");
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        ScrollbackSnapshot::new(Box::new(TextRenderable::new(
            "medium-commit",
            medium_body,
            RenderableOptions {
                width: Some(40),
                height: Some(8),
                ..RenderableOptions::default()
            },
        )))
        .with_width(40)
        .with_height(8)
    })?;
    renderer.render_frame()?;
    let _ = sink.take_bytes();
    // Next frame with a small line MUST NOT be permanently frozen!
    renderer.capture_stdout_to_scrollback("UNFROZEN_OK\n")?;
    renderer.render_frame()?;
    let unfrozen = sink.take_string();
    assert!(
        unfrozen.contains("UNFROZEN_OK") && unfrozen.contains("FOOTER_ALIVE_TOKEN"),
        "split-footer must recover and render subsequent frames without freezing: {unfrozen:?}"
    );

    // Regression 4c: Repeating identical oversized manual sideband deduplicates frame:dropped.
    let sb_sink = SharedWriter::new();
    let mut sb_renderer = Renderer::new_with_writer(
        10,
        2,
        RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
        Box::new(sb_sink),
    )?;
    let sb_drops = Arc::new(Mutex::new(0_usize));
    let sb_drops_cb = Arc::clone(&sb_drops);
    sb_renderer.set_on_frame_dropped(Some(Box::new(move |_| {
        *sb_drops_cb
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
    })));
    sb_renderer.set_max_frame_bytes(Some(256));
    let huge_sb = FrameSideband::new(vec![b'A'; 400], Vec::new());
    sb_renderer
        .buffer()
        .draw_text(0, 0, "OK", cellblit::Style::NONE);
    sb_renderer.present_with_sideband(huge_sb.clone())?;
    sb_renderer
        .buffer()
        .draw_text(0, 0, "OK", cellblit::Style::NONE);
    sb_renderer.present_with_sideband(huge_sb)?;
    assert_eq!(
        *sb_drops
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        1,
        "identical oversized sideband across frames must fire frame:dropped once"
    );
    Ok(())
}

#[cfg(feature = "image")]
#[test]
fn verifier_regression_kitty_direct_boundary_and_blocks_fallback_clean_reuse() -> TestResult {
    // Regression 1 & 9:
    // - A KittyDirect image scaled close to the frame limit MUST NOT infinite-defer
    //   due to the 96-byte placement overhead mismatch.
    // - Once an oversized image falls back to Blocks, steady-state frames under
    //   reuse_clean_frames = true must become clean (not dirty every frame).
    let img_data = noisy_image(96, 96, 99);
    let mut renderer = CliRenderer::new(40, 12);
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps.kitty_unicode_placeholders = false;
    renderer.set_headless_capabilities(caps);
    renderer.set_headless_cell_pixel_size(Some((8, 16)));
    renderer.set_reuse_clean_frames(true);

    // Part A: Tiny limit forces Blocks fallback -> frame 1 draws blocks, frame 2 is clean.
    renderer.set_max_frame_bytes(Some(1_500));
    let mut img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            id: Some("blocks-steady".to_owned()),
            left: 0,
            top: 0,
            width: Some(12),
            height: Some(6),
            ..RenderableOptions::default()
        },
        source: Some(img_data.clone().into()),
        fit: ImageFit::Fit,
        protocol: ImageProtocol::Kitty,
        ..ImageRenderableOptions::default()
    });
    img.set_kitty_placement(SurfacePlacement::KittyDirect);
    renderer.root().add(Box::new(img));
    let _ = renderer.render_frame_headless();
    let _ = renderer.take_headless_sideband();
    assert!(
        !renderer.needs_redraw(),
        "steady-state Blocks fallback image must not keep tree dirty every frame"
    );

    // Part B: Sweep tight frame limits around a single KittyDirect upload's boundary;
    // every limit must either upload or fall back to Blocks within 2 frames (never infinite defer).
    for limit in [2_000, 4_000, 6_000, 8_000, 12_000] {
        let mut r = CliRenderer::new(40, 12);
        let mut c = Capabilities::default();
        c.kitty_graphics = true;
        c.kitty_unicode_placeholders = false;
        r.set_headless_capabilities(c);
        r.set_headless_cell_pixel_size(Some((8, 16)));
        r.set_max_frame_bytes(Some(limit));
        let mut im = ImageRenderable::new(ImageRenderableOptions {
            renderable: RenderableOptions {
                id: Some("edge-img".to_owned()),
                left: 0,
                top: 0,
                width: Some(4),
                height: Some(2),
                ..RenderableOptions::default()
            },
            source: Some(img_data.clone().into()),
            fit: ImageFit::Fit,
            protocol: ImageProtocol::Kitty,
            ..ImageRenderableOptions::default()
        });
        im.set_kitty_placement(SurfacePlacement::KittyDirect);
        r.root().add(Box::new(im));
        let _ = r.render_frame_headless();
        assert!(
            !r.image_uploads_pending(),
            "single KittyDirect image at limit={limit} must never enter an infinite defer loop"
        );
    }
    Ok(())
}

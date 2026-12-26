use std::sync::{Arc, Mutex};

#[cfg(feature = "image")]
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
#[cfg(feature = "image")]
use cellblit::image::NativeImage;
use cellblit::renderer::{
    DEFAULT_MAX_FRAME_BYTES, FrameDroppedEvent, Renderer, RendererOptions,
};
#[cfg(feature = "image")]
use cellblit::retained::{
    CliRenderer, CliRendererConfig, ExternalOutputMode, ImageFit, ImageProtocol, ImageRenderable,
    ImageRenderableOptions, SurfacePlacement,
};
use cellblit::retained::{
    Renderable, RenderableOptions, ScrollbackRenderContext, ScrollbackSnapshot, TextRenderable,
};
#[cfg(feature = "image")]
use cellblit::terminal::Capabilities;

use crate::{SharedWriter, TestResult, split_footer_capturing};

#[cfg(feature = "image")]
pub fn noisy_image(width: u32, height: u32, seed: u32) -> NativeImage {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let mut state = seed.wrapping_mul(0x9E37_79B1).max(1);
    for _ in 0..(width * height) {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        rgba.push((state & 0xFF) as u8);
        rgba.push(((state >> 8) & 0xFF) as u8);
        rgba.push(((state >> 16) & 0xFF) as u8);
        rgba.push(255);
    }
    NativeImage::from_rgba(rgba, width, height).expect("valid synthetic image")
}

#[cfg(feature = "image")]
#[test]
fn oversized_multi_kitty_scene_draws_cells_and_defers_uploads_across_frames() -> TestResult {
    const MAX_DEFERRED_FRAMES: usize = 10;

    assert_eq!(DEFAULT_MAX_FRAME_BYTES, 8 * 1024 * 1024);

    // Three distinct 48x48 noisy images (~7-10 KiB PNG wire each, ~25 KiB total).
    let img_a = noisy_image(48, 48, 11);
    let img_b = noisy_image(48, 48, 22);
    let img_c = noisy_image(48, 48, 33);

    let sink = SharedWriter::new();
    let config = CliRendererConfig {
        width: 40,
        height: 12,
        external_output_mode: ExternalOutputMode::CaptureStdout,
        use_kitty_keyboard: None,
        use_mouse: false,
        ..CliRendererConfig::default()
    };
    let mut renderer =
        CliRenderer::with_terminal_split_footer_and_writer(config, 6, Box::new(sink.clone()))?;
    // Seed both Kitty graphics capability (probe id 31) and startup cursor position so frame 1 presents immediately.
    let _ = renderer.filter_input(b"\x1b_Gi=31;OK\x1b\\\x1b[1;1R\x1b[?62;4c");
    assert!(
        renderer.capabilities().kitty_graphics,
        "Kitty capability reply must enable kitty_graphics"
    );

    // Frame limit that fits cells + 1 image (~12 KiB) while 3 images (~25+ KiB) exceed it.
    let frame_limit = 16_000;
    renderer.set_max_frame_bytes(Some(frame_limit));
    assert_eq!(renderer.max_frame_bytes(), Some(frame_limit));

    renderer.root().add(Box::new(TextRenderable::new(
        "ui-label",
        "LIVE_UI_OK",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(12),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));

    for (id, left, native) in [
        ("img-1", 0, img_a),
        ("img-2", 8, img_b),
        ("img-3", 16, img_c),
    ] {
        let mut img = ImageRenderable::new(ImageRenderableOptions {
            renderable: RenderableOptions {
                id: Some(id.to_owned()),
                left,
                top: 1,
                width: Some(6),
                height: Some(4),
                ..RenderableOptions::default()
            },
            source: Some(native.into()),
            fit: ImageFit::Fit,
            protocol: ImageProtocol::Kitty,
            ..ImageRenderableOptions::default()
        });
        img.set_kitty_placement(SurfacePlacement::KittyDirect);
        renderer.root().add(Box::new(img));
    }

    // Drain any startup query bytes before measuring frame 1.
    let _ = sink.take_bytes();

    // Frame 1: cells MUST draw and total bytes MUST stay <= frame_limit, while
    // remaining Kitty uploads are deferred to subsequent frames.
    renderer.render_frame()?;
    let frame1 = sink.take_bytes();
    let frame1_text = String::from_utf8_lossy(&frame1);
    assert!(
        frame1.len() <= frame_limit,
        "frame 1 wrote {} bytes, exceeding limit {frame_limit}",
        frame1.len()
    );
    assert!(
        frame1_text.contains("LIVE_UI_OK"),
        "frame 1 must draw UI cells even when images exceed the frame limit"
    );
    assert!(
        frame1_text.contains("a=t"),
        "frame 1 must upload at least one Kitty image that fits"
    );
    assert!(
        renderer.image_uploads_pending(),
        "remaining Kitty uploads must be marked pending after frame 1"
    );
    assert!(
        renderer.take_render_request(),
        "deferred Kitty uploads must request another render"
    );

    // Subsequent frames upload the remaining images while respecting the per-frame limit.
    let mut total_transmit_bytes = frame1.len();
    let mut frames_run = 1_usize;
    let mut placements = frame1_text.matches("a=p").count();
    for _ in 1..MAX_DEFERRED_FRAMES {
        if !renderer.image_uploads_pending() {
            break;
        }
        renderer.render_frame()?;
        let bytes = sink.take_bytes();
        assert!(
            bytes.len() <= frame_limit,
            "frame {} wrote {} bytes, exceeding limit {frame_limit}",
            frames_run + 1,
            bytes.len()
        );
        total_transmit_bytes += bytes.len();
        placements += String::from_utf8_lossy(&bytes).matches("a=p").count();
        frames_run += 1;
    }

    assert!(
        !renderer.image_uploads_pending(),
        "all 3 Kitty images must finish uploading within {MAX_DEFERRED_FRAMES} frames"
    );
    assert_ne!(
        frames_run, 1,
        "deferred uploads must span more than one frame"
    );
    assert_ne!(
        total_transmit_bytes,
        frame1.len(),
        "deferred frames must emit additional Kitty upload bytes"
    );
    assert!(
        total_transmit_bytes > frame_limit,
        "negative control: combined image traffic ({total_transmit_bytes}) must exceed {frame_limit}"
    );
    assert!(
        placements >= 3,
        "all 3 Kitty images must be placed across the deferred frames, saw {placements}"
    );
    Ok(())
}

#[cfg(feature = "image")]
#[test]
fn single_oversized_kitty_image_retries_at_placement_size_then_falls_back_to_blocks() -> TestResult
{
    // 160x160 noisy image: unscaled PNG is ~75 KiB -> Kitty base64 ~100 KiB.
    // Displayed in a 4x2 cell rect with 8x16 cell pixels = 32x32 px (~3.2 KiB PNG -> ~4.4 KiB wire).
    let large_photo = noisy_image(160, 160, 77);

    // Part 1: Frame limit of 12 KiB is far smaller than the 100 KiB full-res upload,
    // but larger than the 32x32 placement-size copy (~4.4 KiB) -> succeeds as Kitty!
    let mut renderer = CliRenderer::new(40, 12);
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps.kitty_unicode_placeholders = false;
    renderer.set_headless_capabilities(caps.clone());
    renderer.set_headless_cell_pixel_size(Some((8, 16)));
    renderer.set_max_frame_bytes(Some(12_000));

    let mut img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            id: Some("photo-retry".to_owned()),
            left: 0,
            top: 0,
            width: Some(4),
            height: Some(2),
            ..RenderableOptions::default()
        },
        source: Some(large_photo.clone().into()),
        fit: ImageFit::Fit,
        protocol: ImageProtocol::Kitty,
        ..ImageRenderableOptions::default()
    });
    img.set_kitty_placement(SurfacePlacement::KittyDirect);
    renderer.root().add(Box::new(img));

    let _ = renderer.render_frame_headless();
    let sideband = renderer.take_headless_sideband();
    let before = String::from_utf8_lossy(sideband.before_cells());
    assert!(
        before.contains("a=t") && sideband.byte_len() <= 12_000,
        "oversized Kitty image must retry at displayed placement size and fit within 12 KiB, got {} bytes",
        sideband.byte_len()
    );

    // Part 2: When even the placement-size copy exceeds the frame limit (limit = 1500 B
    // while displayed rect is 12x6 = 96x96 px -> ~35 KiB PNG), fall back to Blocks!
    let mut fallback_renderer = CliRenderer::new(40, 12);
    fallback_renderer.set_headless_capabilities(caps);
    fallback_renderer.set_headless_cell_pixel_size(Some((8, 16)));
    fallback_renderer.set_max_frame_bytes(Some(1_500));

    let mut huge_placed = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            id: Some("photo-blocks".to_owned()),
            left: 0,
            top: 0,
            width: Some(12),
            height: Some(6),
            ..RenderableOptions::default()
        },
        source: Some(large_photo.into()),
        fit: ImageFit::Fit,
        protocol: ImageProtocol::Kitty,
        ..ImageRenderableOptions::default()
    });
    huge_placed.set_kitty_placement(SurfacePlacement::KittyDirect);
    fallback_renderer.root().add(Box::new(huge_placed));

    let buf = fallback_renderer.render_frame_headless();
    let mut block_cells = 0_usize;
    for y in 0..6 {
        for x in 0..12 {
            if let Some(cell) = buf.get(x, y)
                && matches!(cell.content, CellContent::Char(_))
            {
                block_cells += 1;
            }
        }
    }
    let fb_sideband = fallback_renderer.take_headless_sideband();
    assert!(
        fb_sideband.is_empty(),
        "image too large even at placement size must not emit Kitty sideband, got {} bytes",
        fb_sideband.byte_len()
    );
    assert!(
        block_cells > 0,
        "image too large even at placement size must fall back to drawing quadrant blocks"
    );
    Ok(())
}

#[test]
fn oversized_cells_and_split_footer_commit_emit_frame_dropped_once_per_content_and_recover()
-> TestResult {
    // Part 1: Cells alone exceed max_frame_bytes -> frame:dropped fires once per
    // distinct content, nothing is written for the dropped frame, and a later
    // smaller frame draws normally without freezing.
    let (mut renderer, sink) = split_footer_capturing(40, 8, 4);
    let dropped_events = Arc::new(Mutex::new(Vec::<FrameDroppedEvent>::new()));
    let dropped_cb = Arc::clone(&dropped_events);
    let listener_id = renderer.on_frame_dropped(move |event| {
        dropped_cb
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(event);
    });

    renderer.root().add(Box::new(TextRenderable::new(
        "wide-text",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!!!!",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(40),
            height: Some(1),
            fg: Some(Rgba::from_rgb_u8(255, 80, 40)),
            bg: Some(Rgba::from_rgb_u8(10, 20, 30)),
            ..RenderableOptions::default()
        },
    )));
    // Tight limit smaller than the encoded footer cells.
    renderer.set_max_frame_bytes(Some(48));
    let _ = sink.take_bytes();

    // Frame 1: dropped, event fires once, 0 bytes written to terminal.
    renderer.render_frame()?;
    assert!(
        sink.take_bytes().is_empty(),
        "dropped oversized frame must not write partial bytes to terminal"
    );
    {
        let events = dropped_events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            events.len(),
            1,
            "expected 1 frame:dropped event: {events:?}"
        );
        assert!(events[0].bytes > 48);
        assert_eq!(events[0].limit, 48);
    }
    assert_eq!(renderer.dropped_frames(), 1);
    assert!(renderer.dropped_frame_bytes() > 48);

    // Frame 2: same oversized content -> deduplicated (no second event).
    renderer.render_frame()?;
    assert_eq!(sink.take_bytes(), Vec::<u8>::new());
    assert_eq!(
        dropped_events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1,
        "repeating identical oversized frame must not spam frame:dropped"
    );

    // Frame 3: raise limit so frame fits -> draws cleanly without poisoning.
    renderer.set_max_frame_bytes(Some(65_536));
    renderer.render_frame()?;
    let recovered = sink.take_string();
    assert!(
        recovered.contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
        "subsequent frame within limit must recover and draw cleanly: {recovered:?}"
    );

    // Part 2: Split-footer scrollback commit larger than one frame is dropped
    // and reported through frame:dropped while later small commits still render.
    // A 60x40 snapshot encodes to ~2.5 KiB (> 2 KiB) while the footer + small line
    // stay well under 2 KiB.
    renderer.set_max_frame_bytes(Some(2_000));
    let huge_body = (0..60)
        .map(|i| format!("HUGE_ROW_SENTINEL_{i:02}_0123456789ABCDEF012"))
        .collect::<Vec<_>>()
        .join("\n");
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        ScrollbackSnapshot::new(Box::new(TextRenderable::new(
            "huge-commit",
            huge_body,
            RenderableOptions {
                width: Some(40),
                height: Some(60),
                fg: Some(Rgba::from_rgb_u8(200, 150, 100)),
                bg: Some(Rgba::from_rgb_u8(10, 20, 30)),
                ..RenderableOptions::default()
            },
        )))
        .with_width(40)
        .with_height(60)
    })?;
    renderer.capture_stdout_to_scrollback("AFTER_DROP\n")?;

    let _ = sink.take_bytes();
    renderer.render_frame()?;
    let after = sink.take_string();
    assert!(
        !after.contains("HUGE_ROW_SENTINEL"),
        "oversized split-footer commit must be dropped and never emitted: {after:?}"
    );
    assert!(
        after.contains("AFTER_DROP"),
        "small commit after an oversized dropped commit must still render: {after:?}"
    );
    {
        let events = dropped_events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            events.len(),
            2,
            "oversized split-footer scrollback commit must fire frame:dropped: {events:?}"
        );
        assert!(events[1].bytes > 2_000);
        assert_eq!(events[1].limit, 2_000);
    }

    assert!(renderer.off_frame_dropped(listener_id));

    // Part 3: Primitive Renderer direct max_frame_bytes + set_on_frame_dropped check.
    let direct_sink = SharedWriter::new();
    let mut direct = Renderer::new_with_writer(
        20,
        2,
        RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
        Box::new(direct_sink.clone()),
    )?;
    assert_eq!(direct.max_frame_bytes(), Some(DEFAULT_MAX_FRAME_BYTES));
    let direct_drops = Arc::new(Mutex::new(Vec::<FrameDroppedEvent>::new()));
    let direct_drops_cb = Arc::clone(&direct_drops);
    direct.set_on_frame_dropped(Some(Box::new(move |ev| {
        direct_drops_cb
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(ev);
    })));
    direct.set_max_frame_bytes(Some(16));
    direct
        .buffer()
        .draw_text(0, 0, "DIRECT_OVERSIZED_ROW", cellblit::Style::NONE);
    direct.present()?;
    assert_eq!(direct_sink.take_bytes(), Vec::<u8>::new());
    assert_eq!(
        direct_drops
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
    assert_eq!(direct.dropped_frames(), 1);
    direct.set_max_frame_bytes(None);
    direct
        .buffer()
        .draw_text(0, 0, "DIRECT_RECOVERED", cellblit::Style::NONE);
    direct.present()?;
    assert!(direct_sink.take_string().contains("DIRECT_RECOVERED"));
    Ok(())
}

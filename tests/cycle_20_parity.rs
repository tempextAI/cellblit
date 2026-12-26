//! Cycle 20 upstream parity tests for `anomalyco/opentui` `v0.9.13`
//! (`c9774b5d..81983f30`):
//! - `#2251`: re-send Kitty images after `ESC[2J]` / `ESC[3J]` screen clears and
//!   split-footer replay resets (while a forced frame alone sends nothing).
//! - `#2253`: delete Kitty images on the departing screen before switching
//!   between primary and alternate screens, and re-send on the next frame.
//! - `#2252`: keep showing the last decoded video frame on seek to/past end and
//!   non-looping advance to end, while still surfacing non-EOF decode errors.

use std::io;
use std::sync::{Arc, Mutex};

use cellblit::renderer::ScreenMode;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, PixelSource, Renderable, RenderableOptions, SurfaceOptions,
    SurfacePlacement, SurfaceRenderable, TextRenderable,
};
use cellblit::terminal::graphics::ImageId;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A valid 1 x 1 red PNG (70 bytes).
const ONE_PIXEL_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn take_bytes(&self) -> Vec<u8> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    }
}

impl io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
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

fn extract_kitty_controls(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    text.split("\x1b_G")
        .skip(1)
        .filter_map(|part| {
            let body = part.split("\x1b\\").next()?;
            let ctrl = body.split_once(';').map_or(body, |(c, _)| c);
            Some(ctrl.to_string())
        })
        .collect()
}

fn has_kitty_upload(bytes: &[u8], image_id: u32) -> bool {
    let id_tag = format!("i={image_id}");
    extract_kitty_controls(bytes).iter().any(|ctrl| {
        ctrl.split(',').any(|p| p == id_tag)
            && ctrl
                .split(',')
                .any(|p| p == "a=t" || p == "a=T" || p == "f=100" || p == "f=32")
    })
}

fn has_kitty_delete(bytes: &[u8], image_id: u32) -> bool {
    let id_tag = format!("i={image_id}");
    extract_kitty_controls(bytes)
        .iter()
        .any(|ctrl| ctrl.split(',').any(|p| p == "a=d") && ctrl.split(',').any(|p| p == id_tag))
}

fn surface_node(
    id: u32,
    placement: SurfacePlacement,
) -> Result<SurfaceRenderable, Box<dyn std::error::Error>> {
    let image_id = ImageId::new(id)?;
    Ok(SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
            .with_image_id(image_id)
            .with_placement(placement)
            .with_renderable(RenderableOptions {
                left: 0,
                top: 0,
                width: Some(4),
                height: Some(2),
                ..RenderableOptions::default()
            }),
    ))
}

#[test]
fn t1_kitty_images_resend_after_split_footer_replay_reset_not_forced_frame() -> TestResult {
    let sink = SharedWriter::default();
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        4,
        Box::new(sink.clone()),
    )?;
    cli.capabilities_mut().kitty_graphics = true;
    cli.capabilities_mut().kitty_unicode_placeholders = false;
    cli.capabilities_mut().tmux = false;
    let _ = sink.take_bytes();

    cli.root()
        .add(Box::new(surface_node(201, SurfacePlacement::KittyDirect)?));
    cli.root().add(Box::new(TextRenderable::new(
        "label",
        "v1",
        RenderableOptions {
            left: 6,
            top: 0,
            width: Some(10),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));

    // Frame 1 uploads the Kitty image.
    cli.render_frame()?;
    let frame1 = sink.take_bytes();
    assert!(
        has_kitty_upload(&frame1, 201),
        "initial split-footer frame must transmit Kitty image 201"
    );

    // Negative control: repainting a sibling text node (forcing a frame without
    // clearing the screen) must NOT re-transmit the Kitty image.
    if let Some(label) = cli.root().get_as_mut::<TextRenderable>("label") {
        label.set_content("v2");
    }
    cli.render_frame()?;
    let forced = sink.take_bytes();
    assert!(
        !has_kitty_upload(&forced, 201),
        "forced text repaint without screen clear must not re-send Kitty image"
    );

    // Split-footer replay reset writes ESC[2J (and ESC[3J when clear_saved_lines=true),
    // which causes kitty/Ghostty to drop unplaced images. Next frame must re-transmit.
    cli.reset_split_footer_for_replay(false)?;
    let reset_bytes = sink.take_bytes();
    assert!(
        find_bytes(&reset_bytes, b"\x1b[2J").is_some(),
        "split-footer replay reset must emit ESC[2J"
    );

    cli.render_frame()?;
    let after_reset = sink.take_bytes();
    assert!(
        has_kitty_upload(&after_reset, 201),
        "frame after split-footer replay reset (ESC[2J) must re-transmit Kitty image 201"
    );

    // Repeat with clear_saved_lines=true (ESC[3J).
    cli.reset_split_footer_for_replay(true)?;
    let _ = sink.take_bytes();
    cli.render_frame()?;
    let after_saved_reset = sink.take_bytes();
    assert!(
        has_kitty_upload(&after_saved_reset, 201),
        "frame after split-footer replay reset (ESC[3J) must re-transmit Kitty image 201"
    );

    Ok(())
}

#[test]
fn retained_kitty_direct_placement_retries_after_footer_geometry_is_known() -> TestResult {
    let sink = SharedWriter::default();
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        4,
        Box::new(sink.clone()),
    )?;
    cli.capabilities_mut().kitty_graphics = true;
    cli.capabilities_mut().tmux = false;
    let _ = sink.take_bytes();
    let _ = cli.take_render_request();

    let id = ImageId::new(205)?;
    let surface = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
            .with_image_id(id)
            .with_placement(SurfacePlacement::KittyDirect)
            .with_retain_image_on_remove(true)
            .with_renderable(RenderableOptions {
                left: 0,
                top: 0,
                width: Some(4),
                height: Some(2),
                ..RenderableOptions::default()
            }),
    );
    cli.root().add(Box::new(surface));

    for resize in [false, true] {
        if resize {
            cli.set_footer_height(5)?;
            let _ = cli.take_render_request();
        }
        cli.render_frame()?;
        let establish_footer = sink.take_bytes();
        assert_eq!(has_kitty_upload(&establish_footer, id.get()), !resize);
        assert!(find_bytes(&establish_footer, b"\x1b_Ga=p,").is_none());
        assert!(
            cli.take_render_request(),
            "a direct placement must request a follow-up once footer geometry is known (resize={resize})"
        );

        cli.render_frame()?;
        let place_image = sink.take_bytes();
        assert!(!has_kitty_upload(&place_image, id.get()));
        assert!(extract_kitty_controls(&place_image).iter().any(|ctrl| {
            ctrl.split(',').any(|p| p == "a=p") && ctrl.split(',').any(|p| p == "i=205")
        }));
        assert!(!cli.take_render_request(), "placement no longer waits");
    }
    Ok(())
}

#[test]
fn t2_kitty_images_resend_after_terminal_clear_write_and_invalidate() -> TestResult {
    for screen_mode in [ScreenMode::MainScreen, ScreenMode::AlternateScreen] {
        let sink = SharedWriter::default();
        let mut cli = CliRenderer::with_terminal_config_and_writer(
            CliRendererConfig {
                width: 40,
                height: 12,
                screen_mode,
                use_kitty_keyboard: None,
                use_mouse: false,
                testing: true,
                ..CliRendererConfig::default()
            },
            Box::new(sink.clone()),
        )?;
        cli.capabilities_mut().kitty_graphics = true;
        cli.capabilities_mut().kitty_unicode_placeholders = false;
        cli.capabilities_mut().tmux = false;
        let _ = sink.take_bytes();

        cli.root()
            .add(Box::new(surface_node(202, SurfacePlacement::KittyDirect)?));
        cli.render_frame()?;
        assert!(has_kitty_upload(&sink.take_bytes(), 202));

        // Negative control: raw write without ESC[2J] or ESC[3J] does not invalidate Kitty images.
        cli.write_terminal_output(b"\x1b[0mplain output")?;
        let _ = sink.take_bytes();
        cli.render_frame()?;
        assert!(
            !has_kitty_upload(&sink.take_bytes(), 202),
            "raw write without ESC[2J/3J] must not trigger Kitty re-upload ({screen_mode:?})"
        );

        let _ = cli.take_render_request();
        // An intervening byte must cancel a partial match.
        cli.write_terminal_output(b"\x1b[2")?;
        cli.write_terminal_output(b"K")?;
        cli.write_terminal_output(b"J")?;
        assert!(!cli.take_render_request());
        let _ = sink.take_bytes();
        cli.render_frame()?;
        assert!(!has_kitty_upload(&sink.take_bytes(), 202));

        // Both clears invalidate Kitty images, regardless of the write boundary.
        for clear in [b"\x1b[2J", b"\x1b[3J"] {
            for split in 0..clear.len() {
                cli.write_terminal_output(&clear[..split])?;
                cli.write_terminal_output(b"")?;
                assert!(
                    !cli.take_render_request(),
                    "an incomplete clear must not redraw"
                );
                cli.write_terminal_output(&clear[split..])?;
                assert_eq!(sink.take_bytes(), clear);
                assert!(
                    cli.take_render_request(),
                    "a complete clear must request a frame ({screen_mode:?}, {clear:?}, split {split})"
                );
                cli.render_frame()?;
                assert!(
                    has_kitty_upload(&sink.take_bytes(), 202),
                    "a complete clear must re-send the image ({screen_mode:?}, {clear:?}, split {split})"
                );
            }
        }
    }

    // Headless invalidation check.
    let mut headless = CliRenderer::new(40, 12);
    let mut caps = cellblit::terminal::Capabilities::default();
    caps.kitty_graphics = true;
    headless.set_headless_capabilities(caps);
    headless
        .root()
        .add(Box::new(surface_node(204, SurfacePlacement::KittyDirect)?));
    headless.render_frame_headless();
    assert!(has_kitty_upload(
        headless.take_headless_sideband().before_cells(),
        204
    ));
    headless.render_frame_headless();
    assert!(!has_kitty_upload(
        headless.take_headless_sideband().before_cells(),
        204
    ));
    headless.invalidate_kitty_images();
    headless.render_frame_headless();
    assert!(
        has_kitty_upload(headless.take_headless_sideband().before_cells(), 204),
        "invalidate_kitty_images must re-transmit on next headless frame"
    );

    Ok(())
}

#[test]
fn t3_kitty_images_deleted_on_departing_screen_during_mode_switch() -> TestResult {
    let sink = SharedWriter::default();
    let mut cli = CliRenderer::with_terminal_config_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            screen_mode: ScreenMode::MainScreen,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        Box::new(sink.clone()),
    )?;
    cli.capabilities_mut().kitty_graphics = true;
    cli.capabilities_mut().kitty_unicode_placeholders = false;
    cli.capabilities_mut().tmux = false;
    let _ = sink.take_bytes();

    let surface = surface_node(203, SurfacePlacement::KittyDirect)?;
    let handle = surface.handle();
    cli.root().add(Box::new(surface));

    // Frame 1 on MainScreen transmits Kitty image 203.
    cli.render_frame()?;
    let frame1 = sink.take_bytes();
    assert!(
        has_kitty_upload(&frame1, 203),
        "initial MainScreen frame must transmit Kitty image 203"
    );

    // Negative control: switching to the same screen mode emits no delete.
    cli.set_screen_mode(ScreenMode::MainScreen)?;
    let noop_bytes = sink.take_bytes();
    assert!(
        !has_kitty_delete(&noop_bytes, 203),
        "no-op set_screen_mode must not delete Kitty images"
    );

    // Switch MainScreen -> AlternateScreen: must delete image 203 BEFORE ESC[?1049h.
    cli.set_screen_mode(ScreenMode::AlternateScreen)?;
    let to_alt = sink.take_bytes();
    let alt_on_pos = find_bytes(&to_alt, b"\x1b[?1049h")
        .ok_or("set_screen_mode(AlternateScreen) must emit ESC[?1049h")?;
    let del_pos = find_bytes(&to_alt, b"\x1b_G").ok_or(
        "set_screen_mode(AlternateScreen) must delete Kitty images on departing MainScreen",
    )?;
    assert!(
        has_kitty_delete(&to_alt[..alt_on_pos], 203),
        "Kitty delete for image 203 must be emitted BEFORE ESC[?1049h] (del_pos={del_pos}, alt_on_pos={alt_on_pos})"
    );

    // Next frame on AlternateScreen must re-transmit image 203 without a duplicate delete.
    cli.render_frame()?;
    let on_alt = sink.take_bytes();
    assert!(
        has_kitty_upload(&on_alt, 203),
        "first frame on AlternateScreen must re-transmit Kitty image 203"
    );
    assert!(
        !has_kitty_delete(&on_alt, 203),
        "first frame on AlternateScreen must not emit stale delete for image 203"
    );

    // Remove the surface while on AlternateScreen, then switch back to MainScreen.
    assert!(cli.root().remove_handle(handle));
    cli.set_screen_mode(ScreenMode::MainScreen)?;
    let to_main = sink.take_bytes();
    let alt_off_pos = find_bytes(&to_main, b"\x1b[?1049l")
        .ok_or("set_screen_mode(MainScreen) must emit ESC[?1049l")?;
    assert!(
        has_kitty_delete(&to_main[..alt_off_pos], 203),
        "Kitty delete for image 203 must be emitted BEFORE ESC[?1049l] when leaving AlternateScreen"
    );

    // Next frame on MainScreen must neither re-transmit nor re-delete the removed image.
    cli.render_frame()?;
    let back_on_main = sink.take_bytes();
    assert!(
        !has_kitty_upload(&back_on_main, 203) && !has_kitty_delete(&back_on_main, 203),
        "MainScreen frame after removing image on AlternateScreen must not re-transmit or re-delete"
    );

    Ok(())
}

#[cfg(feature = "video")]
mod video_parity {
    use super::*;
    use std::time::Duration;

    use cellblit::retained::{VideoRenderable, VideoRenderableOptions};
    use cellblit::video::{VideoDecoder, VideoError, VideoFrame, VideoMetadata};

    #[derive(Debug)]
    struct EofAtEndDecoder {
        metadata: VideoMetadata,
        fail_mid_stream: bool,
    }

    impl VideoDecoder for EofAtEndDecoder {
        fn metadata(&self) -> &VideoMetadata {
            &self.metadata
        }

        fn decode_frame(&mut self, position: Duration) -> Result<VideoFrame, VideoError> {
            if self.fail_mid_stream
                && position > Duration::ZERO
                && position < self.metadata.duration
            {
                return Err(VideoError::DecodeFailed(
                    "simulated stream corruption".into(),
                ));
            }
            // Mirrors real `ffmpeg -ss <duration>` returning 0 bytes at EOF.
            if position >= self.metadata.duration {
                return Err(VideoError::FrameData(
                    "FFmpeg returned 0 bytes, expected 16".into(),
                ));
            }
            let r = if position >= Duration::from_millis(900) {
                250
            } else {
                20
            };
            let rgba = [r, 10, 10, 255].repeat(4);
            Ok(VideoFrame {
                width: 2,
                height: 2,
                rgba,
            })
        }
    }

    #[test]
    fn t4_video_seek_and_advance_to_end_show_last_frame() -> TestResult {
        let duration = Duration::from_secs(1);
        let metadata = VideoMetadata {
            width: 2,
            height: 2,
            frames_per_second: 25.0,
            duration,
            has_audio: false,
        };
        let mut video = VideoRenderable::from_decoder(
            Box::new(EofAtEndDecoder {
                metadata: metadata.clone(),
                fail_mid_stream: false,
            }),
            VideoRenderableOptions::default(),
        )?;

        // Seek paused right to duration -> must succeed and show last frame (r=250).
        video.seek(duration)?;
        let last_px = video
            .frame()
            .ok_or("frame must stay present on seek to duration")?
            .rgba();
        assert_eq!(last_px[0], 250, "seek(duration) must decode the last frame");

        // Seek past duration -> must also succeed and show last frame.
        video.seek(duration + Duration::from_secs(5))?;
        let past_px = video
            .frame()
            .ok_or("frame must stay present on seek past duration")?
            .rgba();
        assert_eq!(
            past_px[0], 250,
            "seek(past duration) must decode the last frame"
        );

        // Playing without looping into the end -> stops playing and keeps last frame.
        video.seek(Duration::ZERO)?;
        assert_eq!(
            video.frame().ok_or("frame at 0")?.rgba()[0],
            20,
            "seek(0) should show first frame"
        );
        video.play();
        video.advance(duration + Duration::from_millis(100))?;
        assert!(!video.playing(), "non-looping advance past end must pause");
        let end_px = video
            .frame()
            .ok_or("frame must stay present after non-looping advance to end")?
            .rgba();
        assert_eq!(
            end_px[0], 250,
            "non-looping advance to end must show last frame"
        );

        // Negative control: genuine non-EOF mid-stream decode failure must still error.
        let mut broken = VideoRenderable::from_decoder(
            Box::new(EofAtEndDecoder {
                metadata,
                fail_mid_stream: true,
            }),
            VideoRenderableOptions::default(),
        )?;
        assert!(
            broken.seek(Duration::from_millis(500)).is_err(),
            "non-EOF mid-stream decode errors must still propagate"
        );

        Ok(())
    }
}

//! The Kitty image transport status of a headless `CliRenderer` follows each
//! transfer in a frame's graphics output, as upstream's does.
//!
//! Each row puts an
//! `ImageRenderable` in a Kitty virtual placement on a headless renderer
//! with Kitty graphics, renders, and reads the status and the frame's
//! transfer commands. A PNG source is a decoded 1 x 1 PNG, which the crate
//! sends unchanged (`f=100`); a pixel source is `NativeImage::from_rgba`,
//! sent as raw pixels (`f=32`). A test cannot reach a child renderable by
//! its type, so where the proposal sets a new source, the row removes the
//! image and adds a new one with that source; each transfer sets the status
//! the same way.

#![cfg(feature = "image")]

use cellblit::image::NativeImage;
use cellblit::renderer::FrameSideband;
use cellblit::retained::{
    CliRenderer, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions,
    KittyFileTransportState, KittyImageEncoding, KittyImageTransport, KittyImageTransportFallback,
    Renderable, RenderableHandle, RenderableOptions, SurfacePlacement, create_headless_renderer,
};
use cellblit::terminal::Capabilities;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A 1 x 1 red PNG, 70 bytes.
const ONE_PIXEL_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn kitty_capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps
}

/// The decoded 1 x 1 PNG, which keeps its PNG bytes for an unchanged send.
fn png_source() -> Result<NativeImage, Box<dyn std::error::Error>> {
    Ok(NativeImage::decode(&ONE_PIXEL_PNG)?)
}

/// A 1 x 1 source of opaque `shade` pixels (4 bytes: incompressible under
/// RFC-1950 zlib, whose 6-byte header/trailer alone exceeds 4 bytes, so a
/// `Zlib` request exercises the `Compression` fallback to raw pixels).
fn pixel_source(shade: u8) -> Result<NativeImage, Box<dyn std::error::Error>> {
    Ok(NativeImage::from_rgba(
        vec![shade, shade, shade, 255],
        1,
        1,
    )?)
}

/// An `ImageRenderable` of `source` in a Kitty virtual placement, 2 by 1
/// cells at the top left.
fn image(source: NativeImage) -> ImageRenderable {
    let mut image = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left: 0,
            top: 0,
            width: Some(2),
            height: Some(1),
            ..Default::default()
        },
        source: Some(source.into()),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Kitty,
        ..Default::default()
    });
    image.set_kitty_placement(SurfacePlacement::KittyVirtual);
    image
}

/// A 20 x 5 headless renderer with Kitty graphics.
fn kitty_renderer() -> CliRenderer {
    let mut renderer = create_headless_renderer(20, 5);
    renderer.set_headless_capabilities(kitty_capabilities());
    renderer
}

/// Add `source` as an image at the root and return its handle.
fn add_image(renderer: &mut CliRenderer, source: NativeImage) -> RenderableHandle {
    renderer.root().add_with_handle(Box::new(image(source)))
}

/// Render one headless frame and return its graphics output.
fn frame(renderer: &mut CliRenderer) -> FrameSideband {
    let _ = renderer.render_frame_headless();
    renderer.take_headless_sideband()
}

/// The `f=` value of each Kitty transfer command (`a=t` or `a=T`) in the
/// frame, in order.
fn transfer_formats(sideband: &FrameSideband) -> Vec<u32> {
    let mut bytes = sideband.before_cells().to_vec();
    bytes.extend_from_slice(sideband.after_cells());
    let text = String::from_utf8_lossy(&bytes);
    text.split("\x1b_G")
        .skip(1)
        .filter_map(|command| {
            let control = command.split([';', '\x1b']).next().unwrap_or_default();
            let keys: Vec<&str> = control.split(',').collect();
            let transfer = keys.contains(&"a=t") || keys.contains(&"a=T");
            let format = keys
                .iter()
                .find_map(|key| key.strip_prefix("f=")?.parse().ok());
            transfer.then_some(format.unwrap_or(32))
        })
        .collect()
}

/// K1: before the first transfer, a `Zlib` request reports no fallback; the
/// raw pixel transfer then reports `Compression`.
#[test]
fn no_fallback_before_the_first_transfer() -> TestResult {
    let mut renderer = kitty_renderer();
    renderer.set_kitty_image_transport(KittyImageTransport::Zlib);
    let before = renderer.kitty_image_transport_status();
    add_image(&mut renderer, pixel_source(40)?);
    let formats = transfer_formats(&frame(&mut renderer));
    let after = renderer.kitty_image_transport_status();

    assert_eq!(before.effective, KittyImageEncoding::Raw);
    assert_eq!(before.fallback, KittyImageTransportFallback::None);
    assert_eq!(formats, vec![32], "one raw pixel transfer");
    assert_eq!(after.effective, KittyImageEncoding::Raw);
    assert_eq!(after.fallback, KittyImageTransportFallback::Compression);
    Ok(())
}

/// K2: a PNG sent unchanged reports `Png`; a later raw pixel transfer
/// reports `Raw`.
#[test]
fn a_png_sent_unchanged_reports_png() -> TestResult {
    let mut renderer = kitty_renderer();
    renderer.set_kitty_image_transport(KittyImageTransport::Raw);
    let png = add_image(&mut renderer, png_source()?);
    let png_formats = transfer_formats(&frame(&mut renderer));
    let png_status = renderer.kitty_image_transport_status();
    renderer.root().remove_handle(png);
    add_image(&mut renderer, pixel_source(80)?);
    let pixel_formats = transfer_formats(&frame(&mut renderer));
    let pixel_status = renderer.kitty_image_transport_status();

    assert_eq!(png_formats, vec![100], "one unchanged PNG transfer");
    assert_eq!(png_status.effective, KittyImageEncoding::Png);
    assert_eq!(png_status.fallback, KittyImageTransportFallback::None);
    assert_eq!(pixel_formats, vec![32], "one raw pixel transfer");
    assert_eq!(pixel_status.effective, KittyImageEncoding::Raw);
    Ok(())
}

/// K3: a PNG under a `Zlib` request reports `Png` and no fallback.
#[test]
fn a_png_under_zlib_has_no_fallback() -> TestResult {
    let mut renderer = kitty_renderer();
    renderer.set_kitty_image_transport(KittyImageTransport::Zlib);
    add_image(&mut renderer, png_source()?);
    let formats = transfer_formats(&frame(&mut renderer));
    let status = renderer.kitty_image_transport_status();

    assert_eq!(formats, vec![100], "one unchanged PNG transfer");
    assert_eq!(status.effective, KittyImageEncoding::Png);
    assert_eq!(status.fallback, KittyImageTransportFallback::None);
    assert_eq!(status.file_state, KittyFileTransportState::Disabled);
    Ok(())
}

/// K4: on a headless renderer a file request reports `Disabled`; a transfer
/// reports `Unavailable`, and a cancel reports `Cancelled`.
#[test]
fn a_file_request_without_a_terminal_is_disabled() -> TestResult {
    let mut renderer = kitty_renderer();
    renderer.set_kitty_image_transport(KittyImageTransport::File);
    let requested = renderer.kitty_image_transport_status();
    add_image(&mut renderer, png_source()?);
    let formats = transfer_formats(&frame(&mut renderer));
    let sent = renderer.kitty_image_transport_status();
    renderer.cancel_kitty_image_transport();
    let cancelled = renderer.kitty_image_transport_status();

    assert_eq!(requested.file_state, KittyFileTransportState::Disabled);
    assert_eq!(requested.fallback, KittyImageTransportFallback::None);
    assert_eq!(formats, vec![100], "one unchanged PNG transfer");
    assert_eq!(sent.effective, KittyImageEncoding::Png);
    assert_eq!(sent.file_state, KittyFileTransportState::Disabled);
    assert_eq!(sent.fallback, KittyImageTransportFallback::Unavailable);
    assert_eq!(cancelled.file_state, KittyFileTransportState::Cancelled);
    assert_eq!(cancelled.pending_files, 0);
    Ok(())
}

/// K5: a transport change keeps the fallback of the last transfer until the
/// next transfer.
#[test]
fn a_transport_change_keeps_the_fallback_until_the_next_transfer() -> TestResult {
    let mut renderer = kitty_renderer();
    renderer.set_kitty_image_transport(KittyImageTransport::Zlib);
    let first = add_image(&mut renderer, pixel_source(40)?);
    let first_formats = transfer_formats(&frame(&mut renderer));
    renderer.set_kitty_image_transport(KittyImageTransport::Raw);
    let changed = renderer.kitty_image_transport_status();
    renderer.root().remove_handle(first);
    add_image(&mut renderer, pixel_source(120)?);
    let next_formats = transfer_formats(&frame(&mut renderer));
    let next = renderer.kitty_image_transport_status();

    assert_eq!(first_formats, vec![32], "one raw pixel transfer under Zlib");
    assert_eq!(changed.requested, KittyImageTransport::Raw);
    assert_eq!(changed.effective, KittyImageEncoding::Raw);
    assert_eq!(changed.fallback, KittyImageTransportFallback::Compression);
    assert_eq!(next_formats, vec![32], "one raw pixel transfer under Raw");
    assert_eq!(next.fallback, KittyImageTransportFallback::None);
    Ok(())
}

//! End-to-end tests for opt-in Kitty `o=z` RFC-1950 zlib compression
//!.
//!
//! Covers the `terminal::graphics::Encoder` wrapper, `SurfaceRenderable`,
//! `ImageRenderable`, `SidebandPass`, `CliRenderer::set_kitty_image_transport`,
//! and `CliRenderer::kitty_image_transport_status`, with negative controls for
//! uncompressed defaults, incompressible payloads, and already-compressed PNGs.

#![cfg(feature = "kitty-zlib")]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use cellblit::renderer::FrameSideband;
use cellblit::retained::{
    KittyImageEncoding, KittyImageTransport, KittyImageTransportFallback, PixelSource, Renderable,
    RenderableOptions, SidebandPass, SurfaceOptions, SurfacePlacement, SurfaceRenderable,
    create_headless_renderer,
};
use cellblit::terminal::Capabilities;
use cellblit::terminal::graphics::{
    CellPlacement, Encoder, ImageId, KittyCompression, Protocol, Transport,
};

#[cfg(feature = "image")]
use cellblit::image::NativeImage;
#[cfg(feature = "image")]
use cellblit::retained::{ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A 1x1 red PNG (70 bytes), already deflate-compressed inside `IDAT`.
const ONE_PIXEL_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn kitty_virtual_caps() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps.kitty_unicode_placeholders = true;
    caps
}

/// Extract `(control_header, base64_payload)` pairs for every Kitty graphics
/// command (`ESC _ G ... ; ... ESC \`) in `bytes` (also works after tmux
/// unwrapping because `\x1b\x1b_G` still contains `\x1b_G`).
fn kitty_commands(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    text.split("\x1b_G")
        .skip(1)
        .filter_map(|chunk| {
            let body = chunk.split('\x1b').next()?;
            let (ctrl, payload) = body.split_once(';').unwrap_or((body, ""));
            Some((ctrl.to_string(), payload.to_string()))
        })
        .collect()
}

/// Concatenate and base64-decode all chunks belonging to the first Kitty
/// transfer (`a=t` or `a=T` plus any following continuation chunks).
fn decode_transfer_payload(bytes: &[u8]) -> Result<(String, Vec<u8>), Box<dyn std::error::Error>> {
    let cmds = kitty_commands(bytes);
    let mut header = None;
    let mut decoded = Vec::new();
    let mut collecting = false;
    for (ctrl, payload) in cmds {
        let keys: Vec<&str> = ctrl.split(',').collect();
        if collecting {
            assert!(
                !keys.contains(&"o=z"),
                "continuation chunk must not repeat o=z: {ctrl}"
            );
            decoded.extend(STANDARD.decode(payload.as_bytes())?);
            if keys.contains(&"m=0") {
                break;
            }
        } else if keys.contains(&"a=t") || keys.contains(&"a=T") {
            header = Some(ctrl.clone());
            collecting = true;
            decoded.extend(STANDARD.decode(payload.as_bytes())?);
            if keys.contains(&"m=0") {
                break;
            }
        }
    }
    Ok((header.ok_or("no Kitty transfer command found")?, decoded))
}

/// Compute RFC-1950 Adler-32 checksum of `data`.
fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

/// Assert `zlib_bytes` carries valid RFC-1950 framing (deflate CMF/FLG check
/// plus Adler-32 trailer matching `original`).
fn assert_rfc1950_matches(zlib_bytes: &[u8], original: &[u8]) {
    assert!(
        zlib_bytes.len() >= 6,
        "RFC-1950 zlib stream must be at least 6 bytes, got {}",
        zlib_bytes.len()
    );
    let cmf = zlib_bytes[0];
    let flg = zlib_bytes[1];
    assert_eq!(cmf & 0x0f, 8, "RFC-1950 compression method must be deflate");
    assert_eq!(
        (u16::from(cmf) * 256 + u16::from(flg)) % 31,
        0,
        "RFC-1950 header check bits failed"
    );
    let trailer = u32::from_be_bytes([
        zlib_bytes[zlib_bytes.len() - 4],
        zlib_bytes[zlib_bytes.len() - 3],
        zlib_bytes[zlib_bytes.len() - 2],
        zlib_bytes[zlib_bytes.len() - 1],
    ]);
    assert_eq!(
        trailer,
        adler32(original),
        "RFC-1950 Adler-32 trailer must match uncompressed source pixels"
    );
}

fn solid_rgba(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    pixel.repeat((width as usize) * (height as usize))
}

/// T1: `Encoder::with_kitty_compression(KittyCompression::Zlib)` emits `o=z`
/// with valid RFC-1950 zlib framing and smaller wire size when compressible,
/// and omits `o=z` on defaults and incompressible payloads.
#[test]
fn encoder_kitty_zlib_compresses_when_smaller_and_falls_back_otherwise() -> TestResult {
    let id = ImageId::new(42)?;
    let placement = CellPlacement::new(0, 0, 8, 4)?;
    let rgba = solid_rgba(64, 32, [0x22, 0x88, 0xcc, 0xff]);

    let default_enc = Encoder::new(Protocol::Kitty, Transport::Direct);
    assert_eq!(default_enc.kitty_compression(), KittyCompression::None);
    let raw_frame = default_enc.encode_kitty_virtual_rgba(id, 64, 32, &rgba, placement)?;

    let zlib_enc = default_enc.with_kitty_compression(KittyCompression::Zlib);
    assert_eq!(zlib_enc.kitty_compression(), KittyCompression::Zlib);
    let zlib_frame = zlib_enc.encode_kitty_virtual_rgba(id, 64, 32, &rgba, placement)?;

    // Negative control: default encoder omits o=z and emits exact raw RGBA.
    let (raw_hdr, raw_decoded) = decode_transfer_payload(raw_frame.before_cells())?;
    assert!(
        !raw_hdr.contains("o=z"),
        "default must not emit o=z: {raw_hdr}"
    );
    assert_eq!(raw_decoded, rgba);

    // Positive: zlib encoder emits o=z with valid RFC-1950 framing and smaller wire output.
    let (zlib_hdr, zlib_decoded) = decode_transfer_payload(zlib_frame.before_cells())?;
    assert!(
        zlib_hdr.contains(",o=z"),
        "zlib transfer must emit o=z: {zlib_hdr}"
    );
    assert!(
        zlib_frame.byte_len() < raw_frame.byte_len(),
        "compressed wire frame ({}) must be smaller than raw ({})",
        zlib_frame.byte_len(),
        raw_frame.byte_len()
    );
    assert_rfc1950_matches(&zlib_decoded, &rgba);

    // Negative control: 1x1 (4-byte) RGBA cannot shrink under RFC-1950 zlib.
    let tiny = vec![0x10, 0x20, 0x30, 0xff];
    let tiny_frame = zlib_enc.encode_kitty_virtual_rgba(id, 1, 1, &tiny, placement)?;
    let (tiny_hdr, tiny_decoded) = decode_transfer_payload(tiny_frame.before_cells())?;
    assert!(
        !tiny_hdr.contains("o=z"),
        "incompressible 1x1 payload must omit o=z: {tiny_hdr}"
    );
    assert_eq!(tiny_decoded, tiny);
    Ok(())
}

/// T2: `SurfaceRenderable` applies `KittyCompression::Zlib` via both
/// `SurfaceOptions::with_kitty_compression` / `set_kitty_compression` and
/// `SidebandPass::with_kitty_compression`, handles `TmuxPassthrough`, and
/// preserves uncompressed negative controls.
#[test]
fn surface_renderable_kitty_zlib_options_pass_and_tmux() -> TestResult {
    let caps = kitty_virtual_caps();
    let rgba = solid_rgba(64, 32, [0x12, 0x34, 0x56, 0xff]);
    let make_surface = |compression: KittyCompression, transport: Transport| {
        SurfaceRenderable::new(
            SurfaceOptions::new(PixelSource::Rgba {
                width: 64,
                height: 32,
                bytes: rgba.clone(),
            })
            .with_renderable(RenderableOptions {
                width: Some(8),
                height: Some(4),
                ..Default::default()
            })
            .with_placement(SurfacePlacement::KittyVirtual)
            .with_transport(transport)
            .with_kitty_compression(compression),
        )
    };

    // Negative control: default None omits o=z.
    let mut raw_surface = make_surface(KittyCompression::None, Transport::Direct);
    let mut raw_out = FrameSideband::default();
    raw_surface.emit_sideband(SidebandPass::new(1, &caps), &mut raw_out);
    let (raw_hdr, _) = decode_transfer_payload(raw_out.before_cells())?;
    assert!(!raw_hdr.contains("o=z"));

    // Positive: SurfaceOptions::with_kitty_compression(Zlib) emits o=z and shrinks output.
    let mut zlib_surface = make_surface(KittyCompression::Zlib, Transport::Direct);
    assert_eq!(zlib_surface.kitty_compression(), KittyCompression::Zlib);
    let mut zlib_out = FrameSideband::default();
    zlib_surface.emit_sideband(SidebandPass::new(1, &caps), &mut zlib_out);
    let (zlib_hdr, zlib_decoded) = decode_transfer_payload(zlib_out.before_cells())?;
    assert!(zlib_hdr.contains(",o=z"), "expected o=z: {zlib_hdr}");
    assert!(zlib_out.byte_len() < raw_out.byte_len());
    assert_rfc1950_matches(&zlib_decoded, &rgba);

    // Toggling set_kitty_compression back to None deletes and re-transmits uncompressed.
    zlib_surface.set_kitty_compression(KittyCompression::None);
    let mut toggled_out = FrameSideband::default();
    zlib_surface.emit_sideband(SidebandPass::new(2, &caps), &mut toggled_out);
    let toggled_text = String::from_utf8_lossy(toggled_out.before_cells());
    assert!(
        toggled_text.contains("a=d"),
        "compression toggle must delete prior image"
    );
    let (toggled_hdr, toggled_decoded) = decode_transfer_payload(toggled_out.before_cells())?;
    assert!(!toggled_hdr.contains("o=z"));
    assert_eq!(toggled_decoded, rgba);

    // SidebandPass::with_kitty_compression(Zlib) drives a default surface.
    let mut pass_surface = make_surface(KittyCompression::None, Transport::Direct);
    let mut pass_out = FrameSideband::default();
    pass_surface.emit_sideband(
        SidebandPass::new(1, &caps).with_kitty_compression(KittyCompression::Zlib),
        &mut pass_out,
    );
    let (pass_hdr, pass_decoded) = decode_transfer_payload(pass_out.before_cells())?;
    assert!(pass_hdr.contains(",o=z"));
    assert_rfc1950_matches(&pass_decoded, &rgba);

    // TmuxPassthrough wraps o=z with doubled escapes and stays smaller than raw tmux.
    let mut tmux_raw = make_surface(KittyCompression::None, Transport::TmuxPassthrough);
    let mut tmux_raw_out = FrameSideband::default();
    tmux_raw.emit_sideband(SidebandPass::new(1, &caps), &mut tmux_raw_out);

    let mut tmux_zlib = make_surface(KittyCompression::Zlib, Transport::TmuxPassthrough);
    let mut tmux_zlib_out = FrameSideband::default();
    tmux_zlib.emit_sideband(SidebandPass::new(1, &caps), &mut tmux_zlib_out);
    let tmux_text = String::from_utf8_lossy(tmux_zlib_out.before_cells());
    assert!(tmux_text.starts_with("\x1bPtmux;"));
    assert!(tmux_text.contains(",o=z"));
    assert!(tmux_zlib_out.byte_len() < tmux_raw_out.byte_len());

    // Negative control: already-compressed PNG omits o=z.
    let mut png_surface = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
            .with_renderable(RenderableOptions {
                width: Some(2),
                height: Some(1),
                ..Default::default()
            })
            .with_placement(SurfacePlacement::KittyVirtual)
            .with_kitty_compression(KittyCompression::Zlib),
    );
    let mut png_out = FrameSideband::default();
    png_surface.emit_sideband(SidebandPass::new(1, &caps), &mut png_out);
    let (png_hdr, png_decoded) = decode_transfer_payload(png_out.before_cells())?;
    assert!(
        !png_hdr.contains("o=z"),
        "small PNG must omit o=z: {png_hdr}"
    );
    assert_eq!(png_decoded, ONE_PIXEL_PNG);
    Ok(())
}

/// T3: `CliRenderer::set_kitty_image_transport(KittyImageTransport::Zlib)` drives
/// `ImageRenderable` with `o=z`, shrinks wire output, and updates
/// `kitty_image_transport_status()` accurately across compressible,
/// incompressible, PNG, and Raw negative controls.
#[cfg(feature = "image")]
#[test]
fn cli_renderer_and_image_renderable_kitty_zlib_status_and_negative_controls() -> TestResult {
    let make_img = |source: NativeImage| {
        let mut img = ImageRenderable::new(ImageRenderableOptions {
            renderable: RenderableOptions {
                left: 0,
                top: 0,
                width: Some(8),
                height: Some(4),
                ..Default::default()
            },
            source: Some(source.into()),
            fit: ImageFit::Fill,
            protocol: ImageProtocol::Kitty,
            ..Default::default()
        });
        img.set_kitty_placement(SurfacePlacement::KittyVirtual);
        img
    };

    let solid = NativeImage::from_rgba(solid_rgba(64, 32, [0x44, 0xaa, 0xee, 0xff]), 64, 32)?;

    // Negative control 1: KittyImageTransport::Raw omits o=z and reports Raw / None.
    let mut raw_renderer = create_headless_renderer(20, 8);
    raw_renderer.set_headless_capabilities(kitty_virtual_caps());
    raw_renderer.set_kitty_image_transport(KittyImageTransport::Raw);
    raw_renderer.root().add(Box::new(make_img(solid.clone())));
    let _ = raw_renderer.render_frame_headless();
    let raw_sb = raw_renderer.take_headless_sideband();
    let (raw_hdr, _) = decode_transfer_payload(raw_sb.before_cells())?;
    assert!(!raw_hdr.contains("o=z"));
    let raw_status = raw_renderer.kitty_image_transport_status();
    assert_eq!(raw_status.requested, KittyImageTransport::Raw);
    assert_eq!(raw_status.effective, KittyImageEncoding::Raw);
    assert_eq!(raw_status.fallback, KittyImageTransportFallback::None);

    // Positive: KittyImageTransport::Zlib emits o=z, shrinks wire bytes, reports Zlib / None.
    let mut zlib_renderer = create_headless_renderer(20, 8);
    zlib_renderer.set_headless_capabilities(kitty_virtual_caps());
    zlib_renderer.set_kitty_image_transport(KittyImageTransport::Zlib);
    let h1 = zlib_renderer
        .root()
        .add_with_handle(Box::new(make_img(solid.clone())));
    let _ = zlib_renderer.render_frame_headless();
    let zlib_sb = zlib_renderer.take_headless_sideband();
    let (zlib_hdr, zlib_decoded) = decode_transfer_payload(zlib_sb.before_cells())?;
    assert!(zlib_hdr.contains(",o=z"), "expected o=z: {zlib_hdr}");
    assert!(zlib_sb.byte_len() < raw_sb.byte_len());
    assert_rfc1950_matches(&zlib_decoded, solid.rgba());
    let zlib_status = zlib_renderer.kitty_image_transport_status();
    assert_eq!(zlib_status.requested, KittyImageTransport::Zlib);
    assert_eq!(zlib_status.effective, KittyImageEncoding::Zlib);
    assert_eq!(zlib_status.fallback, KittyImageTransportFallback::None);

    // Negative control 2: incompressible 1x1 RGBA under Zlib omits o=z and reports Raw / Compression.
    zlib_renderer.root().remove_handle(h1);
    let tiny = NativeImage::from_rgba(vec![1, 2, 3, 255], 1, 1)?;
    let h2 = zlib_renderer
        .root()
        .add_with_handle(Box::new(make_img(tiny)));
    let _ = zlib_renderer.render_frame_headless();
    let tiny_sb = zlib_renderer.take_headless_sideband();
    let (tiny_hdr, _) = decode_transfer_payload(tiny_sb.before_cells())?;
    assert!(!tiny_hdr.contains("o=z"));
    let tiny_status = zlib_renderer.kitty_image_transport_status();
    assert_eq!(tiny_status.requested, KittyImageTransport::Zlib);
    assert_eq!(tiny_status.effective, KittyImageEncoding::Raw);
    assert_eq!(
        tiny_status.fallback,
        KittyImageTransportFallback::Compression
    );

    // Negative control 3: passthrough PNG under Zlib omits o=z and reports Png / None.
    zlib_renderer.root().remove_handle(h2);
    let png = NativeImage::decode(&ONE_PIXEL_PNG)?;
    zlib_renderer.root().add(Box::new(make_img(png)));
    let _ = zlib_renderer.render_frame_headless();
    let png_sb = zlib_renderer.take_headless_sideband();
    let (png_hdr, _) = decode_transfer_payload(png_sb.before_cells())?;
    assert!(!png_hdr.contains("o=z"));
    let png_status = zlib_renderer.kitty_image_transport_status();
    assert_eq!(png_status.effective, KittyImageEncoding::Png);
    assert_eq!(png_status.fallback, KittyImageTransportFallback::None);

    // Direct ImageRenderable::set_kitty_compression(Zlib) works on standalone SidebandPass::new.
    let mut standalone = make_img(solid.clone());
    standalone.set_kitty_compression(KittyCompression::Zlib);
    assert_eq!(standalone.kitty_compression(), KittyCompression::Zlib);
    let mut standalone_out = FrameSideband::default();
    standalone.emit_sideband(
        SidebandPass::new(1, &kitty_virtual_caps()),
        &mut standalone_out,
    );
    let (standalone_hdr, standalone_decoded) =
        decode_transfer_payload(standalone_out.before_cells())?;
    assert!(standalone_hdr.contains(",o=z"));
    assert_rfc1950_matches(&standalone_decoded, solid.rgba());
    Ok(())
}

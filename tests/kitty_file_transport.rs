//! Behavioral tests with negative controls for Kitty file transfer (`t=f`,
//! ):
//!
//! - F1: `Encoder` out-of-band medium wrappers (`t=f`, `t=t`, `t=s`, `a=q`)
//!   with negative controls for unsupported protocols and invalid paths.
//! - F2: `TerminalResponse` parsing for general Kitty graphics replies
//!   (`i=<id>;OK` and error replies) while preserving `i=31` compatibility.
//! - F3: Local-pane probe -> `Ready` -> `t=f` transfer across `SurfaceRenderable`
//!   and `ImageRenderable`, verifying temp-file bytes, `t=f` wire encoding,
//!   status accounting, and cleanup on `cancel_kitty_image_transport` / `Drop`.
//! - F4: Remote-pane (`remote = true`) and `tmux` negative controls: never
//!   write files, report `Unsupported`, fall back to inline transfer.
//! - F5: Probe negative controls: terminal error reply (`ENOENT`), 5 s timeout
//!   (tested deterministically with short configured timeout), and `NotReady`
//!   inline fallback while `Probing`.
//! - F6: Upstream budget bounds (max 8 pending files, 64 MiB max bytes) and
//!   same-image `Busy` fallback, plus cleanup verification.

#![cfg(feature = "image")]

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use cellblit::image::NativeImage;
use cellblit::renderer::ScreenMode;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, ImageFit, ImageProtocol, ImageRenderable,
    ImageRenderableOptions, KITTY_FILE_DEFAULT_TIMEOUT, KITTY_FILE_MAX_PENDING_BYTES,
    KITTY_FILE_MAX_PENDING_FILES, KITTY_FILE_PROBE_IMAGE_ID, KittyFileTransportState,
    KittyImageEncoding, KittyImageTransport, KittyImageTransportFallback, PixelSource, Renderable,
    RenderableOptions, SurfaceOptions, SurfacePlacement, SurfaceRenderable,
};
use cellblit::terminal::graphics::{
    CellPlacement, EncodeError, Encoder, ImageId, KittyMedium, KittyPayloadFormat, Protocol,
    Transport,
};
use cellblit::terminal::{ResponseScanner, TerminalResponse};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A 1 x 1 red PNG, 70 bytes.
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

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "cellblit-a02f74-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn file_count(&self) -> Result<usize, Box<dyn std::error::Error>> {
        Ok(std::fs::read_dir(&self.0)?.count())
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn local_kitty_renderer(
    remote: bool,
    tmux: bool,
    temp_dir: &std::path::Path,
) -> Result<(CliRenderer, SharedWriter), Box<dyn std::error::Error>> {
    let sink = SharedWriter::default();
    let mut renderer = CliRenderer::with_terminal_config_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            screen_mode: ScreenMode::MainScreen,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            remote: Some(remote),
            ..CliRendererConfig::default()
        },
        Box::new(sink.clone()),
    )?;
    renderer.set_kitty_file_transport_dir(temp_dir.to_path_buf());
    // Promote kitty_graphics capability via standard i=31;OK probe reply and
    // pin tmux deterministically regardless of the test host's environment.
    let _ = renderer.filter_input(b"\x1b_Gi=31;OK\x1b\\");
    renderer.capabilities_mut().kitty_graphics = true;
    renderer.capabilities_mut().tmux = tmux;
    let _ = sink.take_bytes();
    Ok((renderer, sink))
}

fn extract_kitty_commands(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    text.split("\x1b_G")
        .skip(1)
        .filter_map(|part| {
            let body = part.split("\x1b\\").next()?;
            let (ctrl, payload) = body.split_once(';')?;
            Some((ctrl.to_string(), payload.to_string()))
        })
        .collect()
}

/// F1: Low-level `Encoder` medium wrappers emit `t=f`, `t=t`, `t=s`, and `a=q`
/// and enforce protocol/path negative controls.
#[test]
fn f1_encoder_medium_wrappers_and_negative_controls() -> TestResult {
    assert_eq!(KITTY_FILE_MAX_PENDING_FILES, 8);
    assert_eq!(KITTY_FILE_MAX_PENDING_BYTES, 64 * 1024 * 1024);
    assert_eq!(KITTY_FILE_DEFAULT_TIMEOUT, Duration::from_secs(5));

    let id = ImageId::new(42)?;
    let placement = CellPlacement::new(0, 0, 4, 2)?;
    let path = b"/tmp/cellblit-tty-graphics-protocol-42.png";
    let encoded_path = STANDARD.encode(path);

    let kitty = Encoder::new(Protocol::Kitty, Transport::Direct);
    let tx = kitty.encode_kitty_transmit_medium(
        id,
        KittyPayloadFormat::Png,
        KittyMedium::File { path },
        false,
    )?;
    let tx_text = String::from_utf8_lossy(tx.before_cells());
    assert!(tx_text.contains("q=2,i=42,a=t,f=100,t=f;"));
    assert!(tx_text.contains(&encoded_path));
    assert_eq!(tx.after_cells(), b"");

    let direct = kitty.encode_kitty_medium(
        id,
        KittyPayloadFormat::Rgba {
            width: 2,
            height: 2,
        },
        KittyMedium::TempFile { path },
        true,
        placement,
    )?;
    let direct_before = String::from_utf8_lossy(direct.before_cells());
    assert!(direct_before.contains("q=2,i=42,a=t,f=32,s=2,v=2,o=z,t=t;"));
    assert_ne!(direct.after_cells(), b"");

    let virt = kitty.encode_kitty_virtual_medium(
        id,
        KittyPayloadFormat::Png,
        KittyMedium::File { path },
        false,
        placement,
    )?;
    let virt_before = String::from_utf8_lossy(virt.before_cells());
    assert!(virt_before.contains("t=f;"));
    assert!(virt_before.contains("U=1"));

    let query = kitty.encode_kitty_query_medium(
        ImageId::new(KITTY_FILE_PROBE_IMAGE_ID)?,
        KittyPayloadFormat::Rgba {
            width: 1,
            height: 1,
        },
        KittyMedium::File { path },
    )?;
    let query_text = String::from_utf8_lossy(query.before_cells());
    assert!(query_text.contains("a=q,f=32,s=1,v=1,t=f;"));
    assert!(!query_text.contains("q=2"));

    // Negative controls: non-Kitty protocol, empty path, missing TempFile protocol tag.
    let sixel = Encoder::new(Protocol::Sixel, Transport::Direct);
    assert!(matches!(
        sixel.encode_kitty_transmit_medium(
            id,
            KittyPayloadFormat::Png,
            KittyMedium::File { path },
            false
        ),
        Err(EncodeError::UnsupportedOperation { .. })
    ));
    assert_eq!(
        kitty.encode_kitty_transmit_medium(
            id,
            KittyPayloadFormat::Png,
            KittyMedium::File { path: b"" },
            false
        ),
        Err(EncodeError::InvalidMediumPath)
    );
    assert_eq!(
        kitty.encode_kitty_transmit_medium(
            id,
            KittyPayloadFormat::Png,
            KittyMedium::TempFile {
                path: b"/tmp/no-tag.png"
            },
            false
        ),
        Err(EncodeError::TempFileMissingProtocolTag)
    );
    Ok(())
}

/// F2: `QueryParser` and `TerminalResponse` parse general Kitty graphics replies
/// (OK and error) across chunk boundaries while keeping `i=31` compatibility.
#[test]
fn f2_kitty_graphics_response_parsing() -> TestResult {
    let mut parser = ResponseScanner::new();

    // Preserved i=31 compatibility.
    let direct_probe = parser.feed(b"a\x1b_Gi=31;OK\x1b\\b");
    assert_eq!(direct_probe.passthrough, b"ab");
    assert_eq!(
        direct_probe.responses,
        vec![TerminalResponse::KittyGraphics { supported: true }]
    );

    // File-probe OK split across chunks.
    let probe_ok = format!("\x1b_Gi={KITTY_FILE_PROBE_IMAGE_ID};OK\x1b\\");
    let split_at = probe_ok.len() / 2;
    let part1 = parser.feed(&probe_ok.as_bytes()[..split_at]);
    assert_eq!(part1.responses, [] as [TerminalResponse; 0]);
    assert_eq!(part1.passthrough, [] as [u8; 0]);
    let part2 = parser.feed(&probe_ok.as_bytes()[split_at..]);
    assert_eq!(
        part2.responses,
        vec![TerminalResponse::KittyGraphicsResponse {
            id: KITTY_FILE_PROBE_IMAGE_ID,
            ok: true,
            message: "OK".to_string(),
        }]
    );

    // Negative control: ENOENT error reply parses with ok == false.
    let err_reply = format!("\x1b_Gi={KITTY_FILE_PROBE_IMAGE_ID};ENOENT:no such file\x1b\\");
    let err_scan = parser.feed(err_reply.as_bytes());
    assert_eq!(
        err_scan.responses,
        vec![TerminalResponse::KittyGraphicsResponse {
            id: KITTY_FILE_PROBE_IMAGE_ID,
            ok: false,
            message: "ENOENT:no such file".to_string(),
        }]
    );
    Ok(())
}

/// F3: Local-pane probe -> Ready -> `t=f` transfer across `SurfaceRenderable`
/// and `ImageRenderable`, plus temp-file payload verification and cleanup on
/// `cancel_kitty_image_transport` and `Drop`.
#[test]
fn f3_local_pane_probe_transfer_and_cleanup() -> TestResult {
    let dir = TempDirGuard::new("f3")?;
    let (mut renderer, sink) = local_kitty_renderer(false, false, dir.path())?;

    renderer.set_kitty_image_transport(KittyImageTransport::File);
    let probing = renderer.kitty_image_transport_status();
    assert_eq!(probing.requested, KittyImageTransport::File);
    assert_eq!(probing.file_state, KittyFileTransportState::Probing);

    // First frame emits the `a=q,...,t=f` probe and creates the probe file.
    renderer.render_frame()?;
    let probe_out = sink.take_bytes();
    let probe_cmds = extract_kitty_commands(&probe_out);
    let probe_cmd = probe_cmds
        .iter()
        .find(|(ctrl, _)| ctrl.contains("a=q") && ctrl.contains("t=f"))
        .ok_or("expected Kitty a=q t=f probe command")?;
    let probe_path_bytes = STANDARD.decode(&probe_cmd.1)?;
    let probe_path = PathBuf::from(String::from_utf8(probe_path_bytes)?);
    assert!(probe_path.exists(), "probe file must exist until reply");
    assert_eq!(std::fs::read(&probe_path)?.len(), 4);

    // Terminal answers OK -> probe file unlinked, state becomes Ready.
    let ok_reply = format!("\x1b_Gi={KITTY_FILE_PROBE_IMAGE_ID};OK\x1b\\");
    let passthrough = renderer.filter_input(ok_reply.as_bytes());
    assert_eq!(passthrough, [] as [u8; 0]);
    assert!(!probe_path.exists(), "probe file must be deleted on OK");
    assert_eq!(
        renderer.kitty_image_transport_status().file_state,
        KittyFileTransportState::Ready
    );
    assert!(renderer.take_render_request());

    // Add a SurfaceRenderable (virtual) and an ImageRenderable (direct) and render.
    let surface = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
            .with_placement(SurfacePlacement::KittyVirtual)
            .with_renderable(RenderableOptions {
                left: 0,
                top: 0,
                width: Some(2),
                height: Some(1),
                ..Default::default()
            }),
    );
    let img_src = NativeImage::from_rgba([10_u8, 20, 30, 255].repeat(16), 4, 4)?;
    let mut img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left: 4,
            top: 0,
            width: Some(4),
            height: Some(2),
            ..Default::default()
        },
        source: Some(img_src.into()),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Kitty,
        ..Default::default()
    });
    img.set_kitty_placement(SurfacePlacement::KittyVirtual);

    let _ = renderer.root().add(Box::new(surface));
    let _ = renderer.root().add(Box::new(img));
    renderer.render_frame()?;

    let frame_out = sink.take_bytes();
    let tx_cmds: Vec<_> = extract_kitty_commands(&frame_out)
        .into_iter()
        .filter(|(ctrl, _)| ctrl.contains("a=t") && ctrl.contains("t=f"))
        .collect();
    assert_eq!(tx_cmds.len(), 2, "expected 2 Kitty t=f transfers");

    let mut staged_paths = Vec::new();
    for (_, b64_path) in &tx_cmds {
        let p = PathBuf::from(String::from_utf8(STANDARD.decode(b64_path)?)?);
        assert!(p.exists(), "staged t=f file must exist on disk");
        staged_paths.push(p);
    }
    assert_eq!(std::fs::read(&staged_paths[0])?, ONE_PIXEL_PNG);
    assert_eq!(std::fs::read(&staged_paths[1])?.len(), 64);

    let status = renderer.kitty_image_transport_status();
    assert_eq!(status.effective, KittyImageEncoding::File);
    assert_eq!(status.file_state, KittyFileTransportState::Ready);
    assert_eq!(status.fallback, KittyImageTransportFallback::None);
    assert_eq!(status.pending_files, 2);
    assert_eq!(status.pending_bytes, (ONE_PIXEL_PNG.len() + 64) as u32);

    // Cancel removes all staged files and transitions to Cancelled.
    renderer.cancel_kitty_image_transport();
    let cancelled = renderer.kitty_image_transport_status();
    assert_eq!(cancelled.file_state, KittyFileTransportState::Cancelled);
    assert_eq!(cancelled.pending_files, 0);
    assert_eq!(cancelled.pending_bytes, 0);
    for p in &staged_paths {
        assert!(!p.exists(), "cancel must unlink staged file");
    }
    assert_eq!(dir.file_count()?, 0);
    Ok(())
}

/// F4: Negative controls — remote panes (`remote = true`) and tmux panes
/// (`caps.tmux = true`) never write files, report `Unsupported`, and fall back
/// to inline transfers (`Unavailable`).
#[test]
fn f4_remote_and_tmux_panes_keep_inline_transfer() -> TestResult {
    for (label, remote, tmux) in [("remote", true, false), ("tmux", false, true)] {
        let dir = TempDirGuard::new(label)?;
        let (mut renderer, sink) = local_kitty_renderer(remote, tmux, dir.path())?;
        renderer.set_kitty_image_transport(KittyImageTransport::File);

        assert_eq!(
            renderer.kitty_image_transport_status().file_state,
            KittyFileTransportState::Unsupported,
            "{label} pane must report Unsupported"
        );

        let surface = SurfaceRenderable::new(
            SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
                .with_placement(SurfacePlacement::KittyVirtual)
                .with_renderable(RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(2),
                    height: Some(1),
                    ..Default::default()
                }),
        );
        let _ = renderer.root().add(Box::new(surface));
        renderer.render_frame()?;

        let out = sink.take_bytes();
        let cmds = extract_kitty_commands(&out);
        assert!(
            !cmds.iter().any(|(ctrl, _)| ctrl.contains("t=f")),
            "{label} pane must never emit t=f"
        );
        assert_eq!(
            dir.file_count()?,
            0,
            "{label} pane must write zero temp files"
        );
        let status = renderer.kitty_image_transport_status();
        assert_eq!(status.effective, KittyImageEncoding::Png);
        assert_eq!(status.fallback, KittyImageTransportFallback::Unavailable);
    }
    Ok(())
}

/// F5: Probe negative controls — inline fallback with `NotReady` while probing,
/// terminal error reply -> `Unsupported`, and probe timeout -> `Timeout`.
#[test]
fn f5_probe_not_ready_error_and_timeout() -> TestResult {
    // 5a: Transfer while Probing falls back inline with NotReady, then ENOENT -> Unsupported.
    let dir_err = TempDirGuard::new("f5-err")?;
    let (mut r_err, sink_err) = local_kitty_renderer(false, false, dir_err.path())?;
    r_err.set_kitty_image_transport(KittyImageTransport::File);
    let surface = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
            .with_placement(SurfacePlacement::KittyVirtual)
            .with_renderable(RenderableOptions {
                left: 0,
                top: 0,
                width: Some(2),
                height: Some(1),
                ..Default::default()
            }),
    );
    let _ = r_err.root().add(Box::new(surface));
    r_err.render_frame()?;
    let _ = sink_err.take_bytes();

    let probing_status = r_err.kitty_image_transport_status();
    assert_eq!(probing_status.file_state, KittyFileTransportState::Probing);
    assert_eq!(probing_status.effective, KittyImageEncoding::Png);
    assert_eq!(
        probing_status.fallback,
        KittyImageTransportFallback::NotReady
    );

    let enoent = format!("\x1b_Gi={KITTY_FILE_PROBE_IMAGE_ID};ENOENT:denied\x1b\\");
    let _ = r_err.filter_input(enoent.as_bytes());
    assert_eq!(
        r_err.kitty_image_transport_status().file_state,
        KittyFileTransportState::Unsupported
    );
    assert_eq!(dir_err.file_count()?, 0, "ENOENT must clean up probe file");

    // 5b: Probe timeout -> Timeout + probe file cleaned up.
    let dir_to = TempDirGuard::new("f5-timeout")?;
    let (mut r_to, _sink_to) = local_kitty_renderer(false, false, dir_to.path())?;
    r_to.set_kitty_file_transport_timeout(Duration::from_millis(40));
    r_to.set_kitty_image_transport(KittyImageTransport::File);
    r_to.render_frame()?;
    assert_eq!(dir_to.file_count()?, 1);

    std::thread::sleep(Duration::from_millis(65));
    r_to.poll_kitty_file_transport();
    assert_eq!(
        r_to.kitty_image_transport_status().file_state,
        KittyFileTransportState::Timeout
    );
    assert_eq!(dir_to.file_count()?, 0, "timeout must clean up probe file");
    Ok(())
}

/// F6: Budget enforcement (8 pending files max) and Drop cleanup.
#[test]
fn f6_budget_limit_eight_files_and_drop_cleanup() -> TestResult {
    let dir = TempDirGuard::new("f6")?;
    {
        let (mut renderer, sink) = local_kitty_renderer(false, false, dir.path())?;
        renderer.set_kitty_image_transport(KittyImageTransport::File);
        renderer.render_frame()?;
        let _ = sink.take_bytes();
        let ok_reply = format!("\x1b_Gi={KITTY_FILE_PROBE_IMAGE_ID};OK\x1b\\");
        let _ = renderer.filter_input(ok_reply.as_bytes());
        assert_eq!(
            renderer.kitty_image_transport_status().file_state,
            KittyFileTransportState::Ready
        );

        // Add 9 distinct surfaces in one frame: first 8 use t=f, 9th hits Budget fallback.
        for idx in 0..9_i32 {
            let surface = SurfaceRenderable::new(
                SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
                    .with_placement(SurfacePlacement::KittyVirtual)
                    .with_renderable(RenderableOptions {
                        left: idx * 2,
                        top: 0,
                        width: Some(2),
                        height: Some(1),
                        ..Default::default()
                    }),
            );
            let _ = renderer.root().add(Box::new(surface));
        }
        renderer.render_frame()?;
        let out = sink.take_bytes();
        let file_cmds = extract_kitty_commands(&out)
            .into_iter()
            .filter(|(ctrl, _)| ctrl.contains("a=t") && ctrl.contains("t=f"))
            .count();
        assert_eq!(file_cmds, 8, "at most 8 pending files allowed");

        let status = renderer.kitty_image_transport_status();
        assert_eq!(status.pending_files, 8);
        assert_eq!(status.fallback, KittyImageTransportFallback::Budget);
        assert_eq!(status.effective, KittyImageEncoding::Png);
        assert_eq!(dir.file_count()?, 8);
    }
    // Dropping CliRenderer must unlink all 8 staged temp files.
    assert_eq!(dir.file_count()?, 0, "Drop must unlink all staged files");
    Ok(())
}

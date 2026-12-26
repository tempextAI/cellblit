//! Behaviour tests for the optional local-file video decoder.
//!
//! Each refusal test is its own negative control. The decoder test creates a
//! known H.264 MP4 with the system `FFmpeg` when available. The retained test
//! supplies a fake decoder, so it checks drawing without an installed tool.

#![cfg(feature = "video")]

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use cellblit::OptimizedBuffer;
use cellblit::retained::{
    ImageFit, ImageProtocol, Renderable, RenderableOptions, VideoCrop, VideoRenderable,
    VideoRenderableOptions, create_headless_renderer,
};
use cellblit::video::{
    FfmpegDecoder, VideoBackendConfig, VideoDecoder, VideoError, VideoFrame, VideoMetadata,
};
use tempfile::tempdir;

type TestResult = Result<(), Box<dyn Error>>;

fn unavailable_config() -> VideoBackendConfig {
    VideoBackendConfig::new(
        PathBuf::from("/definitely-not-installed/cellblit-ffmpeg"),
        PathBuf::from("/definitely-not-installed/cellblit-ffprobe"),
    )
}

/// URLs must fail before a process can start. This prevents callers from
/// widening the local-file contract through an `FFmpeg` protocol URL.
#[test]
fn decoder_rejects_urls() {
    for source in ["https://example.invalid/clip.mp4", "https:clip.mp4"] {
        let result = FfmpegDecoder::open(unavailable_config(), source);
        assert!(
            matches!(result, Err(VideoError::UnsupportedInput(_))),
            "{source:?} must be rejected as an unsupported input, got {result:?}"
        );
    }
}

/// Standard input and `FFmpeg` pipe protocols must not name a media source.
#[test]
fn decoder_rejects_standard_input_and_pipes() {
    for source in ["-", "pipe:0"] {
        let result = FfmpegDecoder::open(unavailable_config(), source);
        assert!(
            matches!(result, Err(VideoError::UnsupportedInput(_))),
            "{source:?} must be rejected as an unsupported input, got {result:?}"
        );
    }
}

/// Negative control: a missing local file is distinct from a decoder that is
/// unavailable. A caller can report the correct remedy for either case.
#[test]
fn decoder_reports_a_missing_file() {
    let result = FfmpegDecoder::open(unavailable_config(), "/tmp/no-such-video.mp4");
    assert!(
        matches!(result, Err(VideoError::InputNotFound(_))),
        "missing files need the typed input-not-found error, got {result:?}"
    );
}

/// Negative control: a valid local file with a missing configured executable
/// must not turn into a generic probe or input error.
#[test]
fn decoder_reports_a_missing_executable() -> TestResult {
    let directory = tempdir()?;
    let source = directory.path().join("empty.mp4");
    std::fs::write(&source, [])?;
    let result = FfmpegDecoder::open(unavailable_config(), &source);
    assert!(
        matches!(result, Err(VideoError::DecoderUnavailable(_))),
        "missing executables need the typed decoder-unavailable error, got {result:?}"
    );
    Ok(())
}

/// The decoder receives a known, local MOV/MP4-profile asset and returns one
/// bounded RGBA frame. If this host has no system `FFmpeg`, the test reports the
/// skipped integration proof instead of making the optional external tool a
/// build prerequisite.
#[test]
fn decoder_reads_a_generated_h264_mp4_frame() -> TestResult {
    let Some(ffmpeg) = system_ffmpeg() else {
        eprintln!("GATE-SKIP:video_feature:system ffmpeg is unavailable");
        return Ok(());
    };
    let Some(ffprobe) = system_ffprobe() else {
        eprintln!("GATE-SKIP:video_feature:system ffprobe is unavailable");
        return Ok(());
    };
    let directory = tempdir()?;
    let source = directory.path().join("tiny-h264.mp4");
    let status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=4x2:d=0.1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&source)
        .status()?;
    assert!(status.success(), "fixture ffmpeg command failed: {status}");

    let config = VideoBackendConfig::new(ffmpeg, ffprobe);
    let mut decoder = FfmpegDecoder::open(config, &source)?;
    let metadata = decoder.metadata().clone();
    let frame = decoder.decode_frame(Duration::ZERO)?;

    assert_eq!(metadata.width, 4);
    assert_eq!(metadata.height, 2);
    assert_eq!(frame.width, metadata.width);
    assert_eq!(frame.height, metadata.height);
    assert_eq!(frame.rgba.len(), 4 * 2 * 4);
    assert_eq!(frame.rgba[3], 255, "decoded frames are opaque RGBA");
    Ok(())
}

/// A test decoder keeps retained rendering independent of the external tool.
/// The atomic count is the negative control: a blank renderable would draw no
/// pixels while still allowing the test to compile.
#[derive(Clone, Debug)]
struct FakeDecoder {
    metadata: VideoMetadata,
    calls: Arc<AtomicUsize>,
    positions: Arc<Mutex<Vec<Duration>>>,
}

impl VideoDecoder for FakeDecoder {
    fn metadata(&self) -> &VideoMetadata {
        &self.metadata
    }

    fn decode_frame(&mut self, position: Duration) -> Result<VideoFrame, VideoError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.positions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(position);
        Ok(VideoFrame {
            width: 2,
            height: 2,
            rgba: [255, 255, 255, 255].repeat(4),
        })
    }
}

/// A retained player draws the decoded RGBA frame through the image rendering
/// path. The fake decoder makes this a rendering test rather than a process
/// test.
#[test]
fn retained_video_draws_a_fake_decoder_frame() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let decoder = FakeDecoder {
        metadata: VideoMetadata {
            width: 2,
            height: 2,
            frames_per_second: 24.0,
            duration: Duration::from_secs(1),
            has_audio: false,
        },
        calls: Arc::clone(&calls),
        positions: Arc::new(Mutex::new(Vec::new())),
    };
    let video = VideoRenderable::from_decoder(
        Box::new(decoder),
        VideoRenderableOptions {
            renderable: RenderableOptions {
                width: Some(1),
                height: Some(1),
                ..RenderableOptions::default()
            },
            fit: ImageFit::Fill,
            crop: Some(VideoCrop {
                left: 1,
                top: 0,
                width: 1,
                height: 2,
            }),
            protocol: ImageProtocol::Blocks,
            ..VideoRenderableOptions::default()
        },
    )?;
    assert_eq!(
        video.frame().map(cellblit::NativeImage::width),
        Some(1)
    );
    assert_eq!(
        video.frame().map(cellblit::NativeImage::height),
        Some(2)
    );
    let mut direct = OptimizedBuffer::new(2, 1);
    video.render(&mut direct, 0.0);
    assert_eq!(
        direct.get(0, 0).and_then(|cell| cell.content.as_char()),
        Some('█'),
        "the image path painted the decoded RGBA frame"
    );

    let mut renderer = create_headless_renderer(2, 1);
    renderer.root().add(Box::new(video));
    let frame = renderer.render_frame_headless();
    assert_eq!(
        frame.get(0, 0).and_then(|cell| cell.content.as_char()),
        Some('█'),
        "a retained renderer painted the video frame"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the initial frame was decoded"
    );
    Ok(())
}

/// A player advances only while playing, clamps at the end, and wraps when
/// looping. The recorded seek positions are the negative control: a player
/// that only changed its timestamp would make these assertions fail.
#[test]
fn retained_video_advances_ends_and_loops() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let positions = Arc::new(Mutex::new(Vec::new()));
    let decoder = FakeDecoder {
        metadata: VideoMetadata {
            width: 2,
            height: 2,
            frames_per_second: 24.0,
            duration: Duration::from_secs(1),
            has_audio: false,
        },
        calls: Arc::clone(&calls),
        positions: Arc::clone(&positions),
    };
    let mut video = VideoRenderable::from_decoder(
        Box::new(decoder),
        VideoRenderableOptions {
            protocol: ImageProtocol::Blocks,
            ..VideoRenderableOptions::default()
        },
    )?;

    video.advance(Duration::from_millis(500))?;
    assert_eq!(video.current_time(), Duration::ZERO);
    video.play();
    video.advance(Duration::from_secs(2))?;
    assert_eq!(video.current_time(), Duration::from_secs(1));
    assert!(!video.playing());

    video.set_looping(true);
    video.play();
    video.advance(Duration::from_millis(1_250))?;
    assert_eq!(video.current_time(), Duration::from_millis(250));
    assert!(video.playing());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        positions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_slice(),
        [
            Duration::ZERO,
            Duration::from_secs(1),
            Duration::from_millis(250)
        ]
    );
    Ok(())
}

/// Overflowing `u32::MAX x u32::MAX` frame dimensions must return a typed
/// `VideoError::FrameData` instead of panicking or wrapping `u64` byte counts.
#[test]
fn retained_video_rejects_overflowing_frame_dimensions() {
    #[derive(Debug)]
    struct HugeFrameDecoder {
        metadata: VideoMetadata,
    }
    impl VideoDecoder for HugeFrameDecoder {
        fn metadata(&self) -> &VideoMetadata {
            &self.metadata
        }
        fn decode_frame(&mut self, _position: Duration) -> Result<VideoFrame, VideoError> {
            Ok(VideoFrame {
                width: u32::MAX,
                height: u32::MAX,
                rgba: Vec::new(),
            })
        }
    }
    let decoder = HugeFrameDecoder {
        metadata: VideoMetadata {
            width: u32::MAX,
            height: u32::MAX,
            frames_per_second: 24.0,
            duration: Duration::from_secs(1),
            has_audio: false,
        },
    };
    let res = VideoRenderable::from_decoder(
        Box::new(decoder),
        VideoRenderableOptions {
            crop: Some(VideoCrop {
                left: 0,
                top: 0,
                width: u32::MAX,
                height: u32::MAX,
            }),
            protocol: ImageProtocol::Blocks,
            ..VideoRenderableOptions::default()
        },
    );
    assert!(matches!(res, Err(VideoError::FrameData(_))), "got {res:?}");
}

fn system_ffmpeg() -> Option<PathBuf> {
    let homebrew = PathBuf::from("/opt/homebrew/bin/ffmpeg");
    if homebrew.is_file() {
        return Some(homebrew);
    }
    std::env::var_os("FFMPEG")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| which_on_path("ffmpeg"))
}

fn system_ffprobe() -> Option<PathBuf> {
    let homebrew = PathBuf::from("/opt/homebrew/bin/ffprobe");
    if homebrew.is_file() {
        return Some(homebrew);
    }
    std::env::var_os("FFPROBE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| which_on_path("ffprobe"))
}

fn which_on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .find_map(|entry| {
            let candidate = Path::new(entry).join(name);
            candidate.is_file().then_some(candidate)
        })
}

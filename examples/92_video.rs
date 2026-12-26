//! Example 92: local MOV/MP4 H.264 playback through configured `FFmpeg` tools.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use cellblit::VideoBackendConfig;
use cellblit::retained::{
    CliRenderer, ImageFit, ImageProtocol, Renderable, RenderableOptions, TextRenderable,
    VideoRenderable, VideoRenderableOptions, create_headless_renderer,
};
use cellblit::terminal::{enable_raw_mode, terminal_size};

const HELP: &str = "92_video - local H.264 MOV/MP4 player

USAGE:
    92_video <VIDEO_PATH> --ffmpeg <PATH> --ffprobe <PATH>
    92_video --headless [VIDEO_PATH] --ffmpeg <PATH> --ffprobe <PATH>

The demo starts no decoder until an application supplies both executable paths.
Only local regular MOV/MP4 files with H.264 video and optional AAC audio work.
";

#[derive(Debug, Default)]
struct Config {
    headless: bool,
    source: Option<PathBuf>,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
}

fn main() -> io::Result<()> {
    let config = parse_args(std::env::args().skip(1))?;
    if config.headless {
        run_headless(&config)
    } else {
        run_interactive(&config)
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let Some((source, backend)) = source_and_backend(config) else {
        println!("playback unavailable: supply VIDEO_PATH, --ffmpeg, and --ffprobe");
        return Ok(());
    };
    let video = VideoRenderable::open(
        backend,
        source,
        VideoRenderableOptions {
            renderable: RenderableOptions {
                left: 0,
                top: 0,
                width: Some(8),
                height: Some(4),
                ..RenderableOptions::default()
            },
            fit: ImageFit::Fit,
            protocol: ImageProtocol::Blocks,
            ..VideoRenderableOptions::default()
        },
    )
    .map_err(io::Error::other)?;
    let metadata = video.metadata().clone();
    let mut renderer = create_headless_renderer(10, 5);
    renderer.root().add(Box::new(video));
    let frame = renderer.render_frame_headless();
    println!(
        "video={}x{} fps={:.3} duration_ms={} audio={} first_cell={:?}",
        metadata.width,
        metadata.height,
        metadata.frames_per_second,
        metadata.duration.as_millis(),
        metadata.has_audio,
        frame.cell_text(0, 0, None),
    );
    Ok(())
}

fn run_interactive(config: &Config) -> io::Result<()> {
    let (source, backend) = source_and_backend(config).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "playback unavailable: supply VIDEO_PATH, --ffmpeg, and --ffprobe",
        )
    })?;
    let (width, height) = terminal_size().unwrap_or((80, 24));
    let video = VideoRenderable::open(
        backend,
        source,
        VideoRenderableOptions {
            renderable: RenderableOptions {
                left: 1,
                top: 1,
                width: Some(u32::from(width.saturating_sub(2).max(1))),
                height: Some(u32::from(height.saturating_sub(4).max(1))),
                ..RenderableOptions::default()
            },
            fit: ImageFit::Fit,
            ..VideoRenderableOptions::default()
        },
    )
    .map_err(io::Error::other)?;
    let metadata = video.metadata().clone();
    let status = TextRenderable::new(
        "video-status",
        format!(
            "{}x{} {:.1} fps | press Space for one frame, q to exit",
            metadata.width, metadata.height, metadata.frames_per_second
        ),
        RenderableOptions {
            left: 1,
            top: i32::from(height.saturating_sub(2)),
            ..RenderableOptions::default()
        },
    );
    let _raw = enable_raw_mode()?;
    let mut renderer = CliRenderer::with_terminal(u32::from(width), u32::from(height))?;
    renderer.root().add(Box::new(video));
    renderer.root().add(Box::new(status));
    renderer.render_frame()?;

    let mut input = [0_u8; 1];
    loop {
        if io::stdin().read(&mut input)? == 0 {
            continue;
        }
        if matches!(input[0], b'q' | 3) {
            break;
        }
        if input[0] == b' ' {
            // The player model decodes only when the application advances it.
            // This short demo redraws the opening frame to keep terminal setup simple.
            renderer.render_frame()?;
        }
    }
    Ok(())
}

fn source_and_backend(config: &Config) -> Option<(&Path, VideoBackendConfig)> {
    Some((
        config.source.as_deref()?,
        VideoBackendConfig::new(config.ffmpeg.as_ref()?, config.ffprobe.as_ref()?),
    ))
}

fn parse_args(args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--ffmpeg" => config.ffmpeg = Some(required_path(&mut args, "--ffmpeg")?),
            "--ffprobe" => config.ffprobe = Some(required_path(&mut args, "--ffprobe")?),
            value if value.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option: {value}"),
                ));
            }
            value if config.source.is_none() => config.source = Some(PathBuf::from(value)),
            value => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unexpected argument: {value}"),
                ));
            }
        }
    }
    Ok(config)
}

fn required_path<I>(args: &mut I, option: &str) -> io::Result<PathBuf>
where
    I: Iterator<Item = String>,
{
    args.next().map(PathBuf::from).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("missing {option} value"),
        )
    })
}

#[allow(dead_code)]
fn playback_tick(video: &mut VideoRenderable) -> io::Result<()> {
    video.play();
    video
        .advance(Duration::from_millis(40))
        .map_err(io::Error::other)
}

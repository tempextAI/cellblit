//! Example 93: a local-video puzzle with one decoder per tile.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use cellblit::VideoBackendConfig;
use cellblit::retained::{
    CliRenderer, ImageFit, ImageProtocol, Renderable, RenderableOptions, TextRenderable, VideoCrop,
    VideoRenderable, VideoRenderableOptions, create_headless_renderer,
};
use cellblit::terminal::{enable_raw_mode, terminal_size};

const HELP: &str = "93_video_puzzle - local H.264 MOV/MP4 tile puzzle

USAGE:
    93_video_puzzle <VIDEO_PATH> --ffmpeg <PATH> --ffprobe <PATH>
    93_video_puzzle --headless [VIDEO_PATH] --ffmpeg <PATH> --ffprobe <PATH>

The board opens one decoder per visible tile. It accepts only local regular
MOV/MP4 files with H.264 video and optional AAC audio.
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
    let mut renderer = create_headless_renderer(30, 12);
    let players = add_tiles(&mut renderer, source, &backend, 3)?;
    let frame = renderer.render_frame_headless();
    println!(
        "puzzle players={players} board_cell={:?}",
        frame.cell_text(0, 0, None)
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
    let _raw = enable_raw_mode()?;
    let mut renderer = CliRenderer::with_terminal(u32::from(width), u32::from(height))?;
    let players = add_tiles(&mut renderer, source, &backend, 3)?;
    renderer.root().add(Box::new(TextRenderable::new(
        "video-puzzle-status",
        format!("{players} independent players | press q to exit"),
        RenderableOptions {
            left: 1,
            top: i32::from(height.saturating_sub(2)),
            ..RenderableOptions::default()
        },
    )));
    renderer.render_frame()?;
    let mut input = [0_u8; 1];
    while io::stdin().read(&mut input)? > 0 {
        if matches!(input[0], b'q' | 3) {
            break;
        }
    }
    Ok(())
}

fn add_tiles(
    renderer: &mut CliRenderer,
    source: &Path,
    backend: &VideoBackendConfig,
    board_size: u32,
) -> io::Result<usize> {
    let tile_width = 8;
    let tile_height = 3;
    let mut players = 0;
    for row in 0..board_size {
        for column in 0..board_size {
            let mut video = VideoRenderable::open(
                backend.clone(),
                source,
                VideoRenderableOptions {
                    renderable: RenderableOptions {
                        left: i32::try_from(column * tile_width).unwrap_or(i32::MAX),
                        top: i32::try_from(row * tile_height).unwrap_or(i32::MAX),
                        width: Some(tile_width),
                        height: Some(tile_height),
                        ..RenderableOptions::default()
                    },
                    fit: ImageFit::Fill,
                    protocol: ImageProtocol::Blocks,
                    // With the `audio` feature, only the first tile opens an
                    // audio stream. The other eight stay device-free.
                    audio: row == 0 && column == 0,
                    ..VideoRenderableOptions::default()
                },
            )
            .map_err(io::Error::other)?;
            let crop = tile_crop(video.metadata(), row, column, board_size)?;
            video.set_crop(Some(crop)).map_err(io::Error::other)?;
            renderer.root().add(Box::new(video));
            players += 1;
        }
    }
    Ok(players)
}

fn tile_crop(
    metadata: &cellblit::VideoMetadata,
    row: u32,
    column: u32,
    board_size: u32,
) -> io::Result<VideoCrop> {
    if metadata.width < board_size || metadata.height < board_size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "video dimensions {}x{} are too small for a {board_size} by {board_size} board",
                metadata.width, metadata.height
            ),
        ));
    }
    let scale = u64::from(board_size);
    let left = (u64::from(metadata.width) * u64::from(column) / scale) as u32;
    let right = (u64::from(metadata.width) * u64::from(column + 1) / scale) as u32;
    let top = (u64::from(metadata.height) * u64::from(row) / scale) as u32;
    let bottom = (u64::from(metadata.height) * u64::from(row + 1) / scale) as u32;
    Ok(VideoCrop {
        left,
        top,
        width: right - left,
        height: bottom - top,
    })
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

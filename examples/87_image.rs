//! Example 87: retained image decoding and terminal protocol selection.

use std::borrow::Cow;
use std::io::{self, Read};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine as _;
use cellblit::input::{Event, InputPump};
use cellblit::retained::{
    CliRenderer, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions,
    ImageRenderableSource, Renderable, RenderableOptions, TextRenderable, create_headless_renderer,
    resolve_image_protocol,
};
use cellblit::terminal::{enable_raw_mode, terminal_size};
use cellblit::{ImageFormat, ImageSource, NativeImage, Rgba};

const HELP_TEXT: &str = "87_image - retained ImageRenderable demo

USAGE:
    87_image [IMAGE_PATH] [--protocol kitty|sixel|blocks]
    87_image --headless

OPTIONS:
    -h, --help                        Print this help message and exit
    --headless                        Decode every supported format and render blocks
    --protocol <PROTOCOL>             Force kitty, sixel, or blocks

INTERACTIVE:
    Shows the supplied image, or an in-code PNG, and exits on any key.
";

/// A 16x16 gradient, made for this demo by converting a generated PNG with
/// macOS `sips` at quality 80.
const JPEG_16X16_BASE64: &str = "/9j/4AAQSkZJRgABAQAASABIAAD/4QBMRXhpZgAATU0AKgAAAAgAAYdpAAQAAAABAAAAGgAAAAAAA6ABAAMAAAABAAEAAKACAAQAAAABAAAAEKADAAQAAAABAAAAEAAAAAD/7QA4UGhvdG9zaG9wIDMuMAA4QklNBAQAAAAAAAA4QklNBCUAAAAAABDUHYzZjwCyBOmACZjs+EJ+/8AAEQgAEAAQAwEiAAIRAQMRAf/EAB8AAAEFAQEBAQEBAAAAAAAAAAABAgMEBQYHCAkKC//EALUQAAIBAwMCBAMFBQQEAAABfQECAwAEEQUSITFBBhNRYQcicRQygZGhCCNCscEVUtHwJDNicoIJChYXGBkaJSYnKCkqNDU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6g4SFhoeIiYqSk5SVlpeYmZqio6Slpqeoqaqys7S1tre4ubrCw8TFxsfIycrS09TV1tfY2drh4uPk5ebn6Onq8fLz9PX29/j5+v/EAB8BAAMBAQEBAQEBAQEAAAAAAAABAgMEBQYHCAkKC//EALURAAIBAgQEAwQHBQQEAAECdwABAgMRBAUhMQYSQVEHYXETIjKBCBRCkaGxwQkjM1LwFWJy0QoWJDThJfEXGBkaJicoKSo1Njc4OTpDREVGR0hJSlNUVVZXWFlaY2RlZmdoaWpzdHV2d3h5eoKDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uLj5OXm5+jp6vLz9PX29/j5+v/bAEMAAgICAgICAwICAwQDAwMEBQQEBAQFBwUFBQUFBwgHBwcHBwcICAgICAgICAoKCgoKCgsLCwsLDQ0NDQ0NDQ0NDf/bAEMBAgICAwMDBgMDBg0JBwkNDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDQ0NDf/dAAQAAf/aAAwDAQACEQMRAD8A+APCnwq+5+59O1fTPhP4U/c/c+navpPwn8KvufufTtX014U+FP3P3Pp2r0OMfGD4vfF9G3x6/hfvO3U//9k=";

#[derive(Debug)]
struct Config {
    headless: bool,
    protocol: ImageProtocol,
    path: Option<PathBuf>,
}

fn main() -> io::Result<()> {
    let config = parse_args(std::env::args().skip(1))?;
    if config.headless {
        run_headless()
    } else {
        run_interactive(config)
    }
}

fn run_headless() -> io::Result<()> {
    let sources = image_sources()?;
    for (name, expected, source) in sources {
        let image = NativeImage::load(source).map_err(io::Error::other)?;
        if image.info().format != expected {
            return Err(io::Error::other(format!(
                "{name} decoded as {:?}, expected {expected:?}",
                image.info().format
            )));
        }
        let mut renderer = create_headless_renderer(12, 5);
        let renderable = ImageRenderable::new(ImageRenderableOptions {
            source: Some(ImageRenderableSource::Image(image.clone())),
            fit: ImageFit::Fill,
            protocol: ImageProtocol::Blocks,
            renderable: RenderableOptions {
                width: Some(4),
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..ImageRenderableOptions::default()
        });
        renderer.root().add(Box::new(renderable));
        let buffer = renderer.render_frame_headless();
        let mut readback = String::new();
        for y in 0..2 {
            for x in 0..4 {
                readback.push_str(&buffer.cell_text(x, y, None).unwrap_or_default());
            }
        }
        println!(
            "{name}: format={:?} size={}x{} rgba={} readback={readback:?}",
            image.info().format,
            image.width(),
            image.height(),
            image.rgba().len()
        );
    }

    Ok(())
}

fn run_interactive(config: Config) -> io::Result<()> {
    let source = match config.path {
        Some(path) => ImageRenderableSource::Source(ImageSource::Path(path)),
        None => ImageRenderableSource::Source(ImageSource::Bytes(build_png()?)),
    };
    let (width, height) = terminal_size().unwrap_or((80, 24));
    let _raw = enable_raw_mode()?;
    let mut renderer = CliRenderer::with_terminal(u32::from(width), u32::from(height))?;
    let mut input = [0_u8; 256];
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let count = io::stdin().read(&mut input)?;
        if count > 0 {
            let _ = renderer.filter_input(&input[..count]);
        }
        let settled = renderer
            .terminal_profile()
            .is_some_and(|profile| profile.cell_pixel_size().is_some());
        if settled {
            break;
        }
    }
    let capabilities = renderer.capabilities().clone();
    let cell_pixel_size = renderer.cell_pixel_size();
    let effective = resolve_image_protocol(
        config.protocol,
        Some(&capabilities),
        cell_pixel_size.is_some(),
    );
    let image = ImageRenderable::new(ImageRenderableOptions {
        source: Some(source),
        protocol: config.protocol,
        renderable: RenderableOptions {
            left: 2,
            top: 2,
            width: Some(u32::from(width.saturating_sub(4).max(1))),
            height: Some(u32::from(height.saturating_sub(5).max(1))),
            ..RenderableOptions::default()
        },
        ..ImageRenderableOptions::default()
    });
    let status = TextRenderable::new(
        "image-status",
        format!(
            "protocol: {effective:?} | sixel={} | cell_pixels={cell_pixel_size:?} | press any key to exit",
            capabilities.sixel
        ),
        RenderableOptions {
            left: 2,
            top: i32::from(height.saturating_sub(2)),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    );
    renderer.root().add(Box::new(image));
    renderer.root().add(Box::new(status));
    renderer.render_frame()?;

    let mut pump = InputPump::new_private();
    loop {
        let events = pump.poll(Duration::from_millis(50), &mut renderer)?;
        if events.iter().any(|e| matches!(e.event, Event::Key(_))) {
            return Ok(());
        }
    }
}

fn image_sources() -> io::Result<Vec<(&'static str, ImageFormat, ImageSource)>> {
    let png = build_png()?;
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(JPEG_16X16_BASE64)
        .map_err(io::Error::other)?;
    let webp = build_webp()?;
    let gif = build_gif()?;
    let raw = checker_rgba(8, 4);
    Ok(vec![
        ("png", ImageFormat::Png, ImageSource::Bytes(png)),
        ("jpeg", ImageFormat::Jpeg, ImageSource::Bytes(jpeg)),
        ("webp", ImageFormat::WebP, ImageSource::Bytes(webp)),
        ("gif", ImageFormat::Gif, ImageSource::Bytes(gif)),
        (
            "raw-rgba",
            ImageFormat::RawRgba,
            ImageSource::Rgba {
                width: 8,
                height: 4,
                bytes: raw,
            },
        ),
    ])
}

fn checker_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let color = if (x / 2 + y / 2) % 2 == 0 {
                [240, 80, 80, 255]
            } else {
                [50, 170, 240, 255]
            };
            pixels.extend_from_slice(&color);
        }
    }
    pixels
}

fn build_png() -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, 8, 4);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(io::Error::other)?;
    writer
        .write_image_data(&checker_rgba(8, 4))
        .map_err(io::Error::other)?;
    drop(writer);
    Ok(output)
}

fn build_webp() -> io::Result<Vec<u8>> {
    let mut output = Vec::new();
    image_webp::WebPEncoder::new(&mut output)
        .encode(&checker_rgba(8, 4), 8, 4, image_webp::ColorType::Rgba8)
        .map_err(io::Error::other)?;
    Ok(output)
}

fn build_gif() -> io::Result<Vec<u8>> {
    let palette = [240, 80, 80, 50, 170, 240];
    let indices: Vec<u8> = (0..32).map(|index| (index % 2) as u8).collect();
    let frame = gif::Frame {
        width: 8,
        height: 4,
        buffer: Cow::Owned(indices),
        ..gif::Frame::default()
    };
    let mut output = Vec::new();
    {
        let mut encoder =
            gif::Encoder::new(&mut output, 8, 4, &palette).map_err(io::Error::other)?;
        encoder.write_frame(&frame).map_err(io::Error::other)?;
    }
    Ok(output)
}

fn parse_args(args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut headless = false;
    let mut protocol = ImageProtocol::Auto;
    let mut path = None;
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => headless = true,
            "--protocol" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --protocol value")
                })?;
                protocol = match value.as_str() {
                    "kitty" => ImageProtocol::Kitty,
                    "sixel" => ImageProtocol::Sixel,
                    "blocks" => ImageProtocol::Blocks,
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "protocol must be kitty, sixel, or blocks",
                        ));
                    }
                };
            }
            value if value.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown argument: {value}"),
                ));
            }
            value => {
                if path.replace(PathBuf::from(value)).is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "only one image path is accepted",
                    ));
                }
            }
        }
    }
    Ok(Config {
        headless,
        protocol,
        path,
    })
}

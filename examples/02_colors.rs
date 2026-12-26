//! Example 02: Colors and Color Blending
//!
//! Demonstrates:
//! - `Rgba` creation methods (RGB, hex, HSV, constants)
//! - Alpha transparency (`with_alpha`, `multiply_alpha`)
//! - Porter-Duff blending with `set_blended`
//! - Gradients via `lerp`
//! - The 256-color palette, drawn from `Rgba::from_256_color`
//! - Terminal palette querying: what the terminal reports about its own
//!   colour support and its foreground/background colours

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::terminal::{TerminalResponse, enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "02_colors - imported color demo

USAGE:
    02_colors [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: None,
        }
    }
}

#[derive(Clone, Debug)]
struct ColorRenderMetrics {
    creation_swatches: Vec<String>,
    alpha_swatches: Vec<String>,
    gradient_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

fn center_x(width: u32, text: &str) -> u32 {
    let len = u32::try_from(text.len()).unwrap_or(u32::MAX);
    width.saturating_sub(len) / 2
}

fn draw_swatch(buffer: &mut OptimizedBuffer, x: u32, y: u32, color: Rgba) {
    let swatch_width = 4u32;
    for dx in 0..swatch_width {
        buffer.set(x + dx, y, Cell::new('#', Style::fg(color)));
    }
}

fn draw_color_creation(buffer: &mut OptimizedBuffer, mut y: u32, height: u32) -> u32 {
    if y < height {
        buffer.draw_text(2, y, "Color creation:", Style::fg(Rgba::WHITE).with_bold());
    }
    y = y.saturating_add(1);

    let color_hex = Rgba::from_rgb_hex(0xFF6600);
    let color_u8 = Rgba::from_rgb_u8(102, 51, 153);
    let color_hsv = Rgba::from_hsv(120.0, 1.0, 1.0);
    let color_rgb = Rgba::rgb(0.2, 0.6, 1.0);
    let color_new = Rgba::new(0.9, 0.2, 0.2, 0.8);
    let color_const = Rgba::BLUE;

    let entries = [
        ("from_hex #ff6600", color_hex),
        ("from_rgb_u8(102, 51, 153)", color_u8),
        ("from_hsv(120, 1, 1)", color_hsv),
        ("Rgba::rgb(0.2, 0.6, 1.0)", color_rgb),
        ("Rgba::new(0.9, 0.2, 0.2, 0.8)", color_new),
        ("Rgba::BLUE", color_const),
    ];

    for (label, color) in entries {
        if y >= height {
            break;
        }
        draw_swatch(buffer, 2, y, color);
        buffer.draw_text(7, y, label, Style::fg(Rgba::WHITE));
        y = y.saturating_add(1);
    }

    y
}

fn draw_alpha_blending(buffer: &mut OptimizedBuffer, mut y: u32, width: u32, height: u32) -> u32 {
    y = y.saturating_add(1);
    if y < height {
        buffer.draw_text(
            2,
            y,
            "Alpha blending (red over blue):",
            Style::fg(Rgba::WHITE).with_bold(),
        );
    }
    y = y.saturating_add(1);

    let alphas = [1.0f32, 0.75, 0.5, 0.25, 0.0];
    let swatch_gap = 2u32;
    let swatch_width = 4u32;
    let mut blend_x = 2u32;
    for alpha in alphas {
        if y >= height || blend_x >= width {
            break;
        }

        let overlay = Rgba::RED.with_alpha(alpha).multiply_alpha(0.9);
        for dx in 0..swatch_width {
            let cell_x = blend_x + dx;
            if cell_x >= width {
                break;
            }
            buffer.set(cell_x, y, Cell::new('#', Style::fg(Rgba::BLUE)));
            buffer.set_blended(cell_x, y, Cell::new('#', Style::fg(overlay)));
        }

        let label = format!("{:.0}%", alpha * 100.0);
        let label_x = blend_x + swatch_width + 1;
        if label_x < width {
            buffer.draw_text(label_x, y, &label, Style::fg(Rgba::WHITE));
        }

        blend_x = blend_x.saturating_add(swatch_width + swatch_gap + 4);
    }

    y
}

fn draw_gradient(buffer: &mut OptimizedBuffer, mut y: u32, width: u32, height: u32) -> u32 {
    y = y.saturating_add(2);
    if y < height {
        buffer.draw_text(
            2,
            y,
            "Gradient (lerp red -> blue):",
            Style::fg(Rgba::WHITE).with_bold(),
        );
    }
    y = y.saturating_add(1);

    if y < height {
        let max_len = width.saturating_sub(4).min(60);
        let gradient_len = usize::try_from(max_len).unwrap_or(0);
        let denom_u32 = u32::try_from(gradient_len.saturating_sub(1).max(1)).unwrap_or(1);
        let denom_u16 = u16::try_from(denom_u32).unwrap_or(u16::MAX);
        let denom = f32::from(denom_u16);

        for i in 0..gradient_len {
            let t = f32::from(u8::try_from(i).unwrap_or(0)) / denom;
            let color = Rgba::RED.lerp(Rgba::BLUE, t);
            let x = 2u32.saturating_add(u32::try_from(i).unwrap_or(u32::MAX));
            if x >= width {
                break;
            }
            buffer.set(x, y, Cell::new('#', Style::fg(color)));
        }
    }

    y
}

/// Draw the 256-colour palette as a 16x16 grid of background swatches.
///
/// The palette is computed from the index, not sampled from the terminal, so
/// the grid is the reference the terminal's own answer can be compared against.
fn draw_palette(buffer: &mut OptimizedBuffer, x0: u32, y0: u32, width: u32, height: u32) -> u32 {
    let label = "256-color palette";
    if y0 < height {
        buffer.draw_text(x0, y0, label, Style::fg(Rgba::from_rgb_hex(0x7BDFF2)));
    }
    for index in 0u32..256 {
        let row = y0 + 1 + index / 16;
        let col = x0 + (index % 16) * 2;
        if row >= height || col + 1 >= width {
            continue;
        }
        let color = Rgba::from_256_color(u8::try_from(index).unwrap_or(u8::MAX));
        let cell = Cell::new(' ', Style::builder().bg(color).build());
        buffer.set(col, row, cell);
        buffer.set(col + 1, row, cell);
    }
    y0 + 17
}

/// Decode one terminal reply and describe what it said about the palette.
///
/// The replies are the terminal's answers to the startup queries; parsing them
/// here is the same path [`Renderer::filter_input`] feeds at runtime.
fn describe_response(bytes: &[u8]) -> String {
    match TerminalResponse::parse(bytes) {
        Some(TerminalResponse::Color {
            index,
            red,
            green,
            blue,
        }) => {
            // Reports are 16 bits per channel; the top byte is the 8-bit value.
            let channel = |value: u16| u8::try_from(value >> 8).unwrap_or(u8::MAX);
            let rgba = Rgba::from_rgb_u8(channel(red), channel(green), channel(blue));
            let role = if index == 10 {
                "foreground"
            } else {
                "background"
            };
            format!(
                "OSC {index} {role} = {rgba} (nearest palette index {})",
                rgba.to_256_color()
            )
        }
        Some(TerminalResponse::DeviceAttributes { primary, params }) => {
            format!("device attributes primary={primary} params={params:?}")
        }
        Some(TerminalResponse::XtVersion { name, version }) => {
            format!("XTVERSION {name} {version}")
        }
        Some(other) => format!("{other:?}"),
        None => String::from("(unparsed)"),
    }
}

fn parse_args(args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();
    let mut args = args.peekable();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --max-frames",
                    )
                })?;
                config.max_frames = Some(value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --max-frames value")
                })?);
            }
            "--headless-size" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --headless-size",
                    )
                })?;
                config.headless_size = parse_size(&value)?;
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown argument: {other}"),
                ));
            }
        }
    }

    Ok(config)
}

fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let (w, h) = value.split_once('x').ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "expected size in WxH format")
    })?;
    let width = w
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?;
    let height = h
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?;
    Ok((width.max(1), height.max(1)))
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;

    if config.headless {
        return run_headless(&config);
    }

    run_interactive()
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    render_colors_demo(renderer.buffer(), width, height);
    // What the terminal answered about its own palette. The renderer queries at
    // startup and folds late replies in through `filter_input`, so this line is
    // re-read every frame rather than sampled once.
    {
        let caps = renderer.capabilities();
        let report = format!(
            "terminal: {} · color support {:?} · palette entries {}",
            caps.term_name.as_deref().unwrap_or("unreported"),
            caps.color,
            if caps.has_true_color() {
                "16.7M"
            } else if caps.has_256_colors() {
                "256"
            } else {
                "16"
            },
        );
        let b = renderer.buffer();
        let palette_y = draw_palette(b, 2, height.saturating_sub(20), width, height);
        if palette_y < height {
            b.draw_text(
                2,
                palette_y,
                &report,
                Style::fg(Rgba::from_rgb_hex(0x7BDFF2)),
            );
        }
    }
    renderer.present()?;

    let mut pump = InputPump::new_private();
    loop {
        let events = pump.poll(Duration::from_millis(50), &mut renderer)?;
        if events.iter().any(|e| matches!(e.event, Event::Key(_))) {
            return Ok(());
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    for _ in 0..frames {
        render_colors_demo(&mut buffer, width, height);
    }

    // Palette scenario: the 16x16 grid in its own buffer, reported as the
    // background colour of the first swatch in each row.
    let mut palette_buffer = OptimizedBuffer::new(width.max(32), 18);
    palette_buffer.clear(Rgba::from_rgb_hex(0x0F111A));
    draw_palette(&mut palette_buffer, 0, 0, width.max(32), 18);
    let palette_samples = (0..16u32)
        .filter_map(|row| {
            palette_buffer
                .get(0, row + 1)
                .map(|cell| format!("row {row}: {}", cell.bg))
        })
        .collect::<Vec<_>>();

    // Query scenario: canned replies, decoded by the same parser that handles
    // the live ones. Real queries touch the terminal, so headless uses fixed
    // bytes and stays byte-identical between runs.
    let query_samples = [
        b"\x1b]10;rgb:c9c9/d1d1/d9d9\x07".as_slice(),
        b"\x1b]11;rgb:0d0d/1111/1717\x07".as_slice(),
        b"\x1b[?62;4;6;22c".as_slice(),
    ]
    .iter()
    .map(|bytes| describe_response(bytes))
    .collect::<Vec<_>>();

    let metrics = extract_metrics(&buffer, width, height);
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"creation_swatches\": {},\n  \"alpha_swatches\": {},\n  \"gradient_samples\": {},\n  \"palette_samples\": {},\n  \"query_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.creation_swatches),
            json_string_array(&metrics.alpha_swatches),
            json_string_array(&metrics.gradient_samples),
            json_string_array(&palette_samples),
            json_string_array(&query_samples),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
}

fn render_colors_demo(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    let mut y = 1u32;
    buffer.clear(Rgba::from_rgb_hex(0x0F111A));

    let title = "OpenTUI Color Demonstration";
    let title_x = center_x(width, title);
    if y < height {
        buffer.draw_text(
            title_x,
            y,
            title,
            Style::fg(Rgba::from_rgb_hex(0x7BDFF2)).with_bold(),
        );
    }
    y = y.saturating_add(2);

    y = draw_color_creation(buffer, y, height);
    y = draw_alpha_blending(buffer, y, width, height);
    let _ = draw_gradient(buffer, y, width, height);
}

fn extract_metrics(buffer: &OptimizedBuffer, width: u32, height: u32) -> ColorRenderMetrics {
    let creation_rows = [4u32, 5, 6, 7, 8, 9];
    let creation_swatches = creation_rows
        .iter()
        .filter_map(|row| color_at(buffer, 2, *row))
        .collect();

    let alpha_positions = [2u32, 12, 22, 32, 42];
    let alpha_swatches = alpha_positions
        .iter()
        .filter_map(|x| color_at(buffer, *x, 12))
        .collect();

    let gradient_positions = [2u32, 14, 26, 38, 50, 61];
    let gradient_samples = gradient_positions
        .iter()
        .filter_map(|x| color_at(buffer, (*x).min(width.saturating_sub(1)), 15))
        .collect();

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(buffer, &[1, 4, 12, 15.min(height.saturating_sub(1))]);

    ColorRenderMetrics {
        creation_swatches,
        alpha_swatches,
        gradient_samples,
        sample_rows,
        non_space_cells,
    }
}

fn color_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<String> {
    buffer.get(x, y).map(|cell| format!("{}", cell.fg))
}

fn sample_rows(buffer: &OptimizedBuffer, rows: &[u32]) -> Vec<String> {
    rows.iter()
        .copied()
        .filter(|row| *row < buffer.height())
        .map(|row| {
            let mut out = String::with_capacity(buffer.width() as usize);
            for x in 0..buffer.width() {
                let ch = buffer
                    .get(x, row)
                    .and_then(|cell| cell.content.as_char())
                    .unwrap_or(' ');
                out.push(ch);
            }
            out.trim_end().to_string()
        })
        .collect()
}

fn json_string_array(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| format!("\"{}\"", escape_json(value)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn escape_json(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

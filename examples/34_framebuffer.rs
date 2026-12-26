//! Demo 34: Framebuffer Demo — Half-Block Pixel Rendering
//!
//! Demonstrates per-pixel rendering using half-block Unicode characters.
//! Each terminal cell represents 2 vertical pixels via `▀`/`▄`/`█`
//! with independent foreground and background colors.
//!
//! Run with: cargo run --example `34_framebuffer`

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "34_framebuffer - half-block pixel framebuffer demo

USAGE:
    34_framebuffer [OPTIONS]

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
struct FramebufferMetrics {
    blit_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Blit a `pixel_width` × `pixel_height` half-block framebuffer into `buffer`,
/// with its top-left cell at `(origin_x, origin_y)`. Two vertical pixels share
/// one cell via `▀`/`▄`/`█`. Writes outside the buffer are clipped by the
/// buffer's own bounds check, so off-buffer origins are safe.
fn blit_framebuffer(
    buffer: &mut OptimizedBuffer,
    origin_x: u32,
    origin_y: u32,
    pixel_width: u32,
    pixel_height: u32,
) {
    for py in 0..pixel_height {
        for px in 0..pixel_width {
            let cell_x = origin_x + px;
            let cell_y = origin_y + py / 2;
            let is_top = py % 2 == 0;

            let hue = (f64::from(px) / f64::from(pixel_width.max(1))) * 360.0;
            let lightness = (f64::from(py) / f64::from(pixel_height.max(1))).mul_add(0.5, 0.3);
            let color = hsl_to_rgba(hue, 0.8, lightness);

            if is_top {
                buffer.draw_text(cell_x, cell_y, "▀", Style::fg(color));
            } else {
                let existing = buffer.get(cell_x, cell_y);
                let has_top = existing.is_some_and(|c| c.fg != Rgba::BLACK);
                if has_top {
                    buffer.draw_text(cell_x, cell_y, "█", Style::fg(color));
                } else {
                    buffer.draw_text(cell_x, cell_y, "▄", Style::fg(color));
                }
            }
        }
    }
}

/// Simple HSL → RGBA conversion (no external dependency).
fn hsl_to_rgba(h: f64, s: f64, l: f64) -> Rgba {
    let c = (1.0 - 2.0f64.mul_add(l, -1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgba::new((r + m) as f32, (g + m) as f32, (b + m) as f32, 1.0)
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
    {
        let b = renderer.buffer();
        b.clear(Rgba::from_rgb_hex(0x0D1117));
        // Fill the available area with the half-block gradient. Two pixels per
        // cell vertically, leaving a row for the footer.
        let body_rows = height.saturating_sub(1);
        let pixel_width = width.min(60);
        let pixel_height = (body_rows.min(10)).saturating_mul(2);
        blit_framebuffer(b, 0, 0, pixel_width, pixel_height);
        let footer_y = height.saturating_sub(1);
        if footer_y < height {
            b.draw_text(
                0,
                footer_y,
                "Press any key to exit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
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
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut buffer = OptimizedBuffer::new(width, height);
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    // Pixel grid sized to the buffer (2 pixels per cell vertically).
    let pixel_width = width;
    let pixel_height = height.saturating_mul(2);

    for _ in 0..frames {
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));
        // Scenario A: fully in-bounds blit anchored at the origin.
        blit_framebuffer(&mut buffer, 0, 0, pixel_width, pixel_height);
        // Scenario B (edge): blit anchored so it runs partially off the right
        // edge — the off-buffer columns must be clipped, not panic.
        let off_x = width.saturating_sub(width / 3);
        blit_framebuffer(&mut buffer, off_x, 0, width / 2 + 2, pixel_height);
    }

    // Sample the half-block glyph chosen at a few fixed pixel positions.
    let blit_positions = [
        (0u32, 0u32),
        (width / 2, height / 2),
        (width.saturating_sub(1), height.saturating_sub(1)),
    ];
    let blit_samples = blit_positions
        .iter()
        .map(|(x, y)| {
            let ch = buffer
                .get(*x, *y)
                .and_then(|c| c.content.as_char())
                .unwrap_or(' ');
            format!("x={x} y={y} glyph={ch}")
        })
        .collect();

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            (height / 2).min(height.saturating_sub(1)),
            height.saturating_sub(1),
        ],
    );

    let metrics = FramebufferMetrics {
        blit_samples,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"blit_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.blit_samples),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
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

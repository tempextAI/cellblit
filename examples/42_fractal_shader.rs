//! Demo 42: Mandelbrot Shader Demo — CPU Fractal Rendering
//!
//! Computes the Mandelbrot set on CPU and renders to half-block
//! terminal cells. Uses the same pixel→cell mapping as `34_framebuffer`.
//!
//! Run with: cargo run --example `42_fractal_shader`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::time::{Duration, Instant};

const HELP_TEXT: &str = "42_fractal_shader - CPU Mandelbrot half-block shader demo

USAGE:
    42_fractal_shader [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 4)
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
struct FrameMetrics {
    frame: u32,
    samples: Vec<String>,
    non_space_cells: usize,
}

fn mandelbrot(cx: f64, cy: f64, max_iter: u32) -> u32 {
    let mut x = 0.0;
    let mut y = 0.0;
    let mut iter = 0;
    while f64::mul_add(y, y, x * x) <= 4.0 && iter < max_iter {
        let xt = f64::mul_add(y, -y, x * x) + cx;
        y = (2.0 * x).mul_add(y, cy);
        x = xt;
        iter += 1;
    }
    iter
}

fn iter_color(iter: u32, max_iter: u32) -> Rgba {
    if iter == max_iter {
        return Rgba::from_rgb_hex(0x0D1117);
    }
    let t = iter as f32 / max_iter as f32;
    let r = 0.5f32.mul_add((t * 6.0).sin(), 0.5);
    let g = 0.5f32.mul_add(t.mul_add(6.0, 2.0).sin(), 0.5);
    let b = 0.5f32.mul_add(t.mul_add(6.0, 4.0).sin(), 0.5);
    Rgba::new(r, g, b, 1.0)
}

/// Render the Mandelbrot set into `buffer` using half-block cells. `frame`
/// drives a gentle zoom-in toward the seahorse valley so frames differ.
fn render_fractal(buffer: &mut OptimizedBuffer, width: u32, height: u32, frame: u32) {
    let max_iter = 80u32;
    let pw = width;
    let ph = height.saturating_mul(2);

    buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    if pw == 0 || ph == 0 {
        return;
    }

    // Frame 0 is the full view; later frames zoom toward a fixed center.
    let zoom = 1.0 / f64::from(frame).mul_add(0.25, 1.0);
    let center_x = -0.75;
    let center_y = 0.0;
    let half_w = 1.75 * zoom;
    let half_h = 1.0 * zoom;
    let cx_min = center_x - half_w;
    let cx_max = center_x + half_w;
    let cy_min = center_y - half_h;
    let cy_max = center_y + half_h;

    for py in 0..ph {
        for px in 0..pw {
            let cx = (f64::from(px) / f64::from(pw)).mul_add(cx_max - cx_min, cx_min);
            let cy = (f64::from(py) / f64::from(ph)).mul_add(cy_max - cy_min, cy_min);
            let iter = mandelbrot(cx, cy, max_iter);
            let color = iter_color(iter, max_iter);

            let cell_x = px;
            let cell_y = py / 2;
            if cell_x >= width || cell_y >= height {
                continue;
            }
            let ch = if py % 2 == 0 {
                "▀"
            } else {
                let existing = buffer.get(cell_x, cell_y);
                if existing.is_some_and(|c| c.fg != Rgba::BLACK) {
                    "█"
                } else {
                    "▄"
                }
            };
            buffer.draw_text(cell_x, cell_y, ch, Style::fg(color));
        }
    }
}

/// Sample fixed cell positions (char + fg color) for the regression snapshot.
fn sample_points(buffer: &OptimizedBuffer, width: u32, height: u32) -> Vec<String> {
    let points = [
        (0u32, 0u32),
        (width / 4, height / 2),
        (width / 2, height / 2),
        (3 * width / 4, height / 2),
        (width.saturating_sub(1), height.saturating_sub(1)),
    ];
    points
        .iter()
        .filter_map(|&(x, y)| {
            buffer
                .get(
                    x.min(width.saturating_sub(1)),
                    y.min(height.saturating_sub(1)),
                )
                .map(|cell| {
                    let ch = cell.content.as_char().unwrap_or(' ');
                    format!("({x},{y}) '{ch}' {}", cell.fg)
                })
        })
        .collect()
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
    let start = Instant::now();
    let mut frame: u32 = 0;

    while start.elapsed() < Duration::from_secs(6) {
        {
            let b = renderer.buffer();
            render_fractal(b, width, height, frame);
            let footer_y = height.saturating_sub(1);
            if footer_y < height {
                b.draw_text(
                    2,
                    footer_y,
                    "Mandelbrot zoom · press any key to exit",
                    Style::fg(Rgba::from_rgb_hex(0x8B949E)),
                );
            }
        }
        renderer.present()?;
        std::thread::sleep(Duration::from_millis(120));
        frame = frame.wrapping_add(1);
    }

    // VMIN=0/VTIME=1 makes read() non-blocking; loop until a real keypress so
    // the final frame holds instead of exiting instantly.
    // Take terminal probe replies out of the wait: unfiltered, a reply ends it
    // before any key is pressed and its trailing bytes are typed into the shell
    // after teardown (upstream anomalyco/opentui #1034).
    let mut key = [0u8; 1];
    loop {
        let n = io::stdin().read(&mut key)?;
        // A zero-length read is the raw-mode timeout, so release the bytes the
        // filter is holding mid-sequence, or a lone ESC never ends the wait.
        let pressed = if n > 0 {
            renderer.filter_input(&key[..n])
        } else {
            renderer.take_pending_input()
        };
        if !pressed.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(4).max(1);

    let mut buffer = OptimizedBuffer::new(width, height);

    // Render each frame; collect per-frame sampled cells (frame 0 .. frame N).
    let mut frame_metrics: Vec<FrameMetrics> = Vec::new();
    for frame in 0..frames {
        let frame_idx = frame as u32;
        render_fractal(&mut buffer, width, height, frame_idx);
        let non_space_cells = buffer
            .iter_cells()
            .filter(|(_, _, cell)| {
                !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
            })
            .count();
        frame_metrics.push(FrameMetrics {
            frame: frame_idx,
            samples: sample_points(&buffer, width, height),
            non_space_cells,
        });
    }

    let final_non_space = frame_metrics.last().map_or(0, |m| m.non_space_cells);
    let sample_rows = sample_rows(&buffer, &[0, height / 2, height.saturating_sub(1)]);

    if config.headless_dump_json {
        let frames_json = frame_metrics
            .iter()
            .map(|m| {
                format!(
                    "{{\n      \"frame\": {},\n      \"samples\": {},\n      \"non_space_cells\": {}\n    }}",
                    m.frame,
                    json_string_array(&m.samples),
                    m.non_space_cells
                )
            })
            .collect::<Vec<_>>()
            .join(",\n    ");
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"frames\": [\n    {}\n  ],\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            frames_json,
            final_non_space,
            json_string_array(&sample_rows),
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

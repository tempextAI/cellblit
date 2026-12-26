//! Demo 55: Water Ripple — stateless cursor-driven CPU shader.
//!
//! Ports the Ghostty-style shader pattern into Genesis' portable terminal path:
//! explicit time/cursor uniforms drive shallow-water refraction and pebble rings,
//! rendered through half-block cells without GPU state.
//!
//! Run with: cargo run --example `55_water_ripple`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{
    HalfBlockShaderRenderer, OptimizedBuffer, Renderer, Rgba, ShaderUniforms, ShaderVec2, Style,
    WaterRippleShader,
};
use std::env;
use std::io::{self, Read};
use std::time::{Duration, Instant};

const HELP_TEXT: &str = "55_water_ripple - portable CPU water ripple shader demo

USAGE:
    55_water_ripple [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 6)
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
    non_empty_cells: usize,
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
    let shader = WaterRippleShader::default();
    let start = Instant::now();
    let mut frame = 0u32;

    while start.elapsed() < Duration::from_secs(7) {
        let time = start.elapsed().as_secs_f32();
        let (width, height) = renderer.size();
        let cursor_x = ((frame % width.max(1)) as f32).max(1.0);
        let uniforms = ShaderUniforms {
            time,
            resolution: ShaderVec2::new(width.max(1) as f32, height.max(1) as f32 * 2.0),
            cursor: ShaderVec2::new(cursor_x, height.max(1) as f32),
            previous_cursor: ShaderVec2::new(cursor_x - 1.0, height.max(1) as f32),
            cursor_cell: ShaderVec2::new(1.0, 2.0),
            cursor_changed_at: (time - 0.12).max(0.0),
        };

        {
            let buffer = renderer.buffer();
            buffer.clear(Rgba::BLACK);
            render_water(buffer, width, height, &shader, &uniforms);
            buffer.draw_text(
                2,
                height.saturating_sub(1),
                "Water ripple CPU shader · press any key to exit",
                Style::fg(Rgba::from_rgb_u8(188, 220, 255)),
            );
        }
        renderer.present()?;
        std::thread::sleep(Duration::from_millis(80));
        frame = frame.wrapping_add(1);
    }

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
    let frames = config.max_frames.unwrap_or(6).max(1);
    let shader = WaterRippleShader::default();
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut frame_metrics = Vec::new();

    for frame in 0..frames {
        let frame = frame as u32;
        let time = frame as f32 * 0.16;
        let cursor_x = 18.0 + frame as f32;
        let uniforms = ShaderUniforms {
            time,
            resolution: ShaderVec2::new(width.max(1) as f32, height.max(1) as f32 * 2.0),
            cursor: ShaderVec2::new(cursor_x, height.max(1) as f32),
            previous_cursor: ShaderVec2::new(cursor_x - 1.0, height.max(1) as f32),
            cursor_cell: ShaderVec2::new(1.0, 2.0),
            cursor_changed_at: (time - 0.05).max(0.0),
        };
        buffer.clear(Rgba::BLACK);
        render_water(&mut buffer, width, height, &shader, &uniforms);

        let non_empty_cells = buffer
            .iter_cells()
            .filter(|(_, _, cell)| {
                !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
            })
            .count();
        frame_metrics.push(FrameMetrics {
            frame,
            samples: sample_points(&buffer, width, height),
            non_empty_cells,
        });
    }

    let final_non_empty = frame_metrics.last().map_or(0, |m| m.non_empty_cells);
    if config.headless_dump_json {
        print_headless_json(width, height, frames, final_non_empty, &frame_metrics);
    }

    Ok(())
}

fn render_water(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    shader: &WaterRippleShader,
    uniforms: &ShaderUniforms,
) {
    HalfBlockShaderRenderer::render(buffer, 0, 0, width, height, shader, uniforms);
}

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
            let sx = x.min(width.saturating_sub(1));
            let sy = y.min(height.saturating_sub(1));
            buffer.get(sx, sy).map(|cell| {
                let ch = cell.content.as_char().unwrap_or(' ');
                format!("({sx},{sy}) '{ch}' fg={} bg={}", cell.fg, cell.bg)
            })
        })
        .collect()
}

fn print_headless_json(
    width: u32,
    height: u32,
    frames: u64,
    final_non_empty: usize,
    frame_metrics: &[FrameMetrics],
) {
    let frames_json = frame_metrics
        .iter()
        .map(|m| {
            let frame = m.frame;
            let samples = json_string_array(&m.samples);
            let non_empty = m.non_empty_cells;
            format!(
                "{{\n      \"frame\": {frame},\n      \"samples\": {samples},\n      \"non_empty_cells\": {non_empty}\n    }}"
            )
        })
        .collect::<Vec<_>>()
        .join(",\n    ");
    println!(
        "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"frames\": [\n    {frames_json}\n  ],\n  \"non_empty_cells\": {final_non_empty}\n}}",
    );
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

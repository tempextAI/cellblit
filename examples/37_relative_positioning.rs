//! Demo 37: Relative Positioning Demo — Percentage-Based Layout
//!
//! Demonstrates elements positioned using percentage coordinates
//! rather than absolute cell positions. Each element is sized
//! relative to viewport dimensions, creating responsive layouts.
//!
//! Run with: cargo run --example `37_relative_positioning`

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

const HELP_TEXT: &str = "37_relative_positioning - percentage-based responsive layout demo

USAGE:
    37_relative_positioning [OPTIONS]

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

struct PctBox {
    label: &'static str,
    x_pct: f64, // 0.0–1.0
    y_pct: f64,
    w_pct: f64,
    h_pct: f64,
    color: Rgba,
}

#[derive(Clone, Debug)]
struct PositioningMetrics {
    resolved_positions: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

const fn pct_boxes() -> [PctBox; 6] {
    [
        PctBox {
            label: "10%",
            x_pct: 0.02,
            y_pct: 0.10,
            w_pct: 0.20,
            h_pct: 0.35,
            color: Rgba::from_rgb_hex(0x1A1A2E),
        },
        PctBox {
            label: "25%",
            x_pct: 0.26,
            y_pct: 0.25,
            w_pct: 0.22,
            h_pct: 0.45,
            color: Rgba::from_rgb_hex(0x16213E),
        },
        PctBox {
            label: "50%",
            x_pct: 0.52,
            y_pct: 0.40,
            w_pct: 0.18,
            h_pct: 0.30,
            color: Rgba::from_rgb_hex(0x0F3460),
        },
        PctBox {
            label: "75%",
            x_pct: 0.74,
            y_pct: 0.15,
            w_pct: 0.24,
            h_pct: 0.40,
            color: Rgba::from_rgb_hex(0x533483),
        },
        PctBox {
            label: "Center",
            x_pct: 0.38,
            y_pct: 0.55,
            w_pct: 0.24,
            h_pct: 0.25,
            color: Rgba::from_rgb_hex(0xE94560),
        },
        // Edge anchor: x_pct past 1.0 resolves off the right/bottom edge and
        // must be clamped into the viewport, not drawn out of bounds.
        PctBox {
            label: "Off",
            x_pct: 1.10,
            y_pct: 1.05,
            w_pct: 0.15,
            h_pct: 0.20,
            color: Rgba::from_rgb_hex(0x2E2E1A),
        },
    ]
}

/// Resolve a box's percentage coordinates against a `vw`×`vh` viewport into
/// absolute `(x, y, w, h)`, clamped so the box stays inside the viewport.
/// `w`/`h` are at least 1 so a box is always visible.
fn resolve_box(b: &PctBox, vw: u32, vh: u32) -> (u32, u32, u32, u32) {
    let span_w = (f64::from(vw) - 2.0).max(0.0);
    let span_h = (f64::from(vh) - 2.0).max(0.0);
    let bw = ((b.w_pct * span_w) as u32).max(1).min(vw.max(1));
    let bh = ((b.h_pct * span_h) as u32).max(1).min(vh.max(1));
    // Clamp the origin so the whole box stays on-screen.
    let max_x = vw.saturating_sub(bw);
    let max_y = vh.saturating_sub(bh);
    let bx = ((b.x_pct * span_w) as u32).min(max_x);
    let by = ((b.y_pct * span_h) as u32).min(max_y);
    (bx, by, bw, bh)
}

/// Render the percentage-positioned boxes into `buffer` for a `vw`×`vh`
/// viewport. Box positions are resolved and clamped by `resolve_box`.
fn render_layout(buffer: &mut OptimizedBuffer, vw: u32, vh: u32) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    let title = format!("Relative Positioning — {vw}×{vh} viewport");
    buffer.draw_text(
        1,
        0,
        &title,
        Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold(),
    );

    let border = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    for b in &pct_boxes() {
        let (bx, by, bw, bh) = resolve_box(b, vw, vh);

        // Fill
        for dy in 0..bh {
            for dx in 0..bw {
                buffer.draw_text(bx + dx, by + dy, " ", Style::fg(b.color));
            }
        }
        // Top + bottom edges
        for dx in 0..bw {
            buffer.draw_text(bx + dx, by, "─", border);
            buffer.draw_text(bx + dx, by + bh - 1, "─", border);
        }
        // Left + right edges
        for dy in 0..bh {
            buffer.draw_text(bx, by + dy, "│", border);
            buffer.draw_text(bx + bw - 1, by + dy, "│", border);
        }
        // Label
        if bw > 3 && bh > 1 {
            buffer.draw_text(
                bx + 1,
                by + bh / 2,
                b.label,
                Style::fg(Rgba::WHITE).with_bold(),
            );
        }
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
    {
        let b = renderer.buffer();
        render_layout(b, width, height);
        let footer_y = height.saturating_sub(1);
        if footer_y < height {
            b.draw_text(
                1,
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

    // Two viewport scenarios show that resolved positions scale with size; the
    // headless-size buffer drives the cell metrics for the active size.
    let viewports = [(60u32, 18u32), (width, height)];
    let mut resolved_positions = Vec::new();
    for (vw, vh) in viewports {
        for b in &pct_boxes() {
            let (bx, by, bw, bh) = resolve_box(b, vw, vh);
            resolved_positions.push(format!(
                "vp={vw}x{vh} label={} x={bx} y={by} w={bw} h={bh}",
                b.label
            ));
        }
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_layout(&mut buffer, width, height);
    }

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
            (height / 3).min(height.saturating_sub(1)),
            (height / 2).min(height.saturating_sub(1)),
            height.saturating_sub(1),
        ],
    );

    let metrics = PositioningMetrics {
        resolved_positions,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"resolved_positions\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.resolved_positions),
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

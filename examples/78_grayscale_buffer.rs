//! Demo 78: Grayscale Buffer — 1x cells against 2x supersampling
//!
//! Port of upstream `grayscale-buffer-demo.ts`. A [`GrayscaleBuffer`] holds one
//! intensity per pixel; drawing it maps each intensity to a shade character.
//! The demo puts the three drawing modes side by side over the same field:
//!
//! - **1x ASCII** — one pixel per cell, ` .:-=+*#%@`
//! - **1x Unicode** — one pixel per cell, ` ░▒▓█`
//! - **2x supersampled** — a 2x2 pixel block averaged into one cell, so twice
//!   the source resolution fits in the same cell footprint
//!
//! The field is pure math over the pixel coordinates, so every run draws the
//! same picture.
//!
//! Interactive (default): draws the three panels and holds until a key.
//! Headless (`--headless`): renders into an `OptimizedBuffer` and emits a
//! deterministic snapshot with a shade histogram per panel.
//!
//! Run with: cargo run --example `78_grayscale_buffer`

// All `as` casts safe: panel dimensions and histogram counts are small.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use cellblit as opentui;
use opentui::buffer::GrayscaleBuffer;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "78_grayscale_buffer - grayscale 1x and 2x supersampling demo

USAGE:
    78_grayscale_buffer [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Cells each panel occupies. The 2x panel covers the same cells from a source
/// twice as large in each axis, which is the whole point of the comparison.
const PANEL_W: u32 = 24;
const PANEL_H: u32 = 8;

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

/// Fill `buffer` with a fixed interference field.
///
/// `scale` is how many source pixels cover one cell, so the 1x and 2x buffers
/// sample the same continuous field rather than two different pictures.
fn fill_field(buffer: &mut GrayscaleBuffer, scale: f32) {
    for py in 0..buffer.height {
        for px in 0..buffer.width {
            let x = px as f32 / scale;
            let y = py as f32 / scale;
            let ripple = (x * 0.45).sin() + (y * 0.7).cos();
            let radial = (x - 12.0).hypot(y - 4.0) * 0.08;
            let value = ripple.mul_add(0.25, 0.5) - radial;
            buffer.set(px, py, value);
        }
    }
}

/// Draw the three panels and their labels. Returns the row below them.
fn render_panels(buffer: &mut OptimizedBuffer, width: u32, height: u32) -> u32 {
    let fg = Rgba::from_rgb_hex(0xC9D1D9);
    let bg = Rgba::from_rgb_hex(0x0D1117);
    let label = Style::fg(Rgba::from_rgb_hex(0x4ECDC4));

    buffer.clear(bg);
    if height > 0 {
        buffer.draw_text(
            2,
            0,
            "Grayscale Buffer — 1x cells against 2x supersampling",
            Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold(),
        );
    }

    // One source pixel per cell for the 1x panels.
    let mut field_1x = GrayscaleBuffer::new(PANEL_W, PANEL_H);
    fill_field(&mut field_1x, 1.0);
    // Twice the resolution in each axis for the supersampled panel; `scale` of
    // 2.0 keeps it the same field, sampled more finely.
    let mut field_2x = GrayscaleBuffer::new(PANEL_W * 2, PANEL_H * 2);
    fill_field(&mut field_2x, 2.0);

    let top = 3u32;
    for (i, name) in ["1x ASCII", "1x Unicode", "2x supersampled"]
        .into_iter()
        .enumerate()
    {
        let x = 2 + (i as u32) * (PANEL_W + 2);
        if x + PANEL_W > width || top + PANEL_H > height {
            continue;
        }
        buffer.draw_text(x, top - 1, name, label);
        match i {
            0 => buffer.draw_grayscale_buffer(x, top, &field_1x, fg, bg),
            1 => buffer.draw_grayscale_buffer_unicode(x, top, &field_1x, fg, bg),
            _ => buffer.draw_grayscale_buffer_supersampled(x, top, &field_2x, fg, bg),
        }
    }

    top + PANEL_H + 1
}

/// Count how often each shade character appears in a panel.
///
/// The histogram is the cheapest description of a shade ramp that still fails
/// when the mapping from intensity to character changes.
fn shade_histogram(buffer: &OptimizedBuffer, x0: u32, y0: u32) -> String {
    let mut counts: Vec<(char, usize)> = Vec::new();
    for y in y0..(y0 + PANEL_H).min(buffer.height()) {
        for x in x0..(x0 + PANEL_W).min(buffer.width()) {
            let ch = buffer
                .get(x, y)
                .and_then(|cell| cell.content.as_char())
                .unwrap_or(' ');
            match counts.iter_mut().find(|(c, _)| *c == ch) {
                Some((_, count)) => *count += 1,
                None => counts.push((ch, 1)),
            }
        }
    }
    counts.sort_unstable();
    counts
        .iter()
        .map(|(ch, count)| format!("'{ch}'x{count}"))
        .collect::<Vec<_>>()
        .join(" ")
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

    let mut pump = InputPump::new_private();
    loop {
        let (width, height) = renderer.size();
        let b = renderer.buffer();
        let below = render_panels(b, width, height);
        if below < height {
            b.draw_text(
                2,
                below,
                "Same field, three mappings — press any key to exit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
            );
        }
        renderer.present()?;

        // Shrinking the PTY can scroll every panel off the screen.
        loop {
            let events = pump.poll(Duration::from_millis(50), &mut renderer)?;
            if events.iter().any(|e| matches!(e.event, Event::Key(_))) {
                return Ok(());
            }
            if let Ok((w, h)) = terminal_size()
                && (u32::from(w), u32::from(h)) != (width, height)
            {
                renderer.resize(u32::from(w), u32::from(h))?;
                break;
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_panels(&mut buffer, width, height);
    }

    let top = 3u32;
    let histograms = ["1x ASCII", "1x Unicode", "2x supersampled"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let x = 2 + (i as u32) * (PANEL_W + 2);
            format!("{name}: {}", shade_histogram(&buffer, x, top))
        })
        .collect::<Vec<_>>();

    // Edge scenario: an odd-sized source. Supersampling consumes 2x2 blocks, so
    // the last row and column of an odd buffer have no cell to land in.
    let mut odd = GrayscaleBuffer::new(5, 5);
    for py in 0..odd.height {
        for px in 0..odd.width {
            // A plain diagonal ramp, so the dropped row and column are obvious.
            odd.set(px, py, (px + py) as f32 / 8.0);
        }
    }
    let mut odd_buffer = OptimizedBuffer::new(8, 4);
    odd_buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    odd_buffer.draw_grayscale_buffer_supersampled(
        0,
        0,
        &odd,
        Rgba::from_rgb_hex(0xC9D1D9),
        Rgba::from_rgb_hex(0x0D1117),
    );
    let odd_rows = sample_rows(&odd_buffer, &[0, 1, 2, 3]);

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            top.min(height.saturating_sub(1)),
            (top + PANEL_H / 2).min(height.saturating_sub(1)),
            (top + PANEL_H - 1).min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"histograms\": {},\n  \"odd_source_rows\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&histograms),
            json_string_array(&odd_rows),
            non_space_cells,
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

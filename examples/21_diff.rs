//! Demo 21: Buffer Diff Visualization
//!
//! Demonstrates the diff engine that powers incremental rendering.
//! Compares two buffers and reports changed cells, dirty regions,
//! and the diff ratio.
//!
//! Run with: cargo run --example `21_diff`

// All `as` casts safe: terminal dimensions fit in u32.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::renderer::BufferDiff;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "21_diff - buffer diff visualization demo

USAGE:
    21_diff [OPTIONS]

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
struct DiffRenderMetrics {
    scenario_markers: Vec<String>,
    region_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Build the canonical old/new buffer pair (the demo's headline scenario) at
/// the given size. Lines are placed only where they fit, so any size is safe.
fn build_old_new(width: u32, height: u32) -> (OptimizedBuffer, OptimizedBuffer) {
    let mut old = OptimizedBuffer::new(width, height);
    let mut new = OptimizedBuffer::new(width, height);
    old.clear(Rgba::from_rgb_hex(0x0D1117));
    new.clear(Rgba::from_rgb_hex(0x0D1117));

    // Old buffer content.
    old.draw_text(10, 5, "Original text line", Style::fg(Rgba::WHITE));
    old.draw_text(10, 7, "Unchanged line", Style::fg(Rgba::WHITE));
    old.draw_text(10, 9, "Line to be removed", Style::fg(Rgba::RED));
    old.draw_text(10, 11, "Another original line", Style::fg(Rgba::WHITE));

    // New buffer content (modified / added / removed).
    new.draw_text(10, 5, "Modified text line", Style::fg(Rgba::GREEN)); // Changed
    new.draw_text(10, 7, "Unchanged line", Style::fg(Rgba::WHITE)); // Same
    new.draw_text(
        10,
        9,
        "Line added here",
        Style::fg(Rgba::from_rgb_hex(0x00FFFF)),
    ); // Replaced (old line removed)
    new.draw_text(10, 11, "Another original line", Style::fg(Rgba::WHITE)); // Same
    new.draw_text(
        10,
        13,
        "Brand new line",
        Style::fg(Rgba::from_rgb_hex(0xFFFF00)),
    ); // New line

    (old, new)
}

/// Compute a diff, treating a size mismatch as no changes so a resize mid-run
/// shows an empty frame rather than ending the demo.
fn safe_diff(old: &OptimizedBuffer, new: &OptimizedBuffer) -> BufferDiff {
    BufferDiff::compute(old, new).unwrap_or_else(|_| BufferDiff::with_capacity(0))
}

/// Render the diff report (old vs new + summary) into `buffer` for display.
fn render_diff(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    let (old, new) = build_old_new(width, height);
    let diff = safe_diff(&old, &new);

    let title_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let text_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));

    if height > 0 {
        buffer.draw_text(1, 0, "Buffer Diff Visualization", title_style);
    }

    let total = (width as usize).saturating_mul(height as usize);
    let ratio = if total == 0 {
        0.0
    } else {
        diff.change_count as f64 / total as f64 * 100.0
    };
    let summary = [
        format!("Total cells:   {total}"),
        format!("Changed cells: {}", diff.change_count),
        format!("Change ratio:  {ratio:.1}%"),
        format!("Dirty regions: {}", diff.dirty_regions.len()),
        format!("Full redraw:   {}", diff.should_full_redraw(total)),
    ];
    for (i, line) in summary.iter().enumerate() {
        let y = 2 + i as u32;
        if y < height {
            buffer.draw_text(1, y, line, text_style);
        }
    }

    // Overlay the "new" buffer's diffed content below the summary so the panel
    // shows the modified frame.
    let content_top = 9u32;
    for (i, region_y) in [5u32, 7, 9, 11, 13].iter().enumerate() {
        let y = content_top + i as u32;
        if y >= height {
            break;
        }
        // Copy the new buffer's row into the display panel.
        for x in 0..width {
            if let Some(cell) = new.get(x, *region_y) {
                buffer.set(x, y, *cell);
            }
        }
    }
}

/// Build an all-added pair: empty old, populated new.
fn build_all_added(width: u32, height: u32) -> (OptimizedBuffer, OptimizedBuffer) {
    let mut old = OptimizedBuffer::new(width, height);
    let mut new = OptimizedBuffer::new(width, height);
    old.clear(Rgba::from_rgb_hex(0x0D1117));
    new.clear(Rgba::from_rgb_hex(0x0D1117));
    new.draw_text(0, 0, "added content here", Style::fg(Rgba::GREEN));
    (old, new)
}

/// Build an all-removed pair: populated old, empty new.
fn build_all_removed(width: u32, height: u32) -> (OptimizedBuffer, OptimizedBuffer) {
    let mut old = OptimizedBuffer::new(width, height);
    let mut new = OptimizedBuffer::new(width, height);
    old.clear(Rgba::from_rgb_hex(0x0D1117));
    new.clear(Rgba::from_rgb_hex(0x0D1117));
    old.draw_text(0, 0, "removed content here", Style::fg(Rgba::RED));
    (old, new)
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
        render_diff(b, width, height);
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
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);
    let total = (width as usize).saturating_mul(height as usize);

    // Diff scenarios — each pair is equal-sized so try_compute never errors.
    // Edge cases: empty (no changes), all-added, all-removed.
    let scenarios: [(&str, (OptimizedBuffer, OptimizedBuffer)); 4] = [
        ("modified", build_old_new(width, height)),
        (
            "empty",
            (
                {
                    let mut b = OptimizedBuffer::new(width, height);
                    b.clear(Rgba::from_rgb_hex(0x0D1117));
                    b
                },
                {
                    let mut b = OptimizedBuffer::new(width, height);
                    b.clear(Rgba::from_rgb_hex(0x0D1117));
                    b
                },
            ),
        ),
        ("all_added", build_all_added(width, height)),
        ("all_removed", build_all_removed(width, height)),
    ];

    let mut scenario_markers = Vec::new();
    let mut region_samples = Vec::new();
    for (name, (old, new)) in &scenarios {
        let diff = safe_diff(old, new);
        scenario_markers.push(format!(
            "{}: changed={} regions={} full_redraw={}",
            name,
            diff.change_count,
            diff.dirty_regions.len(),
            diff.should_full_redraw(total)
        ));
        // First dirty region geometry (or none) for this scenario.
        let region = diff.dirty_regions.first().map_or_else(
            || format!("{name}: none"),
            |r| format!("{}: x={} y={} w={} h={}", name, r.x, r.y, r.width, r.height),
        );
        region_samples.push(region);
    }

    // Render the headline diff panel into the config-sized buffer for cells.
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_diff(&mut buffer, width, height);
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
            3.min(height.saturating_sub(1)),
            9.min(height.saturating_sub(1)),
        ],
    );

    let metrics = DiffRenderMetrics {
        scenario_markers,
        region_samples,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"scenario_markers\": {},\n  \"region_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.scenario_markers),
            json_string_array(&metrics.region_samples),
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

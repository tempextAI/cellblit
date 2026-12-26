//! Demo 28: Extmarks Demo — Virtual Text Annotations
//!
//! Demonstrates virtual text annotations (extmarks) overlaid on
//! base buffer content. Annotations appear at specific line/column
//! positions with distinct styling, simulating editor diagnostic
//! markers, code lens hints, and inline notes.
//!
//! Run with: cargo run --example `28_extmarks`

// All `as` casts safe: terminal-cell positions fit in u32.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::buffer::Align;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "28_extmarks - virtual text annotation demo

USAGE:
    28_extmarks [OPTIONS]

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

struct Annotation {
    line: u32,
    col: u32,
    text: &'static str,
    kind: AnnotationKind,
}

enum AnnotationKind {
    Error,
    Warning,
    Info,
    Hint,
}

const fn kind_color(kind: &AnnotationKind) -> Rgba {
    match kind {
        AnnotationKind::Error => Rgba::from_rgb_hex(0xFF6B6B),
        AnnotationKind::Warning => Rgba::from_rgb_hex(0xFFE66D),
        AnnotationKind::Info => Rgba::from_rgb_hex(0x4ECDC4),
        AnnotationKind::Hint => Rgba::from_rgb_hex(0x6C6C8A),
    }
}

const fn kind_prefix(kind: &AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Error => "✗",
        AnnotationKind::Warning => "⚠",
        AnnotationKind::Info => "ℹ",
        AnnotationKind::Hint => "▸",
    }
}

const fn kind_name(kind: &AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Error => "error",
        AnnotationKind::Warning => "warning",
        AnnotationKind::Info => "info",
        AnnotationKind::Hint => "hint",
    }
}

const fn source_lines() -> [&'static str; 18] {
    [
        "fn calculate_metrics(data: &[f64]) -> Metrics {",
        "    let mut sum = 0.0;",
        "    let mut count = 0;",
        "    for value in data.iter() {",
        "        sum += value;",
        "        count += 1;",
        "    }",
        "    let mean = sum / count as f64;",
        "    let variance = data.iter()",
        "        .map(|v| (v - mean).powi(2))",
        "        .sum::<f64>() / count as f64;",
        "    Metrics { mean, variance }",
        "}",
        "",
        "fn main() {",
        "    let data = lerpData(0.0, 1.0, 10);",
        "    let m = calculate_metrics(data);",
        "    println!(\"Mean: {}, Var: {}\", m.mean, m.variance);",
    ]
}

const fn annotations() -> [Annotation; 8] {
    [
        Annotation {
            line: 4,
            col: 8,
            text: "mutable variable",
            kind: AnnotationKind::Hint,
        },
        Annotation {
            line: 8,
            col: 15,
            text: "integer division could truncate",
            kind: AnnotationKind::Warning,
        },
        // Overlapping with the warning above on the same line — exercises
        // co-located marks.
        Annotation {
            line: 8,
            col: 20,
            text: "type mismatch nearby",
            kind: AnnotationKind::Info,
        },
        Annotation {
            line: 9,
            col: 12,
            text: "redundant closure",
            kind: AnnotationKind::Info,
        },
        Annotation {
            line: 14,
            col: 0,
            text: "missing return type annotation",
            kind: AnnotationKind::Info,
        },
        Annotation {
            line: 15,
            col: 15,
            text: "undefined function 'lerpData'",
            kind: AnnotationKind::Error,
        },
        Annotation {
            line: 16,
            col: 12,
            text: "unused variable 'm'",
            kind: AnnotationKind::Warning,
        },
        Annotation {
            line: 17,
            col: 37,
            text: "potential format string issue",
            kind: AnnotationKind::Hint,
        },
    ]
}

/// Draw the source code plus its inline extmark annotations into `buffer`.
fn render_extmarks(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    annotations: &[Annotation],
) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    // Base content — source code lines.
    for (i, line) in source_lines().iter().enumerate() {
        let y = i as u32;
        if y < height {
            buffer.draw_text(0, y, line, Style::fg(Rgba::from_rgb_hex(0xC9D1D9)));
        }
    }

    // Draw annotations: marker at the target column, text right-aligned.
    for ann in annotations {
        if ann.line < height {
            let color = kind_color(&ann.kind);
            let prefix = kind_prefix(&ann.kind);

            // Marker symbol at the annotation column (guarded against width).
            if ann.col < width {
                buffer.draw_text(ann.col, ann.line, prefix, Style::fg(color).with_bold());
            }

            // Annotation text near the end of the line.
            buffer.draw_text_aligned(
                0,
                ann.line,
                width.saturating_sub(2),
                ann.text,
                Align::End,
                Style::fg(color),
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
    let annotations = annotations();
    {
        let b = renderer.buffer();
        render_extmarks(b, width, height, &annotations);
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

    let annotations = annotations();

    // Extmark position + styling samples (kind, line, col, resolved color).
    // Includes the overlapping pair on line 8 and the col=0 (buffer-edge) mark.
    let extmark_samples: Vec<String> = annotations
        .iter()
        .map(|a| {
            format!(
                "{} line={} col={} {} \"{}\"",
                kind_name(&a.kind),
                a.line,
                a.col,
                kind_prefix(&a.kind),
                a.text
            )
        })
        .collect();

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_extmarks(&mut buffer, width, height, &annotations);
    }

    // Marker glyph samples: read the cell at each annotation's column to confirm
    // the marker landed (edge marks at col=0 and out-of-bounds report n/a).
    let marker_cells: Vec<String> = annotations
        .iter()
        .map(|a| {
            let ch = if a.col < width && a.line < height {
                buffer
                    .get(a.col, a.line)
                    .and_then(|c| c.content.as_char())
                    .map_or_else(|| "n/a".to_string(), |c| c.to_string())
            } else {
                "n/a".to_string()
            };
            format!("line={} col={} ch={}", a.line, a.col, ch)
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
            4.min(height.saturating_sub(1)),
            8.min(height.saturating_sub(1)),
            15.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"extmark_count\": {},\n  \"extmark_samples\": {},\n  \"marker_cells\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            annotations.len(),
            json_string_array(&extmark_samples),
            json_string_array(&marker_cells),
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

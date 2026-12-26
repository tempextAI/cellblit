//! Demo 44: Text Node Demo — Rich Text Formatting Tree
//!
//! Demonstrates the `TextNode` module — a recursive formatting tree
//! that maps node types (heading, paragraph, code, emphasis) to
//! terminal styles with inheritance.
//!
//! Run with: cargo run --example `44_text_node`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style, TextNode};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "44_text_node - rich text formatting tree demo

USAGE:
    44_text_node [OPTIONS]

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
struct TextNodeRenderMetrics {
    layout_samples: Vec<String>,
    empty_text_samples: Vec<String>,
    wrap_samples: Vec<String>,
    final_y: u32,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Build the canonical formatting tree for the demo.
fn demo_tree() -> TextNode {
    TextNode::root(vec![
        TextNode::heading(1, vec![TextNode::text("Genesis Renderer Core")]),
        TextNode::paragraph(vec![
            TextNode::text("A "),
            TextNode::emphasis(vec![TextNode::text("high-performance")]),
            TextNode::text(" terminal UI rendering engine built in Rust. "),
            TextNode::text("Genesis provides precise control over every cell while "),
            TextNode::text("supporting rich text formatting through the TextNode tree."),
        ]),
        TextNode::heading(2, vec![TextNode::text("Features")]),
        TextNode::paragraph(vec![
            TextNode::text("The TextNode module enables "),
            TextNode::emphasis(vec![TextNode::text("inline formatting")]),
            TextNode::text(" with style inheritance. "),
            TextNode::text("Child nodes inherit parent styles and can override them — "),
            TextNode::text("this is the foundation for a "),
            TextNode::emphasis(vec![TextNode::text("rich inline")]),
            TextNode::text(" text engine."),
        ]),
        TextNode::heading(3, vec![TextNode::text("Code Example")]),
    ])
}

/// Render the demo tree into `target`. Returns the final y reached.
fn render_demo(target: &mut OptimizedBuffer, width: u32) -> u32 {
    target.clear(Rgba::from_rgb_hex(0x0D1117));
    // Reserve a 2-col left margin; clamp the wrap width so tiny buffers
    // (e.g. 1x1) never underflow.
    let inner = width.saturating_sub(4).max(1);
    opentui::render_text_node(
        target,
        &demo_tree(),
        2,
        0,
        inner,
        Style::fg(Rgba::from_rgb_hex(0xC9D1D9)),
    )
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
        render_demo(b, width);
        let footer_y = height.saturating_sub(1);
        if footer_y < height {
            b.draw_text(
                2,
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

    let base_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));

    // Scenario A: canonical tree into the config-sized buffer.
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut final_y = 0u32;
    for _ in 0..frames {
        final_y = render_demo(&mut buffer, width);
    }
    let layout_samples = sample_rows(
        &buffer,
        &[
            1.min(height.saturating_sub(1)),
            2.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
            8.min(height.saturating_sub(1)),
        ],
    );

    // Edge scenario B: an empty text node (no glyphs).
    let mut empty_buf = OptimizedBuffer::new(width, height);
    empty_buf.clear(Rgba::from_rgb_hex(0x0D1117));
    let empty_final = opentui::render_text_node(
        &mut empty_buf,
        &TextNode::paragraph(vec![TextNode::text("")]),
        2,
        0,
        width.saturating_sub(4).max(1),
        base_style,
    );
    let empty_non_space = empty_buf
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let empty_text_samples = vec![format!("final_y={empty_final} non_space={empty_non_space}")];

    // Edge scenario C: a long paragraph forced to wrap in a narrow width.
    let narrow = 24u32;
    let mut wrap_buf = OptimizedBuffer::new(narrow, 12);
    wrap_buf.clear(Rgba::from_rgb_hex(0x0D1117));
    let wrap_final = opentui::render_text_node(
        &mut wrap_buf,
        &TextNode::paragraph(vec![TextNode::text(
            "This is a deliberately long line that must wrap across several rows.",
        )]),
        0,
        0,
        narrow,
        base_style,
    );
    let mut wrap_samples = sample_rows(&wrap_buf, &[0, 1, 2, 3]);
    wrap_samples.push(format!("final_y={wrap_final}"));

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            1.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
            9.min(height.saturating_sub(1)),
        ],
    );

    let metrics = TextNodeRenderMetrics {
        layout_samples,
        empty_text_samples,
        wrap_samples,
        final_y,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"final_y\": {},\n  \"layout_samples\": {},\n  \"empty_text_samples\": {},\n  \"wrap_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            metrics.final_y,
            json_string_array(&metrics.layout_samples),
            json_string_array(&metrics.empty_text_samples),
            json_string_array(&metrics.wrap_samples),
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

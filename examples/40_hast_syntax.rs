//! Demo 40: HAST Syntax Demo — Syntax Tree to Styled Text Mapping
//!
//! Defines a minimal HAST-like syntax tree and maps node types to
//! terminal styles. Each node type (heading, paragraph, code, emphasis)
//! renders with a distinct color and style combination.
//!
//! Run with: cargo run --example `40_hast_syntax`

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::style::TextAttributes;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "40_hast_syntax - HAST syntax tree to styled text demo

USAGE:
    40_hast_syntax [OPTIONS]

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
struct HastRenderMetrics {
    token_kinds: Vec<String>,
    styled_samples: Vec<String>,
    empty_node_samples: Vec<String>,
    nested_node_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

enum HastNode {
    Root(Vec<Self>),
    Heading {
        level: u8,
        children: Vec<Self>,
    },
    Paragraph(Vec<Self>),
    Code {
        language: &'static str,
        value: &'static str,
    },
    Emphasis(Vec<Self>),
    Text(&'static str),
}

const fn node_style(node: &HastNode) -> Style {
    match node {
        HastNode::Root(_) => Style::fg(Rgba::from_rgb_hex(0xC9D1D9)),
        HastNode::Heading { level, .. } => {
            let color = match level {
                1 => Rgba::from_rgb_hex(0xFFE66D),
                2 => Rgba::from_rgb_hex(0x4ECDC4),
                _ => Rgba::from_rgb_hex(0xFF6B6B),
            };
            Style::fg(color).with_bold()
        }
        HastNode::Paragraph(_) => Style::fg(Rgba::from_rgb_hex(0xC9D1D9)),
        HastNode::Code { .. } => Style::fg(Rgba::from_rgb_hex(0x8B949E)),
        HastNode::Emphasis(_) => Style::fg(Rgba::from_rgb_hex(0xFFE66D)),
        HastNode::Text(_) => Style::fg(Rgba::from_rgb_hex(0xC9D1D9)),
    }
}

/// Stable name for a node's kind, used in regression metrics.
const fn node_kind(node: &HastNode) -> &'static str {
    match node {
        HastNode::Root(_) => "Root",
        HastNode::Heading { .. } => "Heading",
        HastNode::Paragraph(_) => "Paragraph",
        HastNode::Code { .. } => "Code",
        HastNode::Emphasis(_) => "Emphasis",
        HastNode::Text(_) => "Text",
    }
}

fn render_hast(
    buffer: &mut OptimizedBuffer,
    node: &HastNode,
    x: &mut u32,
    y: &mut u32,
    width: u32,
) {
    let height = buffer.height();
    match node {
        HastNode::Root(children) | HastNode::Paragraph(children) | HastNode::Emphasis(children) => {
            for child in children {
                render_hast(buffer, child, x, y, width);
            }
        }
        HastNode::Heading { level, children } => {
            *y += 1;
            let prefix = "#".repeat(*level as usize);
            let label = format!("{prefix} ");
            let style = node_style(node);
            if *y < height {
                buffer.draw_text(0, *y, &label, style);
            }
            *x = label.len() as u32;
            for child in children {
                render_hast(buffer, child, x, y, width);
            }
            *y += 1;
            *x = 0;
        }
        HastNode::Code { language, value } => {
            *y += 1;
            let style = node_style(node);
            if *y < height {
                buffer.draw_text(0, *y, &format!("```{language}"), style);
            }
            *y += 1;
            for line in value.lines() {
                if *y < height {
                    buffer.draw_text(2, *y, line, style);
                }
                *y += 1;
            }
            if *y < height {
                buffer.draw_text(0, *y, "```", style);
            }
            *y += 1;
        }
        HastNode::Text(s) => {
            let style = node_style(node);
            if *y < height {
                buffer.draw_text(*x, *y, s, style);
            }
            *x += s.len() as u32;
            if *x >= width {
                *x = 0;
                *y += 1;
            }
        }
    }
}

/// Build the canonical HAST document tree.
fn demo_tree() -> HastNode {
    HastNode::Root(vec![
        HastNode::Heading {
            level: 1,
            children: vec![HastNode::Text("Getting Started")],
        },
        HastNode::Paragraph(vec![
            HastNode::Text("This document demonstrates "),
            HastNode::Emphasis(vec![HastNode::Text("HAST-style")]),
            HastNode::Text(" syntax tree rendering in the terminal."),
        ]),
        HastNode::Heading {
            level: 2,
            children: vec![HastNode::Text("Code Example")],
        },
        HastNode::Code {
            language: "rust",
            value: "fn main() {\n    println!(\"Hello\");\n}",
        },
        HastNode::Paragraph(vec![
            HastNode::Text("The "),
            HastNode::Emphasis(vec![HastNode::Text("render_hast")]),
            HastNode::Text(
                " function walks the tree recursively and maps each node type to a style.",
            ),
        ]),
    ])
}

/// Render the demo tree into `target`.
fn render_demo(target: &mut OptimizedBuffer, width: u32) {
    target.clear(Rgba::from_rgb_hex(0x0D1117));
    let tree = demo_tree();
    let mut x = 0u32;
    let mut y = 0u32;
    render_hast(target, &tree, &mut x, &mut y, width);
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

/// Walk the tree collecting `kind` strings in render order.
fn collect_kinds(node: &HastNode, out: &mut Vec<String>) {
    out.push(node_kind(node).to_string());
    match node {
        HastNode::Root(children)
        | HastNode::Paragraph(children)
        | HastNode::Emphasis(children)
        | HastNode::Heading { children, .. } => {
            for child in children {
                collect_kinds(child, out);
            }
        }
        HastNode::Code { .. } | HastNode::Text(_) => {}
    }
}

/// Collect "kind:#rrggbbaa[+bold]" style samples for leaf-bearing nodes.
fn collect_styled(node: &HastNode, out: &mut Vec<String>) {
    let style = node_style(node);
    let bold = if style.attributes.contains(TextAttributes::BOLD) {
        "+bold"
    } else {
        ""
    };
    let fg = style
        .fg
        .map_or_else(|| "none".to_string(), |c| format!("{c}"));
    out.push(format!("{}:{fg}{bold}", node_kind(node)));
    match node {
        HastNode::Root(children)
        | HastNode::Paragraph(children)
        | HastNode::Emphasis(children)
        | HastNode::Heading { children, .. } => {
            for child in children {
                collect_styled(child, out);
            }
        }
        HastNode::Code { .. } | HastNode::Text(_) => {}
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let tree = demo_tree();
    let mut token_kinds = Vec::new();
    collect_kinds(&tree, &mut token_kinds);
    let mut styled_samples = Vec::new();
    collect_styled(&tree, &mut styled_samples);

    // Edge scenario: an empty Root node (no children).
    let empty = HastNode::Root(vec![]);
    let mut empty_node_samples = Vec::new();
    collect_kinds(&empty, &mut empty_node_samples);

    // Edge scenario: deeply nested emphasis-in-paragraph-in-root.
    let nested = HastNode::Root(vec![HastNode::Paragraph(vec![HastNode::Emphasis(vec![
        HastNode::Text("nested-leaf"),
    ])])]);
    let mut nested_node_samples = Vec::new();
    collect_kinds(&nested, &mut nested_node_samples);

    // Render the canonical tree into the config-sized buffer for cell metrics.
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_demo(&mut buffer, width);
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
            1.min(height.saturating_sub(1)),
            3.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            9.min(height.saturating_sub(1)),
        ],
    );

    let metrics = HastRenderMetrics {
        token_kinds,
        styled_samples,
        empty_node_samples,
        nested_node_samples,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"token_kinds\": {},\n  \"styled_samples\": {},\n  \"empty_node_samples\": {},\n  \"nested_node_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.token_kinds),
            json_string_array(&metrics.styled_samples),
            json_string_array(&metrics.empty_node_samples),
            json_string_array(&metrics.nested_node_samples),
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

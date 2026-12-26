//! Demo 38: `VNode` Composition Demo — Virtual DOM Tree Rendering
//!
//! Demonstrates a minimal virtual DOM tree rendered as nested terminal
//! boxes. Each vnode type maps to a distinct visual style, and the tree
//! is rendered recursively with indentation and borders.
//!
//! Run with: cargo run --example `38_vnode_composition`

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

const HELP_TEXT: &str = "38_vnode_composition - virtual DOM tree rendering demo

USAGE:
    38_vnode_composition [OPTIONS]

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
struct VNodeRenderMetrics {
    tree_samples: Vec<String>,
    empty_children_samples: Vec<String>,
    deep_nest_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

#[derive(Clone)]
enum VNodeType {
    Container,
    Row,
    Column,
    Item,
    Text(&'static str),
}

#[derive(Clone)]
struct VNode {
    node_type: VNodeType,
    children: Vec<Self>,
}

impl VNode {
    const fn new(node_type: VNodeType) -> Self {
        Self {
            node_type,
            children: Vec::new(),
        }
    }
    fn with_child(mut self, child: Self) -> Self {
        self.children.push(child);
        self
    }
}

const fn type_color(t: &VNodeType) -> Rgba {
    match t {
        VNodeType::Container => Rgba::from_rgb_hex(0x4ECDC4),
        VNodeType::Row => Rgba::from_rgb_hex(0xFFE66D),
        VNodeType::Column => Rgba::from_rgb_hex(0xFF6B6B),
        VNodeType::Item => Rgba::from_rgb_hex(0xC9D1D9),
        VNodeType::Text(_) => Rgba::from_rgb_hex(0x8B949E),
    }
}

const fn type_name(t: &VNodeType) -> &str {
    match t {
        VNodeType::Container => "Container",
        VNodeType::Row => "Row",
        VNodeType::Column => "Column",
        VNodeType::Item => "Item",
        VNodeType::Text(s) => s,
    }
}

fn render_vnode(buffer: &mut OptimizedBuffer, node: &VNode, x: u32, y: &mut u32, depth: u32) {
    let height = buffer.height();
    let indent = depth * 4;
    let color = type_color(&node.node_type);
    let name = type_name(&node.node_type);
    let label = format!("<{name}>");
    let style = Style::fg(color).with_bold();

    if *y < height && x + indent < buffer.width() {
        buffer.draw_text(x + indent, *y, &label, style);
    }
    *y += 1;

    for child in &node.children {
        render_vnode(buffer, child, x, y, depth + 1);
    }
}

/// Build the canonical demo tree: Container → Row → [Column, Column].
fn demo_tree() -> VNode {
    VNode::new(VNodeType::Container).with_child(
        VNode::new(VNodeType::Row)
            .with_child(
                VNode::new(VNodeType::Column)
                    .with_child(
                        VNode::new(VNodeType::Item)
                            .with_child(VNode::new(VNodeType::Text("Name: Alice"))),
                    )
                    .with_child(
                        VNode::new(VNodeType::Item)
                            .with_child(VNode::new(VNodeType::Text("Role: Engineer"))),
                    ),
            )
            .with_child(
                VNode::new(VNodeType::Column)
                    .with_child(
                        VNode::new(VNodeType::Item)
                            .with_child(VNode::new(VNodeType::Text("Status: Active"))),
                    )
                    .with_child(
                        VNode::new(VNodeType::Item)
                            .with_child(VNode::new(VNodeType::Text("Score: 98.5"))),
                    ),
            ),
    )
}

/// Render the demo tree into `target` with title.
fn render_demo(target: &mut OptimizedBuffer) {
    target.clear(Rgba::from_rgb_hex(0x0D1117));

    target.draw_text(
        2,
        0,
        "VNode Tree — Component Hierarchy",
        Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold(),
    );

    let tree = demo_tree();
    let mut y = 2u32;
    render_vnode(target, &tree, 0, &mut y, 0);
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

    let (_width, height) = renderer.size();
    {
        let b = renderer.buffer();
        render_demo(b);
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

/// Walk a tree, collecting `depth*<label>` strings (indented preview).
fn collect_tree_samples(node: &VNode, depth: u32, out: &mut Vec<String>) {
    let indent = "  ".repeat(depth as usize);
    out.push(format!("{indent}<{}>", type_name(&node.node_type)));
    for child in &node.children {
        collect_tree_samples(child, depth + 1, out);
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Scenario A: the canonical composed tree.
    let mut tree_samples = Vec::new();
    collect_tree_samples(&demo_tree(), 0, &mut tree_samples);

    // Edge scenario B: a node with empty children (leaf-only composition).
    let empty = VNode::new(VNodeType::Container);
    let mut empty_children_samples = Vec::new();
    collect_tree_samples(&empty, 0, &mut empty_children_samples);

    // Edge scenario C: a deeply nested single-child chain.
    let deep = VNode::new(VNodeType::Container).with_child(VNode::new(VNodeType::Row).with_child(
        VNode::new(VNodeType::Column).with_child(
            VNode::new(VNodeType::Item).with_child(VNode::new(VNodeType::Text("deep-leaf"))),
        ),
    ));
    let mut deep_nest_samples = Vec::new();
    collect_tree_samples(&deep, 0, &mut deep_nest_samples);

    // Render the canonical tree into the config-sized buffer for cell metrics.
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_demo(&mut buffer);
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
            2,
            3.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
        ],
    );

    let metrics = VNodeRenderMetrics {
        tree_samples,
        empty_children_samples,
        deep_nest_samples,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"tree_samples\": {},\n  \"empty_children_samples\": {},\n  \"deep_nest_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.tree_samples),
            json_string_array(&metrics.empty_children_samples),
            json_string_array(&metrics.deep_nest_samples),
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

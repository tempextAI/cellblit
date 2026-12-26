//! Local JSON-lines adapter for the six-mode acceptance application.
#![forbid(unsafe_code)]

use std::io::{self, BufRead, Read, Write};
use std::mem::size_of;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use cellblit::ansi::{AnsiWriter, sequences};
use cellblit::buffer::{BoxSides, BoxStyle, TitleAlign};
use cellblit::input::{InputBuffer, InputParser, KeyCode, KeyEvent, KeyModifiers};
use cellblit::renderer::{BufferDiff, DirtyRegion, HitGrid};
use cellblit::retained::{
    BoxBorderStyle, BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, Renderable,
    RenderableOptions, TextRenderable, create_headless_renderer_with_config,
};
use cellblit::{GraphemePool, OptimizedBuffer, Rgba, Style};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    id: String,
    kind: String,
    /// Upstream renderable number; a node with a number registers its rect
    /// in the hit grid. Kind `hit` registers without drawing.
    #[serde(default)]
    num: Option<u32>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    #[serde(default)]
    content: String,
    #[serde(default)]
    fg: String,
    #[serde(default)]
    bg: String,
    #[serde(default)]
    attributes: u8,
    #[serde(default)]
    border: bool,
    #[serde(default)]
    border_style: String,
    #[serde(default)]
    border_color: String,
    #[serde(default)]
    sides: [bool; 4],
    #[serde(default)]
    glyphs: Option<[char; 6]>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    alignment: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    x: u32,
    y: u32,
    visible: bool,
    style: String,
    blinking: bool,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Frame {
        width: u32,
        height: u32,
        background: String,
        nodes: Vec<Node>,
        cursor: Cursor,
        #[serde(default)]
        snapshot: bool,
    },
    Input {
        bytes: Vec<u8>,
    },
    DumpHitGrid,
    Shutdown,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn draw_node(node: Node) -> io::Result<Box<dyn Renderable>> {
    if node.width > 640 || node.height > 240 || node.content.len() > 16_384 {
        return Err(invalid("node exceeds bounds"));
    }
    let color = |s: &str| (!s.is_empty()).then(|| Rgba::from(s));
    let opts = RenderableOptions {
        left: node.x,
        top: node.y,
        width: Some(node.width),
        height: Some(node.height),
        fg: color(&node.fg),
        bg: color(&node.bg),
        bold: node.attributes & 1 != 0,
        dim: node.attributes & 2 != 0,
        italic: node.attributes & 4 != 0,
        underline: node.attributes & 8 != 0,
        ..Default::default()
    };
    match node.kind.as_str() {
        "text" => Ok(Box::new(TextRenderable::new(node.id, node.content, opts))),
        "box" => {
            let style = match node.border_style.as_str() {
                "" | "single" => BoxBorderStyle::Single,
                "double" => BoxBorderStyle::Double,
                "rounded" => BoxBorderStyle::Round,
                _ => return Err(invalid("unsupported border style")),
            };
            let alignment = match node.alignment.as_str() {
                "" | "left" => TitleAlign::Left,
                "center" => TitleAlign::Center,
                "right" => TitleAlign::Right,
                _ => return Err(invalid("unsupported title alignment")),
            };
            let mut result = BoxRenderable::new(
                node.id,
                opts,
                BoxWidgetOptions {
                    background_color: color(&node.bg),
                    should_fill: !node.bg.is_empty(),
                    border: node.border,
                    border_style: style,
                    border_color: color(&node.border_color),
                    title: (!node.title.is_empty()).then_some(node.title),
                    title_alignment: alignment,
                    ..Default::default()
                },
            );
            result.set_border_sides(BoxSides {
                top: node.sides[0],
                right: node.sides[1],
                bottom: node.sides[2],
                left: node.sides[3],
            });
            if let Some(g) = node.glyphs {
                result
                    .set_custom_border(Some(BoxStyle {
                        top_left: g[0],
                        top_right: g[1],
                        bottom_left: g[2],
                        bottom_right: g[3],
                        horizontal: g[4],
                        vertical: g[5],
                        style: Style::default(),
                    }))
                    .map_err(io::Error::other)?;
            }
            Ok(Box::new(result))
        }
        _ => Err(invalid("unsupported node kind")),
    }
}

struct Engine {
    front: OptimizedBuffer,
    diff: BufferDiff,
    /// Hit grid of the most recent frame, in upstream registration order.
    hits: HitGrid,
    parser: InputParser,
    input: InputBuffer,
    frames: u64,
}

/// Register a node rect, clipped to the grid as upstream `addToHitGrid` does.
fn register_hit(hits: &mut HitGrid, node: &Node, num: u32) {
    let (grid_width, grid_height) = hits.size();
    let start_x = i64::from(node.x).max(0);
    let start_y = i64::from(node.y).max(0);
    let end_x = (i64::from(node.x) + i64::from(node.width)).min(i64::from(grid_width));
    let end_y = (i64::from(node.y) + i64::from(node.height)).min(i64::from(grid_height));
    if start_x >= end_x || start_y >= end_y {
        return;
    }
    // All four values lie in 0..=grid size, which fits u32.
    let to_u32 = |v: i64| u32::try_from(v).unwrap_or(0);
    hits.register(
        to_u32(start_x),
        to_u32(start_y),
        to_u32(end_x - start_x),
        to_u32(end_y - start_y),
        num,
    );
}

/// Upstream `dumpHitGrid` text: `.` for no renderable, else the last digit of its number.
fn hit_grid_text(hits: &HitGrid) -> String {
    let (width, height) = hits.size();
    let mut text = String::with_capacity((width as usize + 1) * height as usize);
    for y in 0..height {
        for x in 0..width {
            text.push(match hits.test(x, y) {
                None | Some(0) => '.',
                Some(id) => char::from(b'0' + (id % 10) as u8),
            });
        }
        text.push('\n');
    }
    text
}

struct FrameRequest {
    width: u32,
    height: u32,
    background: String,
    nodes: Vec<Node>,
    cursor: Cursor,
    snapshot: bool,
}

fn key_code_name(code: KeyCode) -> (String, bool) {
    match code {
        KeyCode::Char(c) if c.is_ascii_uppercase() => (c.to_ascii_lowercase().to_string(), true),
        KeyCode::Char(c) => (c.to_string(), false),
        KeyCode::Left => ("left".into(), false),
        KeyCode::Right => ("right".into(), false),
        KeyCode::Tab | KeyCode::BackTab => ("tab".into(), false),
        KeyCode::Enter => ("return".into(), false),
        KeyCode::Esc => ("escape".into(), false),
        other => (format!("{other:?}").to_lowercase(), false),
    }
}

fn key_event_json(key: KeyEvent) -> Value {
    let (name, shifted_char) = key_code_name(key.code);
    json!({
        "name": name,
        "ctrl": key.modifiers.contains(KeyModifiers::CTRL),
        "shift": shifted_char
            || key.modifiers.contains(KeyModifiers::SHIFT)
            || key.code == KeyCode::BackTab,
        "meta": key.modifiers.contains(KeyModifiers::ALT),
    })
}

fn cursor_style_sequence(cursor: &Cursor) -> io::Result<&'static str> {
    match (cursor.style.as_str(), cursor.blinking) {
        ("block", false) => Ok(sequences::cursor_style::BLOCK_STEADY),
        ("block", true) => Ok(sequences::cursor_style::BLOCK_BLINK),
        ("line", false) => Ok(sequences::cursor_style::BAR_STEADY),
        ("line", true) => Ok(sequences::cursor_style::BAR_BLINK),
        ("underline", false) => Ok(sequences::cursor_style::UNDERLINE_STEADY),
        ("underline", true) => Ok(sequences::cursor_style::UNDERLINE_BLINK),
        _ => Err(invalid("unsupported cursor style")),
    }
}

fn encode_frame_ansi(
    diff: &BufferDiff,
    back: &OptimizedBuffer,
    cursor: &Cursor,
    clear_screen: bool,
) -> io::Result<String> {
    let width = back.width();
    let height = back.height();
    let mut bytes = Vec::new();
    if clear_screen {
        bytes.extend_from_slice(b"\x1b[2J");
    }
    let pool = GraphemePool::new();
    {
        let mut writer = AnsiWriter::new(&mut bytes);
        for &(x, y) in &diff.changed_cells {
            if let Some(cell) = back.get(x, y) {
                writer.write_cell_at_with_pool(y, x, cell, &pool);
            }
        }
        writer.reset();
        writer.move_cursor(cursor.y.min(height - 1), cursor.x.min(width - 1));
        writer.flush()?;
    }
    let cursor_style = cursor_style_sequence(cursor)?;
    bytes.extend_from_slice(cursor_style.as_bytes());
    let visibility = if cursor.visible {
        sequences::CURSOR_SHOW
    } else {
        sequences::CURSOR_HIDE
    };
    bytes.extend_from_slice(visibility.as_bytes());
    String::from_utf8(bytes).map_err(io::Error::other)
}

fn attach_snapshot(response: &mut Value, back: &OptimizedBuffer, width: u32, height: u32) {
    let rows: Vec<String> = (0..height)
        .map(|y| {
            (0..width)
                .map(|x| {
                    back.get(x, y)
                        .and_then(|c| c.content.as_char())
                        .unwrap_or(' ')
                })
                .collect()
        })
        .collect();
    let cells: Vec<Value> = (0..height)
        .flat_map(|y| {
            (0..width).filter_map(move |x| {
                back.get(x, y).map(|c| {
                    json!([
                        x,
                        y,
                        c.content.as_char().unwrap_or(' '),
                        cellblit::rgb_to_hex(c.fg),
                        cellblit::rgb_to_hex(c.bg),
                        c.attributes.bits()
                    ])
                })
            })
        })
        .collect();
    response["screen"] = json!(rows);
    response["cells"] = json!(cells);
}

impl Engine {
    /// Bytes held by the engine's frame storage: front buffer cells, diff
    /// vectors, and hit grid. Reported in place of upstream's native arena size.
    fn storage_bytes(&self) -> usize {
        self.front.byte_size()
            + self.diff.changed_cells.capacity() * size_of::<(u32, u32)>()
            + self.diff.dirty_regions.capacity() * size_of::<DirtyRegion>()
            + self.hits.byte_size()
    }

    fn dump_hit_grid(&self) -> io::Result<Value> {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs();
        let path = format!("hitgrid_{seconds}.txt");
        // Upstream skips the dump when the file cannot be written and
        // keeps running; report the failure instead of exiting.
        Ok(match std::fs::write(&path, hit_grid_text(&self.hits)) {
            Ok(()) => json!({"hit_grid": path}),
            Err(error) => json!({"hit_grid": null, "error": error.to_string()}),
        })
    }

    fn handle_input(&mut self, bytes: &[u8]) -> io::Result<Value> {
        if bytes.len() > 4096 {
            return Err(invalid("input exceeds 4096 bytes"));
        }
        let events: Vec<Value> = self
            .input
            .feed(bytes, &mut self.parser)
            .into_iter()
            .filter_map(|event| event.key().copied().map(key_event_json))
            .collect();
        Ok(json!({"events": events}))
    }

    fn reset_hits(&mut self, width: u32, height: u32) {
        if self.hits.size() == (width, height) {
            self.hits.clear();
        } else {
            self.hits.resize(width, height);
        }
    }

    fn add_frame_node(&mut self, renderer: &mut CliRenderer, node: Node) -> io::Result<()> {
        if let Some(num) = node.num {
            register_hit(&mut self.hits, &node, num);
        }
        if node.kind == "hit" {
            if node.width > 640 || node.height > 240 {
                return Err(invalid("node exceeds bounds"));
            }
            return Ok(());
        }
        renderer.root().add(draw_node(node)?);
        Ok(())
    }

    fn render_frame(&mut self, frame: FrameRequest) -> io::Result<Value> {
        if !(1..=320).contains(&frame.width)
            || !(1..=120).contains(&frame.height)
            || frame.nodes.len() > 8192
        {
            return Err(invalid("frame exceeds 320x120 or 8192 nodes"));
        }
        let start = Instant::now();
        let node_count = frame.nodes.len();
        let mut renderer = create_headless_renderer_with_config(CliRendererConfig {
            width: frame.width,
            height: frame.height,
            background_color: Rgba::from(frame.background.as_str()),
            ..Default::default()
        });
        self.reset_hits(frame.width, frame.height);
        for node in frame.nodes {
            self.add_frame_node(&mut renderer, node)?;
        }
        let back = renderer.render_frame_headless();
        let resized = self.front.width() != frame.width || self.front.height() != frame.height;
        if resized {
            self.front = OptimizedBuffer::new(frame.width, frame.height);
        }
        self.diff
            .compute_into(&self.front, back)
            .map_err(io::Error::other)?;
        let ansi = encode_frame_ansi(&self.diff, back, &frame.cursor, resized || self.frames == 0)?;
        self.front = back.clone();
        self.frames += 1;
        let mut response = json!({
            "engine": "cellblit",
            "version": env!("CARGO_PKG_VERSION"),
            "frames": self.frames,
            "width": frame.width,
            "height": frame.height,
            "nodes": node_count,
            "changed_cells": self.diff.change_count,
            "render_us": start.elapsed().as_micros(),
            "storage_bytes": self.storage_bytes(),
            "ansi": ansi,
        });
        if frame.snapshot {
            attach_snapshot(&mut response, back, frame.width, frame.height);
        }
        Ok(response)
    }

    fn request(&mut self, request: Request) -> io::Result<Value> {
        match request {
            Request::Shutdown => Ok(json!({"shutdown": true, "frames": self.frames})),
            Request::DumpHitGrid => self.dump_hit_grid(),
            Request::Input { bytes } => self.handle_input(&bytes),
            Request::Frame {
                width,
                height,
                background,
                nodes,
                cursor,
                snapshot,
            } => self.render_frame(FrameRequest {
                width,
                height,
                background,
                nodes,
                cursor,
                snapshot,
            }),
        }
    }
}

fn main() -> io::Result<()> {
    if std::env::args().any(|a| a == "--help") {
        println!(
            "Acceptance application engine: bounded JSON-lines on stdin/stdout. Connect a JSON-lines client on stdin/stdout."
        );
        return Ok(());
    }
    let mut engine = Engine {
        front: OptimizedBuffer::new(1, 1),
        diff: BufferDiff::with_capacity(4800),
        hits: HitGrid::new(1, 1),
        parser: InputParser::new(),
        input: InputBuffer::new(),
        frames: 0,
    };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut line = String::new();
        let count = input.by_ref().take(1_048_577).read_line(&mut line)?;
        if count == 0 {
            break;
        }
        if count > 1_048_576 {
            return Err(invalid("request exceeds 1 MiB"));
        }
        let request: Request = serde_json::from_str(&line).map_err(io::Error::other)?;
        let shutdown = matches!(request, Request::Shutdown);
        let response = engine.request(request)?;
        serde_json::to_writer(&mut output, &response)?;
        writeln!(output)?;
        output.flush()?;
        if shutdown {
            break;
        }
    }
    Ok(())
}

//! Demo 16: Layered Diorama
//!
//! Deterministic demonstration of `SurfaceStack` + `BlendMode` + Scissor +
//! `composite_to_buffer` across multiple surface sizes.
//! Run with: cargo run --example `16_layered_diorama`

use cellblit as opentui;
use opentui::Cell;
use opentui::Renderer;
use opentui::buffer::OptimizedBuffer;
use opentui::cell::CellContent;
use opentui::color::Rgba;
use opentui::style::Style;
use opentui::surface::{BlendMode, CellLayer, ScissorRect, SurfaceStack};
use opentui::terminal::{enable_raw_mode, terminal_size};
use std::env;
use std::io::{self, Read};

const SIZES: &[(u32, u32)] = &[(48, 14), (72, 18)];

const HELP_TEXT: &str = "16_layered_diorama - layered SurfaceStack diorama demo

USAGE:
    16_layered_diorama [OPTIONS]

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
struct DioramaRenderMetrics {
    size_summaries: Vec<String>,
    overlap_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

struct RenderProof {
    non_empty_cells: usize,
    preview: String,
}

/// Build the three-layer stack for a given surface size. Shared by the proof
/// path and the buffer-composite path so the visual stays identical.
fn build_stack(width: u32, height: u32) -> SurfaceStack {
    let mut stack = SurfaceStack::new(base_markdown_layer(width, height));
    stack.set_diorama_layer(mermaid_diagram_layer(width, height));
    stack.push_overlay_layer(hud_overlay_layer(width, height));
    stack
}

fn render_diorama(width: u32, height: u32) -> RenderProof {
    let stack = build_stack(width, height);

    let cells = stack.composite();
    let non_empty_cells = cells.iter().filter(|cell| !cell.content.is_empty()).count();

    let mut buffer = OptimizedBuffer::new(width, height);
    stack.composite_to_buffer(&mut buffer);

    RenderProof {
        non_empty_cells,
        preview: preview_line(&cells, width),
    }
}

/// Composite the stack at `width`x`height` and sample composited cells at
/// fixed overlap points (HUD over base, diagram over base, clipped edge).
/// Returns one descriptor per probe so the snapshot locks compositing.
fn overlap_samples_at(width: u32, height: u32) -> Vec<String> {
    let stack = build_stack(width, height);
    let cells = stack.composite();

    // Probe points chosen to land on each layer's footprint.
    let probes = [
        ("hud", width.saturating_sub(4), 1u32),
        ("diagram", 4, 7.min(height.saturating_sub(1))),
        ("base", 2, 3.min(height.saturating_sub(1))),
        ("marker", width.saturating_sub(3), height.saturating_sub(3)),
    ];
    probes
        .iter()
        .filter(|(_, x, y)| *x < width && *y < height)
        .map(|(name, x, y)| {
            let idx = (y * width + x) as usize;
            cells.get(idx).map_or_else(
                || format!("{name}({x},{y})=<oob>"),
                |c| {
                    let ch = c.content.as_char().unwrap_or(' ');
                    format!("{name}({x},{y})='{ch}' fg={} bg={}", c.fg, c.bg)
                },
            )
        })
        .collect()
}

fn base_markdown_layer(width: u32, height: u32) -> CellLayer {
    let mut layer = CellLayer::new(width as u16, height as u16);
    let title = Style::fg(Rgba::rgb(0.76, 0.94, 1.0)).with_bg(Rgba::rgb(0.05, 0.07, 0.12));
    let body = Style::fg(Rgba::WHITE).with_bg(Rgba::rgb(0.02, 0.03, 0.06));
    let accent = Style::fg(Rgba::rgb(0.54, 0.88, 1.0)).with_bg(Rgba::rgb(0.02, 0.03, 0.06));

    fill_rect(&mut layer, 0, 0, width, height, ' ', body);
    write_text(&mut layer, 2, 1, "# Genesis spatial report", title);
    write_text(&mut layer, 2, 3, "- base: markdown-like text surface", body);
    write_text(&mut layer, 2, 4, "- diagram: Mermaid-style overlay", body);
    write_text(&mut layer, 2, 5, "- hud: floating execution status", body);
    write_text(
        &mut layer,
        2,
        height.saturating_sub(3),
        "validation: build + tests + demos",
        accent,
    );
    write_text(
        &mut layer,
        2,
        height.saturating_sub(2),
        "resize proof: compact + wide",
        accent,
    );

    layer
}

fn mermaid_diagram_layer(width: u32, height: u32) -> CellLayer {
    let diagram_width = width.saturating_sub(12).min(42).max(24);
    let diagram_height = height.saturating_sub(7).min(7).max(4);
    let x = 4;
    let y = 6.min(height.saturating_sub(diagram_height + 1));
    let scissor = ScissorRect::new(
        x as u16,
        y as u16,
        diagram_width as u16,
        diagram_height as u16,
    );
    let mut layer = CellLayer::new(width as u16, height as u16)
        .with_blend_mode(BlendMode::Alpha)
        .with_opacity(0.68)
        .with_scissor(Some(scissor));

    let box_style = Style::fg(Rgba::rgb(0.74, 0.64, 1.0)).with_bg(Rgba::new(0.1, 0.08, 0.2, 0.86));
    let edge_style =
        Style::fg(Rgba::rgb(0.38, 0.86, 1.0)).with_bg(Rgba::new(0.04, 0.08, 0.14, 0.68));
    write_text(&mut layer, x, y, "graph TD", edge_style);
    write_text(&mut layer, x, y + 1, "[PRD] --> [Layer]", box_style);
    write_text(&mut layer, x, y + 2, "[Layer] --> [Demo]", box_style);
    write_text(&mut layer, x, y + 3, "[Demo] --> [Verify]", box_style);
    write_text(&mut layer, x + diagram_width, y + 2, "CLIPPED", box_style);

    layer
}

fn hud_overlay_layer(width: u32, height: u32) -> CellLayer {
    let mut layer = CellLayer::new(width as u16, height as u16)
        .with_blend_mode(BlendMode::Add)
        .with_opacity(0.55);
    let hud_style = Style::fg(Rgba::rgb(1.0, 0.88, 0.3)).with_bg(Rgba::new(0.13, 0.1, 0.02, 0.72));
    let marker_style = Style::fg(Rgba::rgb(1.0, 0.7, 0.0));
    let hud = "HUD PASS";
    let x = width.saturating_sub(opentui::unicode::text_width(hud) + 3);

    write_text(&mut layer, x, 1, hud, hud_style);
    set_cell(
        &mut layer,
        width.saturating_sub(3),
        height.saturating_sub(3),
        '*',
        marker_style,
    );
    layer
}

fn fill_rect(
    layer: &mut CellLayer,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    ch: char,
    style: Style,
) {
    for row in y..y.saturating_add(height) {
        for col in x..x.saturating_add(width) {
            set_cell(layer, col, row, ch, style);
        }
    }
}

fn write_text(layer: &mut CellLayer, x: u32, y: u32, text: &str, style: Style) {
    for (offset, ch) in text.chars().enumerate() {
        set_cell(layer, x + offset as u32, y, ch, style);
    }
}

fn set_cell(layer: &mut CellLayer, x: u32, y: u32, ch: char, style: Style) {
    let _ = layer.set_cell(x as u16, y as u16, Cell::new(ch, style));
}

fn preview_line(cells: &[Cell], width: u32) -> String {
    let start = width as usize;
    cells
        .iter()
        .skip(start)
        .take(width.min(64) as usize)
        .map(|cell| cell.content.as_char().unwrap_or(' '))
        .collect::<String>()
        .trim_end()
        .to_string()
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
        let stack = build_stack(width, height);
        let b = renderer.buffer();
        b.clear(Rgba::rgb(0.02, 0.03, 0.06));
        stack.composite_to_buffer(b);
        let footer_y = height.saturating_sub(1);
        if footer_y < height && width > 0 {
            b.draw_text(
                2,
                footer_y,
                "Press any key to exit",
                Style::fg(Rgba::rgb(0.55, 0.6, 0.66)),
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

    // Lock the two canonical surface sizes (compact + wide) plus the configured
    // size, capturing per-size proofs (full-alpha base vs partial-alpha layers).
    let mut size_summaries = Vec::new();
    for &(w, h) in SIZES {
        let proof = render_diorama(w, h);
        size_summaries.push(format!(
            "{}x{} layers=3 scissor=on non_empty={} preview=\"{}\"",
            w, h, proof.non_empty_cells, proof.preview
        ));
    }

    // Overlap samples come from the configured size so they track the buffer.
    let overlap_samples = overlap_samples_at(width, height);

    // Composite into the config-sized buffer for cell metrics.
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        let stack = build_stack(width, height);
        buffer.clear(Rgba::rgb(0.02, 0.03, 0.06));
        stack.composite_to_buffer(&mut buffer);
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
            1,
            5.min(height.saturating_sub(1)),
            7.min(height.saturating_sub(1)),
        ],
    );

    let metrics = DioramaRenderMetrics {
        size_summaries,
        overlap_samples,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"size_summaries\": {},\n  \"overlap_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.size_summaries),
            json_string_array(&metrics.overlap_samples),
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

//! Demo 45: Live State — HAST document + reactive re-render.
//!
//! Renders a HAST document tree via the library `HastRenderer`, then drives a
//! status line from a `ReactiveState<usize>` bound to a fixed screen region.
//! Each tick mutates the state, which marks its bound `DirtyRegion` dirty; the
//! loop drains that region with `take_dirty()` and repaints *only* it, leaving
//! the renderer's buffer diff to compute the cell-level changes. This is the
//! T-003 (HAST) + T-004 (`LiveState`) integration surface.
//!
//! Interactive: press any key to tick the counter; `q` to exit.
//! Run with: cargo run --example `45_live_state`

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{
    DirtyRegion, HastNode, HastRenderer, OptimizedBuffer, ReactiveState, Renderer, Rgba, Style,
};
use std::cell::RefCell;
use std::env;
use std::io;
use std::rc::Rc;
use std::time::Duration;

const HELP_TEXT: &str = "45_live_state - HAST document + reactive re-render demo

USAGE:
    45_live_state [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Number of reactive ticks to drive (default: 1)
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

const BG: &str = "#0D1117";
const STATUS_FG: &str = "#4ECDC4";

/// Build the canonical HAST document tree via the library node constructors.
fn demo_document() -> HastNode {
    HastNode::root(vec![
        HastNode::heading(1, vec![HastNode::text("Live State")]),
        HastNode::paragraph(vec![
            HastNode::text("A "),
            HastNode::emphasis(vec![HastNode::text("ReactiveState")]),
            HastNode::text(" drives the status line below; each change repaints"),
        ]),
        HastNode::paragraph(vec![HastNode::text(
            "only its bound region, and the buffer diff does the rest.",
        )]),
    ])
}

/// Walk the tree collecting node kinds in render order (regression metric).
fn collect_kinds(node: &HastNode, out: &mut Vec<String>) {
    let kind = match node {
        HastNode::Root(_) => "Root",
        HastNode::Heading { .. } => "Heading",
        HastNode::Paragraph(_) => "Paragraph",
        HastNode::Code { .. } => "Code",
        HastNode::Emphasis(_) => "Emphasis",
        HastNode::Text(_) => "Text",
        HastNode::Span { .. } => "Span",
    };
    out.push(kind.to_string());
    match node {
        HastNode::Root(children)
        | HastNode::Paragraph(children)
        | HastNode::Emphasis(children)
        | HastNode::Heading { children, .. } => {
            for child in children {
                collect_kinds(child, out);
            }
        }
        HastNode::Code { .. } | HastNode::Text(_) | HastNode::Span { .. } => {}
    }
}

/// The screen region the reactive status line owns.
fn status_region(width: u32, height: u32) -> DirtyRegion {
    DirtyRegion::new(0, height.saturating_sub(2), width, 1)
}

/// Repaint a single region with the current counter value.
fn paint_status(buffer: &mut OptimizedBuffer, region: &DirtyRegion, count: usize, style: Style) {
    if region.y >= buffer.height() {
        return;
    }
    // Clear the owned region first so stale glyphs from longer prior values
    // cannot bleed through.
    let blanks = " ".repeat(region.width as usize);
    buffer.draw_text(region.x, region.y, &blanks, style);
    let text = format!("ticks: {count}");
    buffer.draw_text(region.x, region.y, &text, style);
}

/// Render the static document into `buffer`, returning the y after it.
fn render_document(buffer: &mut OptimizedBuffer) -> u32 {
    buffer.clear(Rgba::from_hex(BG).unwrap());
    let hast = HastRenderer::new();
    hast.render(buffer, &demo_document(), 0, 0)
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
    let region = status_region(width, height);
    let status_style = Style::fg(Rgba::from_hex(STATUS_FG).unwrap());

    let mut count = ReactiveState::with_bounds(0_usize, region);

    {
        let b = renderer.buffer();
        render_document(b);
        paint_status(b, &region, *count.get(), status_style);
        let footer_y = height.saturating_sub(1);
        if footer_y < height {
            b.draw_text(
                0,
                footer_y,
                "Press any key to tick, q to exit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
            );
        }
    }
    renderer.present()?;

    let mut pump = InputPump::new_private();
    loop {
        for event in pump.poll(Duration::from_millis(50), &mut renderer)? {
            let Event::Key(key) = event.event else {
                continue;
            };
            if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) || key.is_ctrl_c() {
                return Ok(());
            }
            count.update(|c| *c += 1);
            if let Some(dirty) = count.take_dirty() {
                paint_status(renderer.buffer(), &dirty, *count.get(), status_style);
                renderer.present()?;
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let ticks = config.max_frames.unwrap_or(1).max(1);

    let doc = demo_document();
    let mut hast_kinds = Vec::new();
    collect_kinds(&doc, &mut hast_kinds);

    let mut buffer = OptimizedBuffer::new(width, height);
    render_document(&mut buffer);

    let region = status_region(width, height);
    let status_style = Style::fg(Rgba::from_hex(STATUS_FG).unwrap());

    // on_change observations prove the callback fires with the post-update value.
    let observed: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
    let mut count = ReactiveState::with_bounds(0_usize, region);
    let sink = observed.clone();
    count.on_change(move |v| sink.borrow_mut().push(*v));

    let mut reactive_sequence = vec![*count.get()];
    let mut dirty_regions = Vec::new();

    paint_status(&mut buffer, &region, *count.get(), status_style);

    for _ in 0..ticks {
        count.update(|c| *c += 1);
        if let Some(dirty) = count.take_dirty() {
            paint_status(&mut buffer, &dirty, *count.get(), status_style);
            dirty_regions.push(format!(
                "{},{} {}x{}",
                dirty.x, dirty.y, dirty.width, dirty.height
            ));
        }
        reactive_sequence.push(*count.get());
        // After draining, the state is clean until the next mutation.
        debug_assert!(!count.is_dirty());
    }

    let observed_values: Vec<String> = observed.borrow().iter().map(usize::to_string).collect();
    let reactive_values: Vec<String> = reactive_sequence.iter().map(usize::to_string).collect();

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[0, 2.min(height.saturating_sub(1)), height.saturating_sub(2)],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"hast_kinds\": {},\n  \"reactive_sequence\": {},\n  \"on_change_observed\": {},\n  \"dirty_regions\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            ticks,
            width,
            height,
            ticks,
            json_string_array(&hast_kinds),
            json_string_array(&reactive_values),
            json_string_array(&observed_values),
            json_string_array(&dirty_regions),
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

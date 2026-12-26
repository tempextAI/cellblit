//! Demo 47: Scrollbox with Mouse Wheel + Scrollbar — promoted `ScrollView`
//!
//! Demonstrates the promoted [`opentui::ScrollView`] driving a scrollable
//! content region: viewport math, offset clamping, and a proportional vertical
//! scrollbar thumb (`ScrollView::scrollbar_thumb`). Interactive mode scrolls via
//! the mouse wheel or arrow keys; headless mode emits a deterministic JSON
//! snapshot of the scroll geometry across several offsets.
//!
//! Run with: cargo run --example `47_scrollbox_mouse`
//!
//! All `as` casts are safe: terminal dimensions and offsets are bounded.
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode, MouseEventKind};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Rect, Renderer, RendererOptions, Rgba, ScrollView, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "47_scrollbox_mouse - mouse-wheel scrollbox demo

USAGE:
    47_scrollbox_mouse [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

const VIEWPORT_WIDTH: u32 = 50;
const VIEWPORT_HEIGHT: u32 = 12;
const TOTAL_LINES: u32 = 60;
/// Rows scrolled per mouse-wheel notch.
const WHEEL_STEP: i64 = 3;
/// Column where the scrollbar track is drawn (just right of the content).
const SCROLLBAR_X: u32 = VIEWPORT_WIDTH + 1;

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
struct ScrollMetrics {
    visible_ranges: Vec<String>,
    scroll_pcts: Vec<String>,
    scrollbar_thumbs: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Build the [`ScrollView`] geometry: a viewport over `TOTAL_LINES` rows,
/// scrolled to `offset` (clamped to the valid range).
fn scroll_view(offset: u32) -> ScrollView {
    let mut view = ScrollView::new(
        Rect::new(0, 1, VIEWPORT_WIDTH, VIEWPORT_HEIGHT),
        TOTAL_LINES,
    );
    view.set_offset(offset);
    view
}

/// Build the full-height content buffer with line numbers and text.
fn build_content_buffer() -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(VIEWPORT_WIDTH, TOTAL_LINES);
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    for i in 0..TOTAL_LINES {
        let line_num = format!("{:>3}", i + 1);
        buffer.draw_text(0, i, &line_num, Style::fg(Rgba::from_rgb_hex(0x6C6C8A)));
        let content = format!(
            "Line {} — The quick brown fox jumps over the lazy dog",
            i + 1
        );
        buffer.draw_text(5, i, &content, Style::fg(Rgba::from_rgb_hex(0xC9D1D9)));
    }

    buffer
}

/// Copy the visible viewport described by `view` from `content` into `target`,
/// and draw a proportional scrollbar in the [`SCROLLBAR_X`] column. Bounds-guarded
/// so any target size (including 1x1) is safe.
fn render_scroll_view(
    target: &mut OptimizedBuffer,
    content: &OptimizedBuffer,
    view: &ScrollView,
    width: u32,
    height: u32,
) {
    let vp = view.viewport();
    let (start, end) = view.visible_range();

    let title = format!(
        "Scroll offset {} ({}%) lines {}-{}",
        view.scroll_offset(),
        view.scroll_pct(),
        start + 1,
        end
    );
    if vp.y > 0 && vp.y - 1 < height {
        target.draw_text(0, vp.y - 1, &title, Style::fg(Rgba::from_rgb_hex(0xFFE66D)));
    }

    // Content rows.
    for src_row in start..end {
        let Some(dy) = view.content_row_to_screen_y(src_row) else {
            continue;
        };
        if dy >= height {
            break;
        }
        for col in 0..VIEWPORT_WIDTH.min(width) {
            if let Some(cell) = content.get(col, src_row) {
                target.set(col, dy, *cell);
            }
        }
    }

    // Scrollbar track + thumb.
    if SCROLLBAR_X < width {
        let track_fg = Style::fg(Rgba::from_rgb_hex(0x30363D));
        let thumb_fg = Style::fg(Rgba::from_rgb_hex(0x58A6FF));
        for ty in 0..vp.height {
            let y = vp.y + ty;
            if y < height {
                target.draw_text(SCROLLBAR_X, y, "│", track_fg);
            }
        }
        if let Some((thumb_off, thumb_len)) = view.scrollbar_thumb(vp.height) {
            for ty in thumb_off..thumb_off + thumb_len {
                let y = vp.y + ty;
                if y < height {
                    target.draw_text(SCROLLBAR_X, y, "█", thumb_fg);
                }
            }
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
    let options = RendererOptions {
        enable_mouse: true,
        ..RendererOptions::default()
    };
    let mut renderer = Renderer::new_with_options(u32::from(term_w), u32::from(term_h), options)?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let content = build_content_buffer();

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut view = scroll_view(0);

    loop {
        {
            let b = renderer.buffer();
            b.clear(Rgba::from_rgb_hex(0x0D1117));
            render_scroll_view(b, &content, &view, width, height);
            let footer_y = height.saturating_sub(1);
            if footer_y < height {
                b.draw_text(
                    0,
                    footer_y,
                    "wheel / ↑↓ scroll · q quit",
                    Style::fg(Rgba::from_rgb_hex(0x8B949E)),
                );
            }
        }
        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = if n > 0 {
            renderer.filter_input(&buf[..n])
        } else {
            renderer.take_pending_input()
        };
        if input.is_empty() {
            continue;
        }
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            match event {
                Event::Key(key) => match key.code {
                    KeyCode::Up => view.scroll_by(-1),
                    KeyCode::Down => view.scroll_by(1),
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                },
                Event::Mouse(mouse) => match mouse.kind {
                    MouseEventKind::ScrollUp => view.scroll_by(-WHEEL_STEP),
                    MouseEventKind::ScrollDown => view.scroll_by(WHEEL_STEP),
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let content = build_content_buffer();
    let max_offset = scroll_view(0).max_offset();
    // Scenarios: top, mid, last page, and an offset past the end (clamps).
    let scenarios = [0u32, max_offset / 2, max_offset, TOTAL_LINES + 10];

    let mut visible_ranges = Vec::new();
    let mut scroll_pcts = Vec::new();
    let mut scrollbar_thumbs = Vec::new();

    for &requested in &scenarios {
        let view = scroll_view(requested);
        let (start, end) = view.visible_range();
        visible_ranges.push(format!("{}-{}", start + 1, end));
        scroll_pcts.push(format!("{}%", view.scroll_pct()));
        let thumb = view
            .scrollbar_thumb(VIEWPORT_HEIGHT)
            .map_or_else(|| "none".to_string(), |(o, l)| format!("off={o} len={l}"));
        scrollbar_thumbs.push(thumb);
    }

    for _ in 0..frames {
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));
        render_scroll_view(&mut buffer, &content, &scroll_view(0), width, height);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[0, 1, 6.min(height.saturating_sub(1))]);

    let metrics = ScrollMetrics {
        visible_ranges,
        scroll_pcts,
        scrollbar_thumbs,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"visible_ranges\": {},\n  \"scroll_pcts\": {},\n  \"scrollbar_thumbs\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.visible_ranges),
            json_string_array(&metrics.scroll_pcts),
            json_string_array(&metrics.scrollbar_thumbs),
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

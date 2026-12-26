//! Demo 32: Sticky Scroll Demo — Fixed Headers in Scrollable Region
//!
//! Demonstrates a scrollable content region with a fixed header
//! that remains visible during scrolling. Uses viewport math to
//! split the display into a fixed header zone and scrollable body.
//!
//! Run with: cargo run --example `32_sticky_scroll`

// All `as` casts safe: terminal-row indices and scroll percentages are bounded.
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Rect, Renderer, Rgba, ScrollView, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "32_sticky_scroll - fixed-header scroll demo

USAGE:
    32_sticky_scroll [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

const VP_WIDTH: u32 = 60;
const VP_HEIGHT: u32 = 14;
const HEADER_LINES: u32 = 2;
const TOTAL_BODY_LINES: u32 = 40;

const HEADERS: [&str; 4] = [
    "  ID  ",
    "  Name             ",
    "  Department     ",
    "  Status  ",
];

const NAMES: [&str; 40] = [
    "Alice Johnson",
    "Bob Smith",
    "Carol Williams",
    "Dave Brown",
    "Eve Davis",
    "Casey Morgan",
    "Grace Wilson",
    "Hank Moore",
    "Ivy Taylor",
    "Jack Anderson",
    "Kate Thomas",
    "Leo Jackson",
    "Maria Garcia",
    "Nick Robinson",
    "Olivia Lee",
    "Paul Walker",
    "Quinn Harris",
    "Rachel Clark",
    "Sam Lewis",
    "Tina Young",
    "Uma Patel",
    "Victor Hall",
    "Wendy Allen",
    "Xander King",
    "Yara Scott",
    "Zack Green",
    "Abby Baker",
    "Ben Carter",
    "Clara Evans",
    "Dan Foster",
    "Ella Gray",
    "Finn Hughes",
    "Gina Ingram",
    "Hugo Jones",
    "Iris Klein",
    "Jake Long",
    "Kara Mills",
    "Liam Nash",
    "Maya Ortiz",
    "Noah Price",
];

const DEPARTMENTS: [&str; 40] = [
    "Engineering",
    "Design",
    "Management",
    "Engineering",
    "Research",
    "Engineering",
    "Design",
    "Management",
    "Research",
    "Engineering",
    "Design",
    "Engineering",
    "Engineering",
    "Design",
    "Research",
    "Management",
    "Engineering",
    "Design",
    "Research",
    "Engineering",
    "Management",
    "Design",
    "Engineering",
    "Research",
    "Design",
    "Engineering",
    "Management",
    "Research",
    "Engineering",
    "Design",
    "Research",
    "Engineering",
    "Design",
    "Management",
    "Engineering",
    "Research",
    "Design",
    "Engineering",
    "Management",
    "Research",
];

const STATUSES: [&str; 40] = [
    "Active", "Active", "Away", "Active", "Inactive", "Active", "Active", "Active", "Active",
    "Active", "Active", "Away", "Active", "Active", "Active", "Active", "Active", "Inactive",
    "Active", "Active", "Away", "Active", "Active", "Active", "Active", "Active", "Active",
    "Active", "Inactive", "Active", "Active", "Active", "Active", "Away", "Active", "Active",
    "Active", "Active", "Active", "Active",
];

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
struct StickyRenderMetrics {
    stuck_headers: Vec<String>,
    visible_ranges: Vec<String>,
    scroll_pcts: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Build the promoted [`ScrollView`] that drives this demo's viewport math:
/// a VP-sized region with `HEADER_LINES` sticky rows over `TOTAL_BODY_LINES`
/// scrollable rows, scrolled to `scroll_pos` (clamped to the valid range).
fn scroll_view(scroll_pos: u32) -> ScrollView {
    let mut view = ScrollView::new(Rect::new(0, 0, VP_WIDTH, VP_HEIGHT), TOTAL_BODY_LINES)
        .with_sticky_header(HEADER_LINES);
    view.set_offset(scroll_pos);
    view
}

/// Render the sticky header + scrollable body described by `view` into `target`.
/// `target` is the demo's own VP-sized buffer; writes are bounds-guarded by the
/// renderer so any buffer size is safe.
fn render_sticky(target: &mut OptimizedBuffer, view: &ScrollView) {
    let scroll_pos = view.scroll_offset();
    let (_, visible_end) = view.visible_range();

    let header_style = Style::fg(Rgba::from_rgb_hex(0x0D1117));
    let header_bg = Rgba::from_rgb_hex(0xFFE66D);
    let body_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let alt_style = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let border_style = Style::fg(Rgba::from_rgb_hex(0x484F58));

    target.clear(Rgba::from_rgb_hex(0x0D1117));

    // Header background
    for col in 0..VP_WIDTH {
        target.draw_text(col, 0, " ", Style::fg(header_bg));
        target.draw_text(col, 1, " ", Style::fg(header_bg));
    }

    // Title row
    target.draw_text(2, 0, "Sticky Header — Personnel Directory", header_style);

    // Column header row
    let mut col_x = 1u32;
    for hdr in HEADERS {
        target.draw_text(col_x, 1, hdr, Style::fg(header_bg).with_bold());
        target.draw_text(col_x, 1, hdr, header_style.with_bold());
        col_x += hdr.len() as u32 + 1;
    }

    // Separator under header
    for col in 0..VP_WIDTH {
        target.draw_text(col, HEADER_LINES, "━", border_style);
    }

    // Scrollable body
    for i in scroll_pos..visible_end {
        let body_row = HEADER_LINES + 1 + (i - scroll_pos);
        let idx = i as usize;
        let style = if idx.is_multiple_of(2) {
            body_style
        } else {
            alt_style
        };

        let row_text = format!(
            "  {:>3}  {:<18}  {:<16}  {:<8}",
            idx + 1,
            NAMES[idx],
            DEPARTMENTS[idx],
            STATUSES[idx]
        );
        target.draw_text(1, body_row, &row_text, style);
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

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut view = scroll_view(0);

    // The demo renders into its own VP-sized buffer; blit it into the terminal.
    let mut panel = OptimizedBuffer::new(VP_WIDTH, VP_HEIGHT);

    loop {
        render_sticky(&mut panel, &view);
        {
            let b = renderer.buffer();
            b.clear(Rgba::from_rgb_hex(0x0D1117));
            for y in 0..VP_HEIGHT.min(height) {
                for x in 0..VP_WIDTH.min(width) {
                    if let Some(cell) = panel.get(x, y) {
                        b.set(x, y, *cell);
                    }
                }
            }
            let footer_y = height.saturating_sub(1);
            if footer_y < height && footer_y >= VP_HEIGHT {
                b.draw_text(
                    0,
                    footer_y,
                    "↑/↓ scroll · q quit",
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
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Up => view.scroll_by(-1),
                    KeyCode::Down => view.scroll_by(1),
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Scenarios: top (no scroll), shallow, mid, deep, and last page.
    let scenarios = [0u32, 5, 15, 28, scroll_view(0).max_offset()];
    let mut stuck_headers = Vec::new();
    let mut visible_ranges = Vec::new();
    let mut scroll_pcts = Vec::new();

    for &requested in &scenarios {
        let view = scroll_view(requested);
        let pos = view.scroll_offset();
        let (_, visible_end) = view.visible_range();
        // The header (rows 0-1) is always stuck; report its column-header text.
        stuck_headers.push(HEADERS.join("|"));
        visible_ranges.push(format!("{}-{}", pos + 1, visible_end));
        scroll_pcts.push(format!("{}%", view.scroll_pct()));
    }

    // Render the demo's VP panel at offset 0 into a config-sized buffer.
    let mut panel = OptimizedBuffer::new(VP_WIDTH, VP_HEIGHT);
    render_sticky(&mut panel, &scroll_view(0));

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));
        for y in 0..VP_HEIGHT.min(height) {
            for x in 0..VP_WIDTH.min(width) {
                if let Some(cell) = panel.get(x, y) {
                    buffer.set(x, y, *cell);
                }
            }
        }
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[0, 1, 3.min(height.saturating_sub(1))]);

    let metrics = StickyRenderMetrics {
        stuck_headers,
        visible_ranges,
        scroll_pcts,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"stuck_headers\": {},\n  \"visible_ranges\": {},\n  \"scroll_pcts\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.stuck_headers),
            json_string_array(&metrics.visible_ranges),
            json_string_array(&metrics.scroll_pcts),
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

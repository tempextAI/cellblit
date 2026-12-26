//! Demo 60: Full Unicode — Complex Graphemes Everywhere
//!
//! Ports the upstream `full-unicode-demo.ts`: the background is filled with a
//! repeating pattern of complex graphemes (emoji with skin-tone modifiers, ZWJ
//! family sequences, flag pairs, combining marks, CJK, and fullwidth forms),
//! with two boxes layered above it. Interactive mode lets you drag the boxes
//! with the mouse; headless mode reports grapheme-cluster counts and display
//! widths so cluster segmentation and width handling stay regression-locked.
//!
//! Run with: cargo run --example `60_full_unicode`

// Terminal coordinates are bounded; drag math clamps before casting back.
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{MouseButton, MouseEventKind, enable_raw_mode, terminal_size};
use opentui::unicode::{display_width, grapheme_indices, graphemes};
use opentui::{OptimizedBuffer, Renderer, RendererOptions, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "60_full_unicode - complex grapheme background demo

USAGE:
    60_full_unicode [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Grapheme stress lines from the upstream demo: emoji with modifiers,
/// ZWJ sequences, flags, combining marks, Devanagari, CJK, fullwidth,
/// mathematical alphanumerics, and vulgar fractions.
const GRAPHEME_LINES: [&str; 4] = [
    "\u{2705} \u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}  \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}  \u{1F3F3}\u{FE0F}\u{200D}\u{1F308}  \u{1F1FA}\u{1F1F8}  \u{1F1E9}\u{1F1EA}  \u{1F1EF}\u{1F1F5}  \u{1F1EE}\u{1F1F3}",
    "a\u{310}e\u{301}o\u{308}\u{332}  Z\u{351}\u{36B}\u{343}a\u{6DF}l\u{35C}g\u{309}o\u{342}  \u{915}\u{94D}\u{200D}\u{937}",
    "\u{645}\u{631}\u{62D}\u{628}\u{627}  \u{3053}\u{3093}\u{306B}\u{3061}\u{306F}  \u{4E16}\u{754C}  \u{FF28}\u{FF25}\u{FF2C}\u{FF2C}\u{FF2F}",
    "\u{1D518}\u{1D52B}\u{1D526}\u{1D520}\u{1D52C}\u{1D521}\u{1D522}  \u{BD} \u{215E} \u{2153}",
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

/// A movable box layered above the grapheme background.
#[derive(Clone, Copy, Debug)]
struct DemoBox {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    bg: Rgba,
}

impl DemoBox {
    const fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Starting positions match the first two upstream boxes.
const fn demo_boxes() -> [DemoBox; 2] {
    [
        DemoBox {
            x: 6,
            y: 4,
            w: 30,
            h: 6,
            bg: Rgba::from_rgb_hex(0x2060C0),
        },
        DemoBox {
            x: 24,
            y: 10,
            w: 28,
            h: 6,
            bg: Rgba::from_rgb_hex(0xC06080),
        },
    ]
}

/// Cut `text` at a grapheme-cluster boundary so its display width fits
/// within `max_cols` terminal columns.
fn truncate_to_width(text: &str, max_cols: u32) -> &str {
    let mut cols = 0u32;
    let mut end = 0usize;
    for (idx, cluster) in grapheme_indices(text) {
        let w = display_width(cluster) as u32;
        if cols + w > max_cols {
            break;
        }
        cols += w;
        end = idx + cluster.len();
    }
    &text[..end]
}

/// Fill the background with repeating grapheme lines, then layer the boxes.
fn render_scene(target: &mut OptimizedBuffer, width: u32, height: u32, boxes: &[DemoBox]) {
    target.clear(Rgba::from_rgb_hex(0x001122));

    // Background: every row repeats one of the grapheme stress lines.
    let bg_style = Style::fg(Rgba::from_rgb_hex(0xDCDCDC));
    for y in 0..height {
        let line = GRAPHEME_LINES[y as usize % GRAPHEME_LINES.len()];
        let visible = truncate_to_width(line, width.saturating_sub(2));
        target.draw_text(2, y, visible, bg_style);
    }

    // Boxes: filled panels holding the same grapheme lines, clipped by width.
    let box_text = Style::fg(Rgba::from_rgb_hex(0xFFFFFF));
    for b in boxes {
        target.fill_rect(b.x, b.y, b.w, b.h, b.bg);
        for (row, line) in GRAPHEME_LINES.iter().enumerate() {
            let row = row as u32;
            if row + 1 >= b.h {
                break;
            }
            let visible = truncate_to_width(line, b.w.saturating_sub(2));
            target.draw_text(b.x + 1, b.y + 1 + row, visible, box_text.with_bg(b.bg));
        }
    }

    // Hint line overdraws the top background row.
    let hint_style = Style::fg(Rgba::from_rgb_hex(0xAAFFAA)).with_bold();
    target.draw_text(
        2,
        0,
        "Full Unicode: drag boxes with the mouse, q quits",
        hint_style,
    );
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
    let mut boxes = demo_boxes();
    // Active drag: (box index, pointer offset from the box origin).
    let mut drag: Option<(usize, i64, i64)> = None;

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        {
            let b = renderer.buffer();
            render_scene(b, width, height, &boxes);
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
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                },
                Event::Mouse(mouse) => match mouse.kind {
                    MouseEventKind::Press if mouse.button == MouseButton::Left => {
                        // Topmost box wins: scan back-to-front.
                        drag = boxes
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|(_, b)| b.contains(mouse.x, mouse.y))
                            .map(|(idx, b)| {
                                (
                                    idx,
                                    i64::from(mouse.x) - i64::from(b.x),
                                    i64::from(mouse.y) - i64::from(b.y),
                                )
                            });
                    }
                    MouseEventKind::Move => {
                        if let Some((idx, dx, dy)) = drag {
                            let b = &mut boxes[idx];
                            let max_x = i64::from(width.saturating_sub(b.w));
                            let max_y = i64::from(height.saturating_sub(b.h));
                            b.x = (i64::from(mouse.x) - dx).clamp(0, max_x) as u32;
                            b.y = (i64::from(mouse.y) - dy).clamp(0, max_y) as u32;
                        }
                    }
                    MouseEventKind::Release => drag = None,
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
    let frames = config.max_frames.unwrap_or(1).max(1);

    let boxes = demo_boxes();
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height, &boxes);
    }

    // Per-line clustering and width metrics: these lock in grapheme
    // segmentation (ZWJ, modifiers, combining marks) and display width.
    let grapheme_line_metrics: Vec<String> = GRAPHEME_LINES
        .iter()
        .map(|line| {
            format!(
                "graphemes={} width={} bytes={}",
                graphemes(line).count(),
                display_width(line),
                line.len()
            )
        })
        .collect();

    // Width-aware truncation must never split a cluster.
    let truncation_samples: Vec<String> = [10u32, 16, 24]
        .iter()
        .map(|&cols| {
            let kept = truncate_to_width(GRAPHEME_LINES[0], cols);
            format!(
                "cols={cols} kept_graphemes={} kept_width={}",
                graphemes(kept).count(),
                display_width(kept)
            )
        })
        .collect();

    let box_positions: Vec<String> = boxes
        .iter()
        .map(|b| format!("{},{} {}x{}", b.x, b.y, b.w, b.h))
        .collect();

    // Cell content census: wide clusters must produce grapheme heads with
    // continuation cells behind them.
    let mut char_cells = 0usize;
    let mut grapheme_cells = 0usize;
    let mut continuation_cells = 0usize;
    for (_, _, cell) in buffer.iter_cells() {
        match cell.content {
            CellContent::Char(_) => char_cells += 1,
            CellContent::Grapheme(_) => grapheme_cells += 1,
            CellContent::Continuation => continuation_cells += 1,
            CellContent::Empty => {}
        }
    }
    let non_space_cells = char_cells + grapheme_cells;

    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            5.min(height.saturating_sub(1)),
            11.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"grapheme_line_metrics\": {},\n  \"truncation_samples\": {},\n  \"box_positions\": {},\n  \"char_cells\": {},\n  \"grapheme_cells\": {},\n  \"continuation_cells\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&grapheme_line_metrics),
            json_string_array(&truncation_samples),
            json_string_array(&box_positions),
            char_cells,
            grapheme_cells,
            continuation_cells,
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

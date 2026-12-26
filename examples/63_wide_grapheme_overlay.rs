//! Demo 63: Wide Grapheme Overlay
//!
//! Ports the upstream `wide-grapheme-overlay-demo.ts`: a background filled
//! with wide graphemes (CJK text, emoji), two semi-transparent boxes layered
//! on top, and a dimming scrim toggled with 'd'. Overlay edges cut through
//! wide characters, which exercises the crate's grapheme-width handling.
//! In interactive mode the boxes are draggable with the mouse.
//!
//! Run with: cargo run --example `63_wide_grapheme_overlay`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode};
use opentui::terminal::{MouseButton, MouseEventKind, enable_raw_mode, terminal_size};
use opentui::{GraphemePool, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "63_wide_grapheme_overlay - overlays over wide graphemes demo

USAGE:
    63_wide_grapheme_overlay [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Rows reserved at the top for the header line.
const HEADER_HEIGHT: u32 = 2;

/// Background lines repeated down the screen, taken from the upstream demo.
/// A mix of CJK (width-2 chars), emoji, ZWJ sequences, and full-width Latin.
const GRAPHEME_LINES: [&str; 6] = [
    "東京都  北京市  서울시  大阪府  名古屋  横浜市  上海市",
    "👨‍👩‍👧‍👦  👩🏽‍💻  🏳️‍🌈  🇺🇸  🇩🇪  🇯🇵  🇮🇳  家族  絵文字  🎉🎊🎈",
    "こんにちは世界  你好世界  안녕하세요  สวัสดี  مرحبا",
    "漢字テスト  中文测试  한국어  日本語  繁體中文  简体中文",
    "🚀 Full-width: ＡＢＣＤＥＦ  Half: abcdef  ½ ⅞ ⅓",
    "混合テキスト mixed text with 漢字 and emoji 🎯",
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

/// A semi-transparent box layered over the grapheme background.
#[derive(Clone, Copy, Debug)]
struct OverlayBox {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    color: Rgba,
    label: &'static str,
}

impl OverlayBox {
    const fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// The two overlay boxes at their fixed starting positions.
const fn starting_boxes() -> [OverlayBox; 2] {
    [
        OverlayBox {
            x: 4,
            y: 3,
            w: 25,
            h: 8,
            color: Rgba::from_rgb_hex(0x40B0FF).with_alpha(0.5),
            label: "50%",
        },
        OverlayBox {
            x: 30,
            y: 9,
            w: 25,
            h: 8,
            color: Rgba::from_rgb_hex(0xFF6B81).with_alpha(0.75),
            label: "75%",
        },
    ]
}

/// Draw the full scene: header, grapheme background, optional scrim, boxes.
fn render_scene(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    width: u32,
    height: u32,
    boxes: &[OverlayBox],
    scrim_on: bool,
) {
    buffer.clear(Rgba::from_rgb_hex(0x0A0E14));

    // Header line.
    let header = if scrim_on {
        "Wide Grapheme Overlay | d: hide scrim | drag boxes | q: quit"
    } else {
        "Wide Grapheme Overlay | d: show scrim | drag boxes | q: quit"
    };
    buffer.draw_text(
        2,
        0,
        header,
        Style::fg(Rgba::from_rgb_hex(0x00D4AA)).with_bold(),
    );

    // Background: repeat the wide-grapheme lines below the header. Drawn
    // through the pool so multi-codepoint clusters stay resolvable.
    let bg_fg = Style::fg(Rgba::from_rgb_hex(0xDCDCDC));
    for y in HEADER_HEIGHT..height {
        let line = GRAPHEME_LINES[((y - HEADER_HEIGHT) as usize) % GRAPHEME_LINES.len()];
        buffer.draw_text_with_pool(pool, 2, y, line, bg_fg);
    }

    // Dimming scrim over the background area (matches upstream's black at
    // alpha 150/255). The blend keeps the glyphs and darkens their colors.
    if scrim_on {
        buffer.fill_rect(
            0,
            HEADER_HEIGHT,
            width,
            height.saturating_sub(HEADER_HEIGHT),
            Rgba::from_rgb_hex(0x000000).with_alpha(0.588),
        );
    }

    // Semi-transparent boxes with a centered alpha label. Their edges land
    // mid-glyph on the wide characters underneath.
    for overlay in boxes {
        buffer.fill_rect(overlay.x, overlay.y, overlay.w, overlay.h, overlay.color);
        let label_len = overlay.label.len() as u32;
        let cx = overlay.x + (overlay.w / 2).saturating_sub(label_len / 2);
        let cy = overlay.y + overlay.h / 2;
        buffer.draw_text(cx, cy, overlay.label, Style::fg(Rgba::WHITE));
    }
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
    let mut input_buffer = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    let mut boxes = starting_boxes().to_vec();
    let mut scrim_on = false;
    // Index of the grabbed box plus the grab point offset inside it.
    let mut drag: Option<(usize, u32, u32)> = None;

    loop {
        {
            let (buffer, pool) = renderer.buffer_with_pool();
            render_scene(buffer, pool, width, height, &boxes, scrim_on);
        }
        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = renderer.ingest(&buf[..n]);
        if input.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(16));
            continue;
        }

        for event in input_buffer.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    if key.code == KeyCode::Char('q') || key.is_ctrl_c() {
                        return Ok(());
                    }
                    if key.code == KeyCode::Char('d') {
                        scrim_on = !scrim_on;
                    }
                }
                Event::Mouse(mouse) => match mouse.kind {
                    MouseEventKind::Press if mouse.button == MouseButton::Left => {
                        // Grab the topmost (last-drawn) box under the cursor.
                        drag = boxes
                            .iter()
                            .rposition(|b| b.contains(mouse.x, mouse.y))
                            .map(|idx| (idx, mouse.x - boxes[idx].x, mouse.y - boxes[idx].y));
                    }
                    MouseEventKind::Move => {
                        if let Some((idx, dx, dy)) = drag {
                            let overlay = &mut boxes[idx];
                            let max_x = width.saturating_sub(overlay.w);
                            let max_y = height.saturating_sub(overlay.h);
                            overlay.x = mouse.x.saturating_sub(dx).min(max_x);
                            overlay.y = mouse.y.saturating_sub(dy).clamp(HEADER_HEIGHT, max_y);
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
    let (w, h) = config.headless_size;
    let width = u32::from(w);
    let height = u32::from(h);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Fixed box positions and the scrim forced on: fully deterministic.
    let boxes = starting_boxes();
    let scrim_on = true;

    let mut buffer = OptimizedBuffer::new(width, height);
    let mut pool = GraphemePool::new();
    for _ in 0..frames {
        render_scene(&mut buffer, &mut pool, width, height, &boxes, scrim_on);
    }

    // Grapheme-width accounting across the finished frame.
    let mut wide_cells = 0usize;
    let mut continuation_cells = 0usize;
    let mut grapheme_cells = 0usize;
    let mut non_space_cells = 0usize;
    for (_, _, cell) in buffer.iter_cells() {
        match cell.content {
            CellContent::Continuation => continuation_cells += 1,
            CellContent::Empty => {}
            _ => non_space_cells += 1,
        }
        if cell.content.display_width() == 2 {
            wide_cells += 1;
        }
        if cell.content.is_grapheme() {
            grapheme_cells += 1;
        }
    }

    // Cell samples along the top edge of each box, where the overlay cuts
    // through wide background characters.
    let box_edge_samples = [(4u32, 3u32), (16, 3), (28, 3), (30, 9), (42, 9), (54, 9)]
        .iter()
        .filter_map(|(x, y)| {
            buffer.get(*x, *y).map(|cell| {
                format!(
                    "{},{}:{}|fg={}|bg={}",
                    x,
                    y,
                    cell.content.as_char().unwrap_or(' '),
                    cell.fg,
                    cell.bg
                )
            })
        })
        .collect::<Vec<_>>();
    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            2.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
            10.min(height.saturating_sub(1)),
            13.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"scrim_on\": {},\n  \"boxes\": [{}],\n  \"wide_cells\": {},\n  \"continuation_cells\": {},\n  \"grapheme_cells\": {},\n  \"non_space_cells\": {},\n  \"box_edge_samples\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            scrim_on,
            boxes
                .iter()
                .map(|b| format!(
                    "{{\"x\": {}, \"y\": {}, \"w\": {}, \"h\": {}, \"label\": \"{}\"}}",
                    b.x, b.y, b.w, b.h, b.label
                ))
                .collect::<Vec<_>>()
                .join(", "),
            wide_cells,
            continuation_cells,
            grapheme_cells,
            non_space_cells,
            json_string_array(&box_edge_samples),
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
                out.push(
                    buffer
                        .get(x, row)
                        .and_then(|cell| cell.content.as_char())
                        .unwrap_or(' '),
                );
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
    Ok((
        w.parse::<u16>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?
            .max(1),
        h.parse::<u16>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?
            .max(1),
    ))
}

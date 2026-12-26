//! Demo 72: Static Sprite — Placement, Scaling, and Transparency
//!
//! Procedural equivalent of the upstream `static-sprite-demo.ts` (static
//! sprite rendering). Upstream loads a PNG sprite sheet and shows one
//! static sprite; here several sprites — a heart, a gem, and a tree — are
//! decoded from character art in code and placed at different positions
//! and scales. The heart is drawn at 1x, 2x, and 3x using nearest-neighbor
//! scaling, and transparent pixels leave the dotted background visible.
//!
//! Run with: cargo run --example `72_static_sprite`

// Terminal coordinates stay small; all casts are bounded.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use cellblit as opentui;
use opentui::buffer::PixelBuffer;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "72_static_sprite - static sprite placement and scaling demo

USAGE:
    72_static_sprite [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Alpha at or above this is treated as opaque when blitting.
const ALPHA_OPAQUE: f32 = 0.5;

/// 8x8 heart. '.' pixels are transparent; letters map to palette colors.
const HEART_ART: [&str; 8] = [
    ".RR..RR.", "RWWRRRRR", "RWRRRRRR", "RRRRRRRR", ".RRRRRR.", "..RRRR..", "...RR...", "........",
];

/// 8x8 faceted gem.
const GEM_ART: [&str; 8] = [
    "...LL...", "..LCCD..", ".LCCCCD.", "LCCCCCCD", ".DCCCCD.", "..DCCD..", "...DD...", "........",
];

/// 8x8 tree with trunk.
const TREE_ART: [&str; 8] = [
    "...GG...", "..GGGG..", ".GGGGGG.", "GGGGGGGG", "...TT...", "...TT...", "...TT...", "........",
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

/// Decode character art into a pixel grid. Characters missing from the
/// palette (the '.' filler) stay transparent.
fn sprite_from_art(rows: &[&str], palette: &[(char, &str)]) -> PixelBuffer {
    let height = rows.len() as u32;
    let width = rows.first().map_or(0, |row| row.len() as u32);
    let mut sprite = PixelBuffer::new(width, height);
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            if let Some((_, hex)) = palette.iter().find(|(key, _)| *key == ch) {
                sprite.set(x as u32, y as u32, Rgba::from_hex(hex).unwrap());
            }
        }
    }
    sprite
}

/// Nearest-neighbor upscale by an integer factor: each source pixel becomes
/// a `factor` x `factor` block, keeping hard pixel edges.
fn scale_nearest(src: &PixelBuffer, factor: u32) -> PixelBuffer {
    let factor = factor.max(1);
    let mut out = PixelBuffer::new(src.width * factor, src.height * factor);
    for y in 0..out.height {
        for x in 0..out.width {
            if let Some(color) = src.get(x / factor, y / factor) {
                out.set(x, y, color);
            }
        }
    }
    out
}

/// Count pixels that would render as opaque.
fn opaque_pixels(sprite: &PixelBuffer) -> usize {
    sprite.pixels.iter().filter(|p| p.a >= ALPHA_OPAQUE).count()
}

/// Linear blend between two colors.
fn lerp_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba::new(
        (b.r - a.r).mul_add(t, a.r),
        (b.g - a.g).mul_add(t, a.g),
        (b.b - a.b).mul_add(t, a.b),
        1.0,
    )
}

/// Blit a pixel grid into the cell buffer using half-block cells: each cell
/// holds two vertical pixels ('▀' foreground = top pixel, background =
/// bottom pixel). Transparent pixels leave the existing cell background
/// visible, and fully transparent cells are skipped so the background
/// pattern shows through untouched. Out-of-bounds writes are clipped.
fn blit_sprite(buffer: &mut OptimizedBuffer, origin_x: u32, origin_y: u32, sprite: &PixelBuffer) {
    let cell_rows = sprite.height.div_ceil(2);
    for cy in 0..cell_rows {
        for cx in 0..sprite.width {
            let top = sprite.get(cx, cy * 2).filter(|c| c.a >= ALPHA_OPAQUE);
            let bottom = sprite.get(cx, cy * 2 + 1).filter(|c| c.a >= ALPHA_OPAQUE);
            let x = origin_x + cx;
            let y = origin_y + cy;
            let Some(under_bg) = buffer.get(x, y).map(|cell| cell.bg) else {
                continue;
            };
            let cell = match (top, bottom) {
                (Some(t), Some(b)) => Cell::new('▀', Style::builder().fg(t).bg(b).build()),
                (Some(t), None) => Cell::new('▀', Style::builder().fg(t).bg(under_bg).build()),
                (None, Some(b)) => Cell::new('▄', Style::builder().fg(b).bg(under_bg).build()),
                (None, None) => continue,
            };
            buffer.set(x, y, cell);
        }
    }
}

/// The demo's sprite placements: name, cell position, and pixel grid.
/// The heart appears at 1x/2x/3x to show nearest-neighbor scaling.
fn placements() -> Vec<(&'static str, u32, u32, PixelBuffer)> {
    let heart = sprite_from_art(&HEART_ART, &[('R', "#D2334F"), ('W', "#FF9DB0")]);
    let gem = sprite_from_art(
        &GEM_ART,
        &[('L', "#9FF3FF"), ('C', "#2EC4E6"), ('D', "#0E7FA6")],
    );
    let tree = sprite_from_art(&TREE_ART, &[('G', "#3FA34D"), ('T', "#8B5A2B")]);
    vec![
        ("heart-1x", 4, 3, heart.clone()),
        ("heart-2x", 16, 3, scale_nearest(&heart, 2)),
        ("heart-3x", 36, 3, scale_nearest(&heart, 3)),
        ("gem-2x", 64, 3, scale_nearest(&gem, 2)),
        ("tree-2x", 64, 13, scale_nearest(&tree, 2)),
    ]
}

/// Fill the buffer with a vertical gradient and a dot grid so sprite
/// transparency is visible: wherever a sprite pixel is transparent, the
/// dots and gradient remain.
fn draw_background(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    let top = Rgba::from_rgb_hex(0x101828);
    let bottom = Rgba::from_rgb_hex(0x1B2A44);
    let dot_fg = Rgba::from_rgb_hex(0x33415E);
    for y in 0..height {
        let t = if height > 1 {
            y as f32 / (height - 1) as f32
        } else {
            0.0
        };
        let bg = lerp_color(top, bottom, t);
        for x in 0..width {
            let ch = if x % 4 == 0 && y % 2 == 0 { '·' } else { ' ' };
            buffer.set(
                x,
                y,
                Cell::new(ch, Style::builder().fg(dot_fg).bg(bg).build()),
            );
        }
    }
}

/// Render the full static scene: background, labeled sprites, and notes.
fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    draw_background(buffer, width, height);
    buffer.draw_text(
        2,
        0,
        "72_static_sprite - placement, scaling, transparency",
        Style::fg(Rgba::from_rgb_hex(0x58A6FF)),
    );

    let label_style = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    for (name, x, y, sprite) in placements() {
        buffer.draw_text(x, y.saturating_sub(1), name, label_style);
        blit_sprite(buffer, x, y, &sprite);
    }

    buffer.draw_text(
        4,
        17,
        "transparent pixels leave the background dots visible",
        label_style,
    );
    buffer.draw_text(2, height.saturating_sub(1), "q quit", label_style);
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
        render_scene(b, width, height);
    }
    renderer.present()?;

    // The scene is static; wait for 'q' (raw mode read blocks ~100 ms max).
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    loop {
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
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            if let Event::Key(key) = event {
                match key.code {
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

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height);
    }

    let placement_list: Vec<String> = placements()
        .iter()
        .map(|(name, x, y, sprite)| format!("{name}@{x},{y} {}x{}px", sprite.width, sprite.height))
        .collect();

    // Opaque-pixel counts prove nearest-neighbor scaling replicates pixels:
    // the 3x heart must hold exactly 9 times the 1x heart's opaque pixels.
    let heart = sprite_from_art(&HEART_ART, &[('R', "#D2334F"), ('W', "#FF9DB0")]);
    let gem = sprite_from_art(
        &GEM_ART,
        &[('L', "#9FF3FF"), ('C', "#2EC4E6"), ('D', "#0E7FA6")],
    );
    let tree = sprite_from_art(&TREE_ART, &[('G', "#3FA34D"), ('T', "#8B5A2B")]);
    let heart_opaque = opaque_pixels(&heart);
    let heart_3x_opaque = opaque_pixels(&scale_nearest(&heart, 3));
    let opaque_counts = vec![
        format!(
            "heart={heart_opaque} heart-3x={heart_3x_opaque} ratio={}",
            heart_3x_opaque / heart_opaque.max(1)
        ),
        format!("gem={}", opaque_pixels(&gem)),
        format!("tree={}", opaque_pixels(&tree)),
    ];

    // Glyph probes: a transparent sprite corner must still show the
    // background dot, while an opaque sprite interior shows a half-block.
    let transparency_samples: Vec<String> = [
        (4u32, 6u32, "heart-1x-corner"),
        (23u32, 6u32, "heart-2x-center"),
        (0u32, 10u32, "open-background"),
    ]
    .iter()
    .map(|(x, y, what)| {
        let glyph = buffer
            .get(*x, *y)
            .and_then(|c| c.content.as_char())
            .unwrap_or(' ');
        format!("{what}@{x},{y} glyph={glyph}")
    })
    .collect();

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            2.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            14.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"placements\": {},\n  \"opaque_counts\": {},\n  \"transparency_samples\": {},\n  \"non_space_cells\": {non_space_cells},\n  \"sample_rows\": {}\n}}",
            json_string_array(&placement_list),
            json_string_array(&opaque_counts),
            json_string_array(&transparency_samples),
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

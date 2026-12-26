//! Demo 71: Sprite Animation — Procedural Atlas Playback
//!
//! Procedural equivalent of the upstream `sprite-animation-demo.ts`
//! (animated sprite sequences). Upstream loads a PNG sprite sheet and plays
//! it through three characters at different frame durations; here the atlas
//! is generated in code — a bouncing disc with a rotating highlight — and
//! three sprite instances play the same atlas at different rates and phase
//! offsets. All motion is driven by a frame counter, never a clock.
//!
//! Run with: cargo run --example `71_sprite_animation`

// Terminal coordinates and atlas math stay small; all casts are bounded.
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

const HELP_TEXT: &str = "71_sprite_animation - procedural sprite atlas playback demo

USAGE:
    71_sprite_animation [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 8)
";

/// Number of frames in the procedural atlas.
const ATLAS_FRAMES: usize = 8;
/// Sprite size in pixels (half-block cells: 2 vertical pixels per cell).
const SPRITE_PX: u32 = 12;
/// Disc radius in pixels.
const RADIUS: f64 = 4.2;
/// Vertical bounce offset per atlas frame, in pixels.
const BOUNCE: [u32; ATLAS_FRAMES] = [0, 1, 2, 3, 3, 2, 1, 0];
/// Cell row where the sprites start (title and labels sit above).
const SPRITE_Y: u32 = 3;
/// Cell row where the status panel starts (sprites are 6 cells tall).
const STATUS_Y: u32 = 10;
/// Alpha at or above this is treated as opaque when blitting.
const ALPHA_OPAQUE: f32 = 0.5;

/// One playing sprite instance: a name, a playback rate, and a phase offset.
/// Mirrors the upstream demo's small/fast, main, and large/slow characters.
struct SpriteSequence {
    name: &'static str,
    /// The sprite advances one atlas frame every this many ticks.
    ticks_per_frame: u64,
    /// Atlas frame the sequence starts on (upstream `goToFrame`).
    start_frame: u64,
    /// Left cell column of the sprite on screen.
    origin_x: u32,
}

const SEQUENCES: [SpriteSequence; 3] = [
    SpriteSequence {
        name: "fast",
        ticks_per_frame: 2,
        start_frame: 3,
        origin_x: 6,
    },
    SpriteSequence {
        name: "main",
        ticks_per_frame: 3,
        start_frame: 0,
        origin_x: 30,
    },
    SpriteSequence {
        name: "slow",
        ticks_per_frame: 6,
        start_frame: 6,
        origin_x: 54,
    },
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

/// Atlas frame the sequence shows at `tick`.
const fn frame_index(seq: &SpriteSequence, tick: u64) -> usize {
    ((seq.start_frame + tick / seq.ticks_per_frame) % ATLAS_FRAMES as u64) as usize
}

/// Draw one atlas frame into a fresh pixel grid: a disc that bounces
/// vertically while a bright highlight wedge rotates 45 degrees per frame.
/// Pixels outside the disc stay transparent.
fn atlas_frame(index: usize) -> PixelBuffer {
    let mut sprite = PixelBuffer::new(SPRITE_PX, SPRITE_PX);
    let bounce = BOUNCE[index % ATLAS_FRAMES];
    let center_x = f64::from(SPRITE_PX) / 2.0 - 0.5;
    let center_y = f64::from(bounce) + 4.0;
    let spoke = index as f64 * std::f64::consts::FRAC_PI_4;
    let body = Rgba::from_rgb_hex(0xE0563C);
    let rim = Rgba::from_rgb_hex(0x8A2F1F);
    let highlight = Rgba::from_rgb_hex(0xFFD75F);

    for py in 0..SPRITE_PX {
        for px in 0..SPRITE_PX {
            let dx = f64::from(px) - center_x;
            let dy = f64::from(py) - center_y;
            let dist = dx.hypot(dy);
            if dist > RADIUS {
                continue;
            }
            // Angular distance from the rotating highlight spoke.
            let delta = (dy.atan2(dx) - spoke).rem_euclid(std::f64::consts::TAU);
            let delta = delta.min(std::f64::consts::TAU - delta);
            let color = if delta < std::f64::consts::FRAC_PI_6 && dist > 1.0 {
                highlight
            } else if dist > RADIUS - 1.2 {
                rim
            } else {
                body
            };
            sprite.set(px, py, color);
        }
    }
    sprite
}

/// Blit a pixel grid into the cell buffer using half-block cells: each cell
/// holds two vertical pixels ('▀' foreground = top pixel, background =
/// bottom pixel). Transparent pixels leave the existing cell background
/// visible. Out-of-bounds writes are clipped.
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

/// Render the full scene for one tick: three sprites playing the shared
/// atlas at different rates, plus a status panel of sequence state.
fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32, tick: u64) {
    let _ = (width, height); // drawing clips at the buffer edges
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    buffer.draw_text(
        2,
        0,
        "71_sprite_animation - procedural atlas playback",
        Style::fg(Rgba::from_rgb_hex(0x58A6FF)),
    );

    let label_style = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    for seq in &SEQUENCES {
        let idx = frame_index(seq, tick);
        buffer.draw_text(seq.origin_x, SPRITE_Y - 1, seq.name, label_style);
        blit_sprite(buffer, seq.origin_x, SPRITE_Y, &atlas_frame(idx));
    }

    // Status panel: atlas frame indices and playback state per sequence.
    let status_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    buffer.draw_text(2, STATUS_Y, &format!("tick={tick}"), status_style);
    for (i, seq) in SEQUENCES.iter().enumerate() {
        let idx = frame_index(seq, tick);
        let line = format!(
            "{:<4} atlas_frame={idx}/{ATLAS_FRAMES} advance=1/{} start={}",
            seq.name, seq.ticks_per_frame, seq.start_frame
        );
        buffer.draw_text(2, STATUS_Y + 1 + i as u32, &line, status_style);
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
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut tick: u64 = 0;

    loop {
        {
            let b = renderer.buffer();
            render_scene(b, width, height, tick);
            b.draw_text(
                2,
                height.saturating_sub(1),
                "q quit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
            );
        }
        renderer.present()?;

        // Raw mode uses VMIN=0/VTIME=1, so this read waits at most ~100 ms;
        // that wait also paces the animation.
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
        tick = tick.wrapping_add(1);
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(8).max(1);

    let mut buffer = OptimizedBuffer::new(width, height);

    // Render every tick, recording each sequence's atlas frame as it plays.
    let mut sequence_states: Vec<String> = Vec::new();
    for tick in 0..frames {
        render_scene(&mut buffer, width, height, tick);
        let states = SEQUENCES
            .iter()
            .map(|seq| format!("{}={}", seq.name, frame_index(seq, tick)))
            .collect::<Vec<_>>()
            .join(" ");
        sequence_states.push(format!("tick={tick} {states}"));
    }

    // Sample the glyph at each sprite's center cell after the final tick.
    let center_row = (SPRITE_Y + SPRITE_PX.div_ceil(2) / 2).min(height.saturating_sub(1));
    let atlas_samples: Vec<String> = SEQUENCES
        .iter()
        .map(|seq| {
            let x = seq.origin_x + SPRITE_PX / 2;
            let glyph = buffer
                .get(x, center_row)
                .and_then(|c| c.content.as_char())
                .unwrap_or(' ');
            format!("{}@{x},{center_row} glyph={glyph}", seq.name)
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
        &[0, center_row, (STATUS_Y + 1).min(height.saturating_sub(1))],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"sequence_states\": {},\n  \"atlas_samples\": {},\n  \"non_space_cells\": {non_space_cells},\n  \"sample_rows\": {}\n}}",
            json_string_array(&sequence_states),
            json_string_array(&atlas_samples),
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

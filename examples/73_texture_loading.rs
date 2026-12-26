//! Demo 73: Texture Loading — Procedural Textures and Sampling Modes
//!
//! Procedural equivalent of the upstream `texture-loading-demo.ts` (loading
//! and displaying textures). Upstream loads PNG textures from disk and maps
//! them onto a cube; here four textures — checkerboard, gradient, value
//! noise from a fixed integer hash, and brick — are generated in code,
//! shown in labeled tiles, and one texture fills two larger preview panels
//! that compare nearest and bilinear sampling when scaling up. A key cycles
//! which texture is previewed.
//!
//! Run with: cargo run --example `73_texture_loading`

// Terminal coordinates and texture math stay small; all casts are bounded.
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

const HELP_TEXT: &str = "73_texture_loading - procedural texture and sampling demo

USAGE:
    73_texture_loading [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Source texture edge length in pixels.
const TEX_SIZE: u32 = 16;
/// Texture display order and names.
const TEXTURE_NAMES: [&str; 4] = ["checker", "gradient", "noise", "brick"];
/// Left cell column of each texture tile.
const TILE_XS: [u32; 4] = [2, 21, 40, 59];
/// Cell row where the tiles start (labels sit one row above).
const TILE_Y: u32 = 3;
/// Cell row where the preview panels start (labels sit one row above).
const PREVIEW_Y: u32 = 13;
/// Preview panel size in pixels (scales the 16x16 source up).
const PREVIEW_PX_W: u32 = 38;
const PREVIEW_PX_H: u32 = 20;
/// Noise lattice spacing in pixels.
const NOISE_CELL: u32 = 4;
/// Alpha at or above this is treated as opaque when blitting.
const ALPHA_OPAQUE: f32 = 0.5;

/// How a scaled-up texture picks colors between texels.
#[derive(Clone, Copy)]
enum SampleMode {
    Nearest,
    Bilinear,
}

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

/// Fixed integer hash for the noise texture. Deterministic across runs;
/// no random number generator is involved.
const fn hash2(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9E37_79B9) ^ y.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    h
}

/// Lattice value in [0, 1] derived from the integer hash.
fn lattice(x: u32, y: u32) -> f32 {
    (hash2(x, y) & 0xFFFF) as f32 / 65535.0
}

/// Smoothstep fade for noise interpolation.
fn fade(t: f32) -> f32 {
    t * t * 2.0f32.mul_add(-t, 3.0)
}

/// Linear blend between two scalars.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    (b - a).mul_add(t, a)
}

/// Linear blend between two colors.
fn lerp_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba::new(lerp(a.r, b.r, t), lerp(a.g, b.g, t), lerp(a.b, b.b, t), 1.0)
}

/// Build one of the four procedural textures by display index.
fn make_texture(kind: usize) -> PixelBuffer {
    match kind % TEXTURE_NAMES.len() {
        0 => checker_texture(),
        1 => gradient_texture(),
        2 => noise_texture(),
        _ => brick_texture(),
    }
}

/// Checkerboard of 4x4-pixel squares.
fn checker_texture() -> PixelBuffer {
    let light = Rgba::from_rgb_hex(0xD8DEE9);
    let dark = Rgba::from_rgb_hex(0x3B4252);
    let mut tex = PixelBuffer::new(TEX_SIZE, TEX_SIZE);
    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let color = if (x / 4 + y / 4) % 2 == 0 {
                light
            } else {
                dark
            };
            tex.set(x, y, color);
        }
    }
    tex
}

/// Diagonal two-color gradient.
fn gradient_texture() -> PixelBuffer {
    let start = Rgba::from_rgb_hex(0x23395B);
    let end = Rgba::from_rgb_hex(0xFFB347);
    let span = (2 * (TEX_SIZE - 1)) as f32;
    let mut tex = PixelBuffer::new(TEX_SIZE, TEX_SIZE);
    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let t = (x + y) as f32 / span;
            tex.set(x, y, lerp_color(start, end, t));
        }
    }
    tex
}

/// Value noise: hash-seeded lattice points every `NOISE_CELL` pixels,
/// smoothly interpolated between — a Perlin-like pattern with no
/// randomness at run time.
fn noise_texture() -> PixelBuffer {
    let dark = Rgba::from_rgb_hex(0x16324F);
    let light = Rgba::from_rgb_hex(0xA8DADC);
    let mut tex = PixelBuffer::new(TEX_SIZE, TEX_SIZE);
    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let gx = x / NOISE_CELL;
            let gy = y / NOISE_CELL;
            let sx = fade((x % NOISE_CELL) as f32 / NOISE_CELL as f32);
            let sy = fade((y % NOISE_CELL) as f32 / NOISE_CELL as f32);
            let top = lerp(lattice(gx, gy), lattice(gx + 1, gy), sx);
            let bottom = lerp(lattice(gx, gy + 1), lattice(gx + 1, gy + 1), sx);
            let value = lerp(top, bottom, sy);
            tex.set(x, y, lerp_color(dark, light, value));
        }
    }
    tex
}

/// Brick courses 4 pixels tall, offset half a brick per row, with mortar
/// lines and a per-brick shade picked by the integer hash.
fn brick_texture() -> PixelBuffer {
    let mortar = Rgba::from_rgb_hex(0xC9C2B8);
    let base = Rgba::from_rgb_hex(0xA63A22);
    let warm = Rgba::from_rgb_hex(0xC2543A);
    let mut tex = PixelBuffer::new(TEX_SIZE, TEX_SIZE);
    for y in 0..TEX_SIZE {
        for x in 0..TEX_SIZE {
            let row = y / 4;
            let offset = if row % 2 == 0 { 0 } else { 4 };
            let shifted = x + offset;
            let color = if y % 4 == 3 || shifted % 8 == 7 {
                mortar
            } else {
                let brick = shifted / 8;
                let t = (hash2(brick, row) & 0xFF) as f32 / 255.0;
                lerp_color(base, warm, t)
            };
            tex.set(x, y, color);
        }
    }
    tex
}

/// Nearest-neighbor sample at normalized coordinates (u, v) in [0, 1).
fn sample_nearest(tex: &PixelBuffer, u: f32, v: f32) -> Rgba {
    let x = ((u * tex.width as f32).floor() as u32).min(tex.width.saturating_sub(1));
    let y = ((v * tex.height as f32).floor() as u32).min(tex.height.saturating_sub(1));
    tex.get(x, y).unwrap_or(Rgba::TRANSPARENT)
}

/// Bilinear sample at normalized coordinates: blends the four texels
/// around the sample point, clamping at the texture edges.
fn sample_bilinear(tex: &PixelBuffer, u: f32, v: f32) -> Rgba {
    let fx = u.mul_add(tex.width as f32, -0.5);
    let fy = v.mul_add(tex.height as f32, -0.5);
    let x0 = fx.floor() as i64;
    let y0 = fy.floor() as i64;
    let tx = fx - fx.floor();
    let ty = fy - fy.floor();
    let texel = |x: i64, y: i64| -> Rgba {
        let cx = x.clamp(0, i64::from(tex.width) - 1) as u32;
        let cy = y.clamp(0, i64::from(tex.height) - 1) as u32;
        tex.get(cx, cy).unwrap_or(Rgba::TRANSPARENT)
    };
    let top = lerp_color(texel(x0, y0), texel(x0 + 1, y0), tx);
    let bottom = lerp_color(texel(x0, y0 + 1), texel(x0 + 1, y0 + 1), tx);
    lerp_color(top, bottom, ty)
}

/// Scale a texture up to the preview size using the given sampling mode.
fn scaled_preview(tex: &PixelBuffer, mode: SampleMode) -> PixelBuffer {
    let mut out = PixelBuffer::new(PREVIEW_PX_W, PREVIEW_PX_H);
    for y in 0..PREVIEW_PX_H {
        for x in 0..PREVIEW_PX_W {
            let u = (x as f32 + 0.5) / PREVIEW_PX_W as f32;
            let v = (y as f32 + 0.5) / PREVIEW_PX_H as f32;
            let color = match mode {
                SampleMode::Nearest => sample_nearest(tex, u, v),
                SampleMode::Bilinear => sample_bilinear(tex, u, v),
            };
            out.set(x, y, color);
        }
    }
    out
}

/// Format a color as a hex string for the JSON snapshot.
fn hex(color: Rgba) -> String {
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

/// Blit a pixel grid into the cell buffer using half-block cells: each cell
/// holds two vertical pixels ('▀' foreground = top pixel, background =
/// bottom pixel). Transparent pixels keep the existing cell background.
/// Out-of-bounds writes are clipped.
fn blit_pixels(buffer: &mut OptimizedBuffer, origin_x: u32, origin_y: u32, src: &PixelBuffer) {
    let cell_rows = src.height.div_ceil(2);
    for cy in 0..cell_rows {
        for cx in 0..src.width {
            let top = src.get(cx, cy * 2).filter(|c| c.a >= ALPHA_OPAQUE);
            let bottom = src.get(cx, cy * 2 + 1).filter(|c| c.a >= ALPHA_OPAQUE);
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

/// Render the full scene: four labeled texture tiles plus two preview
/// panels comparing nearest and bilinear sampling of the selected texture.
fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32, selected: usize) {
    let _ = width; // drawing clips at the buffer edges
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    let title_style = Style::fg(Rgba::from_rgb_hex(0x58A6FF));
    let label_style = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let status_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));

    buffer.draw_text(
        2,
        0,
        "73_texture_loading - procedural textures and sampling",
        title_style,
    );
    let selected = selected % TEXTURE_NAMES.len();
    buffer.draw_text(
        2,
        1,
        &format!("preview texture: {}", TEXTURE_NAMES[selected]),
        status_style,
    );

    // Texture tiles; the selected one is marked with '*'.
    for (kind, name) in TEXTURE_NAMES.iter().enumerate() {
        let x = TILE_XS[kind];
        let marker = if kind == selected { '*' } else { ' ' };
        buffer.draw_text(x, TILE_Y - 1, &format!("{marker}{name}"), label_style);
        blit_pixels(buffer, x, TILE_Y, &make_texture(kind));
    }

    // Preview panels: the same texture scaled up two ways.
    let tex = make_texture(selected);
    buffer.draw_text(1, PREVIEW_Y - 1, "nearest", label_style);
    buffer.draw_text(41, PREVIEW_Y - 1, "bilinear", label_style);
    blit_pixels(
        buffer,
        1,
        PREVIEW_Y,
        &scaled_preview(&tex, SampleMode::Nearest),
    );
    blit_pixels(
        buffer,
        41,
        PREVIEW_Y,
        &scaled_preview(&tex, SampleMode::Bilinear),
    );

    buffer.draw_text(
        2,
        height.saturating_sub(1),
        "t/space next texture - q quit",
        label_style,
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
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut selected: usize = 0;

    loop {
        {
            let b = renderer.buffer();
            render_scene(b, width, height, selected);
        }
        renderer.present()?;

        // Raw mode uses VMIN=0/VTIME=1, so this read waits at most ~100 ms.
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
                    KeyCode::Char('t' | ' ') | KeyCode::Right => {
                        selected = (selected + 1) % TEXTURE_NAMES.len();
                    }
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
    let selected = 0usize;

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height, selected);
    }

    // Center texel of every texture, straight from the source pixels.
    let texture_samples: Vec<String> = TEXTURE_NAMES
        .iter()
        .enumerate()
        .map(|(kind, name)| {
            let tex = make_texture(kind);
            let center = tex
                .get(TEX_SIZE / 2, TEX_SIZE / 2)
                .unwrap_or(Rgba::TRANSPARENT);
            format!("{name}@{},{}={}", TEX_SIZE / 2, TEX_SIZE / 2, hex(center))
        })
        .collect();

    // Sample the selected texture at a point that straddles texel borders,
    // where nearest picks one texel but bilinear blends four.
    let tex = make_texture(selected);
    let (u, v) = (0.25f32, 0.5f32);
    let sampling_samples = vec![
        format!(
            "mode=nearest u=0.25 v=0.50 color={}",
            hex(sample_nearest(&tex, u, v))
        ),
        format!(
            "mode=bilinear u=0.25 v=0.50 color={}",
            hex(sample_bilinear(&tex, u, v))
        ),
    ];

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
            17.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"selected_texture\": \"{}\",\n  \"texture_samples\": {},\n  \"sampling_samples\": {},\n  \"non_space_cells\": {non_space_cells},\n  \"sample_rows\": {}\n}}",
            TEXTURE_NAMES[selected],
            json_string_array(&texture_samples),
            json_string_array(&sampling_samples),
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

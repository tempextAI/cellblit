//! Demo 98: Graphical Rendering & Composable Effects Gallery
//!
//! Full-screen procedural half-block RGBA graphics (chromatic harmonic sphere,
//! orbital rings, and spectrum wheel) composited with `SurfaceStack`, live
//! `CellEffect` post-processing presets (`Original`, `Synthwave`, `Sepia`,
//! `Invert`, `Distortion`), `MotionPreference::Reduced`, and in-tree Kitty +
//! Sixel encoder metrics.
//!
//! Run interactively: `cargo run --example 98_graphics_and_effects`
//! Run headlessly:    `cargo run --example 98_graphics_and_effects -- --headless --headless-dump-json`

#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Read};
use std::time::Duration;

use cellblit as opentui;
use opentui::buffer::{BoxStyle, OptimizedBuffer};
use opentui::cell::CellContent;
use opentui::color::{Rgba, hsv_to_rgb};
use opentui::input::{Event, InputParser, KeyCode, KeyModifiers};
use opentui::post::{
    CellEffect, ColorMatrixEffect, DistortionCellEffect, EffectContext, INVERT_MATRIX,
    SEPIA_MATRIX, SYNTHWAVE_MATRIX, TargetChannel,
};
use opentui::renderer::{Rect, Renderer};
use opentui::style::{Style, TextAttributes};
use opentui::terminal::graphics::{CellPlacement, Encoder, ImageId, Protocol, Transport, quantize};
use opentui::terminal::{enable_raw_mode, terminal_size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectPreset {
    Original,
    Synthwave,
    Sepia,
    Invert,
    Distortion,
}

impl EffectPreset {
    const ALL: [Self; 5] = [
        Self::Original,
        Self::Synthwave,
        Self::Sepia,
        Self::Invert,
        Self::Distortion,
    ];

    fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "original" | "none" => Some(Self::Original),
            "synthwave" => Some(Self::Synthwave),
            "sepia" => Some(Self::Sepia),
            "invert" => Some(Self::Invert),
            "distortion" | "glitch" => Some(Self::Distortion),
            _ => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Synthwave => "Synthwave",
            Self::Sepia => "Sepia",
            Self::Invert => "Invert",
            Self::Distortion => "Distortion",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Original => Self::Synthwave,
            Self::Synthwave => Self::Sepia,
            Self::Sepia => Self::Invert,
            Self::Invert => Self::Distortion,
            Self::Distortion => Self::Original,
        }
    }
}

const HELP_TEXT: &str = "98_graphics_and_effects - graphical rendering and CellEffect gallery

USAGE:
    98_graphics_and_effects [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode (no TTY required)
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Print deterministic JSON summary
    --max-frames <N>        Frames to render (default: 8)
    --effect <NAME>         Preset: original, synthwave, sepia, invert, distortion
    --reduced-motion        Freeze animation (MotionPreference::Reduced)

CONTROLS (interactive):
    1..5 / e                Select or cycle CellEffect preset
    r                       Toggle reduced motion
    p                       Pause or resume animation
    q / Esc / Ctrl+C        Quit
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
    effect: EffectPreset,
    reduced_motion: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: None,
            effect: EffectPreset::Synthwave,
            reduced_motion: false,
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
            "--reduced-motion" => config.reduced_motion = true,
            "--max-frames" => {
                let raw = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --max-frames")
                })?;
                config.max_frames = Some(raw.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --max-frames")
                })?);
            }
            "--headless-size" => {
                let raw = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --headless-size")
                })?;
                let (w, h) = raw.split_once('x').ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "expected WxH size")
                })?;
                let width: u16 = w
                    .parse()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?;
                let height: u16 = h
                    .parse()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?;
                config.headless_size = (width.max(24), height.max(12));
            }
            "--effect" => {
                let raw = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --effect")
                })?;
                config.effect = EffectPreset::from_name(&raw).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("unknown effect: {raw}"),
                    )
                })?;
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option: {other}"),
                ));
            }
        }
    }
    Ok(config)
}

fn sample_harmonic_pixel(nx: f32, ny: f32, phase: f32) -> Rgba {
    let cx = (nx - 0.5) * 2.0;
    let cy = (ny - 0.5) * 2.0;
    let r = cx.hypot(cy);
    let angle = cy.atan2(cx);

    if r <= 0.62 {
        // Lit chromatic sphere with specular highlight.
        let z = r.mul_add(-r, 0.62_f32 * 0.62).max(0.0).sqrt();
        let lx = 0.45 * phase.cos();
        let ly = -0.35;
        let lz = 0.82;
        let len = z.mul_add(z, cy.mul_add(cy, cx * cx)).sqrt().max(0.001);
        let ndl = (z / len)
            .mul_add(lz, (cy / len).mul_add(ly, (cx / len) * lx))
            .max(0.0);
        let spec = ndl.powi(12);
        let hue = phase.mul_add(35.0, angle.to_degrees() + 360.0) % 360.0;
        let diffuse = hsv_to_rgb(hue, 0.78, ndl.mul_add(0.68, 0.25));
        return diffuse.lerp(Rgba::WHITE, spec * 0.8);
    }

    // Concentric orbital wave rings outside the sphere.
    let wave = (angle * 3.0)
        .sin()
        .mul_add(0.4, phase.mul_add(-2.5, r * 16.0))
        .sin()
        .mul_add(0.5, 0.5)
        .powi(2);
    let ring_hue = phase.mul_add(18.0, r.mul_add(90.0, 210.0)) % 360.0;
    hsv_to_rgb(ring_hue, 0.70, wave.mul_add(0.36, 0.10))
}

fn encode_protocol_stats(phase: f32) -> (usize, usize) {
    let w = 32u32;
    let h = 24u32;
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in 0..h {
        for x in 0..w {
            let c = sample_harmonic_pixel(x as f32 / w as f32, y as f32 / h as f32, phase);
            rgba.push((c.r.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((c.g.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push((c.b.clamp(0.0, 1.0) * 255.0).round() as u8);
            rgba.push(255);
        }
    }
    let placement = CellPlacement {
        column: 0,
        row: 0,
        width: 16,
        height: 6,
    };
    let kitty = ImageId::new(9801)
        .ok()
        .and_then(|id| {
            Encoder::new(Protocol::Kitty, Transport::Direct)
                .encode_kitty_virtual_rgba(id, w, h, &rgba, placement)
                .ok()
        })
        .map_or(0, |f| f.before_cells().len() + f.after_cells().len());
    let policy = quantize::QuantizePolicy {
        alpha: quantize::AlphaPolicy::BinaryTransparency,
        palette_limit: 64,
    };
    let sixel = quantize::quantize_rgba8(w, h, &rgba, policy)
        .ok()
        .and_then(|q| {
            Encoder::new(Protocol::Sixel, Transport::Direct)
                .encode_indexed(&q.raster, placement)
                .ok()
        })
        .map_or(0, |f| f.before_cells().len() + f.after_cells().len());
    (kitty, sixel)
}

fn render_gallery(
    buf: &mut OptimizedBuffer,
    frame: u64,
    preset: EffectPreset,
    reduced: bool,
    distortion: &mut DistortionCellEffect,
    kitty_bytes: usize,
    sixel_bytes: usize,
) {
    let (w, h) = buf.size();
    let phase = if reduced { 0.85 } else { frame as f32 * 0.12 };
    let canvas = Rect::new(0, 1.min(h), w, h.saturating_sub(2));
    let cw = canvas.width.max(1) as f32;
    let ch = (canvas.height.max(1) * 2) as f32;

    for dy in 0..canvas.height {
        for dx in 0..canvas.width {
            let nx = dx as f32 / cw;
            let top = sample_harmonic_pixel(nx, (dy * 2) as f32 / ch, phase);
            let bot = sample_harmonic_pixel(nx, (dy * 2 + 1) as f32 / ch, phase);
            buf.draw_text(
                canvas.x + dx,
                canvas.y + dy,
                "▀",
                Style::fg(top).with_bg(bot),
            );
        }
    }

    // Apply selected CellEffect strictly to the right half so the left half shows
    // the original unfiltered render side-by-side.
    let split_x = canvas.x + canvas.width / 2;
    let effect_rect = Rect::new(
        split_x,
        canvas.y,
        canvas.width.saturating_sub(canvas.width / 2),
        canvas.height,
    );
    let ctx = EffectContext::new(Duration::from_millis(33))
        .with_region(effect_rect)
        .with_reduced_motion(reduced);
    match preset {
        EffectPreset::Original => {}
        EffectPreset::Synthwave => {
            ColorMatrixEffect::new(SYNTHWAVE_MATRIX, 0.92, TargetChannel::Both)
                .apply_effect(buf, &ctx);
        }
        EffectPreset::Sepia => {
            ColorMatrixEffect::new(SEPIA_MATRIX, 0.90, TargetChannel::Both).apply_effect(buf, &ctx);
        }
        EffectPreset::Invert => {
            ColorMatrixEffect::new(INVERT_MATRIX, 1.0, TargetChannel::Both).apply_effect(buf, &ctx);
        }
        EffectPreset::Distortion => distortion.apply_effect(buf, &ctx),
    }

    // Divider line & HUD overlay card.
    for dy in 0..canvas.height {
        buf.draw_text(
            split_x,
            canvas.y + dy,
            "│",
            Style::fg(Rgba::from_rgb_u8(240, 246, 255)),
        );
    }

    let hud_bg = Rgba::from_rgb_u8(12, 16, 28);
    let hud_w = 34.min(w.saturating_sub(4));
    let hud_h = 6.min(canvas.height.saturating_sub(2));
    if hud_w >= 20 && hud_h >= 5 {
        buf.fill_rect(2, canvas.y + 1, hud_w, hud_h, hud_bg);
        buf.draw_box(
            2,
            canvas.y + 1,
            hud_w,
            hud_h,
            BoxStyle::rounded(Style::fg(Rgba::from_rgb_u8(112, 224, 255)).with_bg(hud_bg)),
        );
        buf.draw_text(
            4,
            canvas.y + 2,
            "GRAPHICS + EFFECTS GALLERY",
            Style::fg(Rgba::WHITE)
                .with_bg(hud_bg)
                .with_attributes(TextAttributes::BOLD),
        );
        let l1 = format!("Right Effect: {}", preset.label());
        let l2 = format!("Kitty: {kitty_bytes}B  Sixel: {sixel_bytes}B");
        buf.draw_text(
            4,
            canvas.y + 3,
            &l1,
            Style::fg(Rgba::from_rgb_u8(255, 212, 130)).with_bg(hud_bg),
        );
        buf.draw_text(
            4,
            canvas.y + 4,
            &l2,
            Style::fg(Rgba::from_rgb_u8(146, 232, 186)).with_bg(hud_bg),
        );
    }

    let bar_bg = Rgba::from_rgb_u8(14, 18, 28);
    buf.fill_rect(0, 0, w, 1, bar_bg);
    buf.draw_text(
        1,
        0,
        &format!(
            " 98_graphics_and_effects · Left: Original | Right: {} · Frame {frame}",
            preset.label()
        ),
        Style::fg(Rgba::from_rgb_u8(136, 224, 255))
            .with_bg(bar_bg)
            .with_attributes(TextAttributes::BOLD),
    );
    if h >= 2 {
        buf.fill_rect(0, h - 1, w, 1, bar_bg);
        let footer = " [1-5/e] Effect Preset  [r] Reduced Motion  [p] Pause  [q] Quit ";
        let clipped: String = footer.chars().take(w as usize).collect();
        buf.draw_text(
            0,
            h - 1,
            &clipped,
            Style::fg(Rgba::from_rgb_u8(190, 204, 224)).with_bg(bar_bg),
        );
    }
}

fn run_headless(config: &Config) {
    let width = u32::from(config.headless_size.0);
    let height = u32::from(config.headless_size.1);
    let frames = config.max_frames.unwrap_or(8).max(1);
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut distortion = DistortionCellEffect::new(98);
    let (kitty_bytes, sixel_bytes) = encode_protocol_stats(0.85);

    let mut preset_cells = Vec::new();
    for preset in EffectPreset::ALL {
        for f in 0..frames {
            render_gallery(
                &mut buffer,
                f,
                preset,
                config.reduced_motion,
                &mut distortion,
                kitty_bytes,
                sixel_bytes,
            );
        }
        let painted = buffer
            .iter_cells()
            .filter(|(_, _, cell)| {
                !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
            })
            .count();
        preset_cells.push((preset.label(), painted));
    }

    if config.headless_dump_json {
        let entries = preset_cells
            .iter()
            .map(|(name, count)| format!("\"{name}\": {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "{{\n  \"demo\": \"98_graphics_and_effects\",\n  \"size\": \"{width}x{height}\",\n  \"frames\": {frames},\n  \"kitty_wire_bytes\": {kitty_bytes},\n  \"sixel_wire_bytes\": {sixel_bytes},\n  \"preset_cells\": {{{entries}}}\n}}"
        );
    }
}

fn run_interactive(config: &Config) -> io::Result<()> {
    let _raw = enable_raw_mode()?;
    let (w, h) = terminal_size().unwrap_or((120, 40));
    let mut renderer = Renderer::new(u32::from(w), u32::from(h))?;
    let mut preset = config.effect;
    let mut reduced = config.reduced_motion;
    let mut paused = false;
    let mut frame = 0u64;
    let mut distortion = DistortionCellEffect::new(98);
    let (kitty_bytes, sixel_bytes) = encode_protocol_stats(0.85);
    let mut parser = InputParser::new();
    let mut pending = Vec::new();
    let mut read_buf = [0u8; 64];

    loop {
        if let Ok((tw, th)) = terminal_size()
            && (u32::from(tw), u32::from(th)) != renderer.size()
        {
            renderer.resize(u32::from(tw), u32::from(th))?;
        }
        render_gallery(
            renderer.buffer(),
            frame,
            preset,
            reduced,
            &mut distortion,
            kitty_bytes,
            sixel_bytes,
        );
        renderer.present()?;
        if !paused {
            frame = frame.saturating_add(1);
        }
        if config.max_frames.is_some_and(|limit| frame >= limit) {
            break;
        }

        let n = io::stdin().read(&mut read_buf)?;
        if n > 0 {
            pending.extend_from_slice(&renderer.filter_input(&read_buf[..n]));
        } else {
            pending.extend_from_slice(&renderer.take_pending_input());
        }

        let mut quit = false;
        while !pending.is_empty() {
            match parser.parse(&pending) {
                Ok((event, consumed)) => {
                    pending.drain(..consumed);
                    if let Event::Key(key) = event {
                        if key.modifiers.contains(KeyModifiers::CTRL)
                            && key.code == KeyCode::Char('c')
                        {
                            quit = true;
                            break;
                        }
                        match key.code {
                            KeyCode::Char('q' | 'Q') | KeyCode::Esc => {
                                quit = true;
                                break;
                            }
                            KeyCode::Char('e' | 'E' | ' ') => preset = preset.next(),
                            KeyCode::Char('1') => preset = EffectPreset::Original,
                            KeyCode::Char('2') => preset = EffectPreset::Synthwave,
                            KeyCode::Char('3') => preset = EffectPreset::Sepia,
                            KeyCode::Char('4') => preset = EffectPreset::Invert,
                            KeyCode::Char('5') => preset = EffectPreset::Distortion,
                            KeyCode::Char('r' | 'R') => reduced = !reduced,
                            KeyCode::Char('p' | 'P') => paused = !paused,
                            _ => {}
                        }
                    }
                }
                Err(_) => break,
            }
        }
        if quit {
            break;
        }
        std::thread::sleep(Duration::from_millis(33));
    }

    Ok(())
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        run_headless(&config);
        return Ok(());
    }
    run_interactive(&config)
}

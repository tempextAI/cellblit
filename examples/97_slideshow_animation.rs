//! Demo 97: Interactive Slideshow & Animation Studio
//!
//! Six-slide animated visual presentation showcasing kinetic `Spring`
//! transitions (`SNAPPY`, `SMOOTH`, `BOUNCY`, `SETTLE`), procedural 2x
//! half-block RGBA graphics, composable region-scoped `CellEffect` pipelines
//! (`ColorMatrixEffect`, `DistortionCellEffect`, `MotionPreference::Reduced`),
//! multi-layer `SurfaceStack` compositing, and in-tree Kitty/Sixel graphics
//! encoding metrics.
//!
//! Run interactively: `cargo run --example 97_slideshow_animation`
//! Run headlessly:    `cargo run --example 97_slideshow_animation -- --headless --headless-dump-json`

#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Read};
use std::time::Duration;

use cellblit as opentui;
use opentui::animation::{Spring, SpringState};
use opentui::buffer::{BoxStyle, OptimizedBuffer};
use opentui::cell::CellContent;
use opentui::color::{Rgba, hsv_to_rgb};
use opentui::input::{Event, InputParser, KeyCode, KeyModifiers};
use opentui::post::{
    CellEffect, CellFilter, ColorMatrixEffect, DistortionCellEffect, EffectContext, FilteredEffect,
    MotionPreference, SEPIA_MATRIX, SYNTHWAVE_MATRIX, TargetChannel,
};
use opentui::renderer::{Rect, Renderer};
use opentui::style::{Style, TextAttributes};
use opentui::surface::{BlendMode, CellLayer, SurfaceStack};
use opentui::terminal::graphics::{CellPlacement, Encoder, ImageId, Protocol, Transport, quantize};
use opentui::terminal::{enable_raw_mode, terminal_size};

const SLIDE_COUNT: usize = 6;

const SLIDE_TITLES: [&str; SLIDE_COUNT] = [
    "1/6 Kinetic Hero & Spring Entrance",
    "2/6 Procedural Half-Block RGBA Plasma",
    "3/6 Composable CellEffect Pipeline",
    "4/6 Analytic Spring Physics Lab",
    "5/6 SurfaceStack & Native Graphics",
    "6/6 Live Deck & Architecture Overview",
];

const HELP_TEXT: &str = "97_slideshow_animation - interactive slideshow and animation studio

USAGE:
    97_slideshow_animation [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode (no TTY required)
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Print deterministic JSON summary for all slides
    --max-frames <N>        Frames per slide in headless mode (default: 12)
    --slide <1..6>          Start on a specific slide (default: 1)
    --reduced-motion        Freeze time-varying motion (MotionPreference::Reduced)

CONTROLS (interactive):
    Right / Space / n       Next slide
    Left / b                Previous slide
    1..6                    Jump directly to slide
    a                       Toggle automatic slide advance
    p                       Pause or resume animation
    r                       Toggle reduced motion
    q / Esc / Ctrl+C        Quit
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
    start_slide: usize,
    reduced_motion: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: None,
            start_slide: 0,
            reduced_motion: false,
        }
    }
}

struct DeckState {
    slide: usize,
    slide_frame: u64,
    total_frame: u64,
    auto_advance: bool,
    paused: bool,
    reduced_motion: bool,
    card_spring: SpringState,
    badge_spring: SpringState,
    distortion: DistortionCellEffect,
    kitty_wire_bytes: usize,
    sixel_wire_bytes: usize,
}

impl DeckState {
    fn new(start_slide: usize, reduced_motion: bool) -> Self {
        let (kitty_wire_bytes, sixel_wire_bytes) = measure_native_graphics_bytes();
        Self {
            slide: start_slide.min(SLIDE_COUNT - 1),
            slide_frame: 0,
            total_frame: 0,
            auto_advance: true,
            paused: false,
            reduced_motion,
            card_spring: SpringState::new(0.0),
            badge_spring: SpringState::new(0.0),
            distortion: DistortionCellEffect::new(42),
            kitty_wire_bytes,
            sixel_wire_bytes,
        }
    }

    const fn select_slide(&mut self, index: usize) {
        self.slide = index % SLIDE_COUNT;
        self.slide_frame = 0;
        self.card_spring = SpringState::new(0.0);
        self.badge_spring = SpringState::new(0.0);
    }

    fn step(&mut self, dt: Duration) {
        if self.paused {
            return;
        }
        let motion = MotionPreference::from_reduced(self.reduced_motion);
        let _ = self
            .card_spring
            .advance_with_preference(Spring::SNAPPY, 1.0, dt, motion);
        let _ = self
            .badge_spring
            .advance_with_preference(Spring::BOUNCY, 1.0, dt, motion);
        self.slide_frame = self.slide_frame.saturating_add(1);
        self.total_frame = self.total_frame.saturating_add(1);
        if self.auto_advance && self.slide_frame >= 90 {
            self.select_slide((self.slide + 1) % SLIDE_COUNT);
        }
    }
}

fn measure_native_graphics_bytes() -> (usize, usize) {
    let w = 24u32;
    let h = 16u32;
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in 0..h {
        for x in 0..w {
            let r = u8::try_from((x * 10).min(255)).unwrap_or(255);
            let g = u8::try_from((y * 15).min(255)).unwrap_or(255);
            let b = u8::try_from(((x + y) * 6).min(255)).unwrap_or(255);
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }

    let placement = CellPlacement {
        column: 2,
        row: 4,
        width: 12,
        height: 4,
    };
    let kitty_bytes = ImageId::new(9701)
        .ok()
        .and_then(|id| {
            Encoder::new(Protocol::Kitty, Transport::Direct)
                .encode_kitty_virtual_rgba(id, w, h, &rgba, placement)
                .ok()
        })
        .map_or(0, |sb| sb.before_cells().len() + sb.after_cells().len());

    let policy = quantize::QuantizePolicy {
        alpha: quantize::AlphaPolicy::BinaryTransparency,
        palette_limit: 64,
    };
    let sixel_bytes = quantize::quantize_rgba8(w, h, &rgba, policy)
        .ok()
        .and_then(|q| {
            Encoder::new(Protocol::Sixel, Transport::Direct)
                .encode_indexed(&q.raster, placement)
                .ok()
        })
        .map_or(0, |sb| sb.before_cells().len() + sb.after_cells().len());

    (kitty_bytes, sixel_bytes)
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
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --max-frames value")
                })?;
                config.max_frames = Some(raw.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --max-frames value")
                })?);
            }
            "--headless-size" => {
                let raw = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --headless-size value")
                })?;
                config.headless_size = parse_size(&raw)?;
            }
            "--slide" => {
                let raw = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing --slide value")
                })?;
                let slide_num: usize = raw.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --slide value")
                })?;
                if !(1..=SLIDE_COUNT).contains(&slide_num) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("--slide must be between 1 and {SLIDE_COUNT}"),
                    ));
                }
                config.start_slide = slide_num - 1;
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

fn parse_size(raw: &str) -> io::Result<(u16, u16)> {
    let (w, h) = raw
        .split_once('x')
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "expected WxH size format"))?;
    let width = w
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?;
    let height = h
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?;
    Ok((width.max(20), height.max(10)))
}

fn draw_halfblock_backdrop(buf: &mut OptimizedBuffer, area: Rect, phase: f32, palette_shift: f32) {
    let w = area.width.max(1) as f32;
    let h = (area.height.max(1) * 2) as f32;
    for dy in 0..area.height {
        for dx in 0..area.width {
            let nx = dx as f32 / w;
            let ny_top = (dy * 2) as f32 / h;
            let ny_bot = (dy * 2 + 1) as f32 / h;

            let v_top = (nx.mul_add(6.0, phase).sin() + phase.mul_add(-0.7, ny_top * 5.0).cos())
                .mul_add(0.25, 0.5);
            let v_bot = (nx.mul_add(6.0, phase).sin() + phase.mul_add(-0.7, ny_bot * 5.0).cos())
                .mul_add(0.25, 0.5);

            let hue_top = nx.mul_add(50.0, v_top.mul_add(140.0, palette_shift)) % 360.0;
            let hue_bot = nx.mul_add(50.0, v_bot.mul_add(140.0, palette_shift)) % 360.0;
            let top = hsv_to_rgb(hue_top, 0.72, v_top.mul_add(0.34, 0.22));
            let bot = hsv_to_rgb(hue_bot, 0.72, v_bot.mul_add(0.34, 0.22));

            buf.draw_text(area.x + dx, area.y + dy, "▀", Style::fg(top).with_bg(bot));
        }
    }
}

fn draw_chrome(buf: &mut OptimizedBuffer, state: &DeckState) {
    let (w, h) = buf.size();
    let header_bg = Rgba::from_rgb_u8(16, 20, 32);
    let footer_bg = Rgba::from_rgb_u8(14, 18, 28);
    buf.fill_rect(0, 0, w, 2.min(h), header_bg);
    if h >= 2 {
        buf.fill_rect(0, h - 2, w, 2, footer_bg);
    }

    let title = format!(" SLIDESHOW STUDIO · {} ", SLIDE_TITLES[state.slide]);
    buf.draw_text(
        1,
        0,
        &title,
        Style::fg(Rgba::from_rgb_u8(130, 224, 255))
            .with_bg(header_bg)
            .with_attributes(TextAttributes::BOLD),
    );

    let mode_tag = format!(
        "auto:{} motion:{} frame:{}",
        if state.auto_advance { "on" } else { "off" },
        if state.reduced_motion {
            "reduced"
        } else {
            "full"
        },
        state.total_frame
    );
    if w as usize > mode_tag.len() + 2 {
        let rx = w - u32::try_from(mode_tag.len()).unwrap_or(0) - 1;
        buf.draw_text(
            rx,
            0,
            &mode_tag,
            Style::fg(Rgba::from_rgb_u8(178, 194, 218)).with_bg(header_bg),
        );
    }

    // Slide progress bar on row 1.
    let bar_w = w.saturating_sub(2);
    let seg_w = (bar_w / u32::try_from(SLIDE_COUNT).unwrap_or(1)).max(1);
    for idx in 0..SLIDE_COUNT {
        let sx = 1 + u32::try_from(idx).unwrap_or(0) * seg_w;
        let active = idx == state.slide;
        let color = if active {
            Rgba::from_rgb_u8(94, 214, 255)
        } else if idx < state.slide {
            Rgba::from_rgb_u8(74, 132, 168)
        } else {
            Rgba::from_rgb_u8(44, 54, 74)
        };
        let fill = "━".repeat(usize::try_from(seg_w.saturating_sub(1).max(1)).unwrap_or(1));
        buf.draw_text(
            sx,
            1.min(h.saturating_sub(1)),
            &fill,
            Style::fg(color).with_bg(header_bg),
        );
    }

    if h >= 2 {
        let controls =
            " [←/→/Space] Slide  [1-6] Jump  [a] Auto  [p] Pause  [r] Reduced Motion  [q] Quit ";
        let clipped: String = controls.chars().take(w as usize).collect();
        buf.draw_text(
            0,
            h - 1,
            &clipped,
            Style::fg(Rgba::from_rgb_u8(190, 206, 226)).with_bg(footer_bg),
        );
    }
}

fn render_slide(buf: &mut OptimizedBuffer, state: &mut DeckState, dt: Duration) {
    let (w, h) = buf.size();
    buf.clear(Rgba::from_rgb_u8(10, 14, 22));
    let content = Rect::new(0, 2.min(h), w, h.saturating_sub(4));
    let phase = if state.reduced_motion {
        0.75
    } else {
        state.total_frame as f32 * 0.11
    };

    match state.slide {
        0 => render_slide_hero(buf, content, state, phase),
        1 => render_slide_plasma(buf, content, phase),
        2 => render_slide_effects(buf, content, state, dt, phase),
        3 => render_slide_springs(buf, content, state),
        4 => render_slide_surface_graphics(buf, content, state, phase),
        _ => render_slide_summary(buf, content, state),
    }
    draw_chrome(buf, state);
}

fn render_slide_hero(buf: &mut OptimizedBuffer, area: Rect, state: &DeckState, phase: f32) {
    draw_halfblock_backdrop(buf, area, phase, 200.0);
    let progress = state.card_spring.position().clamp(0.0, 1.15);
    let card_w = area.width.saturating_sub(8).clamp(24, 68);
    let card_h = area.height.saturating_sub(4).clamp(7, 13);
    let target_x = area.x + area.width.saturating_sub(card_w) / 2;
    let offset_x = ((1.0 - progress.min(1.0)) * 12.0).round() as u32;
    let cx = target_x
        .saturating_add(offset_x)
        .min(area.x + area.width.saturating_sub(card_w));
    let cy = area.y + area.height.saturating_sub(card_h) / 2;

    let card_bg = Rgba::from_rgb_u8(14, 20, 34);
    buf.fill_rect(cx, cy, card_w, card_h, card_bg);
    buf.draw_box(
        cx,
        cy,
        card_w,
        card_h,
        BoxStyle::rounded(Style::fg(Rgba::from_rgb_u8(102, 220, 255)).with_bg(card_bg)),
    );
    buf.draw_text(
        cx + 2,
        cy + 1,
        "CELLBLIT · TERMINAL GRAPHICS & MOTION",
        Style::fg(Rgba::from_rgb_u8(248, 250, 255))
            .with_bg(card_bg)
            .with_attributes(TextAttributes::BOLD),
    );
    let lines = [
        "• Double-buffered ANSI diffs + DECSTBM scroll optimization",
        "• Closed-form analytic Spring curves (SNAPPY/SMOOTH/BOUNCY)",
        "• Scissor-scoped CellEffect chains & MotionPreference::Reduced",
        "• In-tree Kitty, Sixel & half-block RGBA graphics + WASM demo",
        "• Native 405-symbol C ABI & Node.js/Bun N-API bindings",
    ];
    for (idx, line) in lines.iter().enumerate() {
        let row = cy + 3 + u32::try_from(idx).unwrap_or(0);
        if row + 1 >= cy + card_h {
            break;
        }
        let clipped: String = line
            .chars()
            .take(usize::try_from(card_w.saturating_sub(4)).unwrap_or(0))
            .collect();
        buf.draw_text(
            cx + 2,
            row,
            &clipped,
            Style::fg(Rgba::from_rgb_u8(196, 218, 240)).with_bg(card_bg),
        );
    }
}

fn render_slide_plasma(buf: &mut OptimizedBuffer, area: Rect, phase: f32) {
    let w = area.width.max(1) as f32;
    let h = (area.height.max(1) * 2) as f32;
    let orb_x = 0.28_f32.mul_add((phase * 0.8).cos(), 0.5);
    let orb_y = 0.24_f32.mul_add((phase * 1.1).sin(), 0.5);
    for dy in 0..area.height {
        for dx in 0..area.width {
            let nx = dx as f32 / w;
            let sample = |ny: f32| -> Rgba {
                let d_orb = (nx - orb_x).hypot(ny - orb_y);
                let ring = phase
                    .mul_add(-2.2, d_orb * 26.0)
                    .sin()
                    .mul_add(0.5, 0.5)
                    .powf(1.6);
                let glow = (1.0 - (d_orb * 2.4).min(1.0)).powi(2);
                let hue = ring.mul_add(55.0, nx.mul_add(120.0, 190.0)) % 360.0;
                let base = hsv_to_rgb(hue, 0.82, ring.mul_add(0.45, 0.18));
                let orb_col = Rgba::from_rgb_u8(255, 224, 148);
                base.lerp(orb_col, glow * 0.85)
            };
            let top = sample((dy * 2) as f32 / h);
            let bot = sample((dy * 2 + 1) as f32 / h);
            buf.draw_text(area.x + dx, area.y + dy, "▀", Style::fg(top).with_bg(bot));
        }
    }
    let badge_bg = Rgba::from_rgb_u8(12, 16, 26);
    let label = " 2x Vertical Half-Block RGBA Orbital Plasma · Truecolor ";
    let lw = u32::try_from(label.chars().count())
        .unwrap_or(0)
        .min(area.width);
    buf.fill_rect(area.x + 2, area.y + 1, lw, 1, badge_bg);
    buf.draw_text(
        area.x + 2,
        area.y + 1,
        &label.chars().take(lw as usize).collect::<String>(),
        Style::fg(Rgba::from_rgb_u8(255, 232, 168))
            .with_bg(badge_bg)
            .with_attributes(TextAttributes::BOLD),
    );
}

fn render_slide_effects(
    buf: &mut OptimizedBuffer,
    area: Rect,
    state: &mut DeckState,
    dt: Duration,
    phase: f32,
) {
    draw_halfblock_backdrop(buf, area, phase, 40.0);
    let third = (area.width / 3).max(8);
    let regions = [
        (
            "ORIGINAL (Unfiltered)",
            Rect::new(area.x, area.y, third, area.height),
        ),
        (
            "SYNTHWAVE ColorMatrix",
            Rect::new(area.x + third, area.y, third, area.height),
        ),
        (
            "SEPIA + Distortion",
            Rect::new(
                area.x + third * 2,
                area.y,
                area.width.saturating_sub(third * 2),
                area.height,
            ),
        ),
    ];

    for (title, rect) in &regions {
        if rect.width >= 6 && rect.height >= 4 {
            let bg = Rgba::from_rgb_u8(18, 22, 34);
            buf.draw_box(
                rect.x + 1,
                rect.y + 1,
                rect.width.saturating_sub(2),
                rect.height.saturating_sub(2),
                BoxStyle::single(Style::fg(Rgba::from_rgb_u8(220, 232, 248)).with_bg(bg)),
            );
            let clipped: String = title
                .chars()
                .take(usize::try_from(rect.width.saturating_sub(4)).unwrap_or(0))
                .collect();
            buf.draw_text(
                rect.x + 2,
                rect.y + 2,
                &clipped,
                Style::fg(Rgba::WHITE)
                    .with_bg(bg)
                    .with_attributes(TextAttributes::BOLD),
            );
        }
    }

    let motion = MotionPreference::from_reduced(state.reduced_motion);
    let mut synth = ColorMatrixEffect::new(SYNTHWAVE_MATRIX, 0.9, TargetChannel::Both);
    let ctx_mid = EffectContext::new(dt)
        .with_region(regions[1].1)
        .with_motion(motion);
    synth.apply_effect(buf, &ctx_mid);

    let mut sepia = FilteredEffect::new(
        ColorMatrixEffect::new(SEPIA_MATRIX, 0.85, TargetChannel::Both),
        CellFilter::All,
    );
    let ctx_right = EffectContext::new(dt)
        .with_region(regions[2].1)
        .with_motion(motion);
    sepia.apply_effect(buf, &ctx_right);
    state.distortion.apply_effect(buf, &ctx_right);
}

fn render_slide_springs(buf: &mut OptimizedBuffer, area: Rect, state: &DeckState) {
    let bg = Rgba::from_rgb_u8(12, 16, 26);
    buf.fill_rect(area.x, area.y, area.width, area.height, bg);
    let presets = [
        (
            "SNAPPY (0.25s, b=0.00)",
            Spring::SNAPPY,
            Rgba::from_rgb_u8(110, 224, 255),
        ),
        (
            "SMOOTH (0.35s, b=0.00)",
            Spring::SMOOTH,
            Rgba::from_rgb_u8(130, 238, 168),
        ),
        (
            "BOUNCY (0.40s, b=0.30)",
            Spring::BOUNCY,
            Rgba::from_rgb_u8(255, 198, 96),
        ),
        (
            "SETTLE (0.30s, b=0.00)",
            Spring::SETTLE,
            Rgba::from_rgb_u8(210, 152, 255),
        ),
    ];

    let elapsed = if state.reduced_motion {
        1.0
    } else {
        ((state.slide_frame % 45) as f32) * 0.025
    };
    let track_w = area.width.saturating_sub(28).clamp(12, 56);

    for (idx, (name, spring, color)) in presets.iter().enumerate() {
        let row = area.y + 2 + u32::try_from(idx).unwrap_or(0) * 4;
        if row + 2 >= area.y + area.height {
            break;
        }
        let (pos, vel) = if state.reduced_motion {
            (1.0, 0.0)
        } else {
            spring.sample(0.0, 0.0, 1.0, elapsed)
        };
        buf.draw_text(
            area.x + 2,
            row,
            name,
            Style::fg(*color)
                .with_bg(bg)
                .with_attributes(TextAttributes::BOLD),
        );
        let metrics = format!("t={elapsed:.2}s  pos={pos:.3}  vel={vel:+.2}");
        buf.draw_text(
            area.x + 2,
            row + 1,
            &metrics,
            Style::fg(Rgba::from_rgb_u8(170, 186, 210)).with_bg(bg),
        );

        let bar_x = area.x + 26;
        let fill = ((pos.clamp(0.0, 1.25) / 1.25) * track_w as f32).round() as u32;
        let target_col = (0.8 * track_w as f32).round() as u32;
        for dx in 0..track_w {
            let (glyph, fg) = if dx == fill.min(track_w - 1) {
                ("●", Rgba::WHITE)
            } else if dx == target_col {
                ("┃", Rgba::from_rgb_u8(255, 120, 120))
            } else if dx < fill {
                ("█", *color)
            } else {
                ("─", Rgba::from_rgb_u8(46, 56, 76))
            };
            buf.draw_text(bar_x + dx, row, glyph, Style::fg(fg).with_bg(bg));
        }
    }
}

fn render_slide_surface_graphics(
    buf: &mut OptimizedBuffer,
    area: Rect,
    state: &DeckState,
    phase: f32,
) {
    let w_u16 = u16::try_from(area.width).unwrap_or(80);
    let h_u16 = u16::try_from(area.height).unwrap_or(20);
    let mut base = CellLayer::new(w_u16, h_u16);
    for y in 0..area.height {
        for x in 0..area.width {
            let c = hsv_to_rgb(
                phase.mul_add(18.0, (x as f32).mul_add(1.4, 210.0)) % 360.0,
                0.55,
                0.20,
            );
            base.set_cell(
                u16::try_from(x).unwrap_or(0),
                u16::try_from(y).unwrap_or(0),
                opentui::Cell::new('·', Style::fg(Rgba::from_rgb_u8(62, 82, 112)).with_bg(c)),
            );
        }
    }

    let mut glow = CellLayer::new(w_u16, h_u16)
        .with_blend_mode(BlendMode::Add)
        .with_opacity(0.65);
    let gx = phase
        .cos()
        .mul_add(area.width as f32 * 0.2, area.width as f32 * 0.5) as u32;
    let gy = area.height / 2;
    for dy in 0..5u32 {
        for dx in 0..16u32 {
            let px = gx.saturating_sub(8) + dx;
            let py = gy.saturating_sub(2) + dy;
            if px < area.width && py < area.height {
                glow.set_cell(
                    u16::try_from(px).unwrap_or(0),
                    u16::try_from(py).unwrap_or(0),
                    opentui::Cell::new(
                        '▓',
                        Style::fg(Rgba::from_rgb_u8(40, 110, 160))
                            .with_bg(Rgba::from_rgb_u8(24, 62, 110)),
                    ),
                );
            }
        }
    }

    let mut stack = SurfaceStack::new(base);
    stack.set_diorama_layer(glow);
    let mut sub = OptimizedBuffer::new(area.width, area.height);
    stack.composite_to_buffer(&mut sub);
    for dy in 0..area.height {
        for dx in 0..area.width {
            if let Some(cell) = sub.get(dx, dy).copied() {
                buf.set(area.x + dx, area.y + dy, cell);
            }
        }
    }

    let panel_bg = Rgba::from_rgb_u8(16, 22, 36);
    let pw = area.width.saturating_sub(6).clamp(26, 62);
    let ph = 7.min(area.height.saturating_sub(2));
    buf.fill_rect(area.x + 3, area.y + 2, pw, ph, panel_bg);
    buf.draw_box(
        area.x + 3,
        area.y + 2,
        pw,
        ph,
        BoxStyle::double(Style::fg(Rgba::from_rgb_u8(130, 232, 198)).with_bg(panel_bg)),
    );
    buf.draw_text(
        area.x + 5,
        area.y + 3,
        "SurfaceStack + In-Tree Terminal Graphics",
        Style::fg(Rgba::WHITE)
            .with_bg(panel_bg)
            .with_attributes(TextAttributes::BOLD),
    );
    let kitty_line = format!(
        "Kitty f=32 virtual RGBA (24x16): {} wire bytes",
        state.kitty_wire_bytes
    );
    let sixel_line = format!(
        "Sixel quantized raster  (24x16): {} wire bytes",
        state.sixel_wire_bytes
    );
    buf.draw_text(
        area.x + 5,
        area.y + 5,
        &kitty_line,
        Style::fg(Rgba::from_rgb_u8(152, 224, 255)).with_bg(panel_bg),
    );
    if ph >= 7 {
        buf.draw_text(
            area.x + 5,
            area.y + 6,
            &sixel_line,
            Style::fg(Rgba::from_rgb_u8(255, 210, 132)).with_bg(panel_bg),
        );
    }
}

fn render_slide_summary(buf: &mut OptimizedBuffer, area: Rect, state: &DeckState) {
    let bg = Rgba::from_rgb_u8(14, 18, 28);
    buf.fill_rect(area.x, area.y, area.width, area.height, bg);
    let items = [
        "Slideshow & Animation Studio — Verified Deck Summary",
        "1. Kinetic Hero: Spring::SNAPPY entrance over half-block nebula",
        "2. RGBA Plasma: 2x vertical half-block truecolor orbital shader",
        "3. CellEffect: Region-scoped ColorMatrix + Filtered + Distortion",
        "4. Spring Lab: Closed-form SNAPPY / SMOOTH / BOUNCY / SETTLE",
        "5. Graphics: SurfaceStack BlendMode::Add + Kitty/Sixel encoders",
        "6. Update Check: --check-updates across CLI, N-API, and install.sh",
    ];
    for (idx, line) in items.iter().enumerate() {
        let row = area.y + 2 + u32::try_from(idx).unwrap_or(0) * 2;
        if row >= area.y + area.height {
            break;
        }
        let color = if idx == 0 {
            Rgba::from_rgb_u8(120, 224, 255)
        } else {
            Rgba::from_rgb_u8(216, 226, 240)
        };
        let clipped: String = line
            .chars()
            .take(area.width.saturating_sub(4) as usize)
            .collect();
        buf.draw_text(area.x + 2, row, &clipped, Style::fg(color).with_bg(bg));
    }
    let stats = format!(
        "Slide {}/{} · Total frames: {} · Kitty {}B · Sixel {}B",
        state.slide + 1,
        SLIDE_COUNT,
        state.total_frame,
        state.kitty_wire_bytes,
        state.sixel_wire_bytes
    );
    if area.height >= 3 {
        buf.draw_text(
            area.x + 2,
            area.y + area.height - 2,
            &stats,
            Style::fg(Rgba::from_rgb_u8(136, 232, 174)).with_bg(bg),
        );
    }
}

fn run_headless(config: &Config) {
    let width = u32::from(config.headless_size.0);
    let height = u32::from(config.headless_size.1);
    let frames_per_slide = config.max_frames.unwrap_or(6).max(1);
    let mut state = DeckState::new(config.start_slide, config.reduced_motion);
    state.auto_advance = false;
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut slide_non_empty = Vec::with_capacity(SLIDE_COUNT);

    for slide_idx in 0..SLIDE_COUNT {
        state.select_slide(slide_idx);
        for _ in 0..frames_per_slide {
            state.step(Duration::from_millis(33));
            render_slide(&mut buffer, &mut state, Duration::from_millis(33));
        }
        let non_empty = buffer
            .iter_cells()
            .filter(|(_, _, cell)| {
                !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
            })
            .count();
        slide_non_empty.push(non_empty);
    }

    if config.headless_dump_json {
        let counts = slide_non_empty
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "{{\n  \"demo\": \"97_slideshow_animation\",\n  \"size\": \"{width}x{height}\",\n  \"slides\": {SLIDE_COUNT},\n  \"frames_per_slide\": {frames_per_slide},\n  \"reduced_motion\": {},\n  \"kitty_wire_bytes\": {},\n  \"sixel_wire_bytes\": {},\n  \"slide_non_empty_cells\": [{counts}]\n}}",
            config.reduced_motion, state.kitty_wire_bytes, state.sixel_wire_bytes
        );
    }
}

fn run_interactive(config: &Config) -> io::Result<()> {
    let _raw = enable_raw_mode()?;
    let (w, h) = terminal_size().unwrap_or((120, 40));
    let mut renderer = Renderer::new(u32::from(w), u32::from(h))?;
    let mut state = DeckState::new(config.start_slide, config.reduced_motion);
    let mut parser = InputParser::new();
    let mut pending = Vec::new();
    let mut read_buf = [0u8; 64];
    let frame_limit = config.max_frames;

    loop {
        if let Ok((tw, th)) = terminal_size()
            && (u32::from(tw), u32::from(th)) != renderer.size()
        {
            renderer.resize(u32::from(tw), u32::from(th))?;
        }
        state.step(Duration::from_millis(33));
        render_slide(renderer.buffer(), &mut state, Duration::from_millis(33));
        renderer.present()?;

        if frame_limit.is_some_and(|limit| state.total_frame >= limit) {
            break;
        }

        let n = io::stdin().read(&mut read_buf)?;
        if n > 0 {
            pending.extend_from_slice(&renderer.filter_input(&read_buf[..n]));
        } else {
            pending.extend_from_slice(&renderer.take_pending_input());
        }

        let mut should_quit = false;
        while !pending.is_empty() {
            match parser.parse(&pending) {
                Ok((event, consumed)) => {
                    pending.drain(..consumed);
                    if handle_event(&event, &mut state) {
                        should_quit = true;
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        if should_quit {
            break;
        }
        std::thread::sleep(Duration::from_millis(33));
    }

    Ok(())
}

fn handle_event(event: &Event, state: &mut DeckState) -> bool {
    let Event::Key(key) = event else {
        return false;
    };
    if key.modifiers.contains(KeyModifiers::CTRL) && key.code == KeyCode::Char('c') {
        return true;
    }
    match key.code {
        KeyCode::Char('q' | 'Q') | KeyCode::Esc => return true,
        KeyCode::Right | KeyCode::Char(' ' | 'n' | 'N') => {
            state.select_slide((state.slide + 1) % SLIDE_COUNT);
        }
        KeyCode::Left | KeyCode::Char('b' | 'B') => {
            state.select_slide((state.slide + SLIDE_COUNT - 1) % SLIDE_COUNT);
        }
        KeyCode::Char('a' | 'A') => state.auto_advance = !state.auto_advance,
        KeyCode::Char('p' | 'P') => state.paused = !state.paused,
        KeyCode::Char('r' | 'R') => state.reduced_motion = !state.reduced_motion,
        KeyCode::Char(c @ '1'..='6') => {
            let idx = usize::from(c as u8 - b'1');
            state.select_slide(idx);
        }
        _ => {}
    }
    false
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        run_headless(&config);
        return Ok(());
    }
    run_interactive(&config)
}

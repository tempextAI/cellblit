//! `demo_wow` — original optional showcase binary.
//!
//! This demo stays renderer-first: it is built from low-level buffers, text,
//! boxes, fills, and deterministic animation state rather than custom widget
//! abstractions.

// Graphics/animation math with bounded values; all casts are safe in this context.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::match_same_arms,
    clippy::needless_return,
    clippy::unused_peekable,
    clippy::return_self_not_must_use
)]

use cellblit as opentui;
use opentui::buffer::BoxStyle;
use opentui::cell::CellContent;
use opentui::terminal::terminal_size;
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::thread;
use std::time::Duration;

const HELP_TEXT: &str = "demo_wow - optional renderer-first showcase

USAGE:
    demo_wow [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 100x30)
    --headless-dump-json    Output JSON summary for snapshot tests
    --max-frames <N>        Limit animation frames (default interactive: 240, headless: 12)
    --seed <N>              Deterministic scene seed (default: 7)
    --check-updates         Check for newer releases and exit
    --check-updates-json    Check for newer releases and print JSON
    --update-manifest <SRC> Override update manifest file path or HTTPS URL
    --update-channel <NAME> Update channel: manifest, github, or tempext
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateCheckMode {
    Human,
    Json,
}

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
    seed: u64,
    update_check: Option<UpdateCheckMode>,
    update_manifest: Option<String>,
    update_channel: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (100, 30),
            headless_dump_json: false,
            max_frames: None,
            seed: 7,
            update_check: None,
            update_manifest: None,
            update_channel: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutMode {
    Full,
    Compact,
    Minimal,
    TooSmall,
}

#[derive(Clone, Debug)]
struct SceneMetrics {
    layout_mode: LayoutMode,
    pulse_band_width: u32,
    beacon_x: u32,
    waveform_energy: u32,
    bars: Vec<u32>,
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;

    if let Some(mode) = config.update_check {
        let update_cfg = opentui::update_check::resolve_update_config(
            config.update_manifest.as_deref(),
            config.update_channel.as_deref(),
        )
        .map_err(|err| io::Error::other(err.to_string()))?;
        let report = opentui::update_check::check_for_updates(&update_cfg)
            .map_err(|err| io::Error::other(err.to_string()))?;
        if mode == UpdateCheckMode::Json {
            println!("{}", report.to_json());
        } else {
            print!("{}", report.to_human_summary());
        }
        return Ok(());
    }

    if config.headless {
        run_headless(&config);
        return Ok(());
    }

    run_interactive(&config)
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
            "--seed" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing value for --seed")
                })?;
                config.seed = value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --seed value")
                })?;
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
            "--check-updates" => config.update_check = Some(UpdateCheckMode::Human),
            "--check-updates-json" => config.update_check = Some(UpdateCheckMode::Json),
            "--update-manifest" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --update-manifest",
                    )
                })?;
                config.update_manifest = Some(value);
            }
            "--update-channel" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --update-channel",
                    )
                })?;
                config.update_channel = Some(value);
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

fn run_headless(config: &Config) {
    let (width, height) = config.headless_size;
    let mut buffer = OptimizedBuffer::new(u32::from(width), u32::from(height));
    let frame_count = config.max_frames.unwrap_or(12).max(1);
    let mut last_metrics = render_scene(&mut buffer, frame_count - 1, config.seed);

    for frame in 0..frame_count {
        last_metrics = render_scene(&mut buffer, frame, config.seed);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[2, buffer.height() / 2, buffer.height().saturating_sub(4)],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"seed\": {},\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"layout_mode\": \"{:?}\",\n  \"frames_rendered\": {},\n  \"non_space_cells\": {},\n  \"pulse_band_width\": {},\n  \"beacon_x\": {},\n  \"waveform_energy\": {},\n  \"bars\": {},\n  \"sample_rows\": {}\n}}",
            config.seed,
            frame_count,
            width,
            height,
            last_metrics.layout_mode,
            frame_count,
            non_space_cells,
            last_metrics.pulse_band_width,
            last_metrics.beacon_x,
            last_metrics.waveform_energy,
            json_u32_array(&last_metrics.bars),
            json_string_array(&sample_rows),
        );
    }
}

fn json_u32_array(values: &[u32]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    )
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

fn run_interactive(config: &Config) -> io::Result<()> {
    let (width, height) = terminal_size().unwrap_or((100, 30));
    let mut renderer = Renderer::new(u32::from(width), u32::from(height))?;
    let frame_count = config.max_frames.unwrap_or(240).max(1);

    for frame in 0..frame_count {
        let buffer = renderer.buffer();
        render_scene(buffer, frame, config.seed);
        renderer.present()?;
        thread::sleep(Duration::from_millis(33));
    }

    Ok(())
}

fn render_scene(buffer: &mut OptimizedBuffer, frame: u64, seed: u64) -> SceneMetrics {
    let (width, height) = buffer.size();
    let layout_mode = layout_mode(width, height);
    let frame_phase = frame as u32;
    let beacon_x = 4
        + ((frame_phase.wrapping_mul(3).wrapping_add(seed as u32))
            % width.saturating_sub(8).max(1));
    let pulse_band_width = (width / 5).max(8);

    draw_background(buffer, frame_phase, seed);
    draw_pulse_band(buffer, frame_phase, beacon_x, pulse_band_width);
    draw_signal_grid(buffer, frame_phase, seed, layout_mode);
    let bars = draw_wave_panel(buffer, frame_phase, seed, layout_mode);
    draw_title_stack(buffer, frame_phase, layout_mode);
    draw_footer(buffer, frame_phase, layout_mode);

    let waveform_energy = bars.iter().copied().sum();
    SceneMetrics {
        layout_mode,
        pulse_band_width,
        beacon_x,
        waveform_energy,
        bars,
    }
}

const fn layout_mode(width: u32, height: u32) -> LayoutMode {
    if width < 56 || height < 16 {
        LayoutMode::TooSmall
    } else if width < 72 || height < 20 {
        LayoutMode::Minimal
    } else if width < 96 || height < 26 {
        LayoutMode::Compact
    } else {
        LayoutMode::Full
    }
}

fn draw_background(buffer: &mut OptimizedBuffer, frame: u32, seed: u64) {
    let (width, height) = buffer.size();
    for y in 0..height {
        let mix = y as f32 / height.max(1) as f32;
        let red = mix.mul_add(18.0, 14.0) as u8;
        let green = mix.mul_add(24.0, 18.0) as u8;
        let blue = mix.mul_add(40.0, 30.0) as u8;
        buffer.fill_rect(0, y, width, 1, Rgba::from_rgb_u8(red, green, blue));
    }

    for x in (0..width).step_by(3) {
        let flicker = (x + frame + seed as u32).is_multiple_of(11);
        if flicker {
            let y = ((x * 5 + frame + seed as u32) % height.max(1)).min(height.saturating_sub(1));
            buffer.draw_text(x, y, ".", Style::fg(Rgba::from_rgb_u8(190, 220, 255)));
        }
    }
}

fn draw_pulse_band(buffer: &mut OptimizedBuffer, frame: u32, beacon_x: u32, band_width: u32) {
    let (_, height) = buffer.size();
    let band_y = height / 3;
    let start = beacon_x.saturating_sub(band_width / 2);
    let end = (start + band_width).min(buffer.width());
    for x in start..end {
        let intensity = 120 + (((x + frame) % 9) * 12) as u8;
        buffer.fill_rect(x, band_y, 1, 2, Rgba::from_rgb_u8(30, intensity, 150));
    }
    if band_y > 0 {
        buffer.draw_text(
            beacon_x.min(buffer.width().saturating_sub(1)),
            band_y - 1,
            "*",
            Style::fg(Rgba::from_rgb_u8(255, 240, 180)).with_bold(),
        );
    }
}

fn draw_signal_grid(buffer: &mut OptimizedBuffer, frame: u32, seed: u64, layout: LayoutMode) {
    let (width, height) = buffer.size();
    let top = match layout {
        LayoutMode::Full => 7,
        LayoutMode::Compact => 6,
        LayoutMode::Minimal => 5,
        LayoutMode::TooSmall => 3,
    };

    for y in (top..height.saturating_sub(3)).step_by(3) {
        for x in (4..width.saturating_sub(4)).step_by(6) {
            let ch = if (x + y + frame + seed as u32).is_multiple_of(4) {
                '+'
            } else {
                '·'
            };
            buffer.draw_text(
                x,
                y,
                &ch.to_string(),
                Style::fg(Rgba::from_rgb_u8(70, 110, 150)),
            );
        }
    }
}

fn draw_wave_panel(
    buffer: &mut OptimizedBuffer,
    frame: u32,
    seed: u64,
    layout: LayoutMode,
) -> Vec<u32> {
    let (width, height) = buffer.size();
    if matches!(layout, LayoutMode::TooSmall) {
        buffer.draw_text(
            2,
            height / 2,
            "wow demo needs a larger viewport",
            Style::fg(Rgba::WHITE),
        );
        return vec![0];
    }

    let panel_w = match layout {
        LayoutMode::Full => width / 3,
        LayoutMode::Compact => width / 2,
        LayoutMode::Minimal => width.saturating_sub(8),
        LayoutMode::TooSmall => width.saturating_sub(4),
    }
    .max(18);
    let panel_h = match layout {
        LayoutMode::Full => 12,
        LayoutMode::Compact => 10,
        LayoutMode::Minimal => 8,
        LayoutMode::TooSmall => 6,
    };
    let panel_x = width.saturating_sub(panel_w + 4);
    let panel_y = height.saturating_sub(panel_h + 4);

    buffer.draw_box(
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        BoxStyle::rounded(Style::fg(Rgba::from_rgb_u8(130, 210, 255))),
    );
    buffer.draw_text(
        panel_x + 2,
        panel_y,
        " signal bloom ",
        Style::fg(Rgba::from_rgb_u8(255, 215, 145)).with_bold(),
    );

    let bar_count = panel_w.saturating_sub(6).min(18);
    let max_bar_h = panel_h.saturating_sub(4).max(1);
    let mut bars = Vec::with_capacity(bar_count as usize);

    for idx in 0..bar_count {
        let phase = frame
            .wrapping_mul(7)
            .wrapping_add(idx * 13)
            .wrapping_add(seed as u32);
        let height_units = 1 + (phase % max_bar_h.max(1));
        bars.push(height_units);
        let x = panel_x + 3 + idx;
        for step in 0..height_units {
            let y = panel_y + panel_h - 2 - step;
            let tone = 90 + ((idx * 7 + frame) % 120) as u8;
            buffer.draw_text(
                x,
                y,
                "█",
                Style::fg(Rgba::from_rgb_u8(40, tone, 255u8.saturating_sub(tone / 2))),
            );
        }
    }

    bars
}

fn draw_title_stack(buffer: &mut OptimizedBuffer, frame: u32, layout: LayoutMode) {
    let (width, _) = buffer.size();
    let title = match layout {
        LayoutMode::Full => "AURORA SIGNAL",
        LayoutMode::Compact => "AURORA SIGNAL",
        LayoutMode::Minimal => "AURORA",
        LayoutMode::TooSmall => "WOW",
    };
    let subtitle = match layout {
        LayoutMode::Full => "renderer-first motion study · deterministic showcase",
        LayoutMode::Compact => "renderer-first motion study",
        LayoutMode::Minimal => "deterministic showcase",
        LayoutMode::TooSmall => "",
    };
    let title_x = width.saturating_sub(title.len() as u32) / 2;
    let subtitle_x = width.saturating_sub(subtitle.len() as u32) / 2;

    buffer.draw_text(
        title_x,
        2,
        title,
        Style::fg(Rgba::from_rgb_u8(255, 245, 205)).with_bold(),
    );
    if !subtitle.is_empty() {
        buffer.draw_text(
            subtitle_x,
            4,
            subtitle,
            Style::fg(Rgba::from_rgb_u8(160, 205, 255)),
        );
    }

    let pulse = if frame % 12 < 6 { "live" } else { "sync" };
    buffer.draw_text(
        4,
        2,
        &format!("mode: {pulse}"),
        Style::fg(Rgba::from_rgb_u8(120, 255, 180)),
    );
}

fn draw_footer(buffer: &mut OptimizedBuffer, frame: u32, layout: LayoutMode) {
    let (_, height) = buffer.size();
    let footer_y = height.saturating_sub(2);
    let detail = match layout {
        LayoutMode::Full => format!("layers: pulse · grid · bloom · frame  frame={frame}"),
        LayoutMode::Compact => format!("pulse · grid · bloom  frame={frame}"),
        LayoutMode::Minimal => format!("frame={frame}"),
        LayoutMode::TooSmall => "resize for full wow scene".to_string(),
    };
    buffer.draw_text(
        3,
        footer_y,
        &detail,
        Style::fg(Rgba::from_rgb_u8(150, 170, 205)),
    );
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

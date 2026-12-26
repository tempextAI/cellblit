//! Demo 76: Audio Capture — Level Meter and Buffer Telemetry
//!
//! Bounded port of the upstream `audio-capture-demo` (commit `9eabce7`):
//! captured PCM flows through the bounded capture ring with drop
//! accounting and an input level meter.
//!
//! Headless mode never touches a device: a deterministic synthetic
//! signal runs through the same ring and meter code. Interactive mode
//! captures from the default cpal input device when one exists and shows
//! a graceful message when it does not.
//!
//! Run with: cargo run --all-features --example `76_audio_capture`

// Standard math notation reads clearer than mul_add in signal fixtures.
#![allow(clippy::suboptimal_flops)]

use cellblit as opentui;
use opentui::audio::{CaptureBuffer, CaptureConfig};
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::sync::{Arc, Mutex};

const HELP_TEXT: &str = "76_audio_capture - capture level meter and buffer telemetry

USAGE:
    76_audio_capture [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Capture blocks in headless mode (default: 12)

KEYS (interactive):
    q                       Quit
";

const SAMPLE_RATE: u32 = 48_000;
const CAPACITY_FRAMES: usize = 2_048;
const PUSH_FRAMES: usize = 480;
const READ_FRAMES: usize = 320;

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

const fn capture_config() -> CaptureConfig {
    CaptureConfig {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        capacity_frames: CAPACITY_FRAMES,
    }
}

/// Deterministic synthetic input: a 440 Hz tone with a 97 Hz undertone.
fn synthetic_block(start_frame: u64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|offset| {
            let n = (start_frame + offset as u64) as f32;
            0.6 * (std::f32::consts::TAU * 440.0 * n / SAMPLE_RATE as f32).sin()
                + 0.2 * (std::f32::consts::TAU * 97.0 * n / SAMPLE_RATE as f32).sin()
        })
        .collect()
}

fn meter_bar(value: f32, width: usize) -> String {
    let filled = ((value.clamp(0.0, 1.0) * width as f32).round() as usize).min(width);
    let mut bar = String::with_capacity(width);
    for column in 0..width {
        bar.push(if column < filled { '#' } else { '.' });
    }
    bar
}

/// Render the capture telemetry screen.
fn render_demo(target: &mut OptimizedBuffer, capture: &CaptureBuffer, footer: &str) {
    target.clear(Rgba::from_rgb_hex(0x071018));
    let text = Style::fg(Rgba::from_rgb_hex(0xE2E8F0));
    let accent = Style::fg(Rgba::from_rgb_hex(0x38BDF8));
    let signal = Style::fg(Rgba::from_rgb_hex(0x34D399));
    let warning = Style::fg(Rgba::from_rgb_hex(0xFBBF24));
    let muted = Style::fg(Rgba::from_rgb_hex(0x7C91A3));

    target.draw_text(
        2,
        1,
        "Audio Capture — Input Meter and Ring Telemetry",
        accent,
    );

    let meter = capture.meter();
    target.draw_text(
        2,
        3,
        &format!("PEAK {} {:.3}", meter_bar(meter.peak(), 40), meter.peak()),
        signal,
    );
    target.draw_text(
        2,
        4,
        &format!("RMS  {} {:.3}", meter_bar(meter.rms(), 40), meter.rms()),
        signal,
    );

    let fill = capture.buffered_frames() as f32 / CAPACITY_FRAMES as f32;
    target.draw_text(
        2,
        6,
        &format!(
            "ring {} {}/{} frames",
            meter_bar(fill, 40),
            capture.buffered_frames(),
            CAPACITY_FRAMES
        ),
        text,
    );

    let stats = capture.stats();
    target.draw_text(
        2,
        8,
        &format!(
            "captured={} read={} dropped={} overruns={}",
            stats.frames_captured, stats.frames_read, stats.frames_dropped, stats.overruns
        ),
        if stats.frames_dropped > 0 {
            warning
        } else {
            text
        },
    );
    target.draw_text(2, 10, footer, muted);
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

    let capture = Arc::new(Mutex::new(CaptureBuffer::new(capture_config())));
    let device = opentui::audio::device::start_capture(
        &opentui::audio::device::CpalHost,
        Arc::clone(&capture),
    );
    let footer = match &device {
        Ok(device) => format!(
            "capturing from default input ({} Hz, {} ch) — q quits",
            device.sample_rate(),
            device.channels()
        ),
        Err(error) => format!("no capture device ({error}) — meters stay idle, q quits"),
    };

    let mut key = [0u8; 1];
    loop {
        if let Ok(mut capture) = capture.lock() {
            // Drain the ring the way a consumer would so the buffered
            // gauge shows flow instead of only filling once.
            capture.read_frames(READ_FRAMES);
            render_demo(renderer.buffer(), &capture, &footer);
        }
        renderer.present()?;

        let n = io::stdin().read(&mut key)?;
        // Take terminal probe replies out of the poll: unfiltered, a reply's
        // trailing bytes are typed into the shell after teardown (upstream
        // anomalyco/opentui #1034). A zero-length read is the raw-mode timeout,
        // so release the bytes the filter is holding mid-sequence.
        let pressed = if n > 0 {
            renderer.filter_input(&key[..n])
        } else {
            renderer.take_pending_input()
        };
        if pressed.contains(&b'q') {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(33));
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let blocks = config.max_frames.unwrap_or(12).max(1);

    let mut capture = CaptureBuffer::new(capture_config());
    let mut telemetry = Vec::new();
    let mut source_frame = 0u64;
    for block in 0..blocks {
        // Push faster than we read so the ring eventually overflows and
        // the drop accounting shows up deterministically.
        let pushed = capture.push_frames(&synthetic_block(source_frame, PUSH_FRAMES));
        source_frame += PUSH_FRAMES as u64;
        let (_, frames_read) = capture.read_frames(READ_FRAMES);
        let meter = capture.meter();
        let stats = capture.stats();
        telemetry.push(format!(
            "block={} pushed={} read={} peak={:.3} rms={:.3} buffered={} dropped={} overruns={}",
            block,
            pushed,
            frames_read,
            meter.peak(),
            meter.rms(),
            capture.buffered_frames(),
            stats.frames_dropped,
            stats.overruns
        ));
    }
    // Stop and drain: pushes are rejected, buffered frames stay readable.
    capture.stop();
    let rejected = capture.push_frames(&synthetic_block(source_frame, PUSH_FRAMES));
    let mut drained = 0usize;
    loop {
        let (_, frames_read) = capture.read_frames(READ_FRAMES);
        if frames_read == 0 {
            break;
        }
        drained += frames_read;
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    render_demo(
        &mut buffer,
        &capture,
        "headless — synthetic deterministic input",
    );

    let stats = capture.stats();
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let rows = sample_rows(
        &buffer,
        &[
            1.min(height.saturating_sub(1)),
            3.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            8.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"frames_captured\": {},\n  \"frames_read\": {},\n  \"frames_dropped\": {},\n  \"overruns\": {},\n  \"rejected_after_stop\": {},\n  \"drained_after_stop\": {},\n  \"telemetry\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            blocks,
            width,
            height,
            blocks,
            stats.frames_captured,
            stats.frames_read,
            stats.frames_dropped,
            stats.overruns,
            rejected,
            drained,
            json_string_array(&telemetry),
            non_space_cells,
            json_string_array(&rows),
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

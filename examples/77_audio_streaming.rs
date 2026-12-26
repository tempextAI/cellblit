//! Demo 77: Audio Streaming — Bounded State Machine with Spectrum View
//!
//! Bounded adaptation of the upstream `audio-streaming-demo`: instead of
//! an HTTP/MP3 source, a deterministic synthetic PCM source drives the
//! streaming state machine — buffering thresholds, underruns, and a
//! scripted dropout/reconnect cycle with bounded exponential backoff —
//! while the delivered master mix feeds the hand-rolled FFT spectrum.
//!
//! Headless mode runs a fixed tick script with no clocks, devices, or
//! network; the JSON snapshot is byte-identical across runs.
//!
//! Run with: cargo run --all-features --example `77_audio_streaming`

// Standard math notation reads clearer than mul_add in signal fixtures.
#![allow(clippy::suboptimal_flops)]

use cellblit as opentui;
use opentui::audio::{
    AudioStreamMachine, FFT_SIZE, LevelMeter, ReconnectDecision, ReconnectPolicy, SpectrumAnalyzer,
    SpectrumUpdate, StreamConfig,
};
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "77_audio_streaming - streaming state machine with spectrum view

USAGE:
    77_audio_streaming [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Script ticks in headless mode (default: 24)

KEYS (interactive):
    q                       Quit
";

const SAMPLE_RATE: u32 = 48_000;
const PUSH_FRAMES: usize = 512;
const READ_FRAMES: usize = 384;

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

const fn stream_config() -> StreamConfig {
    StreamConfig {
        channels: 1,
        capacity_frames: 8_192,
        startup_frames: 2_048,
        resume_frames: 1_024,
        reconnect: ReconnectPolicy {
            max_retries: 3,
            initial_delay_ms: 10,
            max_delay_ms: 25,
            backoff_factor: 2,
        },
    }
}

/// Deterministic synthetic broadcast: 440 Hz plus a 1 kHz overtone so
/// two spectrum bands light up.
fn source_block(start_frame: u64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|offset| {
            let n = (start_frame + offset as u64) as f32;
            0.7 * (std::f32::consts::TAU * 440.0 * n / SAMPLE_RATE as f32).sin()
                + 0.25 * (std::f32::consts::TAU * 1_000.0 * n / SAMPLE_RATE as f32).sin()
        })
        .collect()
}

/// One deterministic simulation step shared by both modes.
///
/// The dropout script: the source fails on ticks 8 and 9 (two backoff
/// attempts), recovers on tick 10, and fails once more on tick 16 with
/// recovery on tick 17.
struct Simulation {
    machine: AudioStreamMachine,
    analyzer: SpectrumAnalyzer,
    meter: LevelMeter,
    source_frame: u64,
    window: Vec<f32>,
    events: Vec<String>,
}

impl Simulation {
    fn new() -> Self {
        Self {
            machine: AudioStreamMachine::new(stream_config()),
            analyzer: SpectrumAnalyzer::new(SAMPLE_RATE),
            meter: LevelMeter::new(),
            source_frame: 0,
            window: Vec::with_capacity(FFT_SIZE),
            events: Vec::new(),
        }
    }

    fn tick(&mut self, tick: u64) {
        let dropout = matches!(tick % 24, 8 | 9 | 16);
        let recovery = matches!(tick % 24, 10 | 17);

        if dropout {
            match self.machine.source_error() {
                ReconnectDecision::RetryAfter { attempt, delay_ms } => self.events.push(format!(
                    "t={tick} reconnect attempt={attempt} delay_ms={delay_ms}"
                )),
                ReconnectDecision::GiveUp => self.events.push(format!("t={tick} give_up")),
            }
        } else {
            if recovery {
                self.machine.source_recovered();
                self.events.push(format!("t={tick} recovered"));
            }
            let block = self.source_block_next();
            let accepted = self.machine.push_frames(&block);
            // Keep the synthetic source phase-continuous across
            // backpressure by rewinding whatever was not accepted.
            self.source_frame -= (PUSH_FRAMES - accepted) as u64;
        }

        let mut out = vec![0.0f32; READ_FRAMES];
        let delivered = self.machine.read_frames(&mut out);
        self.meter.process_block(&out);
        self.window.extend_from_slice(&out[..delivered]);
        let excess = self.window.len().saturating_sub(FFT_SIZE);
        if excess > 0 {
            self.window.drain(..excess);
        }
        if delivered > 0 && self.window.len() >= FFT_SIZE {
            let pcm = self.window.clone();
            self.analyzer.update(SpectrumUpdate::Analyze {
                pcm: &pcm,
                channels: 1,
            });
        } else {
            self.analyzer.update(SpectrumUpdate::Decay);
        }
    }

    fn source_block_next(&mut self) -> Vec<f32> {
        let block = source_block(self.source_frame, PUSH_FRAMES);
        self.source_frame += PUSH_FRAMES as u64;
        block
    }

    fn timeline_entry(&self, tick: u64) -> String {
        let stats = self.machine.stats();
        format!(
            "t={} state={} buffered={} played={} underruns={} attempts={}",
            tick,
            stats.state.name(),
            stats.buffered_frames,
            stats.frames_played,
            stats.underruns,
            stats.reconnect_attempts
        )
    }
}

fn meter_bar(value: f32, width: usize) -> String {
    let filled = ((value.clamp(0.0, 1.0) * width as f32).round() as usize).min(width);
    let mut bar = String::with_capacity(width);
    for column in 0..width {
        bar.push(if column < filled { '#' } else { '.' });
    }
    bar
}

/// Render the streaming status screen with the eight-band spectrum.
fn render_demo(target: &mut OptimizedBuffer, sim: &Simulation, footer: &str) {
    target.clear(Rgba::from_rgb_hex(0x071018));
    let text = Style::fg(Rgba::from_rgb_hex(0xE2E8F0));
    let accent = Style::fg(Rgba::from_rgb_hex(0x38BDF8));
    let signal = Style::fg(Rgba::from_rgb_hex(0x34D399));
    let purple = Style::fg(Rgba::from_rgb_hex(0xC4B5FD));
    let muted = Style::fg(Rgba::from_rgb_hex(0x7C91A3));

    target.draw_text(2, 1, "Audio Streaming — Bounded State Machine", accent);

    let stats = sim.machine.stats();
    target.draw_text(
        2,
        3,
        &format!(
            "state={} buffered={}/{} underruns={} attempts={}",
            stats.state.name(),
            stats.buffered_frames,
            stats.capacity_frames,
            stats.underruns,
            stats.reconnect_attempts
        ),
        text,
    );

    target.draw_text(
        2,
        5,
        &format!(
            "PEAK {} {:.3}",
            meter_bar(sim.meter.peak(), 40),
            sim.meter.peak()
        ),
        signal,
    );
    target.draw_text(
        2,
        6,
        &format!(
            "RMS  {} {:.3}",
            meter_bar(sim.meter.rms(), 40),
            sim.meter.rms()
        ),
        signal,
    );

    // Eight-band spectrum: one column of height 8 per band.
    let bands = sim.analyzer.bands();
    let base_y = 16u32;
    let labels = ["63", "160", "400", "1k", "2.5k", "6k", "12k", "16k"];
    for (band, level) in bands.iter().enumerate() {
        let x = 2 + band as u32 * 6;
        let height = ((level.clamp(0.0, 1.0) * 8.0).round() as u32).min(8);
        for row in 0..height {
            target.draw_text(x, base_y - row, "####", purple);
        }
        target.draw_text(x, base_y + 1, labels[band], muted);
    }

    target.draw_text(2, base_y + 3, footer, muted);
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

    let mut sim = Simulation::new();
    let mut tick = 0u64;
    let footer = "synthetic source with scripted dropouts — q quits";

    let mut key = [0u8; 1];
    loop {
        sim.tick(tick);
        tick += 1;
        render_demo(renderer.buffer(), &sim, footer);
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
    let ticks = config.max_frames.unwrap_or(24).max(1);

    let mut sim = Simulation::new();
    let mut timeline = Vec::new();
    for tick in 0..ticks {
        sim.tick(tick);
        timeline.push(sim.timeline_entry(tick));
    }
    // Wind down: a clean end of stream drains the buffer to `ended`.
    sim.machine.source_ended();
    let mut drain_reads = 0u32;
    let mut out = vec![0.0f32; READ_FRAMES];
    while sim.machine.read_frames(&mut out) > 0 && drain_reads < 64 {
        drain_reads += 1;
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    render_demo(&mut buffer, &sim, "headless — deterministic dropout script");

    let stats = sim.machine.stats();
    let bands: Vec<String> = sim
        .analyzer
        .bands()
        .iter()
        .map(|band| format!("{band:.3}"))
        .collect();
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
            5.min(height.saturating_sub(1)),
            16.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"final_state\": \"{}\",\n  \"frames_pushed\": {},\n  \"frames_played\": {},\n  \"underruns\": {},\n  \"reconnect_attempts\": {},\n  \"drain_reads\": {},\n  \"events\": {},\n  \"timeline\": {},\n  \"spectrum_bands\": [{}],\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            ticks,
            width,
            height,
            ticks,
            stats.state.name(),
            stats.frames_pushed,
            stats.frames_played,
            stats.underruns,
            stats.reconnect_attempts,
            drain_reads,
            json_string_array(&sim.events),
            json_string_array(&timeline),
            bands.join(", "),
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

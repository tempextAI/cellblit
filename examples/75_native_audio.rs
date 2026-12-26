//! Demo 75: Native Audio — WAV Mixer with Sound Groups and Level Meters
//!
//! Bounded port of the upstream `native-audio-demo`: in-code WAV fixtures
//! are decoded by the hand-rolled parser, mixed through the deterministic
//! engine core with sound groups and per-voice gain/pan, and displayed as
//! peak/RMS level meters with mix-tap telemetry.
//!
//! Headless mode never touches a device: it mixes a fixed number of
//! blocks through the pure core. Interactive mode plays through cpal when
//! an output device exists and falls back to headless mixing with a
//! message when it does not.
//!
//! Run with: cargo run --all-features --example `75_native_audio`

// Standard math notation reads clearer than mul_add in signal fixtures.
#![allow(clippy::suboptimal_flops)]

use cellblit as opentui;
use opentui::audio::{AudioEngine, PlayOptions, encode_pcm16_wav};
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::sync::{Arc, Mutex};

const HELP_TEXT: &str = "75_native_audio - WAV mixer with sound groups and level meters

USAGE:
    75_native_audio [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Mixed blocks in headless mode (default: 8)

KEYS (interactive):
    q                       Quit
    s                       Replay the sound-effect fixture
";

const SAMPLE_RATE: u32 = 48_000;
const BLOCK_FRAMES: usize = 512;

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

/// The looping music-bed fixture: a soft 440 Hz tone.
fn melody_wav() -> Vec<u8> {
    let samples: Vec<f32> = (0..2400)
        .map(|n| 0.5 * (std::f32::consts::TAU * 440.0 * n as f32 / SAMPLE_RATE as f32).sin())
        .collect();
    encode_pcm16_wav(&samples, 1, SAMPLE_RATE)
}

/// The one-shot effect fixture: a decaying 220 Hz burst.
fn pulse_wav() -> Vec<u8> {
    let samples: Vec<f32> = (0..1200)
        .map(|n| {
            let envelope = 1.0 - n as f32 / 1200.0;
            0.8 * envelope * (std::f32::consts::TAU * 220.0 * n as f32 / SAMPLE_RATE as f32).sin()
        })
        .collect();
    encode_pcm16_wav(&samples, 1, SAMPLE_RATE)
}

struct DemoEngine {
    engine: AudioEngine,
    pulse_sound: opentui::audio::engine::SoundId,
    sfx_group: opentui::audio::engine::GroupId,
}

/// Build the canonical demo engine: two decoded WAV fixtures in two
/// groups, one looping voice, one one-shot voice, mix tap enabled.
fn build_engine() -> DemoEngine {
    let mut engine = AudioEngine::new(SAMPLE_RATE);
    let melody = engine
        .load_sound_wav(&melody_wav())
        .expect("in-code melody fixture is valid PCM16");
    let pulse = engine
        .load_sound_wav(&pulse_wav())
        .expect("in-code pulse fixture is valid PCM16");

    let music = engine.group("music");
    let sfx = engine.group("sfx");
    engine.set_group_volume(music, 0.8);
    engine.set_group_volume(sfx, 1.0);

    engine.start_mixer();
    engine.enable_tap(4096);
    engine.play(
        melody,
        &PlayOptions {
            volume: 0.9,
            pan: -0.25,
            looped: true,
            group: Some(music),
        },
    );
    engine.play(
        pulse,
        &PlayOptions {
            volume: 1.0,
            pan: 0.4,
            looped: false,
            group: Some(sfx),
        },
    );
    DemoEngine {
        engine,
        pulse_sound: pulse,
        sfx_group: sfx,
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

/// Render the mixer status screen.
fn render_demo(target: &mut OptimizedBuffer, engine: &AudioEngine, footer: &str) {
    target.clear(Rgba::from_rgb_hex(0x071018));
    let text = Style::fg(Rgba::from_rgb_hex(0xE2E8F0));
    let accent = Style::fg(Rgba::from_rgb_hex(0x38BDF8));
    let signal = Style::fg(Rgba::from_rgb_hex(0x34D399));
    let muted = Style::fg(Rgba::from_rgb_hex(0x7C91A3));

    target.draw_text(2, 1, "Native Audio — WAV Mixer", accent);
    target.draw_text(2, 3, "groups: music (gain 0.80)   sfx (gain 1.00)", text);

    let meter = engine.meter();
    target.draw_text(
        2,
        5,
        &format!("PEAK {} {:.3}", meter_bar(meter.peak(), 40), meter.peak()),
        signal,
    );
    target.draw_text(
        2,
        6,
        &format!("RMS  {} {:.3}", meter_bar(meter.rms(), 40), meter.rms()),
        signal,
    );

    let stats = engine.stats();
    target.draw_text(
        2,
        8,
        &format!(
            "frames_mixed={} voices_active={} sounds_loaded={} master={:.2}",
            stats.frames_mixed, stats.voices_active, stats.sounds_loaded, stats.master_volume
        ),
        text,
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

    let demo = build_engine();
    let pulse_sound = demo.pulse_sound;
    let sfx_group = demo.sfx_group;
    let engine = Arc::new(Mutex::new(demo.engine));

    // With a real output device the callback pulls frames from the shared
    // engine; without one the UI loop mixes so the meters still move.
    let playback = opentui::audio::device::start_playback(
        &opentui::audio::device::CpalHost,
        Arc::clone(&engine),
    );
    let footer = match &playback {
        Ok(device) => format!(
            "playing on default output ({} Hz, {} ch) — q quits, s replays sfx",
            device.sample_rate(),
            device.channels()
        ),
        Err(error) => format!("no playback device ({error}) — mixing headlessly, q quits"),
    };

    let mut key = [0u8; 1];
    'ui: loop {
        if let Ok(mut engine) = engine.lock() {
            if playback.is_err() {
                engine.mix_frames(1600, 2);
            }
            render_demo(renderer.buffer(), &engine, &footer);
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
        for byte in pressed {
            match byte {
                b'q' => break 'ui,
                b's' => {
                    if let Ok(mut engine) = engine.lock() {
                        engine.play(
                            pulse_sound,
                            &PlayOptions {
                                volume: 1.0,
                                pan: 0.4,
                                looped: false,
                                group: Some(sfx_group),
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(33));
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let blocks = config.max_frames.unwrap_or(8).max(1);

    let mut demo = build_engine();
    let mut meter_samples = Vec::new();
    for block in 0..blocks {
        demo.engine.mix_frames(BLOCK_FRAMES, 2);
        let meter = demo.engine.meter();
        let stats = demo.engine.stats();
        meter_samples.push(format!(
            "block={} peak={:.3} rms={:.3} voices={}",
            block,
            meter.peak(),
            meter.rms(),
            stats.voices_active
        ));
    }
    let (tap_frames, tap_read) = demo
        .engine
        .read_tap_frames(128, 2)
        .expect("tap enabled by build_engine");
    let tap_signal = tap_frames.iter().any(|sample| sample.abs() > 0.001);

    let mut buffer = OptimizedBuffer::new(width, height);
    render_demo(
        &mut buffer,
        &demo.engine,
        "headless — deterministic fixture mix",
    );

    let stats = demo.engine.stats();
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
            5.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            8.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"frames_mixed\": {},\n  \"voices_active\": {},\n  \"sounds_loaded\": {},\n  \"tap_frames_read\": {},\n  \"tap_has_signal\": {},\n  \"meter_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            blocks,
            width,
            height,
            blocks,
            stats.frames_mixed,
            stats.voices_active,
            stats.sounds_loaded,
            tap_read,
            tap_signal,
            json_string_array(&meter_samples),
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

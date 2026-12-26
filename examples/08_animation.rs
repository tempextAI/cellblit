//! Example 08: Simple Animation Loop and Timeline
//!
//! Demonstrates:
//! - A basic render loop with timing
//! - Moving a character across the screen
//! - Frame pacing with sleep
//! - A keyframe timeline: named tracks sampled by absolute time, with easing
//!   between keyframes and optional looping

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::time::{Duration, Instant};

const HELP_TEXT: &str = "08_animation - imported animation demo

USAGE:
    08_animation [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit frames (default interactive: time-based, headless: 8)
    --seed <N>              Deterministic animation seed (default: 0)
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
    seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: None,
            seed: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct AnimationState {
    x: u32,
    baseline: u32,
}

/// How a value moves between two keyframes.
#[derive(Clone, Copy, Debug)]
enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
}

impl Easing {
    /// Shape a normalized 0..=1 progress.
    fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => t.mul_add(-t, 2.0 * t),
            Self::EaseInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    (-2.0 * t).mul_add(t, 4.0f32.mul_add(t, -1.0))
                }
            }
        }
    }
}

/// A value the track holds at a point in time, and the easing used to reach it.
#[derive(Clone, Copy, Debug)]
struct Keyframe {
    at_ms: u64,
    value: f32,
    easing: Easing,
}

/// A named sequence of keyframes, sampled by absolute time.
#[derive(Clone, Debug)]
struct Track {
    name: &'static str,
    keys: &'static [Keyframe],
}

impl Track {
    /// The track's value at `ms`. Before the first keyframe and after the last
    /// one the track holds that keyframe's value, so a sample is always defined.
    fn value_at(&self, ms: u64) -> f32 {
        let Some(first) = self.keys.first() else {
            return 0.0;
        };
        if ms <= first.at_ms {
            return first.value;
        }
        for pair in self.keys.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if ms <= to.at_ms {
                let span = (to.at_ms - from.at_ms).max(1);
                // Progress within this pair, then shaped by the target's easing.
                let t = (ms - from.at_ms) as f32 / span as f32;
                let eased = to.easing.apply(t);
                return (to.value - from.value).mul_add(eased, from.value);
            }
        }
        self.keys.last().map_or(0.0, |key| key.value)
    }
}

/// Several tracks sharing one clock.
#[derive(Clone, Debug)]
struct Timeline {
    duration_ms: u64,
    looping: bool,
    tracks: &'static [Track],
}

impl Timeline {
    /// Every track's value at `ms`, wrapping the clock when the timeline loops.
    fn sample(&self, ms: u64) -> Vec<(&'static str, f32)> {
        let at = if self.looping && self.duration_ms > 0 {
            ms % self.duration_ms
        } else {
            ms.min(self.duration_ms)
        };
        self.tracks
            .iter()
            .map(|track| (track.name, track.value_at(at)))
            .collect()
    }
}

/// The demo timeline: a two-second loop moving a sprite, fading a bar, and
/// growing a radius, each with a different easing.
const TIMELINE: Timeline = Timeline {
    duration_ms: 2000,
    looping: true,
    tracks: &[
        Track {
            name: "x",
            keys: &[
                Keyframe {
                    at_ms: 0,
                    value: 0.0,
                    easing: Easing::Linear,
                },
                Keyframe {
                    at_ms: 1000,
                    value: 1.0,
                    easing: Easing::EaseInOut,
                },
                Keyframe {
                    at_ms: 2000,
                    value: 0.0,
                    easing: Easing::EaseInOut,
                },
            ],
        },
        Track {
            name: "fade",
            keys: &[
                Keyframe {
                    at_ms: 0,
                    value: 1.0,
                    easing: Easing::Linear,
                },
                Keyframe {
                    at_ms: 2000,
                    value: 0.0,
                    easing: Easing::EaseOut,
                },
            ],
        },
        Track {
            name: "radius",
            keys: &[
                Keyframe {
                    at_ms: 0,
                    value: 0.0,
                    easing: Easing::Linear,
                },
                Keyframe {
                    at_ms: 500,
                    value: 1.0,
                    easing: Easing::EaseIn,
                },
                Keyframe {
                    at_ms: 2000,
                    value: 0.2,
                    easing: Easing::Linear,
                },
            ],
        },
    ],
};

fn text_len_u32(text: &str) -> u32 {
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

fn center_x(width: u32, text: &str) -> u32 {
    width.saturating_sub(text_len_u32(text)) / 2
}

fn draw_text(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    text: &str,
    style: Style,
) {
    if y < height && x < width {
        buffer.draw_text(x, y, text, style);
    }
}

fn step_from_dt(speed: u32, dt: Duration) -> u32 {
    let ms = u32::try_from(dt.as_millis().min(u128::from(u32::MAX))).unwrap_or(u32::MAX);
    let step = speed.saturating_mul(ms) / 1000;
    step.max(1)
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

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;

    if config.headless {
        return run_headless(&config);
    }

    run_interactive(&config)
}

fn run_interactive(config: &Config) -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let baseline = height.saturating_sub(6).max(6);

    let mut x = 2u32.saturating_add((config.seed as u32) % width.saturating_sub(4).max(1));
    let mut dir = 1i32;
    let speed = 25u32;

    let mut last = Instant::now();
    let start = Instant::now();

    while start.elapsed() < Duration::from_secs(6) {
        let now = Instant::now();
        let dt = now.saturating_duration_since(last);
        last = now;

        let step = step_from_dt(speed, dt);
        (x, dir) = advance_position(x, dir, width, step);

        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let sample = TIMELINE.sample(elapsed_ms);
        {
            let b = renderer.buffer();
            render_animation_frame(b, width, height, AnimationState { x, baseline });
            draw_timeline(b, width, height, 5, elapsed_ms, &sample);
            // The "x" track drives a second sprite, so the timeline is visibly
            // steering something rather than only reporting numbers.
            let track_x = 2 + (sample[0].1 * width.saturating_sub(5) as f32) as u32;
            draw_text(
                b,
                width,
                height,
                track_x,
                baseline.saturating_sub(2),
                "◆",
                Style::fg(Rgba::from_rgb_hex(0xE84118)).with_bold(),
            );
        }
        renderer.present()?;
        std::thread::sleep(Duration::from_millis(16));
    }

    // VMIN=0/VTIME=1 makes read() non-blocking (see terminal::raw); loop until a
    // real keypress arrives so the final frame holds instead of exiting instantly.
    // Take terminal probe replies out of the wait: unfiltered, a reply ends it
    // before any key is pressed and its trailing bytes are typed into the shell
    // after teardown (upstream anomalyco/opentui #1034).
    let mut key = [0u8; 1];
    loop {
        let n = io::stdin().read(&mut key)?;
        // A zero-length read is the raw-mode timeout, so release the bytes the
        // filter is holding mid-sequence, or a lone ESC never ends the wait.
        let pressed = if n > 0 {
            renderer.filter_input(&key[..n])
        } else {
            renderer.take_pending_input()
        };
        if !pressed.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let mut buffer = OptimizedBuffer::new(width, height);
    let baseline = height.saturating_sub(6).max(6);
    let frames = config.max_frames.unwrap_or(8).max(1);
    let mut x = 2u32.saturating_add((config.seed as u32) % width.saturating_sub(4).max(1));
    let mut dir = 1i32;

    for _ in 0..frames {
        (x, dir) = advance_position(x, dir, width, 1);
        render_animation_frame(&mut buffer, width, height, AnimationState { x, baseline });
    }

    // Timeline scenario: fixed sample times, so the eased values and the drawn
    // bars are byte-identical between runs. The last time is past the loop
    // point, which is what proves the wrap.
    let mut timeline_samples = Vec::new();
    for ms in [0u64, 250, 500, 1000, 1750, 2000, 2500] {
        let sample = TIMELINE.sample(ms);
        let values = sample
            .iter()
            .map(|(name, value)| format!("{name}={value:.3}"))
            .collect::<Vec<_>>()
            .join(" ");
        timeline_samples.push(format!("t={ms}ms {values}"));
    }
    let mut timeline_buffer = OptimizedBuffer::new(width, height);
    let sample = TIMELINE.sample(500);
    render_animation_frame(
        &mut timeline_buffer,
        width,
        height,
        AnimationState { x, baseline },
    );
    draw_timeline(&mut timeline_buffer, width, height, 5, 500, &sample);
    timeline_samples.extend(sample_rows(&timeline_buffer, &[5, 6, 7, 8]));

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[1, baseline, height.saturating_sub(2)]);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"seed\": {},\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"sprite_x\": {},\n  \"direction\": {},\n  \"baseline\": {},\n  \"timeline_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            config.seed,
            frames,
            width,
            height,
            frames,
            x,
            dir,
            baseline,
            json_string_array(&timeline_samples),
            non_space_cells,
            json_string_array(&sample_rows),
        );
    }

    Ok(())
}

const fn advance_position(x: u32, dir: i32, width: u32, step: u32) -> (u32, i32) {
    let mut x = x;
    let mut dir = dir;

    if dir > 0 {
        x = x.saturating_add(step);
        if x >= width.saturating_sub(3) {
            dir = -1;
            x = width.saturating_sub(3);
        }
    } else {
        x = x.saturating_sub(step);
        if x <= 2 {
            dir = 1;
            x = 2;
        }
    }

    (x, dir)
}

/// Draw one bar per timeline track: the name, the value, and a filled bar.
fn draw_timeline(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    y0: u32,
    ms: u64,
    sample: &[(&'static str, f32)],
) {
    let label_style = Style::fg(Rgba::from_rgb_hex(0x7BDFF2));
    let bar_style = Style::fg(Rgba::from_rgb_hex(0xFBC531));
    draw_text(
        buffer,
        width,
        height,
        2,
        y0,
        &format!("timeline t={ms}ms loop={}", TIMELINE.duration_ms),
        label_style,
    );
    let bar_width = width.saturating_sub(20).min(40).max(1);
    for (i, (name, value)) in sample.iter().enumerate() {
        let y = y0 + 1 + i as u32;
        let filled = (value.clamp(0.0, 1.0) * bar_width as f32).round() as u32;
        draw_text(
            buffer,
            width,
            height,
            2,
            y,
            &format!("{name:<8}{value:>6.3} "),
            label_style,
        );
        let bar: String = "█".repeat(filled as usize);
        draw_text(buffer, width, height, 17, y, &bar, bar_style);
    }
}

fn render_animation_frame(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    state: AnimationState,
) {
    buffer.clear(Rgba::from_rgb_hex(0x0F111A));

    let title = "Simple Animation";
    let title_x = center_x(width, title);
    draw_text(
        buffer,
        width,
        height,
        title_x,
        1,
        title,
        Style::fg(Rgba::from_rgb_hex(0x4CD137)).with_bold(),
    );

    draw_text(
        buffer,
        width,
        height,
        2,
        3,
        "Rendering a moving sprite at ~25 cells/sec",
        Style::fg(Rgba::WHITE),
    );

    draw_text(
        buffer,
        width,
        height,
        state.x,
        state.baseline,
        "●",
        Style::fg(Rgba::from_rgb_hex(0xFBC531)).with_bold(),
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

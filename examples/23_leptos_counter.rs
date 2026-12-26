//! Demo 23: Framework Adapter — Leptos Counter
//!
//! Demonstrates the Genesis framework adapter by rendering a simple
//! counter component via `LeptosAdapter`. The counter value is held in an
//! `opentui::ReactiveState<i32>`, so each mutation marks the state dirty
//! before the frame is rebuilt — the reactive primitive the Leptos/Dioxus
//! adapters build on. Cycle the value with ↑/↓ or +/-; the headless path
//! enumerates the [min, 0, max] bounds.
//!
//! Run with: cargo run --example `23_leptos_counter` --features framework-leptos

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::framework::leptos::LeptosAdapter;
use opentui::framework::{FrameworkAdapter, RenderCommand};
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, ReactiveState, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "23_leptos_counter - Leptos counter framework-adapter demo

USAGE:
    23_leptos_counter [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Counter bounds. Distinct min/zero/max so the [min, 0, max] edge
/// scenarios each render different text.
const COUNTER_MIN: i32 = -10;
const COUNTER_MAX: i32 = 42;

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

#[derive(Clone, Debug)]
struct CounterRenderMetrics {
    counter_texts: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Build the render commands for the counter at `count`. Mirrors the
/// original demo's component layout (boxed counter + controls line).
fn counter_commands(count: i32) -> Vec<RenderCommand> {
    vec![
        // Counter value
        RenderCommand::Text {
            x: 4,
            y: 2,
            text: format!("Counter: {count}"),
            fg: Rgba::from_rgb_hex(0xFF6B6B),
            bg: Rgba::BLACK,
        },
        // Separator line
        RenderCommand::Text {
            x: 4,
            y: 3,
            text: "───".into(),
            fg: Rgba::from_rgb_hex(0x4A4A6A),
            bg: Rgba::BLACK,
        },
        // Controls
        RenderCommand::Text {
            x: 4,
            y: 5,
            text: "[ + ] Increment  [ - ] Decrement  [ q ] Quit".into(),
            fg: Rgba::from_rgb_hex(0xC9D1D9),
            bg: Rgba::BLACK,
        },
        // Box around the counter
        RenderCommand::Box {
            x: 1,
            y: 1,
            width: 40,
            height: 6,
            fg: Rgba::from_rgb_hex(0x4ECDC4),
        },
    ]
}

/// Render the counter at `count` into `target` via the Leptos adapter.
fn render_counter(target: &mut OptimizedBuffer, count: i32) {
    let mut adapter = LeptosAdapter::new();
    adapter.set_commands(counter_commands(count));
    adapter.render_to_buffer(target);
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

    // Counter value lives in a ReactiveState; each mutation marks it dirty,
    // which is the signal a reactive render loop drains before repainting.
    let mut count = ReactiveState::new(0_i32);

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        {
            let b = renderer.buffer();
            render_counter(b, *count.get());
            // Drain the dirty flag now that we've repainted.
            count.take_dirty();
            let footer_y = height.saturating_sub(1);
            if footer_y < height && 2 < width {
                b.draw_text(
                    2,
                    footer_y,
                    "↑/+ inc · ↓/- dec · q quit",
                    Style::fg(Rgba::from_rgb_hex(0x8B949E)),
                );
            }
        }
        renderer.present()?;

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
        if input.is_empty() {
            continue;
        }
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Up | KeyCode::Char('+') => {
                        count.update(|c| *c = (*c + 1).min(COUNTER_MAX));
                    }
                    KeyCode::Down | KeyCode::Char('-') => {
                        count.update(|c| *c = (*c - 1).max(COUNTER_MIN));
                    }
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

    // Enumerate the [min, 0, max] bounds, driving each value through the
    // reactive state so the dirty/observe path is exercised in headless too.
    let scenarios = [COUNTER_MIN, 0, COUNTER_MAX];
    let mut counter_texts = Vec::new();
    for value in scenarios {
        let mut state = ReactiveState::new(0_i32);
        state.set(value);
        debug_assert!(state.is_dirty(), "set must mark reactive state dirty");
        state.take_dirty();
        counter_texts.push(format!("Counter: {}", *state.get()));
    }

    // Render the zero state into the config-sized buffer for cell metrics.
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_counter(&mut buffer, 0);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            1,
            2.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
        ],
    );

    let metrics = CounterRenderMetrics {
        counter_texts,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"counter_texts\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.counter_texts),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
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

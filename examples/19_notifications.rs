//! Demo 19: Terminal Desktop Notifications (OSC 9 and OSC 777)
//!
//! Demonstrates the two desktop-notification sequences terminals accept,
//! built with the crate's own emitters in `opentui::ansi::notify`:
//!
//! - OSC 9 carries a single body field.
//! - OSC 777 carries a separate title and body.
//!
//! Both close with ST (`ESC \`), the terminator this crate uses for OSC 8
//! hyperlinks and window titles.
//!
//! Each notification in the queue is rendered with its title, body, both
//! sequences shown escaped, and their byte counts. Nothing is written to the
//! terminal as a live notification: the demo shows the bytes rather than
//! emitting them, so both modes stay deterministic. An application that does
//! want to notify should use the gated emitters
//! (`notify_osc9_if_supported`, `write_notify_osc777`), which write nothing
//! to a terminal that would print the sequence instead of acting on it.
//!
//! Cycle through the queue interactively; the headless path enumerates every
//! notification plus the empty-queue edge.
//!
//! Run with: cargo run --example `19_notifications`

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::ansi::notify::{notify_osc9, notify_osc777};
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "19_notifications - OSC 9 and OSC 777 desktop notification demo

USAGE:
    19_notifications [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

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
struct NotificationsRenderMetrics {
    notification_texts: Vec<String>,
    notification_badges: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

const fn notifications() -> [(&'static str, &'static str); 4] {
    [
        ("Quick Ping", "OpenTUI notification ping delivered."),
        ("Build Complete", "The example build finished successfully."),
        (
            "Task Finished",
            "The simulated background task is complete.",
        ),
        (
            "Action Required",
            "A task is waiting for your input in the terminal.",
        ),
    ]
}

/// Show a sequence's bytes as printable text.
///
/// Both modes display sequences instead of emitting them, so the escaped form
/// is what reaches the screen and the headless output. ESC becomes `\x1b` and
/// a literal backslash is doubled, so the ST terminator reads as `\x1b\\`.
fn escape_sequence(sequence: &str) -> String {
    let mut out = String::with_capacity(sequence.len() + 8);
    for ch in sequence.chars() {
        match ch {
            '\x1b' => out.push_str("\\x1b"),
            '\\' => out.push_str("\\\\"),
            _ => out.push(ch),
        }
    }
    out
}

/// Render the notification at `idx` (or the empty-queue state when `idx`
/// is past the end) into `target` with title, body, both escaped sequences,
/// their byte counts, and the queue badge.
fn render_notification(target: &mut OptimizedBuffer, width: u32, height: u32, idx: usize) {
    target.clear(Rgba::from_rgb_hex(0x0D1117));

    let notes = notifications();
    let count = notes.len();

    let title_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    draw_text(
        target,
        width,
        height,
        2,
        0,
        "Terminal Desktop Notifications",
        title_style,
    );

    let header_style = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    draw_text(
        target,
        width,
        height,
        2,
        1,
        "OSC 9 ; [body] ST   |   OSC 777 ; notify ; [title] ; [body] ST",
        header_style,
    );

    // Badge shows queue position, e.g. "[ 2/4 ]" or "[ 0/4 ]" when empty.
    let shown = if idx < count { idx + 1 } else { 0 };
    let badge = format!("[ {shown}/{count} ]");
    let badge_style = Style::fg(Rgba::from_rgb_hex(0x4ECDC4)).with_bold();
    draw_text(target, width, height, 2, 3, &badge, badge_style);

    if idx >= count {
        // Empty-queue edge: nothing left to show.
        draw_text(
            target,
            width,
            height,
            2,
            5,
            "(notification queue empty)",
            Style::fg(Rgba::from_rgb_hex(0xE94560)),
        );
        return;
    }

    let (title, body) = notes[idx];
    // The library emitters are the single source of these bytes; the demo
    // never hand-builds a sequence, so what it documents is what it shows.
    let osc9 = notify_osc9(body);
    let osc777 = notify_osc777(title, body);

    let label_style = Style::fg(Rgba::from_rgb_hex(0x74B9FF)).with_bold();
    let value_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));

    draw_text(target, width, height, 2, 5, "Title:", label_style);
    draw_text(target, width, height, 11, 5, title, value_style);

    draw_text(target, width, height, 2, 6, "Body:", label_style);
    draw_text(target, width, height, 11, 6, body, value_style);

    draw_text(target, width, height, 2, 7, "OSC 9:", label_style);
    draw_text(
        target,
        width,
        height,
        11,
        7,
        &escape_sequence(&osc9),
        value_style,
    );

    draw_text(target, width, height, 2, 8, "OSC 777:", label_style);
    draw_text(
        target,
        width,
        height,
        11,
        8,
        &escape_sequence(&osc777),
        value_style,
    );

    draw_text(target, width, height, 2, 9, "Bytes:", label_style);
    let bytes = format!("{} / {}", osc9.len(), osc777.len());
    draw_text(target, width, height, 11, 9, &bytes, value_style);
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
    let count = notifications().len();

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut idx: usize = 0;

    loop {
        {
            let b = renderer.buffer();
            render_notification(b, width, height, idx);
            let footer_y = height.saturating_sub(1);
            draw_text(
                b,
                width,
                height,
                2,
                footer_y,
                "space/→ next · ← prev · q quit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
            );
        }
        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        if n == 0 {
            continue;
        }
        // Take terminal probe replies out before the parser sees them,
        // otherwise they are typed into the demo and, after teardown, into the
        // shell (upstream anomalyco/opentui #1034). This read blocks, so bytes
        // the filter holds mid-sequence are released on the following read.
        let input = renderer.filter_input(&buf[..n]);
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Left => idx = idx.saturating_sub(1),
                    KeyCode::Right | KeyCode::Char(' ') => idx = (idx + 1).min(count - 1),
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

    let notes = notifications();

    // Each notification's rendered text + badge, including the empty-queue
    // edge (index == count) as a final scenario.
    let mut notification_texts = Vec::new();
    let mut notification_badges = Vec::new();
    for idx in 0..=notes.len() {
        if idx < notes.len() {
            let (title, body) = notes[idx];
            notification_texts.push(format!(
                "{title} | {body} | {} / {}",
                notify_osc9(body).len(),
                notify_osc777(title, body).len()
            ));
            notification_badges.push(format!("[ {}/{} ]", idx + 1, notes.len()));
        } else {
            notification_texts.push("(notification queue empty)".to_string());
            notification_badges.push(format!("[ 0/{} ]", notes.len()));
        }
    }

    // Render the first notification into the config-sized buffer for metrics.
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_notification(&mut buffer, width, height, 0);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    // Rows 7 and 8 carry the emitted sequences and row 1 the documented
    // protocol, so the snapshot fails if the two ever drift apart again.
    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            1.min(height.saturating_sub(1)),
            3.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            7.min(height.saturating_sub(1)),
            8.min(height.saturating_sub(1)),
        ],
    );

    let metrics = NotificationsRenderMetrics {
        notification_texts,
        notification_badges,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"notification_texts\": {},\n  \"notification_badges\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.notification_texts),
            json_string_array(&metrics.notification_badges),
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

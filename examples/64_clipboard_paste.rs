//! Demo 64: OSC 52 Clipboard Copy + Bracketed Paste
//!
//! Ports the upstream `clipboard-paste-demo.ts`: an event log panel records
//! copy and paste activity, the OSC 52 base64 transport for a sample payload
//! is documented (shown escaped, never emitted, in headless mode), and the
//! [`opentui::input::InputParser`] bracketed-paste path is exercised with
//! scripted marker bytes. Interactive mode emits a real OSC 52 copy on 'c'
//! and logs incoming paste events.
//!
//! Run with: cargo run --example `64_clipboard_paste`

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use cellblit as opentui;
use opentui::ansi::{BRACKETED_PASTE_OFF, BRACKETED_PASTE_ON};
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode, ParseError};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read, Write};

const HELP_TEXT: &str = "64_clipboard_paste - OSC 52 copy and bracketed paste demo

USAGE:
    64_clipboard_paste [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Payload copied to the clipboard by the scripted and interactive flows.
const COPY_PAYLOAD: &str = "cellblit OSC 52 sample";

/// Scripted paste input: bracketed-paste markers around UTF-8 content.
const PASTE_SCRIPT: &[u8] = "\x1b[200~pasted line \u{1F4CB}\x1b[201~".as_bytes();

/// Most log lines kept on screen in interactive mode.
const MAX_LOG_LINES: usize = 12;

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

/// Build the OSC 52 copy sequence: base64 payload targeted at clipboard 'c'.
fn osc52_copy_sequence(payload: &str) -> String {
    format!("\x1b]52;c;{}\x07", STANDARD.encode(payload.as_bytes()))
}

/// The OSC 52 clear request: a non-base64 payload empties the clipboard.
const fn osc52_clear_sequence() -> &'static str {
    "\x1b]52;c;!\x07"
}

/// Rewrite ESC and BEL bytes so a sequence can be shown as printable text.
fn escape_osc(seq: &str) -> String {
    let mut out = String::with_capacity(seq.len() + 8);
    for ch in seq.chars() {
        match ch {
            '\x1b' => out.push_str("\\x1b"),
            '\x07' => out.push_str("\\x07"),
            _ => out.push(ch),
        }
    }
    out
}

/// Control-safe preview of pasted text, truncated to 40 characters.
fn paste_preview(content: &str) -> String {
    content
        .chars()
        .map(|ch| if ch.is_control() { '\u{B7}' } else { ch })
        .take(40)
        .collect()
}

/// Feed `input` through the parser and describe every event it produces.
///
/// The start marker arms paste mode and reports `Incomplete`; the parser
/// contract is to retry with the same bytes, which then yields the paste.
fn trace_paste_parse(input: &[u8]) -> Vec<String> {
    let mut parser = InputParser::new();
    let mut trace = Vec::new();
    let mut off = 0;
    let mut retried = false;
    while off < input.len() {
        match parser.parse(&input[off..]) {
            Ok((Event::Paste(paste), used)) => {
                off += used;
                retried = false;
                trace.push(format!(
                    "paste len={} content={}",
                    paste.content.len(),
                    paste_preview(&paste.content)
                ));
            }
            Ok((other, used)) => {
                off += used;
                retried = false;
                trace.push(format!("other_event={other:?}"));
            }
            Err(ParseError::Incomplete) if !retried => {
                retried = true;
                trace.push("incomplete (paste mode armed, retrying)".to_string());
            }
            Err(err) => {
                trace.push(format!("parse_error={err:?}"));
                break;
            }
        }
    }
    trace
}

/// Render the protocol panel plus the event log.
fn render_scene(target: &mut OptimizedBuffer, width: u32, height: u32, log: &[String]) {
    target.clear(Rgba::from_rgb_hex(0x08111F));

    let title_style = Style::fg(Rgba::from_rgb_hex(0x22D3EE)).with_bold();
    draw_text(
        target,
        width,
        height,
        2,
        0,
        "OSC 52 Clipboard + Bracketed Paste",
        title_style,
    );

    let header_style = Style::fg(Rgba::from_rgb_hex(0x7D8DA8));
    draw_text(
        target,
        width,
        height,
        2,
        1,
        "Copy:  OSC 52 ; c ; base64(payload) BEL",
        header_style,
    );
    draw_text(
        target,
        width,
        height,
        2,
        2,
        "Clear: OSC 52 ; c ; ! BEL",
        header_style,
    );
    draw_text(
        target,
        width,
        height,
        2,
        3,
        "Paste: CSI 200~ [data] CSI 201~ (bracketed paste markers)",
        header_style,
    );

    let label_style = Style::fg(Rgba::from_rgb_hex(0xFBBF24)).with_bold();
    draw_text(target, width, height, 2, 5, "Events", label_style);
    let entry_style = Style::fg(Rgba::from_rgb_hex(0xD7E3F7));
    for (row, line) in log.iter().enumerate() {
        let y = 6 + row as u32;
        if y + 1 >= height {
            break;
        }
        draw_text(target, width, height, 2, y, line, entry_style);
    }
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

    // Ask the terminal to wrap pastes in CSI 200~/201~ markers.
    let mut out = io::stdout();
    out.write_all(BRACKETED_PASTE_ON.as_bytes())?;
    out.flush()?;

    let result = interactive_loop(&mut renderer);

    // Always restore the terminal's paste mode, even on error.
    let _ = out.write_all(BRACKETED_PASTE_OFF.as_bytes());
    let _ = out.flush();
    result
}

fn interactive_loop(renderer: &mut Renderer) -> io::Result<()> {
    let (width, height) = renderer.size();
    let mut log = vec!["ready - c copies the sample line, paste lands here".to_string()];

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 4096];

    loop {
        {
            let b = renderer.buffer();
            render_scene(b, width, height, &log);
            let footer_y = height.saturating_sub(1);
            draw_text(
                b,
                width,
                height,
                2,
                footer_y,
                "c copy sample - paste to log it - q quit",
                Style::fg(Rgba::from_rgb_hex(0x7D8DA8)),
            );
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
        let mut retried = false;
        while off < input.len() {
            // The paste start marker arms paste mode and reports Incomplete;
            // retry once with the same bytes to collect the paste content.
            let event = match parser.parse(&input[off..]) {
                Ok((event, used)) => {
                    off += used;
                    retried = false;
                    event
                }
                Err(ParseError::Incomplete) if !retried => {
                    retried = true;
                    continue;
                }
                Err(_) => break,
            };
            match event {
                Event::Key(key) => match key.code {
                    KeyCode::Char('c') => {
                        let seq = osc52_copy_sequence(COPY_PAYLOAD);
                        let mut out = io::stdout();
                        out.write_all(seq.as_bytes())?;
                        out.flush()?;
                        push_log(
                            &mut log,
                            format!(
                                "copy -> emitted OSC 52, payload {} B, sequence {} B",
                                COPY_PAYLOAD.len(),
                                seq.len()
                            ),
                        );
                    }
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                },
                Event::Paste(paste) => {
                    push_log(
                        &mut log,
                        format!(
                            "paste <- {} B: {}",
                            paste.content.len(),
                            paste_preview(&paste.content)
                        ),
                    );
                }
                _ => {}
            }
        }
    }
}

fn push_log(log: &mut Vec<String>, entry: String) {
    log.push(entry);
    if log.len() > MAX_LOG_LINES {
        log.remove(0);
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let encoded = STANDARD.encode(COPY_PAYLOAD.as_bytes());
    let copy_seq = osc52_copy_sequence(COPY_PAYLOAD);
    let paste_trace = trace_paste_parse(PASTE_SCRIPT);

    // Scripted event log: what the interactive session would record, with
    // emission suppressed because headless output must stay JSON-only.
    let mut log_lines = vec![
        format!(
            "copy -> OSC 52 suppressed (headless), payload {} B, base64 {} B",
            COPY_PAYLOAD.len(),
            encoded.len()
        ),
        format!("clear -> {}", escape_osc(osc52_clear_sequence())),
    ];
    for entry in &paste_trace {
        log_lines.push(format!("paste parser: {entry}"));
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height, &log_lines);
    }

    let sequence_forms = vec![
        format!("copy: {}", escape_osc(&copy_seq)),
        format!("clear: {}", escape_osc(osc52_clear_sequence())),
        "paste_start: \\x1b[200~".to_string(),
        "paste_end: \\x1b[201~".to_string(),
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
            0,
            1.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            8.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"copy_payload\": \"{}\",\n  \"copy_base64\": \"{}\",\n  \"sequence_forms\": {},\n  \"paste_trace\": {},\n  \"log_lines\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            escape_json(COPY_PAYLOAD),
            escape_json(&encoded),
            json_string_array(&sequence_forms),
            json_string_array(&paste_trace),
            json_string_array(&log_lines),
            non_space_cells,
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

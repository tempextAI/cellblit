//! Demo 79: Text Wrap — character wrapping against word wrapping
//!
//! Port of upstream `text-wrap.ts`. The same paragraph is laid out through
//! [`TextBufferView`] at several widths under each [`WrapMode`], so the
//! difference between the modes is visible rather than described:
//!
//! - **`WrapMode::None`** — one virtual line per source line; long lines run
//!   past the viewport
//! - **`WrapMode::Char`** — breaks at any cell boundary, filling every column
//! - **`WrapMode::Word`** — breaks between words, so no word is split
//!
//! A CJK paragraph is laid out as well, because wide graphemes cost two cells
//! and a wrap that counts characters instead of columns breaks on them.
//!
//! Interactive (default): `w` cycles the wrap mode, `[` and `]` change the
//! wrap width, `q` exits.
//! Headless (`--headless`): renders into an `OptimizedBuffer` and emits
//! a deterministic snapshot of the wrapped lines per mode and width.
//!
//! Run with: cargo run --example `79_text_wrap`

// All `as` casts safe: viewport dimensions fit in u32.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::text::{TextBuffer, TextBufferView, WrapMode};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "79_text_wrap - character and word wrapping demo

USAGE:
    79_text_wrap [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

const PARAGRAPH: &str = "The renderer wraps text at the width it is given, not at the width the author guessed, so a narrow pane and a wide pane show the same paragraph.";

/// Wide graphemes cost two cells each, so a wrap that counts characters instead
/// of columns overruns on this line.
const WIDE_PARAGRAPH: &str = "宽字符 wide テスト boundary 文字 overflow — mixed 全角 and ASCII in one paragraph that has to wrap.";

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

/// Name a wrap mode for the report and the status line.
const fn mode_name(mode: WrapMode) -> &'static str {
    match mode {
        WrapMode::None => "none",
        WrapMode::Char => "char",
        WrapMode::Word => "word",
    }
}

/// Lay `text` out at `width` under `mode` and return the drawn rows.
///
/// The rows come back off the buffer rather than out of the view's line index,
/// so the report describes what was actually painted.
fn wrapped_rows(text: &str, mode: WrapMode, width: u32, height: u32) -> (usize, Vec<String>) {
    let buffer = TextBuffer::with_text(text);
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, width, height)
        .wrap_mode(mode)
        .wrap_width(width);
    let virtual_lines = view.virtual_line_count();

    let mut out = OptimizedBuffer::new(width, height);
    out.clear(Rgba::from_rgb_hex(0x0D1117));
    view.render_to(&mut out, 0, 0);

    let rows = (0..height)
        .map(|row| row_text(&out, row))
        .take_while(|row| !row.is_empty())
        .collect();
    (virtual_lines, rows)
}

/// One buffer row as text, trailing spaces removed.
fn row_text(buffer: &OptimizedBuffer, row: u32) -> String {
    let mut out = String::with_capacity(buffer.width() as usize);
    for x in 0..buffer.width() {
        let ch = buffer
            .get(x, row)
            .and_then(|cell| cell.content.as_char())
            .unwrap_or(' ');
        out.push(ch);
    }
    out.trim_end().to_string()
}

/// Draw the paragraph under one mode and width, with a ruler above it so the
/// wrap column can be read off the screen.
fn render_scene(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    mode: WrapMode,
    wrap_width: u32,
) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    let title = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let hint = Style::fg(Rgba::from_rgb_hex(0x6C6C8A));

    buffer.draw_text(0, 0, "Text Wrap", title);
    buffer.draw_text(
        0,
        1,
        &format!("mode={} width={wrap_width}", mode_name(mode)),
        hint,
    );

    // Ruler: a mark every ten columns, then the wrap column itself.
    let mut ruler = String::new();
    for col in 0..wrap_width.min(width) {
        ruler.push(if col % 10 == 0 { '|' } else { '·' });
    }
    buffer.draw_text(0, 2, &ruler, hint);

    let pane_height = height.saturating_sub(4).max(1);
    let (_, rows) = wrapped_rows(PARAGRAPH, mode, wrap_width.min(width).max(1), pane_height);
    let body = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    for (i, row) in rows.iter().enumerate() {
        let y = 3 + i as u32;
        if y >= height.saturating_sub(1) {
            break;
        }
        buffer.draw_text(0, y, row, body);
    }

    let footer_y = height.saturating_sub(1);
    if footer_y < height {
        buffer.draw_text(0, footer_y, "w mode · [ ] width · q quit", hint);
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

    let (width, height) = renderer.size();
    let modes = [WrapMode::Word, WrapMode::Char, WrapMode::None];
    let mut mode_idx = 0usize;
    let mut wrap_width = width.min(40).max(8);

    let mut pump = InputPump::new_private();
    loop {
        render_scene(
            renderer.buffer(),
            width,
            height,
            modes[mode_idx],
            wrap_width,
        );
        renderer.present()?;

        for event in pump.poll(Duration::from_millis(50), &mut renderer)? {
            let Event::Key(key) = event.event else {
                continue;
            };
            if key.is_ctrl_c() {
                return Ok(());
            }
            match key.code {
                KeyCode::Char('w') => mode_idx = (mode_idx + 1) % modes.len(),
                KeyCode::Char('[') => wrap_width = wrap_width.saturating_sub(2).max(8),
                KeyCode::Char(']') => wrap_width = (wrap_width + 2).min(width.max(8)),
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                _ => {}
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut buffer = OptimizedBuffer::new(width, height);
    let wrap_width = width.min(40).max(8);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height, WrapMode::Word, wrap_width);
    }

    // The same paragraph under every mode at two widths: the narrow width is
    // where char and word wrapping visibly disagree.
    let mut wrap_samples = Vec::new();
    for mode in [WrapMode::None, WrapMode::Char, WrapMode::Word] {
        for target in [wrap_width, 18.min(width).max(8)] {
            let (lines, rows) = wrapped_rows(PARAGRAPH, mode, target, height.max(4));
            wrap_samples.push(format!(
                "mode={} width={target} virtual_lines={lines}",
                mode_name(mode)
            ));
            wrap_samples.extend(rows.into_iter().take(4));
        }
    }

    // Wide graphemes: the wrap has to count columns, not characters.
    let mut wide_samples = Vec::new();
    for target in [24u32.min(width).max(8), 12.min(width).max(8)] {
        let (lines, rows) = wrapped_rows(WIDE_PARAGRAPH, WrapMode::Word, target, height.max(4));
        wide_samples.push(format!("width={target} virtual_lines={lines}"));
        wide_samples.extend(rows.into_iter().take(4));
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = (0..height.min(8))
        .map(|row| row_text(&buffer, row))
        .collect::<Vec<_>>();

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"wrap_samples\": {},\n  \"wide_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&wrap_samples),
            json_string_array(&wide_samples),
            non_space_cells,
            json_string_array(&sample_rows),
        );
    }

    Ok(())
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

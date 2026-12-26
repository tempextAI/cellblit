//! Demo 58: Text Selection Across Blocks
//!
//! Ports the upstream `text-selection-demo.ts`: several styled text blocks,
//! a mouse drag that selects a contiguous screen region across them, an
//! inverted-color highlight over the selected cells, and a status area that
//! shows the extracted text.
//!
//! Run with: cargo run --example `58_text_selection`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::buffer::{BoxOptions, BoxStyle, TitleAlign};
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode};
use opentui::terminal::{MouseButton, MouseEventKind, enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "58_text_selection - text selection across blocks demo

USAGE:
    58_text_selection [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Rows reserved at the bottom for the selection status box.
const STATUS_HEIGHT: u32 = 7;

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

/// A linear selection between two screen positions, in reading order.
///
/// Like terminal text selection: the anchor row runs from the anchor column
/// to the row end, rows in between are selected in full, and the final row
/// runs from column zero to the end position.
#[derive(Clone, Copy, Debug)]
struct Selection {
    start: (u32, u32),
    end: (u32, u32),
}

impl Selection {
    /// Return (start, end) ordered by row, then column.
    fn normalized(self) -> ((u32, u32), (u32, u32)) {
        let (s, e) = (self.start, self.end);
        if (s.1, s.0) <= (e.1, e.0) {
            (s, e)
        } else {
            (e, s)
        }
    }

    /// Whether the cell at (x, y) falls inside the selection.
    fn contains(self, x: u32, y: u32) -> bool {
        let ((sx, sy), (ex, ey)) = self.normalized();
        if y < sy || y > ey {
            return false;
        }
        if sy == ey {
            return x >= sx && x <= ex;
        }
        if y == sy {
            return x >= sx;
        }
        if y == ey {
            return x <= ex;
        }
        true
    }
}

/// Draw the styled text blocks into the content area (above the status box).
fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));
    let content_h = height.saturating_sub(STATUS_HEIGHT);
    if content_h < 3 || width < 4 {
        return;
    }

    // Main container framing the selectable blocks.
    let border = Style::fg(Rgba::from_rgb_hex(0x50565D));
    let mut main = BoxOptions::new(BoxStyle::single(border));
    main.fill = Some(Rgba::from_rgb_hex(0x161B22));
    main.title = Some("Text Selection Demo".to_string());
    main.title_align = TitleAlign::Center;
    buffer.draw_box_with_options(0, 0, width, content_h, main);

    // Block 1: plain document text, including CJK wide characters.
    let blue = Style::fg(Rgba::from_rgb_hex(0x58A6FF));
    let mut doc = BoxOptions::new(BoxStyle::single(blue));
    doc.fill = Some(Rgba::from_rgb_hex(0x1E2936));
    doc.title = Some("Document Section 1".to_string());
    buffer.draw_box_with_options(2, 2, 41, 7, doc);
    let doc_fg = Style::fg(Rgba::from_rgb_hex(0xF0F6FC));
    buffer.draw_text(4, 3, "This is a paragraph in the first box.", doc_fg);
    buffer.draw_text(4, 4, "It contains multiple lines of text", doc_fg);
    buffer.draw_text(4, 5, "that can be selected independently.", doc_fg);
    buffer.draw_text(4, 6, "世界, 你好世界, 中文, 한글", doc_fg);

    // Block 2: code lines, one color per line.
    let red = Style::fg(Rgba::from_rgb_hex(0xF85149));
    let mut code = BoxOptions::new(BoxStyle::rounded(red));
    code.fill = Some(Rgba::from_rgb_hex(0x1C2128));
    code.title = Some("Code Example".to_string());
    buffer.draw_box_with_options(45, 2, 33, 7, code);
    buffer.draw_text(
        47,
        3,
        "function handleSelection() {",
        Style::fg(Rgba::from_rgb_hex(0xD2A8FF)),
    );
    buffer.draw_text(
        47,
        4,
        "  let text = selectedText()",
        Style::fg(Rgba::from_rgb_hex(0x79C0FF)),
    );
    buffer.draw_text(
        47,
        5,
        "  log(text)",
        Style::fg(Rgba::from_rgb_hex(0x7EE787)),
    );
    buffer.draw_text(47, 6, "}", Style::fg(Rgba::from_rgb_hex(0xE6EDF3)));

    // Block 3: a README-style box with bold and colored lines.
    let green = Style::fg(Rgba::from_rgb_hex(0x2EA043));
    let mut readme = BoxOptions::new(BoxStyle::single(green));
    readme.fill = Some(Rgba::from_rgb_hex(0x1B2F23));
    readme.title = Some("README".to_string());
    buffer.draw_box_with_options(2, 10, 35, 5, readme);
    buffer.draw_text(
        4,
        11,
        "Selection Demo",
        Style::fg(Rgba::from_rgb_hex(0x7DD3FC)).with_bold(),
    );
    buffer.draw_text(4, 12, "✓ Cross-block selection", green);
    buffer.draw_text(4, 13, "✓ Styled text support", green);

    let hint_y = content_h.saturating_sub(2);
    if hint_y > 14 {
        buffer.draw_text(
            2,
            hint_y,
            "Drag to select across blocks. 'c' clears, 'q' quits.",
            doc_fg,
        );
    }
}

/// Invert fg/bg over every selected cell. Returns how many cells flipped.
fn apply_selection(buffer: &mut OptimizedBuffer, selection: Selection, height: u32) -> usize {
    let content_h = height.saturating_sub(STATUS_HEIGHT);
    let mut flipped = 0usize;
    for y in 0..content_h {
        for x in 0..buffer.width() {
            if selection.contains(x, y)
                && let Some(cell) = buffer.get_mut(x, y)
            {
                std::mem::swap(&mut cell.fg, &mut cell.bg);
                flipped += 1;
            }
        }
    }
    flipped
}

/// Collect the visible characters covered by the selection, one string per
/// row, trailing spaces trimmed. Continuation cells (the second column of a
/// wide character) are skipped so CJK text extracts once per glyph.
fn extract_selected_text(buffer: &OptimizedBuffer, selection: Selection, height: u32) -> String {
    let content_h = height.saturating_sub(STATUS_HEIGHT);
    let ((_, sy), (_, ey)) = selection.normalized();
    let mut rows = Vec::new();
    for y in sy..=ey.min(content_h.saturating_sub(1)) {
        let mut row = String::new();
        for x in 0..buffer.width() {
            if !selection.contains(x, y) {
                continue;
            }
            match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(c)) => row.push(c),
                Some(CellContent::Empty) => row.push(' '),
                // Continuations and unresolved graphemes contribute nothing.
                _ => {}
            }
        }
        rows.push(row.trim_end().to_string());
    }
    rows.join("\n")
}

/// Draw the status box and summarize the extracted text like upstream:
/// first line, an ellipsis, and the last line for multi-line selections.
fn render_status(buffer: &mut OptimizedBuffer, width: u32, height: u32, selected: Option<&str>) {
    let content_h = height.saturating_sub(STATUS_HEIGHT);
    if height <= content_h || width < 4 {
        return;
    }
    let border = Style::fg(Rgba::from_rgb_hex(0x50565D));
    let mut status = BoxOptions::new(BoxStyle::single(border));
    status.fill = Some(Rgba::from_rgb_hex(0x0D1117));
    status.title = Some("Selection Status".to_string());
    buffer.draw_box_with_options(0, content_h, width, STATUS_HEIGHT, status);

    let label = Style::fg(Rgba::from_rgb_hex(0xF0F6FC));
    let detail = Style::fg(Rgba::from_rgb_hex(0x7DD3FC));
    let y0 = content_h + 1;
    match selected {
        None => buffer.draw_text(2, y0, "No selection - drag across the blocks above", label),
        Some(text) if text.trim().is_empty() => {
            buffer.draw_text(2, y0, "Empty selection", label);
        }
        Some(text) => {
            let lines: Vec<&str> = text.lines().collect();
            let chars = text.chars().filter(|c| *c != '\n').count();
            if lines.len() > 1 {
                let summary = format!("Selected {} lines ({chars} chars):", lines.len());
                buffer.draw_text(2, y0, &summary, label);
                buffer.draw_text(2, y0 + 1, lines.first().copied().unwrap_or(""), detail);
                buffer.draw_text(2, y0 + 2, "...", label);
                buffer.draw_text(2, y0 + 3, lines.last().copied().unwrap_or(""), detail);
            } else {
                buffer.draw_text(2, y0, &format!("Selected {chars} chars:"), label);
                buffer.draw_text(2, y0 + 1, &format!("\"{text}\""), detail);
            }
        }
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

    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    let mut selection: Option<Selection> = None;
    let mut dragging = false;

    loop {
        {
            let buffer = renderer.buffer();
            render_scene(buffer, width, height);
            let selected = selection.map(|sel| {
                let text = extract_selected_text(buffer, sel, height);
                apply_selection(buffer, sel, height);
                text
            });
            render_status(buffer, width, height, selected.as_deref());
        }
        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = renderer.ingest(&buf[..n]);
        if input.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(16));
            continue;
        }

        for event in input_buffer.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    if key.code == KeyCode::Char('q') || key.is_ctrl_c() {
                        return Ok(());
                    }
                    if key.code == KeyCode::Char('c') {
                        selection = None;
                        dragging = false;
                    }
                }
                Event::Mouse(mouse) => match mouse.kind {
                    MouseEventKind::Press if mouse.button == MouseButton::Left => {
                        dragging = true;
                        selection = Some(Selection {
                            start: (mouse.x, mouse.y),
                            end: (mouse.x, mouse.y),
                        });
                    }
                    MouseEventKind::Move if dragging => {
                        if let Some(sel) = selection.as_mut() {
                            sel.end = (mouse.x, mouse.y);
                        }
                    }
                    MouseEventKind::Release if dragging => {
                        dragging = false;
                        if let Some(sel) = selection.as_mut() {
                            sel.end = (mouse.x, mouse.y);
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (w, h) = config.headless_size;
    let width = u32::from(w);
    let height = u32::from(h);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Fixed scripted selection: starts inside block 1, ends inside block 2,
    // spanning three rows across both blocks.
    let selection = Selection {
        start: (6, 4),
        end: (60, 6),
    };

    let mut buffer = OptimizedBuffer::new(width, height);
    let mut selected_text = String::new();
    let mut inverted_cells = 0usize;
    for _ in 0..frames {
        render_scene(&mut buffer, width, height);
        selected_text = extract_selected_text(&buffer, selection, height);
        inverted_cells = apply_selection(&mut buffer, selection, height);
        render_status(&mut buffer, width, height, Some(&selected_text));
    }

    let selected_lines = selected_text.lines().count();
    let selected_chars = selected_text.chars().filter(|c| *c != '\n').count();
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            3.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            12.min(height.saturating_sub(1)),
            18.min(height.saturating_sub(1)),
            19.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"selection\": {{\n    \"start_x\": {},\n    \"start_y\": {},\n    \"end_x\": {},\n    \"end_y\": {}\n  }},\n  \"selected_lines\": {},\n  \"selected_chars\": {},\n  \"selected_text\": \"{}\",\n  \"inverted_cells\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            width,
            height,
            frames,
            selection.start.0,
            selection.start.1,
            selection.end.0,
            selection.end.1,
            selected_lines,
            selected_chars,
            escape_json(&selected_text),
            inverted_cells,
            json_string_array(&sample_rows),
            non_space_cells,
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
                out.push(
                    buffer
                        .get(x, row)
                        .and_then(|cell| cell.content.as_char())
                        .unwrap_or(' '),
                );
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
    Ok((
        w.parse::<u16>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?
            .max(1),
        h.parse::<u16>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?
            .max(1),
    ))
}

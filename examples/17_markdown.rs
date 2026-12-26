//! Demo 17: Markdown Rendering
//!
//! Deterministic demonstration of markdown-to-terminal-cell rendering.
//! Renders a sample `CommonMark` document into an `OptimizedBuffer`, a GFM
//! table whose columns carry left/centre/right alignment, and the same
//! document under two themes.
//!
//! Interactive: `t` switches the theme, `q` or ESC exits.
//!
//! Run with: cargo run --example `17_markdown`

use cellblit as opentui;
use opentui::buffer::OptimizedBuffer;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump, KeyCode};
use opentui::markdown::{MarkdownStyle, render_markdown_to_buffer};
use opentui::style::TextAttributes;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Renderer, Rgba, Style};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "17_markdown - markdown rendering demo

USAGE:
    17_markdown [OPTIONS]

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

const SAMPLE_MARKDOWN: &str = "\
# CellBlit Markdown Renderer

**Bold text** and *italic text* and `inline code` all render with styled output.

## Features

- Double-buffered diff rendering
- Alpha compositing
- Multi-layer SurfaceStack
- Syntax highlighting

### Code Example

```rust
fn main() {
    println!(\"Hello from CellBlit!\");
}
```

> Blockquote: CellBlit renders only diff cells.

---

- [x] Core renderer
- [x] Markdown module
- [ ] Framework adapters
";

// GFM table whose delimiter row sets a different alignment per column, so the
// rendered padding proves the renderer honours `:---`, `:---:`, and `---:`.
const TABLE_MARKDOWN: &str = "\
| Surface | Status | Cells |
|:--------|:------:|------:|
| renderer | ready | 1920 |
| markdown | ready | 64 |
| tables | new | 8 |
";

// Unicode/wide content to exercise wrapping at a narrow width (edge scenario).
const WIDE_MARKDOWN: &str = "\
# 世界 Markdown 概要

**重要** text mixed with ASCII and emoji 🚀 should wrap gracefully when the
column budget is small.

- 项目 one with a fairly long descriptive sentence attached to it
- 项目 two
";

#[derive(Clone, Debug)]
struct MarkdownRenderMetrics {
    lines_rendered: u32,
    non_empty_cells: usize,
    styled_run_samples: Vec<String>,
    narrow_lines_rendered: u32,
    narrow_sample_rows: Vec<String>,
    table_sample_rows: Vec<String>,
    theme_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// The themes the demo can switch between. A theme is a whole
/// [`MarkdownStyle`], so switching one changes every element at once.
fn themes() -> [(&'static str, MarkdownStyle); 2] {
    let dark = MarkdownStyle::default();
    let light = MarkdownStyle {
        h1: Style::fg(Rgba::from_rgb_hex(0x8F1F1F)).with_bold(),
        h2: Style::fg(Rgba::from_rgb_hex(0x0B6E6A)).with_bold(),
        h3: Style::fg(Rgba::from_rgb_hex(0x7A5C00)),
        body: Style::fg(Rgba::from_rgb_hex(0x1B1F23)),
        code: Style::fg(Rgba::from_rgb_hex(0xA6410A)),
        code_block: Style::fg(Rgba::from_rgb_hex(0x1B4D45)).with_bg(Rgba::from_rgb_hex(0xE6E9EF)),
        blockquote: Style::fg(Rgba::from_rgb_hex(0x5A5F6A)),
        link: Style::fg(Rgba::from_rgb_hex(0x0B6E6A)).with_underline(),
        list_bullet: Style::fg(Rgba::from_rgb_hex(0x7A5C00)),
        rule_style: Style::fg(Rgba::from_rgb_hex(0xB9BEC7)),
        background: Rgba::from_rgb_hex(0xF5F6F8),
        ..MarkdownStyle::default()
    };
    [("dark", dark), ("light", light)]
}

/// Render `markdown` into `buffer` (cleared to the style background) and return
/// the number of rows the renderer produced.
fn render_markdown_demo(buffer: &mut OptimizedBuffer, markdown: &str) -> u32 {
    render_markdown_themed(buffer, markdown, &MarkdownStyle::default())
}

/// Render `markdown` under an explicit theme.
fn render_markdown_themed(
    buffer: &mut OptimizedBuffer,
    markdown: &str,
    style: &MarkdownStyle,
) -> u32 {
    buffer.clear(style.background);
    render_markdown_to_buffer(buffer, 0, 0, markdown, style)
}

/// Describe the first non-space glyph of the first row: the H1 heading. A theme
/// change must move this colour, which is what makes the switch observable.
fn theme_sample(name: &str, buffer: &OptimizedBuffer) -> String {
    for y in 0..buffer.height() {
        for x in 0..buffer.width() {
            if let Some(cell) = buffer.get(x, y) {
                let ch = cell.content.as_char().unwrap_or(' ');
                if ch != ' ' {
                    return format!("{name}: h1 '{ch}' fg={} bg={}", cell.fg, cell.bg);
                }
            }
        }
    }
    format!("{name}: empty")
}

/// Find the first cell in row `y` that carries the requested attribute and
/// return a `kind: ch fg attrs` descriptor, or `None` if absent.
fn styled_run_sample(buffer: &OptimizedBuffer, kind: &str, attr: TextAttributes) -> Option<String> {
    for y in 0..buffer.height() {
        for x in 0..buffer.width() {
            if let Some(cell) = buffer.get(x, y) {
                let ch = cell.content.as_char().unwrap_or(' ');
                if ch != ' ' && cell.attributes.contains(attr) {
                    return Some(format!(
                        "{kind}: '{}' fg={} y={} bold={} italic={}",
                        ch,
                        cell.fg,
                        y,
                        cell.attributes.contains(TextAttributes::BOLD),
                        cell.attributes.contains(TextAttributes::ITALIC),
                    ));
                }
            }
        }
    }
    None
}

/// Sample the leftmost non-space cell of a heading row to capture heading style.
fn heading_sample(buffer: &OptimizedBuffer) -> Option<String> {
    for y in 0..buffer.height() {
        for x in 0..buffer.width() {
            if let Some(cell) = buffer.get(x, y) {
                let ch = cell.content.as_char().unwrap_or(' ');
                if ch != ' ' && cell.attributes.contains(TextAttributes::BOLD) {
                    // First bold glyph is in the H1 heading.
                    return Some(format!("heading: '{}' fg={} y={}", ch, cell.fg, y));
                }
            }
        }
    }
    None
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
    let themes = themes();
    let mut theme_idx = 0usize;
    let mut document = String::from(SAMPLE_MARKDOWN);
    document.push('\n');
    document.push_str(TABLE_MARKDOWN);

    let mut pump = InputPump::new_private();
    loop {
        {
            let (theme_name, style) = &themes[theme_idx];
            let b = renderer.buffer();
            render_markdown_themed(b, &document, style);
            let footer_y = height.saturating_sub(1);
            if footer_y < height && width > 0 {
                b.draw_text(
                    2,
                    footer_y,
                    &format!("theme: {theme_name} — 't' switches theme, 'q' exits"),
                    Style::fg(Rgba::from_rgb_hex(0x8B949E)),
                );
            }
        }
        renderer.present()?;

        for event in pump.poll(Duration::from_millis(50), &mut renderer)? {
            let Event::Key(key) = event.event else {
                continue;
            };
            if key.is_ctrl_c() {
                return Ok(());
            }
            match key.code {
                KeyCode::Char('t' | 'T') => theme_idx = (theme_idx + 1) % themes.len(),
                KeyCode::Char('q' | 'Q') | KeyCode::Esc => return Ok(()),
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

    // Primary scenario: the standard sample at the configured size.
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut lines_rendered = 0;
    for _ in 0..frames {
        lines_rendered = render_markdown_demo(&mut buffer, SAMPLE_MARKDOWN);
    }

    let non_empty_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| !cell.content.is_empty())
        .count();

    let mut styled_run_samples = Vec::new();
    if let Some(s) = heading_sample(&buffer) {
        styled_run_samples.push(s);
    }
    if let Some(s) = styled_run_sample(&buffer, "bold", TextAttributes::BOLD) {
        styled_run_samples.push(s);
    }
    if let Some(s) = styled_run_sample(&buffer, "italic", TextAttributes::ITALIC) {
        styled_run_samples.push(s);
    }

    // Edge scenario: unicode/wide content at a very narrow width to exercise
    // wrapping. Width clamped to at least 1 so 1x1 never panics.
    let narrow_w = width.min(16).max(1);
    let narrow_h = height.max(1);
    let mut narrow_buffer = OptimizedBuffer::new(narrow_w, narrow_h);
    let narrow_lines_rendered = render_markdown_demo(&mut narrow_buffer, WIDE_MARKDOWN);
    let narrow_sample_rows = sample_rows(
        &narrow_buffer,
        &[
            0,
            1.min(narrow_h.saturating_sub(1)),
            2.min(narrow_h.saturating_sub(1)),
        ],
    );

    // Table scenario: the delimiter row sets one alignment per column, so the
    // padding inside each drawn cell is the proof the alignment was honoured.
    let table_w = width.max(40);
    let mut table_buffer = OptimizedBuffer::new(table_w, height.max(8));
    let table_lines = render_markdown_demo(&mut table_buffer, TABLE_MARKDOWN);
    let mut table_sample_rows = sample_rows(
        &table_buffer,
        &(0..table_lines.min(table_buffer.height())).collect::<Vec<_>>(),
    );
    table_sample_rows.push(format!("table_lines={table_lines}"));

    // Theme scenario: the same document under each theme. Only the styles
    // differ, so identical glyphs with different colours prove the switch.
    let theme_samples = themes()
        .iter()
        .map(|(name, style)| {
            let mut themed = OptimizedBuffer::new(width, height);
            render_markdown_themed(&mut themed, SAMPLE_MARKDOWN, style);
            theme_sample(name, &themed)
        })
        .collect::<Vec<_>>();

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
            2.min(height.saturating_sub(1)),
            5.min(height.saturating_sub(1)),
        ],
    );

    let metrics = MarkdownRenderMetrics {
        lines_rendered,
        non_empty_cells,
        styled_run_samples,
        narrow_lines_rendered,
        narrow_sample_rows,
        table_sample_rows,
        theme_samples,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"lines_rendered\": {},\n  \"non_empty_cells\": {},\n  \"styled_run_samples\": {},\n  \"narrow_lines_rendered\": {},\n  \"narrow_sample_rows\": {},\n  \"table_sample_rows\": {},\n  \"theme_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            metrics.lines_rendered,
            metrics.non_empty_cells,
            json_string_array(&metrics.styled_run_samples),
            metrics.narrow_lines_rendered,
            json_string_array(&metrics.narrow_sample_rows),
            json_string_array(&metrics.table_sample_rows),
            json_string_array(&metrics.theme_samples),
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

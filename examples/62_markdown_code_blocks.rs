//! Demo 62: Markdown Custom Code Block Rendering
//!
//! Ports the upstream `markdown-code-block-renderer-demo.ts` idea: a
//! markdown document contains a fenced code block tagged with a made-up
//! `taskflow` language. That one fence is rendered as a custom card with
//! status badges and a progress bar drawn as cells, while the rest of the
//! document — including an ordinary `rust` fence — goes through the normal
//! markdown pipeline.
//!
//! Keys: 'q' quits (Ctrl+C also quits).
//!
//! Run with: cargo run --example `62_markdown_code_blocks`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, KeyCode, KeyModifiers};
use opentui::markdown::{MarkdownStyle, render_markdown_to_buffer};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{InputParser, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "62_markdown_code_blocks - custom fenced-code rendering demo

USAGE:
    62_markdown_code_blocks [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS (interactive):
    q : quit (Ctrl+C also quits)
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

// The demo document. The `taskflow` fence is a made-up DSL that gets
// custom rendering; the `rust` fence renders as a plain code block.
const DOCUMENT: &str = r#"# Markdown Code Block Renderers

This document contains a fenced `taskflow` block. The source stays plain
text, but the renderer swaps that one language for a custom widget.

```taskflow
title Ship markdown plug-ins
owner terminal team
step Parse fenced language done
step Render custom widget active
step Publish screenshot queued
step Open pull request blocked
```

Everything around the custom fence still renders through the normal
markdown pipeline, including **bold text** and ordinary code fences.

```rust
fn render() {
    println!("plain code block");
}
```
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepStatus {
    Done,
    Active,
    Queued,
    Blocked,
}

impl StepStatus {
    fn parse(word: &str) -> Option<Self> {
        match word {
            "done" => Some(Self::Done),
            "active" => Some(Self::Active),
            "queued" => Some(Self::Queued),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }

    const fn badge(self) -> &'static str {
        match self {
            Self::Done => "[OK]",
            Self::Active => "[>>]",
            Self::Queued => "[--]",
            Self::Blocked => "[!!]",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Active => "active",
            Self::Queued => "queued",
            Self::Blocked => "blocked",
        }
    }

    fn color(self) -> Rgba {
        match self {
            Self::Done => hex("#86EFAC"),
            Self::Active => hex("#67E8F9"),
            Self::Queued => hex("#CBD5E1"),
            Self::Blocked => hex("#FDA4AF"),
        }
    }
}

#[derive(Clone, Debug)]
struct TaskStep {
    label: String,
    status: StepStatus,
}

#[derive(Clone, Debug)]
struct TaskFlow {
    title: String,
    owner: String,
    steps: Vec<TaskStep>,
}

/// A document piece: normal markdown text, or one taskflow fence body.
#[derive(Clone, Debug)]
enum Segment {
    Markdown(String),
    TaskFlow(String),
}

fn hex(code: &str) -> Rgba {
    Rgba::from_hex(code).unwrap()
}

/// Split the document into markdown text and `taskflow` fence bodies.
/// Ordinary fences (like the `rust` block) stay inside the markdown text.
fn split_segments(doc: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut markdown = String::new();
    let mut lines = doc.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "```taskflow" {
            if !markdown.trim().is_empty() {
                segments.push(Segment::Markdown(std::mem::take(&mut markdown)));
            }
            markdown.clear();
            let mut source = String::new();
            for inner in lines.by_ref() {
                if inner.trim() == "```" {
                    break;
                }
                source.push_str(inner);
                source.push('\n');
            }
            segments.push(Segment::TaskFlow(source));
        } else {
            markdown.push_str(line);
            markdown.push('\n');
        }
    }
    if !markdown.trim().is_empty() {
        segments.push(Segment::Markdown(markdown));
    }
    segments
}

/// Parse the taskflow DSL: `title`, `owner`, and `step <label> <status>`
/// lines. Unknown lines and unknown statuses are ignored.
fn parse_taskflow(source: &str) -> TaskFlow {
    let mut flow = TaskFlow {
        title: "Untitled taskflow".to_string(),
        owner: "unknown".to_string(),
        steps: Vec::new(),
    };
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("title ") {
            flow.title = rest.to_string();
        } else if let Some(rest) = trimmed.strip_prefix("owner ") {
            flow.owner = rest.to_string();
        } else if let Some(rest) = trimmed.strip_prefix("step ")
            && let Some((label, status_word)) = rest.rsplit_once(' ')
            && let Some(status) = StepStatus::parse(status_word)
        {
            flow.steps.push(TaskStep {
                label: label.to_string(),
                status,
            });
        }
    }
    flow
}

/// Draw one taskflow card at (`x`, `y`), `w` columns wide: a title row,
/// an owner row, one badge row per step, and a progress bar row.
/// Returns the first row below the card.
fn draw_taskflow_card(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    flow: &TaskFlow,
) -> u32 {
    let card_bg = hex("#07111F");
    let accent = hex("#38BDF8");
    let muted = hex("#93A4B8");
    let steps = flow.steps.len() as u32;
    // title + owner + one row per step + progress bar
    let card_h = 3 + steps;
    buffer.fill_rect(x, y, w, card_h, card_bg);

    buffer.draw_text(
        x + 1,
        y,
        &format!("taskflow: {}", flow.title),
        Style::fg(accent).with_bg(card_bg).with_bold(),
    );
    buffer.draw_text(
        x + 1,
        y + 1,
        &format!("owner {} | {} steps", flow.owner, flow.steps.len()),
        Style::fg(muted).with_bg(card_bg),
    );

    for (idx, step) in flow.steps.iter().enumerate() {
        let row = y + 2 + idx as u32;
        let color = step.status.color();
        buffer.draw_text(
            x + 1,
            row,
            step.status.badge(),
            Style::fg(color).with_bg(card_bg).with_bold(),
        );
        buffer.draw_text(
            x + 6,
            row,
            &format!("{:<26}", step.label),
            Style::fg(color).with_bg(card_bg),
        );
        buffer.draw_text(
            x + 33,
            row,
            step.status.label(),
            Style::fg(muted).with_bg(card_bg),
        );
    }

    // Progress bar: filled cells for done steps, hollow cells for the rest.
    let done = flow
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Done)
        .count();
    let total = flow.steps.len().max(1);
    let bar_w = 24usize;
    let filled = done * bar_w / total;
    let bar_row = y + 2 + steps;
    let prefix = format!("progress {done}/{} ", flow.steps.len());
    buffer.draw_text(x + 1, bar_row, &prefix, Style::fg(muted).with_bg(card_bg));
    let bar_x = x + 1 + prefix.chars().count() as u32;
    let bar: String = "\u{2588}".repeat(filled) + &"\u{2591}".repeat(bar_w - filled);
    buffer.draw_text(
        bar_x,
        bar_row,
        &bar,
        Style::fg(hex("#86EFAC")).with_bg(card_bg),
    );

    y + card_h
}

/// Render the whole document: markdown segments through the markdown
/// renderer, taskflow segments as custom cards. Returns the final row.
fn render_document(buffer: &mut OptimizedBuffer, style: &MarkdownStyle) -> u32 {
    buffer.clear(style.background);
    let width = buffer.width();
    let mut y = 0u32;
    for segment in split_segments(DOCUMENT) {
        match segment {
            Segment::Markdown(text) => {
                y = render_markdown_to_buffer(buffer, 0, y, &text, style);
            }
            Segment::TaskFlow(source) => {
                let flow = parse_taskflow(&source);
                y = draw_taskflow_card(buffer, 2, y, width.saturating_sub(4).max(1), &flow);
                // One blank row after the card, like a markdown block break.
                y += 1;
            }
        }
    }
    y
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

    let style = MarkdownStyle::default();
    let (_, height) = renderer.size();
    {
        let b = renderer.buffer();
        render_document(b, &style);
        let footer_y = height.saturating_sub(1);
        b.draw_text(2, footer_y, "q: quit", Style::fg(hex("#8B949E")));
    }
    renderer.present()?;

    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut read_buf = [0u8; 256];
    let stdin = io::stdin();
    let mut running = true;
    let mut current_size = (u32::from(term_w), u32::from(term_h));
    while running {
        let n = stdin.lock().read(&mut read_buf)?;
        let mut needs_redraw = false;
        // Poll terminal_size on every read or 100 ms raw-mode timeout because
        // Unix terminals deliver resize via SIGWINCH rather than in-band CSI 2048.
        if let Ok((tw, th)) = terminal_size() {
            let next_size = (u32::from(tw), u32::from(th));
            if next_size != current_size {
                current_size = next_size;
                renderer.resize(next_size.0, next_size.1)?;
                needs_redraw = true;
            }
        }
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = renderer.ingest(&read_buf[..n]);
        if !input.is_empty() {
            for event in input_buffer.feed(&input, &mut parser) {
                match event {
                    Event::Key(key) => {
                        if key.is_ctrl_c() || key.matches(KeyCode::Char('q'), KeyModifiers::empty())
                        {
                            running = false;
                        }
                    }
                    Event::Resize(resize) => {
                        current_size = (u32::from(resize.width), u32::from(resize.height));
                        renderer.resize(current_size.0, current_size.1)?;
                        needs_redraw = true;
                    }
                    _ => {}
                }
            }
        }
        if running && needs_redraw {
            let (_, height) = renderer.size();
            let b = renderer.buffer();
            render_document(b, &style);
            let footer_y = height.saturating_sub(1);
            b.draw_text(2, footer_y, "q: quit", Style::fg(hex("#8B949E")));
            renderer.present()?;
        }
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let style = MarkdownStyle::default();
    let segments = split_segments(DOCUMENT);
    let markdown_segments = segments
        .iter()
        .filter(|s| matches!(s, Segment::Markdown(_)))
        .count();
    let taskflow_blocks = segments
        .iter()
        .filter(|s| matches!(s, Segment::TaskFlow(_)))
        .count();
    let flow = segments
        .iter()
        .find_map(|s| match s {
            Segment::TaskFlow(source) => Some(parse_taskflow(source)),
            Segment::Markdown(_) => None,
        })
        .unwrap_or_else(|| parse_taskflow(""));
    let count_status =
        |status: StepStatus| flow.steps.iter().filter(|s| s.status == status).count();
    let steps_done = count_status(StepStatus::Done);
    let steps_active = count_status(StepStatus::Active);
    let steps_queued = count_status(StepStatus::Queued);
    let steps_blocked = count_status(StepStatus::Blocked);

    // Scenario A: the document at the configured size.
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut final_y = 0u32;
    for _ in 0..frames {
        final_y = render_document(&mut buffer, &style);
    }

    // Locate landmark rows: the card title and the plain rust code block.
    let card_top = find_row(&buffer, "taskflow:").unwrap_or(0);
    let code_row = find_row(&buffer, "println!").unwrap_or(0);
    let progress_row = card_top + 2 + flow.steps.len() as u32;

    // Badge style probes: the badge cells on each step row of the card.
    let mut badge_samples = Vec::new();
    for (idx, step) in flow.steps.iter().enumerate() {
        let row = card_top + 2 + idx as u32;
        if let Some(cell) = buffer.get(3, row) {
            badge_samples.push(format!(
                "{}: '{}' fg={}",
                step.status.label(),
                cell.content.as_char().unwrap_or(' '),
                cell.fg,
            ));
        }
    }

    let sample_rows = sample_rows(
        &buffer,
        &[0, card_top, card_top + 2, progress_row, code_row],
    );

    // Edge scenario: the same document at a narrow width still renders.
    let mut narrow = OptimizedBuffer::new(20, height.max(1));
    let narrow_final_y = render_document(&mut narrow, &style);

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"markdown_segments\": {},\n  \"taskflow_blocks\": {},\n  \"steps_done\": {},\n  \"steps_active\": {},\n  \"steps_queued\": {},\n  \"steps_blocked\": {},\n  \"final_y\": {},\n  \"card_top\": {},\n  \"badge_samples\": {},\n  \"sample_rows\": {},\n  \"narrow_final_y\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            width,
            height,
            frames,
            markdown_segments,
            taskflow_blocks,
            steps_done,
            steps_active,
            steps_queued,
            steps_blocked,
            final_y,
            card_top,
            json_string_array(&badge_samples),
            json_string_array(&sample_rows),
            narrow_final_y,
            non_space_cells,
        );
    }

    Ok(())
}

/// First row whose text contains `needle`, scanning top to bottom.
fn find_row(buffer: &OptimizedBuffer, needle: &str) -> Option<u32> {
    (0..buffer.height()).find(|row| row_text(buffer, *row).contains(needle))
}

fn row_text(buffer: &OptimizedBuffer, row: u32) -> String {
    let mut out = String::with_capacity(buffer.width() as usize);
    for x in 0..buffer.width() {
        let ch = buffer
            .get(x, row)
            .and_then(|cell| cell.content.as_char())
            .unwrap_or(' ');
        out.push(ch);
    }
    out
}

fn sample_rows(buffer: &OptimizedBuffer, rows: &[u32]) -> Vec<String> {
    rows.iter()
        .copied()
        .filter(|row| *row < buffer.height())
        .map(|row| row_text(buffer, row).trim_end().to_string())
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

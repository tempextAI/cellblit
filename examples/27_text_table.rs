//! Demo 27: Text Table Demo — Tabular Layout with Aligned Columns
//!
//! Demonstrates tabular data rendering with computed column widths,
//! left/right/center alignment, and box-drawing border characters.
//!
//! Run with: cargo run --example `27_text_table`

// All `as` casts safe: terminal-cell positions fit in u32.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "27_text_table - aligned tabular layout demo

USAGE:
    27_text_table [OPTIONS]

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

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

struct Column {
    header: &'static str,
    align: Align,
}

#[derive(Clone, Debug)]
struct TableRenderMetrics {
    column_widths: Vec<String>,
    selected_rows: Vec<String>,
    selected_highlights: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

fn pad_cell(text: &str, width: usize, align: Align) -> String {
    match align {
        Align::Left => format!("{text:<width$}"),
        Align::Center => format!("{text:^width$}"),
        Align::Right => format!("{text:>width$}"),
    }
}

const fn columns() -> [Column; 5] {
    [
        Column {
            header: "ID",
            align: Align::Right,
        },
        Column {
            header: "Name",
            align: Align::Left,
        },
        Column {
            header: "Role",
            align: Align::Left,
        },
        Column {
            header: "Status",
            align: Align::Center,
        },
        Column {
            header: "Score",
            align: Align::Right,
        },
    ]
}

fn rows() -> Vec<Vec<&'static str>> {
    vec![
        vec!["1", "Alice Johnson", "Engineer", "Active", "98.5"],
        vec!["2", "Bob Smith", "Designer", "Active", "87.2"],
        vec!["3", "Carol Williams", "Manager", "Away", "92.0"],
        vec!["4", "Dave Brown", "Engineer", "Active", "91.3"],
        // Unicode/wide cell content exercises grapheme-aware width math.
        vec!["5", "Yūki 田中", "Researcher", "Inactive", "76.8"],
        vec!["6", "Casey Morgan", "Engineer", "Active", "94.1"],
        vec!["7", "Grace Wilson", "Designer", "Active", "88.9"],
        vec!["8", "Hank Moore", "Manager", "Active", "95.6"],
        vec!["9", "Ivy Taylor", "Researcher", "Active", "82.4"],
        vec!["10", "Jack Anderson", "Intern", "Active", "71.0"],
    ]
}

/// Compute the padded column widths from headers and data.
fn compute_col_widths(columns: &[Column], rows: &[Vec<&str>]) -> Vec<usize> {
    let mut col_widths: Vec<usize> = columns.iter().map(|c| c.header.len()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < col_widths.len() {
                col_widths[i] = col_widths[i].max(cell.len());
            }
        }
    }
    for w in &mut col_widths {
        *w += 2;
    }
    col_widths
}

/// Render the bordered table into `target`, highlighting `selected` data row.
fn render_table(target: &mut OptimizedBuffer, selected: usize) {
    let columns = columns();
    let rows = rows();
    let col_widths = compute_col_widths(&columns, &rows);

    target.clear(Rgba::from_rgb_hex(0x0D1117));

    let header_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let border_style = Style::fg(Rgba::from_rgb_hex(0x484F58));
    let row_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let alt_row_style = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let selected_style = Style::builder()
        .fg(Rgba::from_rgb_hex(0x0D1117))
        .bg(Rgba::from_rgb_hex(0xFFE66D))
        .bold()
        .build();

    // Draw top border
    let mut x = 0u32;
    target.draw_text(x, 0, "┌", border_style);
    x += 1;
    for (i, w) in col_widths.iter().enumerate() {
        let sep = if i < col_widths.len() - 1 {
            "┬"
        } else {
            "┐"
        };
        for _ in 0..*w {
            target.draw_text(x, 0, "─", border_style);
            x += 1;
        }
        target.draw_text(x, 0, sep, border_style);
        x += 1;
    }

    // Draw header row
    x = 0;
    target.draw_text(x, 1, "│", border_style);
    x += 1;
    for (i, col) in columns.iter().enumerate() {
        let padded = pad_cell(col.header, col_widths[i], col.align);
        target.draw_text(x, 1, &padded, header_style);
        x += col_widths[i] as u32;
        target.draw_text(x, 1, "│", border_style);
        x += 1;
    }

    // Draw separator after header
    x = 0;
    target.draw_text(x, 2, "├", border_style);
    x += 1;
    for (i, w) in col_widths.iter().enumerate() {
        let sep = if i < col_widths.len() - 1 {
            "┼"
        } else {
            "┤"
        };
        for _ in 0..*w {
            target.draw_text(x, 2, "─", border_style);
            x += 1;
        }
        target.draw_text(x, 2, sep, border_style);
        x += 1;
    }

    // Draw data rows
    for (row_idx, row) in rows.iter().enumerate() {
        let y = (3 + row_idx) as u32;
        let style = if row_idx == selected {
            selected_style
        } else if row_idx % 2 == 0 {
            row_style
        } else {
            alt_row_style
        };

        x = 0;
        target.draw_text(x, y, "│", border_style);
        x += 1;
        for (col_idx, cell) in row.iter().enumerate() {
            let padded = pad_cell(cell, col_widths[col_idx], columns[col_idx].align);
            target.draw_text(x, y, &padded, style);
            x += col_widths[col_idx] as u32;
            target.draw_text(x, y, "│", border_style);
            x += 1;
        }
    }

    // Draw bottom border
    let bottom_y = (3 + rows.len()) as u32;
    x = 0;
    target.draw_text(x, bottom_y, "└", border_style);
    x += 1;
    for (i, w) in col_widths.iter().enumerate() {
        let sep = if i < col_widths.len() - 1 {
            "┴"
        } else {
            "┘"
        };
        for _ in 0..*w {
            target.draw_text(x, bottom_y, "─", border_style);
            x += 1;
        }
        target.draw_text(x, bottom_y, sep, border_style);
        x += 1;
    }
}

/// Total rendered table dimensions (width, height).
fn table_size() -> (u32, u32) {
    let columns = columns();
    let rows = rows();
    let col_widths = compute_col_widths(&columns, &rows);
    let total_width: usize = col_widths.iter().sum::<usize>() + col_widths.len() + 1;
    let total_height = 2 + rows.len() + 2;
    (total_width as u32, total_height as u32)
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
    let (tw, th) = table_size();
    let row_count = rows().len();

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut selected: usize = 0;

    let mut panel = OptimizedBuffer::new(tw, th);

    loop {
        render_table(&mut panel, selected);
        {
            let b = renderer.buffer();
            b.clear(Rgba::from_rgb_hex(0x0D1117));
            for y in 0..th.min(height) {
                for x in 0..tw.min(width) {
                    if let Some(cell) = panel.get(x, y) {
                        b.set(x, y, *cell);
                    }
                }
            }
            let footer_y = height.saturating_sub(1);
            if footer_y < height && footer_y >= th {
                b.draw_text(
                    0,
                    footer_y,
                    "↑/↓ select row · q quit",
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
                    KeyCode::Up => selected = selected.saturating_sub(1),
                    KeyCode::Down => selected = (selected + 1).min(row_count - 1),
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

    let columns = columns();
    let rows = rows();
    let col_widths = compute_col_widths(&columns, &rows);
    let (tw, th) = table_size();

    let column_widths = col_widths
        .iter()
        .map(std::string::ToString::to_string)
        .collect();

    // Selection scenarios: first, middle, last.
    let last = rows.len() - 1;
    let selections = [0usize, rows.len() / 2, last];
    let mut selected_rows = Vec::new();
    let mut selected_highlights = Vec::new();
    for &sel in &selections {
        selected_rows.push(rows[sel].join("|"));
        // The selected row is drawn at buffer y = 3 + sel; report it + its style.
        selected_highlights.push(format!("sel={} y={} bg=#FFE66D", sel, 3 + sel));
    }

    // Render the table (selecting the unicode row) into a config-sized buffer.
    let mut panel = OptimizedBuffer::new(tw, th);
    render_table(&mut panel, 4);

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));
        for y in 0..th.min(height) {
            for x in 0..tw.min(width) {
                if let Some(cell) = panel.get(x, y) {
                    buffer.set(x, y, *cell);
                }
            }
        }
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[1, 3, 7.min(height.saturating_sub(1))]);

    let metrics = TableRenderMetrics {
        column_widths,
        selected_rows,
        selected_highlights,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"column_widths\": {},\n  \"selected_rows\": {},\n  \"selected_highlights\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.column_widths),
            json_string_array(&metrics.selected_rows),
            json_string_array(&metrics.selected_highlights),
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

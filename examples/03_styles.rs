//! Example 03: Text Styles and Attributes
//!
//! Demonstrates:
//! - `Style` builder pattern
//! - Shorthand style helpers (bold, italic, underline, etc.)
//! - Combining attributes and colors
//! - Background colors
//!
//! Note: Some terminals may not render all attributes (italic, blink, hidden).

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputPump};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style, TextAttributes};
use std::env;
use std::io;
use std::time::Duration;

const HELP_TEXT: &str = "03_styles - imported style demo

USAGE:
    03_styles [OPTIONS]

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
struct StyleRenderMetrics {
    attribute_samples: Vec<String>,
    combined_samples: Vec<String>,
    background_samples: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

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

fn draw_section_title(buffer: &mut OptimizedBuffer, width: u32, height: u32, y: u32, text: &str) {
    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        text,
        Style::fg(Rgba::WHITE).with_bold(),
    );
}

fn draw_individual_attributes(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    mut y: u32,
) -> u32 {
    draw_section_title(buffer, width, height, y, "Individual attributes:");
    y = y.saturating_add(1);

    let col1 = 2u32;
    let col2 = 24u32;
    let col3 = 46u32;

    draw_text(
        buffer,
        width,
        height,
        col1,
        y,
        "Normal text",
        Style::fg(Rgba::WHITE),
    );
    draw_text(
        buffer,
        width,
        height,
        col2,
        y,
        "Bold text",
        Style::fg(Rgba::WHITE).with_bold(),
    );
    draw_text(
        buffer,
        width,
        height,
        col3,
        y,
        "Italic text",
        Style::fg(Rgba::WHITE).with_italic(),
    );
    y = y.saturating_add(1);

    draw_text(
        buffer,
        width,
        height,
        col1,
        y,
        "Underline",
        Style::fg(Rgba::WHITE).with_underline(),
    );
    draw_text(
        buffer,
        width,
        height,
        col2,
        y,
        "Dim text",
        Style::builder().fg(Rgba::WHITE).dim().build(),
    );
    draw_text(
        buffer,
        width,
        height,
        col3,
        y,
        "Inverse",
        Style::builder().fg(Rgba::WHITE).inverse().build(),
    );
    y = y.saturating_add(1);

    draw_text(
        buffer,
        width,
        height,
        col1,
        y,
        "Strikethrough",
        Style::builder().fg(Rgba::WHITE).strikethrough().build(),
    );
    draw_text(
        buffer,
        width,
        height,
        col2,
        y,
        "Blink",
        Style::builder().fg(Rgba::WHITE).blink().build(),
    );

    draw_text(
        buffer,
        width,
        height,
        col3,
        y,
        "Hidden:",
        Style::fg(Rgba::WHITE),
    );
    draw_text(
        buffer,
        width,
        height,
        col3 + 8,
        y,
        "secret",
        Style::builder().fg(Rgba::WHITE).hidden().build(),
    );

    y
}

fn draw_combined_attributes(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    mut y: u32,
) -> u32 {
    y = y.saturating_add(2);
    draw_section_title(buffer, width, height, y, "Combined attributes:");
    y = y.saturating_add(1);

    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        "Bold + Italic",
        Style::fg(Rgba::WHITE).with_bold().with_italic(),
    );
    draw_text(
        buffer,
        width,
        height,
        26,
        y,
        "Bold + Underline",
        Style::fg(Rgba::WHITE).with_bold().with_underline(),
    );
    draw_text(
        buffer,
        width,
        height,
        52,
        y,
        "Bold + Italic + Underline",
        Style::fg(Rgba::WHITE)
            .with_bold()
            .with_italic()
            .with_underline(),
    );

    y
}

fn draw_builder_example(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    y = y.saturating_add(2);
    draw_section_title(buffer, width, height, y, "Style builder:");
    y = y.saturating_add(1);

    let builder_style = Style::builder()
        .fg(Rgba::from_rgb_hex(0xF7D794))
        .bg(Rgba::from_rgb_hex(0x303952))
        .bold()
        .italic()
        .build();

    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        "Builder: bold + italic on dark background",
        builder_style,
    );

    y
}

fn draw_color_attributes(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    y = y.saturating_add(2);
    draw_section_title(buffer, width, height, y, "Colors + attributes:");
    y = y.saturating_add(1);

    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        "Red bold",
        Style::fg(Rgba::RED).with_bold(),
    );
    draw_text(
        buffer,
        width,
        height,
        18,
        y,
        "Green italic",
        Style::fg(Rgba::GREEN).with_italic(),
    );
    draw_text(
        buffer,
        width,
        height,
        38,
        y,
        "Blue underline",
        Style::fg(Rgba::BLUE).with_underline(),
    );
    draw_text(
        buffer,
        width,
        height,
        60,
        y,
        "Yellow inverse",
        Style::builder()
            .fg(Rgba::from_rgb_hex(0xFBC531))
            .inverse()
            .build(),
    );

    y
}

fn draw_backgrounds(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    y = y.saturating_add(2);
    draw_section_title(buffer, width, height, y, "Background colors:");
    y = y.saturating_add(1);

    let white_on_black = Style::builder().fg(Rgba::WHITE).bg(Rgba::BLACK).build();
    let black_on_white = Style::builder().fg(Rgba::BLACK).bg(Rgba::WHITE).build();
    let blue_on_yellow = Style::builder()
        .fg(Rgba::from_rgb_hex(0x1E3799))
        .bg(Rgba::from_rgb_hex(0xFBC531))
        .build();

    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        "White on Black",
        white_on_black,
    );
    draw_text(
        buffer,
        width,
        height,
        26,
        y,
        "Black on White",
        black_on_white,
    );
    draw_text(
        buffer,
        width,
        height,
        48,
        y,
        "Blue on Yellow",
        blue_on_yellow,
    );

    y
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
    render_styles_demo(renderer.buffer(), width, height);
    renderer.present()?;

    let mut pump = InputPump::new_private();
    loop {
        let events = pump.poll(Duration::from_millis(50), &mut renderer)?;
        if events.iter().any(|e| matches!(e.event, Event::Key(_))) {
            return Ok(());
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    for _ in 0..frames {
        render_styles_demo(&mut buffer, width, height);
    }

    let metrics = extract_metrics(&buffer, width, height);
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"attribute_samples\": {},\n  \"combined_samples\": {},\n  \"background_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.attribute_samples),
            json_string_array(&metrics.combined_samples),
            json_string_array(&metrics.background_samples),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
}

fn render_styles_demo(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    let mut y = 1u32;
    buffer.clear(Rgba::from_rgb_hex(0x10131A));

    let title = "Text Styles Demo";
    let title_x = center_x(width, title);
    draw_text(
        buffer,
        width,
        height,
        title_x,
        y,
        title,
        Style::fg(Rgba::from_rgb_hex(0xECCC68)).with_bold(),
    );

    y = y.saturating_add(2);
    y = draw_individual_attributes(buffer, width, height, y);
    y = draw_combined_attributes(buffer, width, height, y);
    y = draw_builder_example(buffer, width, height, y);
    y = draw_color_attributes(buffer, width, height, y);
    let _ = draw_backgrounds(buffer, width, height, y);
}

fn extract_metrics(buffer: &OptimizedBuffer, _width: u32, height: u32) -> StyleRenderMetrics {
    let attribute_samples = [
        describe_cell(buffer, 2, 4),
        describe_cell(buffer, 24, 4),
        describe_cell(buffer, 46, 4),
        describe_cell(buffer, 2, 5),
        describe_cell(buffer, 24, 5),
        describe_cell(buffer, 46, 5),
    ]
    .into_iter()
    .flatten()
    .collect();

    let combined_samples = [
        describe_cell(buffer, 2, 9),
        describe_cell(buffer, 26, 9),
        describe_cell(buffer, 52, 9),
    ]
    .into_iter()
    .flatten()
    .collect();

    let background_samples = [
        describe_cell(buffer, 2, 18),
        describe_cell(buffer, 26, 18),
        describe_cell(buffer, 48, 18),
    ]
    .into_iter()
    .flatten()
    .collect();

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(buffer, &[1, 4, 9, 15, 18.min(height.saturating_sub(1))]);

    StyleRenderMetrics {
        attribute_samples,
        combined_samples,
        background_samples,
        sample_rows,
        non_space_cells,
    }
}

fn describe_cell(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<String> {
    buffer.get(x, y).map(|cell| {
        format!(
            "{}|fg={}|bg={}|attrs={}",
            cell.content.as_char().unwrap_or(' '),
            cell.fg,
            cell.bg,
            attribute_flags(cell.attributes)
        )
    })
}

fn attribute_flags(attributes: TextAttributes) -> String {
    let mut flags = Vec::new();
    if attributes.contains(TextAttributes::BOLD) {
        flags.push("bold");
    }
    if attributes.contains(TextAttributes::DIM) {
        flags.push("dim");
    }
    if attributes.contains(TextAttributes::ITALIC) {
        flags.push("italic");
    }
    if attributes.contains(TextAttributes::UNDERLINE) {
        flags.push("underline");
    }
    if attributes.contains(TextAttributes::BLINK) {
        flags.push("blink");
    }
    if attributes.contains(TextAttributes::INVERSE) {
        flags.push("inverse");
    }
    if attributes.contains(TextAttributes::HIDDEN) {
        flags.push("hidden");
    }
    if attributes.contains(TextAttributes::STRIKETHROUGH) {
        flags.push("strikethrough");
    }
    if flags.is_empty() {
        "none".to_string()
    } else {
        flags.join("+")
    }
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

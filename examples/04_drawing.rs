//! Example 04: Drawing Primitives
//!
//! Demonstrates:
//! - Box styles (`BoxStyle::{single,double,rounded,heavy,ascii}`)
//! - Horizontal and vertical lines
//! - Filled rectangles
//! - Simple composite layouts built from primitives

use cellblit as opentui;
use opentui::buffer::{BoxOptions, BoxStyle, TitleAlign};
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "04_drawing - imported drawing demo

USAGE:
    04_drawing [OPTIONS]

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
struct DrawingRenderMetrics {
    box_samples: Vec<String>,
    line_samples: Vec<String>,
    fill_samples: Vec<String>,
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

fn draw_hline(buffer: &mut OptimizedBuffer, x: u32, y: u32, len: u32, ch: char, style: Style) {
    for col in x..x.saturating_add(len) {
        buffer.set_blended(col, y, Cell::new(ch, style));
    }
}

fn draw_vline(buffer: &mut OptimizedBuffer, x: u32, y: u32, len: u32, ch: char, style: Style) {
    for row in y..y.saturating_add(len) {
        buffer.set_blended(x, row, Cell::new(ch, style));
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

fn draw_box_styles(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    draw_section_title(buffer, width, height, y, "Box styles:");
    y = y.saturating_add(1);

    let box_w = 12u32;
    let box_h = 5u32;
    let spacing = 2u32;
    let mut x = 2u32;

    let styles = [
        (
            "Single",
            BoxStyle::single(Style::fg(Rgba::from_rgb_hex(0x74B9FF))),
        ),
        (
            "Double",
            BoxStyle::double(Style::fg(Rgba::from_rgb_hex(0xFFEAA7))),
        ),
        (
            "Rounded",
            BoxStyle::rounded(Style::fg(Rgba::from_rgb_hex(0x55EFC4))),
        ),
        (
            "Heavy",
            BoxStyle::heavy(Style::fg(Rgba::from_rgb_hex(0xFAB1A0))),
        ),
        (
            "ASCII",
            BoxStyle::ascii(Style::fg(Rgba::from_rgb_hex(0xDFE6E9))),
        ),
    ];

    for (label, style) in styles {
        if x + box_w > width || y + box_h > height {
            break;
        }
        buffer.draw_box(x, y, box_w, box_h, style);
        let label_x = x + 1;
        let label_y = y + 2;
        draw_text(
            buffer,
            width,
            height,
            label_x,
            label_y,
            label,
            Style::fg(Rgba::WHITE),
        );
        x = x.saturating_add(box_w + spacing);
    }

    y.saturating_add(box_h + 1)
}

fn draw_lines(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    draw_section_title(buffer, width, height, y, "Lines:");
    y = y.saturating_add(1);

    let h_len = width.saturating_sub(8).min(22);
    if y < height {
        draw_hline(
            buffer,
            4,
            y,
            h_len,
            '─',
            Style::fg(Rgba::from_rgb_hex(0xA29BFE)),
        );
        draw_text(
            buffer,
            width,
            height,
            4 + h_len + 2,
            y,
            "Horizontal",
            Style::fg(Rgba::WHITE),
        );
    }

    y = y.saturating_add(1);
    let v_len = height.saturating_sub(y.saturating_add(2)).min(4);
    if y < height && v_len > 0 {
        draw_vline(
            buffer,
            4,
            y,
            v_len,
            '│',
            Style::fg(Rgba::from_rgb_hex(0xFD79A8)),
        );
        draw_text(
            buffer,
            width,
            height,
            6,
            y + v_len / 2,
            "Vertical",
            Style::fg(Rgba::WHITE),
        );
    }

    y.saturating_add(v_len + 1)
}

fn draw_filled_rect(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    draw_section_title(buffer, width, height, y, "Filled rectangle:");
    y = y.saturating_add(1);

    let rect_w = width.saturating_sub(10).min(26);
    let rect_h = height.saturating_sub(y.saturating_add(2)).min(5);
    if rect_w >= 4 && rect_h >= 3 {
        let x = 4u32;
        buffer.fill_rect(
            x,
            y,
            rect_w,
            rect_h,
            Rgba::from_hex("#2d3436cc").expect("valid"),
        );
        buffer.draw_box(
            x,
            y,
            rect_w,
            rect_h,
            BoxStyle::single(Style::fg(Rgba::from_rgb_hex(0xDFE6E9))),
        );
        draw_text(
            buffer,
            width,
            height,
            x + 2,
            y + rect_h / 2,
            "fill_rect + box",
            Style::fg(Rgba::WHITE),
        );
    }

    y.saturating_add(rect_h + 1)
}

fn draw_composite_panel(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    draw_section_title(buffer, width, height, y, "Composite layout:");
    y = y.saturating_add(1);

    let panel_w = width.saturating_sub(6).min(40);
    let panel_h = height.saturating_sub(y + 2).min(7);
    if panel_w >= 6 && panel_h >= 4 {
        let x = 3u32;
        let mut options =
            BoxOptions::new(BoxStyle::double(Style::fg(Rgba::from_rgb_hex(0x81ECEC))));
        options.fill = Some(Rgba::from_hex("#1e272e88").expect("valid"));
        options.title = Some("Panel".to_string());
        options.title_align = TitleAlign::Center;
        buffer.draw_box_with_options(x, y, panel_w, panel_h, options);

        let split_x = x + panel_w / 2;
        draw_vline(
            buffer,
            split_x,
            y + 1,
            panel_h.saturating_sub(2),
            '│',
            Style::fg(Rgba::from_rgb_hex(0x81ECEC)),
        );
        draw_hline(
            buffer,
            x + 1,
            y + panel_h / 2,
            panel_w.saturating_sub(2),
            '─',
            Style::fg(Rgba::from_rgb_hex(0x81ECEC)),
        );

        draw_text(
            buffer,
            width,
            height,
            x + 2,
            y + 2,
            "Left pane",
            Style::fg(Rgba::WHITE),
        );
        draw_text(
            buffer,
            width,
            height,
            split_x + 2,
            y + 2,
            "Right pane",
            Style::fg(Rgba::WHITE),
        );
    }

    y.saturating_add(panel_h + 1)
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
    render_drawing_demo(renderer.buffer(), width, height);
    renderer.present()?;
    // VMIN=0/VTIME=1 makes read() non-blocking (see terminal::raw); loop until a
    // real keypress arrives so the demo stays up instead of flashing and exiting.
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
    let frames = config.max_frames.unwrap_or(1).max(1);

    for _ in 0..frames {
        render_drawing_demo(&mut buffer, width, height);
    }

    let metrics = extract_metrics(&buffer, width, height);
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"box_samples\": {},\n  \"line_samples\": {},\n  \"fill_samples\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.box_samples),
            json_string_array(&metrics.line_samples),
            json_string_array(&metrics.fill_samples),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
}

fn render_drawing_demo(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    let mut y = 1u32;
    buffer.clear(Rgba::from_rgb_hex(0x101820));

    let title = "Drawing Primitives";
    let title_x = center_x(width, title);
    draw_text(
        buffer,
        width,
        height,
        title_x,
        y,
        title,
        Style::fg(Rgba::from_rgb_hex(0xF6E58D)).with_bold(),
    );

    y = y.saturating_add(2);
    y = draw_box_styles(buffer, width, height, y);
    y = draw_lines(buffer, width, height, y);
    y = draw_filled_rect(buffer, width, height, y);
    let _ = draw_composite_panel(buffer, width, height, y);
}

fn extract_metrics(buffer: &OptimizedBuffer, _width: u32, height: u32) -> DrawingRenderMetrics {
    let box_samples = [
        describe_cell(buffer, 2, 4),
        describe_cell(buffer, 16, 4),
        describe_cell(buffer, 30, 4),
        describe_cell(buffer, 44, 4),
        describe_cell(buffer, 58, 4),
    ]
    .into_iter()
    .flatten()
    .collect();

    let line_samples = [
        describe_cell(buffer, 4, 11),
        describe_cell(buffer, 4, 12),
        describe_cell(buffer, 4, 13),
    ]
    .into_iter()
    .flatten()
    .collect();

    let fill_samples = [
        describe_cell(buffer, 4, 18),
        describe_cell(buffer, 6, 20),
        describe_cell(buffer, 23, 21.min(height.saturating_sub(1))),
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
    let sample_rows = sample_rows(buffer, &[1, 4, 11, 18, 21.min(height.saturating_sub(1))]);

    DrawingRenderMetrics {
        box_samples,
        line_samples,
        fill_samples,
        sample_rows,
        non_space_cells,
    }
}

fn describe_cell(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<String> {
    buffer.get(x, y).map(|cell| {
        format!(
            "{}|fg={}|bg={}",
            cell.content.as_char().unwrap_or(' '),
            cell.fg,
            cell.bg,
        )
    })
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

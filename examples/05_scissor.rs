//! Example 05: Scissor Clipping
//!
//! Demonstrates how scissor rectangles clip drawing operations.
//! - Push a scissor region
//! - Draw content that overflows
//! - Pop scissor to restore full drawing area

use cellblit as opentui;
use opentui::buffer::ClipRect;
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "05_scissor - imported scissor demo

USAGE:
    05_scissor [OPTIONS]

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

fn draw_stripes(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    even: Rgba,
    odd: Rgba,
) {
    for row in 0..h {
        let color = if row % 2 == 0 { even } else { odd };
        buffer.fill_rect(x, y + row, w, 1, color);
    }
}

fn draw_scissor_region(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    scissor_x: u32,
    scissor_y: u32,
    scissor_w: u32,
    scissor_h: u32,
) {
    buffer.draw_box(
        scissor_x,
        scissor_y,
        scissor_w,
        scissor_h,
        opentui::buffer::BoxStyle::single(Style::fg(Rgba::from_rgb_hex(0x576574))),
    );

    let clip = ClipRect::new(
        i32::try_from(scissor_x).unwrap_or(0),
        i32::try_from(scissor_y).unwrap_or(0),
        scissor_w,
        scissor_h,
    );
    buffer.push_scissor(clip);

    let stripe_a = Rgba::from_rgb_hex(0x2D3436).with_alpha(0.85);
    let stripe_b = Rgba::from_rgb_hex(0x1E272E).with_alpha(0.85);
    draw_stripes(
        buffer,
        scissor_x + 1,
        scissor_y + 1,
        scissor_w - 2,
        scissor_h - 2,
        stripe_a,
        stripe_b,
    );

    draw_text(
        buffer,
        width,
        height,
        scissor_x.saturating_sub(2),
        scissor_y + 1,
        "This text is clipped on the left and right.",
        Style::fg(Rgba::from_rgb_hex(0xFECA57)),
    );

    let inner_x = scissor_x + 3;
    let inner_y = scissor_y + 3;
    let inner_w = scissor_w.saturating_sub(6);
    let inner_h = scissor_h.saturating_sub(6);
    if inner_w >= 4 && inner_h >= 3 {
        let inner_clip = ClipRect::new(
            i32::try_from(inner_x).unwrap_or(0),
            i32::try_from(inner_y).unwrap_or(0),
            inner_w,
            inner_h,
        );
        buffer.push_scissor(inner_clip);

        let cross_style = Style::fg(Rgba::from_rgb_hex(0x54A0FF));
        draw_hline(
            buffer,
            inner_x,
            inner_y + inner_h / 2,
            inner_w,
            '─',
            cross_style,
        );
        draw_vline(
            buffer,
            inner_x + inner_w / 2,
            inner_y,
            inner_h,
            '│',
            cross_style,
        );

        draw_text(
            buffer,
            width,
            height,
            inner_x + 1,
            inner_y + 1,
            "Nested clip",
            Style::fg(Rgba::WHITE).with_bold(),
        );

        buffer.pop_scissor();
    }

    buffer.pop_scissor();
}

fn draw_scissor_demo(buffer: &mut OptimizedBuffer, width: u32, height: u32, mut y: u32) -> u32 {
    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        "Only the content inside the box is visible after pushing a scissor.",
        Style::fg(Rgba::WHITE),
    );
    y = y.saturating_add(2);

    let scissor_x = 4u32;
    let scissor_y = y;
    let scissor_w = width.saturating_sub(8).clamp(12, 52);
    let scissor_h = height
        .saturating_sub(scissor_y.saturating_add(6))
        .clamp(6, 10);

    if scissor_x + scissor_w < width && scissor_y + scissor_h < height {
        draw_scissor_region(
            buffer, width, height, scissor_x, scissor_y, scissor_w, scissor_h,
        );
    }

    y = scissor_y.saturating_add(scissor_h + 2);
    draw_text(
        buffer,
        width,
        height,
        2,
        y,
        "After popping the scissor, drawing returns to full screen.",
        Style::fg(Rgba::WHITE),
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
    render_scene(renderer.buffer(), width, height);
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
    let (w, h) = config.headless_size;
    let width = u32::from(w);
    let height = u32::from(h);
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(1).max(1);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height);
    }
    let sample_rows = sample_rows(&buffer, &[1, 6, 10, 14]);
    let metrics = serde_like_scissor(&buffer);
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"clip_bounds\": {{\n    \"x\": 4,\n    \"y\": 5,\n    \"w\": {},\n    \"h\": {}\n  }},\n  \"clipped_markers\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            width,
            height,
            frames,
            width.saturating_sub(8).clamp(12, 52),
            height.saturating_sub(11).clamp(6, 10),
            json_string_array(&metrics),
            json_string_array(&sample_rows),
            non_space_cells(&buffer),
        );
    }
    Ok(())
}

fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    let mut y = 1u32;
    buffer.clear(Rgba::from_rgb_hex(0x0F111A));
    let title = "Scissor Clipping";
    let title_x = center_x(width, title);
    draw_text(
        buffer,
        width,
        height,
        title_x,
        y,
        title,
        Style::fg(Rgba::from_rgb_hex(0xC7ECEE)).with_bold(),
    );
    y = y.saturating_add(2);
    let _ = draw_scissor_demo(buffer, width, height, y);
}

fn serde_like_scissor(buffer: &OptimizedBuffer) -> Vec<String> {
    [(4, 6), (5, 6), (2, 6), (7, 9), (26, 9), (55, 6)]
        .iter()
        .filter_map(|(x, y)| {
            buffer.get(*x, *y).map(|cell| {
                format!(
                    "{},{}:{}|fg={}|bg={}",
                    x,
                    y,
                    cell.content.as_char().unwrap_or(' '),
                    cell.fg,
                    cell.bg
                )
            })
        })
        .collect()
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
    value
        .chars()
        .flat_map(|ch| match ch {
            '\\' => "\\\\".chars().collect::<Vec<_>>(),
            '"' => "\\\"".chars().collect(),
            '\n' => "\\n".chars().collect(),
            '\r' => "\\r".chars().collect(),
            '\t' => "\\t".chars().collect(),
            _ => vec![ch],
        })
        .collect()
}

fn non_space_cells(buffer: &OptimizedBuffer) -> usize {
    buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count()
}

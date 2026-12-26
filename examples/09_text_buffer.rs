//! Example 09: `TextBuffer` and Styled Segments
//!
//! Demonstrates:
//! - Building styled text with `TextBuffer` highlights
//! - Practical styling patterns (logs, code snippet)
//! - Rendering via `TextBufferView`
//! - Wide character width handling

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style, TextBuffer, TextBufferView};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "09_text_buffer - imported text buffer demo

USAGE:
    09_text_buffer [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 90x24)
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
            headless_size: (90, 24),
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

fn add_highlight_substring(
    buffer: &mut TextBuffer,
    line_idx: usize,
    line_text: &str,
    needle: &str,
    style: Style,
) {
    let Some(byte_start) = line_text.find(needle) else {
        return;
    };
    let char_start = line_text[..byte_start].chars().count();
    let char_end = char_start + needle.chars().count();
    buffer.add_highlight_line(line_idx, char_start, char_end, style, 1, None);
}

const DEMO_HIGHLIGHTS: [(usize, &str, u32, bool); 14] = [
    (0, "TextBuffer Demo", 0xF6B93B, true),
    (3, "quick", 0x2ECC71, false),
    (3, "brown", 0xE67E22, false),
    (3, "lazy", 0x3498DB, false),
    (6, "[INFO]", 0x00CEC9, true),
    (7, "[WARN]", 0xFDCB6E, true),
    (8, "[ERROR]", 0xE74C3C, true),
    (11, "fn", 0x74B9FF, true),
    (12, "let", 0x74B9FF, true),
    (12, "42", 0xA29BFE, true),
    (13, "println!", 0x74B9FF, true),
    (13, "\"Hello, {x}!\"", 0x55EFC4, false),
    (16, "漢字", 0xFF6B6B, true),
    (16, "😀", 0xFECA57, true),
];

fn apply_demo_highlights(buffer: &mut TextBuffer, lines: &[&str]) {
    for &(line_idx, needle, hex, bold) in &DEMO_HIGHLIGHTS {
        let base = Style::fg(Rgba::from_rgb_hex(hex));
        let style = if bold { base.with_bold() } else { base };
        add_highlight_substring(buffer, line_idx, lines[line_idx], needle, style);
    }
}

fn build_text_buffer() -> TextBuffer {
    let lines = [
        "TextBuffer Demo",
        "",
        "Simple styled text:",
        "The quick brown fox jumps over the lazy dog.",
        "",
        "Log message styling:",
        "[INFO]  Application started successfully",
        "[WARN]  Configuration file missing, using defaults",
        "[ERROR] Failed to connect to database",
        "",
        "Code snippet:",
        "fn main() {",
        "    let x = 42;",
        "    println!(\"Hello, {x}!\");",
        "}",
        "",
        "Wide characters: 漢字 😀 emoji width demo",
    ];
    let text = lines.join("\n");
    let mut buffer = TextBuffer::new();
    buffer.set_text(&text);
    apply_demo_highlights(&mut buffer, &lines);
    buffer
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
    let highlight_samples = [(0, 1), (4, 4), (0, 7), (5, 7), (13, 13), (17, 17), (20, 17)]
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
        .collect::<Vec<_>>();
    let sample_rows = sample_rows(&buffer, &[0, 3, 6, 12, 17]);
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"highlight_samples\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&highlight_samples),
            json_string_array(&sample_rows),
            non_space_cells(&buffer)
        );
    }
    Ok(())
}

fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    let text_buffer = build_text_buffer();
    buffer.clear(Rgba::from_rgb_hex(0x0F111A));
    let title = "TextBuffer Demo";
    let title_x = center_x(width, title);
    buffer.draw_text(
        title_x,
        0,
        title,
        Style::fg(Rgba::from_rgb_hex(0xF6B93B)).with_bold(),
    );
    let view = TextBufferView::new(&text_buffer).viewport(0, 1, width, height.saturating_sub(1));
    view.render_to(buffer, 0, 1);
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

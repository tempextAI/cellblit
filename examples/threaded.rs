//! Example demonstrating the threaded renderer.

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::renderer::ThreadedRenderer;
use opentui::{OptimizedBuffer, Rgba, Style};
use std::env;
use std::io;
use std::thread;
use std::time::Duration;

const HELP_TEXT: &str = "threaded - imported threaded renderer demo

USAGE:
    threaded [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit frames (default interactive/headless: 10)
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: u32,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: 10,
        }
    }
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        return run_headless(&config);
    }
    run_interactive(&config)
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
                config.max_frames = value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --max-frames value")
                })?;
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

fn run_interactive(config: &Config) -> io::Result<()> {
    let mut renderer = ThreadedRenderer::new(
        u32::from(config.headless_size.0),
        u32::from(config.headless_size.1),
    )?;
    for frame in 0..config.max_frames {
        renderer.clear();
        render_frame(renderer.buffer(), u32::from(config.headless_size.0), frame);
        renderer.present()?;
        thread::sleep(Duration::from_millis(100));
    }
    renderer.shutdown()?;
    println!("\nThreaded renderer example completed.");
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let width = u32::from(config.headless_size.0);
    let height = u32::from(config.headless_size.1);
    let mut buffer = OptimizedBuffer::new(width, height);
    for frame in 0..config.max_frames {
        render_frame(&mut buffer, width, frame);
    }
    let sample_rows = sample_rows(&buffer, &[1, 3, 5]);
    let markers = [(2, 1), (10, 3), (25, 3), (2, 5)]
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
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"markers\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            config.max_frames,
            width,
            height,
            config.max_frames,
            json_string_array(&markers),
            json_string_array(&sample_rows),
            non_space_cells(&buffer)
        );
    }
    Ok(())
}

fn render_frame(buffer: &mut OptimizedBuffer, width: u32, frame: u32) {
    buffer.clear(Rgba::BLACK);
    let title = format!("Frame {frame}");
    let title_style = Style::builder().fg(Rgba::WHITE).bold().build();
    buffer.draw_text(2, 1, &title, title_style);
    let bar_x = frame * 5;
    let bar = "██████████";
    let bar_display: String = bar
        .chars()
        .take((width.saturating_sub(bar_x) as usize).min(10))
        .collect();
    buffer.draw_text(bar_x, 3, &bar_display, Style::fg(Rgba::GREEN));
    buffer.draw_text(2, 5, "Press Ctrl+C to exit", Style::dim());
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

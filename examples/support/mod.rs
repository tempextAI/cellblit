//! Command-line and headless-report helpers shared by the dual-mode examples
//! that declare `mod support;` (`29_slider` and `36_nested_zindex`).
//!
//! This directory is a module, not an example: Cargo builds `examples/*.rs`
//! and `examples/*/main.rs` as examples, and it has no `main.rs`. Every item
//! here must be used by each example that includes it, or that example's
//! build reports dead code.

use cellblit::OptimizedBuffer;
use std::io;

/// The options every dual-mode example accepts.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub headless: bool,
    /// `--headless-size`; 80x24 when absent.
    pub headless_size: Option<(u16, u16)>,
    pub headless_dump_json: bool,
    pub max_frames: Option<u64>,
}

impl Config {
    /// The headless buffer size in cells.
    pub fn size(&self) -> (u32, u32) {
        let (width, height) = self.headless_size.unwrap_or((80, 24));
        (u32::from(width), u32::from(height))
    }

    /// The number of headless frames: `--max-frames`, at least one.
    pub fn frames(&self) -> u64 {
        self.max_frames.unwrap_or(1).max(1)
    }
}

/// Parse the dual-mode options. `-h` or `--help` prints `help` and exits.
pub fn parse_args(mut args: impl Iterator<Item = String>, help: &str) -> io::Result<Config> {
    let mut config = Config::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{help}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let value = next_value(&mut args, "--max-frames")?;
                let invalid_frames = || invalid("invalid --max-frames value");
                config.max_frames = Some(value.parse().map_err(|_| invalid_frames())?);
            }
            "--headless-size" => {
                let value = next_value(&mut args, "--headless-size")?;
                config.headless_size = Some(parse_size(&value)?);
            }
            other => return Err(invalid(&format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// The value after `flag` on the command line.
fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> io::Result<String> {
    args.next()
        .ok_or_else(|| invalid(&format!("missing value for {flag}")))
}

/// `WxH`, each side at least one cell.
fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let (w, h) = value
        .split_once('x')
        .ok_or_else(|| invalid("expected size in WxH format"))?;
    let width = w.parse::<u16>().map_err(|_| invalid("invalid width"))?;
    let height = h.parse::<u16>().map_err(|_| invalid("invalid height"))?;
    Ok((width.max(1), height.max(1)))
}

/// The characters of one buffer row, with blank cells as spaces and the
/// trailing spaces removed.
pub fn row_text(buffer: &OptimizedBuffer, row: u32) -> String {
    let glyph = |x| buffer.get(x, row).and_then(|cell| cell.content.as_char());
    let line: String = (0..buffer.width())
        .map(|x| glyph(x).unwrap_or(' '))
        .collect();
    line.trim_end().to_string()
}

/// A JSON array of strings, on one line.
pub fn json_string_array(values: &[String]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|value| format!("\"{}\"", escape_json(value)))
        .collect();
    format!("[{}]", items.join(", "))
}

/// Escape a string for a JSON string literal.
pub fn escape_json(value: &str) -> String {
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

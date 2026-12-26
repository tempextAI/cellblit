//! Example 85: Extended underline styles and overline
//!
//! Demonstrates:
//! - `ExtendedStyle`: double, curly, dotted, and dashed underlines, an
//!   underline colour, and an overline, applied to drawn text with
//!   `OptimizedBuffer::set_extended_style`
//! - `Capabilities::styled_underlines`, which decides whether the writer sends
//!   the styled forms (SGR `4:n` and `58`) or falls back to a plain underline
//!
//! Interactive by default: it draws the samples, states the capability
//! verdict, and exits on any key. `--styled-underlines on|off` overrides
//! detection so both output forms can be seen in one terminal.
//! `--headless` needs no terminal: it writes each sample's style through
//! an `AnsiWriter` with the capability on and off and prints the SGR bytes.

use cellblit as opentui;
use opentui::ansi::AnsiWriter;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{
    ColorMode, ExtendedStyle, OptimizedBuffer, Renderer, Rgba, Style, TextAttributes,
    UnderlineStyle,
};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "85_underline_styles - extended underline styles and overline

USAGE:
    85_underline_styles [OPTIONS]

OPTIONS:
    -h, --help                    Print this help message and exit
    --styled-underlines <on|off>  Override the detected capability
    --headless              Print the SGR each sample produces, styled and plain
";

const BACKGROUND: u32 = 0x10131A;
const LABEL_X: u32 = 2;
const SAMPLE_X: u32 = 24;
const FIRST_ROW: u32 = 3;

struct Sample {
    label: &'static str,
    style: Style,
    ext: ExtendedStyle,
}

fn samples() -> Vec<Sample> {
    let red = Rgba::from_rgb_hex(0xE74C3C);
    let blue = Rgba::from_rgb_hex(0x4A90D9);
    let plain = Style::fg(Rgba::WHITE);
    let styled = ExtendedStyle::underline;
    vec![
        Sample {
            label: "Attribute underline",
            style: plain.with_underline(),
            ext: ExtendedStyle::NONE,
        },
        Sample {
            label: "Single",
            style: plain,
            ext: styled(UnderlineStyle::Single),
        },
        Sample {
            label: "Double",
            style: plain,
            ext: styled(UnderlineStyle::Double),
        },
        Sample {
            label: "Curly",
            style: plain,
            ext: styled(UnderlineStyle::Curly),
        },
        Sample {
            label: "Dotted",
            style: plain,
            ext: styled(UnderlineStyle::Dotted),
        },
        Sample {
            label: "Dashed",
            style: plain,
            ext: styled(UnderlineStyle::Dashed),
        },
        Sample {
            label: "Curly, red",
            style: plain,
            ext: styled(UnderlineStyle::Curly).with_underline_color(red),
        },
        Sample {
            label: "Dashed, blue",
            style: plain,
            ext: styled(UnderlineStyle::Dashed).with_underline_color(blue),
        },
        Sample {
            label: "Overline",
            style: plain,
            ext: ExtendedStyle::overline(),
        },
        Sample {
            label: "Overline, double",
            style: plain,
            ext: styled(UnderlineStyle::Double).with_overline(true),
        },
    ]
}

fn text_len_u32(text: &str) -> u32 {
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

fn render_demo(buffer: &mut OptimizedBuffer, styled_underlines: bool, verdict: &str) {
    buffer.clear(Rgba::from_rgb_hex(BACKGROUND));
    buffer.draw_text(
        LABEL_X,
        1,
        "Extended underline styles",
        Style::fg(Rgba::from_rgb_hex(0xECCC68)).with_bold(),
    );

    let sample_text = "The quick brown fox";
    let mut y = FIRST_ROW;
    for sample in samples() {
        buffer.draw_text(
            LABEL_X,
            y,
            sample.label,
            Style::fg(Rgba::from_rgb_hex(0x9AA5B1)),
        );
        buffer.draw_text(SAMPLE_X, y, sample_text, sample.style);
        buffer.set_extended_style(SAMPLE_X, y, text_len_u32(sample_text), 1, sample.ext);
        y += 1;
    }

    y += 1;
    let state = if styled_underlines { "on" } else { "off" };
    buffer.draw_text(
        LABEL_X,
        y,
        &format!("styled_underlines: {state} ({verdict})"),
        Style::fg(Rgba::WHITE),
    );
    y += 1;
    let note = if styled_underlines {
        "The writer sends SGR 4:n and 58 as drawn."
    } else {
        "Every underline falls back to a plain SGR 4 with no colour."
    };
    buffer.draw_text(LABEL_X, y, note, Style::fg(Rgba::from_rgb_hex(0x9AA5B1)));
    buffer.draw_text(
        LABEL_X,
        y + 2,
        "Press any key to exit.",
        Style::fg(Rgba::from_rgb_hex(0x9AA5B1)),
    );
}

fn parse_switch(value: Option<&str>) -> io::Result<bool> {
    match value {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "--styled-underlines takes on or off",
        )),
    }
}

fn main() -> io::Result<()> {
    let mut forced = None;
    let mut headless = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                return Ok(());
            }
            "--styled-underlines" => forced = Some(parse_switch(args.next().as_deref())?),
            "--headless" => headless = true,
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown argument: {other}"),
                ));
            }
        }
    }

    if headless {
        run_headless();
        return Ok(());
    }
    run_interactive(forced)
}

fn run_interactive(forced: Option<bool>) -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let verdict = forced.map_or("detected", |enabled| {
        renderer.capabilities_mut().styled_underlines = enabled;
        "forced"
    });
    let styled_underlines = renderer.capabilities().styled_underlines;
    let _raw_guard = enable_raw_mode()?;

    render_demo(renderer.buffer(), styled_underlines, verdict);
    renderer.present()?;
    // VMIN=0/VTIME=1 makes read() non-blocking (see terminal::raw); loop until a
    // real keypress arrives, with terminal probe replies filtered out, as
    // examples/03_styles.rs does.
    let mut key = [0u8; 1];
    loop {
        let n = io::stdin().read(&mut key)?;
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

/// The SGR bytes the writer spends on one cell's attributes and extended
/// style, with ESC shown as `\e`.
fn style_bytes(attributes: TextAttributes, ext: ExtendedStyle, styled: bool) -> String {
    let mut writer = AnsiWriter::with_color_mode(Vec::new(), ColorMode::TrueColor);
    writer.set_styled_underlines(styled);
    writer.set_cell_style(attributes, ext);
    String::from_utf8_lossy(writer.buffer()).replace('\x1b', "\\e")
}

fn run_headless() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    render_demo(&mut buffer, true, "headless");

    for (y, sample) in (FIRST_ROW..).zip(samples()) {
        let cell = buffer
            .get(SAMPLE_X, y)
            .expect("sample rows fit the headless buffer");
        let styled = style_bytes(cell.attributes, cell.ext, true);
        let plain = style_bytes(cell.attributes, cell.ext, false);
        println!("{:<20} styled: {styled:<30} plain: {plain}", sample.label);
    }
}

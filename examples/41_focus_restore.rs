//! Demo 41: Focus Restore Demo — Focus Management with Overlay Stack
//!
//! Simulates a focus stack with modal overlays. Active focus is
//! highlighted with double borders. Shows focus transitions across
//! multiple frames including overlay open/close cycles.
//!
//! Run with: cargo run --example `41_focus_restore`

// Terminal coordinates are bounded; all casts safe.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "41_focus_restore - focus stack with overlay restore demo

USAGE:
    41_focus_restore [OPTIONS]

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

struct Region {
    label: &'static str,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Clone, Debug)]
struct FocusMetrics {
    focus_states: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// Guarded single-glyph write — never draws outside the buffer.
fn put(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    ch: &str,
    style: Style,
) {
    if x < width && y < height {
        buffer.draw_text(x, y, ch, style);
    }
}

fn draw_focused_box(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    r: &Region,
    color: Rgba,
) {
    let border = Style::fg(color);
    let label_style = Style::fg(Rgba::WHITE).with_bold();
    // Double border for focus
    for dx in 0..r.w {
        put(buffer, width, height, r.x + dx, r.y, "═", border);
        put(buffer, width, height, r.x + dx, r.y + 1, "─", border);
        put(buffer, width, height, r.x + dx, r.y + r.h - 2, "─", border);
        put(buffer, width, height, r.x + dx, r.y + r.h - 1, "═", border);
    }
    for dy in 0..r.h {
        put(buffer, width, height, r.x, r.y + dy, "║", border);
        put(buffer, width, height, r.x + 1, r.y + dy, "│", border);
        put(buffer, width, height, r.x + r.w - 2, r.y + dy, "│", border);
        put(buffer, width, height, r.x + r.w - 1, r.y + dy, "║", border);
    }
    if r.w > 4 && r.h > 4 {
        put(
            buffer,
            width,
            height,
            r.x + 2,
            r.y + 2,
            r.label,
            label_style,
        );
    }
}

fn draw_unfocused_box(buffer: &mut OptimizedBuffer, width: u32, height: u32, r: &Region) {
    let border = Style::fg(Rgba::from_rgb_hex(0x484F58));
    for dx in 0..r.w {
        put(buffer, width, height, r.x + dx, r.y, "─", border);
        put(buffer, width, height, r.x + dx, r.y + r.h - 1, "─", border);
    }
    for dy in 0..r.h {
        put(buffer, width, height, r.x, r.y + dy, "│", border);
        put(buffer, width, height, r.x + r.w - 1, r.y + dy, "│", border);
    }
    if r.w > 4 && r.h > 4 {
        put(
            buffer,
            width,
            height,
            r.x + 2,
            r.y + 2,
            r.label,
            Style::fg(Rgba::from_rgb_hex(0x8B949E)),
        );
    }
}

fn draw_overlay(buffer: &mut OptimizedBuffer, width: u32, height: u32, label: &str) {
    let ox = 10u32;
    let oy = 3u32;
    let ow = 40u32;
    let oh = 8u32;
    let color = Rgba::from_rgb_hex(0xE94560);
    let border = Style::fg(color);
    // Background
    for dy in 0..oh {
        for dx in 0..ow {
            put(
                buffer,
                width,
                height,
                ox + dx,
                oy + dy,
                " ",
                Style::fg(Rgba::from_rgb_hex(0x161B22)),
            );
        }
    }
    // Double border
    for dx in 0..ow {
        put(buffer, width, height, ox + dx, oy, "═", border);
        put(buffer, width, height, ox + dx, oy + 1, "─", border);
        put(buffer, width, height, ox + dx, oy + oh - 2, "─", border);
        put(buffer, width, height, ox + dx, oy + oh - 1, "═", border);
    }
    for dy in 0..oh {
        put(buffer, width, height, ox, oy + dy, "║", border);
        put(buffer, width, height, ox + 1, oy + dy, "│", border);
        put(buffer, width, height, ox + ow - 2, oy + dy, "│", border);
        put(buffer, width, height, ox + ow - 1, oy + dy, "║", border);
    }
    put(
        buffer,
        width,
        height,
        ox + 2,
        oy + 2,
        label,
        Style::fg(Rgba::WHITE).with_bold(),
    );
    put(
        buffer,
        width,
        height,
        ox + 2,
        oy + 4,
        "Press Esc to close overlay",
        Style::fg(Rgba::from_rgb_hex(0x8B949E)),
    );
}

const fn regions() -> [Region; 3] {
    [
        Region {
            label: "Main Panel",
            x: 2,
            y: 2,
            w: 56,
            h: 6,
        },
        Region {
            label: "Sidebar",
            x: 2,
            y: 9,
            w: 18,
            h: 5,
        },
        Region {
            label: "Footer",
            x: 22,
            y: 9,
            w: 36,
            h: 5,
        },
    ]
}

/// Render the focus scene for `focus_idx`. When `overlay` is true the modal is
/// shown and no region is highlighted (focus is on the overlay).
fn render_focus(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    label: &str,
    focus_idx: usize,
    overlay: bool,
) {
    let regions = regions();
    let focus_color = Rgba::from_rgb_hex(0x4ECDC4);

    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    put(
        buffer,
        width,
        height,
        2,
        0,
        label,
        Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold(),
    );

    for (i, r) in regions.iter().enumerate() {
        if i == focus_idx && !overlay {
            draw_focused_box(buffer, width, height, r, focus_color);
        } else {
            draw_unfocused_box(buffer, width, height, r);
        }
    }

    if overlay {
        draw_overlay(buffer, width, height, "Settings Overlay");
    }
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
    let region_count = regions().len();

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut focus: usize = 0;
    let mut saved_focus: usize = 0;
    let mut overlay = false;

    loop {
        {
            let b = renderer.buffer();
            let label = if overlay {
                "Overlay opened — focus saved".to_string()
            } else {
                format!("Focus: {}", regions()[focus].label)
            };
            render_focus(b, width, height, &label, focus, overlay);
            let footer_y = height.saturating_sub(1);
            if footer_y < height {
                b.draw_text(
                    2,
                    footer_y,
                    "Tab cycle focus · o overlay · Esc close · q quit",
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
                    KeyCode::Tab => {
                        if !overlay {
                            focus = (focus + 1) % region_count; // wrap-around
                        }
                    }
                    KeyCode::Char('o') => {
                        if !overlay {
                            saved_focus = focus; // save focus before overlay
                            overlay = true;
                        }
                    }
                    KeyCode::Esc => {
                        if overlay {
                            overlay = false;
                            focus = saved_focus; // restore focus
                        } else {
                            return Ok(());
                        }
                    }
                    KeyCode::Char('q') => return Ok(()),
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

    let regions = regions();
    let region_count = regions.len();

    // Enumerate the full focus cycle (Tab through every region, wrapping back to
    // the first) plus the overlay save/restore sequence.
    let scenarios: Vec<(String, usize, bool)> = vec![
        ("focus_main".to_string(), 0, false),
        ("tab_sidebar".to_string(), 1, false),
        ("tab_footer".to_string(), 2, false),
        (
            "tab_wrap_main".to_string(),
            region_count % region_count,
            false,
        ),
        ("overlay_open_saved_main".to_string(), 0, true),
        ("overlay_closed_restored_main".to_string(), 0, false),
    ];

    let mut focus_states = Vec::new();
    let mut buffer = OptimizedBuffer::new(width, height);
    for (name, focus_idx, overlay) in &scenarios {
        for _ in 0..frames {
            render_focus(&mut buffer, width, height, name, *focus_idx, *overlay);
        }
        let r = &regions[*focus_idx];
        let ring = if *overlay {
            format!("overlay@10,3 saved_focus={focus_idx}")
        } else {
            format!(
                "{}@{},{} {}x{}",
                regions[*focus_idx].label, r.x, r.y, r.w, r.h
            )
        };
        focus_states.push(format!(
            "{name}: focus_idx={focus_idx} overlay={overlay} ring={ring}"
        ));
    }

    // Final buffer holds the restored-to-main scene for cell metrics.
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[0, 2, 9.min(height.saturating_sub(1))]);

    let metrics = FocusMetrics {
        focus_states,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"focus_states\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.focus_states),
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

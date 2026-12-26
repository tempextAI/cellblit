//! Demo 48: Split Mode - promoted `SplitPane`
//!
//! Demonstrates the promoted [`opentui::SplitPane`] driving a 3-pane layout
//! with minimum pane constraints and resizable divider handles. Interactive mode
//! lets the user select a divider with Tab and move it with left/right arrows.
//! Headless mode emits deterministic JSON snapshot metrics.
//!
//! Run with: cargo run --example `48_split_mode`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::terminal_size;
use opentui::{
    OptimizedBuffer, Rect, Renderer, Rgba, SplitDirection, SplitLayout, SplitPane, Style,
};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "48_split_mode - resizable split-pane demo

USAGE:
    48_split_mode [OPTIONS]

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
struct SplitMetrics {
    pane_layouts: Vec<String>,
    divider_layouts: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

fn split_for_size(width: u32, height: u32) -> SplitPane {
    SplitPane::new(
        Rect::new(0, 1, width, height.saturating_sub(2)),
        SplitDirection::Horizontal,
        [1, 2, 1],
    )
    .with_min_size(8)
    .with_handle_size(1)
}

fn render_split_mode(
    target: &mut OptimizedBuffer,
    split: &SplitPane,
    width: u32,
    height: u32,
    active_divider: usize,
) {
    let bg = Rgba::from_rgb_hex(0x0D1117);
    let text = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let muted = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let title = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let divider = Style::fg(Rgba::from_rgb_hex(0x484F58));
    let active = Style::fg(Rgba::from_rgb_hex(0x58A6FF)).with_bold();

    target.clear(bg);
    if height == 0 {
        return;
    }

    target.draw_text(0, 0, "SplitPane: Tab selects divider, arrows resize", title);

    let layout = split.layout();
    let pane_titles = ["Navigator", "Editor", "Inspector"];
    let pane_lines = [
        ["src/", "examples/", "tests/", "docs/"],
        [
            "fn render(&mut buffer)",
            "SplitPane::layout()",
            "resize_adjacent()",
            "",
        ],
        ["active divider", "min size: 8", "handle: 1", ""],
    ];

    for (idx, pane) in layout.panes().iter().copied().enumerate() {
        let label = pane_titles.get(idx).copied().unwrap_or("Pane");
        let lines = pane_lines.get(idx).copied().unwrap_or(["", "", "", ""]);
        draw_pane(target, pane, label, &lines, text, muted);
    }

    for (idx, div) in layout.dividers().iter().copied().enumerate() {
        let style = if idx == active_divider {
            active
        } else {
            divider
        };
        draw_vertical_divider(target, div, style);
    }

    let footer_y = height.saturating_sub(1);
    target.draw_text(
        0,
        footer_y,
        "q quit | Tab divider | left/right resize",
        muted,
    );

    // Ensure tiny widths still show the active divider index somewhere visible.
    if width > 18 && footer_y < height {
        target.draw_text(
            width.saturating_sub(18),
            footer_y,
            &format!("divider={active_divider}"),
            muted,
        );
    }
}

fn draw_pane(
    target: &mut OptimizedBuffer,
    rect: Rect,
    title: &str,
    lines: &[&str; 4],
    text: Style,
    muted: Style,
) {
    if rect.is_empty() {
        return;
    }

    let border = Style::fg(Rgba::from_rgb_hex(0x30363D));
    let max_x = rect.x.saturating_add(rect.width);
    let max_y = rect.y.saturating_add(rect.height);

    if rect.height > 1 {
        for x in rect.x..max_x {
            target.draw_text(x, rect.y, "-", border);
            target.draw_text(x, max_y - 1, "-", border);
        }
    }
    if rect.width > 1 {
        for y in rect.y..max_y {
            target.draw_text(rect.x, y, "|", border);
            target.draw_text(max_x - 1, y, "|", border);
        }
    }

    let text_x = rect.x.saturating_add(2);
    if text_x < max_x && rect.y + 1 < max_y {
        target.draw_text(text_x, rect.y + 1, title, text.with_bold());
    }
    for (idx, line) in lines.iter().enumerate() {
        let y = rect.y + 3 + u32::try_from(idx).unwrap_or(0);
        if text_x < max_x && y < max_y.saturating_sub(1) {
            target.draw_text(text_x, y, line, muted);
        }
    }
}

fn draw_vertical_divider(target: &mut OptimizedBuffer, rect: Rect, style: Style) {
    if rect.is_empty() {
        return;
    }
    for y in rect.y..rect.y.saturating_add(rect.height) {
        for x in rect.x..rect.x.saturating_add(rect.width) {
            target.draw_text(x, y, "#", style);
        }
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
    // The renderer owns raw mode, so the suspend, terminate and panic restore
    // paths are armed.
    renderer.enter_raw_mode()?;
    let (width, height) = renderer.size();
    let mut split = split_for_size(width, height);
    let mut active_divider = 0usize;
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        {
            let b = renderer.buffer();
            render_split_mode(b, &split, width, height, active_divider);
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
                    KeyCode::Tab => active_divider = (active_divider + 1) % 2,
                    KeyCode::Left => {
                        split.resize_adjacent(active_divider, -2);
                    }
                    KeyCode::Right => {
                        split.resize_adjacent(active_divider, 2);
                    }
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
    let mut buffer = OptimizedBuffer::new(width, height);

    let mut split = split_for_size(width, height);
    let mut pane_layouts = vec![layout_summary("default", &split.layout())];
    split.resize_adjacent(0, 8);
    pane_layouts.push(layout_summary("grow-left", &split.layout()));
    split.resize_adjacent(1, -10);
    pane_layouts.push(layout_summary("grow-right", &split.layout()));
    let divider_layouts = split
        .layout()
        .dividers()
        .iter()
        .enumerate()
        .map(|(idx, rect)| format!("{idx}:{}", rect_summary(*rect)))
        .collect::<Vec<_>>();

    for _ in 0..frames {
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));
        render_split_mode(&mut buffer, &split, width, height, 1);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[0, 1, height / 2, height.saturating_sub(1)]);

    let metrics = SplitMetrics {
        pane_layouts,
        divider_layouts,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"pane_layouts\": {},\n  \"divider_layouts\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.pane_layouts),
            json_string_array(&metrics.divider_layouts),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
}

fn layout_summary(label: &str, layout: &SplitLayout) -> String {
    let panes = layout
        .panes()
        .iter()
        .enumerate()
        .map(|(idx, rect)| format!("{idx}:{}", rect_summary(*rect)))
        .collect::<Vec<_>>()
        .join(";");
    format!("{label} panes={panes}")
}

fn rect_summary(rect: Rect) -> String {
    format!("{}x{}+{},{}", rect.width, rect.height, rect.x, rect.y)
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

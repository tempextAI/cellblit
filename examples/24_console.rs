//! Demo 24: Console Demo — Streaming Text Output
//!
//! Drives the [`LogConsole`] primitive: a bounded ring buffer of log lines with
//! per-level styling, a follow-latest pin, and a scrollback the reader controls.
//! The demo exists to show the three rules the primitive owns:
//!
//! - **follow pin** — while pinned, every appended line pulls the viewport along
//! - **scrollback** — once the reader scrolls back, new lines must not yank the
//!   viewport away from what they are reading
//! - **hidden console** — a hidden console draws nothing and stops auto-scrolling,
//!   so it does not come back at a position nobody chose
//!
//! Run with: cargo run --example `24_console`

// All `as` casts safe: terminal indices fit in u32.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::console::{LevelStyles, LogConsole};
use opentui::input::{Event, InputParser, KeyCode, MouseEventKind};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{LogLevel, OptimizedBuffer, Rect, Renderer, RendererOptions, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "24_console - streaming console output demo

USAGE:
    24_console [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Scrollback the interactive demo keeps, in entries.
const SCROLLBACK: usize = 500;

/// Background of the console pane.
const BACKGROUND: &str = "#0D1117";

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
struct ConsoleRenderMetrics {
    behaviours: Vec<String>,
    level_colors: Vec<String>,
    scroll_offset: u32,
    max_offset: u32,
    rendered_lines: usize,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

/// A single simulated log line: level and message.
type LogLine = (LogLevel, &'static str);

fn log_lines() -> Vec<LogLine> {
    vec![
        (LogLevel::Info, "Genesis renderer core initialized"),
        (
            LogLevel::Info,
            "Terminal capabilities detected: truecolor, mouse, hyperlinks",
        ),
        (
            LogLevel::Warn,
            "No configuration file found, using defaults",
        ),
        (LogLevel::Info, "Loading syntax highlighting definitions..."),
        (
            LogLevel::Info,
            "Syntax definitions loaded: Rust, Python, JS, JSON, TOML, MD",
        ),
        (
            LogLevel::Debug,
            "GraphemePool: 1,247 entries, 98.3% hit rate",
        ),
        (
            LogLevel::Info,
            "Markdown renderer initialized with default theme",
        ),
        (
            LogLevel::Warn,
            "Frame time exceeded 16ms threshold (18.2ms)",
        ),
        (
            LogLevel::Error,
            "Failed to parse escape sequence: incomplete CSI at byte 47",
        ),
        (
            LogLevel::Info,
            "Input parser recovered, dropped malformed sequence",
        ),
    ]
}

/// The console draws entry text and nothing else, so the level tag belongs in
/// the text. Tags are padded to a fixed width to keep messages aligned.
fn entry_text(level: LogLevel, message: &str) -> String {
    let tag = match level {
        LogLevel::Debug => "[DEBUG]",
        LogLevel::Info => "[INFO]",
        LogLevel::Warn => "[WARN]",
        LogLevel::Error => "[ERROR]",
    };
    format!("{tag:<7} {message}")
}

/// The console pane: below the title row, above the footer row.
fn console_viewport(width: u32, height: u32) -> Rect {
    let top = 2u32;
    let pane_height = height.saturating_sub(top + 2).max(1);
    Rect::new(1, top, width.saturating_sub(2).max(1), pane_height)
}

/// Row the button bar occupies: under the title, above the console pane.
const BUTTON_ROW: u32 = 1;

/// What a button does when clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonAction {
    Follow,
    Top,
    Clear,
    Hide,
}

/// A clickable button: a label plus the cell range it answers to.
#[derive(Clone, Copy, Debug)]
struct Button {
    label: &'static str,
    action: ButtonAction,
    x: u32,
    width: u32,
}

/// Lay the button bar out from the left edge. Layout is a pure function of the
/// labels, so the click target and the drawn box can never drift apart.
fn buttons() -> Vec<Button> {
    let mut out = Vec::new();
    let mut x = 1u32;
    for (label, action) in [
        ("Follow", ButtonAction::Follow),
        ("Top", ButtonAction::Top),
        ("Clear", ButtonAction::Clear),
        ("Hide", ButtonAction::Hide),
    ] {
        // `[ label ]`: two brackets plus a space on each side.
        let width = u32::try_from(label.chars().count()).unwrap_or(0) + 4;
        out.push(Button {
            label,
            action,
            x,
            width,
        });
        x += width + 1;
    }
    out
}

/// The button under `(x, y)`, or `None` when the click missed the bar.
fn hit_test(buttons: &[Button], x: u32, y: u32) -> Option<ButtonAction> {
    if y != BUTTON_ROW {
        return None;
    }
    buttons
        .iter()
        .find(|button| x >= button.x && x < button.x + button.width)
        .map(|button| button.action)
}

/// Run a button's action against the console and name what it did.
fn press(console: &mut LogConsole, action: ButtonAction) -> &'static str {
    match action {
        ButtonAction::Follow => {
            console.scroll_to_bottom();
            "follow"
        }
        ButtonAction::Top => {
            console.scroll_to_top();
            "top"
        }
        ButtonAction::Clear => {
            console.clear();
            "clear"
        }
        ButtonAction::Hide => {
            console.set_visible(!console.is_visible());
            "hide"
        }
    }
}

/// Draw the button bar, marking the button that was clicked last.
fn draw_buttons(
    buffer: &mut OptimizedBuffer,
    buttons: &[Button],
    width: u32,
    active: Option<ButtonAction>,
) {
    let idle = Style::fg(Rgba::from_rgb_hex(0xC9D1D9)).with_bg(Rgba::from_rgb_hex(0x21262D));
    let hot = Style::fg(Rgba::from_rgb_hex(0x0D1117)).with_bg(Rgba::from_rgb_hex(0x4ECDC4));
    for button in buttons {
        if button.x + button.width > width {
            break;
        }
        let style = if active == Some(button.action) {
            hot
        } else {
            idle
        };
        buffer.draw_text(
            button.x,
            BUTTON_ROW,
            &format!("[ {} ]", button.label),
            style,
        );
    }
}

/// One recorded console state, so a behaviour regression flips the JSON.
fn state_line(name: &str, console: &LogConsole) -> String {
    format!(
        "{name}: entries={} offset={}/{} follow={} visible={} rows={}",
        console.len(),
        console.scroll_offset(),
        console.max_offset(),
        console.is_following(),
        console.is_visible(),
        console.visible_entries().count(),
    )
}

/// The text of the topmost visible row, or `<none>` while nothing is drawn.
fn top_row(console: &LogConsole) -> String {
    console.visible_entries().next().map_or_else(
        || "<none>".to_string(),
        |(_, entry)| entry.raw().to_string(),
    )
}

fn draw_frame(
    buffer: &mut OptimizedBuffer,
    console: &LogConsole,
    styles: &LevelStyles,
    height: u32,
    footer: &str,
    active: Option<ButtonAction>,
) {
    let width = buffer.width();
    buffer.clear(Rgba::from_hex(BACKGROUND).unwrap());
    buffer.draw_text(
        1,
        0,
        "Console — streaming log output",
        Style::fg(Rgba::from_rgb_hex(0x4ECDC4)).with_bold(),
    );
    draw_buttons(buffer, &buttons(), width, active);
    console.render(buffer, styles);
    let footer_y = height.saturating_sub(1);
    buffer.draw_text(1, footer_y, footer, Style::fg(Rgba::from_rgb_hex(0x8B949E)));
}

fn footer_text(console: &LogConsole) -> String {
    format!(
        "↑/↓ scroll · f follow · h hide · q quit  |  {} entries · row {}/{} · follow {} · {}",
        console.len(),
        console.scroll_offset(),
        console.max_offset(),
        if console.is_following() { "on" } else { "OFF" },
        if console.is_visible() {
            "shown"
        } else {
            "HIDDEN"
        },
    )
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
    let options = RendererOptions {
        enable_mouse: true,
        ..RendererOptions::default()
    };
    let mut renderer = Renderer::new_with_options(u32::from(term_w), u32::from(term_h), options)?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let styles = LevelStyles::default();
    let lines = log_lines();
    let mut console = LogConsole::new(console_viewport(width, height), SCROLLBACK);
    let bar = buttons();
    let mut active: Option<ButtonAction> = None;

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut produced = 0usize;
    let mut ticks = 0u64;

    loop {
        // A steady producer, so scrolling back while lines keep arriving is
        // something the reader can actually try.
        if ticks.is_multiple_of(2) {
            let (level, message) = lines[produced % lines.len()];
            console.push(level, entry_text(level, &format!("{message} #{produced}")));
            produced += 1;
        }
        ticks += 1;

        {
            let footer = footer_text(&console);
            draw_frame(
                renderer.buffer(),
                &console,
                &styles,
                height,
                &footer,
                active,
            );
        }
        renderer.present()?;

        // Raw mode uses VMIN=0/VTIME=1, so this read returns within ~100ms and
        // the log keeps streaming between keypresses.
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

        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            if let Event::Mouse(mouse) = event {
                // A press on the bar runs that button; a press anywhere else
                // clears the highlight, so the bar never claims a stale click.
                if mouse.kind == MouseEventKind::Press {
                    active = hit_test(&bar, mouse.x, mouse.y);
                    if let Some(action) = active {
                        press(&mut console, action);
                    }
                }
                continue;
            }
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => console.scroll_by(-1),
                    KeyCode::Down | KeyCode::Char('j') => console.scroll_by(1),
                    KeyCode::Home => console.scroll_to_top(),
                    // Re-pin: scrolling to the newest entry restores the follow.
                    KeyCode::End | KeyCode::Char('f') => console.scroll_to_bottom(),
                    // Hiding stops both the drawing and the auto-scroll.
                    KeyCode::Char('h') => console.set_visible(!console.is_visible()),
                    KeyCode::Char('c') => console.clear(),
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

    let styles = LevelStyles::default();
    let lines = log_lines();
    let viewport = console_viewport(width, height);
    let mut console = LogConsole::new(viewport, SCROLLBACK);
    let mut behaviours = Vec::new();

    // 1. Pinned: every appended line pulls the viewport to the newest entry.
    //    Three passes, so the log is longer than the pane and there is somewhere
    //    to scroll back to.
    for _ in 0..3 {
        for (level, message) in &lines {
            console.push(*level, entry_text(*level, message));
        }
    }
    behaviours.push(state_line("follow", &console));

    // 2. Scrolled back: the reader's position must survive later appends. The
    //    top row is recorded before and after so a yank shows up as a diff.
    console.scroll_by(-4);
    let held_offset = console.scroll_offset();
    let held_top = top_row(&console);
    for (level, message) in &lines {
        console.push(*level, entry_text(*level, message));
    }
    behaviours.push(format!(
        "scrollback: held={} after_append={} follow={} top_unchanged={}",
        held_offset,
        console.scroll_offset(),
        console.is_following(),
        held_top == top_row(&console),
    ));

    // 3. Re-pinning jumps to the newest entry and resumes following.
    console.scroll_to_bottom();
    behaviours.push(state_line("repin", &console));

    // 4. Hidden: appends still land in the ring buffer, but nothing is drawn and
    //    the viewport does not move. Showing it again re-syncs once.
    console.set_visible(false);
    let hidden_offset = console.scroll_offset();
    for (level, message) in &lines {
        console.push(*level, entry_text(*level, message));
    }
    let mut hidden_probe = OptimizedBuffer::new(width, height);
    hidden_probe.clear(Rgba::from_hex(BACKGROUND).unwrap());
    console.render(&mut hidden_probe, &styles);
    behaviours.push(format!(
        "hidden: offset_frozen={} rows_drawn={} cells_drawn={}",
        console.scroll_offset() == hidden_offset,
        console.visible_entries().count(),
        drawn_cells(&hidden_probe),
    ));
    console.set_visible(true);
    behaviours.push(state_line("reshown", &console));

    // 5. A bounded scrollback evicts oldest-first, so a long stream cannot grow
    //    without limit.
    let mut bounded = LogConsole::new(viewport, 4);
    for (level, message) in &lines {
        bounded.push(*level, entry_text(*level, message));
    }
    behaviours.push(format!(
        "eviction: max_entries={} entries={} oldest={}",
        bounded.max_entries(),
        bounded.len(),
        bounded.get(0).map_or("<none>", |entry| entry.raw()),
    ));

    // Level styling, proven from the drawn cells rather than the style table.
    let levels = [
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warn,
        LogLevel::Error,
    ];
    let probe_height = levels.len() as u32;
    let mut probe_console = LogConsole::new(Rect::new(0, 0, width, probe_height), levels.len());
    for level in levels {
        probe_console.push(level, entry_text(level, "level style probe"));
    }
    let mut probe = OptimizedBuffer::new(width, probe_height);
    probe.clear(Rgba::from_hex(BACKGROUND).unwrap());
    probe_console.render(&mut probe, &styles);
    let level_colors = levels
        .iter()
        .enumerate()
        .map(|(row, level)| {
            let color = probe
                .get(0, row as u32)
                .map_or_else(|| "n/a".to_string(), |cell| format!("{}", cell.fg));
            format!("{level:?}: {color}")
        })
        .collect::<Vec<_>>();

    // Scripted clicks: the centre of each button, then a miss below the bar.
    // The same hit test the interactive path uses decides every one of them.
    let bar = buttons();
    let mut click_console = LogConsole::new(console_viewport(width, height), SCROLLBACK);
    let lines = log_lines();
    // More entries than the pane holds, so "Follow" and "Top" move the offset
    // instead of both landing on zero.
    for i in 0..lines.len() * 4 {
        let (level, message) = lines[i % lines.len()];
        click_console.push(level, entry_text(level, &format!("{message} #{i}")));
    }
    let mut click_samples = Vec::new();
    let mut last_action = None;
    for (x, y) in bar
        .iter()
        .map(|button| (button.x + button.width / 2, BUTTON_ROW))
        .chain([(bar[0].x, BUTTON_ROW + 3)])
    {
        match hit_test(&bar, x, y) {
            Some(action) => {
                let name = press(&mut click_console, action);
                last_action = Some(action);
                click_samples.push(format!(
                    "click({x},{y}) -> {name}: {}",
                    state_line("console", &click_console)
                ));
            }
            None => click_samples.push(format!("click({x},{y}) -> (no button)")),
        }
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        let footer = footer_text(&console);
        draw_frame(&mut buffer, &console, &styles, height, &footer, None);
    }

    // The bar as drawn, with the last clicked button highlighted.
    let mut bar_buffer = OptimizedBuffer::new(width, height);
    draw_frame(
        &mut bar_buffer,
        &click_console,
        &styles,
        height,
        "",
        last_action,
    );
    click_samples.push(sample_rows(&bar_buffer, &[BUTTON_ROW]).join(""));

    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            (height / 2).min(height.saturating_sub(1)),
            height.saturating_sub(1),
        ],
    );

    let metrics = ConsoleRenderMetrics {
        behaviours,
        level_colors,
        scroll_offset: console.scroll_offset(),
        max_offset: console.max_offset(),
        rendered_lines: console.visible_entries().count(),
        sample_rows,
        non_space_cells: drawn_cells(&buffer),
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"scroll_offset\": {},\n  \"max_offset\": {},\n  \"rendered_lines\": {},\n  \"behaviours\": {},\n  \"click_samples\": {},\n  \"level_colors\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            metrics.scroll_offset,
            metrics.max_offset,
            metrics.rendered_lines,
            json_string_array(&metrics.behaviours),
            json_string_array(&click_samples),
            json_string_array(&metrics.level_colors),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
}

fn drawn_cells(buffer: &OptimizedBuffer) -> usize {
    buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count()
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

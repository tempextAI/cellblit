//! Demo 30: Select Demo — Dropdown Select with Navigation
//!
//! Demonstrates a dropdown select widget with keyboard navigation.
//! Renders both closed and open states with highlighted selection.
//! Shows multiple selects in a form-like layout.
//!
//! The whole scene is driven by one [`SelectState`], so the option flow is real
//! rather than mocked: TAB and Shift+TAB move focus between selects, ENTER
//! opens the focused select and, on an open list, commits the highlighted
//! option and closes it, ESC closes the list without committing, and UP/DOWN
//! (or k/j) move the highlight while the list is open. Shift+UP/DOWN move it
//! five options at once. Movement stops at the first and last option instead
//! of wrapping, and the closed field always shows the committed option.
//!
//! These follow the upstream `select-demo.ts` defaults: `wrapSelection: false`,
//! `fastScrollStep: 5`, UP/DOWN and k/j to navigate, and ENTER to select the
//! highlighted item. The upstream demo is one twenty-option list; this one is a
//! three-field dropdown form, so it has no description, scroll-indicator, wrap
//! or blur toggles.
//!
//! Interactive (default): paints the scene through the real `Renderer`
//! (alternate screen + raw mode) and drives the option flow from real keys
//! until `q`, Ctrl+C, or ESC on a closed select.
//! Headless (`--headless`): renders into an `OptimizedBuffer` and
//! emits a deterministic snapshot, including a transcript of a fixed key
//! sequence run through the same state machine.
//!
//! Run with: cargo run --example `30_select`

// All `as` casts safe: terminal dimensions fit in u32.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "30_select - dropdown select widget demo

USAGE:
    30_select [OPTIONS]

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

/// The three selects in the form, in focus order. Every option list is a
/// non-empty constant, so the last index `len - 1` always exists.
const FIELDS: [(&str, &[&str]); 3] = [
    ("Theme:", &["Dark", "Light", "System", "Custom"]),
    ("Font:", &["Monospace", "Serif", "Sans-serif", "Fira Code"]),
    ("Size:", &["Small", "Medium", "Large", "Extra Large"]),
];

/// Options skipped by Shift+UP/DOWN; the upstream `fastScrollStep` default.
const FAST_STEP: usize = 5;

/// One step a key can take in the option flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    FocusNext,
    FocusPrev,
    /// Move the highlight toward the first option by this many rows.
    MoveUp(usize),
    /// Move the highlight toward the last option by this many rows.
    MoveDown(usize),
    /// Open the focused select, or commit the highlighted option and close it.
    Toggle,
    /// Close the focused select without committing.
    Close,
}

/// Everything the scene draws from: the committed option of each select, the
/// highlighted option in the open list, which select has focus, and whether
/// that one is expanded.
#[derive(Clone, Debug)]
struct SelectState {
    /// The option each select holds; its closed field shows this one.
    committed: [usize; FIELDS.len()],
    /// The option under the cursor in the focused select's open list.
    highlighted: usize,
    focus: usize,
    open: bool,
}

impl Default for SelectState {
    fn default() -> Self {
        let committed = [2, 2, 1];
        Self {
            committed,
            highlighted: committed[0],
            focus: 0,
            open: true,
        }
    }
}

impl SelectState {
    /// Apply one action and name what it did, so a transcript can show the flow.
    ///
    /// Only the focused select changes. Moving focus or closing drops the
    /// highlight without committing it; only ENTER on an open list commits.
    fn apply(&mut self, action: Action) -> String {
        match action {
            Action::FocusNext => {
                self.open = false;
                self.focus = (self.focus + 1) % FIELDS.len();
                self.highlighted = self.committed[self.focus];
            }
            Action::FocusPrev => {
                self.open = false;
                self.focus = (self.focus + FIELDS.len() - 1) % FIELDS.len();
                self.highlighted = self.committed[self.focus];
            }
            Action::MoveUp(steps) => {
                if self.open {
                    self.highlighted = self.highlighted.saturating_sub(steps);
                }
            }
            Action::MoveDown(steps) => {
                if self.open {
                    let last = FIELDS[self.focus].1.len().saturating_sub(1);
                    self.highlighted = self.highlighted.saturating_add(steps).min(last);
                }
            }
            Action::Toggle => {
                if self.open {
                    self.committed[self.focus] = self.highlighted;
                    self.open = false;
                } else {
                    self.highlighted = self.committed[self.focus];
                    self.open = true;
                }
            }
            Action::Close => {
                self.open = false;
                self.highlighted = self.committed[self.focus];
            }
        }
        self.summary()
    }

    /// `open   Theme: highlighted=Custom committed=System` — the focused
    /// select's whole visible state on one line.
    fn summary(&self) -> String {
        let (label, options) = FIELDS[self.focus];
        let name = label.trim_end_matches(':');
        let committed = options[self.committed[self.focus]];
        if self.open {
            format!(
                "open   {name}: highlighted={} committed={committed}",
                options[self.highlighted]
            )
        } else {
            format!("closed {name}: committed={committed}")
        }
    }

    /// `Theme=Custom Font=Serif Size=Medium` — every committed option, so a
    /// transcript shows that the unfocused selects did not change.
    fn committed_values(&self) -> String {
        FIELDS
            .iter()
            .zip(self.committed)
            .map(|((label, options), index)| {
                format!("{}={}", label.trim_end_matches(':'), options[index])
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn draw_select(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    label: &str,
    options: &[&str],
    committed_idx: usize,
    highlighted: Option<usize>,
) {
    // `Some` means the list is open with that option under the cursor; the
    // field itself always names the committed option.
    let is_open = highlighted.is_some();
    let label_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let field_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let border_style = Style::fg(Rgba::from_rgb_hex(0x484F58));
    let arrow_style = Style::fg(Rgba::from_rgb_hex(0x6C6C8A));

    // Label
    buffer.draw_text(x, y, label, label_style);

    // Select field (closed state)
    let field_x = x + label.len() as u32 + 1;
    let field_width = 18u32;
    let selected_text = options[committed_idx];

    // Draw field background
    for i in 0..field_width + 2 {
        buffer.draw_text(field_x + i, y, " ", Style::fg(Rgba::from_rgb_hex(0x161B22)));
    }

    // Draw border
    let (top_left, h_line, top_right) = if is_open {
        ("┌", "─", "┐")
    } else {
        ("╭", "─", "╮")
    };
    buffer.draw_text(field_x, y, top_left, border_style);
    for i in 1..=field_width {
        buffer.draw_text(field_x + i, y, h_line, border_style);
    }
    buffer.draw_text(field_x + field_width + 1, y, top_right, border_style);

    // Draw selected text
    buffer.draw_text(field_x + 1, y, selected_text, field_style);

    // Dropdown arrow
    let arrow = if is_open { "▲" } else { "▼" };
    buffer.draw_text(field_x + field_width - 1, y, arrow, arrow_style);

    // Dropdown options (open state)
    if let Some(highlighted_idx) = highlighted {
        draw_select_options(buffer, field_x, y, field_width, options, highlighted_idx);
    }
}

fn draw_select_options(
    buffer: &mut OptimizedBuffer,
    field_x: u32,
    y: u32,
    field_width: u32,
    options: &[&str],
    highlighted_idx: usize,
) {
    let border_style = Style::fg(Rgba::from_rgb_hex(0x484F58));
    // The highlighted row needs a real background: dark text over the
    // scene's dark clear color would be invisible.
    let highlight_bg = Rgba::from_rgb_hex(0x4ECDC4);
    let highlight_style = Style::fg(Rgba::from_rgb_hex(0x0D1117)).with_bg(highlight_bg);
    let list_bg = Rgba::from_rgb_hex(0x161B22);
    let option_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9)).with_bg(list_bg);

    for (i, opt) in options.iter().enumerate() {
        let opt_y = y + 1 + i as u32;
        let is_selected = i == highlighted_idx;

        // Option background
        for col in 0..field_width + 2 {
            buffer.draw_text(
                field_x + col,
                opt_y,
                " ",
                Style::bg(if is_selected { highlight_bg } else { list_bg }),
            );
        }

        // Draw text
        buffer.draw_text(
            field_x + 1,
            opt_y,
            opt,
            if is_selected {
                highlight_style
            } else {
                option_style
            },
        );

        // Side borders
        buffer.draw_text(field_x, opt_y, "│", border_style);
        buffer.draw_text(field_x + field_width + 1, opt_y, "│", border_style);
    }

    // Bottom border
    let bottom_y = y + 1 + options.len() as u32;
    buffer.draw_text(field_x, bottom_y, "└", border_style);
    for i in 1..=field_width {
        buffer.draw_text(field_x + i, bottom_y, "─", border_style);
    }
    buffer.draw_text(field_x + field_width + 1, bottom_y, "┘", border_style);
}

/// Render the full select-demo scene into `buffer` from `state`.
///
/// Shared by the interactive and headless paths so both display the exact
/// same composition: the closed-state form on top, then the focused select
/// drawn expanded when the state says it is open.
fn render_select_demo(buffer: &mut OptimizedBuffer, state: &SelectState) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    let title_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let hint_style = Style::fg(Rgba::from_rgb_hex(0x6C6C8A));
    let focus_style = Style::fg(Rgba::from_rgb_hex(0x4ECDC4));

    buffer.draw_text(2, 0, "Select Widgets", title_style);

    // Closed-state form: every select shows its committed option.
    buffer.draw_text(2, 2, "Closed:", hint_style);
    for (i, (label, options)) in FIELDS.iter().enumerate() {
        let y = 3 + (i as u32) * 2;
        draw_select(buffer, 2, y, label, options, state.committed[i], None);
        if i == state.focus {
            buffer.draw_text(0, y, "▶", focus_style);
        }
    }

    // The focused select, expanded when open. Its field keeps the committed
    // option while the list shows the highlight.
    let (label, options) = FIELDS[state.focus];
    let heading = if state.open {
        format!("Open ({} expanded):", label.trim_end_matches(':'))
    } else {
        format!("Closed ({} focused):", label.trim_end_matches(':'))
    };
    buffer.draw_text(2, 10, &heading, hint_style);
    draw_select(
        buffer,
        2,
        11,
        label,
        options,
        state.committed[state.focus],
        state.open.then_some(state.highlighted),
    );

    buffer.draw_text(2, 18, &state.summary(), hint_style);
    buffer.draw_text(
        2,
        19,
        "TAB/Shift+TAB focus · UP/DOWN or k/j highlight · Shift+UP/DOWN jump 5",
        hint_style,
    );
    buffer.draw_text(
        2,
        20,
        "ENTER/SPACE open or commit · ESC close · q quits",
        hint_style,
    );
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

    let mut state = SelectState::default();
    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut buf = [0u8; 64];
    loop {
        render_select_demo(renderer.buffer(), &state);
        renderer.present()?;

        // VMIN=0/VTIME=1 makes read() non-blocking (see terminal::raw); loop
        // until a real keypress arrives so the demo stays up instead of
        // flashing and exiting.
        // Take terminal probe replies out of the wait: unfiltered, a reply ends
        // it before any key is pressed and its trailing bytes are typed into the
        // shell after teardown (upstream anomalyco/opentui #1034).
        let n = io::stdin().read(&mut buf)?;
        // A zero-length read is the raw-mode timeout. `ingest` then releases
        // the bytes the filter is holding mid-sequence, and `InputBuffer` keeps
        // a partial sequence across reads and turns a lone ESC into the Escape
        // key on that timeout. Parsing the released bytes directly would drop
        // a lone ESC, so ESC would never close the list.
        let input = renderer.ingest(&buf[..n]);
        for event in input_buffer.feed(&input, &mut parser) {
            if let Event::Key(key) = event {
                // Letter keys act only without Ctrl or Alt, so a chord such as
                // Ctrl+K never moves the highlight.
                let plain = !key.ctrl() && !key.alt();
                let action = match key.code {
                    _ if key.is_ctrl_c() => return Ok(()),
                    KeyCode::BackTab => Some(Action::FocusPrev),
                    KeyCode::Tab if key.shift() => Some(Action::FocusPrev),
                    KeyCode::Tab => Some(Action::FocusNext),
                    KeyCode::Up if key.shift() => Some(Action::MoveUp(FAST_STEP)),
                    KeyCode::Down if key.shift() => Some(Action::MoveDown(FAST_STEP)),
                    KeyCode::Up => Some(Action::MoveUp(1)),
                    KeyCode::Down => Some(Action::MoveDown(1)),
                    KeyCode::Char('k') if plain => Some(Action::MoveUp(1)),
                    KeyCode::Char('j') if plain => Some(Action::MoveDown(1)),
                    KeyCode::Enter => Some(Action::Toggle),
                    KeyCode::Char(' ') if plain => Some(Action::Toggle),
                    KeyCode::Esc if state.open => Some(Action::Close),
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    _ => None,
                };
                if let Some(action) = action {
                    state.apply(action);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let state = SelectState::default();
    for _ in 0..frames {
        render_select_demo(&mut buffer, &state);
    }

    // Scripted option flow: the same state machine the interactive path drives,
    // fed a fixed key sequence so the flow is reproducible. It walks into both
    // ends of a list, presses DOWN on a closed select, cancels with ESC, and
    // closes a select twice, while Size is never focused.
    let script = [
        ("DOWN", Action::MoveDown(1)),
        ("DOWN", Action::MoveDown(1)),
        ("ENTER", Action::Toggle),
        ("DOWN", Action::MoveDown(1)),
        ("TAB", Action::FocusNext),
        ("ENTER", Action::Toggle),
        ("SHIFT+UP", Action::MoveUp(FAST_STEP)),
        ("UP", Action::MoveUp(1)),
        ("ESC", Action::Close),
        ("ENTER", Action::Toggle),
        ("j", Action::MoveDown(1)),
        ("ENTER", Action::Toggle),
        ("ENTER", Action::Toggle),
        ("ESC", Action::Close),
        ("SHIFT+TAB", Action::FocusPrev),
    ];
    let mut flow_state = SelectState::default();
    let mut flow_samples = vec![format!(
        "start {} | {}",
        flow_state.summary(),
        flow_state.committed_values()
    )];
    for (name, action) in script {
        let summary = flow_state.apply(action);
        flow_samples.push(format!(
            "{name} {summary} | {}",
            flow_state.committed_values()
        ));
    }
    // The committed options after the flow, read back off a rendered frame.
    let mut flow_buffer = OptimizedBuffer::new(width, height);
    render_select_demo(&mut flow_buffer, &flow_state);
    flow_samples.extend(sample_rows(&flow_buffer, &[3, 5, 7, 10]));

    let sample_rows = sample_rows(&buffer, &[0, 3, 5, 7, 11, 12, 13, 14, 15]);
    let non_space_cells = count_non_space(&buffer, width, height);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"non_space_cells\": {},\n  \"flow_samples\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            non_space_cells,
            json_string_array(&flow_samples),
            json_string_array(&sample_rows),
        );
    }

    Ok(())
}

fn parse_args(args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();

    let mut args = args;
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

fn count_non_space(buffer: &OptimizedBuffer, width: u32, height: u32) -> usize {
    let mut count = 0usize;
    for y in 0..height {
        for x in 0..width {
            if let Some(ch) = buffer.get(x, y).and_then(|cell| cell.content.as_char())
                && ch != ' '
            {
                count += 1;
            }
        }
    }
    count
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

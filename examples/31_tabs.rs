//! Demo 31: Tab Select, a port of the upstream tab-select demo
//!
//! Twelve fixed-width tabs sit in a 70-column selector that scrolls to keep
//! the highlighted tab near its middle. Under the tab row are an underline
//! below the highlighted tab and that tab's description; a key legend and a
//! status block follow. Layout, colors, keys and state rules come from the
//! pinned upstream source (`anomalyco/opentui` `da5507e1`,
//! `packages/examples/src/tab-select-demo.ts` and
//! `packages/core/src/renderables/TabSelect.ts`). This example draws the
//! selector with buffer primitives. It predates the retained
//! `TabSelectRenderable` (`src/retained/tab_select.rs`), which a program can
//! use instead.
//!
//! Keys: Left/Right or `[`/`]` move the highlight and Enter selects it, both
//! only while the selector is focused. F toggles focus; U, P, S and W toggle
//! the underline, the description, the scroll arrows and wrap selection.
//! Ctrl+C quits, as upstream; `q` and Esc also quit (local addition). A
//! terminal resize redraws at the new size and leaves the selection alone.
//!
//! Run with: cargo run --example `31_tabs`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "31_tabs - tab select demo (port of upstream tab-select-demo.ts)

USAGE:
    31_tabs [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS:
    Left/Right or [/]       Move the highlighted tab (selector focused)
    Enter                   Select the highlighted tab (selector focused)
    F                       Toggle selector focus
    U / P / S / W           Toggle underline / description / scroll arrows / wrap
    Ctrl+C, q, Esc          Quit
";

// Colors from tab-select-demo.ts: the renderer background, the selector's
// construction options, the scroll-arrow color in TabSelect.ts, and the
// legend and status text colors.
const BACKGROUND: Rgba = Rgba::from_rgb_hex(0x001122);
const TAB_BG: Rgba = Rgba::from_rgb_hex(0x1E293B);
const TAB_FOCUSED_BG: Rgba = Rgba::from_rgb_hex(0x2D3748);
const TAB_TEXT: Rgba = Rgba::from_rgb_hex(0xE2E8F0);
const TAB_FOCUSED_TEXT: Rgba = Rgba::from_rgb_hex(0xF7FAFC);
const SELECTED_BG: Rgba = Rgba::from_rgb_hex(0x3B82F6);
const SELECTED_TEXT: Rgba = Rgba::from_rgb_hex(0xFFFFFF);
const SELECTED_DESCRIPTION: Rgba = Rgba::from_rgb_hex(0xCBD5E1);
const ARROW: Rgba = Rgba::from_rgb_hex(0xAAAAAA);
const LEGEND_TITLE: Rgba = Rgba::from_rgb_hex(0xFFFFFF);
const LEGEND_TEXT: Rgba = Rgba::from_rgb_hex(0xAAAAAA);
const STATUS_HIGHLIGHTED: Rgba = Rgba::from_rgb_hex(0x00FF00);
const STATUS_SELECTED: Rgba = Rgba::from_rgb_hex(0xFFFF00);
const STATUS_FOCUSED: Rgba = Rgba::from_rgb_hex(0x00FF00);
const STATUS_BLURRED: Rgba = Rgba::from_rgb_hex(0xFF0000);
const STATUS_FLAGS: Rgba = Rgba::from_rgb_hex(0xCCCCCC);

// Absolute positions and sizes from tab-select-demo.ts. Upstream keeps them
// fixed at every terminal size, so a small terminal clips the screen.
const SELECTOR_X: u32 = 5;
const SELECTOR_Y: u32 = 2;
const SELECTOR_WIDTH: u32 = 70;
const TAB_WIDTH: u32 = 12;
const LEGEND_X: u32 = 5;
const LEGEND_Y: u32 = 8;
const STATUS_X: u32 = 5;
const STATUS_Y: u32 = 19;
const STATUS_WIDTH: u32 = 80;
const STATUS_HEIGHT: u32 = 6;

/// `maxVisibleTabs`: whole tabs that fit in the selector, at least one.
const MAX_VISIBLE_TABS: usize = {
    let count = (SELECTOR_WIDTH / TAB_WIDTH) as usize;
    if count == 0 { 1 } else { count }
};

/// Column, relative to the selector, past the last tab slot and before the
/// right scroll arrow, where the headless report reads the selector fill.
const SELECTOR_FILL_PROBE: u32 = SELECTOR_WIDTH - 4;

const LEGEND_LINES: [&str; 7] = [
    "←/→ or [/]: Navigate tabs",
    "Enter: Select tab",
    "F: Toggle focus",
    "U: Toggle underline",
    "P: Toggle description",
    "S: Toggle scroll arrows",
    "W: Toggle wrap selection",
];

#[derive(Clone, Copy, Debug)]
struct TabOption {
    name: &'static str,
    description: &'static str,
    value: &'static str,
}

const fn tab(name: &'static str, description: &'static str, value: &'static str) -> TabOption {
    TabOption {
        name,
        description,
        value,
    }
}

/// `tabOptions` from `tab-select-demo.ts`, in order.
const TAB_OPTIONS: [TabOption; 12] = [
    tab("Home", "Welcome to the home page", "home"),
    tab("Profile", "Manage your user profile", "profile"),
    tab("Settings", "Configure application settings", "settings"),
    tab("About", "Learn more about this application", "about"),
    tab("Help", "Get help and support", "help"),
    tab("Projects", "View and manage your projects", "projects"),
    tab("Dashboard", "View analytics and statistics", "dashboard"),
    tab("Reports", "Generate and view reports", "reports"),
    tab("Users", "Manage user accounts", "users"),
    tab("Admin", "Administrative functions", "admin"),
    tab("Tools", "Various utility tools", "tools"),
    tab("API", "API documentation and testing", "api"),
];

/// Selector state: the fields of upstream `TabSelectRenderable` that the demo
/// reads or changes, plus the demo's `lastSelectedItem`.
#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the upstream renderable's focus state and its four display flags"
)]
struct TabSelect {
    selected: usize,
    scroll_offset: usize,
    focused: bool,
    show_underline: bool,
    show_description: bool,
    show_scroll_arrows: bool,
    wrap_selection: bool,
    last_selected: Option<usize>,
}

impl TabSelect {
    /// The demo's construction options; its `run` ends with `tabSelect.focus()`.
    const fn new() -> Self {
        Self {
            selected: 0,
            scroll_offset: 0,
            focused: true,
            show_underline: true,
            show_description: true,
            show_scroll_arrows: true,
            wrap_selection: false,
            last_selected: None,
        }
    }

    /// `calculateDynamicHeight`: the tab row, plus the underline and the
    /// description rows when they are shown.
    const fn height(&self) -> u32 {
        let mut height = 1;
        if self.show_underline {
            height += 1;
        }
        if self.show_description {
            height += 1;
        }
        height
    }

    /// `moveLeft`: step left; at the first tab, wrap only with wrap selection on.
    const fn move_left(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        } else if self.wrap_selection {
            self.selected = TAB_OPTIONS.len() - 1;
        } else {
            return;
        }
        self.update_scroll_offset();
    }

    /// `moveRight`: step right; at the last tab, wrap only with wrap selection on.
    const fn move_right(&mut self) {
        if self.selected + 1 < TAB_OPTIONS.len() {
            self.selected += 1;
        } else if self.wrap_selection {
            self.selected = 0;
        } else {
            return;
        }
        self.update_scroll_offset();
    }

    /// `selectCurrent` and the demo's `ITEM_SELECTED` handler.
    const fn select_current(&mut self) {
        self.last_selected = Some(self.selected);
    }

    /// `updateScrollOffset`: keep the highlighted tab near the middle of the
    /// visible tabs without scrolling past either end.
    const fn update_scroll_offset(&mut self) {
        let last_offset = TAB_OPTIONS.len().saturating_sub(MAX_VISIBLE_TABS);
        let offset = self.selected.saturating_sub(MAX_VISIBLE_TABS / 2);
        self.scroll_offset = if offset < last_offset {
            offset
        } else {
            last_offset
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

/// Apply one key. The selector's bindings (`defaultTabSelectKeybindings` in
/// `TabSelect.ts`) need focus and no modifiers, because upstream routes keys to
/// a renderable only while it is focused. The demo's toggles compare the key
/// name only, so they ignore case and modifiers as upstream does.
fn handle_key(state: &mut TabSelect, key: KeyEvent) -> Flow {
    if key.event_type == KeyEventType::Release {
        return Flow::Continue;
    }
    if key.is_ctrl_c() || matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
        return Flow::Quit;
    }
    if state.focused && key.modifiers.is_empty() {
        match key.code {
            KeyCode::Left | KeyCode::Char('[') => state.move_left(),
            KeyCode::Right | KeyCode::Char(']') => state.move_right(),
            KeyCode::Enter => state.select_current(),
            _ => {}
        }
    }
    if let KeyCode::Char(ch) = key.code {
        match ch.to_ascii_lowercase() {
            'f' => state.focused = !state.focused,
            'u' => state.show_underline = !state.show_underline,
            'p' => state.show_description = !state.show_description,
            's' => state.show_scroll_arrows = !state.show_scroll_arrows,
            'w' => state.wrap_selection = !state.wrap_selection,
            _ => {}
        }
    }
    Flow::Continue
}

/// `truncateText`: keep `max_width` characters, ending in an ellipsis when cut.
fn truncate(text: &str, max_width: usize) -> String {
    if text.chars().count() <= max_width {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_width.saturating_sub(1)).collect();
    out.push('…');
    out
}

const fn on_off(flag: bool) -> &'static str {
    if flag { "on" } else { "off" }
}

/// Draw one whole frame.
fn render(buffer: &mut OptimizedBuffer, state: &TabSelect) {
    buffer.clear(BACKGROUND);
    draw_selector(buffer, state);
    draw_legend(buffer);
    draw_status(buffer, state);
}

/// `refreshFrameBuffer` in `TabSelect.ts`.
fn draw_selector(buffer: &mut OptimizedBuffer, state: &TabSelect) {
    let (fill, text) = if state.focused {
        (TAB_FOCUSED_BG, TAB_FOCUSED_TEXT)
    } else {
        (TAB_BG, TAB_TEXT)
    };
    buffer.fill_rect(SELECTOR_X, SELECTOR_Y, SELECTOR_WIDTH, state.height(), fill);

    let visible = TAB_OPTIONS
        .iter()
        .enumerate()
        .skip(state.scroll_offset)
        .take(MAX_VISIBLE_TABS);
    for (slot, (index, option)) in visible.enumerate() {
        let tab_x = slot as u32 * TAB_WIDTH;
        if tab_x >= SELECTOR_WIDTH {
            break;
        }
        let tab_width = TAB_WIDTH.min(SELECTOR_WIDTH - tab_x);
        let x = SELECTOR_X + tab_x;
        let is_selected = index == state.selected;
        if is_selected {
            buffer.fill_rect(x, SELECTOR_Y, tab_width, 1, SELECTED_BG);
        }
        let name_color = if is_selected { SELECTED_TEXT } else { text };
        let name = truncate(option.name, tab_width.saturating_sub(2) as usize);
        buffer.draw_text(x + 1, SELECTOR_Y, &name, Style::fg(name_color));
        if is_selected && state.show_underline {
            let underline = "▬".repeat(tab_width as usize);
            let style = Style::fg(name_color).with_bg(SELECTED_BG);
            buffer.draw_text(x, SELECTOR_Y + 1, &underline, style);
        }
    }

    if state.show_description {
        let row = SELECTOR_Y + if state.show_underline { 2 } else { 1 };
        let description = truncate(
            TAB_OPTIONS[state.selected].description,
            (SELECTOR_WIDTH - 2) as usize,
        );
        let style = Style::fg(SELECTED_DESCRIPTION);
        buffer.draw_text(SELECTOR_X + 1, row, &description, style);
    }

    // `renderScrollArrowsToFrameBuffer`: an arrow marks each side that has
    // tabs outside the visible window.
    if state.show_scroll_arrows && TAB_OPTIONS.len() > MAX_VISIBLE_TABS {
        if state.scroll_offset > 0 {
            buffer.draw_text(SELECTOR_X, SELECTOR_Y, "‹", Style::fg(ARROW));
        }
        if state.scroll_offset + MAX_VISIBLE_TABS < TAB_OPTIONS.len() {
            let x = SELECTOR_X + SELECTOR_WIDTH - 1;
            buffer.draw_text(x, SELECTOR_Y, "›", Style::fg(ARROW));
        }
    }
}

/// The demo's key legend text.
fn draw_legend(buffer: &mut OptimizedBuffer) {
    let title = Style::fg(LEGEND_TITLE).with_bold();
    buffer.draw_text(LEGEND_X, LEGEND_Y, "Key Controls:", title);
    for (row, line) in (LEGEND_Y + 1..).zip(LEGEND_LINES) {
        buffer.draw_text(LEGEND_X, row, line, Style::fg(LEGEND_TEXT));
    }
}

/// The demo's status text, one entry per row; empty rows stay blank.
fn status_lines(state: &TabSelect) -> [(String, Rgba); 6] {
    let highlighted = TAB_OPTIONS[state.selected];
    let last = state.last_selected.map_or_else(
        || "No item selected yet (press Enter to select)".to_string(),
        |index| {
            let option = TAB_OPTIONS[index];
            format!("Last Selected: {} ({})", option.name, option.value)
        },
    );
    let (focus, focus_color) = if state.focused {
        ("Tab selector is FOCUSED", STATUS_FOCUSED)
    } else {
        ("Tab selector is BLURRED", STATUS_BLURRED)
    };
    let flags = format!(
        "Underline: {} | Description: {} | Scroll arrows: {} | Wrap: {}",
        on_off(state.show_underline),
        on_off(state.show_description),
        on_off(state.show_scroll_arrows),
        on_off(state.wrap_selection),
    );
    [
        (
            format!(
                "Highlighted: {} ({}) - Index: {}",
                highlighted.name, highlighted.value, state.selected
            ),
            STATUS_HIGHLIGHTED,
        ),
        (last, STATUS_SELECTED),
        (String::new(), STATUS_FLAGS),
        (focus.to_string(), focus_color),
        (String::new(), STATUS_FLAGS),
        (flags, STATUS_FLAGS),
    ]
}

fn draw_status(buffer: &mut OptimizedBuffer, state: &TabSelect) {
    for (row, (line, color)) in (STATUS_Y..).zip(status_lines(state)) {
        if !line.is_empty() {
            buffer.draw_text(STATUS_X, row, &line, Style::fg(color));
        }
    }
}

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

    let mut state = TabSelect::new();
    let mut applied_size = (term_w, term_h);
    let mut parser = InputParser::new();
    let mut pending = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        render(renderer.buffer(), &state);
        renderer.present()?;

        // A zero-length read is the raw-mode timeout (100 ms), which is also
        // the tick that notices a terminal resize: the crate does not turn on
        // in-band resize reports, so the size is polled. A resize only
        // reallocates the screen; the tab state is left as it was.
        let n = stdin.read(&mut buf)?;
        if let Ok(size) = terminal_size()
            && size != applied_size
        {
            applied_size = size;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
        }

        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). On the raw-mode timeout the empty
        // feed releases a held lone ESC as the Escape key.
        let input = renderer.ingest(&buf[..n]);
        for event in pending.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    if handle_key(&mut state, key) == Flow::Quit {
                        return Ok(());
                    }
                }
                Event::Resize(resize) => {
                    applied_size = (resize.width, resize.height);
                    renderer.resize(u32::from(resize.width), u32::from(resize.height))?;
                }
                _ => {}
            }
        }
    }
}

/// One step of the headless script.
#[derive(Clone, Copy, Debug)]
enum ScriptAction {
    Start,
    Key(KeyEvent, usize),
    Resize(u32, u32),
}

/// The headless script: every declared control, both ends with and without
/// wrap selection, keys sent while blurred, a return to an earlier tab, and
/// two resizes with a tab other than the first one selected.
fn script() -> Vec<(&'static str, ScriptAction)> {
    let key = KeyEvent::key;
    let left = key(KeyCode::Left);
    let right = key(KeyCode::Right);
    let enter = key(KeyCode::Enter);
    vec![
        ("start", ScriptAction::Start),
        ("Left at the first tab", ScriptAction::Key(left, 1)),
        ("Right", ScriptAction::Key(right, 1)),
        ("]", ScriptAction::Key(key(KeyCode::Char(']')), 1)),
        ("Right x2", ScriptAction::Key(right, 2)),
        ("Enter", ScriptAction::Key(enter, 1)),
        ("Right x7", ScriptAction::Key(right, 7)),
        ("Right at the last tab", ScriptAction::Key(right, 1)),
        ("[", ScriptAction::Key(key(KeyCode::Char('[')), 1)),
        ("Left x8, back to Settings", ScriptAction::Key(left, 8)),
        ("f", ScriptAction::Key(key(KeyCode::Char('f')), 1)),
        ("Right while blurred", ScriptAction::Key(right, 1)),
        ("Enter while blurred", ScriptAction::Key(enter, 1)),
        ("f", ScriptAction::Key(key(KeyCode::Char('f')), 1)),
        ("w", ScriptAction::Key(key(KeyCode::Char('w')), 1)),
        ("Left x2", ScriptAction::Key(left, 2)),
        ("Left at the first tab, wrap on", ScriptAction::Key(left, 1)),
        (
            "Right at the last tab, wrap on",
            ScriptAction::Key(right, 1),
        ),
        ("u", ScriptAction::Key(key(KeyCode::Char('u')), 1)),
        ("p", ScriptAction::Key(key(KeyCode::Char('p')), 1)),
        ("s", ScriptAction::Key(key(KeyCode::Char('s')), 1)),
        ("Right, wrap on", ScriptAction::Key(right, 1)),
        ("resize to 60x16", ScriptAction::Resize(60, 16)),
        ("resize to 120x40", ScriptAction::Resize(120, 40)),
    ]
}

/// What one script step left in the state and on the screen. Every field
/// except `state` is read back from the rendered cells.
struct StepRecord {
    label: &'static str,
    state: String,
    selector_rows: Vec<String>,
    highlight: String,
    selector_fill: String,
    status_rows: Vec<String>,
}

fn run_headless(config: &Config) -> io::Result<()> {
    let width = u32::from(config.headless_size.0);
    let height = u32::from(config.headless_size.1);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut state = TabSelect::new();
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render(&mut buffer, &state);
    }
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let initial_frame: Vec<String> = (0..height)
        .map(|row| row_text(&buffer, 0, row, width))
        .collect();

    let mut steps = Vec::new();
    for (label, action) in script() {
        match action {
            ScriptAction::Start => {}
            ScriptAction::Key(key, repeat) => {
                for _ in 0..repeat {
                    handle_key(&mut state, key);
                }
            }
            ScriptAction::Resize(new_width, new_height) => buffer.resize(new_width, new_height),
        }
        render(&mut buffer, &state);
        steps.push(record_step(label, &state, &buffer));
    }

    let tab_names: Vec<String> = TAB_OPTIONS
        .iter()
        .map(|option| option.name.to_string())
        .collect();

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"tab_names\": {},\n  \"non_space_cells\": {},\n  \"initial_frame\": {},\n  \"steps\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&tab_names),
            non_space_cells,
            json_string_array(&initial_frame),
            steps_json(&steps),
        );
    }

    Ok(())
}

fn record_step(label: &'static str, state: &TabSelect, buffer: &OptimizedBuffer) -> StepRecord {
    let last = state
        .last_selected
        .map_or("-", |index| TAB_OPTIONS[index].name);
    let state_text = format!(
        "selected={} {} offset={} focused={} last={} underline={} description={} arrows={} wrap={} size={}x{}",
        state.selected,
        TAB_OPTIONS[state.selected].name,
        state.scroll_offset,
        on_off(state.focused),
        last,
        on_off(state.show_underline),
        on_off(state.show_description),
        on_off(state.show_scroll_arrows),
        on_off(state.wrap_selection),
        buffer.width(),
        buffer.height(),
    );
    let selector_rows = (SELECTOR_Y..SELECTOR_Y + 3)
        .map(|row| row_text(buffer, SELECTOR_X, row, SELECTOR_WIDTH))
        .collect();
    let status_rows = (STATUS_Y..STATUS_Y + STATUS_HEIGHT)
        .filter(|row| *row < buffer.height())
        .map(|row| row_text(buffer, STATUS_X, row, STATUS_WIDTH))
        .filter(|text| !text.is_empty())
        .collect();
    StepRecord {
        label,
        state: state_text,
        selector_rows,
        highlight: highlight_span(buffer),
        selector_fill: selector_fill(buffer),
        status_rows,
    }
}

/// Text of `width` cells of `row` starting at column `x`, clipped to the
/// buffer, with trailing blanks removed.
fn row_text(buffer: &OptimizedBuffer, x: u32, row: u32, width: u32) -> String {
    let end = x.saturating_add(width).min(buffer.width());
    let mut out = String::new();
    for col in x..end {
        let ch = buffer
            .get(col, row)
            .and_then(|cell| cell.content.as_char())
            .unwrap_or(' ');
        out.push(ch);
    }
    out.trim_end().to_string()
}

/// Columns of the tab row filled with the selected-tab color, and the name
/// drawn on them.
fn highlight_span(buffer: &OptimizedBuffer) -> String {
    let target = SELECTED_BG.to_rgb_u8();
    let columns: Vec<u32> = (0..buffer.width())
        .filter(|&x| {
            buffer
                .get(x, SELECTOR_Y)
                .is_some_and(|cell| cell.bg.to_rgb_u8() == target)
        })
        .collect();
    match (columns.first(), columns.last()) {
        (Some(&first), Some(&last)) => {
            let name = row_text(buffer, first, SELECTOR_Y, last - first + 1);
            format!("x={first}-{last} name={}", name.trim())
        }
        _ => "none".to_string(),
    }
}

/// Background of the selector's tab row past the last tab slot: the focused
/// or the blurred fill, or `clipped` when the screen is too narrow.
fn selector_fill(buffer: &OptimizedBuffer) -> String {
    buffer
        .get(SELECTOR_X + SELECTOR_FILL_PROBE, SELECTOR_Y)
        .map_or_else(
            || "clipped".to_string(),
            |cell| {
                let (r, g, b) = cell.bg.to_rgb_u8();
                format!("#{r:02x}{g:02x}{b:02x}")
            },
        )
}

fn steps_json(steps: &[StepRecord]) -> String {
    let items: Vec<String> = steps
        .iter()
        .map(|step| {
            format!(
                "{{\"step\": \"{}\", \"state\": \"{}\", \"selector_rows\": {}, \"highlight\": \"{}\", \"selector_fill\": \"{}\", \"status_rows\": {}}}",
                escape_json(step.label),
                escape_json(&step.state),
                json_string_array(&step.selector_rows),
                escape_json(&step.highlight),
                escape_json(&step.selector_fill),
                json_string_array(&step.status_rows),
            )
        })
        .collect();
    format!("[{}]", items.join(", "))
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

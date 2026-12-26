//! Demo 25: Keymap Demo — Key Binding Registry
//!
//! Demonstrates a key binding registry pattern for mapping terminal
//! key events to application actions. Shows multi-key sequences,
//! modifier combinations, and conflict resolution.
//!
//! Two further layers sit on the flat registry:
//!
//! - **leader commands** — SPACE opens a sequence that later keys extend until
//!   it either resolves to an action or is rejected as unbound
//! - **command prompt** — `:` opens a centred one-line prompt whose text is
//!   edited in place and submitted with ENTER
//!
//! Interactive: SPACE starts a leader sequence, `:` opens the prompt, ESC
//! cancels either, `q` exits.
//!
//! Run with: cargo run --example `25_keymap`

// All `as` casts safe: table indices fit in u32.
#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{
    BindingConfig, BindingLookup, BindingValue, CommandDefaults, KeyCode, KeyEvent, KeyModifiers,
};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "25_keymap - key binding registry demo

USAGE:
    25_keymap [OPTIONS]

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

/// The demo binds the crate's own key events and scopes no renderable target.
type DemoConfig = BindingConfig<(), KeyEvent>;
type DemoLookup = BindingLookup<(), KeyEvent>;

/// Command descriptions, the way an application fills descriptions for
/// commands whose bindings do not declare one.
fn command_defaults() -> CommandDefaults {
    let mut defaults = CommandDefaults::new();

    // Navigation
    defaults.set("cursor_up", "Move cursor up one line");
    defaults.set("cursor_down", "Move cursor down one line");
    defaults.set("cursor_left", "Move cursor left one char");
    defaults.set("cursor_right", "Move cursor right one char");

    // Editing
    defaults.set("quit", "Exit the application");
    defaults.set("save", "Save current file");
    defaults.set("undo", "Undo last edit");
    defaults.set("redo", "Redo last undone edit");

    // Search
    defaults.set("find", "Open find dialog");
    defaults.set("find_next", "Find next occurrence");
    defaults.set("palette", "Open command palette");

    defaults
}

/// Build the canonical keymap used by the demo: one entry per command, in the
/// order the table is drawn.
fn build_keymap() -> DemoLookup {
    let mut config = DemoConfig::new();

    // Navigation
    config.set("cursor_up", BindingValue::key(KeyEvent::key(KeyCode::Up)));
    config.set(
        "cursor_down",
        BindingValue::key(KeyEvent::key(KeyCode::Down)),
    );
    config.set(
        "cursor_left",
        BindingValue::key(KeyEvent::key(KeyCode::Left)),
    );
    config.set(
        "cursor_right",
        BindingValue::key(KeyEvent::key(KeyCode::Right)),
    );

    // Editing
    config.set(
        "quit",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('c'))),
    );
    config.set(
        "save",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('s'))),
    );
    config.set(
        "undo",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('z'))),
    );
    config.set(
        "redo",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('y'))),
    );

    // Search
    config.set(
        "find",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('f'))),
    );
    config.set(
        "find_next",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('g'))),
    );
    config.set(
        "palette",
        BindingValue::key(KeyEvent::with_ctrl(KeyCode::Char('p'))),
    );

    BindingLookup::with_defaults(config, &command_defaults())
}

/// The command and description a key event resolves to, if it is bound.
fn resolve(lookup: &DemoLookup, code: KeyCode, modifiers: KeyModifiers) -> Option<(&str, &str)> {
    lookup
        .bindings()
        .iter()
        .find(|binding| *binding.key() == KeyEvent::new(code, modifiers))
        .map(|binding| (binding.command(), binding.description().unwrap_or("")))
}

/// Leader sequences: the keys typed after SPACE, the action they run, and what
/// it does. A prefix of a longer sequence is deliberately kept unbound so the
/// "still pending" state is reachable.
const LEADER_BINDINGS: [(&str, &str, &str); 5] = [
    ("ff", "find_file", "Find file by name"),
    ("fg", "find_grep", "Search file contents"),
    ("ws", "window_split", "Split the window"),
    ("wq", "window_close", "Close the window"),
    ("qq", "quit", "Exit the application"),
];

/// What feeding one key to the leader machine produced.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LeaderOutcome {
    /// The sequence so far is a prefix of at least one binding.
    Pending,
    /// The sequence matched a binding; the action is its name.
    Resolved(&'static str),
    /// No binding starts with the sequence, so it was rejected and cleared.
    Unbound,
}

/// The keys typed since the leader was pressed.
#[derive(Clone, Debug, Default)]
struct LeaderState {
    /// `None` while the leader has not been pressed.
    pending: Option<String>,
}

impl LeaderState {
    /// Press the leader key, discarding any half-typed sequence.
    fn start(&mut self) {
        self.pending = Some(String::new());
    }

    fn cancel(&mut self) {
        self.pending = None;
    }

    const fn is_active(&self) -> bool {
        self.pending.is_some()
    }

    /// Text for the status line: `SPC f` while typing, empty when inactive.
    fn display(&self) -> String {
        self.pending.as_ref().map_or_else(String::new, |keys| {
            let mut out = String::from("SPC");
            for ch in keys.chars() {
                out.push(' ');
                out.push(ch);
            }
            out
        })
    }

    /// Extend the sequence with `ch`. Returns `None` when the leader is not
    /// active, so callers can fall through to the flat registry.
    fn feed(&mut self, ch: char) -> Option<LeaderOutcome> {
        let keys = self.pending.as_mut()?;
        keys.push(ch);
        let typed = keys.clone();
        if let Some((_, action, _)) = LEADER_BINDINGS.iter().find(|(seq, _, _)| *seq == typed) {
            self.pending = None;
            return Some(LeaderOutcome::Resolved(action));
        }
        if LEADER_BINDINGS
            .iter()
            .any(|(seq, _, _)| seq.starts_with(&typed))
        {
            return Some(LeaderOutcome::Pending);
        }
        self.pending = None;
        Some(LeaderOutcome::Unbound)
    }
}

/// The centred command prompt.
#[derive(Clone, Debug, Default)]
struct Prompt {
    open: bool,
    text: String,
}

/// Feed one leader key sequence, character by character, and describe every
/// step. Shared by the headless transcript so the demo proves the intermediate
/// pending states, not only the final action.
fn leader_transcript(sequence: &str) -> Vec<String> {
    let mut state = LeaderState::default();
    state.start();
    let mut steps = vec![format!("{} -> pending", state.display())];
    for ch in sequence.chars() {
        let display_before = if state.is_active() {
            format!("{} {ch}", state.display())
        } else {
            format!("(no leader) {ch}")
        };
        let outcome = state.feed(ch);
        let text = match outcome {
            Some(LeaderOutcome::Pending) => String::from("pending"),
            Some(LeaderOutcome::Resolved(action)) => format!("-> {action}"),
            Some(LeaderOutcome::Unbound) => String::from("-> (unbound)"),
            None => String::from("(leader inactive)"),
        };
        steps.push(format!("{display_before} {text}"));
    }
    steps
}

/// Draw the leader-command table in the right-hand column.
///
/// The flat registry's descriptions reach column 59, so the panel is only drawn
/// when the terminal is wide enough to hold it without overlapping them.
fn draw_leader_panel(buffer: &mut OptimizedBuffer, width: u32, height: u32) {
    const PANEL_X: u32 = 61;
    if width < PANEL_X + 18 || height < 4 {
        return;
    }
    let header_style = Style::fg(Rgba::from_rgb_hex(0x8B949E)).with_bold();
    let key_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D));
    let text_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));

    buffer.draw_text(PANEL_X, 2, "LEADER (SPC)", header_style);
    for (i, (seq, action, _)) in LEADER_BINDINGS.iter().enumerate() {
        let y = 3 + i as u32;
        if y >= height {
            break;
        }
        let keys: String = seq
            .chars()
            .map(|ch| format!(" {ch}"))
            .collect::<Vec<_>>()
            .concat();
        buffer.draw_text(PANEL_X, y, &format!("SPC{keys:<6}"), key_style);
        buffer.draw_text(PANEL_X + 9, y, action, text_style);
    }
}

/// Draw the command prompt centred over whatever is already on the buffer.
///
/// The prompt is an overlay, not a row in the layout: it is drawn last and
/// centred on both axes so it reads the same at any terminal size.
fn draw_prompt(buffer: &mut OptimizedBuffer, width: u32, height: u32, text: &str) {
    let border_style = Style::fg(Rgba::from_rgb_hex(0x4ECDC4));
    let text_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let box_width = width.clamp(4, 40);
    let inner = box_width.saturating_sub(2);
    let x = (width.saturating_sub(box_width)) / 2;
    let y = height / 2;
    if y == 0 || y + 1 >= height {
        return;
    }

    let horizontal: String = "─".repeat(inner as usize);
    buffer.draw_text(x, y - 1, &format!("╭{horizontal}╮"), border_style);
    buffer.draw_text(
        x,
        y,
        &format!("│{}│", " ".repeat(inner as usize)),
        border_style,
    );
    buffer.draw_text(x, y + 1, &format!("╰{horizontal}╯"), border_style);

    // Show the tail of a long command, so the caret stays visible.
    let mut line = format!(":{text}");
    let max = inner.saturating_sub(1) as usize;
    if line.chars().count() > max {
        line = line.chars().skip(line.chars().count() - max).collect();
    }
    buffer.draw_text(x + 1, y, &line, text_style);
    let caret_x = x + 1 + u32::try_from(line.chars().count()).unwrap_or(0);
    if caret_x < x + box_width - 1 {
        buffer.draw_text(caret_x, y, "▏", border_style);
    }
}

/// The keys the demo probes for resolution (last one is intentionally unbound).
fn test_keys() -> [(KeyCode, KeyModifiers); 5] {
    [
        (KeyCode::Char('c'), KeyModifiers::CTRL),
        (KeyCode::Char('s'), KeyModifiers::CTRL),
        (KeyCode::Up, KeyModifiers::empty()),
        (KeyCode::Char('x'), KeyModifiers::CTRL), // unbound
        (KeyCode::Char('a'), KeyModifiers::CTRL | KeyModifiers::SHIFT), // unbound combo
    ]
}

/// Render the binding table and resolution results into `buffer`.
fn render_keymap(buffer: &mut OptimizedBuffer, width: u32, height: u32, keymap: &DemoLookup) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    let title_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let header_style = Style::fg(Rgba::from_rgb_hex(0x8B949E)).with_bold();
    let key_style = Style::fg(Rgba::from_rgb_hex(0x4ECDC4));
    let text_style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let unbound_style = Style::fg(Rgba::from_rgb_hex(0x6C6C8A));

    if height > 0 {
        buffer.draw_text(1, 0, "Keymap — Key Binding Registry", title_style);
    }

    if 2 < height {
        buffer.draw_text(
            1,
            2,
            &format!("{:<18}{:<14}{}", "KEY", "ACTION", "DESCRIPTION"),
            header_style,
        );
    }

    for (i, binding) in keymap.bindings().iter().enumerate() {
        let y = 3 + i as u32;
        if y >= height {
            break;
        }
        let key_str = format_key(binding.key().code, binding.key().modifiers);
        buffer.draw_text(1, y, &format!("{key_str:<18}"), key_style);
        if 19 < width {
            buffer.draw_text(
                19,
                y,
                &format!(
                    "{:<14}{}",
                    binding.command(),
                    binding.description().unwrap_or("")
                ),
                text_style,
            );
        }
    }

    // Resolution examples below the table.
    let res_top = 3 + keymap.bindings().len() as u32 + 2;
    if res_top < height {
        buffer.draw_text(1, res_top, "Resolution:", header_style);
    }
    for (i, (code, mods)) in test_keys().iter().enumerate() {
        let y = res_top + 1 + i as u32;
        if y >= height {
            break;
        }
        let key_str = format_key(*code, *mods);
        match resolve(keymap, *code, *mods) {
            Some((action, desc)) => {
                buffer.draw_text(
                    1,
                    y,
                    &format!("{key_str:<18}-> {action} ({desc})"),
                    text_style,
                );
            }
            None => {
                buffer.draw_text(1, y, &format!("{key_str:<18}-> (unbound)"), unbound_style);
            }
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

    let (width, height) = renderer.size();
    let keymap = build_keymap();
    let mut leader = LeaderState::default();
    let mut prompt = Prompt::default();
    let mut status =
        String::from("SPACE starts a leader sequence, ':' opens the prompt, 'q' exits");

    let mut buf = [0u8; 32];
    loop {
        {
            let b = renderer.buffer();
            render_keymap(b, width, height, &keymap);
            draw_leader_panel(b, width, height);
            let footer_y = height.saturating_sub(1);
            if footer_y < height {
                let line = if leader.is_active() {
                    format!("{} …", leader.display())
                } else {
                    status.clone()
                };
                b.draw_text(1, footer_y, &line, Style::fg(Rgba::from_rgb_hex(0x8B949E)));
            }
            if prompt.open {
                draw_prompt(b, width, height, &prompt.text);
            }
        }
        renderer.present()?;

        // Take terminal probe replies out of the wait: unfiltered, a reply ends
        // it before any key is pressed and its trailing bytes are typed into the
        // shell after teardown (upstream anomalyco/opentui #1034).
        let n = io::stdin().read(&mut buf)?;
        // A zero-length read is the raw-mode timeout, so release the bytes the
        // filter is holding mid-sequence, or a lone ESC never reaches the demo.
        let pressed = if n > 0 {
            renderer.filter_input(&buf[..n])
        } else {
            renderer.take_pending_input()
        };

        for byte in &pressed {
            let ch = char::from(*byte);
            if prompt.open {
                match byte {
                    0x1B => {
                        prompt.open = false;
                        prompt.text.clear();
                        status = String::from("prompt cancelled");
                    }
                    b'\r' | b'\n' => {
                        status = format!("run: {}", prompt.text);
                        prompt.open = false;
                        prompt.text.clear();
                    }
                    0x7F | 0x08 => {
                        prompt.text.pop();
                    }
                    _ if !byte.is_ascii_control() => prompt.text.push(ch),
                    _ => {}
                }
                continue;
            }
            if leader.is_active() {
                match byte {
                    0x1B => {
                        leader.cancel();
                        status = String::from("leader cancelled");
                    }
                    _ if !byte.is_ascii_control() => match leader.feed(ch) {
                        Some(LeaderOutcome::Resolved(action)) => {
                            status = format!("leader action: {action}");
                            if action == "quit" {
                                return Ok(());
                            }
                        }
                        Some(LeaderOutcome::Unbound) => {
                            status = String::from("leader sequence unbound");
                        }
                        _ => {}
                    },
                    _ => {}
                }
                continue;
            }
            match byte {
                b' ' => leader.start(),
                b':' => {
                    prompt.open = true;
                    prompt.text.clear();
                }
                b'q' | 0x03 => return Ok(()),
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let keymap = build_keymap();

    // Binding table samples: "key | action | description" per registered bind.
    let binding_samples: Vec<String> = keymap
        .bindings()
        .iter()
        .map(|b| {
            format!(
                "{} | {} | {}",
                format_key(b.key().code, b.key().modifiers),
                b.command(),
                b.description().unwrap_or("")
            )
        })
        .collect();

    // Resolution results, including the unbound key and unbound modifier combo.
    let resolution_samples: Vec<String> = test_keys()
        .iter()
        .map(|(code, mods)| {
            let key_str = format_key(*code, *mods);
            match resolve(&keymap, *code, *mods) {
                Some((action, _)) => format!("{key_str} -> {action}"),
                None => format!("{key_str} -> (unbound)"),
            }
        })
        .collect();

    // Leader transcripts: one resolving sequence, one that stays pending, and
    // one rejected as unbound.
    let mut leader_samples = Vec::new();
    for sequence in ["ff", "w", "zz"] {
        leader_samples.extend(leader_transcript(sequence));
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_keymap(&mut buffer, width, height, &keymap);
        draw_leader_panel(&mut buffer, width, height);
    }

    // Prompt scenario: the same scene with the centred prompt on top.
    let mut prompt_buffer = OptimizedBuffer::new(width, height);
    render_keymap(&mut prompt_buffer, width, height, &keymap);
    draw_leader_panel(&mut prompt_buffer, width, height);
    draw_prompt(&mut prompt_buffer, width, height, "write buffer");
    let prompt_rows = sample_rows(
        &prompt_buffer,
        &[
            (height / 2).saturating_sub(1),
            height / 2,
            (height / 2 + 1).min(height.saturating_sub(1)),
        ],
    );

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            2.min(height.saturating_sub(1)),
            3.min(height.saturating_sub(1)),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"binding_count\": {},\n  \"binding_samples\": {},\n  \"resolution_samples\": {},\n  \"leader_samples\": {},\n  \"prompt_rows\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            keymap.bindings().len(),
            json_string_array(&binding_samples),
            json_string_array(&resolution_samples),
            json_string_array(&leader_samples),
            json_string_array(&prompt_rows),
            non_space_cells,
            json_string_array(&sample_rows),
        );
    }

    Ok(())
}

fn format_key(code: KeyCode, modifiers: KeyModifiers) -> String {
    let mut parts: Vec<String> = Vec::new();
    if modifiers.contains(KeyModifiers::CTRL) {
        parts.push("Ctrl".into());
    }
    if modifiers.contains(KeyModifiers::ALT) {
        parts.push("Alt".into());
    }
    if modifiers.contains(KeyModifiers::SHIFT) {
        parts.push("Shift".into());
    }
    let code_str = match code {
        KeyCode::Char(c) => c.to_uppercase().to_string(),
        KeyCode::Up => "↑".into(),
        KeyCode::Down => "↓".into(),
        KeyCode::Left => "←".into(),
        KeyCode::Right => "→".into(),
        KeyCode::Enter => "Enter".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::Esc => "Esc".into(),
        KeyCode::Backspace => "Backspace".into(),
        KeyCode::F(n) => format!("F{n}"),
        _ => format!("{code:?}"),
    };
    parts.push(code_str);
    parts.join("+")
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

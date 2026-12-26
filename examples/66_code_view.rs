//! Demo 66: Code viewer with gutter, diff marks, and diagnostics.
//!
//! Ports the upstream `code-demo.ts` scene onto the `CodeView` surface: a
//! Rust sample rendered with syntax highlighting, a line-number gutter,
//! diff marks (`+`/`-`/`~`), diagnostic underlines, and a panel listing the
//! diagnostic messages. Interactive mode scrolls with `j`/`k` or the arrow
//! keys and exits on `q`.
//!
//! Run with: cargo run --example `66_code_view`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::highlight::{Theme, TokenizerRegistry};
use opentui::input::{Event, InputBuffer, KeyCode, KeyModifiers};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::text::{CodeView, Diagnostic, DiffMark, Severity};
use opentui::{InputParser, OptimizedBuffer, Rect, Renderer, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "66_code_view - code viewer with gutter, diff marks, diagnostics

USAGE:
    66_code_view [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

CONTROLS (interactive):
    j / down arrow          Scroll down one line
    k / up arrow            Scroll up one line
    q, Ctrl+C               Quit
";

/// The viewed sample: a Rust port of the upstream demo's user-manager code.
const SAMPLE_CODE: &str = r#"/// A user record kept by the manager.
#[derive(Debug, Clone)]
pub struct User {
    name: String,
    age: u32,
    email: Option<String>,
}

/// Owns the user list and answers simple queries.
pub struct UserManager {
    users: Vec<User>,
}

impl UserManager {
    pub fn new() -> Self {
        Self { users: Vec::new() }
    }

    pub fn add_user(&mut self, user: User) -> Result<(), String> {
        if user.name.is_empty() {
            return Err("invalid user data".to_string());
        }
        self.users.push(user);
        Ok(())
    }

    pub fn find_user(&self, name: &str) -> Option<&User> {
        self.users.iter().find(|u| u.name == name)
    }

    pub fn user_count(&self) -> usize {
        self.users.len()
    }

    /// Users at or above `min_age`.
    pub fn adults(&self, min_age: u32) -> Vec<&User> {
        self.users.iter().filter(|u| u.age >= min_age).collect()
    }
}
"#;

/// Diff marks for the demo: the validation block reads as newly added, one
/// query line as modified, one as removed.
const DIFF_MARKS: &[(usize, DiffMark)] = &[
    (5, DiffMark::Added),
    (19, DiffMark::Added),
    (20, DiffMark::Added),
    (21, DiffMark::Added),
    (27, DiffMark::Modified),
    (31, DiffMark::Removed),
];

/// Rows reserved below the code view: panel header + one row per diagnostic.
const PANEL_ROWS: u32 = 4;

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

/// Demo diagnostics, mirroring the upstream error/warning/hint trio.
fn demo_diagnostics() -> Vec<Diagnostic> {
    vec![
        Diagnostic {
            line: 20,
            cols: 23..42,
            severity: Severity::Error,
            message: "error text should name the failing field".to_string(),
        },
        Diagnostic {
            line: 14,
            cols: 11..14,
            severity: Severity::Warning,
            message: "consider deriving Default instead of new()".to_string(),
        },
        Diagnostic {
            line: 36,
            cols: 26..32,
            severity: Severity::Hint,
            message: "collect once instead of rebuilding this list per call".to_string(),
        },
    ]
}

/// The viewport the code occupies inside a `width` x `height` screen: one
/// title row above, the diagnostics panel and a help row below.
fn code_viewport(width: u32, height: u32) -> Rect {
    let rows = height.saturating_sub(2 + PANEL_ROWS).max(1);
    Rect::new(0, 1, width, rows)
}

/// Build the fully decorated demo view for the given screen size.
fn build_view(width: u32, height: u32) -> CodeView {
    let mut view = CodeView::new(SAMPLE_CODE, code_viewport(width, height));
    view.set_theme(Theme::dark());
    let registry = TokenizerRegistry::with_builtins();
    if let Some(tokenizer) = registry.for_extension("rs") {
        view.highlight(tokenizer);
    }
    for &(line, mark) in DIFF_MARKS {
        view.set_mark(line, mark);
    }
    for diagnostic in demo_diagnostics() {
        view.push_diagnostic(diagnostic);
    }
    view.set_current_line(Some(18));
    view
}

/// Draw one full frame: title, code view, diagnostics panel, help row.
fn render_frame(buffer: &mut OptimizedBuffer, view: &CodeView) {
    let theme = view.theme().clone();
    buffer.clear(theme.background());

    buffer.draw_text(
        1,
        0,
        "Code Viewer Demo - gutter, diff marks, diagnostics",
        Style::builder().fg(theme.foreground()).bold().build(),
    );

    view.render(buffer);

    let height = buffer.height();
    let panel_y = height.saturating_sub(1 + PANEL_ROWS);
    let (start, end) = view.visible_range();
    let header = format!(
        "Diagnostics ({}) | lines {}-{} of {}",
        view.diagnostics().len(),
        start + 1,
        end,
        view.line_count(),
    );
    buffer.draw_text(
        1,
        panel_y,
        &header,
        Style::builder()
            .fg(theme.line_number_active())
            .bold()
            .build(),
    );
    for (i, diagnostic) in view.diagnostics().iter().enumerate() {
        let y = panel_y + 1 + i as u32;
        if y >= height {
            break;
        }
        let entry = format!(
            "{} {:>4}  {}",
            diagnostic.severity.glyph(),
            diagnostic.line + 1,
            diagnostic.message,
        );
        buffer.draw_text(1, y, &entry, Style::fg(diagnostic.severity.color()));
    }

    let help_y = height.saturating_sub(1);
    buffer.draw_text(
        1,
        help_y,
        "j/k or arrows: scroll | q: quit",
        Style::fg(theme.line_number()),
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
    let mut width = u32::from(term_w);
    let mut height = u32::from(term_h);
    let mut renderer = Renderer::new(width, height)?;
    let _raw_guard = enable_raw_mode()?;

    let mut view = build_view(width, height);

    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut read_buf = [0u8; 256];
    let stdin = io::stdin();

    draw_frame(&mut renderer, &view)?;

    let mut running = true;
    while running {
        let n = stdin.lock().read(&mut read_buf)?;
        let mut needs_redraw = false;
        // Poll terminal_size on every read or 100 ms raw-mode timeout because
        // Unix terminals deliver resize via SIGWINCH rather than in-band CSI 2048.
        if let Ok((tw, th)) = terminal_size() {
            let next_w = u32::from(tw);
            let next_h = u32::from(th);
            if next_w != width || next_h != height {
                width = next_w;
                height = next_h;
                renderer.resize(width, height)?;
                view.set_viewport(code_viewport(width, height));
                needs_redraw = true;
            }
        }
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = renderer.ingest(&read_buf[..n]);
        if !input.is_empty() {
            for event in input_buffer.feed(&input, &mut parser) {
                match event {
                    Event::Key(key) => {
                        if key.is_ctrl_c() || key.matches(KeyCode::Char('q'), KeyModifiers::empty())
                        {
                            running = false;
                        } else if let Some(delta) = scroll_delta(key.code) {
                            view.scroll_by(delta);
                            needs_redraw = true;
                        }
                    }
                    Event::Resize(resize) => {
                        width = u32::from(resize.width);
                        height = u32::from(resize.height);
                        renderer.resize(width, height)?;
                        view.set_viewport(code_viewport(width, height));
                        needs_redraw = true;
                    }
                    _ => {}
                }
            }
        }
        if !running {
            break;
        }
        if needs_redraw {
            draw_frame(&mut renderer, &view)?;
        }
    }
    Ok(())
}

const fn scroll_delta(code: KeyCode) -> Option<i64> {
    match code {
        KeyCode::Char('j') | KeyCode::Down => Some(1),
        KeyCode::Char('k') | KeyCode::Up => Some(-1),
        _ => None,
    }
}

fn draw_frame(renderer: &mut Renderer, view: &CodeView) -> io::Result<()> {
    renderer.clear();
    render_frame(renderer.buffer(), view);
    renderer.present()
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (w, h) = config.headless_size;
    let width = u32::from(w);
    let height = u32::from(h);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let view = build_view(width, height);
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_frame(&mut buffer, &view);
    }

    let (start, end) = view.visible_range();
    let gutter_width = view.gutter_width();

    // Style probes: a keyword cell on the first code row, the diff glyph on
    // the first marked line (line 5 sits at screen row 6 while unscrolled),
    // and a panel entry cell.
    let mark_row = 6.min(height.saturating_sub(1));
    let panel_row = height.saturating_sub(PANEL_ROWS);
    let style_samples = [
        (gutter_width, 1),
        (gutter_width - 1, mark_row),
        (1, panel_row.min(height.saturating_sub(1))),
    ]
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

    let sample_rows = sample_rows(
        &buffer,
        &[
            1.min(height.saturating_sub(1)),
            2.min(height.saturating_sub(1)),
            6.min(height.saturating_sub(1)),
            panel_row.min(height.saturating_sub(1)),
            height.saturating_sub(1),
        ],
    );
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"line_count\": {},\n  \"gutter_width\": {},\n  \"visible_lines\": \"{}..{}\",\n  \"diagnostics\": {},\n  \"style_samples\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            width,
            height,
            frames,
            view.line_count(),
            gutter_width,
            start,
            end,
            view.diagnostics().len(),
            json_string_array(&style_samples),
            json_string_array(&sample_rows),
            non_space_cells,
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

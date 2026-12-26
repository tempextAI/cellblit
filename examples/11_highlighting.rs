//! Example 11: Syntax highlighting demonstration.

use std::env;
use std::io::{self, Read};

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::highlight::{Theme, TokenizerRegistry};
use opentui::input::{Event, InputBuffer, KeyCode, KeyModifiers};
use opentui::terminal::terminal_size;
use opentui::{
    EditBuffer, EditorView, InputParser, OptimizedBuffer, Renderer, RendererOptions, Style,
    WrapMode,
};

const SAMPLE_CODE: &str = r#"
/// A tiny demo type with a lifetime.
#[derive(Debug, Clone)]
struct Widget<'a> {
    name: &'a str,
    size: u32,
}

/// Compute a factorial for highlighting.
fn factorial(n: u64) -> u64 {
    match n {
        0 | 1 => 1,
        _ => n * factorial(n - 1),
    }
}

fn main() -> Result<(), String> {
    let raw = r"raw string";
    let bytes = b"bytes";
    let hex = 0xDEAD_BEEF_u64;
    let float = 3.14e-2;
    let items = vec![Widget { name: "bolt", size: 3 }];

    'outer: for item in &items {
        let msg = format!("{item:?} -> {}", factorial(item.size as u64));
        println!("{}", msg);
        break 'outer;
    }

    Ok(())
}
"#;

const HELP_TEXT: &str = "OpenTUI Highlighting Example

Usage:
  cargo run --example 11_highlighting

Controls:
  1-4 : Switch themes (Dark, Light, Solarized, High Contrast)
  q   : Quit
  Ctrl+C : Quit

Headless:
  --headless --headless-size 100x24 [--headless-dump-json] [--max-frames 1]
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
    theme_index: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (100, 24),
            headless_dump_json: false,
            max_frames: None,
            theme_index: 0,
        }
    }
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        return run_headless(&config);
    }
    let (width, height) = terminal_size().unwrap_or((80, 24));
    let width = u32::from(width);
    let height = u32::from(height);
    let options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: true,
    };
    let mut renderer = Renderer::new_with_options(width, height, options)?;
    renderer.set_title("OpenTUI Highlighting Demo")?;
    let edit_buffer = EditBuffer::with_text(SAMPLE_CODE);
    let mut editor = EditorView::new(edit_buffer);
    configure_editor(&mut editor);
    let registry = TokenizerRegistry::with_builtins();
    let _ = editor.enable_highlighting_for_extension(&registry, "rs");
    let themes = [
        Theme::dark(),
        Theme::light(),
        Theme::solarized_dark(),
        Theme::high_contrast(),
    ];
    run_loop(&mut renderer, &mut editor, &themes, width, height)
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
            "--theme" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing value for --theme")
                })?;
                let parsed: usize = value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --theme value")
                })?;
                config.theme_index = parsed.min(3);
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

fn configure_editor(editor: &mut EditorView) {
    editor.set_wrap_mode(WrapMode::None);
    editor.set_line_numbers(true);
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (w, h) = config.headless_size;
    let width = u32::from(w);
    let height = u32::from(h);
    let mut buffer = OptimizedBuffer::new(width, height);
    let registry = TokenizerRegistry::with_builtins();
    let edit_buffer = EditBuffer::with_text(SAMPLE_CODE);
    let mut editor = EditorView::new(edit_buffer);
    configure_editor(&mut editor);
    let _ = editor.enable_highlighting_for_extension(&registry, "rs");
    let themes = [
        Theme::dark(),
        Theme::light(),
        Theme::solarized_dark(),
        Theme::high_contrast(),
    ];
    let theme = &themes[config.theme_index];
    let frames = config.max_frames.unwrap_or(1).max(1);
    for _ in 0..frames {
        render_headless_frame(&mut buffer, &mut editor, theme, width, height);
    }
    let style_samples = [(1, 0), (1, 2), (5, 3), (4, 8), (12, 17)]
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
    let sample_rows = sample_rows(&buffer, &[0, 2, 8, 15, 22.min(height.saturating_sub(1))]);
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {},\n    \"theme\": \"{}\"\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"style_samples\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            escape_json(theme.name()),
            width,
            height,
            frames,
            json_string_array(&style_samples),
            json_string_array(&sample_rows),
            non_space_cells(&buffer)
        );
    }
    Ok(())
}

fn render_headless_frame(
    buffer: &mut OptimizedBuffer,
    editor: &mut EditorView,
    theme: &Theme,
    width: u32,
    height: u32,
) {
    buffer.clear(theme.background());
    editor.set_highlighting_theme(theme.clone());
    editor.set_selection_style(Style::builder().bg(theme.selection()).build());
    editor.set_cursor_style(Style::builder().bg(theme.cursor()).build());
    update_viewport(editor, width, height);
    let title = format!(
        " Syntax Highlighting Demo - Theme: {} (1-4 switch, q quit) ",
        theme.name()
    );
    buffer.draw_text(
        1,
        0,
        &title,
        Style::builder().fg(theme.foreground()).bold().build(),
    );
    let help = "1-4: switch theme | q: quit | Ctrl+C: quit";
    let help_y = height.saturating_sub(1);
    buffer.draw_text(
        1,
        help_y,
        help,
        Style::builder().fg(theme.line_number()).build(),
    );
    editor.render_to(buffer, 0, 0, 0, 0);
}

fn run_loop(
    renderer: &mut Renderer,
    editor: &mut EditorView,
    themes: &[Theme; 4],
    width: u32,
    height: u32,
) -> io::Result<()> {
    let mut current_theme = 0usize;
    apply_theme(renderer, editor, &themes[current_theme]);
    update_viewport(editor, width, height);
    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut read_buf = [0u8; 256];
    let stdin = io::stdin();
    draw_frame(renderer, editor, &themes[current_theme])?;
    let mut running = true;
    while running {
        let n = stdin.lock().read(&mut read_buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = renderer.ingest(&read_buf[..n]);
        if input.is_empty() {
            continue;
        }
        let mut needs_redraw = false;
        for event in input_buffer.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    if key.is_ctrl_c() || key.matches(KeyCode::Char('q'), KeyModifiers::empty()) {
                        running = false;
                    } else if let Some(next) = theme_index(key.code) {
                        current_theme = next;
                        apply_theme(renderer, editor, &themes[current_theme]);
                        needs_redraw = true;
                    }
                }
                Event::Resize(resize) => {
                    let new_width = u32::from(resize.width);
                    let new_height = u32::from(resize.height);
                    renderer.resize(new_width, new_height)?;
                    update_viewport(editor, new_width, new_height);
                    apply_theme(renderer, editor, &themes[current_theme]);
                    needs_redraw = true;
                }
                _ => {}
            }
        }
        if !running {
            break;
        }
        if needs_redraw {
            draw_frame(renderer, editor, &themes[current_theme])?;
        }
    }
    Ok(())
}

fn apply_theme(renderer: &mut Renderer, editor: &mut EditorView, theme: &Theme) {
    renderer.set_background(theme.background());
    editor.set_highlighting_theme(theme.clone());
    editor.set_selection_style(Style::builder().bg(theme.selection()).build());
    editor.set_cursor_style(Style::builder().bg(theme.cursor()).build());
}
fn update_viewport(editor: &mut EditorView, width: u32, height: u32) {
    editor.set_viewport(1, 2, width.saturating_sub(2), height.saturating_sub(3));
}
fn draw_frame(renderer: &mut Renderer, editor: &mut EditorView, theme: &Theme) -> io::Result<()> {
    renderer.clear();
    let (_, height) = renderer.size();
    let buffer = renderer.buffer();
    let title = format!(
        " Syntax Highlighting Demo - Theme: {} (1-4 switch, q quit) ",
        theme.name()
    );
    buffer.draw_text(
        1,
        0,
        &title,
        Style::builder().fg(theme.foreground()).bold().build(),
    );
    let help = "1-4: switch theme | q: quit | Ctrl+C: quit";
    let help_y = height.saturating_sub(1);
    buffer.draw_text(
        1,
        help_y,
        help,
        Style::builder().fg(theme.line_number()).build(),
    );
    editor.render_to(buffer, 0, 0, 0, 0);
    renderer.present()
}
const fn theme_index(code: KeyCode) -> Option<usize> {
    match code {
        KeyCode::Char('1') => Some(0),
        KeyCode::Char('2') => Some(1),
        KeyCode::Char('3') => Some(2),
        KeyCode::Char('4') => Some(3),
        _ => None,
    }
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

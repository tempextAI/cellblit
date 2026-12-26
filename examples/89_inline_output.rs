//! Demo 89: Inline output above a live footer
//!
//! Prints one static table, then keeps a progress footer live at the bottom of
//! the primary screen while completed lines are written above it and scroll
//! into the terminal's own scrollback. The footer is a split-footer
//! `CliRenderer` (upstream `screenMode: "split-footer"`).
//!
//! Run with: cargo run --example `89_inline_output`
//! Scripted check: cargo run --example `89_inline_output` -- --headless

use std::io::{self, Read};
use std::time::Duration;

use cellblit as opentui;
use opentui::ansi::AnsiWriter;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode};
use opentui::retained::{
    CliRenderer, CliRendererConfig, ExternalOutputMode, Renderable, RenderableOptions,
    ScrollbackCommit, TextOptions, TextRenderable, write_commit,
};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Rgba, Style, StyledText};

const TABLE_WIDTH: u32 = 60;
const TABLE_HEIGHT: u32 = 8;
const FOOTER_HEIGHT: u32 = 3;
const PROGRESS_STEPS: [u32; 21] = [
    0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 100,
];

fn table_rows() -> Vec<String> {
    let rule = |left: char, middle: char, right: char| {
        format!(
            "{left}{}{middle}{}{middle}{}{right}",
            "─".repeat(22),
            "─".repeat(18),
            "─".repeat(16)
        )
    };
    let row = |stage: &str, state: &str, detail: &str| {
        format!("│ {stage:<20} │ {state:<16} │ {detail:<14} │")
    };

    vec![
        rule('┌', '┬', '┐'),
        row("Stage", "State", "Detail"),
        rule('├', '┼', '┤'),
        row("Compile", "finished", "18 ms"),
        row("Tests", "passed", "3,689"),
        row("Clippy", "clean", "0 warnings"),
        row("Package", "ready", "60 columns"),
        rule('└', '┴', '┘'),
    ]
}

fn table_commit() -> ScrollbackCommit {
    let mut buffer = OptimizedBuffer::new(TABLE_WIDTH, TABLE_HEIGHT).with_id("inline-table");
    let border = Style::fg(Rgba::from_rgb_hex(0x6E7681));
    let header = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let body = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));

    for (y, row) in table_rows().iter().enumerate() {
        let style = match y {
            1 => header,
            3..=6 => body,
            _ => border,
        };
        buffer.draw_text(0, u32::try_from(y).unwrap_or(0), row, style);
    }

    ScrollbackCommit::new(buffer, Some(TABLE_WIDTH), Some(true), Some(true))
}

fn row_text(buffer: &OptimizedBuffer, y: u32, columns: u32) -> String {
    let mut text = String::with_capacity(columns as usize);
    for x in 0..columns.min(buffer.width()) {
        let ch = buffer
            .get(x, y)
            .and_then(|cell| cell.content.as_char())
            .unwrap_or(' ');
        text.push(ch);
    }
    text.trim_end().to_owned()
}

fn print_commit_plain(commit: &ScrollbackCommit) {
    for y in 0..commit.snapshot.height() {
        println!("{}", row_text(&commit.snapshot, y, commit.row_columns));
    }
}

/// Print the table before the renderer starts. Once the footer is on screen,
/// output goes through the renderer, which writes it above the footer.
fn print_static_table() -> io::Result<()> {
    let commit = table_commit();
    let stdout = io::stdout();
    let mut writer = AnsiWriter::new(stdout.lock());
    let _tail = write_commit(&mut writer, &commit, 0, TABLE_WIDTH);
    writer.flush()
}

fn footer_text(id: &str, content: String, top: i32, width: u32, color: Rgba) -> TextRenderable {
    TextRenderable::with_options(
        id,
        TextOptions {
            content: StyledText::from(content),
            fg: Some(color),
            selectable: false,
            renderable: RenderableOptions {
                left: 0,
                top,
                width: Some(width),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    )
}

/// Rebuild the three footer rows. Row 0 is the footer's first row: the tree
/// is laid out in the footer, not in the whole terminal.
fn update_footer(renderer: &mut CliRenderer, progress: u32) {
    const BAR_WIDTH: usize = 30;
    let filled = usize::try_from(progress).unwrap_or(0) * BAR_WIDTH / 100;
    let bar = format!(
        "[{}{}] {progress:>3}%",
        "#".repeat(filled),
        ".".repeat(BAR_WIDTH.saturating_sub(filled))
    );
    let width = renderer.terminal_width();

    for id in ["footer-title", "footer-progress", "footer-help"] {
        renderer.root().remove(id);
    }
    renderer.root().add(Box::new(footer_text(
        "footer-title",
        "Inline output · q or Ctrl+C stops early".to_owned(),
        0,
        width,
        Rgba::from_rgb_hex(0x8B949E),
    )));
    renderer.root().add(Box::new(footer_text(
        "footer-progress",
        bar,
        1,
        width,
        Rgba::from_rgb_hex(0x4ECDC4),
    )));
    renderer.root().add(Box::new(footer_text(
        "footer-help",
        "Completed lines remain in terminal scrollback".to_owned(),
        2,
        width,
        Rgba::from_rgb_hex(0xC9D1D9),
    )));
}

fn queued_line(progress: u32) -> Option<String> {
    match progress {
        100 => Some("done".to_owned()),
        p if p > 0 && p % 10 == 0 => Some(format!("progress reached {p}%")),
        _ => None,
    }
}

fn queue_line(renderer: &mut CliRenderer, line: &str) -> io::Result<()> {
    renderer
        .capture_stdout_to_scrollback(&format!("{line}\n"))
        .map_err(io::Error::other)
}

fn stop_requested(
    renderer: &mut CliRenderer,
    input_buffer: &mut InputBuffer,
    parser: &mut InputParser,
) -> io::Result<bool> {
    let mut bytes = [0_u8; 64];
    let count = match io::stdin().read(&mut bytes) {
        Ok(count) => count,
        Err(error) if error.kind() == io::ErrorKind::Interrupted => 0,
        Err(error) => return Err(error),
    };
    let input = if count == 0 {
        renderer.take_pending_input()
    } else {
        renderer.filter_input(&bytes[..count])
    };

    Ok(input_buffer
        .feed(&input, parser)
        .into_iter()
        .any(|event| matches!(event, Event::Key(key) if key.code == KeyCode::Char('q') || key.is_ctrl_c())))
}

fn run_headless() -> io::Result<()> {
    print_commit_plain(&table_commit());

    // A headless renderer has no footer on screen, so the application drains
    // the queue itself.
    let mut renderer = CliRenderer::new(TABLE_WIDTH, FOOTER_HEIGHT);
    renderer.config_mut().external_output_mode = ExternalOutputMode::CaptureStdout;
    for progress in PROGRESS_STEPS {
        update_footer(&mut renderer, progress);
        renderer.render_frame_headless();
        if let Some(line) = queued_line(progress) {
            queue_line(&mut renderer, &line)?;
            for commit in renderer.take_scrollback_commits() {
                print_commit_plain(&commit);
            }
            renderer.render_frame_headless();
        }
    }

    Ok(())
}

fn run_interactive() -> io::Result<()> {
    let (term_width, term_height) = terminal_size().unwrap_or((80, 24));
    print_static_table()?;

    let _raw = enable_raw_mode()?;
    let mut renderer = CliRenderer::with_terminal_split_footer(
        CliRendererConfig {
            width: u32::from(term_width),
            height: u32::from(term_height),
            external_output_mode: ExternalOutputMode::CaptureStdout,
            use_mouse: false,
            use_kitty_keyboard: None,
            ..CliRendererConfig::default()
        },
        FOOTER_HEIGHT,
    )?;

    let mut input_buffer = InputBuffer::new();
    let mut parser = InputParser::new();
    let mut size = (term_width, term_height);
    for progress in PROGRESS_STEPS {
        // The renderer takes the terminal's new size; the footer keeps its
        // height and moves to the new bottom row.
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            renderer.try_resize(u32::from(current.0), u32::from(current.1))?;
        }
        update_footer(&mut renderer, progress);
        if let Some(line) = queued_line(progress) {
            queue_line(&mut renderer, &line)?;
        }
        // One frame writes the queued lines above the footer and the footer.
        renderer.render_frame()?;

        if progress < 100 && stop_requested(&mut renderer, &mut input_buffer, &mut parser)? {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }

    // Erases the footer and leaves the cursor below the last line written.
    renderer.try_destroy()
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("89_inline_output [--headless]");
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--headless") {
        return run_headless();
    }
    run_interactive()
}

//! Example 86: Embedded terminal screen
//!
//! Interactive by default: starts `$SHELL` (or `/bin/sh`) in a PTY, renders
//! its output through `TerminalRenderable`, forwards keys and paste, and exits
//! on Ctrl+Q. `--headless` runs a fixed coloured line through a PTY,
//! renders one retained frame, prints the recovered cells, and exits.

use std::env;
use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::Duration;

use cellblit::input::{Event, InputParser, ParseError};
use cellblit::retained::{
    Renderable, RenderableOptions, TerminalOptions, TerminalRenderable, create_headless_renderer,
};
use cellblit::terminal::{enable_raw_mode, terminal_size};
use cellblit::{KeyCode, KeyModifiers, Renderer, Rgba, Style};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const HELP_TEXT: &str = "86_embedded_terminal - shell output in a retained terminal screen

USAGE:
    86_embedded_terminal [--headless]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Render a fixed coloured PTY line without a terminal

INTERACTIVE:
    Ctrl+Q exits. Other keys and bracketed paste go to the child shell.
";

const HEADLESS_COLS: u16 = 48;
const HEADLESS_ROWS: u16 = 4;

fn main() -> io::Result<()> {
    let mut headless = false;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                return Ok(());
            }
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
        run_headless()
    } else {
        run_interactive()
    }
}

fn run_headless() -> io::Result<()> {
    let output = run_pty_command(
        "/bin/sh",
        &[
            "-c",
            "printf '\\033[1;32mEMBEDDED_OK\\033[0m wide: 界\\r\\n'",
        ],
        HEADLESS_COLS,
        HEADLESS_ROWS,
    )?;
    let mut terminal = TerminalRenderable::new(
        "embedded-terminal",
        TerminalOptions {
            cols: Some(HEADLESS_COLS),
            rows: Some(HEADLESS_ROWS),
            renderable: RenderableOptions {
                width: Some(u32::from(HEADLESS_COLS)),
                height: Some(u32::from(HEADLESS_ROWS)),
                ..RenderableOptions::default()
            },
            ..TerminalOptions::default()
        },
    )
    .map_err(io::Error::other)?;
    terminal.write(&output);
    let screen = terminal.screen();

    let mut renderer = create_headless_renderer(u32::from(HEADLESS_COLS), u32::from(HEADLESS_ROWS));
    renderer.root().add(Box::new(terminal));
    let buffer = renderer.render_frame_headless();
    let mut rendered = Vec::new();
    for y in 0..u32::from(HEADLESS_ROWS) {
        let mut row = String::new();
        for x in 0..u32::from(HEADLESS_COLS) {
            if let Some(text) = buffer.cell_text(x, y, None) {
                row.push_str(&text);
            }
        }
        rendered.push(row.trim_end().to_owned());
    }
    while rendered.last().is_some_and(String::is_empty) {
        rendered.pop();
    }

    println!("screen={:?}", screen.lines);
    println!("cells={rendered:?}");

    Ok(())
}

fn run_interactive() -> io::Result<()> {
    let (width, height) = terminal_size().unwrap_or((80, 24));
    let terminal_rows = height.saturating_sub(1).max(1);
    let mut terminal = TerminalRenderable::new(
        "embedded-terminal",
        TerminalOptions {
            cols: Some(width.max(1)),
            rows: Some(terminal_rows),
            max_scrollback: 10_000,
            renderable: RenderableOptions {
                top: 1,
                width: Some(u32::from(width.max(1))),
                height: Some(u32::from(terminal_rows)),
                ..RenderableOptions::default()
            },
            ..TerminalOptions::default()
        },
    )
    .map_err(io::Error::other)?;

    let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned());
    let (master, mut child, output) = spawn_pty(&shell, &[], width.max(1), terminal_rows)?;
    let mut writer = master.take_writer().map_err(pty_error)?;
    let mut renderer = Renderer::new(u32::from(width.max(1)), u32::from(height.max(2)))?;
    let _raw_guard = enable_raw_mode()?;
    let mut parser = InputParser::new();
    // Keypad keys keep their keypad identity, so a child in application keypad mode gets keypad bytes.
    parser.set_report_keypad(true);
    let mut stdin = io::stdin();
    let mut input = [0_u8; 4096];
    let mut current_size = (width.max(1), height.max(2));

    let result = loop {
        drain_output(&output, &mut terminal)?;
        if child.try_wait()?.is_some() {
            break Ok(());
        }

        if let Ok((new_width, new_height)) = terminal_size() {
            let next = (new_width.max(1), new_height.max(2));
            if next != current_size {
                current_size = next;
                let rows = next.1.saturating_sub(1).max(1);
                renderer.resize(u32::from(next.0), u32::from(next.1))?;
                terminal
                    .resize(u32::from(next.0), u32::from(rows))
                    .map_err(io::Error::other)?;
                master
                    .resize(PtySize {
                        rows,
                        cols: next.0,
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                    .map_err(pty_error)?;
            }
        }

        renderer.buffer().clear(Rgba::from_rgb_hex(0x111827));
        renderer.buffer().draw_text(
            0,
            0,
            " Embedded shell | Ctrl+Q exits ",
            Style::fg(Rgba::from_rgb_hex(0x111827))
                .with_bg(Rgba::from_rgb_hex(0x67E8F9))
                .with_bold(),
        );
        terminal.render(renderer.buffer(), 0.0);
        renderer.present()?;

        let count = stdin.read(&mut input)?;
        if count == 0 {
            thread::sleep(Duration::from_millis(16));
            continue;
        }
        let filtered = renderer.filter_input(&input[..count]);
        if forward_input(&mut parser, &filtered, &terminal, &mut writer)? {
            break Ok(());
        }
    };

    let _ = child.kill();
    let _ = child.wait();
    result
}

fn forward_input(
    parser: &mut InputParser,
    input: &[u8],
    terminal: &TerminalRenderable,
    writer: &mut dyn Write,
) -> io::Result<bool> {
    let mut offset = 0;
    while offset < input.len() {
        match parser.parse(&input[offset..]) {
            Ok((event, used)) => {
                offset += used;
                match event {
                    Event::Key(key)
                        if key.code == KeyCode::Char('q')
                            && key.modifiers == KeyModifiers::CTRL =>
                    {
                        return Ok(true);
                    }
                    Event::Key(key) => writer.write_all(&terminal.encode_key(key))?,
                    Event::Paste(paste) => {
                        writer.write_all(&terminal.encode_paste(paste.content.as_bytes()))?;
                    }
                    _ => {}
                }
            }
            Err(ParseError::Empty | ParseError::Incomplete) => break,
            Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
        }
    }
    writer.flush()?;
    Ok(false)
}

/// A spawned PTY: its master side, the child process, and a channel that
/// carries the child's output from a reader thread.
type SpawnedPty = (
    Box<dyn MasterPty + Send>,
    Box<dyn Child + Send + Sync>,
    Receiver<io::Result<Vec<u8>>>,
);

fn spawn_pty(program: &str, args: &[&str], cols: u16, rows: u16) -> io::Result<SpawnedPty> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(pty_error)?;
    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    let child = pair.slave.spawn_command(command).map_err(pty_error)?;
    let mut reader = pair.master.try_clone_reader().map_err(pty_error)?;
    drop(pair.slave);
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut bytes = [0_u8; 4096];
        loop {
            match reader.read(&mut bytes) {
                Ok(0) => break,
                Ok(count) => {
                    if sender.send(Ok(bytes[..count].to_vec())).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(error));
                    break;
                }
            }
        }
    });
    Ok((pair.master, child, receiver))
}

fn run_pty_command(program: &str, args: &[&str], cols: u16, rows: u16) -> io::Result<Vec<u8>> {
    let (_master, mut child, output) = spawn_pty(program, args, cols, rows)?;
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!("PTY command failed: {status}")));
    }
    let mut collected = Vec::new();
    while let Ok(chunk) = output.recv_timeout(Duration::from_millis(100)) {
        collected.extend_from_slice(&chunk?);
    }
    Ok(collected)
}

fn drain_output(
    output: &Receiver<io::Result<Vec<u8>>>,
    terminal: &mut TerminalRenderable,
) -> io::Result<()> {
    loop {
        match output.try_recv() {
            Ok(chunk) => terminal.write(chunk?),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => return Ok(()),
        }
    }
}

fn pty_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

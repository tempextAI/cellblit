//! The `cell-pixel*` modes of `terminal_restore_probe`.
//!
//! Each mode sends command bytes only after its renderer filters terminal
//! responses, so the PTY tests exercise the real response path.

use super::{INPUT_DEADLINE, marker, read_some, timed_out};
use cellblit::renderer::{Renderer, RendererOptions, ThreadedRenderer};
use cellblit::retained::{CliRenderer, CliRendererConfig};
use cellblit::terminal::terminal_size;
use std::io;
use std::time::Instant;

const RESIZE_SIZES: [(u32, u32); 4] = [(100, 30), (90, 28), (80, 26), (70, 24)];

fn size() -> (u32, u32) {
    let (columns, rows) = terminal_size().unwrap_or((80, 24));
    (u32::from(columns), u32::from(rows))
}

const fn next_size(index: &mut usize) -> (u32, u32) {
    let size = RESIZE_SIZES[*index % RESIZE_SIZES.len()];
    *index += 1;
    size
}

fn print_cell(cell: Option<(u32, u32)>) {
    match cell {
        Some((width, height)) => marker(&format!("CELL={width}x{height}")),
        None => marker("CELL=none"),
    }
}

fn resize_renderer(out: &mut Renderer, resizes: &mut usize) -> io::Result<()> {
    marker("PROBE_RESIZE");
    let (width, height) = next_size(resizes);
    out.resize(width, height)?;
    out.flush_stdout_thread()?;
    marker("PROBE_RESIZED");
    Ok(())
}

/// Run the primitive renderer mode without the startup capability probe.
pub fn run_cell_pixel() -> io::Result<()> {
    let (width, height) = size();
    let mut out = Renderer::new_with_options(
        width,
        height,
        RendererOptions {
            query_capabilities: false,
            ..RendererOptions::default()
        },
    )?;
    let early = out.query_cell_pixel_size()?;
    marker(&format!("EARLY={early}"));
    out.enter_raw_mode()?;
    out.present()?;
    out.flush_stdout_thread()?;
    marker("PROBE_READY cell-pixel");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut resizes = 0;
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read]);
        out.flush_stdout_thread()?;
        for command in commands {
            match command {
                b'c' => {
                    marker("PROBE_QUERY");
                    let queried = out.query_cell_pixel_size()?;
                    out.flush_stdout_thread()?;
                    marker("PROBE_QUERIED");
                    marker(&format!("QUERY={queried}"));
                }
                b'p' => print_cell(out.cell_pixel_size()),
                b'w' => {
                    marker(&format!(
                        "WIDTH={:?}",
                        cellblit::unicode::width_method()
                    ));
                    marker(&format!(
                        "DETECTED={:?}",
                        out.terminal().capabilities().width_method
                    ));
                }
                b'r' => resize_renderer(&mut out, &mut resizes)?,
                b's' => run_suspended_renderer(&mut out, &mut resizes, &stdin)?,
                b'q' => {
                    out.cleanup()?;
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

fn run_suspended_renderer(
    out: &mut Renderer,
    resizes: &mut usize,
    stdin: &io::Stdin,
) -> io::Result<()> {
    out.suspend()?;
    marker("PROBE_SUSPENDED");
    let mut line = String::new();
    loop {
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            return Err(timed_out());
        }
        match line.trim() {
            "r" => resize_renderer(out, resizes)?,
            "c" => {
                marker("PROBE_QUERY");
                let queried = out.query_cell_pixel_size()?;
                out.flush_stdout_thread()?;
                marker("PROBE_QUERIED");
                marker(&format!("QUERY={queried}"));
            }
            "u" => {
                marker("PROBE_RESUME");
                out.resume()?;
                out.flush_stdout_thread()?;
                marker("PROBE_RESUMED");
                return Ok(());
            }
            _ => {}
        }
    }
}

/// Run the primitive renderer mode with the startup capability probe.
pub fn run_cell_pixel_queried() -> io::Result<()> {
    let (width, height) = size();
    let mut out = Renderer::new_with_options(width, height, RendererOptions::default())?;
    out.enter_raw_mode()?;
    out.present()?;
    out.flush_stdout_thread()?;
    marker("PROBE_READY cell-pixel-queried");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut resizes = 0;
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read]);
        out.flush_stdout_thread()?;
        for command in commands {
            match command {
                b'p' => print_cell(out.cell_pixel_size()),
                b'r' => resize_renderer(&mut out, &mut resizes)?,
                b'q' => {
                    out.cleanup()?;
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

/// Run the retained renderer mode, including the cooked-mode suspend path.
pub fn run_cell_pixel_retained() -> io::Result<()> {
    let (width, height) = size();
    let mut out = CliRenderer::with_terminal_config(CliRendererConfig {
        width,
        height,
        ..CliRendererConfig::default()
    })?;
    out.enter_raw_mode()?;
    out.render_frame()?;
    out.flush_stdout_thread()?;
    marker("PROBE_READY cell-pixel-retained");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut resizes = 0;
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read]);
        out.flush_stdout_thread()?;
        for command in commands {
            match command {
                b'c' => {
                    marker("PROBE_QUERY");
                    let queried = out.query_cell_pixel_size()?;
                    out.flush_stdout_thread()?;
                    marker("PROBE_QUERIED");
                    marker(&format!("QUERY={queried}"));
                }
                b'p' => print_cell(out.cell_pixel_size()),
                b's' => run_suspended_retained(&mut out, &mut resizes, &stdin)?,
                b'q' => {
                    out.destroy();
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

fn resize_retained(out: &mut CliRenderer, resizes: &mut usize) -> io::Result<()> {
    marker("PROBE_RESIZE");
    let (width, height) = next_size(resizes);
    out.try_resize(width, height)?;
    out.flush_stdout_thread()?;
    marker("PROBE_RESIZED");
    Ok(())
}

fn run_suspended_retained(
    out: &mut CliRenderer,
    resizes: &mut usize,
    stdin: &io::Stdin,
) -> io::Result<()> {
    out.suspend()?;
    marker("PROBE_SUSPENDED");
    let mut line = String::new();
    loop {
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            return Err(timed_out());
        }
        match line.trim() {
            "r" => resize_retained(out, resizes)?,
            "c" => {
                marker("PROBE_QUERY");
                let queried = out.query_cell_pixel_size()?;
                out.flush_stdout_thread()?;
                marker("PROBE_QUERIED");
                marker(&format!("QUERY={queried}"));
            }
            "u" => {
                marker("PROBE_RESUME");
                out.resume()?;
                out.flush_stdout_thread()?;
                marker("PROBE_RESUMED");
                return Ok(());
            }
            _ => {}
        }
    }
}

/// Run the threaded renderer mode without the startup capability probe.
pub fn run_cell_pixel_threaded() -> io::Result<()> {
    let (width, height) = size();
    let mut out = ThreadedRenderer::new_with_options(
        width,
        height,
        RendererOptions {
            query_capabilities: false,
            ..RendererOptions::default()
        },
    )?;
    out.enter_raw_mode()?;
    out.present()?;
    marker("PROBE_READY cell-pixel-threaded");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut resizes = 0;
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read])?;
        for command in commands {
            match command {
                b'c' => {
                    marker("PROBE_QUERY");
                    let queried = out.query_cell_pixel_size()?;
                    marker("PROBE_QUERIED");
                    marker(&format!("QUERY={queried}"));
                }
                b'p' => print_cell(out.profile_snapshot()?.cell_pixel_size()),
                b'r' => {
                    marker("PROBE_RESIZE");
                    let (width, height) = next_size(&mut resizes);
                    out.resize(width, height)?;
                    marker("PROBE_RESIZED");
                }
                b'q' => return out.shutdown(),
                _ => {}
            }
        }
    }
}

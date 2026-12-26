//! The `resolution`, `kitty-status` and `post-process` modes of
//! `terminal_restore_probe`:
//! modes that print what a terminal-backed `CliRenderer` reports after each
//! command the PTY test sends.
//!
//! Kept in its own file so the fixture stays within the line limit. Each
//! mode passes every input chunk through `CliRenderer::filter_input`, so the
//! terminal replies the test sends reach the renderer, and acts on the
//! command bytes left.

use super::restore_probe_renderer::kitty_surface;
use super::{INPUT_DEADLINE, marker, read_some, timed_out};
use cellblit::Rgba;
use cellblit::retained::{CliRenderer, CliRendererConfig, KittyImageTransport, Renderable};
use cellblit::terminal::terminal_size;
use std::io;
use std::time::Instant;

/// The sizes an `r` command resizes to, in turn; each differs from the last.
const RESIZE_SIZES: [(u32, u32); 4] = [(100, 30), (90, 28), (80, 26), (70, 24)];

/// Build a full-screen terminal-backed `CliRenderer` at the terminal's size,
/// enter raw mode through it and draw one frame.
fn full_screen_renderer() -> io::Result<(CliRenderer, (u32, u32))> {
    let (columns, rows) = terminal_size().unwrap_or((80, 24));
    let size = (u32::from(columns), u32::from(rows));
    let config = CliRendererConfig {
        width: size.0,
        height: size.1,
        ..CliRendererConfig::default()
    };
    let mut out = CliRenderer::with_terminal_config(config)?;
    out.enter_raw_mode()?;
    out.render_frame()?;
    out.flush_stdout_thread()?;
    Ok((out, size))
}

/// Print `RES=<width>x<height>`, or `RES=none` before any reply.
fn print_resolution(out: &CliRenderer) {
    match out.resolution() {
        Some(resolution) => marker(&format!("RES={}x{}", resolution.width, resolution.height)),
        None => marker("RES=none"),
    }
}

/// Resize between `PROBE_RESIZE` and `PROBE_RESIZED`, so the test can read
/// what the resize wrote.
fn resize_between_markers(out: &mut CliRenderer, size: (u32, u32)) -> io::Result<()> {
    marker("PROBE_RESIZE");
    out.try_resize(size.0, size.1)?;
    out.flush_stdout_thread()?;
    marker("PROBE_RESIZED");
    Ok(())
}

/// The next size an `r` command resizes to.
const fn next_size(resizes: &mut usize) -> (u32, u32) {
    let size = RESIZE_SIZES[*resizes % RESIZE_SIZES.len()];
    *resizes += 1;
    size
}

/// Report `CliRenderer::resolution` as the PTY test sends pixel-size replies
/// and commands.
///
/// `p` prints the resolution; `r` resizes to the next new size and `R` to the
/// current size, between `PROBE_RESIZE` and `PROBE_RESIZED`. `s` suspends;
/// in cooked mode the fixture then reads lines: `r` resizes as above, and
/// `u` resumes between `PROBE_RESUME` and `PROBE_RESUMED`. `d` destroys the
/// renderer, then prints `PROBE_DESTROYED`; the terminal is then in cooked
/// mode, so each later command needs a newline. `q` destroys the renderer if
/// it is not yet destroyed, and exits.
pub fn run_resolution() -> io::Result<()> {
    let (mut out, mut size) = full_screen_renderer()?;
    marker("PROBE_READY resolution");

    let mut resizes = 0;
    let mut destroyed = false;
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read]);
        out.flush_stdout_thread()?;
        for &command in &commands {
            match command {
                b'p' => print_resolution(&out),
                b'z' => marker(&format!(
                    "SIZE={}x{}",
                    out.config().width,
                    out.config().height
                )),
                b'f' => {
                    out.render_frame()?;
                    marker(&format!(
                        "SIZE={}x{}",
                        out.config().width,
                        out.config().height
                    ));
                }
                b'r' => {
                    size = next_size(&mut resizes);
                    resize_between_markers(&mut out, size)?;
                }
                b'R' => resize_between_markers(&mut out, size)?,
                b's' => {
                    out.suspend()?;
                    marker("PROBE_SUSPENDED");
                    run_suspended(&mut out, &mut size, &mut resizes, &stdin)?;
                }
                b'd' => {
                    out.destroy();
                    destroyed = true;
                    marker("PROBE_DESTROYED");
                }
                b'q' => {
                    if !destroyed {
                        out.destroy();
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

/// Read cooked-mode lines while suspended until a `u` line resumes.
fn run_suspended(
    out: &mut CliRenderer,
    size: &mut (u32, u32),
    resizes: &mut usize,
    stdin: &io::Stdin,
) -> io::Result<()> {
    let mut line = String::new();
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            return Err(timed_out());
        }
        match line.trim() {
            "r" => {
                *size = next_size(resizes);
                resize_between_markers(out, *size)?;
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

/// Report `CliRenderer::kitty_image_transport_status` as the PTY test sends
/// commands.
///
/// `f`, `r` and `z` request the `File`, `Raw` and `Zlib` transports; `c`
/// cancels the pending file transfers; `i` adds the Kitty direct-placed
/// surface of the `surface-*` modes and draws a frame, between `PROBE_FRAME`
/// and `PROBE_FRAMED`; `p` prints
/// `KITTY=<requested>,<effective>,<file state>,<fallback>`; `q` destroys the
/// renderer and exits.
pub fn run_kitty_status() -> io::Result<()> {
    let (mut out, _) = full_screen_renderer()?;
    marker("PROBE_READY kitty-status");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read]);
        for &command in &commands {
            match command {
                b'f' => out.set_kitty_image_transport(KittyImageTransport::File),
                b'r' => out.set_kitty_image_transport(KittyImageTransport::Raw),
                b'z' => out.set_kitty_image_transport(KittyImageTransport::Zlib),
                b'c' => out.cancel_kitty_image_transport(),
                b'i' => {
                    marker("PROBE_FRAME");
                    out.root().add(Box::new(kitty_surface(2, 2)?));
                    out.render_frame()?;
                    out.flush_stdout_thread()?;
                    marker("PROBE_FRAMED");
                }
                b'p' => {
                    let status = out.kitty_image_transport_status();
                    marker(&format!(
                        "KITTY={:?},{:?},{:?},{:?}",
                        status.requested, status.effective, status.file_state, status.fallback
                    ));
                }
                b'q' => {
                    out.destroy();
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

/// The background the `post-process` mode's function paints on cell (0, 0).
const POST_PROCESS_PAINT: Rgba = Rgba::from_rgb_u8(51, 68, 85);

/// Drive post-process functions on a terminal-backed `CliRenderer`.
///
/// `a` adds a function that paints cell (0, 0) with background 51, 68, 85;
/// `x` removes it; `f` draws a frame between `PROBE_FRAME` and
/// `PROBE_FRAMED`; `q` destroys the renderer and exits.
pub fn run_post_process() -> io::Result<()> {
    let (mut out, _) = full_screen_renderer()?;
    marker("PROBE_READY post-process");

    let mut added = None;
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let commands = out.filter_input(&buf[..read]);
        for &command in &commands {
            match command {
                b'a' => {
                    added = Some(out.add_post_process_fn(|buffer, _| {
                        if let Some(cell) = buffer.get_mut(0, 0) {
                            cell.bg = POST_PROCESS_PAINT;
                        }
                    }));
                }
                b'x' => {
                    if let Some(id) = added.take() {
                        out.remove_post_process_fn(id);
                    }
                }
                b'f' => {
                    marker("PROBE_FRAME");
                    out.render_frame()?;
                    out.flush_stdout_thread()?;
                    marker("PROBE_FRAMED");
                }
                b'q' => {
                    out.destroy();
                    return Ok(());
                }
                _ => {}
            }
        }
    }
}

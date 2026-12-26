//! The `kitty-*` and `surface-*` modes of `terminal_restore_probe`: the modes
//! that build a terminal-backed `CliRenderer` and draw frames through it.
//!
//! Kept in its own file so the fixture stays within the line limit; the
//! shared helpers (`marker`, `read_some`, `wait_for_byte`) stay in the
//! fixture's main file.

use super::{INPUT_DEADLINE, marker, read_some, timed_out, wait_for_byte};
use cellblit::Rgba;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, KittyKeyboardOptions, PixelSource, Renderable,
    RenderableOptions, SurfaceOptions, SurfacePlacement, SurfaceRenderable,
};
use cellblit::terminal::graphics::ImageId;
use cellblit::terminal::terminal_size;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

/// The `use_kitty_keyboard` value a `kitty-*` mode builds its renderer with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KittyChoice {
    Default,
    Events,
    None,
}

/// The renderer a `surface-*` mode places its surface in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceChoice {
    /// A split footer of 4 rows, with the cursor reply hold run out first.
    Split,
    /// The full screen.
    Full,
    /// A split footer of 4 rows, with the surface added before the first
    /// frame, which the cursor reply hold keeps from the terminal.
    SplitEarly,
    /// The full screen, with the surface shown before a suspend and moved or
    /// removed while suspended.
    Suspend,
}

/// The background of the `kitty-*` frames. The PTY test finds the first
/// frame's bytes by this colour.
const KITTY_FRAME_BACKGROUND: Rgba = Rgba::from_rgb_u8(17, 34, 51);

/// Draw one frame from a terminal-backed `CliRenderer`, then destroy it.
///
/// The renderer is built with `with_terminal_config`, so whatever reaches the
/// terminal for `use_kitty_keyboard` comes from the renderer. Raw mode is
/// entered through the renderer, which arms the suspend and panic restore
/// paths. On 'q' the renderer is destroyed between two markers; on 'p' it is
/// leaked and the fixture panics, so only the panic hook can restore.
pub fn run_kitty(choice: KittyChoice) -> io::Result<()> {
    let (label, use_kitty_keyboard) = match choice {
        KittyChoice::Default => ("kitty-default", Some(KittyKeyboardOptions::default())),
        KittyChoice::Events => (
            "kitty-events",
            Some(KittyKeyboardOptions {
                events: true,
                ..KittyKeyboardOptions::default()
            }),
        ),
        KittyChoice::None => ("kitty-none", None),
    };
    let (columns, rows) = terminal_size().unwrap_or((80, 24));
    let config = CliRendererConfig {
        width: u32::from(columns),
        height: u32::from(rows),
        background_color: KITTY_FRAME_BACKGROUND,
        use_kitty_keyboard,
        ..CliRendererConfig::default()
    };
    let mut out = CliRenderer::with_terminal_config(config)?;
    out.enter_raw_mode()?;
    out.render_frame()?;
    out.flush_stdout_thread()?;
    marker(&format!("PROBE_READY {label}"));

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let chunk = &buf[..read];
        if chunk.contains(&b'q') {
            marker("PROBE_DESTROY");
            out.destroy();
            marker("PROBE_DESTROYED");
            return Ok(());
        }
        if chunk.contains(&b'p') {
            break;
        }
    }

    marker("PROBE_PANIC_NOW");
    // Leaked for the same reason as in `run_panic`: a release build aborts on
    // panic, so no destructor runs, and this reproduces that here.
    std::mem::forget(out);
    panic!("terminal_restore_probe: forced panic");
}

/// A Kitty direct-placed surface with image id 7, 4 by 2 cells, at `left`,
/// `top`. The pixels are a 24-byte PNG start whose `IHDR` chunk states 40 by
/// 20 pixels: the signature, the chunk length and tag, and the two sizes.
/// The `kitty-status` mode adds the same surface.
pub fn kitty_surface(left: i32, top: i32) -> io::Result<SurfaceRenderable> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&40u32.to_be_bytes());
    png.extend_from_slice(&20u32.to_be_bytes());
    let options = SurfaceOptions::new(PixelSource::Png(png))
        .with_renderable(RenderableOptions {
            left,
            top,
            width: Some(4),
            height: Some(2),
            ..Default::default()
        })
        .with_image_id(ImageId::new(7).map_err(io::Error::other)?)
        .with_placement(SurfacePlacement::KittyDirect);
    Ok(SurfaceRenderable::new(options))
}

/// Place a Kitty direct surface from a terminal-backed `CliRenderer`, then
/// destroy it on 'q'.
///
/// The PTY test reads where the placement goes from the bytes written before
/// the ready marker. The fixture never reads a cursor reply, so
/// `surface-split` waits out the 120 ms hold and draws a second empty frame,
/// which puts the footer at the bottom of the screen, before it adds the
/// surface. `surface-full` draws two frames after it adds the surface, so a
/// second write of the same bytes would show. `surface-split-early` adds the
/// surface before its first frame, which the hold keeps from the terminal,
/// and reports how long that frame took from raw mode as `PROBE_HOLD_MS`.
/// `surface-suspend` is described at `run_surface_suspend`.
pub fn run_surface(choice: SurfaceChoice) -> io::Result<()> {
    let (columns, rows) = terminal_size().unwrap_or((80, 24));
    let config = CliRendererConfig {
        width: u32::from(columns),
        height: u32::from(rows),
        ..CliRendererConfig::default()
    };
    let (label, mut out) = match choice {
        SurfaceChoice::Split => {
            let mut out = CliRenderer::with_terminal_split_footer(config, 4)?;
            out.enter_raw_mode()?;
            out.render_frame()?;
            thread::sleep(Duration::from_millis(200));
            out.render_frame()?;
            out.root().add(Box::new(kitty_surface(2, 3)?));
            out.render_frame()?;
            ("surface-split", out)
        }
        SurfaceChoice::Full => {
            let mut out = CliRenderer::with_terminal_config(config)?;
            out.enter_raw_mode()?;
            out.root().add(Box::new(kitty_surface(2, 2)?));
            out.render_frame()?;
            out.render_frame()?;
            ("surface-full", out)
        }
        SurfaceChoice::SplitEarly => {
            let mut out = CliRenderer::with_terminal_split_footer(config, 4)?;
            let started = Instant::now();
            out.enter_raw_mode()?;
            out.root().add(Box::new(kitty_surface(2, 0)?));
            out.render_frame()?;
            out.flush_stdout_thread()?;
            marker(&format!("PROBE_HOLD_MS {}", started.elapsed().as_millis()));
            thread::sleep(Duration::from_millis(200));
            out.render_frame()?;
            out.render_frame()?;
            ("surface-split-early", out)
        }
        SurfaceChoice::Suspend => ("surface-suspend", run_surface_suspend(config)?),
    };
    out.flush_stdout_thread()?;
    marker(&format!("PROBE_READY {label}"));

    let mut stdin = io::stdin();
    wait_for_byte(&mut stdin, b'q')?;
    marker("PROBE_DESTROY");
    out.destroy();
    marker("PROBE_DESTROYED");
    Ok(())
}

/// Show the surface on the full screen, suspend, change it, resume, and draw
/// frames 3 and 4 before the ready marker.
///
/// Frame 1 shows the surface at (2, 2) before `PROBE_SHOWN`. On 's' the
/// renderer hands the terminal back. While suspended the terminal is in
/// cooked mode, so input arrives a line at a time: a line 'm' moves the
/// surface to left 5 and draws frame 2, a line 'x' removes it and draws
/// frame 2, and a line 'r' takes the terminal again. A 'c' in place of the
/// 's' skips the explicit suspend, for a driver that stops and continues the
/// fixture with SIGTSTP and SIGCONT.
fn run_surface_suspend(config: CliRendererConfig) -> io::Result<CliRenderer> {
    let mut out = CliRenderer::with_terminal_config(config)?;
    out.enter_raw_mode()?;
    let surface = out.root().add_with_handle(Box::new(kitty_surface(2, 2)?));
    out.render_frame()?;
    out.flush_stdout_thread()?;
    marker("PROBE_SHOWN");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    let suspend = loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let chunk = &buf[..read];
        if chunk.contains(&b's') {
            break true;
        }
        if chunk.contains(&b'c') {
            break false;
        }
    };

    if suspend {
        out.suspend()?;
        marker("PROBE_SUSPENDED");
        let mut line = String::new();
        loop {
            line.clear();
            if stdin.read_line(&mut line)? == 0 {
                return Err(timed_out());
            }
            match line.trim_end() {
                "m" => {
                    let children = &mut out.root().state.children;
                    if let Some(child) = children.iter_mut().find(|node| node.handle() == surface) {
                        child.set_position(5, 2);
                    }
                    out.render_frame()?;
                }
                "x" => {
                    out.root().remove_handle(surface);
                    out.render_frame()?;
                }
                "r" => break,
                _ => {}
            }
        }
        out.resume()?;
        out.flush_stdout_thread()?;
        marker("PROBE_RESUMED");
    }

    out.render_frame()?;
    out.render_frame()?;
    Ok(out)
}

//! Terminal restore probe — a controllable child for the PTY restore tests.
//!
//! `tests/terminal_restore_pty.rs` drives this binary under a real
//! pseudo-terminal to prove that [`Terminal::cleanup`], the `SIGTSTP` /
//! `SIGCONT` handlers, the panic hook, and the capability-response scanner
//! behave correctly against a live tty, which unit tests over an in-memory
//! writer cannot show.
//!
//! Progress markers go to stderr, which Rust leaves unbuffered. Terminal
//! control goes to stdout, which is line buffered, and control sequences carry
//! no newline. An unflushed control sequence therefore lands in the captured
//! stream *after* the next stderr marker, which is exactly what makes the
//! flush ordering of upstream anomalyco/opentui #904 observable from outside
//! the process.
//!
//! Run with: cargo run --example `terminal_restore_probe` -- --mode exit

#[path = "support/restore_probe_cell_pixel.rs"]
mod restore_probe_cell_pixel;
#[path = "support/restore_probe_renderer.rs"]
mod restore_probe_renderer;
#[path = "support/restore_probe_status.rs"]
mod restore_probe_status;

use cellblit::renderer::Renderer;
use cellblit::retained::{CliRenderer, CliRendererConfig};
use cellblit::terminal::{Terminal, terminal_size};
use restore_probe_cell_pixel::{
    run_cell_pixel, run_cell_pixel_queried, run_cell_pixel_retained, run_cell_pixel_threaded,
};
use restore_probe_renderer::{KittyChoice, SurfaceChoice, run_kitty, run_surface};
use restore_probe_status::{run_kitty_status, run_post_process, run_resolution};
use std::env;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

const HELP_TEXT: &str = "terminal_restore_probe - PTY fixture for terminal restore tests

USAGE:
    terminal_restore_probe [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --mode <MODE>           exit | terminate | panic | default | probe | profile |
                            renderer-no-auto | renderer-remove | renderer-claim |
                            split-footer-panic | suspend | kitty-default |
                            kitty-events | kitty-none | surface-split |
                            surface-full | surface-split-early |
                            surface-suspend | resolution | kitty-status |
                            post-process | cell-pixel | cell-pixel-queried |
                            cell-pixel-retained | cell-pixel-threaded (default: exit)
    --headless              Run deterministic headless mode
    --headless-dump-json    Output JSON description for regression testing

MODES:
    exit      Enable raw mode, the alternate screen, the hidden cursor, mouse
              tracking and modifyOtherKeys, arm the suspend handler, then run
              cleanup on 'q' or Ctrl+C (0x03).
    terminate Same setup with the SIGINT/SIGTERM handler armed instead, so an
              external kill has to restore the terminal.
    panic     Same setup with the panic hook armed, then panic on 'p' with the
              Terminal leaked, so the hook is the only restore path.
    default   Same setup with nothing armed by hand, then panic on 'p' with the
              Terminal leaked. Whatever restores the terminal was installed by
              enter_raw_mode on its own. Also driven by an external signal.
    probe     Enter raw mode, send the capability queries, and report which
              input bytes survived the response scanner.
    profile   Same setup as probe, plus print the bounded TerminalProfile fields
              so the PTY test can assert that real DA1 + XTVERSION + pixel-size
              + both XTSMGRAPHICS replies populate the profile and that ordinary
              typed bytes still reach the application.
    renderer-no-auto
              Build a Renderer with new_unmanaged, turn auto restore off, enter
              raw mode, and report whether the SIGINT/SIGTERM handler is armed.
    renderer-remove
              Build a Renderer with new_unmanaged, hide the cursor, enter raw
              mode, then remove the terminate and suspend handlers and wait for
              an external signal.
    renderer-claim
              Install the fixture's own SIGTERM handler, then build a Renderer
              with new_unmanaged, hide the cursor, enter raw mode, claim the
              signal with install_terminate_handler and wait for an external
              signal.
    split-footer-panic
              Build a split-footer CliRenderer, enter raw mode through it,
              draw one frame, then panic on 'p' with the renderer leaked.
              Also driven by an external signal.
    suspend   Same setup as exit with nothing armed by hand. On 's' hand the
              terminal back with Terminal::suspend; then, in cooked mode, read
              lines until one is 'r', take the terminal again with
              Terminal::resume, and run cleanup on 'q'.
    kitty-default
              Build a CliRenderer with with_terminal_config and the default
              Kitty keyboard options, enter raw mode through it and draw one
              frame. Destroy it on 'q', or panic on 'p' with the renderer
              leaked. Also driven by SIGTSTP and SIGCONT.
    kitty-events
              Same as kitty-default with the events flag set.
    kitty-none
              Same as kitty-default with use_kitty_keyboard set to None.
    surface-split
              Build a split-footer CliRenderer with a 4-row footer, enter raw
              mode through it, draw one empty frame, wait 200 ms for the
              cursor reply hold to run out, and draw a second empty frame.
              Then add a Kitty direct-placed surface at footer (2, 3) and draw
              once more. Destroy it on 'q'.
    surface-full
              Build a CliRenderer with with_terminal_config, enter raw mode
              through it, add the same surface at (2, 2) and draw two frames.
              Destroy it on 'q'.
    surface-split-early
              Build a split-footer CliRenderer with a 4-row footer, enter raw
              mode through it, add the same surface at footer (2, 0) at once
              and draw frame 1 inside the cursor reply hold. Print
              PROBE_HOLD_MS with the milliseconds from just before raw mode to
              the end of frame 1, wait 200 ms, and draw two more frames.
              Destroy it on 'q'.
    surface-suspend
              Same setup as surface-full with one frame. On 's' suspend the
              renderer; then, in cooked mode, read lines: 'm' moves the
              surface to left 5 and 'x' removes it, each with a frame, and
              'r' resumes. A 'c' in place of 's' skips the suspend, for
              SIGTSTP and SIGCONT. Then draw two frames; destroy it on 'q'.
    resolution
              Build a CliRenderer with with_terminal_config, enter raw mode
              through it and draw one frame. Pass input through filter_input;
              'p' prints RES=<width>x<height> or RES=none, 'r' resizes to a new
              size and 'R' to the same size, 's' suspends ('r' and 'u' lines
              then resize and resume), 'd' destroys, 'q' exits.
    kitty-status
              Same setup as resolution. 'f', 'r' and 'z' request the File, Raw
              and Zlib transports, 'c' cancels, 'i' adds the surface-full
              surface and draws a frame, 'p' prints KITTY=<requested>,
              <effective>,<file state>,<fallback>, 'q' destroys and exits.
    post-process
              Same setup as resolution. 'a' adds a post-process function that
              paints cell (0, 0) with background 51,68,85, 'x' removes it, 'f'
              draws a frame between PROBE_FRAME and PROBE_FRAMED, 'q' exits.
    cell-pixel | cell-pixel-queried | cell-pixel-retained | cell-pixel-threaded
              Query and print the cell pixel size through a primitive,
              startup-queried, retained, or threaded renderer. 'c' queries,
              'p' prints the cell size, 'r' resizes, 's' suspends non-threaded
              modes, and 'q' exits.
";

/// Upper bound on how long the fixture waits for its driving input.
const INPUT_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Exit,
    Terminate,
    Panic,
    Default,
    Probe,
    Profile,
    RendererNoAuto,
    RendererRemove,
    RendererClaim,
    SplitFooterPanic,
    Suspend,
    Kitty(KittyChoice),
    Surface(SurfaceChoice),
    Resolution,
    KittyStatus,
    PostProcess,
    CellPixel,
    CellPixelQueried,
    CellPixelRetained,
    CellPixelThreaded,
}

#[derive(Clone, Copy, Debug)]
struct Config {
    mode: Mode,
    headless: bool,
    headless_dump_json: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Exit,
            headless: false,
            headless_dump_json: false,
        }
    }
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;

    if config.headless {
        return run_headless(config);
    }

    match config.mode {
        Mode::Exit => run_exit(),
        Mode::Terminate => run_terminate(),
        Mode::Panic => run_panic(),
        Mode::Default => run_default(),
        Mode::Probe => run_probe(),
        Mode::Profile => run_profile(),
        Mode::RendererNoAuto => run_renderer_no_auto(),
        Mode::RendererRemove => run_renderer_remove(),
        Mode::RendererClaim => run_renderer_claim(),
        Mode::SplitFooterPanic => run_split_footer_panic(),
        Mode::Suspend => run_suspend(),
        Mode::Kitty(choice) => run_kitty(choice),
        Mode::Surface(choice) => run_surface(choice),
        Mode::Resolution => run_resolution(),
        Mode::KittyStatus => run_kitty_status(),
        Mode::PostProcess => run_post_process(),
        Mode::CellPixel => run_cell_pixel(),
        Mode::CellPixelQueried => run_cell_pixel_queried(),
        Mode::CellPixelRetained => run_cell_pixel_retained(),
        Mode::CellPixelThreaded => run_cell_pixel_threaded(),
    }
}

/// Write a progress marker on stderr, which is unbuffered.
///
/// The tests compare the position of these markers against the position of the
/// control sequences on the line-buffered stdout, so this must never route
/// through stdout.
fn marker(text: &str) {
    let mut stderr = io::stderr();
    let _ = stderr.write_all(format!("{text}\r\n").as_bytes());
    let _ = stderr.flush();
}

/// Bring up every mode a real TUI turns on, and get the bytes out.
fn armed_terminal() -> io::Result<Terminal<io::Stdout>> {
    let mut terminal = Terminal::new(io::stdout());
    terminal.enter_raw_mode()?;
    terminal.enter_alt_screen()?;
    terminal.hide_cursor()?;
    terminal.enable_mouse()?;
    terminal.enable_modify_other_keys()?;
    terminal.flush()?;
    Ok(terminal)
}

/// Read whatever input is available.
///
/// Raw mode sets `VMIN=0` / `VTIME=1`, so a read with no input pending returns
/// zero bytes after 100 ms rather than blocking. `SIGCONT` can also interrupt
/// the read; that is not an error either.
fn read_some(stdin: &mut io::Stdin, buf: &mut [u8]) -> io::Result<usize> {
    match stdin.read(buf) {
        Ok(read) => Ok(read),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(0),
        Err(error) => Err(error),
    }
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "terminal_restore_probe: no driving input arrived",
    )
}

/// Set up the terminal, then restore it through the ordinary exit path.
fn run_exit() -> io::Result<()> {
    run_until_quit("exit", OutOfBandRestore::Suspend)
}

/// Set up the terminal with the `SIGINT` / `SIGTERM` handler armed.
///
/// The driver kills this child by signal, so the loop below is never expected
/// to see its quit byte; it is kept so the fixture still exits on its own if a
/// signal never arrives.
fn run_terminate() -> io::Result<()> {
    run_until_quit("terminate", OutOfBandRestore::Terminate)
}

/// Which out-of-band restore path the fixture arms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutOfBandRestore {
    /// `SIGTSTP` / `SIGCONT`.
    Suspend,
    /// `SIGINT` / `SIGTERM`.
    Terminate,
}

/// Bring the terminal up, arm one restore path, and wait for 'q' or Ctrl+C.
fn run_until_quit(label: &str, restore: OutOfBandRestore) -> io::Result<()> {
    let mut terminal = armed_terminal()?;
    match restore {
        OutOfBandRestore::Suspend => terminal.install_suspend_handler()?,
        OutOfBandRestore::Terminate => terminal.install_terminate_handler()?,
    }
    // Deliberately out of order, and after the terminal armed. Only one
    // SIGCONT handler can be installed, and the renderer's sets a repaint flag
    // and nothing else; if this call replaced the terminal's, the resume would
    // come back to a cooked terminal with no alternate screen. The suspend and
    // resume test is what notices.
    cellblit::renderer::register_resume_handler();
    marker(&format!("PROBE_READY {label}"));

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    let reason = loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        let chunk = &buf[..read];
        if chunk.contains(&0x03) {
            break "ctrl_c";
        }
        if chunk.contains(&b'q') {
            break "quit";
        }
    };

    marker(&format!("PROBE_QUIT reason={reason}"));
    terminal.cleanup()?;
    marker("PROBE_CLEANUP_DONE");
    Ok(())
}

/// Set up the terminal, then panic with the panic hook as the only restore.
fn run_panic() -> io::Result<()> {
    let mut terminal = armed_terminal()?;
    terminal.install_panic_hook()?;
    marker("PROBE_READY panic");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        if buf[..read].contains(&b'p') {
            break;
        }
    }

    marker("PROBE_PANIC_NOW");
    // Leak the Terminal so `Drop` cannot restore anything. That reproduces a
    // release build, where `panic = "abort"` means no destructor runs, and
    // leaves the panic hook as the only path that can put the terminal back.
    std::mem::forget(terminal);
    panic!("terminal_restore_probe: forced panic");
}

/// Set up the terminal and arm nothing by hand.
///
/// The point of this mode is what it does *not* call: no
/// `install_panic_hook`, no `install_terminate_handler`, no
/// `install_suspend_handler`. Whatever restores the terminal here was armed by
/// `enter_raw_mode` on its own, which is the situation of every program that
/// reads the type's documentation no further than "enter raw mode".
fn run_default() -> io::Result<()> {
    let terminal = armed_terminal()?;
    marker("PROBE_READY default");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        if buf[..read].contains(&b'p') {
            break;
        }
    }

    marker("PROBE_PANIC_NOW");
    // Leaked for the same reason as in `run_panic`: a release build aborts on
    // panic, so no destructor runs, and this reproduces that here.
    std::mem::forget(terminal);
    panic!("terminal_restore_probe: forced panic");
}

/// Send the capability queries and report what the response scanner let past.
fn run_probe() -> io::Result<()> {
    let mut terminal = Terminal::new(io::stdout());
    terminal.enter_raw_mode()?;
    marker(&format!(
        "PROBE_SIXEL_BEFORE={}",
        terminal.capabilities().sixel
    ));
    terminal.query_capabilities()?;
    marker("PROBE_READY probe");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut app_input: Vec<u8> = Vec::new();
    let deadline = Instant::now() + INPUT_DEADLINE;
    while !app_input.contains(&b'q') {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        if read == 0 {
            continue;
        }
        app_input.extend_from_slice(&terminal.feed_capability_input(&buf[..read]));
    }

    marker(&format!("PROBE_APP_INPUT_HEX={}", hex(&app_input)));
    marker(&format!(
        "PROBE_SIXEL_AFTER={}",
        terminal.capabilities().sixel
    ));
    marker(&format!(
        "PROBE_CAPS_CHANGED={}",
        terminal.take_capabilities_changed()
    ));
    terminal.cleanup()?;
    marker("PROBE_CLEANUP_DONE");
    Ok(())
}

/// Send the capability queries, then print every bounded-profile field.
///
/// Same loop as `run_probe`, but the markers report the
/// [`Terminal::profile`] fields so the PTY test can prove that real DA1,
/// XTVERSION, pixel-size, and both XTSMGRAPHICS replies populate the
/// bounded typed profile through the kernel PTY/input path, and that
/// ordinary typed bytes still reach the application.
fn run_profile() -> io::Result<()> {
    use cellblit::terminal::Reported;
    let mut terminal = Terminal::new(io::stdout());
    terminal.enter_raw_mode()?;
    // Cell geometry must be set before pixel-size replies can yield a
    // pixel-to-cell relation. The PTY test sends a 100x24 window size.
    terminal.profile_set_text_cell_geometry(100, 24);
    terminal.query_capabilities()?;
    marker("PROFILE_READY");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut app_input: Vec<u8> = Vec::new();
    let deadline = Instant::now() + INPUT_DEADLINE;
    while !app_input.contains(&b'q') {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        if read == 0 {
            continue;
        }
        app_input.extend_from_slice(&terminal.feed_capability_input(&buf[..read]));
    }

    marker(&format!("PROFILE_APP_INPUT_HEX={}", hex(&app_input)));
    let p = terminal.profile();
    marker(&format!(
        "PROFILE_SIXEL={}",
        matches!(p.sixel_supported, Reported::Reported(true))
    ));
    marker(&format!(
        "PROFILE_TERMINAL_NAME={}",
        match &p.terminal_name {
            Reported::Reported(s) => s,
            Reported::Unknown => "",
        }
    ));
    marker(&format!(
        "PROFILE_TERMINAL_VERSION={}",
        match &p.terminal_version {
            Reported::Reported(s) => s,
            Reported::Unknown => "",
        }
    ));
    marker(&format!(
        "PROFILE_PIXEL_W={}",
        match p.pixel_width {
            Reported::Reported(v) => v,
            Reported::Unknown => 0,
        }
    ));
    marker(&format!(
        "PROFILE_PIXEL_H={}",
        match p.pixel_height {
            Reported::Reported(v) => v,
            Reported::Unknown => 0,
        }
    ));
    marker(&format!(
        "PROFILE_COLOR_REGISTERS={}",
        match p.color_registers {
            Reported::Reported(v) => v,
            Reported::Unknown => 0,
        }
    ));
    marker(&format!(
        "PROFILE_MAX_IMAGE_GEOMETRY_W={}",
        match p.max_image_geometry {
            Reported::Reported((w, _)) => w,
            Reported::Unknown => 0,
        }
    ));
    marker(&format!(
        "PROFILE_MAX_IMAGE_GEOMETRY_H={}",
        match p.max_image_geometry {
            Reported::Reported((_, h)) => h,
            Reported::Unknown => 0,
        }
    ));
    terminal.cleanup()?;
    marker("PROFILE_CLEANUP_DONE");
    Ok(())
}

/// Draw one split-footer frame, then panic with the renderer leaked.
///
/// Raw mode is entered through `CliRenderer::enter_raw_mode`, so the restore
/// paths are armed by the renderer and not by a guard the fixture holds. The
/// frame is drawn before the ready marker, so its bytes cannot be mistaken
/// for the restore bytes that come after it.
fn run_split_footer_panic() -> io::Result<()> {
    let (columns, rows) = terminal_size().unwrap_or((80, 24));
    let config = CliRendererConfig {
        width: u32::from(columns),
        height: u32::from(rows),
        use_mouse: true,
        ..CliRendererConfig::default()
    };
    let mut out = CliRenderer::with_terminal_split_footer(config, 4)?;
    out.enter_raw_mode()?;
    out.render_frame()?;
    out.flush_stdout_thread()?;
    marker("PROBE_READY split-footer-panic");

    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        if buf[..read].contains(&b'p') {
            break;
        }
    }

    marker("PROBE_PANIC_NOW");
    // Leaked for the same reason as in `run_panic`: a release build aborts on
    // panic, so no destructor runs, and this reproduces that here.
    std::mem::forget(out);
    panic!("terminal_restore_probe: forced panic");
}

/// Read raw input until `byte` arrives.
fn wait_for_byte(stdin: &mut io::Stdin, byte: u8) -> io::Result<()> {
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(stdin, &mut buf)?;
        if buf[..read].contains(&byte) {
            return Ok(());
        }
    }
}

/// Hand the terminal back with `Terminal::suspend`, then take it again.
///
/// While suspended the terminal is in cooked mode, so input arrives a line at
/// a time and the terminal echoes it. The driver checks both: what it types
/// while suspended comes back to it, and what it types after the resume does
/// not.
fn run_suspend() -> io::Result<()> {
    let mut terminal = armed_terminal()?;
    marker("PROBE_READY suspend");

    let mut stdin = io::stdin();
    wait_for_byte(&mut stdin, b's')?;
    terminal.suspend()?;
    marker("PROBE_SUSPENDED");

    let mut line = String::new();
    loop {
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            return Err(timed_out());
        }
        if line.trim_end() == "r" {
            break;
        }
    }
    terminal.resume()?;
    marker("PROBE_RESUMED");

    wait_for_byte(&mut stdin, b'q')?;
    marker("PROBE_QUIT reason=quit");
    terminal.cleanup()?;
    marker("PROBE_CLEANUP_DONE");
    Ok(())
}

/// Describe the fixture without touching a terminal, for the headless tier.
fn run_headless(config: Config) -> io::Result<()> {
    if config.headless_dump_json {
        println!(
            "{{\n  \"modes\": [\"exit\", \"terminate\", \"panic\", \"default\", \"probe\", \"profile\", \"renderer-no-auto\", \"renderer-remove\", \"renderer-claim\", \"split-footer-panic\", \"suspend\", \"kitty-default\", \"kitty-events\", \"kitty-none\", \"surface-split\", \"surface-full\", \"surface-split-early\", \"surface-suspend\", \"resolution\", \"kitty-status\", \"post-process\", \"cell-pixel\", \"cell-pixel-queried\", \"cell-pixel-retained\", \"cell-pixel-threaded\"],\n  \"marker_stream\": \"stderr\",\n  \"control_stream\": \"stdout\"\n}}"
        );
    }
    Ok(())
}

/// Turn auto restore off through the renderer, then report the handler.
///
/// Built on [`Renderer::new_unmanaged`], so no mode is switched on and no
/// query is sent. The marker reports whether `enter_raw_mode` armed the
/// `SIGINT` / `SIGTERM` handler on its own.
fn run_renderer_no_auto() -> io::Result<()> {
    let mut renderer = Renderer::new_unmanaged(100, 24)?;
    renderer.set_auto_restore(false);
    renderer.enter_raw_mode()?;
    marker(&format!(
        "PROBE_TERMINATE_INSTALLED={}",
        renderer.terminal().terminate_handler_installed()
    ));
    marker("PROBE_DONE renderer-no-auto");
    Ok(())
}

/// Let `enter_raw_mode` arm the restore paths, then remove them.
///
/// The cursor is hidden first, so an armed handler would have a mode to
/// restore. The driver then kills the fixture with `SIGTERM`.
fn run_renderer_remove() -> io::Result<()> {
    let mut renderer = Renderer::new_unmanaged(100, 24)?;
    renderer.set_cursor(0, 0, false)?;
    renderer.enter_raw_mode()?;
    renderer.remove_terminate_handler();
    renderer.remove_suspend_handler();
    marker(&format!(
        "PROBE_TERMINATE_INSTALLED={}",
        renderer.terminal().terminate_handler_installed()
    ));
    marker("PROBE_READY renderer-remove");
    wait_for_input_byte(b'q')
}

/// Take `SIGTERM` for the fixture, then claim it back through the renderer.
///
/// `enter_raw_mode` claims no signal the program has taken, so only
/// `install_terminate_handler` can put the renderer's handler in place. The
/// driver then kills the fixture with `SIGTERM`.
fn run_renderer_claim() -> io::Result<()> {
    install_own_sigterm_handler()?;
    let mut renderer = Renderer::new_unmanaged(100, 24)?;
    renderer.set_cursor(0, 0, false)?;
    renderer.set_auto_restore(true);
    renderer.enter_raw_mode()?;
    renderer.install_terminate_handler()?;
    marker("PROBE_READY renderer-claim");
    wait_for_input_byte(b'q')
}

/// Read input until `stop` arrives or the deadline passes.
fn wait_for_input_byte(stop: u8) -> io::Result<()> {
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let deadline = Instant::now() + INPUT_DEADLINE;
    loop {
        if Instant::now() > deadline {
            return Err(timed_out());
        }
        let read = read_some(&mut stdin, &mut buf)?;
        if buf[..read].contains(&stop) {
            return Ok(());
        }
    }
}

/// Install a `SIGTERM` handler that belongs to the fixture.
///
/// It writes `PROBE_OWN_SIGTERM` and exits with status 3, so the driver can
/// tell that this handler ran and not the renderer's.
#[cfg(unix)]
#[allow(unsafe_code)] // a signal handler needs libc::signal, write and _exit
fn install_own_sigterm_handler() -> io::Result<()> {
    extern "C" fn own_sigterm(_: libc::c_int) {
        const TEXT: &[u8] = b"PROBE_OWN_SIGTERM\r\n";
        // SAFETY: `write` and `_exit` are async-signal-safe, and `TEXT` is a
        // static byte string of the length passed.
        unsafe {
            libc::write(libc::STDERR_FILENO, TEXT.as_ptr().cast(), TEXT.len());
            libc::_exit(3);
        }
    }
    let handler = own_sigterm as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: `own_sigterm` is a plain C function that makes only
    // async-signal-safe calls.
    let previous = unsafe { libc::signal(libc::SIGTERM, handler) };
    if previous == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Signal handlers need Unix, so this target cannot run the claim mode.
#[cfg(not(unix))]
fn install_own_sigterm_handler() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "terminal_restore_probe: the claim mode needs Unix signals",
    ))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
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
            "--mode" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing value for --mode")
                })?;
                config.mode = parse_mode(&value)?;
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

fn parse_mode(value: &str) -> io::Result<Mode> {
    match value {
        "exit" => Ok(Mode::Exit),
        "terminate" => Ok(Mode::Terminate),
        "panic" => Ok(Mode::Panic),
        "default" => Ok(Mode::Default),
        "probe" => Ok(Mode::Probe),
        "profile" => Ok(Mode::Profile),
        "renderer-no-auto" => Ok(Mode::RendererNoAuto),
        "renderer-remove" => Ok(Mode::RendererRemove),
        "renderer-claim" => Ok(Mode::RendererClaim),
        "split-footer-panic" => Ok(Mode::SplitFooterPanic),
        "suspend" => Ok(Mode::Suspend),
        "kitty-default" => Ok(Mode::Kitty(KittyChoice::Default)),
        "kitty-events" => Ok(Mode::Kitty(KittyChoice::Events)),
        "kitty-none" => Ok(Mode::Kitty(KittyChoice::None)),
        "surface-split" => Ok(Mode::Surface(SurfaceChoice::Split)),
        "surface-full" => Ok(Mode::Surface(SurfaceChoice::Full)),
        "surface-split-early" => Ok(Mode::Surface(SurfaceChoice::SplitEarly)),
        "surface-suspend" => Ok(Mode::Surface(SurfaceChoice::Suspend)),
        "resolution" => Ok(Mode::Resolution),
        "kitty-status" => Ok(Mode::KittyStatus),
        "post-process" => Ok(Mode::PostProcess),
        "cell-pixel" => Ok(Mode::CellPixel),
        "cell-pixel-queried" => Ok(Mode::CellPixelQueried),
        "cell-pixel-retained" => Ok(Mode::CellPixelRetained),
        "cell-pixel-threaded" => Ok(Mode::CellPixelThreaded),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unknown mode: {other}"),
        )),
    }
}

//! Demo 90: Program status (OSC 7501) with OSC 9;4 and notification fallbacks
//!
//! A pretend deploy reports its state to the terminal: `working` with a
//! progress percentage, then `blocked` on a permission question, then `done`
//! or `error` after the answer. A terminal that reads the Program Status
//! Protocol (`GenTerm`) gets OSC 7501 reports and draws them on the tab. One
//! that does not answer the protocol's query gets OSC 9;4 progress where it
//! reads it (Ghostty, Windows Terminal) and a desktop notification when the
//! deploy blocks or fails.
//!
//! Keys: `y` approves, `n` refuses, `r` restarts, `q` or Ctrl+C quits.
//!
//! Run with: cargo run --example `90_program_status`
//! Scripted check: cargo run --example `90_program_status` -- --headless

use cellblit as opentui;
use opentui::ansi::status::{BlockedKind, ProgramState, StatusError, StatusReport};
use opentui::terminal::{Capabilities, Terminal, enable_raw_mode, terminal_size};
use opentui::{Renderer, Rgba, Style};
use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};

const APP: &str = "deploy-demo";
/// Time the pretend deploy takes to reach 100 percent.
const WORK_TIME: Duration = Duration::from_secs(6);

/// Where the pretend deploy is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Working { started: Instant },
    Blocked,
    Done,
    Refused,
}

impl Phase {
    fn report(self, now: Instant) -> Result<StatusReport, StatusError> {
        let base = |state| StatusReport::new(state).with_app(APP);
        match self {
            Self::Working { started } => base(ProgramState::Working)?
                .with_progress(percent(started, now))?
                .with_msg("Deploying to staging"),
            Self::Blocked => Ok(base(ProgramState::Blocked)?
                .with_kind(BlockedKind::Permission)
                .with_progress(100)?
                .with_msg("Approve the deploy to staging?")?),
            Self::Done => base(ProgramState::Done)?.with_msg("Deployed to staging"),
            Self::Refused => base(ProgramState::Error)?.with_msg("Deploy refused"),
        }
    }

    /// The next phase after time passes.
    fn tick(self, now: Instant) -> Self {
        match self {
            Self::Working { started } if now.duration_since(started) >= WORK_TIME => Self::Blocked,
            other => other,
        }
    }

    fn label(self, now: Instant) -> String {
        match self {
            Self::Working { started } => format!("working, {}%", percent(started, now)),
            Self::Blocked => "blocked: permission (press y or n)".to_owned(),
            Self::Done => "done (press r to run again)".to_owned(),
            Self::Refused => "error (press r to run again)".to_owned(),
        }
    }
}

fn percent(started: Instant, now: Instant) -> u8 {
    let elapsed = now.duration_since(started).as_millis();
    let total = WORK_TIME.as_millis().max(1);
    u8::try_from((elapsed * 100 / total).min(100)).unwrap_or(100)
}

fn status_error(error: StatusError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

/// The form a terminal with these capabilities gets.
const fn form(caps: &Capabilities) -> &'static str {
    if caps.program_status {
        "OSC 7501 (the terminal answered the query)"
    } else if caps.progress_osc94 && caps.notifications {
        "OSC 9;4 progress and a notification"
    } else if caps.progress_osc94 {
        "OSC 9;4 progress"
    } else if caps.notifications {
        "a notification on blocked and error"
    } else {
        "nothing; this terminal reads none of the forms"
    }
}

fn draw(renderer: &mut Renderer, phase: Phase, now: Instant) {
    let form = form(renderer.capabilities());
    let (width, height) = renderer.size();
    let buffer = renderer.buffer();
    buffer.clear(Rgba::from_rgb_hex(0x10141C));
    let title = Style::fg(Rgba::from_rgb_hex(0x7EE787)).with_bold();
    let text = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let dim = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let lines = [
        ("Program status demo", title),
        ("", text),
        (&*format!("State:  {}", phase.label(now)), text),
        (&*format!("Form:   {form}"), text),
        ("", text),
        ("y approve   n refuse   r restart   q quit", dim),
    ];
    for (row, (line, style)) in lines.iter().enumerate() {
        let y = 1 + u32::try_from(row).unwrap_or(0);
        if y < height {
            buffer.draw_text(2, y, &line[..line.len().min(width as usize)], *style);
        }
    }
    if let Phase::Working { started } = phase {
        let bar = width.saturating_sub(4).min(60);
        let filled = bar * u32::from(percent(started, now)) / 100;
        if height > 9 {
            buffer.fill_rect(2, 8, bar, 1, Rgba::from_rgb_hex(0x30363D));
            buffer.fill_rect(2, 8, filled, 1, Rgba::from_rgb_hex(0x2EA043));
        }
    }
}

fn run_interactive() -> io::Result<()> {
    let (width, height) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(width), u32::from(height))?;
    let _raw_guard = enable_raw_mode()?;
    if std::env::var_os("OPENTUI_SCRIPT_MARKERS").is_some() {
        eprint!("SCRIPT_READY program_status\r\n");
    }

    let mut phase = Phase::Working {
        started: Instant::now(),
    };
    let mut input = [0u8; 64];
    loop {
        let now = Instant::now();
        phase = phase.tick(now);
        renderer.set_status(&phase.report(now).map_err(status_error)?)?;
        draw(&mut renderer, phase, now);
        renderer.present()?;

        let n = io::stdin().read(&mut input)?;
        let keys = if n > 0 {
            renderer.filter_input(&input[..n])
        } else {
            renderer.take_pending_input()
        };
        for key in keys {
            match (key, phase) {
                (b'q' | 0x03, _) => {
                    // A deploy left mid-way is cleared at exit by the
                    // terminal's cleanup; a finished one stays for the user.
                    return Ok(());
                }
                (b'y', Phase::Blocked) => phase = Phase::Done,
                (b'n', Phase::Blocked) => phase = Phase::Refused,
                (b'r', _) => {
                    phase = Phase::Working {
                        started: Instant::now(),
                    };
                }
                _ => {}
            }
        }
        if let Some(size) = terminal_size()
            .ok()
            .map(|(w, h)| (u32::from(w), u32::from(h)))
            && size != renderer.size()
        {
            renderer.resize(size.0, size.1)?;
        }
    }
}

/// A writer the headless run reads back after the terminal wrote to it.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Shared {
    fn take(&self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut *self.0.borrow_mut())).into_owned()
    }
}

fn escaped(bytes: &str) -> String {
    bytes.replace('\x1b', "\\e")
}

/// Run the deploy script against one terminal profile and return every
/// status byte written, step by step.
fn script(name: &str, set: impl Fn(&mut Capabilities)) -> io::Result<String> {
    let out = Shared::default();
    let mut terminal = Terminal::new(out.clone());
    {
        let caps = terminal.capabilities_mut();
        caps.program_status = false;
        caps.progress_osc94 = false;
        caps.notifications = false;
        caps.kitty = false;
        caps.tmux = false;
        set(caps);
    }
    println!("== {name}: {}", form(terminal.capabilities()));
    let started = Instant::now();
    let mut all = String::new();
    let steps = [
        ("working 0%", Phase::Working { started }.report(started)),
        (
            "working 50%",
            Phase::Working { started }.report(started + WORK_TIME / 2),
        ),
        ("blocked", Phase::Blocked.report(started)),
        ("blocked again", Phase::Blocked.report(started)),
        ("done", Phase::Done.report(started)),
    ];
    for (label, report) in steps {
        terminal.set_status(&report.map_err(status_error)?)?;
        let bytes = out.take();
        println!("{label:<14} {}", escaped(&bytes));
        all.push_str(&bytes);
        // Past the 100 ms gap, so no report is held by the rate limit.
        std::thread::sleep(Duration::from_millis(110));
    }
    Ok(all)
}

fn run_headless() -> io::Result<()> {
    let genterm = script("GenTerm profile", |caps| caps.program_status = true)?;
    let ghostty = script("Ghostty profile", |caps| {
        caps.progress_osc94 = true;
        caps.notifications = true;
    })?;
    let checks = [
        (
            "GenTerm gets OSC 7501",
            genterm.contains("\x1b]7501;state=working"),
        ),
        ("GenTerm gets no OSC 9;4", !genterm.contains("\x1b]9;4;")),
        (
            "GenTerm gets blocked once",
            genterm.matches("state=blocked").count() == 1,
        ),
        ("Ghostty gets OSC 9;4", ghostty.contains("\x1b]9;4;1;50")),
        ("Ghostty gets no OSC 7501", !ghostty.contains("7501")),
        (
            "Ghostty gets one notification",
            ghostty.matches("\x1b]777;notify;").count() == 1,
        ),
    ];
    let mut ok = true;
    for (label, passed) in checks {
        println!("{} {label}", if passed { "PASS" } else { "FAIL" });
        ok &= passed;
    }
    if ok {
        Ok(())
    } else {
        Err(io::Error::other("program status headless check failed"))
    }
}

fn main() -> io::Result<()> {
    if std::env::args().any(|arg| arg == "--headless") {
        run_headless()
    } else {
        run_interactive()
    }
}

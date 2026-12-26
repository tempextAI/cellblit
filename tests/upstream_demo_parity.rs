//! Differential PTY capture against anomalyco/opentui v0.8.2.
//!
//! Without `OPENTUI_UPSTREAM_V082`, the default test checks the map only.
//! With a checkout, it requires complete captures. Strict mode also requires every
//! mapped demo to match at every required checkpoint. `not_ported` entries
//! are unsupported, not matches. Run in a disposable, isolated Unix guest with
//! Bun and built Rust examples. Configure runtime paths via environment variables:
//!
//! ```sh
//! OPENTUI_DEMO_PARITY_STRICT=1 \
//! OPENTUI_UPSTREAM_V082="/path/to/opentui-v0.8.2" \
//! OPENTUI_DEMO_PARITY_PORT_ROOT="$PWD" \
//! OPENTUI_DEMO_PARITY_OUTPUT="/tmp/demo-parity" \
//! cargo test --features pty-tests --test upstream_demo_parity -- \
//!   --nocapture --test-threads=1
//! ```

#![cfg(all(feature = "pty-tests", unix))]
#![allow(clippy::missing_errors_doc, clippy::missing_panics_doc)]

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const MAP: &str = include_str!("fixtures/demo-parity-v0.8.2.tsv");
const UPSTREAM_ROOT: &str = "OPENTUI_UPSTREAM_V082";
const STRICT: &str = "OPENTUI_DEMO_PARITY_STRICT";
const VIEWPORTS: [(u16, u16); 2] = [(80, 24), (120, 40)];
const PORT_ROOT: &str = "OPENTUI_DEMO_PARITY_PORT_ROOT";
const OUTPUT_ROOT: &str = "OPENTUI_DEMO_PARITY_OUTPUT";
const READY_TIMEOUT: Duration = Duration::from_secs(15);
const SETTLE_TIMEOUT: Duration = Duration::from_secs(2);
const QUIET_PERIOD: Duration = Duration::from_millis(35);
// End of DEC mode 2026 synchronized frame emitted by OpenTUI renderers.
const SYNC_FRAME_END: &[u8] = b"\x1b[?2026l";
// When a 30-60 fps demo streams frames continuously without a 35 ms gap,
// capture an untorn frame at a completed DEC 2026 boundary after this window.
const CONTINUOUS_FRAME_WINDOW: Duration = Duration::from_millis(300);
// The v0.8.2 renderer debounces a resize for 100 ms before painting, and
// translated or software-backed Linux guests finish emitting the resized frame
// after that 100 ms timer fires. Wait 250 ms before starting the settle check
// so fixed-layout and non-input demos do not capture stale pre-resize cells.
const RESIZE_DELAY: Duration = Duration::from_millis(250);
const MAX_PTY_POLL_STEPS: usize = 65_536;
const MOUSE_INPUT: &[u8] = b"\x1b[<0;2;2M\x1b[<0;2;2m";
const CTRL_C: &[u8] = b"\x03";

#[derive(Clone, Debug)]
struct Entry {
    upstream: String,
    rust_example: Option<String>,
    method: CaptureMethod,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CaptureMethod {
    FirstFrame,
    SettledScript,
}

impl CaptureMethod {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "first-frame" => Ok(Self::FirstFrame),
            "settled-script" => Ok(Self::SettledScript),
            _ => Err(format!("unsupported parity capture method {value:?}")),
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::FirstFrame => "first settled frame; upstream has no fixed clock seam",
            Self::SettledScript => "initial, mouse, and resize checkpoints after output settles",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TerminalCell {
    text: String,
    fg: String,
    bg: String,
    attrs: u8,
}

impl TerminalCell {
    const BOLD: u8 = 1 << 0;
    const ITALIC: u8 = 1 << 1;
    const UNDERLINE: u8 = 1 << 2;
    const REVERSE: u8 = 1 << 3;

    fn attrs_from(cell: Option<&vt100::Cell>) -> u8 {
        let mut attrs = 0u8;
        if cell.is_some_and(vt100::Cell::bold) {
            attrs |= Self::BOLD;
        }
        if cell.is_some_and(vt100::Cell::italic) {
            attrs |= Self::ITALIC;
        }
        if cell.is_some_and(vt100::Cell::underline) {
            attrs |= Self::UNDERLINE;
        }
        if cell.is_some_and(vt100::Cell::inverse) {
            attrs |= Self::REVERSE;
        }
        attrs
    }

    const fn has(&self, bit: u8) -> bool {
        (self.attrs & bit) != 0
    }
}

#[derive(Clone, Debug)]
struct Screen {
    cols: u16,
    rows: u16,
    cells: Vec<TerminalCell>,
}

impl Screen {
    fn from_vt(screen: &vt100::Screen) -> Self {
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        let mut cells = Vec::with_capacity(usize::from(rows) * usize::from(cols));
        for row in 0..rows {
            for col in 0..cols {
                let cell = screen.cell(row, col);
                cells.push(TerminalCell {
                    text: cell
                        .filter(|cell| cell.has_contents())
                        .map_or_else(|| " ".to_owned(), |cell| cell.contents().to_owned()),
                    fg: cell.map_or_else(
                        || "Default".to_owned(),
                        |cell| format!("{:?}", cell.fgcolor()),
                    ),
                    bg: cell.map_or_else(
                        || "Default".to_owned(),
                        |cell| format!("{:?}", cell.bgcolor()),
                    ),
                    attrs: TerminalCell::attrs_from(cell),
                });
            }
        }
        Self { cols, rows, cells }
    }

    fn non_blank(&self) -> bool {
        self.cells.iter().any(|cell| cell.text != " ")
    }

    fn difference_count(&self, other: &Self) -> usize {
        self.cells
            .iter()
            .zip(&other.cells)
            .filter(|(left, right)| left != right)
            .count()
    }

    fn rows_with_differences(&self, other: &Self) -> Vec<String> {
        assert_eq!((self.cols, self.rows), (other.cols, other.rows));
        (0..self.rows)
            .filter_map(|row| {
                let mut differences = Vec::new();
                for col in 0..self.cols {
                    let index = usize::from(row) * usize::from(self.cols) + usize::from(col);
                    if self.cells[index] != other.cells[index] {
                        differences.push(format!(
                            "{col}: upstream={} rust={}",
                            format_cell(&self.cells[index]),
                            format_cell(&other.cells[index])
                        ));
                    }
                }
                (!differences.is_empty())
                    .then(|| format!("row {row:02}: {}", differences.join(" | ")))
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
struct Checkpoint {
    name: &'static str,
    upstream: Screen,
    rust: Screen,
}

#[derive(Clone, Debug)]
struct PairReport {
    entry: Entry,
    checkpoints: Vec<Checkpoint>,
}

impl PairReport {
    fn complete(&self) -> bool {
        let stages: &[&str] = match self.entry.method {
            CaptureMethod::FirstFrame => &["initial"],
            CaptureMethod::SettledScript => &["initial", "mouse", "resize"],
        };
        self.checkpoints.len() == VIEWPORTS.len() * stages.len()
            && self.checkpoints.iter().enumerate().all(|(index, point)| {
                let stage = stages[index % stages.len()];
                let viewport = index / stages.len();
                let size = VIEWPORTS[if stage == "resize" {
                    1 - viewport
                } else {
                    viewport
                }];
                point.name == stage
                    && [&point.upstream, &point.rust].iter().all(|screen| {
                        (screen.cols, screen.rows) == size
                            && screen.cells.len() == usize::from(size.0) * usize::from(size.1)
                            && screen.non_blank()
                    })
            })
    }

    fn difference_count(&self) -> usize {
        self.checkpoints
            .iter()
            .map(|checkpoint| checkpoint.upstream.difference_count(&checkpoint.rust))
            .sum()
    }

    fn per_size_count(&self, cols: u16, rows: u16) -> usize {
        self.checkpoints
            .iter()
            .filter(|checkpoint| {
                checkpoint.upstream.cols == cols && checkpoint.upstream.rows == rows
            })
            .map(|checkpoint| checkpoint.upstream.difference_count(&checkpoint.rust))
            .sum()
    }
}

#[derive(Clone, Debug)]
enum Outcome {
    NotPorted(Entry),
    Unavailable(Entry, String),
    Compared(PairReport),
}

enum ReadEnd {
    Quiet,
    Eof,
    SyncFrame(Screen),
}

struct SyncBoundaryScanner {
    matched: usize,
}

impl SyncBoundaryScanner {
    const fn new() -> Self {
        Self { matched: 0 }
    }

    /// Return end offsets (exclusive) within `bytes` where `SYNC_FRAME_END`
    /// finishes, preserving partial matches across PTY read chunks.
    fn scan(&mut self, bytes: &[u8]) -> Vec<usize> {
        let mut ends = Vec::new();
        for (index, &byte) in bytes.iter().enumerate() {
            if byte == SYNC_FRAME_END[self.matched] {
                self.matched += 1;
                if self.matched == SYNC_FRAME_END.len() {
                    ends.push(index + 1);
                    self.matched = 0;
                }
            } else if byte == SYNC_FRAME_END[0] {
                self.matched = 1;
            } else {
                self.matched = 0;
            }
        }
        ends
    }
}

struct PtySession {
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    chunks: Receiver<io::Result<Vec<u8>>>,
    parser: vt100::Parser,
    sync_scanner: SyncBoundaryScanner,
    raw: Vec<u8>,
}

impl PtySession {
    fn spawn(
        program: &str,
        arguments: &[String],
        cwd: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| error.to_string())?;
        let mut command = CommandBuilder::new(program);
        for argument in arguments {
            command.arg(argument);
        }
        command.cwd(cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("LANG", "C.UTF-8");
        command.env("LC_ALL", "C.UTF-8");
        // Set up both streams before starting a child that must be reaped.
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| error.to_string())?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| error.to_string())?;
        let (sender, chunks) = mpsc::sync_channel(16);
        // A descendant can retain the slave after the direct child exits.
        // Do not block teardown on its EOF. Dropping the receiver ends sends.
        thread::Builder::new()
            .spawn(move || {
                let mut buffer = [0_u8; 8192];
                for _ in 0..MAX_PTY_POLL_STEPS {
                    let read = reader.read(&mut buffer);
                    if matches!(&read, Err(e) if e.kind() == io::ErrorKind::Interrupted) {
                        continue;
                    }
                    let finished = !matches!(read, Ok(n) if n > 0);
                    if sender.send(read.map(|n| buffer[..n].to_vec())).is_err() || finished {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| error.to_string())?;
        drop(pair.slave);
        Ok(Self {
            child,
            master: pair.master,
            writer,
            chunks,
            parser: vt100::Parser::new(
                std::num::NonZeroU16::new(rows).unwrap_or(std::num::NonZeroU16::MIN),
                std::num::NonZeroU16::new(cols).unwrap_or(std::num::NonZeroU16::MIN),
                0,
            ),
            sync_scanner: SyncBoundaryScanner::new(),
            raw: Vec::new(),
        })
    }

    fn initial_screen(&mut self, method: CaptureMethod) -> Result<Screen, String> {
        let deadline = Instant::now() + READY_TIMEOUT;
        for _ in 0..MAX_PTY_POLL_STEPS {
            let end = self.receive(deadline, Duration::ZERO, None)?;
            if matches!(end, ReadEnd::Eof) {
                // Allow a one-shot program to finish after closing its PTY.
                thread::sleep(QUIET_PERIOD);
            }
            let status = self.child.try_wait().map_err(|error| error.to_string())?;
            if let ReadEnd::SyncFrame(screen) = end {
                if status.is_some() {
                    return Err(format!(
                        "closed before capture: {status:?}; output={}",
                        self.output()
                    ));
                }
                return Ok(screen);
            }
            let screen = self.snapshot()?;
            if matches!(end, ReadEnd::Eof) || status.is_some() {
                if method == CaptureMethod::FirstFrame
                    && matches!(end, ReadEnd::Eof)
                    && status
                        .as_ref()
                        .is_some_and(portable_pty::ExitStatus::success)
                    && screen.non_blank()
                {
                    return Ok(screen);
                }
                return Err(format!(
                    "closed before capture: {status:?}; output={}",
                    self.output()
                ));
            }
            if screen.non_blank() {
                return Ok(screen);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "did not paint within {READY_TIMEOUT:?}; output={}",
                    self.output()
                ));
            }
        }
        Err(format!(
            "exceeded {MAX_PTY_POLL_STEPS} poll steps before a frame; output={}",
            self.output()
        ))
    }

    fn settle_screen(
        &mut self,
        mut delay: Duration,
        require_repaint: bool,
    ) -> Result<Screen, String> {
        let deadline = Instant::now() + SETTLE_TIMEOUT;
        let before_repaint = require_repaint.then(|| Screen::from_vt(self.parser.screen()));
        loop {
            let end = self.receive(deadline, delay, before_repaint.as_ref())?;
            let screen = match end {
                ReadEnd::Eof => {
                    return Err(format!(
                        "PTY closed during script; output={}",
                        self.output()
                    ));
                }
                ReadEnd::SyncFrame(screen) => screen,
                ReadEnd::Quiet => self.snapshot()?,
            };
            if let Some(status) = self.child.try_wait().map_err(|error| error.to_string())? {
                return Err(format!(
                    "exited during the script: {status:?}; output={}",
                    self.output()
                ));
            }
            if screen.non_blank()
                && before_repaint
                    .as_ref()
                    .is_none_or(|before| before.cells != screen.cells)
            {
                return Ok(screen);
            }
            // The parser can still show clipped pre-resize cells while the app
            // waits to paint. Cursor and query sequences do not paint cells.
            if Instant::now() + QUIET_PERIOD >= deadline {
                let state = if screen.non_blank() {
                    "no visible resize repaint"
                } else {
                    "blank screen"
                };
                return Err(format!("{state} after {SETTLE_TIMEOUT:?}"));
            }
            delay = Duration::ZERO;
        }
    }

    fn send(&mut self, input: &[u8]) -> Result<(), String> {
        self.writer
            .write_all(input)
            .map_err(|error| error.to_string())?;
        self.writer.flush().map_err(|error| error.to_string())
    }

    fn resize(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| error.to_string())?;
        self.parser.screen_mut().set_size(
            std::num::NonZeroU16::new(rows).unwrap_or(std::num::NonZeroU16::MIN),
            std::num::NonZeroU16::new(cols).unwrap_or(std::num::NonZeroU16::MIN),
        );
        Ok(())
    }

    fn receive(
        &mut self,
        deadline: Instant,
        delay: Duration,
        before_repaint: Option<&Screen>,
    ) -> Result<ReadEnd, String> {
        let earliest = Instant::now() + delay;
        let mut first_sync_at: Option<Instant> = None;
        let mut sync_frames = 0usize;
        let mut last_sync_screen: Option<Screen> = None;
        for _ in 0..MAX_PTY_POLL_STEPS {
            let now = Instant::now();
            let quiet_at = now.max(earliest) + QUIET_PERIOD;
            if now >= deadline {
                if let Some(screen) = last_sync_screen.take() {
                    return Ok(ReadEnd::SyncFrame(screen));
                }
                return Err(format!(
                    "no quiet or synchronized frame before deadline; output={}",
                    self.output()
                ));
            }
            let wait_until = quiet_at.min(deadline);
            match self
                .chunks
                .recv_timeout(wait_until.saturating_duration_since(now))
            {
                Ok(Ok(chunk)) if chunk.is_empty() => return Ok(ReadEnd::Eof),
                Ok(Ok(chunk)) => {
                    let after_delay = Instant::now() >= earliest;
                    let (frames, candidate) = self.record(&chunk, after_delay, before_repaint)?;
                    if after_delay && frames > 0 {
                        let stamp = Instant::now();
                        let started = *first_sync_at.get_or_insert(stamp);
                        sync_frames = sync_frames.saturating_add(frames);
                        if candidate.is_some() {
                            last_sync_screen = candidate;
                        }
                        if sync_frames >= 2
                            && stamp.saturating_duration_since(started) >= CONTINUOUS_FRAME_WINDOW
                            && let Some(screen) = last_sync_screen.take()
                        {
                            return Ok(ReadEnd::SyncFrame(screen));
                        }
                    }
                }
                Ok(Err(error)) => return Err(format!("PTY read: {error}")),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Instant::now() >= quiet_at {
                        return Ok(ReadEnd::Quiet);
                    }
                    if let Some(screen) = last_sync_screen.take() {
                        return Ok(ReadEnd::SyncFrame(screen));
                    }
                    return Err(format!(
                        "no quiet or synchronized frame before deadline; output={}",
                        self.output()
                    ));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("PTY reader stopped".to_owned());
                }
            }
        }
        Err("PTY read limit reached".to_owned())
    }

    fn snapshot(&self) -> Result<Screen, String> {
        let screen = self.parser.screen();
        // The upstream renderer can keep running with an exception in its
        // console. A focused console alone is normal in the logging demo.
        let text = screen.contents();
        if text.contains("Console (Focused)") {
            let trace = text.split_whitespace().collect::<String>();
            if trace.contains("/packages/") && trace.contains(".ts:") {
                return Err(format!(
                    "runtime stack trace in console; output={}",
                    self.output()
                ));
            }
        }
        Ok(Screen::from_vt(screen))
    }

    fn record(
        &mut self,
        bytes: &[u8],
        capture_sync_frames: bool,
        before_repaint: Option<&Screen>,
    ) -> Result<(usize, Option<Screen>), String> {
        // Keep only the diagnostic suffix; the parser receives the full stream.
        self.raw.extend_from_slice(bytes);
        self.raw.drain(..self.raw.len().saturating_sub(4096));

        let ends = self.sync_scanner.scan(bytes);
        if ends.is_empty() {
            self.parser.process(bytes);
            return Ok((0, None));
        }
        let mut cursor = 0;
        let mut captured = None;
        for end in &ends {
            self.parser.process(&bytes[cursor..*end]);
            cursor = *end;
            if capture_sync_frames {
                let screen = self.snapshot()?;
                if screen.non_blank()
                    && before_repaint.is_none_or(|before| before.cells != screen.cells)
                {
                    captured = Some(screen);
                }
            }
        }
        if cursor < bytes.len() {
            self.parser.process(&bytes[cursor..]);
        }
        Ok((ends.len(), captured))
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.raw)
            .escape_default()
            .to_string()
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.send(CTRL_C);
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn strict_demo_rejects_missing_runner_and_changed_cell() -> Result<(), Box<dyn std::error::Error>> {
    let entry = load_entries()?
        .into_iter()
        .find(|entry| entry.method == CaptureMethod::FirstFrame && entry.rust_example.is_some())
        .ok_or("missing mapped first-frame demo")?;
    let compare = |checkpoints| {
        Outcome::Compared(PairReport {
            entry: entry.clone(),
            checkpoints,
        })
    };
    let qualifies = |outcomes: &[Outcome]| comparison_summary(outcomes, outcomes.len()).1;
    if qualifies(&[]) || qualifies(&[compare(Vec::new())]) {
        return Err("strict comparison accepted an empty capture".into());
    }

    let mut checkpoints = Vec::new();
    for (cols, rows) in VIEWPORTS {
        let mut parser = vt100::Parser::new(rows.try_into()?, cols.try_into()?, 0);
        parser.process(b"A");
        let screen = Screen::from_vt(parser.screen());
        checkpoints.push(Checkpoint {
            name: "initial",
            upstream: screen.clone(),
            rust: screen,
        });
    }
    let matched = compare(checkpoints.clone());
    if !qualifies(std::slice::from_ref(&matched)) {
        return Err("strict comparison rejected a complete matching capture".into());
    }
    let unavailable = Outcome::Unavailable(entry.clone(), "runner unavailable".to_owned());
    if qualifies(&[matched, unavailable]) {
        return Err("one match concealed a missing upstream result".into());
    }
    "B".clone_into(&mut checkpoints[1].rust.cells[0].text);
    if qualifies(&[compare(checkpoints)]) {
        return Err("strict comparison accepted a changed required cell".into());
    }

    // Verify DEC 2026 sync-frame boundary splitting across chunks.
    let mut scanner = SyncBoundaryScanner::new();
    if !scanner.scan(b"\x1b[?2026hhello\x1b[?20").is_empty() {
        return Err("partial DEC 2026 end marker matched early".into());
    }
    let ends = scanner.scan(b"26l\x1b[?2026hnext\x1b[?2026l");
    if ends != [3, 23] {
        return Err(format!("unexpected DEC 2026 split offsets: {ends:?}").into());
    }
    Ok(())
}

fn comparison_summary(outcomes: &[Outcome], required: usize) -> (String, bool) {
    let mut compared = 0;
    let mut matched = 0;
    let mut unsupported = 0;
    let mut unavailable = 0;
    for outcome in outcomes {
        match outcome {
            Outcome::NotPorted(_) => unsupported += 1,
            Outcome::Compared(report) if report.complete() => {
                compared += 1;
                if report.difference_count() == 0 {
                    matched += 1;
                }
            }
            Outcome::Compared(_) | Outcome::Unavailable(..) => unavailable += 1,
        }
    }
    // A mapped entry with no attempt is distinct from a failed capture.
    // Neither can qualify, even if every completed comparison matched.
    let attempted = compared + unavailable;
    let excluded = required.saturating_sub(attempted);
    let summary = format!(
        "Mapped demos: matched {matched}/{required}, compared {compared}/{required}, different {}, unavailable {unavailable}, excluded {excluded}; unsupported (not ported): {unsupported}.",
        compared - matched,
    );
    (
        summary,
        required > 0 && matched == required && attempted == required,
    )
}

#[test]
fn v082_demo_screen_parity() -> Result<(), Box<dyn std::error::Error>> {
    let entries = load_entries()?;
    assert_eq!(
        entries.len(),
        77,
        "the v0.8.2 map must retain every requested entry"
    );
    let port_root =
        env_path(PORT_ROOT).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    for entry in &entries {
        if let Some(stem) = entry.rust_example.as_deref() {
            let path = port_root.join("examples").join(format!("{stem}.rs"));
            assert!(
                path.is_file(),
                "mapped example {stem} is missing at {}",
                path.display()
            );
        }
    }

    let required = entries.iter().filter(|e| e.rust_example.is_some()).count();
    assert_eq!(required, 66, "the mapped denominator changed");
    let sources: std::collections::HashSet<_> =
        entries.iter().map(|entry| &entry.upstream).collect();
    assert_eq!(sources.len(), entries.len(), "duplicate upstream source");
    let strict = match env::var(STRICT).as_deref() {
        Ok("1") => true,
        Ok("0") | Err(env::VarError::NotPresent) => false,
        _ => return Err(format!("{STRICT} must be 0 or 1").into()),
    };
    if !strict && env::var_os(UPSTREAM_ROOT).is_none() {
        eprintln!(
            "GATE-SKIP:v082_demo_screen_parity:{UPSTREAM_ROOT} unset (mapping only; compared 0/{required} mapped demos, excluded {required}, unsupported {})",
            entries.len() - required
        );
        return Ok(());
    }
    let config = Config::load(port_root)?;
    assert_upstream_tag(&config.upstream_root)?;
    fs::create_dir_all(&config.output_root)?;

    let mut outcomes = Vec::with_capacity(entries.len());
    for entry in entries {
        let artifact = config.output_root.join(diff_name(&entry.upstream));
        let outcome = compare_entry(entry.clone(), &config);
        let contents = diff_text(&entry, &outcome);
        assert!(
            contents.lines().count() < 800,
            "{} exceeded the 800-line artifact limit",
            artifact.display()
        );
        fs::write(&artifact, contents)?;
        outcomes.push(outcome);
    }
    let matrix = config.port_root.join("DEMO_PARITY_v0.8.2.md");
    let (summary, all_matched) = comparison_summary(&outcomes, required);
    fs::write(&matrix, matrix_text(&outcomes, &summary))?;
    eprintln!("{summary}");
    if strict && !all_matched {
        return Err(format!("strict demo parity failed; see {}", matrix.display()).into());
    }
    if outcomes.iter().any(|outcome| match outcome {
        Outcome::Compared(report) => !report.complete(),
        Outcome::Unavailable(..) => true,
        Outcome::NotPorted(_) => false,
    }) {
        return Err(format!("incomplete demo capture; see {}", matrix.display()).into());
    }
    Ok(())
}

struct Config {
    upstream_root: PathBuf,
    port_root: PathBuf,
    output_root: PathBuf,
    target_dir: PathBuf,
}

impl Config {
    fn load(port_root: PathBuf) -> Result<Self, String> {
        let target_dir =
            env::var_os("CARGO_TARGET_DIR").map_or_else(|| port_root.join("target"), PathBuf::from);
        let output_root =
            env_path(OUTPUT_ROOT).unwrap_or_else(|| port_root.join("target/demo-parity"));
        Ok(Self {
            upstream_root: required_path(UPSTREAM_ROOT)?,
            port_root,
            output_root,
            target_dir,
        })
    }
}

fn compare_entry(entry: Entry, config: &Config) -> Outcome {
    let Some(rust_example) = entry.rust_example.as_deref() else {
        return Outcome::NotPorted(entry);
    };
    let binary = config.target_dir.join("debug/examples").join(rust_example);
    // Use each demo's standalone renderer settings, including its screen mode.
    let args = [
        "--no-install".to_owned(),
        format!("./packages/examples/src/{}", entry.upstream),
    ];
    let mut checkpoints = Vec::new();
    let mut failures = Vec::new();
    for (cols, rows) in VIEWPORTS {
        let capture = |program, args: &[String], root: &Path| {
            let session = PtySession::spawn(program, args, root, cols, rows)?;
            run_script(session, cols, rows, &entry)
        };
        let upstream = capture("bun", &args, &config.upstream_root);
        let rust = binary
            .to_str()
            .ok_or_else(|| format!("invalid path: {}", binary.display()))
            .and_then(|program| capture(program, &[], &config.port_root));
        for (side, result) in [("upstream", &upstream), ("Rust", &rust)] {
            if let Err(error) = result {
                failures.push(format!("{side} {cols}x{rows}: {error}"));
            }
        }
        if let (Ok(upstream), Ok(rust)) = (upstream, rust) {
            for ((name, upstream), rust) in ["initial", "mouse", "resize"]
                .into_iter()
                .zip(upstream)
                .zip(rust)
            {
                checkpoints.push(Checkpoint {
                    name,
                    upstream,
                    rust,
                });
            }
        }
    }
    if failures.is_empty() {
        Outcome::Compared(PairReport { entry, checkpoints })
    } else {
        Outcome::Unavailable(entry, failures.join("\n"))
    }
}

fn run_script(
    mut session: PtySession,
    cols: u16,
    rows: u16,
    entry: &Entry,
) -> Result<Vec<Screen>, String> {
    let initial = session.initial_screen(entry.method)?;
    if entry.method == CaptureMethod::FirstFrame {
        return Ok(vec![initial]);
    }
    session.send(MOUSE_INPUT)?;
    let mouse = session
        .settle_screen(Duration::ZERO, false)
        .map_err(|error| format!("mouse: {error}"))?;
    let (resize_cols, resize_rows) = if (cols, rows) == (80, 24) {
        (120, 40)
    } else {
        (80, 24)
    };
    session.resize(resize_cols, resize_rows)?;
    // The form changes its layout at both sizes. A clipped old grid is not
    // the resized form. Other demos include fixed layouts that need no paint.
    let require_repaint = entry.upstream == "input-select-layout-demo.ts";
    let resized = session
        .settle_screen(RESIZE_DELAY, require_repaint)
        .map_err(|error| format!("resize: {error}"))?;
    Ok(vec![initial, mouse, resized])
}

fn load_entries() -> Result<Vec<Entry>, String> {
    MAP.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('\t');
            let upstream = fields
                .next()
                .ok_or_else(|| format!("missing map upstream field in {line:?}"))?
                .to_owned();
            let rust_example = fields
                .next()
                .ok_or_else(|| format!("missing map Rust field in {line:?}"))?;
            let method = fields
                .next()
                .ok_or_else(|| format!("missing map method field in {line:?}"))?;
            if fields.next().is_some() {
                return Err(format!("too many map fields in {line:?}"));
            }
            Ok(Entry {
                upstream,
                rust_example: (rust_example != "not_ported").then(|| rust_example.to_owned()),
                method: CaptureMethod::parse(method)?,
            })
        })
        .collect()
}

fn required_path(name: &str) -> Result<PathBuf, String> {
    env_path(name)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| format!("set {name} to the upstream v0.8.2 checkout for live comparison"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from)
}

fn assert_upstream_tag(upstream_root: &Path) -> Result<(), String> {
    let output = Command::new("git")
        .current_dir(upstream_root)
        .args(["describe", "--tags", "--exact-match", "HEAD"])
        .output()
        .map_err(|error| format!("run git describe for upstream tag: {error}"))?;
    assert!(
        output.status.success(),
        "upstream checkout is not at an exact tag"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "v0.8.2");
    let revision = Command::new("git")
        .current_dir(upstream_root)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|error| format!("read upstream commit: {error}"))?;
    if !revision.status.success()
        || String::from_utf8_lossy(&revision.stdout).trim()
            != "b7d9797f72a00afd4149175aa25f94475075a350"
    {
        return Err("upstream HEAD differs from the pinned v0.8.2 commit".into());
    }
    let clean = Command::new("git")
        .current_dir(upstream_root)
        .args(["diff", "--quiet", "HEAD", "--"])
        .status()
        .map_err(|error| format!("check upstream sources: {error}"))?;
    if !clean.success() {
        return Err("upstream sources differ from the pinned v0.8.2 commit".into());
    }
    Ok(())
}

fn diff_name(upstream: &str) -> String {
    format!("{}.txt", upstream.replace('/', "__").replace(".ts", ""))
}

fn format_cell(cell: &TerminalCell) -> String {
    format!(
        "{:?} fg={} bg={} bold={} italic={} underline={} reverse={}",
        cell.text,
        cell.fg,
        cell.bg,
        cell.has(TerminalCell::BOLD),
        cell.has(TerminalCell::ITALIC),
        cell.has(TerminalCell::UNDERLINE),
        cell.has(TerminalCell::REVERSE)
    )
}

fn diff_text(entry: &Entry, outcome: &Outcome) -> String {
    let mut text = format!(
        "# {}\n# Method: {}\n",
        entry.upstream,
        entry.method.description()
    );
    match outcome {
        Outcome::NotPorted(_) => text.push_str("NOT PORTED\n"),
        Outcome::Unavailable(_, error) => {
            let _ = writeln!(text, "UNAVAILABLE: {error}");
        }
        Outcome::Compared(report) => {
            let _ = writeln!(text, "{}", result_text(report));
            for checkpoint in &report.checkpoints {
                let differences = checkpoint.upstream.difference_count(&checkpoint.rust);
                let _ = writeln!(
                    text,
                    "\n## {} {}x{}: {differences} cells",
                    checkpoint.name, checkpoint.upstream.cols, checkpoint.upstream.rows
                );
                if differences == 0 {
                    text.push_str("IDENTICAL\n");
                } else {
                    for row in checkpoint.upstream.rows_with_differences(&checkpoint.rust) {
                        let _ = writeln!(text, "{row}");
                    }
                }
            }
        }
    }
    text
}

fn matrix_text(outcomes: &[Outcome], summary: &str) -> String {
    let mut text = format!(
        "# OpenTUI v0.8.2 demo parity\n\n{summary}\n\n\
         This matrix was generated on the build host by `tests/upstream_demo_parity.rs`.\n\n\
         The run uses `TERM=xterm-256color`, `COLORTERM=truecolor`, and `LANG=C.UTF-8`.\n\n\
         `first-frame` entries compare the first settled frame because upstream exposes no deterministic clock seam.\n\n\
         | Upstream entry | Rust port | Method | Result | Diff |\n\
         | --- | --- | --- | --- | --- |\n",
    );
    for outcome in outcomes {
        let (entry, result) = match outcome {
            Outcome::NotPorted(entry) => (entry, "NOT PORTED".to_owned()),
            Outcome::Unavailable(entry, error) => {
                let reasons = error
                    .lines()
                    .map(|line| line.split("; output=").next().unwrap_or(line))
                    .collect::<Vec<_>>();
                (
                    entry,
                    format!("UNAVAILABLE: {}", table_text(&reasons.join("; "))),
                )
            }
            Outcome::Compared(report) => (&report.entry, result_text(report)),
        };
        let _ = writeln!(
            text,
            "| `{}` | `{}` | {} | {} | [diff](demo-parity/{}) |",
            entry.upstream,
            entry.rust_example.as_deref().unwrap_or("not_ported"),
            entry.method.description(),
            result,
            diff_name(&entry.upstream)
        );
    }
    text
}

fn table_text(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', " ")
}

fn result_text(report: &PairReport) -> String {
    if !report.complete() {
        return "INCOMPLETE CAPTURE".to_owned();
    }
    let total = report.difference_count();
    if total == 0 {
        return "IDENTICAL".to_owned();
    }
    format!(
        "DIFFERS {total} cells (80x24: {}; 120x40: {})",
        report.per_size_count(80, 24),
        report.per_size_count(120, 40)
    )
}

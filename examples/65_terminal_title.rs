//! Demo 65: OSC Terminal Window Title
//!
//! Ports the upstream `terminal-title.ts` (pinned at da5507e1). As upstream
//! does, the example sets the terminal title to `OpenTUI Test`, changes it to
//! `Terminal Title Demo` after 2 seconds and to `Success!` after 4 seconds,
//! and shows `Current terminal title: <title>` in white, two cells in from
//! each edge and word-wrapped to the screen. On exit it sets an empty title,
//! as upstream's terminal reset does.
//!
//! Local additions: Space or Right selects the next sample title and Left the
//! previous one, and a selection stops the timed changes still pending. Two
//! more samples follow upstream's three: a Unicode title, and a title with an
//! ESC and a BEL in it. A panel below the text shows the OSC sequence sent,
//! the OSC 0 and OSC 2 forms, and the control characters that
//! [`Renderer::set_title`] removes. `q`, Esc and Ctrl+C quit.
//!
//! Run with: cargo run --example `65_terminal_title`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyEventType};
use opentui::terminal::{Terminal, enable_raw_mode, terminal_size};
use opentui::text::{TextBuffer, TextBufferView, WrapMode};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::cell::RefCell;
use std::env;
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::time::Instant;

const HELP_TEXT: &str = "65_terminal_title - OSC terminal title demo

USAGE:
    65_terminal_title [OPTIONS]

KEYS:
    Space, Right            Select the next sample title
    Left                    Select the previous sample title
    q, Esc, Ctrl+C          Quit (the title is cleared on exit)

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Sample titles. The first three are upstream's timed sequence; the last two
/// are local additions, reached with the selection keys.
const SAMPLES: [&str; 5] = [
    "OpenTUI Test",
    "Terminal Title Demo",
    "Success!",
    "cellblit \u{2713}",
    "Evil\x1b[2JTitle\x07Injected",
];

/// The injection sample: an ESC that would start a clear-screen sequence and
/// a BEL that would end the OSC string early.
const UNSAFE_SAMPLE: usize = 4;

/// Upstream's timed title changes: milliseconds after start, sample index.
const SCHEDULE: [(u64, usize); 2] = [(2000, 1), (4000, 2)];

/// Upstream's text margin, in cells, on every side.
const MARGIN: u16 = 2;

/// Start of the title line, as upstream writes it.
const TITLE_PREFIX: &str = "Current terminal title: ";

/// Upstream's hint reads "Press Escape to return to the examples menu.".
/// This example has no examples menu, and Escape quits it.
const HINT: &str = "Press Escape to quit.";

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

/// A selection key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Next,
    Prev,
}

/// The selected sample and the timed changes still pending.
#[derive(Clone, Debug)]
struct TitleDemo {
    sample: usize,
    /// Index into [`SCHEDULE`] of the next timed change; equal to its length
    /// when none is pending.
    next_timed: usize,
}

impl TitleDemo {
    const fn new() -> Self {
        Self {
            sample: 0,
            next_timed: 0,
        }
    }

    const fn title(&self) -> &'static str {
        SAMPLES[self.sample]
    }

    /// Apply every timed change due at `elapsed_ms`. Returns whether the
    /// selected sample changed.
    fn tick(&mut self, elapsed_ms: u64) -> bool {
        let before = self.sample;
        while let Some(&(due, sample)) = SCHEDULE.get(self.next_timed)
            && elapsed_ms >= due
        {
            self.sample = sample;
            self.next_timed += 1;
        }
        self.sample != before
    }

    /// Apply a selection key. It also cancels the timed changes still
    /// pending, so a chosen title is not replaced a moment later. Right wraps
    /// from the last sample to the first; Left stops at the first. Returns
    /// whether the selected sample changed.
    const fn apply(&mut self, action: Action) -> bool {
        let before = self.sample;
        self.next_timed = SCHEDULE.len();
        self.sample = match action {
            Action::Next => (self.sample + 1) % SAMPLES.len(),
            Action::Prev => self.sample.saturating_sub(1),
        };
        self.sample != before
    }

    /// The next timed change, as text for the panel and the headless steps.
    fn pending(&self) -> String {
        SCHEDULE.get(self.next_timed).map_or_else(
            || "none".to_string(),
            |&(due, sample)| format!("{} at {due} ms", SAMPLES[sample]),
        )
    }
}

/// The title as the terminal receives it: [`Renderer::set_title`] drops every
/// control character (C0, DEL and C1) before it writes the sequence.
fn sent_title(title: &str) -> String {
    title.chars().filter(|ch| !ch.is_control()).collect()
}

/// The OSC 0 sequence [`Renderer::set_title`] writes, ended by ST.
fn title_sequence(title: &str) -> String {
    format!("\x1b]0;{}\x1b\\", sent_title(title))
}

/// Rewrite control characters as `\xNN` so a sequence can be shown as text.
fn escape_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if ch.is_control() {
            out.push_str(&format!("\\x{:02x}", u32::from(ch)));
        } else {
            out.push(ch);
        }
    }
    out
}

/// Draw the whole screen for the selected sample.
fn render_scene(target: &mut OptimizedBuffer, demo: &TitleDemo) {
    // Upstream leaves the terminal's own background; a transparent cell is
    // written with the default background colour.
    target.clear(Rgba::TRANSPARENT);
    let rows = draw_title_text(target, &sent_title(demo.title()));
    draw_panel(target, u32::from(MARGIN) + rows + 1, demo);
}

/// Upstream's text: white, `MARGIN` cells in from each edge, wrapped at word
/// boundaries and cut at the bottom margin. Returns the rows it fills.
fn draw_title_text(target: &mut OptimizedBuffer, shown: &str) -> u32 {
    let margin = u32::from(MARGIN);
    let inner_width = target.width().saturating_sub(2 * margin);
    let inner_height = target.height().saturating_sub(2 * margin);
    if inner_width == 0 || inner_height == 0 {
        return 0;
    }
    let mut text = TextBuffer::with_text(&format!("{TITLE_PREFIX}{shown}\n\n{HINT}"));
    text.set_default_style(Style::fg(Rgba::WHITE));
    let view = TextBufferView::new(&text)
        .viewport(0, 0, inner_width, inner_height)
        .wrap_mode(WrapMode::Word)
        .wrap_width(inner_width);
    view.render_to(target, i32::from(MARGIN), i32::from(MARGIN));
    u32::try_from(view.virtual_line_count())
        .unwrap_or(u32::MAX)
        .min(inner_height)
}

/// The local panel below upstream's text, starting at row `top`.
fn draw_panel(target: &mut OptimizedBuffer, top: u32, demo: &TitleDemo) {
    let label = Style::fg(Rgba::from_rgb_hex(0x74B9FF)).with_bold();
    let value = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let note = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let x = u32::from(MARGIN);
    let sequence = title_sequence(demo.title());
    let unsafe_title = SAMPLES[UNSAFE_SAMPLE];

    let rows: [(&str, String, Style); 10] = [
        (
            "Sample:",
            format!(
                "{}/{}  next timed change: {}",
                demo.sample + 1,
                SAMPLES.len(),
                demo.pending()
            ),
            value,
        ),
        (
            "Sent:",
            format!("{}  ({} bytes)", escape_controls(&sequence), sequence.len()),
            value,
        ),
        ("", String::new(), note),
        (
            "",
            "OSC 0 ; title ST  sets the icon name and window title (sent here)".to_string(),
            note,
        ),
        (
            "",
            "OSC 2 ; title ST  sets the window title only; BEL may replace ST".to_string(),
            note,
        ),
        ("", String::new(), note),
        (
            "Sanitized:",
            "control characters are removed before the title is sent".to_string(),
            value,
        ),
        (
            "",
            format!("  raw:  {}", escape_controls(unsafe_title)),
            value,
        ),
        ("", format!("  sent: {}", sent_title(unsafe_title)), value),
        (
            "",
            "Space or Right: next sample  Left: previous  q, Esc, Ctrl+C: quit".to_string(),
            note,
        ),
    ];

    for (offset, (name, text, style)) in rows.iter().enumerate() {
        let y = top.saturating_add(offset as u32);
        draw_text(target, x, y, name, label);
        let text_x = if name.is_empty() { x } else { x + 12 };
        draw_text(target, text_x, y, text, *style);
    }
}

fn draw_text(buffer: &mut OptimizedBuffer, x: u32, y: u32, text: &str, style: Style) {
    if !text.is_empty() && y < buffer.height() && x < buffer.width() {
        buffer.draw_text(x, y, text, style);
    }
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
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let result = interactive_loop(&mut renderer, (term_w, term_h));
    // Upstream's terminal reset writes an empty title on teardown. Do the same
    // on every exit path, so the shell does not keep the demo's title.
    let cleared = renderer.set_title("");
    result.and(cleared)
}

fn interactive_loop(renderer: &mut Renderer, mut size: (u16, u16)) -> io::Result<()> {
    let mut demo = TitleDemo::new();
    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    renderer.set_title(demo.title())?;
    let started = Instant::now();
    let mut dirty = true;

    loop {
        // Few terminals report a resize in band, so poll the size on every
        // pass; the raw-mode read returns after 100 ms without input.
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            renderer.resize(u32::from(current.0), u32::from(current.1))?;
            dirty = true;
        }

        // Upstream's timers, checked on the same 100 ms pass.
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if demo.tick(elapsed_ms) {
            renderer.set_title(demo.title())?;
            dirty = true;
        }

        if dirty {
            render_scene(renderer.buffer(), &demo);
            renderer.present()?;
            dirty = false;
        }

        let n = stdin.read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout: `ingest` then releases the bytes the filter holds
        // mid-sequence, and the input buffer turns a lone ESC into the Escape
        // key on that empty feed, so timeouts must reach it too.
        let input = renderer.ingest(&buf[..n]);
        if n > 0 && input.is_empty() {
            continue;
        }

        for event in input_buffer.feed(&input, &mut parser) {
            match event {
                // A terminal that reports key releases sends one per press;
                // only the press selects.
                Event::Key(key) if key.event_type == KeyEventType::Release => {}
                Event::Key(key) => {
                    let plain = !key.ctrl() && !key.alt();
                    let action = match key.code {
                        _ if key.is_ctrl_c() => return Ok(()),
                        KeyCode::Char('q') if plain => return Ok(()),
                        KeyCode::Esc => return Ok(()),
                        KeyCode::Right => Some(Action::Next),
                        KeyCode::Char(' ') if plain => Some(Action::Next),
                        KeyCode::Left => Some(Action::Prev),
                        _ => None,
                    };
                    if let Some(action) = action {
                        if demo.apply(action) {
                            renderer.set_title(demo.title())?;
                        }
                        dirty = true;
                    }
                }
                Event::Resize(resize) => {
                    size = (resize.width, resize.height);
                    renderer.resize(u32::from(resize.width), u32::from(resize.height))?;
                    dirty = true;
                }
                _ => {}
            }
        }
    }
}

/// Collects what a [`Terminal`] writes, so the headless run reports the exact
/// bytes [`Terminal::set_title`] produces and checks the panel's copy of its
/// rules, [`title_sequence`], against them.
#[derive(Clone, Default)]
struct Capture(Rc<RefCell<Vec<u8>>>);

impl Capture {
    /// Remove and return the bytes written since the last call.
    fn take(&self) -> io::Result<Vec<u8>> {
        self.0
            .try_borrow_mut()
            .map(|mut bytes| std::mem::take(&mut *bytes))
            .map_err(|_| io::Error::other("capture buffer in use"))
    }
}

impl Write for Capture {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .try_borrow_mut()
            .map_err(|_| io::Error::other("capture buffer in use"))?
            .extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One step of the fixed headless script.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Time since start, in milliseconds, for upstream's timed changes.
    Tick(u64),
    Key(Action),
    Resize(u32, u32),
    /// Start again from the first sample with both timed changes pending, as
    /// a new run of the example does.
    Restart,
}

/// The fixed headless script: upstream's timed sequence, every selection
/// key including the wrap past the last sample and Left at the first, a tick
/// after the timers are spent, a second run in which a key before 2 seconds
/// cancels the timed changes, and resizes to two small terminals and back.
const fn headless_script(width: u32, height: u32) -> [(&'static str, Step); 17] {
    [
        ("tick 1999 ms", Step::Tick(1999)),
        ("tick 2000 ms", Step::Tick(2000)),
        ("tick 4000 ms", Step::Tick(4000)),
        ("right", Step::Key(Action::Next)),
        ("space", Step::Key(Action::Next)),
        ("left", Step::Key(Action::Prev)),
        ("right", Step::Key(Action::Next)),
        ("right past the last sample", Step::Key(Action::Next)),
        ("left at the first sample", Step::Key(Action::Prev)),
        ("tick 6000 ms", Step::Tick(6000)),
        ("restart", Step::Restart),
        ("tick 1000 ms", Step::Tick(1000)),
        ("left at 1000 ms", Step::Key(Action::Prev)),
        ("tick 4000 ms", Step::Tick(4000)),
        ("resize 40x10", Step::Resize(40, 10)),
        ("resize 30x6", Step::Resize(30, 6)),
        ("resize back", Step::Resize(width, height)),
    ]
}

/// Read one row of drawn cells back as text, without trailing blanks.
fn row_text(buffer: &OptimizedBuffer, row: u32) -> String {
    let mut out = String::with_capacity(buffer.width() as usize);
    for x in 0..buffer.width() {
        let ch = buffer
            .get(x, row)
            .and_then(|cell| cell.content.as_char())
            .unwrap_or(' ');
        out.push(ch);
    }
    out.trim_end().to_string()
}

/// The title read back from the drawn cells: the rows of upstream's first
/// paragraph, joined at the wrap points, after "Current terminal title: ".
/// Also returns how many rows that paragraph fills.
fn shown_title(buffer: &OptimizedBuffer) -> (String, usize) {
    let mut words = Vec::new();
    for row in u32::from(MARGIN)..buffer.height() {
        let text = row_text(buffer, row);
        if text.trim().is_empty() {
            break;
        }
        words.push(text.trim().to_string());
    }
    let joined = words.join(" ");
    let shown = joined
        .strip_prefix(TITLE_PREFIX)
        .map_or_else(String::new, ToString::to_string);
    (shown, words.len())
}

/// One line of headless evidence. `wrote` is what [`Terminal::set_title`]
/// wrote during the step; `title` is the title the terminal now holds, and
/// `agree` says whether the drawn text shows exactly that title.
fn describe_step(
    label: &str,
    demo: &TitleDemo,
    size: (u32, u32),
    wrote: &[u8],
    title: &str,
) -> String {
    let mut frame = OptimizedBuffer::new(size.0, size.1);
    render_scene(&mut frame, demo);
    let (shown, shown_rows) = shown_title(&frame);
    let wrote = if wrote.is_empty() {
        "nothing".to_string()
    } else {
        escape_controls(&String::from_utf8_lossy(wrote))
    };
    format!(
        "{label}: size={}x{} sample={}/{} pending={} wrote={wrote} title={title:?} shown={shown:?} shown_rows={shown_rows} agree={}",
        size.0,
        size.1,
        demo.sample + 1,
        SAMPLES.len(),
        demo.pending(),
        shown == title,
    )
}

/// The title carried by one OSC 0 sequence written by [`Terminal::set_title`].
fn osc_payload(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.strip_prefix("\x1b]0;")
        .and_then(|rest| rest.strip_suffix("\x1b\\"))
        .map_or_else(|| escape_controls(&text), ToString::to_string)
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // The library's own title writer, aimed at memory: nothing reaches
    // stdout, and the report shows the bytes a real terminal would receive.
    let capture = Capture::default();
    let mut terminal = Terminal::new(capture.clone());

    // One entry per sample, in the bytes `Terminal::set_title` writes.
    let mut title_entries = Vec::with_capacity(SAMPLES.len());
    for title in SAMPLES {
        terminal.set_title(title)?;
        let bytes = capture.take()?;
        let matches_panel = String::from_utf8_lossy(&bytes) == title_sequence(title);
        title_entries.push(format!(
            "{} | {} | {} bytes | panel shows the same bytes: {matches_panel}",
            escape_controls(title),
            escape_controls(&String::from_utf8_lossy(&bytes)),
            bytes.len(),
        ));
    }

    let mut demo = TitleDemo::new();
    let mut size = (width, height);
    terminal.set_title(demo.title())?;
    let wrote = capture.take()?;
    let mut title = osc_payload(&wrote);
    let mut steps = vec![describe_step("start", &demo, size, &wrote, &title)];

    for (label, step) in headless_script(width, height) {
        let changed = match step {
            Step::Tick(elapsed_ms) => demo.tick(elapsed_ms),
            Step::Key(action) => demo.apply(action),
            Step::Resize(new_width, new_height) => {
                size = (new_width, new_height);
                false
            }
            // A new run writes its first title even when it is unchanged.
            Step::Restart => {
                demo = TitleDemo::new();
                true
            }
        };
        if changed {
            terminal.set_title(demo.title())?;
        }
        let wrote = capture.take()?;
        if !wrote.is_empty() {
            title = osc_payload(&wrote);
        }
        steps.push(describe_step(label, &demo, size, &wrote, &title));
    }

    // Quitting clears the title, as upstream's terminal reset does.
    terminal.set_title("")?;
    let wrote = capture.take()?;
    steps.push(format!(
        "quit: wrote={} title={:?}",
        escape_controls(&String::from_utf8_lossy(&wrote)),
        osc_payload(&wrote),
    ));
    drop(terminal);

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, &demo);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    // Every row that holds text, with its row number.
    let sample_rows: Vec<String> = (0..height)
        .filter_map(|row| {
            let text = row_text(&buffer, row);
            (!text.is_empty()).then(|| format!("{row:02} {text}"))
        })
        .collect();

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"title_entries\": {},\n  \"steps\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&title_entries),
            json_string_array(&steps),
            non_space_cells,
            json_string_array(&sample_rows),
        );
    }

    Ok(())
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
            ch if ch.is_control() => escaped.push_str(&format!("\\u{:04x}", u32::from(ch))),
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

//! Example 06: Opacity
//!
//! Port of upstream `packages/examples/src/opacity-example.ts` (anomalyco/opentui
//! pin `da5507e1`). Four double-bordered boxes overlap at opacity 1.0, 0.8, 0.5
//! and 0.3, and a nested box draws a 0.5 child inside a 0.7 parent, for an
//! effective 0.35. Each box pushes its opacity before it draws its fill, border
//! and labels and pops it afterwards, as upstream's renderable tree does, so the
//! scope covers the box and its children and ends before the next box draws.
//!
//! Controls, as upstream: 1-4 toggle a box between 1.0 and 0.3 (any value other
//! than 1.0 becomes 1.0), A starts or stops the animation, Ctrl+C exits. While
//! the animation runs, every 50 ms the phase grows by 0.05 and box `i` takes
//! opacity `0.3 + 0.7 * |sin(phase + 0.5 * i)|`.

use cellblit as opentui;
use opentui::buffer::BoxStyle;
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyEventType};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const HELP_TEXT: &str = "06_opacity - imported opacity demo

USAGE:
    06_opacity [OPTIONS]

CONTROLS:
    1-4                     Toggle a box between opacity 1.0 and 0.3
    A                       Start or stop the opacity animation
    Ctrl+C                  Exit

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --headless-keys <KEYS>  Apply these key presses before the first headless frame
    --max-frames <N>        Limit headless frames; each frame after the first
                            advances one 50 ms animation tick (default: 1)
";

const BACKGROUND: Rgba = Rgba::from_rgb_hex(0x1A1A2E);
const HEADER_BG: Rgba = Rgba::from_rgb_hex(0x16213E);
const HEADER_FG: Rgba = Rgba::from_rgb_hex(0xE94560);
const BORDER: Rgba = Rgba::WHITE;
const LABEL_FG: Rgba = Rgba::WHITE;
const BOX_COLORS: [Rgba; 4] = [
    Rgba::from_rgb_hex(0xE94560),
    Rgba::from_rgb_hex(0x0F3460),
    Rgba::from_rgb_hex(0x533483),
    Rgba::from_rgb_hex(0x16A085),
];
const BOX_LABELS: [&str; 4] = ["Box 1", "Box 2", "Box 3", "Box 4"];
const INITIAL_OPACITY: [f64; 4] = [1.0, 0.8, 0.5, 0.3];
const NESTED_BG: Rgba = Rgba::from_rgb_hex(0xE94560);
const CHILD_BG: Rgba = Rgba::from_rgb_hex(0x0F3460);
const EFFECTIVE_FG: Rgba = Rgba::from_rgb_hex(0xFFCC00);
const PARENT_OPACITY: f32 = 0.7;
const CHILD_OPACITY: f32 = 0.5;

const HEADER_IDLE: &str = "OPACITY DEMO | 1-4: Toggle opacity | A: Animate | Ctrl+C: Exit";
const HEADER_ANIMATING: &str = "OPACITY DEMO | Animating... | A: Stop | Ctrl+C: Exit";

// Upstream layout, in cells: a 3-row header, then a container whose absolute
// children are placed from its top-left corner (padding does not apply to them).
const HEADER_HEIGHT: i32 = 3;
const CONTAINER_TOP: i32 = HEADER_HEIGHT;
const BOX_WIDTH: i32 = 20;
const BOX_HEIGHT: i32 = 8;
const NESTED_WIDTH: i32 = 35;
const NESTED_HEIGHT: i32 = 10;
const NESTED_RIGHT: i32 = 5;
const CHILD_HEIGHT: i32 = 5;

const TICK: Duration = Duration::from_millis(50);
const IDLE_WAIT: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    headless_keys: String,
    max_frames: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            headless_keys: String::new(),
            max_frames: None,
        }
    }
}

/// The demo's mutable state: one opacity per box and, while the animation
/// runs, its phase.
#[derive(Clone, Debug)]
struct DemoState {
    opacity: [f64; 4],
    phase: Option<f64>,
}

impl DemoState {
    const fn new() -> Self {
        Self {
            opacity: INITIAL_OPACITY,
            phase: None,
        }
    }

    const fn is_animating(&self) -> bool {
        self.phase.is_some()
    }

    const fn header(&self) -> &'static str {
        if self.is_animating() {
            HEADER_ANIMATING
        } else {
            HEADER_IDLE
        }
    }

    /// Apply one key press. Returns true when the press started or stopped
    /// the animation, so the caller can restart its tick clock.
    fn press(&mut self, key: char) -> bool {
        match key {
            '1'..='4' => {
                let index = usize::from(key as u8 - b'1');
                if let Some(value) = self.opacity.get_mut(index) {
                    // Opacity is clamped to 1.0, so `>=` is upstream's `=== 1.0`.
                    *value = if *value >= 1.0 { 0.3 } else { 1.0 };
                }
                false
            }
            'a' | 'A' => {
                // Upstream restarts the phase at 0 each time the animation starts.
                self.phase = if self.is_animating() { None } else { Some(0.0) };
                true
            }
            _ => false,
        }
    }

    /// Advance the animation by one 50 ms tick; does nothing while it is stopped.
    #[allow(
        clippy::suboptimal_flops,
        reason = "upstream evaluates the unfused expression in JavaScript; mul_add rounds differently"
    )]
    fn tick(&mut self) {
        let Some(phase) = self.phase.as_mut() else {
            return;
        };
        *phase += 0.05;
        let phase = *phase;
        for (index, value) in self.opacity.iter_mut().enumerate() {
            *value = 0.3 + 0.7 * (phase + index as f64 * 0.5).sin().abs();
        }
    }
}

/// A rectangle in cells. Its origin may lie left of or above the screen, as
/// upstream's layout allows.
#[derive(Clone, Copy, Debug)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

const fn box_area(index: usize) -> Area {
    let i = index as i32;
    Area {
        x: 10 + 8 * i,
        y: CONTAINER_TOP + 5 + 2 * i,
        w: BOX_WIDTH,
        h: BOX_HEIGHT,
    }
}

/// The nested parent is anchored 5 cells from the right edge, so on a
/// terminal narrower than 40 columns it starts left of column 0.
const fn nested_area(width: u32) -> Area {
    Area {
        x: width as i32 - NESTED_RIGHT - NESTED_WIDTH,
        y: CONTAINER_TOP + 5,
        w: NESTED_WIDTH,
        h: NESTED_HEIGHT,
    }
}

/// The child sits inside the parent's border and 1-cell padding, below the
/// one-line parent label, and stretches to the parent's content width.
const fn child_area(parent: Area) -> Area {
    Area {
        x: parent.x + 2,
        y: parent.y + 3,
        w: parent.w - 4,
        h: CHILD_HEIGHT,
    }
}

/// Width of a label in cells. Every label in this demo is ASCII.
fn text_width(text: &str) -> i32 {
    i32::try_from(text.len()).unwrap_or(i32::MAX)
}

/// First row of two centered lines inside a bordered area. Upstream's layout
/// rounds a text position down, so an odd remainder puts the extra row below.
const fn two_line_top(area: Area) -> i32 {
    area.y + 1 + (area.h - 2 - 2) / 2
}

/// Column of `text` centered in the inner width of a bordered area, rounded
/// down as upstream rounds a text node's position.
fn centered_x(area: Area, text: &str) -> i32 {
    area.x + 1 + (area.w - 2 - text_width(text)).max(0) / 2
}

/// First line of `text` under greedy word wrap at `width` columns, upstream's
/// default text wrapping. The line keeps the space it broke after; a word
/// longer than the line is cut at the width.
fn first_wrapped_line(text: &str, width: usize) -> &str {
    if text.len() <= width {
        return text;
    }
    let cut = text.get(..width).unwrap_or(text);
    if text.as_bytes().get(width) == Some(&b' ') {
        return cut;
    }
    cut.rfind(' ')
        .and_then(|space| cut.get(..=space))
        .unwrap_or(cut)
}

/// Column where the header text starts: the first wrapped line, centered in
/// the header's inner width. Below 64 columns the text wraps, and only its
/// first line fits the 1-row header.
fn header_text(width: u32, text: &str) -> (i32, &str) {
    let inner = (width as i32 - 2).max(0);
    let line = first_wrapped_line(text, inner as usize);
    (1 + (inner - text_width(line)).max(0) / 2, line)
}

/// Draw a bordered, filled box the way upstream's `drawBox` does: the inner
/// area is filled with `bg`, each border cell carries a white glyph from
/// `glyphs` over the same `bg`, and a side that lies off screen is not drawn.
/// Every cell goes through the buffer's alpha blending, so the current opacity
/// scope applies to fill and border alike. The library's `draw_box` takes
/// unsigned coordinates, and the nested box can start left of column 0, so the
/// sides are clipped here.
fn draw_panel(buffer: &mut OptimizedBuffer, area: Area, glyphs: fn(Style) -> BoxStyle, bg: Rgba) {
    let frame = glyphs(Style::fg(BORDER).with_bg(bg));
    let right = area.x + area.w - 1;
    let bottom = area.y + area.h - 1;
    let x0 = area.x.max(0);
    let y0 = area.y.max(0);
    let x1 = right.min(buffer.width() as i32 - 1);
    let y1 = bottom.min(buffer.height() as i32 - 1);
    if area.w <= 0 || area.h <= 0 || x0 > x1 || y0 > y1 {
        return;
    }
    let at_left = x0 == area.x;
    let at_right = x1 == right;
    let at_top = y0 == area.y;
    let at_bottom = y1 == bottom;

    let inner_x0 = x0 + i32::from(at_left);
    let inner_y0 = y0 + i32::from(at_top);
    let inner_x1 = x1 - i32::from(at_right);
    let inner_y1 = y1 - i32::from(at_bottom);
    if inner_x0 <= inner_x1 && inner_y0 <= inner_y1 {
        buffer.fill_rect(
            inner_x0 as u32,
            inner_y0 as u32,
            (inner_x1 - inner_x0 + 1) as u32,
            (inner_y1 - inner_y0 + 1) as u32,
            bg,
        );
    }

    let style = frame.style;
    for (row, visible, left, right_corner) in [
        (y0, at_top, frame.top_left, frame.top_right),
        (y1, at_bottom, frame.bottom_left, frame.bottom_right),
    ] {
        if !visible {
            continue;
        }
        for x in x0..=x1 {
            let glyph = if x == x0 && at_left {
                left
            } else if x == x1 && at_right {
                right_corner
            } else {
                frame.horizontal
            };
            buffer.set_blended(x as u32, row as u32, Cell::new(glyph, style));
        }
    }
    for (column, visible) in [(x0, at_left), (x1, at_right)] {
        if !visible {
            continue;
        }
        for y in inner_y0..=inner_y1 {
            buffer.set_blended(column as u32, y as u32, Cell::new(frame.vertical, style));
        }
    }
}

/// Draw `text` with a transparent background from a column that may be left
/// of the screen, dropping the cells that fall off it.
fn draw_label(buffer: &mut OptimizedBuffer, x: i32, y: i32, text: &str, fg: Rgba) {
    if y < 0 || y >= buffer.height() as i32 {
        return;
    }
    let skip = usize::try_from(x.saturating_neg()).unwrap_or(0);
    let Some(visible) = text.get(skip..) else {
        return;
    };
    if !visible.is_empty() {
        buffer.draw_text(x.max(0) as u32, y as u32, visible, Style::fg(fg));
    }
}

fn draw_header(buffer: &mut OptimizedBuffer, text: &str) {
    let width = buffer.width();
    let area = Area {
        x: 0,
        y: 0,
        w: width as i32,
        h: HEADER_HEIGHT,
    };
    draw_panel(buffer, area, BoxStyle::single, HEADER_BG);
    let (x, line) = header_text(width, text);
    draw_label(buffer, x, 1, line, HEADER_FG);
}

fn draw_opacity_box(
    buffer: &mut OptimizedBuffer,
    index: usize,
    color: Rgba,
    label: &str,
    opacity: f64,
) {
    let area = box_area(index);
    let opacity_label = format!("Opacity: {opacity:.1}");
    let top = two_line_top(area);
    buffer.push_opacity(opacity as f32);
    draw_panel(buffer, area, BoxStyle::double, color);
    draw_label(buffer, centered_x(area, label), top, label, LABEL_FG);
    draw_label(
        buffer,
        centered_x(area, &opacity_label),
        top + 1,
        &opacity_label,
        LABEL_FG,
    );
    buffer.pop_opacity();
}

fn draw_nested(buffer: &mut OptimizedBuffer) {
    let parent = nested_area(buffer.width());
    buffer.push_opacity(PARENT_OPACITY);
    draw_panel(buffer, parent, BoxStyle::single, NESTED_BG);
    // Inside the border and the 1-cell padding.
    draw_label(
        buffer,
        parent.x + 2,
        parent.y + 2,
        "Parent: 0.7 opacity",
        LABEL_FG,
    );

    let child = child_area(parent);
    let top = two_line_top(child);
    buffer.push_opacity(CHILD_OPACITY);
    draw_panel(buffer, child, BoxStyle::single, CHILD_BG);
    let child_label = "Child: 0.5 opacity";
    let effective_label = "Effective: 0.35";
    draw_label(
        buffer,
        centered_x(child, child_label),
        top,
        child_label,
        LABEL_FG,
    );
    draw_label(
        buffer,
        centered_x(child, effective_label),
        top + 1,
        effective_label,
        EFFECTIVE_FG,
    );
    buffer.pop_opacity();
    buffer.pop_opacity();
}

/// Draw one frame in upstream's composition order: background, header, the
/// four boxes in order, then the nested pair on top.
fn render_scene(buffer: &mut OptimizedBuffer, state: &DemoState) {
    buffer.clear(BACKGROUND);
    draw_header(buffer, state.header());
    for (index, ((color, label), opacity)) in BOX_COLORS
        .iter()
        .zip(BOX_LABELS)
        .zip(state.opacity)
        .enumerate()
    {
        draw_opacity_box(buffer, index, *color, label, opacity);
    }
    draw_nested(buffer);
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
            "--headless-keys" => {
                config.headless_keys = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --headless-keys",
                    )
                })?;
            }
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
    Ok((
        w.parse::<u16>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?
            .max(1),
        h.parse::<u16>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?
            .max(1),
    ))
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        return run_headless(&config);
    }
    run_interactive()
}

/// Reads stdin on its own thread so the animation can tick every 50 ms while
/// no key is pressed. The raw-mode read returns empty every 100 ms, which is
/// when the thread checks whether it should stop.
struct InputReader {
    chunks: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl InputReader {
    fn spawn() -> Self {
        let (sender, chunks) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut stdin = io::stdin();
            let mut buf = [0u8; 64];
            while !stop_flag.load(Ordering::Relaxed) {
                match stdin.read(&mut buf) {
                    Ok(0) => {}
                    Ok(n) => {
                        if sender.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(err)
                        if matches!(
                            err.kind(),
                            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                        ) => {}
                    Err(_) => break,
                }
            }
        });
        Self {
            chunks,
            stop,
            thread,
        }
    }

    fn finish(self) {
        self.stop.store(true, Ordering::Relaxed);
        drop(self.chunks);
        // A reader that panicked has nothing left to release.
        let _ = self.thread.join();
    }
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    renderer.set_background(BACKGROUND);
    let _raw_guard = enable_raw_mode()?;
    let reader = InputReader::spawn();
    let result = drive(&mut renderer, &reader.chunks, (term_w, term_h));
    reader.finish();
    result
}

/// Redraw, wait for a key or the next animation tick, apply it, repeat until
/// Ctrl+C. Terminal probe replies are taken out of the input before the parser
/// sees them (upstream anomalyco/opentui #1034).
fn drive(
    renderer: &mut Renderer,
    chunks: &Receiver<Vec<u8>>,
    mut terminal: (u16, u16),
) -> io::Result<()> {
    let mut parser = InputParser::new();
    let mut input = InputBuffer::new();
    let mut state = DemoState::new();
    let mut next_tick: Option<Instant> = None;
    loop {
        // Upstream lays the scene out again when the terminal is resized.
        if let Ok(size) = terminal_size()
            && size != terminal
        {
            terminal = size;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
        }
        render_scene(renderer.buffer(), &state);
        renderer.present()?;

        let wait = next_tick.map_or(IDLE_WAIT, |due| {
            due.saturating_duration_since(Instant::now())
        });
        let bytes = match chunks.recv_timeout(wait) {
            Ok(chunk) => renderer.ingest(&chunk),
            // A timeout releases bytes held mid-sequence, so a lone ESC still parses.
            Err(RecvTimeoutError::Timeout) => renderer.ingest(&[]),
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        for event in input.feed(&bytes, &mut parser) {
            let Event::Key(key) = event else {
                continue;
            };
            if key.event_type == KeyEventType::Release {
                continue;
            }
            if key.is_ctrl_c() {
                return Ok(());
            }
            if let KeyCode::Char(ch) = key.code
                && state.press(ch)
            {
                next_tick = state.is_animating().then(|| Instant::now() + TICK);
            }
        }

        // One tick per elapsed interval, as `setInterval(..., 50)`; a late
        // tick does not queue the ones it missed.
        if let Some(due) = next_tick {
            let now = Instant::now();
            if now >= due {
                state.tick();
                let next = due + TICK;
                next_tick = Some(if next > now { next } else { now + TICK });
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (w, h) = config.headless_size;
    let width = u32::from(w);
    let height = u32::from(h);
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut state = DemoState::new();
    for key in config.headless_keys.chars() {
        state.press(key);
    }
    let frames = config.max_frames.unwrap_or(1).max(1);
    for frame in 0..frames {
        if frame > 0 {
            state.tick();
        }
        render_scene(&mut buffer, &state);
    }

    let (header_x, _) = header_text(width, state.header());
    let nested = nested_area(width);
    let points = [
        ("background", 0, 5),
        ("header-border", 0, 0),
        ("header-text", header_x, 1),
        ("box1-border", 10, 8),
        ("box1-fill", 11, 9),
        ("box2-border-over-box1", 18, 10),
        ("box1-glyph-under-box2", 19, 11),
        ("box3-border", 26, 12),
        ("box4-border", 34, 14),
        ("box2-border-under-box4", 36, 17),
        ("nested-border", nested.x, nested.y),
        ("parent-label", nested.x + 2, nested.y + 2),
        ("child-border", nested.x + 2, nested.y + 3),
        ("effective-label", nested.x + 10, nested.y + 5),
    ];
    let layered_samples = points
        .iter()
        .filter_map(|(name, x, y)| {
            let cell = buffer.get(u32::try_from(*x).ok()?, u32::try_from(*y).ok()?)?;
            Some(format!(
                "{name} {x},{y}:{}|fg={}|bg={}",
                cell.content.as_char().unwrap_or(' '),
                cell.fg,
                cell.bg
            ))
        })
        .collect::<Vec<_>>();
    let sample_rows = sample_rows(&buffer, &[1, 8, 11, 13, 17, 21]);
    let opacity_values = state
        .opacity
        .iter()
        .map(|value| format!("{value:.1}"))
        .collect::<Vec<_>>();
    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {},\n    \"headless_keys\": \"{}\"\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"header\": \"{}\",\n  \"animating\": {},\n  \"opacity_values\": {},\n  \"opacity_after_scene\": {},\n  \"layered_samples\": {},\n  \"sample_rows\": {},\n  \"non_space_cells\": {}\n}}",
            frames,
            escape_json(&config.headless_keys),
            width,
            height,
            frames,
            escape_json(state.header()),
            state.is_animating(),
            json_string_array(&opacity_values),
            buffer.current_opacity(),
            json_string_array(&layered_samples),
            json_string_array(&sample_rows),
            non_space_cells(&buffer)
        );
    }
    Ok(())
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

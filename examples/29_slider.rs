//! Demo 29: Slider Demo — Horizontal and Vertical Sliders
//!
//! Port of upstream `slider-demo.ts` (anomalyco/opentui da5507e1,
//! `packages/examples/src/slider-demo.ts`) together with the drawing and mouse
//! rules of its `SliderRenderable` (`packages/core/src/renderables/Slider.ts`).
//! Seven sliders keep the upstream ranges, start values, sizes, and colours:
//! H1, H2, and the animated H3 run horizontally; V1, V2, V3, and the animated
//! VA run vertically. The thumb is drawn in half cells, so its length follows
//! each slider's `viewPortSize` and its edges move by half a cell.
//!
//! Upstream controls: a mouse press on a track moves the thumb there, a press
//! on the thumb grabs it, dragging moves it, and the release sets the final
//! value; `R` resets every slider; Ctrl+C quits. Upstream `1`-`7` call
//! `focus()` on sliders that are not focusable, so on screen they change
//! nothing there.
//!
//! Local controls, not in upstream: `1`-`7` choose the slider that Left and
//! Right step by its `viewPortSize`, and `q` or Esc quits. A third
//! instruction line, above upstream's two, names them.
//!
//! The layout uses upstream's fixed box sizes, which need 47 rows here (46
//! upstream). On a shorter terminal the slider area is clipped above the
//! instruction lines rather than squeezed.
//!
//! Headless (`--headless`): renders `--max-frames` frames with the
//! animation clock at 33 ms per frame, then replays a fixed list of keys and
//! mouse events through the interactive handler and reports, for each step,
//! every slider value and the cells that changed.
//!
//! Run with: cargo run --example `29_slider`

// Values follow upstream's JavaScript arithmetic, which rounds `a + b * c`
// twice; `mul_add` rounds once and could move a value label.
#![allow(clippy::suboptimal_flops)]

use Orientation::{Horizontal, Vertical};
use cellblit as opentui;
use opentui::buffer::ClipRect;
use opentui::cell::CellContent;
use opentui::input::{
    Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType, MouseButton, MouseEvent,
    MouseEventKind,
};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::unicode::display_width;
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::time::Instant;
use support::{Config, json_string_array, parse_args, row_text};

mod support;

const HELP_TEXT: &str = "29_slider - horizontal/vertical slider demo (upstream slider-demo.ts)

USAGE:
    29_slider [OPTIONS]

KEYS:
    mouse                   Press, drag, and release on a slider
    r                       Reset all sliders
    1-7                     Choose the slider that Left/Right step (local)
    Left/Right              Step the chosen slider (local)
    q, Esc, Ctrl+C          Quit (q and Esc are local)

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

const BACKGROUND: u32 = 0x1a1b26;
const PANEL: u32 = 0x24283b;
const TRACK: u32 = 0x414868;
const INSTRUCTIONS: u32 = 0x2a2b3a;
const MUTED: u32 = 0x565f89;
const TEXT: u32 = 0xc0caf5;
const ACCENT: u32 = 0x7aa2f7;

/// Rows of the instruction box: the local key line and upstream's two lines.
const INSTRUCTION_ROWS: u32 = 3;

/// Headless animation clock step, about one frame at upstream's 30 fps.
const FRAME_MS: f64 = 33.0;

/// Indices into [`SLIDERS`] of the two sliders the frame callback moves.
const H3: usize = 2;
const VA: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Orientation {
    Horizontal,
    Vertical,
}

/// One upstream slider: its `SliderRenderable` options and its labels.
struct SliderSpec {
    name: &'static str,
    /// Text after a horizontal name, or the line under a vertical name.
    note: &'static str,
    orientation: Orientation,
    min: f64,
    max: f64,
    initial: f64,
    view_port: f64,
    color: u32,
    /// Digits after the point in the value label (upstream `toFixed`).
    decimals: usize,
}

/// The upstream sliders, in the order [`Layout`] places them.
#[rustfmt::skip]
const SLIDERS: [SliderSpec; 7] = [
    SliderSpec { name: "H1", note: "- 1h×100w (0-50)", orientation: Horizontal,
        min: 0.0, max: 50.0, initial: 25.0, view_port: 1.0, color: 0xe0af68, decimals: 1 },
    SliderSpec { name: "H2", note: "- 5h×100w (0-200)", orientation: Horizontal,
        min: 0.0, max: 200.0, initial: 100.0, view_port: 50.0, color: 0xbb9af7, decimals: 1 },
    SliderSpec { name: "H3", note: "- 1h×80w (animated, sub-cell rendering)",
        orientation: Horizontal,
        min: 0.0, max: 50.0, initial: 25.0, view_port: 0.1, color: 0xff6b6b, decimals: 2 },
    SliderSpec { name: "V1", note: "1w", orientation: Vertical,
        min: -10.0, max: 10.0, initial: 0.0, view_port: 1.0, color: 0xf7768e, decimals: 1 },
    SliderSpec { name: "V2", note: "3w", orientation: Vertical,
        min: -50.0, max: 50.0, initial: 0.0, view_port: 5.0, color: 0xff9e64, decimals: 1 },
    SliderSpec { name: "V3", note: "5w", orientation: Vertical,
        min: 0.0, max: 100.0, initial: 50.0, view_port: 10.0, color: 0x73daca, decimals: 1 },
    SliderSpec { name: "VA", note: "2w", orientation: Vertical,
        min: 0.0, max: 100.0, initial: 50.0, view_port: 0.2, color: 0xff6b6b, decimals: 2 },
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    const fn contains(self, x: u32, y: u32) -> bool {
        x >= self.x && x - self.x < self.w && y >= self.y && y - self.y < self.h
    }
}

/// Upstream's flex layout at full size, as fixed rectangles.
struct Layout {
    width: u32,
    /// First row of the instruction box; the slider area is clipped above it.
    instructions_y: u32,
    /// The box behind each slider, by [`SLIDERS`] index.
    panels: [Rect; 7],
    /// Each slider track, by [`SLIDERS`] index.
    tracks: [Rect; 7],
}

impl Layout {
    fn new(width: u32, height: u32) -> Self {
        let mut panels = [Rect::default(); 7];
        let mut tracks = [Rect::default(); 7];

        // Slider area padding 2; each horizontal box has padding 1 around a
        // name row, a value row, and the track, then one blank row.
        let panel_w = width.saturating_sub(4);
        let track_w = panel_w.saturating_sub(2);
        let mut y = 2;
        for (index, track_h) in [(0, 1), (1, 5), (H3, 1)] {
            panels[index] = Rect::new(2, y, panel_w, track_h + 4);
            tracks[index] = Rect::new(3, y + 3, track_w, track_h);
            y += track_h + 5;
        }

        // The vertical row is 17 rows high with padding 1. Each box has
        // padding 1, a value row at its foot, and its name column and track
        // aligned to its right edge; one blank column separates the boxes.
        let box_y = y + 1;
        let box_h = 15;
        let mut x = 3;
        for (index, box_w, track_w, track_h) in [
            (3, 8, 1, 12),
            (4, 10, 3, 12),
            (5, 12, 5, 12),
            (VA, 10, 2, 10),
        ] {
            panels[index] = Rect::new(x, box_y, box_w, box_h);
            tracks[index] = Rect::new(x + box_w - 1 - track_w, box_y + 1, track_w, track_h);
            x += box_w + 1;
        }

        Self {
            width,
            instructions_y: height.saturating_sub(INSTRUCTION_ROWS),
            panels,
            tracks,
        }
    }

    /// The slider whose visible track covers a cell (upstream hit grid).
    fn slider_at(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.width || y >= self.instructions_y {
            return None;
        }
        self.tracks.iter().position(|track| track.contains(x, y))
    }
}

/// Track length in cells along the slider's axis.
fn axis_len(spec: &SliderSpec, rect: Rect) -> i64 {
    i64::from(match spec.orientation {
        Horizontal => rect.w,
        Vertical => rect.h,
    })
}

/// A cell's position along the slider's axis, relative to the track start.
fn axis_offset(spec: &SliderSpec, rect: Rect, x: u32, y: u32) -> i64 {
    match spec.orientation {
        Horizontal => i64::from(x) - i64::from(rect.x),
        Vertical => i64::from(y) - i64::from(rect.y),
    }
}

/// Upstream `getVirtualThumbSize`: thumb length in half cells.
fn virtual_thumb_size(spec: &SliderSpec, rect: Rect) -> i64 {
    let track = axis_len(spec, rect) * 2;
    let range = spec.max - spec.min;
    if range <= 0.0 {
        return track;
    }
    let view_port = spec.view_port.max(1.0);
    let calculated = (track as f64 * (view_port / (range + view_port))).floor() as i64;
    calculated.min(track).max(1)
}

/// Upstream `getVirtualThumbStart`: thumb start in half cells.
fn virtual_thumb_start(spec: &SliderSpec, value: f64, rect: Rect) -> i64 {
    let range = spec.max - spec.min;
    if range <= 0.0 {
        return 0;
    }
    let free = axis_len(spec, rect) * 2 - virtual_thumb_size(spec, rect);
    js_round((value - spec.min) / range * free as f64)
}

/// JavaScript `Math.round`: a half rounds toward positive infinity.
fn js_round(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

/// First and last cell the thumb touches, along the axis (upstream
/// `getThumbRect` before its one-cell minimum).
fn thumb_cells(spec: &SliderSpec, value: f64, rect: Rect) -> (i64, i64) {
    let start = virtual_thumb_start(spec, value, rect);
    let end = start + virtual_thumb_size(spec, rect);
    (start.div_euclid(2), (end + 1).div_euclid(2) - 1)
}

/// Upstream `calculateDragOffsetVirtual`: where the pointer holds the thumb,
/// in half cells from the thumb start.
fn drag_offset(spec: &SliderSpec, value: f64, rect: Rect, offset: i64) -> i64 {
    let pointer = (offset * 2).min(axis_len(spec, rect) * 2).max(0);
    (pointer - virtual_thumb_start(spec, value, rect))
        .min(virtual_thumb_size(spec, rect))
        .max(0)
}

/// Upstream `updateValueFromMouseDirect`: the value under the pointer.
fn value_at_pointer(spec: &SliderSpec, rect: Rect, offset: i64) -> f64 {
    let track = axis_len(spec, rect);
    let ratio = if track == 0 {
        0.0
    } else {
        offset.min(track).max(0) as f64 / track as f64
    };
    spec.min + ratio * (spec.max - spec.min)
}

/// Upstream `updateValueFromMouseWithOffset`: the value that puts the held
/// point of the thumb under the pointer.
fn value_from_drag(spec: &SliderSpec, rect: Rect, offset: i64, grab: i64) -> f64 {
    let track = axis_len(spec, rect);
    let pointer = offset.min(track).max(0) * 2;
    let max_start = (track * 2 - virtual_thumb_size(spec, rect)).max(0);
    let start = (pointer - grab).min(max_start).max(0);
    let ratio = if max_start == 0 {
        0.0
    } else {
        start as f64 / max_start as f64
    };
    spec.min + ratio * (spec.max - spec.min)
}

/// JavaScript `Number.prototype.toFixed`: an exact tie rounds away from zero,
/// where Rust's `{:.N}` rounds it to even.
fn to_fixed(value: f64, decimals: usize) -> String {
    let sign = if value < 0.0 { "-" } else { "" };
    let magnitude = value.abs();
    // Sixty digits print every value this demo shows exactly.
    let exact = format!("{magnitude:.60}");
    let tail = exact
        .split_once('.')
        .and_then(|(_, fraction)| fraction.get(decimals..))
        .unwrap_or("");
    let tie = tail.starts_with('5') && tail.bytes().skip(1).all(|digit| digit == b'0');
    let rounded = if tie {
        let half = 0.5 / 10f64.powi(i32::try_from(decimals).unwrap_or(0));
        magnitude + half
    } else {
        magnitude
    };
    format!("{sign}{rounded:.decimals$}")
}

/// Whether the event loop keeps running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

/// Slider values plus the local keyboard choice and the active mouse grab.
#[derive(Clone, Debug)]
struct Demo {
    values: [f64; 7],
    /// Slider that Left and Right step (local).
    selected: usize,
    /// Slider that took the last press and its grab point in half cells
    /// (upstream `isDragging` and `dragOffsetVirtual`).
    grab: Option<(usize, i64)>,
}

impl Demo {
    fn new() -> Self {
        Self {
            values: SLIDERS.map(|spec| spec.initial),
            selected: 0,
            grab: None,
        }
    }

    /// Upstream `value` setter: clamp into the slider's range.
    const fn set(&mut self, index: usize, value: f64) {
        let spec = &SLIDERS[index];
        self.values[index] = spec.min.max(spec.max.min(value));
    }

    /// Upstream frame callback: H3 follows a sine and VA a cosine of the
    /// elapsed milliseconds, each across its full range.
    fn animate(&mut self, elapsed_ms: f64) {
        self.set(H3, 25.0 + (elapsed_ms * 0.002).sin() * 25.0);
        self.set(VA, 50.0 + (elapsed_ms * 0.0015).cos() * 50.0);
    }

    fn handle(&mut self, event: &Event, layout: &Layout) -> Flow {
        match event {
            Event::Key(key) if key.event_type != KeyEventType::Release => {
                if key.is_ctrl_c() {
                    return Flow::Quit;
                }
                match key.code {
                    KeyCode::Char('q' | 'Q') | KeyCode::Esc => return Flow::Quit,
                    // Upstream `resetSliders`.
                    KeyCode::Char('r' | 'R') => self.values = SLIDERS.map(|spec| spec.initial),
                    KeyCode::Char(digit @ '1'..='7') => {
                        self.selected = usize::from(digit as u8 - b'1');
                    }
                    KeyCode::Left => self.step(-1.0),
                    KeyCode::Right => self.step(1.0),
                    _ => {}
                }
            }
            Event::Mouse(mouse) => self.pointer(mouse, layout),
            _ => {}
        }
        Flow::Continue
    }

    fn step(&mut self, direction: f64) {
        let index = self.selected;
        let value = self.values[index] + direction * SLIDERS[index].view_port;
        self.set(index, value);
    }

    /// Upstream `setupMouseHandling`, with the renderer holding the pointer on
    /// the pressed slider until the release.
    fn pointer(&mut self, mouse: &MouseEvent, layout: &Layout) {
        match mouse.kind {
            MouseEventKind::Press => {
                let Some(index) = layout.slider_at(mouse.x, mouse.y) else {
                    return;
                };
                let (spec, rect) = (&SLIDERS[index], layout.tracks[index]);
                let offset = axis_offset(spec, rect, mouse.x, mouse.y);
                let (first, last) = thumb_cells(spec, self.values[index], rect);
                if offset < first || offset > last.max(first) {
                    self.set(index, value_at_pointer(spec, rect, offset));
                }
                let grab = drag_offset(spec, self.values[index], rect, offset);
                self.grab = Some((index, grab));
            }
            MouseEventKind::Move if mouse.button != MouseButton::None => {
                if let Some((index, grab)) = self.grab {
                    self.drag_to(index, grab, mouse, layout);
                }
            }
            MouseEventKind::Release => {
                if let Some((index, grab)) = self.grab.take() {
                    self.drag_to(index, grab, mouse, layout);
                }
            }
            _ => {}
        }
    }

    fn drag_to(&mut self, index: usize, grab: i64, mouse: &MouseEvent, layout: &Layout) {
        let (spec, rect) = (&SLIDERS[index], layout.tracks[index]);
        let offset = axis_offset(spec, rect, mouse.x, mouse.y);
        self.set(index, value_from_drag(spec, rect, offset, grab));
    }

    fn label(&self, index: usize) -> String {
        to_fixed(self.values[index], SLIDERS[index].decimals)
    }

    /// Every slider value as `NAME=label`.
    fn values_text(&self) -> String {
        SLIDERS
            .iter()
            .enumerate()
            .map(|(index, spec)| format!("{}={}", spec.name, self.label(index)))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

const fn color(hex: u32) -> Style {
    Style::fg(Rgba::from_rgb_hex(hex))
}

const fn bold(hex: u32) -> Style {
    color(hex).with_bold()
}

fn fill(buffer: &mut OptimizedBuffer, rect: Rect, hex: u32) {
    buffer.fill_rect(rect.x, rect.y, rect.w, rect.h, Rgba::from_rgb_hex(hex));
}

/// Draw styled words left to right with one unstyled space between them, as
/// upstream's `t` template text does.
fn draw_words(buffer: &mut OptimizedBuffer, x: u32, y: u32, words: &[(&str, Style)]) {
    let mut column = x;
    for (index, (text, style)) in words.iter().enumerate() {
        if index > 0 {
            buffer.draw_text(column, y, " ", Style::default());
            column = column.saturating_add(1);
        }
        buffer.draw_text(column, y, text, *style);
        let width = u32::try_from(display_width(text)).unwrap_or(u32::MAX);
        column = column.saturating_add(width);
    }
}

/// Upstream `renderHorizontal` and `renderVertical`: fill the track, then
/// draw the thumb with full and half blocks.
fn draw_slider(buffer: &mut OptimizedBuffer, spec: &SliderSpec, value: f64, rect: Rect) {
    let track = Rgba::from_rgb_hex(TRACK);
    buffer.fill_rect(rect.x, rect.y, rect.w, rect.h, track);

    let start = virtual_thumb_start(spec, value, rect);
    let end = start + virtual_thumb_size(spec, rect);
    let (first, last) = thumb_cells(spec, value, rect);
    let style = color(spec.color).with_bg(track);
    for cell in first.max(0)..=last.min(axis_len(spec, rect) - 1) {
        let cell_start = cell * 2;
        let covered_from = start.max(cell_start);
        let coverage = end.min(cell_start + 2) - covered_from;
        let at_cell_start = covered_from == cell_start;
        let offset = u32::try_from(cell).unwrap_or(0);
        match spec.orientation {
            Horizontal => {
                let glyph = match (coverage >= 2, at_cell_start) {
                    (true, _) => "█",
                    (false, true) => "▌",
                    (false, false) => "▐",
                };
                for row in 0..rect.h {
                    buffer.draw_text(rect.x + offset, rect.y + row, glyph, style);
                }
            }
            Vertical => {
                let glyph = match (coverage >= 2, coverage > 0, at_cell_start) {
                    (true, _, _) => "█",
                    (false, true, true) => "▀",
                    (false, true, false) => "▄",
                    (false, false, _) => " ",
                };
                for column in 0..rect.w {
                    buffer.draw_text(rect.x + column, rect.y + offset, glyph, style);
                }
            }
        }
    }
}

fn render(buffer: &mut OptimizedBuffer, layout: &Layout, demo: &Demo) {
    buffer.clear(Rgba::from_rgb_hex(BACKGROUND));

    buffer.push_scissor(ClipRect::new(0, 0, layout.width, layout.instructions_y));
    for (index, spec) in SLIDERS.iter().enumerate() {
        let panel = layout.panels[index];
        let track = layout.tracks[index];
        fill(buffer, panel, PANEL);
        let value = demo.label(index);
        match spec.orientation {
            Horizontal => {
                let (x, y) = (panel.x + 1, panel.y + 1);
                let name_line = [(spec.name, bold(spec.color)), (spec.note, color(MUTED))];
                draw_words(buffer, x, y, &name_line);
                let value_line = [
                    ("Value:", bold(spec.color)),
                    (value.as_str(), Style::default()),
                ];
                draw_words(buffer, x, y + 1, &value_line);
            }
            Vertical => {
                let x = track.x.saturating_sub(3);
                buffer.draw_text(x, track.y, spec.name, bold(spec.color));
                buffer.draw_text(x, track.y + 1, spec.note, color(MUTED));
                let width = u32::try_from(display_width(&value)).unwrap_or(0);
                let right = panel.x + panel.w - 1;
                let row = panel.y + panel.h - 2;
                buffer.draw_text(right.saturating_sub(width), row, &value, bold(spec.color));
            }
        }
        draw_slider(buffer, spec, demo.values[index], track);
    }
    buffer.pop_scissor();

    let y = layout.instructions_y;
    let instructions = Rect::new(0, y, layout.width, INSTRUCTION_ROWS);
    fill(buffer, instructions, INSTRUCTIONS);
    let step = format!("Step {}", SLIDERS[demo.selected].name);
    let local = [
        ("Local keys:", bold(ACCENT)),
        ("←/→", bold(0x00ff00)),
        (step.as_str(), color(TEXT)),
        ("(1-7 choose)", color(MUTED)),
        ("|", color(MUTED)),
        ("Q", bold(0xffaa00)),
        ("Quit", color(TEXT)),
    ];
    draw_words(buffer, 1, y, &local);
    let controls = [
        ("Slider Demo", bold(ACCENT)),
        ("-", color(MUTED)),
        ("Mouse", bold(0xffff00)),
        ("Click & drag on sliders", color(TEXT)),
        ("|", color(MUTED)),
        ("R", bold(0xffaa00)),
        ("Reset all", color(TEXT)),
        ("|", color(MUTED)),
        ("1-7", bold(0x00ff00)),
        ("Focus sliders", color(TEXT)),
    ];
    draw_words(buffer, 1, y + 1, &controls);
    let features = [
        ("Features:", bold(ACCENT)),
        (
            "Different ranges, step sizes, orientations & dimensions (1-5 height/width)",
            color(TEXT),
        ),
    ];
    draw_words(buffer, 1, y + 2, &features);
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1), HELP_TEXT)?;

    if config.headless {
        return run_headless(&config);
    }

    run_interactive()
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 256];
    let mut demo = Demo::new();
    let started = Instant::now();

    loop {
        // Follow terminal resizes; the layout is rebuilt from the size below.
        if let Ok((w, h)) = terminal_size() {
            let size = (u32::from(w), u32::from(h));
            if size != renderer.size() {
                renderer.resize(size.0, size.1)?;
            }
        }
        let (width, height) = renderer.size();
        let layout = Layout::new(width, height);
        demo.animate(started.elapsed().as_secs_f64() * 1000.0);
        render(renderer.buffer(), &layout, &demo);
        renderer.present()?;

        // A zero-length read is the raw-mode timeout (100 ms), which also
        // paces the animation. Terminal probe replies are taken out before
        // the parser sees them (upstream anomalyco/opentui #1034); on a
        // timeout the bytes held mid-sequence are released, and a second,
        // empty feed turns a lone ESC into the Escape key.
        let n = stdin.read(&mut buf)?;
        let input = renderer.ingest(&buf[..n]);
        let mut events = input_buffer.feed(&input, &mut parser);
        if n == 0 {
            events.extend(input_buffer.feed(&[], &mut parser));
        }
        for event in &events {
            if demo.handle(event, &layout) == Flow::Quit {
                return Ok(());
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.size();
    let frames = config.frames();

    let layout = Layout::new(width, height);
    let mut demo = Demo::new();
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut elapsed_ms = 0.0;
    for frame in 0..frames {
        elapsed_ms = frame as f64 * FRAME_MS;
        demo.animate(elapsed_ms);
        render(&mut buffer, &layout, &demo);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows: Vec<String> = [3, 4, 5, 10, 13, 19, 21, 26, 31, 38]
        .into_iter()
        .filter(|row| *row < layout.instructions_y)
        .chain(layout.instructions_y..height)
        .filter(|row| *row < buffer.height())
        .map(|row| row_text(&buffer, row))
        .collect();
    let sliders: Vec<String> = (0..SLIDERS.len())
        .map(|index| slider_summary(&demo, &layout, index))
        .collect();
    let script = replay_script(&mut demo, &layout, &buffer);

    if config.headless_dump_json {
        let (sliders, rows) = (json_string_array(&sliders), json_string_array(&sample_rows));
        let script = json_string_array(&script);
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"animation_ms\": \"{elapsed_ms}\",\n  \"sliders\": {sliders},\n  \"non_space_cells\": {non_space_cells},\n  \"sample_rows\": {rows},\n  \"script\": {script}\n}}"
        );
    }

    Ok(())
}

/// One slider's range, value label, track, thumb cells, and visible rows.
fn slider_summary(demo: &Demo, layout: &Layout, index: usize) -> String {
    let (spec, track, label) = (&SLIDERS[index], layout.tracks[index], demo.label(index));
    let (name, min, max) = (spec.name, spec.min, spec.max);
    let (first, last) = thumb_cells(spec, demo.values[index], track);
    let Rect { x, y, w, h } = track;
    let visible_rows = (y + h).min(layout.instructions_y).saturating_sub(y);
    format!(
        "{name} {min}..{max} value={label} track={x},{y} {w}x{h} thumb_cells={first}..{last} visible_rows={visible_rows}"
    )
}

/// Replay keys and mouse events through [`Demo::handle`], rendering after
/// each step, and report every value and the cells the step changed.
fn replay_script(demo: &mut Demo, layout: &Layout, start: &OptimizedBuffer) -> Vec<String> {
    use MouseEventKind::{Move, Press, Release};
    let keys = |label: &str, code, count| {
        let events = vec![Event::Key(KeyEvent::key(code)); count];
        (label.to_string(), events)
    };
    let mouse = |label: &str, kinds: &[MouseEventKind], x: u32, y: u32| {
        let event = |kind| Event::Mouse(MouseEvent::new(x, y, MouseButton::Left, kind));
        let events: Vec<Event> = kinds.iter().copied().map(event).collect();
        (format!("{label} {x},{y}"), events)
    };

    let h2 = layout.tracks[1];
    let h2_row = h2.y + h2.h / 2;
    let h2_right = h2.x + h2.w * 3 / 4;
    let h2_left = h2.x + h2.w / 4;
    let v3 = layout.tracks[5];
    let v3_col = v3.x + v3.w / 2;
    let v3_low = v3.y + v3.h - 1;

    let script = vec![
        keys("4", KeyCode::Char('4'), 1),
        keys("Left x25", KeyCode::Left, 25),
        keys("Right x25", KeyCode::Right, 25),
        keys("1", KeyCode::Char('1'), 1),
        keys("Right x60", KeyCode::Right, 60),
        keys("Left x60", KeyCode::Left, 60),
        mouse("press", &[Press], h2_right, h2_row),
        mouse("drag", &[Move], h2_left, h2_row),
        mouse("release", &[Release], h2_left, h2_row),
        mouse("click", &[Press, Release], v3_col, v3_low),
        mouse("click", &[Press, Release], 0, 0),
        keys("r", KeyCode::Char('r'), 1),
    ];

    let mut before = start.clone();
    let mut after = start.clone();
    let mut steps = Vec::with_capacity(script.len());
    for (label, events) in script {
        for event in &events {
            demo.handle(event, layout);
        }
        render(&mut after, layout, demo);
        steps.push(format!(
            "{label}: selected={} {} changed={}",
            SLIDERS[demo.selected].name,
            demo.values_text(),
            changed_cells(&before, &after),
        ));
        std::mem::swap(&mut before, &mut after);
    }
    steps
}

/// Count and bounding box of the cells that differ between two frames.
fn changed_cells(before: &OptimizedBuffer, after: &OptimizedBuffer) -> String {
    let mut count = 0usize;
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for (x, y, cell) in after.iter_cells() {
        if before.get(x, y) == Some(cell) {
            continue;
        }
        count += 1;
        bounds = Some(bounds.map_or((x, y, x, y), |(x0, y0, x1, y1)| {
            (x0.min(x), y0.min(y), x1.max(x), y1.max(y))
        }));
    }
    bounds.map_or_else(
        || "none".to_string(),
        |(x0, y0, x1, y1)| format!("{count} in {x0},{y0}..{x1},{y1}"),
    )
}

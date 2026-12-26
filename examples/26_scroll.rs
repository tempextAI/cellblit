//! Demo 26: Scroll Example — bounded viewport over clipped content
//!
//! Follows the keyboard contract of upstream `scroll-example.ts` on the
//! primitive renderer. A bordered scroll box fills the terminal above a
//! two-line instructions box. `ScrollView` owns the offset, and every control
//! clamps it to `0..=max_offset()`. Content rows are drawn at full length
//! under a scissor set to the viewport, so nothing reaches the border, the
//! scrollbar, or the instructions.
//!
//! Controls, as upstream's scroll bar handles them: Up/Down (or k/j) move a
//! fifth of the viewport, Page Up/Page Down half of it, and Home/End go to
//! either end. The mouse wheel moves one row while the pointer is over the box. V
//! toggles the vertical scrollbar, which otherwise shows only while the
//! content overflows. N appends a content row. q, Esc or Ctrl+C quits. The
//! viewport follows the terminal size.
//!
//! Run with: cargo run --example `26_scroll`

use cellblit as opentui;
use opentui::buffer::{BoxStyle, ClipRect};
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, MouseEvent, MouseEventKind};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Rect, Renderer, Rgba, ScrollView, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "26_scroll - scrollable viewport demo

USAGE:
    26_scroll [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Content rows present at startup.
const INITIAL_ROWS: u32 = 60;
/// Height of the instructions box below the scroll box.
const INSTRUCTION_ROWS: u32 = 2;
/// Column where the row text starts, after the right-aligned row number.
const TEXT_COLUMN: u32 = 5;

// Colors from the upstream demo.
const SCREEN_BG: u32 = 0x1A1B26;
const ROOT_BG: u32 = 0x24283B;
const FOCUSED_BORDER: u32 = 0x00AAFF;
const CONTENT_BG: u32 = 0x16161E;
const TRACK_BG: u32 = 0x414868;
const TRACK_FG: u32 = 0x7AA2F7;
const INSTRUCTIONS_BG: u32 = 0x2A2B3A;
const MUTED_FG: u32 = 0x565F89;
const TEXT_FG: u32 = 0xC0CAF5;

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

/// One input the demo responds to. Interactive input and the headless script
/// both go through [`ScrollDemo::apply`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    WheelUp { x: u32, y: u32 },
    WheelDown { x: u32, y: u32 },
    ToggleVertical,
    AddRow,
    Resize { width: u32, height: u32 },
}

/// Screen size, content length, scrollbar setting, and the scroll state.
#[derive(Clone, Copy, Debug)]
struct ScrollDemo {
    width: u32,
    height: u32,
    rows: u32,
    /// `None` shows the vertical scrollbar only while the content overflows.
    /// V sets it, and upstream keeps a manual setting from then on.
    vertical_override: Option<bool>,
    view: ScrollView,
}

impl ScrollDemo {
    fn new(width: u32, height: u32) -> Self {
        let mut demo = Self {
            width,
            height,
            rows: INITIAL_ROWS,
            vertical_override: None,
            view: ScrollView::new(Rect::new(0, 0, 0, 0), INITIAL_ROWS),
        };
        demo.relayout();
        demo
    }

    /// The scroll box: everything above the instructions box.
    const fn box_rect(&self) -> Rect {
        Rect::new(
            0,
            0,
            self.width,
            self.height.saturating_sub(INSTRUCTION_ROWS),
        )
    }

    /// The area inside the border, shared by the viewport and the scrollbar.
    const fn inner_rect(&self) -> Rect {
        let outer = self.box_rect();
        Rect::new(
            1,
            1,
            outer.width.saturating_sub(2),
            outer.height.saturating_sub(2),
        )
    }

    fn vertical_shown(&self) -> bool {
        let overflows = self.rows > self.inner_rect().height;
        self.vertical_override.unwrap_or(overflows)
    }

    /// The scrollbar column, when the scrollbar is shown and has room.
    fn scrollbar_rect(&self) -> Option<Rect> {
        let inner = self.inner_rect();
        if !self.vertical_shown() || inner.width == 0 || inner.height == 0 {
            return None;
        }
        Some(Rect::new(
            inner.x + inner.width - 1,
            inner.y,
            1,
            inner.height,
        ))
    }

    /// The viewport: the inner area less the scrollbar column.
    fn viewport_rect(&self) -> Rect {
        let inner = self.inner_rect();
        let bar = u32::from(self.scrollbar_rect().is_some());
        Rect::new(inner.x, inner.y, inner.width - bar, inner.height)
    }

    /// Recompute the viewport. `ScrollView` clamps the offset again, so a
    /// taller viewport or shorter content can only lower it.
    fn relayout(&mut self) {
        self.view.set_content_height(self.rows);
        self.view.set_viewport(self.viewport_rect());
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Up => scroll_viewport_fraction(&mut self.view, -1, 5),
            Action::Down => scroll_viewport_fraction(&mut self.view, 1, 5),
            Action::PageUp => scroll_viewport_fraction(&mut self.view, -1, 2),
            Action::PageDown => scroll_viewport_fraction(&mut self.view, 1, 2),
            Action::Home => self.view.scroll_to_top(),
            Action::End => self.view.scroll_to_bottom(),
            Action::WheelUp { x, y } => {
                if self.over_box(x, y) {
                    self.view.scroll_by(-1);
                }
            }
            Action::WheelDown { x, y } => {
                if self.over_box(x, y) {
                    self.view.scroll_by(1);
                }
            }
            Action::ToggleVertical => {
                self.vertical_override = Some(!self.vertical_shown());
                self.relayout();
            }
            Action::AddRow => {
                self.rows = self.rows.saturating_add(1);
                self.relayout();
            }
            Action::Resize { width, height } => {
                self.width = width;
                self.height = height;
                self.relayout();
            }
        }
    }

    /// Upstream sends wheel events to the box under the pointer, border and
    /// scrollbar included.
    const fn over_box(&self, x: u32, y: u32) -> bool {
        let outer = self.box_rect();
        x < outer.width && y < outer.height
    }

    /// The thumb as `(offset, length)` within the track. Upstream fills the
    /// whole track when the bar is forced on over content that fits.
    fn thumb(&self, track_height: u32) -> (u32, u32) {
        self.view
            .scrollbar_thumb(track_height)
            .unwrap_or((0, track_height))
    }
}

/// Upstream `ScrollBar.scrollBy(fraction, "viewport")`: move by
/// `numerator / denominator` of the viewport height, clamp to the scroll
/// range, and round half up as `Math.round` does. With the doubled
/// denominator the rounding is exact in integers.
fn scroll_viewport_fraction(view: &mut ScrollView, numerator: i64, denominator: i64) {
    let position = i64::from(view.scroll_offset());
    let viewport = i64::from(view.body_height());
    let doubled = 2 * denominator;
    let target = (doubled * position + 2 * numerator * viewport + denominator).div_euclid(doubled);
    let target = target.clamp(0, i64::from(view.max_offset()));
    view.set_offset(u32::try_from(target).unwrap_or(0));
}

const fn key_action(code: KeyCode) -> Option<Action> {
    match code {
        KeyCode::Up | KeyCode::Char('k' | 'K') => Some(Action::Up),
        KeyCode::Down | KeyCode::Char('j' | 'J') => Some(Action::Down),
        KeyCode::PageUp => Some(Action::PageUp),
        KeyCode::PageDown => Some(Action::PageDown),
        KeyCode::Home => Some(Action::Home),
        KeyCode::End => Some(Action::End),
        KeyCode::Char('v' | 'V') => Some(Action::ToggleVertical),
        KeyCode::Char('n' | 'N') => Some(Action::AddRow),
        _ => None,
    }
}

const fn mouse_action(mouse: &MouseEvent) -> Option<Action> {
    // Shift turns the wheel horizontal upstream, and this content has no
    // horizontal range, so those events do nothing.
    if mouse.shift {
        return None;
    }
    match mouse.kind {
        MouseEventKind::ScrollUp => Some(Action::WheelUp {
            x: mouse.x,
            y: mouse.y,
        }),
        MouseEventKind::ScrollDown => Some(Action::WheelDown {
            x: mouse.x,
            y: mouse.y,
        }),
        _ => None,
    }
}

fn clip_rect(rect: Rect) -> ClipRect {
    ClipRect::new(
        i32::try_from(rect.x).unwrap_or(i32::MAX),
        i32::try_from(rect.y).unwrap_or(i32::MAX),
        rect.width,
        rect.height,
    )
}

/// Draw everything except the content rows: the box, its border, the
/// viewport background, the scrollbar, and the instructions.
fn render_chrome(buffer: &mut OptimizedBuffer, demo: &ScrollDemo) {
    buffer.clear(Rgba::from_rgb_hex(SCREEN_BG));

    let outer = demo.box_rect();
    buffer.fill_rect(0, 0, outer.width, outer.height, Rgba::from_rgb_hex(ROOT_BG));
    if outer.width >= 2 && outer.height >= 2 {
        let border =
            Style::fg(Rgba::from_rgb_hex(FOCUSED_BORDER)).with_bg(Rgba::from_rgb_hex(ROOT_BG));
        buffer.draw_box(0, 0, outer.width, outer.height, BoxStyle::single(border));
    }

    let viewport = demo.viewport_rect();
    buffer.fill_rect(
        viewport.x,
        viewport.y,
        viewport.width,
        viewport.height,
        Rgba::from_rgb_hex(CONTENT_BG),
    );

    if let Some(track) = demo.scrollbar_rect() {
        buffer.fill_rect(
            track.x,
            track.y,
            1,
            track.height,
            Rgba::from_rgb_hex(TRACK_BG),
        );
        let (offset, length) = demo.thumb(track.height);
        let thumb = Style::fg(Rgba::from_rgb_hex(TRACK_FG)).with_bg(Rgba::from_rgb_hex(TRACK_BG));
        for row in offset..offset + length {
            buffer.draw_text(track.x, track.y + row, "█", thumb);
        }
    }

    let top = demo.height.saturating_sub(INSTRUCTION_ROWS);
    buffer.fill_rect(
        0,
        top,
        demo.width,
        demo.height - top,
        Rgba::from_rgb_hex(INSTRUCTIONS_BG),
    );
    let lines: [&[(&str, u32, bool)]; 2] = [
        &[
            ("Controls:", 0x7AA2F7, true),
            ("↑/↓ PgUp/PgDn Home/End", TEXT_FG, false),
            ("|", MUTED_FG, false),
            ("N", 0xF7768E, true),
            ("Add row", TEXT_FG, false),
            ("|", MUTED_FG, false),
            ("Q", 0x9ECE6A, true),
            ("Quit", TEXT_FG, false),
        ],
        &[
            ("Scrollbars:", 0x7AA2F7, true),
            ("V", 0xE0AF68, true),
            ("Toggle vertical", TEXT_FG, false),
        ],
    ];
    for (y, segments) in (top..demo.height).zip(lines) {
        let mut x = 1;
        for &(text, color, bold) in segments {
            let mut style =
                Style::fg(Rgba::from_rgb_hex(color)).with_bg(Rgba::from_rgb_hex(INSTRUCTIONS_BG));
            if bold {
                style = style.with_bold();
            }
            buffer.draw_text(x, y, text, style);
            x += text.chars().count() as u32 + 1;
        }
    }
}

/// Draw the visible content rows at full length under a scissor set to the
/// viewport. The scissor, not this function, keeps them inside it.
fn render_content(buffer: &mut OptimizedBuffer, demo: &ScrollDemo) {
    let viewport = demo.viewport_rect();
    let number = Style::fg(Rgba::from_rgb_hex(MUTED_FG)).with_bg(Rgba::from_rgb_hex(CONTENT_BG));
    let text = Style::fg(Rgba::from_rgb_hex(TEXT_FG)).with_bg(Rgba::from_rgb_hex(CONTENT_BG));
    let (start, end) = demo.view.visible_range();

    buffer.push_scissor(clip_rect(viewport));
    for (y, row) in (viewport.y..).zip(start..end) {
        buffer.draw_text(viewport.x, y, &format!("{:>3}", row + 1), number);
        let line = format!(
            "Line {} — The quick brown fox jumps over the lazy dog",
            row + 1
        );
        buffer.draw_text(viewport.x + TEXT_COLUMN, y, &line, text);
    }
    buffer.pop_scissor();
}

fn render_frame(buffer: &mut OptimizedBuffer, demo: &ScrollDemo) {
    render_chrome(buffer, demo);
    render_content(buffer, demo);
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

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;

    if config.headless {
        return run_headless(&config);
    }

    run_interactive()
}

fn draw(renderer: &mut Renderer, demo: &ScrollDemo) -> io::Result<()> {
    render_frame(renderer.buffer(), demo);
    renderer.present()
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let mut demo = ScrollDemo::new(width, height);
    let mut size = (term_w, term_h);

    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let stdin = io::stdin();
    let mut buf = [0u8; 256];

    draw(&mut renderer, &demo)?;

    loop {
        // Few terminals report a resize in band, so poll the size on every
        // pass; the raw-mode read returns after 100 ms without input.
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            renderer.resize(u32::from(current.0), u32::from(current.1))?;
            let (width, height) = renderer.size();
            demo.apply(Action::Resize { width, height });
            draw(&mut renderer, &demo)?;
        }

        let n = stdin.lock().read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = renderer.ingest(&buf[..n]);
        // Bytes arrived but the filter kept all of them: nothing to parse yet.
        // A timeout is still fed, even when the filter released nothing. The
        // input buffer holds a lone ESC until a later empty feed confirms that
        // no sequence followed it and reports the Escape key, so skipping
        // empty timeouts would leave Esc unable to quit.
        if n > 0 && input.is_empty() {
            continue;
        }

        let mut redraw = false;
        for event in input_buffer.feed(&input, &mut parser) {
            let action = match event {
                Event::Key(key) => {
                    if key.is_ctrl_c()
                        || matches!(key.code, KeyCode::Char('q' | 'Q') | KeyCode::Esc)
                    {
                        return Ok(());
                    }
                    key_action(key.code)
                }
                Event::Mouse(mouse) => mouse_action(&mouse),
                Event::Resize(resize) => {
                    size = (resize.width, resize.height);
                    renderer.resize(u32::from(resize.width), u32::from(resize.height))?;
                    let (width, height) = renderer.size();
                    Some(Action::Resize { width, height })
                }
                _ => None,
            };
            if let Some(action) = action {
                demo.apply(action);
                redraw = true;
            }
        }
        if redraw {
            draw(&mut renderer, &demo)?;
        }
    }
}

/// The fixed headless sequence: each control at the headless size, both
/// ends, the wheel inside and outside the box, a resize to a small terminal
/// and to one tall enough for all the content, and back.
const fn headless_script(width: u32, height: u32) -> [(&'static str, Action); 21] {
    [
        ("down", Action::Down),
        ("down", Action::Down),
        ("page_down", Action::PageDown),
        ("end", Action::End),
        ("down_past_end", Action::Down),
        ("page_up", Action::PageUp),
        ("home", Action::Home),
        ("up_past_top", Action::Up),
        ("wheel_down_in_box", Action::WheelDown { x: 2, y: 2 }),
        (
            "wheel_down_on_instructions",
            Action::WheelDown {
                x: 2,
                y: height.saturating_sub(1),
            },
        ),
        ("add_row", Action::AddRow),
        ("end", Action::End),
        (
            "resize_40x10",
            Action::Resize {
                width: 40,
                height: 10,
            },
        ),
        ("page_down", Action::PageDown),
        (
            "resize_80x70",
            Action::Resize {
                width: 80,
                height: 70,
            },
        ),
        ("down_when_content_fits", Action::Down),
        ("end_when_content_fits", Action::End),
        ("toggle_vertical", Action::ToggleVertical),
        ("toggle_vertical", Action::ToggleVertical),
        ("resize_back", Action::Resize { width, height }),
        ("toggle_vertical", Action::ToggleVertical),
    ]
}

/// One line of headless evidence for the current state. `outside_clip`
/// counts cells outside the viewport that differ from a frame drawn without
/// content rows; clipping that holds keeps it at zero.
fn describe_step(label: &str, demo: &ScrollDemo) -> String {
    let viewport = demo.viewport_rect();
    let (start, end) = demo.view.visible_range();
    let visible = if start < end {
        format!("{}-{}", start + 1, end)
    } else {
        "none".to_string()
    };
    let bar = demo.scrollbar_rect().map_or_else(
        || "hidden".to_string(),
        |track| {
            let (offset, length) = demo.thumb(track.height);
            format!("{offset}+{length}/{}", track.height)
        },
    );

    let mut chrome = OptimizedBuffer::new(demo.width, demo.height);
    render_chrome(&mut chrome, demo);
    let mut frame = OptimizedBuffer::new(demo.width, demo.height);
    render_frame(&mut frame, demo);
    let outside_clip = frame
        .iter_cells()
        .filter(|&(x, y, cell)| {
            let inside = x >= viewport.x
                && x < viewport.x + viewport.width
                && y >= viewport.y
                && y < viewport.y + viewport.height;
            !inside && chrome.get(x, y) != Some(cell)
        })
        .count();

    format!(
        "{label}: size={}x{} viewport={}x{} rows={} offset={} max={} visible={visible} bar={bar} outside_clip={outside_clip}",
        demo.width,
        demo.height,
        viewport.width,
        viewport.height,
        demo.rows,
        demo.view.scroll_offset(),
        demo.view.max_offset(),
    )
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut demo = ScrollDemo::new(width, height);
    let script = headless_script(width, height);
    let mut steps = Vec::with_capacity(script.len() + 1);
    steps.push(describe_step("start", &demo));
    for (label, action) in script {
        demo.apply(action);
        steps.push(describe_step(label, &demo));
    }

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_frame(&mut buffer, &demo);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let last = height.saturating_sub(1);
    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            1,
            2,
            last.saturating_sub(2),
            last.saturating_sub(1),
            last,
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"steps\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&steps),
            non_space_cells,
            json_string_array(&sample_rows),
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
                let ch = buffer
                    .get(x, row)
                    .and_then(|cell| cell.content.as_char())
                    .unwrap_or(' ');
                out.push(ch);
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
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

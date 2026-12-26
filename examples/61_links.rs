//! Demo 61: OSC 8 Hyperlinks
//!
//! Ports the upstream `link-demo.ts`. Three rounded, semi-transparent cards on
//! a slate background carry eight hyperlinks. Each link wraps a styled run (an
//! underlined color, a bold color, or a plain color). The link ID is packed
//! into the cell attributes beside the style flags, so the derived style keeps
//! its link and the unlinked text beside it carries none. The renderer emits
//! OSC 8 only when the terminal reports hyperlink support; opening a link is
//! the terminal's job, and the demo starts no browser.
//!
//! Press `d` to toggle drag mode. While it is on, pressing a mouse button on a
//! card raises it above the others, and dragging moves it, clamped to the
//! screen. `q`, Esc, or Ctrl+C quits.
//!
//! Run with: cargo run --example `61_links`

// Terminal coordinates are bounded; drag math clamps before casting back.
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

use cellblit as opentui;
use opentui::ansi::{HYPERLINK_END, hyperlink_start};
use opentui::buffer::BoxStyle;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{MouseEventKind, enable_raw_mode, terminal_size};
use opentui::unicode::display_width;
use opentui::{LinkPool, OptimizedBuffer, Renderer, RendererOptions, Rgba, Style, TextAttributes};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "61_links - OSC 8 hyperlink demo

USAGE:
    61_links [OPTIONS]

KEYS:
    d                       Toggle drag mode; while on, drag a card with the mouse
    q, Esc, Ctrl+C          Quit

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Screen background from the upstream demo.
const BACKGROUND: Rgba = Rgba::from_rgb_hex(0x0F_172A);

/// Link labels and targets, in the order the upstream cards declare them.
const LINKS: [(&str, &str); 8] = [
    ("GitHub Repository", "https://github.com/anomalyco/opentui"),
    ("Official Website", "https://opentui.com"),
    (
        "MIT",
        "https://github.com/anomalyco/opentui/blob/main/LICENSE",
    ),
    ("Quick Start", "https://github.com/anomalyco/opentui#readme"),
    (
        "Examples",
        "https://github.com/anomalyco/opentui/tree/main/packages/examples/src",
    ),
    (
        "Known Issues",
        "https://github.com/anomalyco/opentui/issues",
    ),
    ("Twitter / X", "https://x.com/anomalyco"),
    ("Discord Community", "https://discord.gg/Fc8UPAeV"),
];

/// How a run is styled. Colors are 0xRRGGBB.
#[derive(Clone, Copy, Debug)]
enum Look {
    /// Default foreground, no attributes.
    Default,
    Fg(u32),
    Bold(u32),
    Italic(u32),
    Underline(u32),
}

impl Look {
    const fn style(self) -> Style {
        match self {
            Self::Default => Style::NONE,
            Self::Fg(rgb) => Style::fg(Rgba::from_rgb_hex(rgb)),
            Self::Bold(rgb) => Style::fg(Rgba::from_rgb_hex(rgb)).with_bold(),
            Self::Italic(rgb) => Style::fg(Rgba::from_rgb_hex(rgb)).with_italic(),
            Self::Underline(rgb) => Style::fg(Rgba::from_rgb_hex(rgb)).with_underline(),
        }
    }
}

/// One styled text run. `link` indexes `LINKS`; the run's style is derived
/// first and the link ID is added on top, as upstream `link(url)(style(..))`.
#[derive(Clone, Copy, Debug)]
struct Run {
    text: &'static str,
    look: Look,
    link: Option<usize>,
}

const fn run(text: &'static str, look: Look) -> Run {
    Run {
        text,
        look,
        link: None,
    }
}

const fn linked(index: usize, look: Look) -> Run {
    Run {
        text: LINKS[index].0,
        look,
        link: Some(index),
    }
}

/// Header origin; upstream places the header text at left 2, top 1.
const HEADER_X: u32 = 2;
const HEADER_Y: u32 = 1;

const HEADER_TITLE: &[Run] = &[run("OpenTUI Interactive Link Demo", Look::Bold(0x38_BDF8))];

/// The second header line, without the drag-mode status run that ends it.
const HEADER_HINT: &[Run] = &[
    run("Click the links to open them.", Look::Fg(0x94_A3B8)),
    run(" ", Look::Default),
    run("Press", Look::Fg(0x64_748B)),
    run(" ", Look::Default),
    run("d", Look::Bold(0xFB_BF24)),
    run(" ", Look::Default),
    run("to toggle drag mode:", Look::Fg(0x64_748B)),
    run(" ", Look::Default),
];

const DRAG_ON: Run = run("ON", Look::Fg(0x34_D399));
const DRAG_OFF: Run = run("OFF", Look::Fg(0xF8_7171));

const HEADER_NOTE: &[Run] = &[run(
    "(Terminal must support OSC 8 hyperlinks)",
    Look::Italic(0x64_748B),
)];

/// A card from the upstream demo: id, origin, size, background, and lines.
struct CardSpec {
    id: &'static str,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    bg: Rgba,
    lines: &'static [&'static [Run]],
}

const CARDS: [CardSpec; 3] = [
    CardSpec {
        id: "project-card",
        x: 5,
        y: 6,
        w: 40,
        h: 8,
        bg: Rgba::from_rgba_u8(0x1E, 0x29, 0x3B, 0xE6),
        lines: &[
            &[run("\u{2665} Project Info", Look::Bold(0xF4_72B6))],
            &[],
            &[
                run("Source:", Look::Fg(0xE2_E8F0)),
                run(" ", Look::Default),
                linked(0, Look::Underline(0x38_BDF8)),
            ],
            &[
                run("Web:", Look::Fg(0xE2_E8F0)),
                run("    ", Look::Default),
                linked(1, Look::Underline(0x34_D399)),
            ],
            &[
                run("License:", Look::Fg(0xE2_E8F0)),
                run(" ", Look::Default),
                linked(2, Look::Underline(0xFB_BF24)),
            ],
        ],
    },
    CardSpec {
        id: "docs-card",
        x: 50,
        y: 8,
        w: 35,
        h: 9,
        bg: Rgba::from_rgba_u8(0x33, 0x41, 0x55, 0xE6),
        lines: &[
            &[run("\u{1F4DA} Documentation", Look::Bold(0xA7_8BFA))],
            &[],
            &[run("Get started with:", Look::Fg(0xCB_D5E1))],
            &[
                run("\u{2022} ", Look::Default),
                linked(3, Look::Bold(0xFF_FFFF)),
            ],
            &[
                run("\u{2022} ", Look::Default),
                linked(4, Look::Fg(0xFF_FFFF)),
            ],
            &[
                run("\u{2022} ", Look::Default),
                linked(5, Look::Fg(0xFF_FFFF)),
            ],
        ],
    },
    CardSpec {
        id: "social-card",
        x: 20,
        y: 16,
        w: 30,
        h: 7,
        bg: Rgba::from_rgba_u8(0x0F, 0x76, 0x6E, 0xCC),
        lines: &[
            &[run("\u{1F44B} Connect", Look::Bold(0x2D_D4BF))],
            &[],
            &[linked(6, Look::Fg(0x60_A5FA))],
            &[linked(7, Look::Fg(0x81_8CF8))],
        ],
    },
];

/// Card text starts inside the one-cell border and one-cell padding.
const CARD_INSET: u32 = 2;

/// A run placed at a screen position.
#[derive(Clone, Copy, Debug)]
struct Placed {
    x: u32,
    y: u32,
    run: Run,
}

impl Placed {
    fn width(&self) -> u32 {
        display_width(self.run.text) as u32
    }
}

/// Lay a line of runs out left to right from `(x, y)`.
fn place_line(out: &mut Vec<Placed>, x: u32, y: u32, runs: &[Run]) {
    let mut col = x;
    for run in runs {
        let placed = Placed {
            x: col,
            y,
            run: *run,
        };
        col = col.saturating_add(placed.width());
        out.push(placed);
    }
}

/// An active drag: the card index and the pointer offset from its origin.
#[derive(Clone, Copy, Debug)]
struct Drag {
    card: usize,
    dx: i64,
    dy: i64,
}

/// Interactive state: card origins, back-to-front draw order, drag mode.
#[derive(Clone, Debug)]
struct Scene {
    origins: [(u32, u32); 3],
    order: [usize; 3],
    drag_enabled: bool,
    drag: Option<Drag>,
}

impl Scene {
    fn new() -> Self {
        Self {
            origins: CARDS.map(|card| (card.x, card.y)),
            order: [0, 1, 2],
            drag_enabled: false,
            drag: None,
        }
    }

    fn contains(&self, card: usize, x: u32, y: u32) -> bool {
        let (Some(&(cx, cy)), Some(spec)) = (self.origins.get(card), CARDS.get(card)) else {
            return false;
        };
        x >= cx && x < cx.saturating_add(spec.w) && y >= cy && y < cy.saturating_add(spec.h)
    }

    /// Upstream `d`: flip drag mode. A drag in progress ends with it.
    const fn toggle_drag(&mut self) {
        self.drag_enabled = !self.drag_enabled;
        self.drag = None;
    }

    /// Upstream `down`: in drag mode, the topmost card under the pointer
    /// starts a drag and moves to the front.
    fn press(&mut self, x: u32, y: u32) {
        if !self.drag_enabled {
            return;
        }
        let Some(pos) = self
            .order
            .iter()
            .rposition(|&card| self.contains(card, x, y))
        else {
            return;
        };
        let card = self.order[pos];
        self.order[pos..].rotate_left(1);
        let (cx, cy) = self.origins[card];
        self.drag = Some(Drag {
            card,
            dx: i64::from(x) - i64::from(cx),
            dy: i64::from(y) - i64::from(cy),
        });
    }

    /// Upstream `drag`: move the dragged card, clamped to the screen.
    fn drag_to(&mut self, x: u32, y: u32, width: u32, height: u32) {
        if !self.drag_enabled {
            return;
        }
        let Some(drag) = self.drag else {
            return;
        };
        let (Some(origin), Some(spec)) = (self.origins.get_mut(drag.card), CARDS.get(drag.card))
        else {
            return;
        };
        let max_x = i64::from(width.saturating_sub(spec.w));
        let max_y = i64::from(height.saturating_sub(spec.h));
        origin.0 = (i64::from(x) - drag.dx).clamp(0, max_x) as u32;
        origin.1 = (i64::from(y) - drag.dy).clamp(0, max_y) as u32;
    }

    /// Upstream `drag-end`.
    const fn release(&mut self) {
        self.drag = None;
    }

    /// The three header lines, ending with the current drag-mode status.
    fn header_runs(&self) -> Vec<Placed> {
        let mut out = Vec::new();
        place_line(&mut out, HEADER_X, HEADER_Y, HEADER_TITLE);
        place_line(&mut out, HEADER_X, HEADER_Y + 1, HEADER_HINT);
        let status_x = out
            .last()
            .map_or(HEADER_X, |last| last.x.saturating_add(last.width()));
        let status = if self.drag_enabled { DRAG_ON } else { DRAG_OFF };
        place_line(&mut out, status_x, HEADER_Y + 1, &[status]);
        place_line(&mut out, HEADER_X, HEADER_Y + 2, HEADER_NOTE);
        out
    }

    /// The text runs of one card at its current origin.
    fn card_runs(&self, card: usize) -> Vec<Placed> {
        let mut out = Vec::new();
        if let (Some(&(x, y)), Some(spec)) = (self.origins.get(card), CARDS.get(card)) {
            for (row, line) in spec.lines.iter().enumerate() {
                let line_y = y.saturating_add(CARD_INSET + row as u32);
                place_line(&mut out, x.saturating_add(CARD_INSET), line_y, line);
            }
        }
        out
    }

    /// Every placed run, header first, then cards back to front.
    fn all_runs(&self) -> Vec<Placed> {
        let mut out = self.header_runs();
        for &card in &self.order {
            out.extend(self.card_runs(card));
        }
        out
    }
}

/// Rewrite ESC and BEL bytes so a sequence can be shown as printable text.
fn escape_osc(seq: &str) -> String {
    let mut out = String::with_capacity(seq.len() + 8);
    for ch in seq.chars() {
        match ch {
            '\x1b' => out.push_str("\\x1b"),
            '\x07' => out.push_str("\\x07"),
            _ => out.push(ch),
        }
    }
    out
}

/// Draw placed runs. A linked run gets its pool ID on top of its derived
/// style; an unlinked run carries no link ID at all.
fn draw_runs(target: &mut OptimizedBuffer, width: u32, height: u32, runs: &[Placed], ids: &[u32]) {
    for placed in runs {
        let mut style = placed.run.look.style();
        if let Some(id) = placed.run.link.and_then(|index| ids.get(index)) {
            style = style.with_link(*id);
        }
        draw_text(
            target,
            width,
            height,
            placed.x,
            placed.y,
            placed.run.text,
            style,
        );
    }
}

/// Render the header and the cards back to front. `ids` are pool-allocated
/// link IDs in `LINKS` order.
fn render_scene(target: &mut OptimizedBuffer, width: u32, height: u32, scene: &Scene, ids: &[u32]) {
    target.clear(BACKGROUND);
    draw_runs(target, width, height, &scene.header_runs(), ids);

    let border = BoxStyle::rounded(Style::fg(Rgba::WHITE));
    for &card in &scene.order {
        let (Some(&(x, y)), Some(spec)) = (scene.origins.get(card), CARDS.get(card)) else {
            continue;
        };
        if x >= width || y >= height {
            continue;
        }
        // The translucent fill covers the border cells too, as upstream's box
        // background does; the border glyphs then blend over it.
        target.fill_rect(x, y, spec.w, spec.h, spec.bg);
        target.draw_box(x, y, spec.w, spec.h, border.clone());
        draw_runs(target, width, height, &scene.card_runs(card), ids);
    }
}

fn draw_text(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    text: &str,
    style: Style,
) {
    if y < height && x < width {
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
    let options = RendererOptions {
        enable_mouse: true,
        ..RendererOptions::default()
    };
    let mut renderer = Renderer::new_with_options(u32::from(term_w), u32::from(term_h), options)?;
    let _raw_guard = enable_raw_mode()?;

    // Register the URLs in the renderer's pool so present() emits real OSC 8
    // when the terminal supports it.
    let pool = renderer.link_pool();
    let ids = LINKS.map(|(_, url)| pool.alloc(url));

    let mut scene = Scene::new();
    let mut term_size = (term_w, term_h);
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        // Follow the terminal size so drag clamping uses the live screen.
        if let Ok(size) = terminal_size()
            && size != term_size
        {
            term_size = size;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
        }
        let (width, height) = renderer.size();
        render_scene(renderer.buffer(), width, height, &scene, &ids);
        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = if n > 0 {
            renderer.filter_input(&buf[..n])
        } else {
            renderer.take_pending_input()
        };
        if input.is_empty() {
            continue;
        }
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            match event {
                Event::Key(key) => match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    _ if key.is_ctrl_c() => return Ok(()),
                    KeyCode::Char('d' | 'D') => scene.toggle_drag(),
                    _ => {}
                },
                Event::Mouse(mouse) => match mouse.kind {
                    MouseEventKind::Press => scene.press(mouse.x, mouse.y),
                    MouseEventKind::Move => scene.drag_to(mouse.x, mouse.y, width, height),
                    MouseEventKind::Release => scene.release(),
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

/// Read one cell's link ID back as text.
fn cell_link(buffer: &OptimizedBuffer, x: u32, y: u32) -> String {
    buffer.get(x, y).map_or_else(
        || "clipped".to_string(),
        |cell| {
            cell.attributes
                .link_id()
                .map_or_else(|| "none".to_string(), |id| id.to_string())
        },
    )
}

/// Describe a placed run as drawn: link IDs at its first and last cells and
/// at the cell after it, the URL its first cell resolves to, and the derived
/// attributes on its first cell.
fn run_check(buffer: &OptimizedBuffer, pool: &LinkPool, placed: &Placed) -> String {
    let last_x = placed.x.saturating_add(placed.width().saturating_sub(1));
    let after_x = placed.x.saturating_add(placed.width());
    let first = buffer.get(placed.x, placed.y);
    let url = first
        .and_then(|cell| cell.attributes.link_id())
        .and_then(|id| pool.get(id))
        .unwrap_or("(none)");
    let attrs = first.map_or(TextAttributes::empty(), |cell| cell.attributes);
    format!(
        "text={} at={},{} first={} last={} after={} bold={} italic={} underline={} url={url}",
        placed.run.text,
        placed.x,
        placed.y,
        cell_link(buffer, placed.x, placed.y),
        cell_link(buffer, last_x, placed.y),
        cell_link(buffer, after_x, placed.y),
        attrs.contains(TextAttributes::BOLD),
        attrs.contains(TextAttributes::ITALIC),
        attrs.contains(TextAttributes::UNDERLINE),
    )
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Standalone pool mirrors what the renderer keeps internally.
    let mut pool = LinkPool::new();
    let ids = LINKS.map(|(_, url)| pool.alloc(url));

    let scene = Scene::new();
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height, &scene, &ids);
    }

    // One entry per link: pool ID, label, URL, and open-sequence length.
    let link_entries: Vec<String> = LINKS
        .iter()
        .zip(ids.iter())
        .map(|((label, url), id)| {
            format!(
                "id={id} | {label} | {url} | open_bytes={}",
                hyperlink_start(*id, url).len()
            )
        })
        .collect();

    let sequence_forms = vec![
        format!("open: {}", escape_osc(&hyperlink_start(ids[0], LINKS[0].1))),
        format!("close: {}", escape_osc(HYPERLINK_END)),
    ];

    // Read the link IDs back out of the rendered cells. Each linked run must
    // carry its own ID across the whole run on top of its derived style, and
    // the cell after it must carry none. Visible unlinked runs must carry no
    // ID either.
    let runs = scene.all_runs();
    let inheritance_checks: Vec<String> = runs
        .iter()
        .filter(|placed| placed.run.link.is_some())
        .map(|placed| run_check(&buffer, &pool, placed))
        .collect();
    let unlinked_checks: Vec<String> = runs
        .iter()
        .filter(|placed| placed.run.link.is_none() && !placed.run.text.trim().is_empty())
        .map(|placed| run_check(&buffer, &pool, placed))
        .collect();

    let box_positions: Vec<String> = scene
        .order
        .iter()
        .filter_map(|&card| {
            let spec = CARDS.get(card)?;
            let (x, y) = scene.origins.get(card)?;
            Some(format!("{} {x},{y} {}x{}", spec.id, spec.w, spec.h))
        })
        .collect();
    let drag_mode = if scene.drag_enabled { "ON" } else { "OFF" };

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[1, 2, 3, 10, 13, 20]);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"drag_mode\": \"{}\",\n  \"box_positions\": {},\n  \"link_entries\": {},\n  \"sequence_forms\": {},\n  \"inheritance_checks\": {},\n  \"unlinked_checks\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            drag_mode,
            json_string_array(&box_positions),
            json_string_array(&link_entries),
            json_string_array(&sequence_forms),
            json_string_array(&inheritance_checks),
            json_string_array(&unlinked_checks),
            non_space_cells,
            json_string_array(&sample_rows),
        );
    }

    Ok(())
}

/// Visible text of the given rows. Continuation cells behind a wide glyph
/// are skipped so the row reads as the terminal shows it.
fn sample_rows(buffer: &OptimizedBuffer, rows: &[u32]) -> Vec<String> {
    rows.iter()
        .copied()
        .filter(|row| *row < buffer.height())
        .map(|row| {
            let mut out = String::with_capacity(buffer.width() as usize);
            for x in 0..buffer.width() {
                match buffer.get(x, row) {
                    Some(cell) if cell.content.is_continuation() => {}
                    Some(cell) => out.push(cell.content.as_char().unwrap_or(' ')),
                    None => out.push(' '),
                }
            }
            out.trim_end().to_string()
        })
        .collect()
}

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

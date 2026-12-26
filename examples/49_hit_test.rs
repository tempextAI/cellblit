//! Demo 49: Hit Test + `FocusStack`
//!
//! Demonstrates the promoted [`opentui::FocusStack`] coordinating keyboard focus
//! with [`opentui::HitRegion`] rectangle dispatch. Interactive mode supports
//! Tab focus cycling, mouse click focus, and modal overlay open/close restore.
//! Headless mode emits deterministic JSON snapshot metrics for the same flow.
//!
//! Run with: cargo run --example `49_hit_test`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, FocusKeyBinding, FocusStack, InputParser, KeyCode, KeyEvent};
use opentui::terminal::{MouseButton, MouseEventKind, enable_raw_mode, terminal_size};
use opentui::{HitRegion, OptimizedBuffer, Rect, Renderer, RendererOptions, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "49_hit_test - hit-region focus routing demo

USAGE:
    49_hit_test [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

const OVERLAY_RECT: Rect = Rect::new(18, 5, 44, 10);
const FOCUS_ORDER: [FocusTarget; 3] = [
    FocusTarget::MainPanel,
    FocusTarget::Sidebar,
    FocusTarget::Footer,
];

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusTarget {
    MainPanel,
    Sidebar,
    Footer,
    Overlay,
}

impl FocusTarget {
    const fn id(self) -> u32 {
        match self {
            Self::MainPanel => 1,
            Self::Sidebar => 2,
            Self::Footer => 3,
            Self::Overlay => 99,
        }
    }

    const fn from_id(id: u32) -> Option<Self> {
        match id {
            1 => Some(Self::MainPanel),
            2 => Some(Self::Sidebar),
            3 => Some(Self::Footer),
            99 => Some(Self::Overlay),
            _ => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::MainPanel => "Main Panel",
            Self::Sidebar => "Sidebar",
            Self::Footer => "Footer",
            Self::Overlay => "Overlay",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Region {
    target: FocusTarget,
    rect: Rect,
}

#[derive(Clone, Debug)]
struct HitMetrics {
    focus_trace: Vec<String>,
    hit_tests: Vec<String>,
    key_routes: Vec<String>,
    sample_rows: Vec<String>,
    non_space_cells: usize,
}

const fn regions() -> [Region; 3] {
    [
        Region {
            target: FocusTarget::MainPanel,
            rect: Rect::new(2, 2, 48, 6),
        },
        Region {
            target: FocusTarget::Sidebar,
            rect: Rect::new(2, 10, 20, 6),
        },
        Region {
            target: FocusTarget::Footer,
            rect: Rect::new(24, 10, 38, 6),
        },
    ]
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

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let options = RendererOptions {
        enable_mouse: true,
        ..RendererOptions::default()
    };
    let mut renderer = Renderer::new_with_options(u32::from(term_w), u32::from(term_h), options)?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let mut focus = FocusStack::new();
    focus.push(FocusTarget::MainPanel);

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        let hit_regions = build_hit_regions(matches!(focus.current(), Some(FocusTarget::Overlay)));
        {
            let b = renderer.buffer();
            render_scene(b, width, height, &focus, &hit_regions);
            draw_footer(b, height);
        }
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
                    KeyCode::Tab => cycle_focus(&mut focus),
                    KeyCode::Enter | KeyCode::Char('o') => open_overlay(&mut focus),
                    KeyCode::Esc => {
                        if matches!(focus.current(), Some(FocusTarget::Overlay)) {
                            close_overlay(&mut focus);
                        } else {
                            return Ok(());
                        }
                    }
                    KeyCode::Char('q') => return Ok(()),
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                },
                Event::Mouse(mouse)
                    if mouse.kind == MouseEventKind::Press && mouse.button == MouseButton::Left =>
                {
                    if let Some(target) = hit_regions
                        .hit_test(mouse.x, mouse.y)
                        .and_then(FocusTarget::from_id)
                    {
                        if target == FocusTarget::Overlay {
                            open_overlay(&mut focus);
                        } else if !matches!(focus.current(), Some(FocusTarget::Overlay)) {
                            set_focus(&mut focus, target);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);
    let mut focus = FocusStack::new();
    focus.push(FocusTarget::MainPanel);

    let bindings = [
        FocusKeyBinding::new(
            FocusTarget::MainPanel,
            KeyEvent::key(KeyCode::Enter),
            "open_overlay",
        ),
        FocusKeyBinding::new(
            FocusTarget::Overlay,
            KeyEvent::key(KeyCode::Esc),
            "close_overlay",
        ),
    ];

    let mut focus_trace = Vec::new();
    let mut hit_tests = Vec::new();
    let mut key_routes = Vec::new();
    record_focus("initial", &focus, &mut focus_trace);

    let initial_hits = build_hit_regions(false);
    hit_tests.push(hit_summary("main@4,3", &initial_hits, 4, 3));
    key_routes.push(route_summary(
        "enter_on_main",
        focus.route_key(KeyEvent::key(KeyCode::Enter), &bindings),
    ));

    cycle_focus(&mut focus);
    record_focus("tab_sidebar", &focus, &mut focus_trace);
    cycle_focus(&mut focus);
    record_focus("tab_footer", &focus, &mut focus_trace);

    let clicked = initial_hits.hit_test(4, 3).and_then(FocusTarget::from_id);
    if let Some(target) = clicked {
        set_focus(&mut focus, target);
    }
    record_focus("click_main", &focus, &mut focus_trace);

    open_overlay(&mut focus);
    record_focus("overlay_open", &focus, &mut focus_trace);
    let overlay_hits = build_hit_regions(true);
    hit_tests.push(hit_summary("overlay@20,7", &overlay_hits, 20, 7));
    hit_tests.push(hit_summary("covered_main@20,7", &overlay_hits, 20, 7));
    key_routes.push(route_summary(
        "esc_on_overlay",
        focus.route_key(KeyEvent::key(KeyCode::Esc), &bindings),
    ));

    close_overlay(&mut focus);
    record_focus("overlay_closed", &focus, &mut focus_trace);

    let final_hits = build_hit_regions(false);
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render_scene(&mut buffer, width, height, &focus, &final_hits);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[0, 2, 10, height.saturating_sub(1)]);

    let metrics = HitMetrics {
        focus_trace,
        hit_tests,
        key_routes,
        sample_rows,
        non_space_cells,
    };

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"focus_trace\": {},\n  \"hit_tests\": {},\n  \"key_routes\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&metrics.focus_trace),
            json_string_array(&metrics.hit_tests),
            json_string_array(&metrics.key_routes),
            metrics.non_space_cells,
            json_string_array(&metrics.sample_rows),
        );
    }

    Ok(())
}

fn cycle_focus(focus: &mut FocusStack<FocusTarget>) {
    if matches!(focus.current(), Some(FocusTarget::Overlay)) {
        return;
    }
    let current = focus.current().copied().unwrap_or(FocusTarget::MainPanel);
    let idx = FOCUS_ORDER
        .iter()
        .position(|candidate| *candidate == current)
        .unwrap_or(0);
    set_focus(focus, FOCUS_ORDER[(idx + 1) % FOCUS_ORDER.len()]);
}

fn set_focus(focus: &mut FocusStack<FocusTarget>, target: FocusTarget) {
    focus.clear();
    focus.push(target);
}

fn open_overlay(focus: &mut FocusStack<FocusTarget>) {
    if !matches!(focus.current(), Some(FocusTarget::Overlay)) {
        focus.push(FocusTarget::Overlay);
    }
}

fn close_overlay(focus: &mut FocusStack<FocusTarget>) {
    if matches!(focus.current(), Some(FocusTarget::Overlay)) {
        focus.pop();
    }
}

fn build_hit_regions(overlay_open: bool) -> HitRegion {
    let mut hit_regions = HitRegion::new();
    for region in regions() {
        hit_regions.register(region.target.id(), region.rect);
    }
    if overlay_open {
        hit_regions.register(FocusTarget::Overlay.id(), OVERLAY_RECT);
    }
    hit_regions
}

fn render_scene(
    target: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    focus: &FocusStack<FocusTarget>,
    hit_regions: &HitRegion,
) {
    target.clear(Rgba::from_rgb_hex(0x0D1117));
    let current = focus.current().copied().unwrap_or(FocusTarget::MainPanel);
    let overlay_open = current == FocusTarget::Overlay;
    let title = if overlay_open {
        let restored = focus
            .previous()
            .copied()
            .unwrap_or(FocusTarget::MainPanel)
            .label();
        format!("HitRegion + FocusStack: overlay active, restore={restored}")
    } else {
        format!("HitRegion + FocusStack: focus={}", current.label())
    };
    put(
        target,
        width,
        height,
        2,
        0,
        &title,
        Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold(),
    );

    for region in regions() {
        let focused = !overlay_open && current == region.target;
        draw_region(target, width, height, region, focused);
    }

    if overlay_open {
        draw_overlay(target, width, height);
    }

    let probe = hit_regions
        .hit_test(4, 3)
        .and_then(FocusTarget::from_id)
        .map_or("none", FocusTarget::label);
    put(
        target,
        width,
        height,
        2,
        height.saturating_sub(2),
        &format!("probe(4,3)={probe}"),
        Style::fg(Rgba::from_rgb_hex(0x8B949E)),
    );
}

fn draw_region(
    target: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    region: Region,
    focused: bool,
) {
    let rect = region.rect;
    let border = if focused {
        Style::fg(Rgba::from_rgb_hex(0x58A6FF)).with_bold()
    } else {
        Style::fg(Rgba::from_rgb_hex(0x30363D))
    };
    draw_box(target, width, height, rect, border);
    let label = format!("{} id={}", region.target.label(), region.target.id());
    put(
        target,
        width,
        height,
        rect.x.saturating_add(2),
        rect.y.saturating_add(2),
        &label,
        Style::fg(Rgba::from_rgb_hex(0xC9D1D9)),
    );
    let hint = if focused { "focused" } else { "click to focus" };
    put(
        target,
        width,
        height,
        rect.x.saturating_add(2),
        rect.y.saturating_add(3),
        hint,
        Style::fg(Rgba::from_rgb_hex(0x8B949E)),
    );
}

fn draw_overlay(target: &mut OptimizedBuffer, width: u32, height: u32) {
    for dy in 0..OVERLAY_RECT.height {
        for dx in 0..OVERLAY_RECT.width {
            put(
                target,
                width,
                height,
                OVERLAY_RECT.x + dx,
                OVERLAY_RECT.y + dy,
                " ",
                Style::fg(Rgba::from_rgb_hex(0x161B22)),
            );
        }
    }
    draw_box(
        target,
        width,
        height,
        OVERLAY_RECT,
        Style::fg(Rgba::from_rgb_hex(0xE94560)).with_bold(),
    );
    put(
        target,
        width,
        height,
        OVERLAY_RECT.x + 2,
        OVERLAY_RECT.y + 2,
        "Overlay id=99 (topmost hit region)",
        Style::fg(Rgba::WHITE).with_bold(),
    );
    put(
        target,
        width,
        height,
        OVERLAY_RECT.x + 2,
        OVERLAY_RECT.y + 4,
        "Esc closes and restores previous focus",
        Style::fg(Rgba::from_rgb_hex(0x8B949E)),
    );
}

fn draw_box(target: &mut OptimizedBuffer, width: u32, height: u32, rect: Rect, style: Style) {
    if rect.is_empty() {
        return;
    }
    for dx in 0..rect.width {
        put(target, width, height, rect.x + dx, rect.y, "─", style);
        put(
            target,
            width,
            height,
            rect.x + dx,
            rect.y + rect.height.saturating_sub(1),
            "─",
            style,
        );
    }
    for dy in 0..rect.height {
        put(target, width, height, rect.x, rect.y + dy, "│", style);
        put(
            target,
            width,
            height,
            rect.x + rect.width.saturating_sub(1),
            rect.y + dy,
            "│",
            style,
        );
    }
    put(target, width, height, rect.x, rect.y, "┌", style);
    put(
        target,
        width,
        height,
        rect.x + rect.width.saturating_sub(1),
        rect.y,
        "┐",
        style,
    );
    put(
        target,
        width,
        height,
        rect.x,
        rect.y + rect.height.saturating_sub(1),
        "└",
        style,
    );
    put(
        target,
        width,
        height,
        rect.x + rect.width.saturating_sub(1),
        rect.y + rect.height.saturating_sub(1),
        "┘",
        style,
    );
}

fn draw_footer(target: &mut OptimizedBuffer, height: u32) {
    let footer_y = height.saturating_sub(1);
    target.draw_text(
        2,
        footer_y,
        "Tab focus · click region · Enter/o overlay · Esc close · q quit",
        Style::fg(Rgba::from_rgb_hex(0x8B949E)),
    );
}

fn put(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    text: &str,
    style: Style,
) {
    if x < width && y < height {
        buffer.draw_text(x, y, text, style);
    }
}

fn record_focus(label: &str, focus: &FocusStack<FocusTarget>, out: &mut Vec<String>) {
    let current = focus
        .current()
        .copied()
        .unwrap_or(FocusTarget::MainPanel)
        .label();
    let previous = focus.previous().copied().map_or("none", FocusTarget::label);
    out.push(format!(
        "{label}: current={current} previous={previous} depth={}",
        focus.len()
    ));
}

fn hit_summary(label: &str, hit_regions: &HitRegion, x: u32, y: u32) -> String {
    let hit = hit_regions
        .hit_test(x, y)
        .and_then(FocusTarget::from_id)
        .map_or("none", FocusTarget::label);
    format!("{label}: {hit}")
}

fn route_summary(label: &str, routed: Option<&&str>) -> String {
    format!("{label}: {}", routed.copied().unwrap_or("none"))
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

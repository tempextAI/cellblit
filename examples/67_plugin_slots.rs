//! Demo 67: Plugin Slots — Deterministic Plugin Contributions
//!
//! Port of the upstream `OpenTUI` `core-plugin-slots` demo. Three plugins
//! contribute cached panels to named slots (header, sidebar, footer)
//! through a `SlotRegistry`: a counter panel and an activity list derive
//! every value from a frame counter, and a deliberately broken plugin
//! feeds the error panel. Keys unregister/re-register plugins, flip the
//! ordering keys, and rebuild the cached content.
//!
//! Run with: cargo run --example `67_plugin_slots`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::plugins::{Plugin, SlotMode, SlotRegistry};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::cell::Cell;
use std::env;
use std::io::{self, Read};
use std::rc::Rc;

const HELP_TEXT: &str = "67_plugin_slots - plugin slot registry demo

USAGE:
    67_plugin_slots [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

const COUNTER_ID: &str = "counter-plugin";
const ACTIVITY_ID: &str = "activity-plugin";
const BROKEN_ID: &str = "broken-plugin";

const COUNTER_ORDER: i32 = 10;
const COUNTER_ORDER_FLIPPED: i32 = 40;
const ACTIVITY_ORDER: i32 = 20;
const BROKEN_ORDER: i32 = 30;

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

/// Slot content: a titled panel with plain text lines.
struct Panel {
    title: String,
    lines: Vec<String>,
}

/// Shared render context. All plugin values derive from `frame`, so the
/// demo is deterministic — no clocks, no randomness.
struct DemoContext {
    app_name: &'static str,
    frame: u64,
}

/// Registry plus demo bookkeeping. Whether a plugin is enabled is read
/// straight from the registry (`is_registered`), not tracked separately.
struct DemoState {
    registry: SlotRegistry<Panel, DemoContext>,
    counter_builds: Rc<Cell<u32>>,
    activity_builds: Rc<Cell<u32>>,
    order_flipped: bool,
}

impl DemoState {
    fn new() -> Self {
        let counter_builds = Rc::new(Cell::new(0));
        let activity_builds = Rc::new(Cell::new(0));
        let mut registry = SlotRegistry::new(DemoContext {
            app_name: "plugin-slots-demo",
            frame: 0,
        });
        registry
            .register(counter_plugin(&counter_builds, COUNTER_ORDER))
            .expect("fresh registry accepts the counter plugin");
        registry
            .register(activity_plugin(&activity_builds))
            .expect("fresh registry accepts the activity plugin");
        registry
            .register(broken_plugin())
            .expect("fresh registry accepts the broken plugin");
        Self {
            registry,
            counter_builds,
            activity_builds,
            order_flipped: false,
        }
    }

    const fn counter_order(&self) -> i32 {
        if self.order_flipped {
            COUNTER_ORDER_FLIPPED
        } else {
            COUNTER_ORDER
        }
    }

    fn toggle_counter(&mut self) {
        if self.registry.is_registered(COUNTER_ID) {
            self.registry.unregister(COUNTER_ID);
        } else {
            let order = self.counter_order();
            self.registry
                .register(counter_plugin(&self.counter_builds, order))
                .expect("counter id is free after unregister");
        }
    }

    fn toggle_activity(&mut self) {
        if self.registry.is_registered(ACTIVITY_ID) {
            self.registry.unregister(ACTIVITY_ID);
        } else {
            self.registry
                .register(activity_plugin(&self.activity_builds))
                .expect("activity id is free after unregister");
        }
    }

    fn toggle_broken(&mut self) {
        if self.registry.is_registered(BROKEN_ID) {
            self.registry.unregister(BROKEN_ID);
        } else {
            self.registry
                .register(broken_plugin())
                .expect("broken id is free after unregister");
        }
    }

    fn flip_order(&mut self) {
        self.order_flipped = !self.order_flipped;
        let order = self.counter_order();
        self.registry.set_order(COUNTER_ID, order);
    }
}

/// Counter plugin: a header cell and a sidebar panel, all frame-derived.
fn counter_plugin(builds: &Rc<Cell<u32>>, order: i32) -> Plugin<Panel, DemoContext> {
    let header_builds = Rc::clone(builds);
    let sidebar_builds = Rc::clone(builds);
    Plugin::new(COUNTER_ID)
        .with_order(order)
        .contribute("header", move |ctx: &DemoContext| {
            header_builds.set(header_builds.get() + 1);
            Ok(Panel {
                title: "counter".to_string(),
                lines: vec![format!("frame={}", ctx.frame)],
            })
        })
        .contribute("sidebar", move |ctx: &DemoContext| {
            sidebar_builds.set(sidebar_builds.get() + 1);
            let parity = if ctx.frame.is_multiple_of(2) {
                "even"
            } else {
                "odd"
            };
            Ok(Panel {
                title: "Counter".to_string(),
                lines: vec![
                    format!("count:  {}", ctx.frame),
                    format!("tens:   {}", ctx.frame / 10),
                    format!("parity: {parity}"),
                ],
            })
        })
}

/// Activity plugin: a pulsing header cell and a footer event list. The
/// pulse and the event ids derive from the frame counter.
fn activity_plugin(builds: &Rc<Cell<u32>>) -> Plugin<Panel, DemoContext> {
    let header_builds = Rc::clone(builds);
    let footer_builds = Rc::clone(builds);
    Plugin::new(ACTIVITY_ID)
        .with_order(ACTIVITY_ORDER)
        .contribute("header", move |ctx: &DemoContext| {
            header_builds.set(header_builds.get() + 1);
            let dots = ".".repeat((ctx.frame % 4 + 1) as usize);
            Ok(Panel {
                title: "activity".to_string(),
                lines: vec![format!("pulse{dots}")],
            })
        })
        .contribute("footer", move |ctx: &DemoContext| {
            footer_builds.set(footer_builds.get() + 1);
            let lines = (0..3u64)
                .map(|back| {
                    let event = ctx.frame.saturating_sub(back);
                    format!("event #{event}: task {} finished", event % 5)
                })
                .collect();
            Ok(Panel {
                title: "Activity log".to_string(),
                lines,
            })
        })
}

/// A plugin whose header render always fails, feeding the error panel.
fn broken_plugin() -> Plugin<Panel, DemoContext> {
    Plugin::new(BROKEN_ID)
        .with_order(BROKEN_ORDER)
        .contribute("header", |_ctx: &DemoContext| {
            Err("forced header failure".to_string())
        })
}

fn plugin_color(plugin_id: &str) -> Rgba {
    match plugin_id {
        COUNTER_ID => Rgba::from_rgb_hex(0x58A6FF),
        ACTIVITY_ID => Rgba::from_rgb_hex(0x3FB950),
        _ => Rgba::from_rgb_hex(0xC9D1D9),
    }
}

/// Draw the whole screen: slot sections in resolve order (with a visible
/// `[index plugin-id]` prefix), fallbacks for empty slots, the error panel,
/// and a status line with the deterministic build counters.
fn render_screen(buffer: &mut OptimizedBuffer, state: &mut DemoState) {
    buffer.clear(Rgba::from_rgb_hex(0x0D1117));

    let title_style = Style::fg(Rgba::from_rgb_hex(0xFFE66D)).with_bold();
    let label = Style::fg(Rgba::from_rgb_hex(0x8B949E));
    let text = Style::fg(Rgba::from_rgb_hex(0xC9D1D9));
    let dim = Style::fg(Rgba::from_rgb_hex(0x484F58));
    let error_style = Style::fg(Rgba::from_rgb_hex(0xF85149));

    let frame = state.registry.context().frame;
    let app_name = state.registry.context().app_name;
    buffer.draw_text(
        2,
        0,
        &format!("Demo 67: Plugin Slots — {app_name} · frame={frame}"),
        title_style,
    );
    buffer.draw_text(
        2,
        1,
        "1/2/3 toggle plugins · o flip order · r rebuild · space tick · c clear · q quit",
        dim,
    );

    // Header slot: one row, entries joined left to right in resolve order.
    buffer.draw_text(2, 3, "header slot (append):", label);
    let header = state.registry.resolve("header");
    if header.is_empty() {
        buffer.draw_text(4, 4, "(fallback) no header plugins", dim);
    } else {
        let mut x = 4u32;
        for (index, entry) in header.iter().enumerate() {
            let cell_text = format!(
                "[{index} {}] {}",
                entry.plugin_id,
                entry.content.lines.join(" ")
            );
            buffer.draw_text(x, 4, &cell_text, Style::fg(plugin_color(entry.plugin_id)));
            x += cell_text.chars().count() as u32 + 3;
        }
    }

    // Sidebar slot: stacked panels, replace mode (fallback only when empty).
    let mut y = 6u32;
    buffer.draw_text(2, y, "sidebar slot (replace):", label);
    y += 1;
    let sidebar = state
        .registry
        .resolve_with_mode("sidebar", SlotMode::Replace);
    if sidebar.is_empty() {
        buffer.draw_text(4, y, "(fallback) no sidebar plugins", dim);
        y += 1;
    } else {
        for (index, entry) in sidebar.iter().enumerate() {
            buffer.draw_text(
                4,
                y,
                &format!("[{index} {}] {}", entry.plugin_id, entry.content.title),
                Style::fg(plugin_color(entry.plugin_id)).with_bold(),
            );
            y += 1;
            for line in &entry.content.lines {
                buffer.draw_text(6, y, line, text);
                y += 1;
            }
        }
    }
    y += 1;

    // Footer slot: stacked panels, append mode.
    buffer.draw_text(2, y, "footer slot (append):", label);
    y += 1;
    let footer = state.registry.resolve("footer");
    if footer.is_empty() {
        buffer.draw_text(4, y, "(fallback) no footer plugins", dim);
        y += 1;
    } else {
        for (index, entry) in footer.iter().enumerate() {
            buffer.draw_text(
                4,
                y,
                &format!("[{index} {}] {}", entry.plugin_id, entry.content.title),
                Style::fg(plugin_color(entry.plugin_id)).with_bold(),
            );
            y += 1;
            for line in &entry.content.lines {
                buffer.draw_text(6, y, line, text);
                y += 1;
            }
        }
    }
    y += 1;

    // Error panel: captured plugin failures, newest first.
    buffer.draw_text(2, y, "plugin errors (c clears):", label);
    y += 1;
    let errors = state.registry.errors();
    if errors.is_empty() {
        buffer.draw_text(4, y, "(none)", dim);
    } else {
        for error in errors.iter().rev().take(4) {
            buffer.draw_text(4, y, &format!("#{} {error}", error.sequence), error_style);
            y += 1;
        }
    }

    // Status line: registered plugins and build counters. The counters only
    // grow when cached content is actually rebuilt.
    let status_y = buffer.height().saturating_sub(1);
    let status = format!(
        "plugins=[{}] · builds: counter={} activity={}",
        state.registry.plugin_ids().join(", "),
        state.counter_builds.get(),
        state.activity_builds.get(),
    );
    buffer.draw_text(2, status_y, &status, label);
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

    let mut state = DemoState::new();
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        {
            let b = renderer.buffer();
            render_screen(b, &mut state);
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
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Char('1') => state.toggle_counter(),
                    KeyCode::Char('2') => state.toggle_activity(),
                    KeyCode::Char('3') => state.toggle_broken(),
                    KeyCode::Char('o') => state.flip_order(),
                    KeyCode::Char('r') => state.registry.invalidate_all(),
                    KeyCode::Char('c') => state.registry.clear_errors(),
                    KeyCode::Char(' ') => {
                        // Advance the frame without invalidating: the title
                        // updates while cached panels stay stale until 'r'.
                        state.registry.context_mut().frame += 1;
                    }
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

/// Ids resolved for a slot, in deterministic order.
fn resolved_ids(registry: &mut SlotRegistry<Panel, DemoContext>, slot: &str) -> Vec<String> {
    registry
        .resolve(slot)
        .iter()
        .map(|entry| entry.plugin_id.to_string())
        .collect()
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut state = DemoState::new();

    // Frame loop: advance the counter, rebuild, resolve twice. The second
    // resolve must serve the cache, so the resolved ids cannot differ.
    for frame in 0..frames {
        state.registry.context_mut().frame = frame;
        state.registry.invalidate_all();
        let first = resolved_ids(&mut state.registry, "header");
        let second = resolved_ids(&mut state.registry, "header");
        assert_eq!(first, second, "cached resolve must match the first build");
    }
    let header_order = resolved_ids(&mut state.registry, "header");

    // Unregister and re-register the counter plugin: the explicit ordering
    // keys put it back in the same position despite re-registration.
    state.toggle_counter();
    let header_after_unregister = resolved_ids(&mut state.registry, "header");
    state.toggle_counter();
    let header_after_reregister = resolved_ids(&mut state.registry, "header");

    // Flip the ordering keys, record the new sequence, then flip back so
    // the final screen shows the canonical order.
    state.flip_order();
    let header_after_order_flip = resolved_ids(&mut state.registry, "header");
    state.flip_order();

    let build_counts = vec![
        format!("counter={}", state.counter_builds.get()),
        format!("activity={}", state.activity_builds.get()),
    ];
    let errors: Vec<String> = state
        .registry
        .errors()
        .iter()
        .map(|error| format!("#{} {error}", error.sequence))
        .collect();

    let mut buffer = OptimizedBuffer::new(width, height);
    render_screen(&mut buffer, &mut state);

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(
        &buffer,
        &[
            0,
            4.min(height.saturating_sub(1)),
            7.min(height.saturating_sub(1)),
            height.saturating_sub(1),
        ],
    );

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"header_order\": {},\n  \"header_after_unregister\": {},\n  \"header_after_reregister\": {},\n  \"header_after_order_flip\": {},\n  \"build_counts\": {},\n  \"errors\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            frames,
            width,
            height,
            frames,
            json_string_array(&header_order),
            json_string_array(&header_after_unregister),
            json_string_array(&header_after_reregister),
            json_string_array(&header_after_order_flip),
            json_string_array(&build_counts),
            json_string_array(&errors),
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

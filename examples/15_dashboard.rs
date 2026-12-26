//! Example 15: Multi-Panel Dashboard Layout
//!
//! Demonstrates:
//! - Split-pane layouts (horizontal and vertical)
//! - Multiple independent panels
//! - Focused panel indicator
//! - Panel resizing concepts
//! - Real-world dashboard pattern

use cellblit as opentui;
use opentui::buffer::{BoxStyle, ClipRect};
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyModifiers};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::sync::mpsc;

const BG_COLOR: &str = "#0f111a";
const BORDER_NORMAL: &str = "#555555";
const BORDER_FOCUSED: &str = "#00cec9";
const TITLE_COLOR: &str = "#74b9ff";
const LABEL_COLOR: &str = "#ffeaa7";
const INFO_COLOR: &str = "#00cec9";
const WARN_COLOR: &str = "#fdcb6e";
const ERROR_COLOR: &str = "#e74c3c";
const BAR_FILLED: &str = "#00b894";
const BAR_EMPTY: &str = "#2d3436";

const HELP_TEXT: &str = "15_dashboard - imported dashboard demo

USAGE:
    15_dashboard [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 100x30)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit frames (default interactive: unlimited, headless: 4)
    --seed <N>              Deterministic frame offset seed (default: 0)
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
    seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (100, 30),
            headless_dump_json: false,
            max_frames: None,
            seed: 0,
        }
    }
}

fn text_len_u32(text: &str) -> u32 {
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

fn u32_from_usize(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn u32_from_u64(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn center_x(width: u32, text: &str) -> u32 {
    width.saturating_sub(text_len_u32(text)) / 2
}

#[derive(Clone, Copy)]
struct Palette {
    bg: Rgba,
    border_normal: Rgba,
    border_focused: Rgba,
    title: Rgba,
    label: Rgba,
    info: Rgba,
    warn: Rgba,
    error: Rgba,
    bar_filled: Rgba,
    bar_empty: Rgba,
}

impl Palette {
    fn new() -> Self {
        Self {
            bg: Rgba::from_hex(BG_COLOR).expect("valid"),
            border_normal: Rgba::from_hex(BORDER_NORMAL).expect("valid"),
            border_focused: Rgba::from_hex(BORDER_FOCUSED).expect("valid"),
            title: Rgba::from_hex(TITLE_COLOR).expect("valid"),
            label: Rgba::from_hex(LABEL_COLOR).expect("valid"),
            info: Rgba::from_hex(INFO_COLOR).expect("valid"),
            warn: Rgba::from_hex(WARN_COLOR).expect("valid"),
            error: Rgba::from_hex(ERROR_COLOR).expect("valid"),
            bar_filled: Rgba::from_hex(BAR_FILLED).expect("valid"),
            bar_empty: Rgba::from_hex(BAR_EMPTY).expect("valid"),
        }
    }
}

/// Panel definition with position and title
#[derive(Clone)]
struct Panel {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    title: String,
}

impl Panel {
    fn new(x: u32, y: u32, width: u32, height: u32, title: &str) -> Self {
        Self {
            x,
            y,
            width,
            height,
            title: title.to_string(),
        }
    }

    const fn inner_rect(&self) -> (u32, u32, u32, u32) {
        (
            self.x + 1,
            self.y + 1,
            self.width.saturating_sub(2),
            self.height.saturating_sub(2),
        )
    }
}

/// A log entry for the event log panel
struct LogEntry {
    time: String,
    level: LogLevel,
    message: String,
}

#[derive(Clone, Copy)]
enum LogLevel {
    Info,
    Warn,
    Error,
}

/// Main dashboard state
struct Dashboard {
    panels: Vec<Panel>,
    focused: usize,
    sidebar_selection: usize,
    sidebar_items: Vec<&'static str>,
    cpu_usage: u32,
    memory_usage: u32,
    disk_read: u32,
    disk_write: u32,
    event_log: Vec<LogEntry>,
    frame_count: u64,
    palette: Palette,
}

impl Dashboard {
    fn new(width: u32, height: u32) -> Self {
        let panels = Self::calculate_layout(width, height);
        Self {
            panels,
            focused: 0,
            sidebar_selection: 0,
            sidebar_items: vec!["System", "Network", "Storage", "Logs"],
            cpu_usage: 68,
            memory_usage: 31,
            disk_read: 125,
            disk_write: 42,
            event_log: vec![
                LogEntry {
                    time: "12:34:56".to_string(),
                    level: LogLevel::Info,
                    message: "Service started".to_string(),
                },
                LogEntry {
                    time: "12:34:57".to_string(),
                    level: LogLevel::Warn,
                    message: "High memory usage".to_string(),
                },
                LogEntry {
                    time: "12:34:58".to_string(),
                    level: LogLevel::Info,
                    message: "Cache cleared".to_string(),
                },
            ],
            frame_count: 0,
            palette: Palette::new(),
        }
    }

    fn calculate_layout(width: u32, height: u32) -> Vec<Panel> {
        // Reserve 1 row for header, 1 row for footer
        let content_y = 2;
        let content_h = height.saturating_sub(4);

        // Sidebar: 20% width, minimum 15 chars
        let sidebar_w = (width / 5).clamp(15, 25);
        let main_w = width.saturating_sub(sidebar_w);

        // Main panel split: 65% content, 35% logs (vertical split)
        let main_content_h = (content_h * 65) / 100;
        let logs_h = content_h.saturating_sub(main_content_h);

        vec![
            Panel::new(0, content_y, sidebar_w, content_h, "Sidebar"),
            Panel::new(sidebar_w, content_y, main_w, main_content_h, "Main Panel"),
            Panel::new(
                sidebar_w,
                content_y + main_content_h,
                main_w,
                logs_h,
                "Recent Events",
            ),
        ]
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.panels = Self::calculate_layout(width, height);
    }

    fn handle_input(&mut self, event: &Event) -> bool {
        match event {
            Event::Key(key) => {
                if key.code == KeyCode::Char('q') || key.is_ctrl_c() {
                    return false; // Exit
                }

                if key.code == KeyCode::Tab {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.focused = if self.focused == 0 {
                            self.panels.len() - 1
                        } else {
                            self.focused - 1
                        };
                    } else {
                        self.focused = (self.focused + 1) % self.panels.len();
                    }
                    return true;
                }

                // Handle input for focused panel
                #[allow(clippy::match_same_arms)] // Demo keeps explicit arms for readability.
                match self.focused {
                    0 => {
                        // Sidebar
                        match key.code {
                            KeyCode::Up => {
                                if self.sidebar_selection > 0 {
                                    self.sidebar_selection -= 1;
                                }
                            }
                            KeyCode::Down
                                if self.sidebar_selection
                                    < self.sidebar_items.len().saturating_sub(1) =>
                            {
                                self.sidebar_selection += 1;
                            }
                            _ => {}
                        }
                    }
                    1 => {
                        // Main panel (no specific interaction)
                    }
                    2 => {
                        // Logs panel (could scroll, but simplified for demo)
                    }
                    _ => {}
                }
            }
            Event::Resize(resize) => {
                self.resize(u32::from(resize.width), u32::from(resize.height));
            }
            _ => {}
        }
        true
    }

    fn update(&mut self) {
        self.frame_count += 1;

        // Simulate changing data
        if self.frame_count.is_multiple_of(30) {
            self.cpu_usage = 30 + u32_from_u64((self.frame_count * 7) % 70);
            self.memory_usage = 25 + u32_from_u64((self.frame_count * 5) % 60);
            self.disk_read = 80 + u32_from_u64((self.frame_count / 10) % 100);
            self.disk_write = 30 + u32_from_u64((self.frame_count / 15) % 50);
        }

        // Add log entry occasionally
        if self.frame_count.is_multiple_of(120) {
            let levels = [
                LogLevel::Info,
                LogLevel::Warn,
                LogLevel::Info,
                LogLevel::Error,
            ];
            let messages = [
                "Heartbeat received",
                "Memory threshold exceeded",
                "Connection established",
                "Timeout waiting for response",
            ];
            let idx = usize::try_from(self.frame_count / 120).unwrap_or(0) % levels.len();
            let time = format!(
                "12:{}:{}",
                35 + (self.frame_count / 600) % 60,
                (self.frame_count / 10) % 60
            );
            self.event_log.push(LogEntry {
                time,
                level: levels[idx],
                message: messages[idx].to_string(),
            });
            // Keep log bounded
            if self.event_log.len() > 10 {
                self.event_log.remove(0);
            }
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, width: u32, height: u32) {
        // Clear background
        buffer.clear(self.palette.bg);

        // Draw header
        let title = "Dashboard Demo";
        let title_x = center_x(width, title);
        buffer.draw_text(title_x, 0, title, Style::fg(self.palette.title).with_bold());

        let help = "[Tab] Switch Focus  [q] Quit";
        let help_x = width.saturating_sub(text_len_u32(help).saturating_add(1));
        buffer.draw_text(help_x, 0, help, Style::dim());

        // Draw each panel
        for (i, panel) in self.panels.iter().enumerate() {
            self.render_panel(buffer, panel, i == self.focused);
            match i {
                0 => self.render_sidebar(buffer, panel),
                1 => self.render_main(buffer, panel),
                2 => self.render_logs(buffer, panel),
                _ => {}
            }
        }

        // Draw footer
        let footer_y = height.saturating_sub(1);
        let footer = format!(
            "Frame: {} | CPU: {}% | Mem: {}%",
            self.frame_count, self.cpu_usage, self.memory_usage
        );
        buffer.draw_text(1, footer_y, &footer, Style::dim());
    }

    fn render_panel(&self, buffer: &mut OptimizedBuffer, panel: &Panel, focused: bool) {
        let border_color = if focused {
            self.palette.border_focused
        } else {
            self.palette.border_normal
        };

        let box_style = BoxStyle::single(Style::fg(border_color));
        buffer.draw_box(panel.x, panel.y, panel.width, panel.height, box_style);

        // Draw title
        if !panel.title.is_empty() && panel.width > 4 {
            let title = format!(" {} ", panel.title);
            let title_x = panel.x + 2;
            buffer.draw_text(
                title_x,
                panel.y,
                &title,
                Style::fg(border_color).with_bold(),
            );
        }
    }

    fn render_sidebar(&self, buffer: &mut OptimizedBuffer, panel: &Panel) {
        let (ix, iy, _iw, _ih) = panel.inner_rect();

        // Push scissor for content
        buffer.push_scissor(ClipRect::new(
            i32::try_from(ix).unwrap_or(0),
            i32::try_from(iy).unwrap_or(0),
            panel.width.saturating_sub(2),
            panel.height.saturating_sub(2),
        ));

        for (i, item) in self.sidebar_items.iter().enumerate() {
            let y = iy + u32_from_usize(i);
            let style = if i == self.sidebar_selection {
                Style::fg(self.palette.info).with_bold()
            } else {
                Style::fg(Rgba::WHITE)
            };

            let prefix = if i == self.sidebar_selection {
                "\u{25B6} "
            } else {
                "  "
            };
            buffer.draw_text(ix, y, &format!("{prefix}{item}"), style);
        }

        buffer.pop_scissor();
    }

    fn render_main(&self, buffer: &mut OptimizedBuffer, panel: &Panel) {
        let (ix, iy, iw, _ih) = panel.inner_rect();

        buffer.push_scissor(ClipRect::new(
            i32::try_from(ix).unwrap_or(0),
            i32::try_from(iy).unwrap_or(0),
            panel.width.saturating_sub(2),
            panel.height.saturating_sub(2),
        ));

        // CPU Usage
        buffer.draw_text(
            ix,
            iy,
            "CPU Usage",
            Style::fg(self.palette.label).with_bold(),
        );
        self.render_progress_bar(buffer, ix, iy + 1, iw.saturating_sub(2), self.cpu_usage);

        // Memory Usage
        buffer.draw_text(
            ix,
            iy + 3,
            "Memory Usage",
            Style::fg(self.palette.label).with_bold(),
        );
        self.render_progress_bar(buffer, ix, iy + 4, iw.saturating_sub(2), self.memory_usage);

        // Disk I/O
        buffer.draw_text(
            ix,
            iy + 6,
            "Disk I/O",
            Style::fg(self.palette.label).with_bold(),
        );
        buffer.draw_text(
            ix,
            iy + 7,
            &format!(
                "Read:  {} MB/s  Write: {} MB/s",
                self.disk_read, self.disk_write
            ),
            Style::fg(Rgba::WHITE),
        );

        buffer.pop_scissor();
    }

    fn render_progress_bar(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        value_pct: u32,
    ) {
        if width == 0 {
            return;
        }

        let value_pct = value_pct.min(100);
        let filled = width.saturating_mul(value_pct) / 100;
        let empty = width.saturating_sub(filled);

        let filled_str: String = "\u{2588}".repeat(filled as usize);
        let empty_str: String = "\u{2591}".repeat(empty as usize);

        buffer.draw_text(x, y, &filled_str, Style::fg(self.palette.bar_filled));
        buffer.draw_text(x + filled, y, &empty_str, Style::fg(self.palette.bar_empty));

        let pct = format!(" {value_pct}%");
        buffer.draw_text(
            x.saturating_add(width).saturating_add(1),
            y,
            &pct,
            Style::fg(Rgba::WHITE),
        );
    }

    fn render_logs(&self, buffer: &mut OptimizedBuffer, panel: &Panel) {
        let (ix, iy, _iw, ih) = panel.inner_rect();

        buffer.push_scissor(ClipRect::new(
            i32::try_from(ix).unwrap_or(0),
            i32::try_from(iy).unwrap_or(0),
            panel.width.saturating_sub(2),
            panel.height.saturating_sub(2),
        ));

        // Show last N entries that fit
        let max_entries = ih as usize;
        let start = self.event_log.len().saturating_sub(max_entries);

        for (i, entry) in self.event_log.iter().skip(start).enumerate() {
            let y = iy + u32_from_usize(i);
            if i >= max_entries {
                break;
            }

            let (level_str, level_style) = match entry.level {
                LogLevel::Info => ("[INFO] ", Style::fg(self.palette.info).with_bold()),
                LogLevel::Warn => ("[WARN] ", Style::fg(self.palette.warn).with_bold()),
                LogLevel::Error => ("[ERROR]", Style::fg(self.palette.error).with_bold()),
            };

            buffer.draw_text(ix, y, &entry.time, Style::dim());
            buffer.draw_text(ix + 9, y, level_str, level_style);
            buffer.draw_text(ix + 17, y, &entry.message, Style::fg(Rgba::WHITE));
        }

        buffer.pop_scissor();
    }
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
            "--seed" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "missing value for --seed")
                })?;
                config.seed = value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --seed value")
                })?;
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

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(4).max(1);
    let mut dashboard = Dashboard::new(width, height);
    dashboard.frame_count = config.seed;

    for _ in 0..frames {
        dashboard.update();
        dashboard.render(&mut buffer, width, height);
    }

    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows = sample_rows(&buffer, &[0, 3, height / 2, height.saturating_sub(2)]);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"seed\": {},\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"focused_panel\": {},\n  \"sidebar_selection\": {},\n  \"cpu_usage\": {},\n  \"memory_usage\": {},\n  \"disk_read\": {},\n  \"disk_write\": {},\n  \"event_log_len\": {},\n  \"panel_titles\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {}\n}}",
            config.seed,
            frames,
            width,
            height,
            frames,
            dashboard.focused,
            dashboard.sidebar_selection,
            dashboard.cpu_usage,
            dashboard.memory_usage,
            dashboard.disk_read,
            dashboard.disk_write,
            dashboard.event_log.len(),
            json_string_array(
                &dashboard
                    .panels
                    .iter()
                    .map(|panel| panel.title.clone())
                    .collect::<Vec<_>>(),
            ),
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

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;

    if config.headless {
        return run_headless(&config);
    }

    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let mut dashboard = Dashboard::new(width, height);
    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();

    let input_thread = std::thread::spawn(move || {
        let mut stdin = io::stdin();
        let mut buf = [0u8; 64];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        }
    });

    let mut should_exit = false;
    loop {
        // Update simulation
        dashboard.update();

        // Render
        let (width, height) = renderer.size();
        dashboard.render(renderer.buffer(), width, height);
        renderer.present()?;

        // Process input (non-blocking via channel). Take terminal probe replies
        // out before the parser sees them, otherwise they are typed into the
        // dashboard and, after teardown, into the shell (upstream
        // anomalyco/opentui #1034).
        let mut input = Vec::new();
        for chunk in rx.try_iter() {
            input.extend_from_slice(&renderer.ingest(&chunk));
        }
        if input.is_empty() {
            // Nothing arrived this frame, so no terminator is coming for
            // whatever the filter is holding mid-sequence: release it, or a
            // lone ESC never reaches the parser.
            input = renderer.ingest(&[]);
        }

        for event in input_buffer.feed(&input, &mut parser) {
            if let Event::Resize(r) = &event {
                renderer.resize(u32::from(r.width), u32::from(r.height))?;
            }

            if !dashboard.handle_input(&event) {
                should_exit = true;
                break;
            }
        }

        // Small delay for animation (roughly 30 FPS)
        std::thread::sleep(std::time::Duration::from_millis(33));

        if should_exit {
            break;
        }
    }

    drop(rx);
    let _ = input_thread.join();
    Ok(())
}

//! Demo 33: Split footer streaming
//!
//! Port of upstream `split-footer-streaming-demo.ts` (pinned `da5507e1`). A
//! split-footer `CliRenderer` keeps a 10-row footer at the bottom of the
//! primary screen while a text, code, or markdown sample arrives one chunk at
//! a time. After each chunk, the rows that can no longer change are written
//! above the footer with `write_to_scrollback` and scroll into the terminal's
//! own scrollback.
//!
//! This example renders the whole sample so far at the terminal width and
//! commits the new rows as one snapshot: text and code hold back their last
//! row until the final chunk, and markdown commits the blocks
//! `stable_block_boundary` reports closed. It predates
//! `CliRenderer::create_scrollback_surface` and `ScrollbackSurface`, which
//! a program can use instead.
//!
//! Keys, as upstream: `1` text, `2` code, `3` markdown, `r` replay, `n` next
//! chunk, `a` auto advance, `i` inline prefix, `[` slower, `]` faster. `q`,
//! Esc, and Ctrl+C quit. A resize cancels the current sample; with auto
//! advance on, the next tick starts it again at the new width.
//!
//! Headless (`--headless`) runs a fixed key script through the same
//! handler and reports each step, the scrollback rows, and the footer rows.
//!
//! Run with: cargo run --example `33_split_footer`

use std::env;
use std::io::{self, Read};
use std::time::{Duration, Instant};

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::highlight::{HighlightedBuffer, Theme, TokenKind, TokenizerRegistry};
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyEvent};
use opentui::markdown::{MarkdownOptions, MarkdownRenderer, MarkdownStyle};
use opentui::retained::{
    CliRenderer, CliRendererConfig, ExternalOutputMode, MarkdownRenderable, Renderable,
    RenderableOptions, RenderableState, ScrollbackError, ScrollbackRenderContext,
    ScrollbackSnapshot,
};
use opentui::terminal::terminal_size;
use opentui::text::{TextBuffer, TextBufferView, WrapMode};
use opentui::{OptimizedBuffer, Rgba, Style};

const HELP_TEXT: &str = "33_split_footer - split-footer streaming demo
USAGE: 33_split_footer [--headless [--headless-size WxH] [--headless-dump-json] [--max-frames N]]";

const FOOTER_HEIGHT: u32 = 10;
const DEFAULT_INTERVAL_MS: u64 = 180;
const MIN_INTERVAL_MS: u64 = 60;
const MAX_INTERVAL_MS: u64 = 1000;
const INTERVAL_STEP_MS: u64 = 40;

// Upstream `PALETTE`.
const BACKGROUND: u32 = 0x0B1220;
const PANEL: u32 = 0x101A2D;
const BORDER: u32 = 0x3B5B82;
const TITLE: u32 = 0xF4F8FF;
const STATUS: u32 = 0xD7E5FA;
const DETAIL: u32 = 0xA8C0E4;
const HINT: u32 = 0x8BA6CD;
const ERROR: u32 = 0xFF9B9B;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    Text,
    Code,
    #[default]
    Markdown,
}

struct Scenario {
    title: &'static str,
    prefix: &'static str,
    description: &'static str,
    accent: u32,
    chunks: &'static [&'static str],
}

/// The upstream samples, chunk for chunk, in `Kind` order.
static SCENARIOS: [Scenario; 3] = [
    Scenario {
        title: "text",
        prefix: "text> ",
        description: "Chunks cut through words, spaces, newlines, long tokens, and repeated padding.",
        accent: 0x66D9EF,
        chunks: &[
            "Text chunks can la",
            "nd mid-word, mid-space, o",
            "r mid-newline. LongTokenWithoutNatural",
            "Breaks_1234567890_keeps_growing while previous wrap decisions stay under pressure.\n\n",
            "Bullets can start before their content arrives:\n- first item keep",
            "s expanding after later chunks\n- second item includes emoji 🚀 and CJK 漢",
            "字 across chunk boundaries\n\nIndented columns: alpha    be",
            "ta    gamma\nTrailing text lands in small fragments to expose unstable row endings.\n",
        ],
    },
    Scenario {
        title: "code",
        prefix: "code> ",
        description: "Chunks cut through keywords, identifiers, comments, strings, and punctuation.",
        accent: 0xFFD580,
        chunks: &[
            "export as",
            "ync function buildSurfaceRepo",
            "rt<TRecord extends Record<string, string>>(chunks: string[]) {\n",
            "  const longIdentifier = \"LongTokenWithoutNatural",
            "Breaks_1234567890\"\n",
            "  /* block comments can also arrive in pie",
            "ces while highlighting is still pending */\n",
            "  return chunks\n    .map((chunk, index) => `${index}:${chunk.trim()}-${longId",
            "entifier}`)\n    .join(\"\\n\")\n}\n",
        ],
    },
    Scenario {
        title: "markdown",
        prefix: "md> ",
        description: "Chunks cut through headings, emphasis, table rows, blockquotes, and fenced code.",
        accent: 0xC7A6FF,
        chunks: &[
            "# Split Footer Ma",
            "rkdown Edge Cases\n\nParag",
            "raph with **bo",
            "ld**, `inline c",
            "ode`, emoji 🚀, CJK 漢",
            "字, and a [li",
            "nk](https://example.com/very/long/path) that arrives in pieces.\n\n",
            "| Key | Statu",
            "s | Notes |\n| --- | --- | --- |\n| text | partial | inline `LongTokenWithoutNatural",
            "Breaks_1234567890` grows |\n| code | async | escaped pipe A\\|B stays in one cell |\n",
            "| markdown | streaming | delimiter row and data rows arrived separately |\n\n| 甲 | 乙 | 丙 |\n| --- | --- | --- |\n| 漢 | 字 | 表 |\n",
            "| 流 | 式 | 測 |\n| 邊 | 界 | 行 |\n\n| 😀 | 🚀 | 🧪 |\n| --- | --- | --- |\n| 🎯 | ✨ | 📦 |\n",
            "| 🌊 | 🔥 | 🪄 |\n\n> Quote starts here and the rest of the block arrives",
            " in the next chunk. Unicode repeats: 🚀 漢字.\n\n```ts\nconst rows = [\"text\", \"code\", \"markdown\"]\n",
            ".map((kind, index) => `${index}:${kind}`)\n```\n\n- list item opened",
            " in one chunk\n- second item closes the sample\n",
        ],
    },
];

impl Kind {
    const fn scenario(self) -> &'static Scenario {
        &SCENARIOS[self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Select(Kind),
    Replay,
    Next,
    Auto,
    Inline,
    Slower,
    Faster,
    Resize,
}

/// Upstream reads the key name, so a shifted letter acts as the plain one;
/// keys with Ctrl or Alt do nothing.
fn key_action(key: &KeyEvent) -> Option<Action> {
    Some(match key_char(key)?.to_ascii_lowercase() {
        '1' => Action::Select(Kind::Text),
        '2' => Action::Select(Kind::Code),
        '3' => Action::Select(Kind::Markdown),
        'r' => Action::Replay,
        'n' => Action::Next,
        'a' => Action::Auto,
        'i' => Action::Inline,
        '[' => Action::Slower,
        ']' => Action::Faster,
        _ => return None,
    })
}

/// One streamed sample: the text so far and how much of it is committed.
#[derive(Default)]
struct Run {
    kind: Kind,
    content: String,
    chunks: usize,
    rows: u32,
    blocks: usize,
    first_on_new_line: bool,
    done: bool,
}

struct Demo {
    kind: Kind,
    inline_prefix: bool,
    auto_advance: bool,
    interval_ms: u64,
    status: String,
    run: Option<Run>,
    wrote: bool,
    width: u32,
    tokenizers: TokenizerRegistry,
}

impl Demo {
    fn new(width: u32) -> Self {
        Self {
            kind: Kind::Markdown,
            inline_prefix: false,
            auto_advance: true,
            interval_ms: DEFAULT_INTERVAL_MS,
            status: String::new(),
            run: None,
            wrote: false,
            width,
            tokenizers: TokenizerRegistry::with_builtins(),
        }
    }

    /// Upstream shows a reason such as "Switched to code sample." while a
    /// replay waits for highlighting; here the first chunk's status replaces
    /// it in the same step, because highlighting is synchronous.
    fn apply(&mut self, action: Action, out: &mut CliRenderer) {
        match action {
            Action::Select(kind) => {
                self.kind = kind;
                self.replay(out);
            }
            Action::Replay => self.replay(out),
            Action::Next => self.step(out),
            Action::Auto => {
                self.auto_advance = !self.auto_advance;
                let finished = self.run.as_ref().is_none_or(|run| run.done);
                self.status = if self.auto_advance {
                    format!("Auto advance enabled at {}ms.", self.interval_ms)
                } else {
                    "Auto advance disabled.".to_owned()
                };
                if self.auto_advance && finished {
                    self.replay(out);
                }
            }
            Action::Inline => {
                self.inline_prefix = !self.inline_prefix;
                self.replay(out);
            }
            Action::Slower | Action::Faster => {
                let next = match action {
                    Action::Slower => self.interval_ms + INTERVAL_STEP_MS,
                    _ => self.interval_ms.saturating_sub(INTERVAL_STEP_MS),
                };
                let next = next.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
                self.status = if next == self.interval_ms {
                    "Interval already at the limit.".to_owned()
                } else {
                    format!("Auto advance interval {next}ms.")
                };
                self.interval_ms = next;
            }
            Action::Resize => {
                // Committed rows stay; the rest was laid out for the old width.
                self.run = None;
                self.status = String::from("Renderer resized. Press R to replay at the new width.");
            }
        }
    }

    fn replay(&mut self, out: &mut CliRenderer) {
        self.run = None;
        self.step(out);
    }

    /// Append a chunk and commit what it closed; start a sample if none runs.
    fn step(&mut self, out: &mut CliRenderer) {
        let mut run = match self.run.take() {
            Some(run) => run,
            None => match self.create_run(out) {
                Ok(run) => run,
                Err(_) => return self.fail(),
            },
        };
        let scenario = run.kind.scenario();
        let (title, total) = (scenario.title, scenario.chunks.len());
        if let Some(chunk) = scenario.chunks.get(run.chunks).filter(|_| !run.done) {
            run.chunks += 1;
            run.content.push_str(chunk);
            run.done = run.chunks == total;
            if self.flush(out, &mut run).is_err() {
                return self.fail();
            }
            self.status = if run.done {
                format!("{title} sample finished. Press R to replay.")
            } else {
                format!("{title} chunk {}/{total} committed.", run.chunks)
            };
        }
        self.run = Some(run);
    }

    /// Start a sample: a blank row after earlier output, then any prefix.
    fn create_run(&mut self, out: &mut CliRenderer) -> Result<Run, ScrollbackError> {
        let scenario = self.kind.scenario();
        let spaced = self.wrote;
        if spaced {
            commit(out, OptimizedBuffer::new(1, 1), true, true)?;
        }
        if self.inline_prefix {
            let mut cells = OptimizedBuffer::new(scenario.prefix.len() as u32, 1);
            let style = Style::fg(rgb(scenario.accent)).with_bold();
            cells.draw_text(0, 0, scenario.prefix, style);
            commit(out, cells, !spaced, false)?;
            self.wrote = true;
        }
        let first_on_new_line = !self.inline_prefix && !spaced;
        Ok(Run {
            kind: self.kind,
            first_on_new_line,
            ..Run::default()
        })
    }

    fn fail(&mut self) {
        self.run = None;
        self.status = format!("Error: {} sample failed.", self.kind.scenario().title);
    }

    fn flush(&mut self, out: &mut CliRenderer, run: &mut Run) -> Result<(), ScrollbackError> {
        let (surface, rows) = self.render_surface(run.kind, &run.content);
        let (target, blocks) = match run.kind {
            Kind::Markdown if !run.done => {
                let options = RenderableOptions::default();
                let document = MarkdownRenderable::from_content("md", &*run.content, options);
                let closed = &run.content[..document.stable_block_boundary()];
                let mut probe = OptimizedBuffer::new(surface.width(), 1);
                let mut end = markdown_renderer().render_to(&mut probe, 0, 0, closed);
                // Upstream commits up to the next block's first row, so the
                // blank row between blocks goes out with the closed block.
                if end > 0 && closed.len() < run.content.len() && end < rows {
                    end += 1;
                }
                (end, count_blocks(closed))
            }
            Kind::Markdown => (rows, count_blocks(&run.content)),
            _ if run.done => (rows, 0),
            _ => (rows.saturating_sub(1), 0),
        };
        if target > run.rows {
            let (width, height) = (surface.width(), target - run.rows);
            let mut cells = OptimizedBuffer::new(width, height);
            cells.draw_buffer_region(0, 0, &surface, 0, run.rows, width, height, false);
            commit(out, cells, run.rows > 0 || run.first_on_new_line, true)?;
            run.rows = target;
            run.blocks = blocks;
            self.wrote = true;
        }
        Ok(())
    }

    /// The sample so far at the terminal width, and its rows. Text and code
    /// wrap by character, as upstream's `wrapMode: "char"`.
    fn render_surface(&self, kind: Kind, content: &str) -> (OptimizedBuffer, u32) {
        let width = self.width.max(1);
        match kind {
            Kind::Text => {
                let mut text = TextBuffer::with_text(content);
                text.set_default_style(Style::fg(rgb(TITLE)));
                wrapped(&text, width)
            }
            Kind::Code => {
                let mut code = HighlightedBuffer::new(TextBuffer::with_text(content));
                code.set_theme(code_theme());
                code.set_tokenizer(self.tokenizers.for_extension_shared("ts"));
                code.update_highlighting();
                wrapped(code.buffer(), width)
            }
            Kind::Markdown => {
                let mut probe = OptimizedBuffer::new(width, 1);
                let rows = markdown_renderer().render_to(&mut probe, 0, 0, content);
                let mut surface = OptimizedBuffer::new(width, rows.max(1));
                markdown_renderer().render_to(&mut surface, 0, 0, content);
                (surface, rows)
            }
        }
    }

    /// The labelled footer rows: label, value, and value color.
    fn footer_rows(&self) -> [(&'static str, String, u32); 6] {
        let scenario = self.kind.scenario();
        let run = self.run.as_ref();
        let total = scenario.chunks.len();
        let state = match run {
            None => "idle".to_owned(),
            Some(run) if run.done => format!("done {}/{total}", run.chunks),
            Some(run) => format!("chunk {}/{total}", run.chunks),
        };
        let start = ["newline", "inline-prefix"][usize::from(self.inline_prefix)];
        let ms = format!("{}ms", self.interval_ms);
        let auto = if self.auto_advance { &*ms } else { "off" };
        let mode = format!("{} · start {start} · auto {auto} · {state}", scenario.title);
        // Upstream reports the sample's JavaScript string length (UTF-16 code
        // units) as bytes; this reports the same number.
        let length = run.map_or(0, |run| run.content.encode_utf16().count());
        let markdown = self.kind == Kind::Markdown;
        let (blocks, rows) = run.map_or((0, 0), |run| (run.blocks, run.rows as usize));
        let unit = if markdown { "blocks" } else { "rows" };
        let count = if markdown { blocks } else { rows };
        let stats = format!("{length} bytes · {count} {unit} committed");
        let error = self.status.starts_with("Error:");
        let status_color = if error { ERROR } else { STATUS };
        [
            ("mode", mode, scenario.accent),
            ("status", self.status.clone(), status_color),
            ("stats", stats, DETAIL),
            ("about", scenario.description.to_owned(), DETAIL),
            ("scene", SCENE_KEYS.to_owned(), HINT),
            ("flow", FLOW_KEYS.to_owned(), HINT),
        ]
    }
}

const SCENE_KEYS: &str = "1 text · 2 code · 3 markdown · i inline-prefix";
const FLOW_KEYS: &str = "r replay · n next · a auto · [ slower · ] faster · resize -> r";

const fn rgb(hex: u32) -> Rgba {
    Rgba::from_rgb_hex(hex)
}

fn wrapped(text: &TextBuffer, width: u32) -> (OptimizedBuffer, u32) {
    let view = TextBufferView::new(text).wrap_mode(WrapMode::Char);
    let view = view.wrap_width(width);
    let rows = view.measure_for_dimensions(width, 0).line_count as u32;
    let mut surface = OptimizedBuffer::new(width, rows.max(1));
    let view = view.viewport(0, 0, width, rows);
    view.render_to(&mut surface, 0, 0);
    (surface, rows)
}

/// Upstream's `SURFACE_SYNTAX_STYLE` colors on this crate's token kinds.
fn code_theme() -> Theme {
    use TokenKind as T;
    let color = |hex| Style::fg(rgb(hex));
    let (keyword, string) = (color(0xFF7B72).with_bold(), color(0xA5D6FF));
    let (comment, number) = (color(0x8B949E).with_italic(), color(0x79C0FF));
    let mut theme = Theme::new("split-footer").with_default_style(color(0xE6EDF3));
    for (kind, style) in [
        (T::Keyword, keyword),
        (T::KeywordControl, keyword),
        (T::KeywordType, keyword),
        (T::KeywordModifier, keyword),
        (T::String, string),
        (T::Comment, comment),
        (T::CommentBlock, comment),
        (T::CommentDoc, comment),
        (T::Number, number),
        (T::Boolean, number),
        (T::Function, color(0xD2A8FF)),
        (T::Type, color(0xFFA657)),
    ] {
        theme.set_style(kind, style);
    }
    theme
}

/// The markdown layout closest to upstream's surface: a blank row between
/// blocks, a bar beside quotes, link destinations after their labels, soft
/// breaks joined with a space, and code lines and words too wide for their
/// table column continued on the next row instead of cut off.
fn markdown_renderer() -> MarkdownRenderer {
    let color = |hex| Style::fg(rgb(hex));
    let style = MarkdownStyle {
        h1: color(0x00FF88).with_bold(),
        body: color(0xE6EDF3),
        bold: color(0xF4F8FF).with_bold(),
        italic: color(0xC8D2DC).with_italic(),
        code: color(0xFFD580),
        code_block: color(0xE6EDF3),
        code_theme: code_theme(),
        blockquote: color(0xE6EDF3),
        quote_bar: color(0x627282),
        link: color(0x58A6FF).with_underline(),
        list_bullet: color(0x79C0FF),
        margin: 0,
        ..MarkdownStyle::default()
    };
    let options = MarkdownOptions {
        block_spacing: true,
        quote_bar: true,
        show_link_destinations: true,
        soft_break_as_space: true,
        wrap_code_blocks: true,
        break_long_words_in_tables: true,
        ..MarkdownOptions::default()
    };
    MarkdownRenderer::with_options(style, options)
}

/// Top-level blocks separated by blank lines; a fenced code block counts once.
/// Enough for the footer count of the fixed sample.
fn count_blocks(markdown: &str) -> usize {
    let (mut blocks, mut open, mut fence) = (0, false, false);
    for line in markdown.lines().map(str::trim_start) {
        if fence {
            fence = !line.starts_with("```");
        } else if line.is_empty() {
            open = false;
        } else {
            blocks += usize::from(!open);
            open = true;
            fence = line.starts_with("```");
        }
    }
    blocks
}

/// Pre-drawn cells as a renderable: a scrollback snapshot or the footer.
#[derive(Debug)]
struct Cells {
    state: RenderableState,
    cells: OptimizedBuffer,
}

impl Renderable for Cells {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let (width, height) = (self.cells.width(), self.cells.height());
        buffer.draw_buffer_region(0, 0, &self.cells, 0, 0, width, height, false);
    }
}

fn cells(id: &str, cells: OptimizedBuffer) -> Box<Cells> {
    let id = id.to_owned();
    let state = RenderableState {
        id,
        ..RenderableState::default()
    };
    Box::new(Cells { state, cells })
}

fn commit(
    out: &mut CliRenderer,
    rows: OptimizedBuffer,
    start_on_new_line: bool,
    trailing_newline: bool,
) -> Result<(), ScrollbackError> {
    let (width, height) = (rows.width(), rows.height());
    let root = cells("rows", rows);
    out.write_to_scrollback(move |_: &ScrollbackRenderContext| {
        ScrollbackSnapshot::new(root)
            .with_width(width)
            .with_height(height)
            .with_start_on_new_line(start_on_new_line)
            .with_trailing_newline(trailing_newline)
    })
}

/// The footer: border, padding row, title, and labelled rows with each value
/// word-wrapped after `LABEL :`. When they do not all fit, the title goes, as
/// upstream's layout leaves it unreadable; rows past the footer are dropped.
fn draw_footer(demo: &Demo, width: u32, height: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
    let panel = rgb(PANEL);
    buffer.fill_rect(0, 0, width, height, panel);
    let border = Style::fg(rgb(BORDER)).with_bg(panel);
    buffer.draw_text(0, 0, &"─".repeat(width as usize), border);

    let column = width.saturating_sub(9) as usize;
    let mut lines = Vec::new();
    for (label, value, color) in demo.footer_rows() {
        for (index, line) in wrap_words(&value, column).into_iter().enumerate() {
            lines.push(((index == 0).then_some(label), line, color));
        }
    }
    let mut y = 2;
    if lines.len() < height.saturating_sub(2) as usize {
        let title = Style::fg(rgb(TITLE)).with_bg(panel).with_bold();
        buffer.draw_text(1, y, "Split Footer Surface Streaming Demo", title);
        y += 1;
    }
    let label_style = Style::fg(rgb(HINT)).with_bg(panel).with_bold();
    for ((label, text, color), y) in lines.into_iter().zip(y..height) {
        if let Some(label) = label {
            buffer.draw_text(1, y, &format!("{:<6}", label.to_uppercase()), label_style);
            buffer.draw_text(7, y, ":", border);
        }
        buffer.draw_text(8, y, &text, Style::fg(rgb(color)).with_bg(panel));
    }
    buffer
}

/// Greedy word wrap of ` value`; a word wider than `width` is clipped.
fn wrap_words(value: &str, width: usize) -> Vec<String> {
    let mut lines = vec![" ".to_owned()];
    for word in value.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.trim().is_empty() => line.push_str(word),
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

/// Replace the footer. The tree is laid out in the footer: row 0 is the
/// footer's first row.
fn show_footer(out: &mut CliRenderer, demo: &Demo) {
    let height = FOOTER_HEIGHT.min(out.terminal_height());
    let footer = draw_footer(demo, out.terminal_width(), height);
    out.root().remove("footer");
    out.root().add(cells("footer", footer));
}

fn run_interactive() -> io::Result<()> {
    let (columns, rows) = terminal_size().unwrap_or((80, 24));
    let config = CliRendererConfig {
        width: u32::from(columns),
        height: u32::from(rows),
        external_output_mode: ExternalOutputMode::CaptureStdout,
        use_mouse: false,
        use_kitty_keyboard: None,
        ..CliRendererConfig::default()
    };
    let mut out = CliRenderer::with_terminal_split_footer(config, FOOTER_HEIGHT)?;
    out.enter_raw_mode()?; // arms the restore paths, which reset the footer's region
    out.set_background_color(rgb(BACKGROUND));
    let mut demo = Demo::new(u32::from(columns));
    demo.replay(&mut out);
    let result = drive(&mut out, &mut demo, (columns, rows));
    // Erases the footer and leaves the cursor below the last committed row.
    out.try_destroy()?;
    result
}

fn drive(out: &mut CliRenderer, demo: &mut Demo, mut size: (u16, u16)) -> io::Result<()> {
    let (mut input, mut parser) = (InputBuffer::new(), InputParser::new());
    let mut bytes = [0_u8; 64];
    let mut last_tick = Instant::now();
    loop {
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            out.try_resize(u32::from(current.0), u32::from(current.1))?;
            demo.width = u32::from(current.0);
            demo.apply(Action::Resize, out);
        }
        if demo.auto_advance && last_tick.elapsed() >= Duration::from_millis(demo.interval_ms) {
            last_tick = Instant::now();
            demo.apply(Action::Next, out);
        }
        show_footer(out, demo);
        // One frame writes the committed rows above the footer and the footer.
        out.render_frame()?;

        // A zero-length read is the 100 ms raw-mode timeout, which paces the
        // auto advance; releasing what the filter holds lets a lone Esc arrive.
        let received = match io::stdin().read(&mut bytes) {
            Ok(0) => out.take_pending_input(),
            Ok(count) => out.filter_input(&bytes[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => out.take_pending_input(),
            Err(error) => return Err(error),
        };
        for event in input.feed(&received, &mut parser) {
            let Event::Key(key) = event else { continue };
            let quit = key.code == KeyCode::Esc || key_char(&key) == Some('q');
            if quit || key.is_ctrl_c() {
                return Ok(());
            }
            if let Some(action) = key_action(&key) {
                let interval = demo.interval_ms;
                demo.apply(action, out);
                // Upstream restarts its timer on `a` and when the interval
                // changes, but not when `[` or `]` is already at the limit.
                if action == Action::Auto || demo.interval_ms != interval {
                    last_tick = Instant::now();
                }
            }
        }
    }
}

fn key_char(key: &KeyEvent) -> Option<char> {
    key.code.char().filter(|_| !key.ctrl() && !key.alt())
}

/// One key per step through `key_action`, except `s` (the start), `t` (a timer
/// tick) and `z` (a resize): markdown to its end and one tick past it, text
/// with and without the inline prefix, the interval to its lower limit, a code
/// sample cancelled by a resize and restarted by `n`, then markdown again.
const SCRIPT: &str = "stttttttttttttttta1nnnnnnnninnnnnnn2]]]][zninnnnnnnn3at";

/// Committed rows as the terminal receives them, without its wrapping: a commit
/// that does not start on a new row continues an open last row.
fn drain_transcript(out: &mut CliRenderer, lines: &mut Vec<String>, open: &mut bool) -> usize {
    let mut added = 0;
    for commit in out.take_scrollback_commits() {
        for (y, columns) in (0..).zip(commit.row_widths()) {
            let text = row_text(&commit.snapshot, y, columns);
            match lines.last_mut() {
                Some(last) if y == 0 && *open && !commit.start_on_new_line => last.push_str(&text),
                _ => {
                    lines.push(text);
                    added += 1;
                }
            }
        }
        *open = !commit.trailing_newline;
    }
    added
}

fn run_headless(size: (u32, u32), frames: u64, dump_json: bool) {
    let (width, height) = size;
    // A headless renderer has no screen: its size is the footer's, and the
    // script drains the scrollback queue itself.
    let mut out = CliRenderer::new(width, FOOTER_HEIGHT.min(height));
    out.config_mut().external_output_mode = ExternalOutputMode::CaptureStdout;
    let mut demo = Demo::new(width);
    let (mut lines, mut open, mut steps) = (Vec::new(), false, Vec::new());
    for key in SCRIPT.chars() {
        match key {
            's' => demo.replay(&mut out),
            't' => demo.apply(Action::Next, &mut out),
            'z' => demo.apply(Action::Resize, &mut out),
            key => {
                if let Some(action) = key_action(&KeyEvent::char(key)) {
                    demo.apply(action, &mut out);
                }
            }
        }
        let added = drain_transcript(&mut out, &mut lines, &mut open);
        let [(_, mode, _), _, (_, stats, _), ..] = demo.footer_rows();
        let status = &demo.status;
        let step = format!("{key}: {status} | {mode} | {stats} | +{added} rows");
        steps.push(step);
    }

    show_footer(&mut out, &demo);
    for _ in 1..frames {
        out.render_frame_headless();
    }
    let buffer = out.render_frame_headless();
    let footer = (0..buffer.height()).map(|y| row_text(buffer, y, width).trim_end().to_owned());
    let footer: Vec<String> = footer.collect();
    if dump_json {
        let json = serde_json::json!({
            "config": { "max_frames": frames },
            "headless_size": { "width": width, "height": height },
            "frames_rendered": frames,
            "steps": steps,
            "scrollback": lines,
            "footer_rows": footer,
        });
        println!("{json:#}");
    }
}

fn row_text(buffer: &OptimizedBuffer, y: u32, columns: u32) -> String {
    let mut text = String::new();
    for x in 0..columns.min(buffer.width()) {
        if let Some(cell) = buffer.get(x, y)
            && !matches!(cell.content, CellContent::Continuation)
        {
            text.push(cell.content.as_char().unwrap_or(' '));
        }
    }
    text
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let value = |name: &str| {
        let index = args.iter().position(|arg| arg == name)?;
        args.get(index + 1).map(String::as_str)
    };
    let invalid = |message: &str| io::Error::new(io::ErrorKind::InvalidInput, message.to_owned());
    if flag("-h") || flag("--help") {
        println!("{HELP_TEXT}");
        return Ok(());
    }
    if !flag("--headless") {
        return run_interactive();
    }
    let size = value("--headless-size").unwrap_or("80x24").split_once('x');
    let size = size.and_then(|(w, h)| Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?)));
    let (w, h) = size.ok_or_else(|| invalid("--headless-size expects WxH"))?;
    let frames = value("--max-frames").unwrap_or("1").parse::<u64>();
    let frames = frames.map_err(|_| invalid("invalid --max-frames"))?;
    let size = (u32::from(w.max(1)), u32::from(h.max(1)));
    run_headless(size, frames.max(1), flag("--headless-dump-json"));
    Ok(())
}

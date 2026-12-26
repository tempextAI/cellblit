//! Demo 35: ASCII Font Demo, a port of the upstream `fonts.ts` demo
//!
//! A page of ASCII-font samples taller than the screen: a title, a sample
//! line for letters, digits and symbols, and one section per upstream font,
//! each in its own color. Strings, order, x offsets, colors, backgrounds,
//! the scroll keys and the fixed key hint come from the pinned upstream
//! source (`anomalyco/opentui` `da5507e1`, `packages/examples/src/fonts.ts`
//! and the drawing rules of `renderFontToFrameBuffer` in
//! `packages/core/src/lib/ascii.font.ts`).
//!
//! Upstream draws with the cfonts glyph tables `tiny`, `block`, `shade` and
//! `slick`. cfonts is licensed GPL-3.0-or-later, and this repository excludes
//! GPL-licensed source material, so those tables are not copied here.
//! This example draws one original 5x7 bitmap font at two sizes instead: one
//! pixel per cell (large, in place of block, shade and slick) and 2x2 pixels
//! per quadrant-block cell (small, in place of tiny). Only the first color of
//! each sample is drawn, because a single-plane bitmap has no second-color
//! strokes. Row offsets follow from these glyph heights with upstream's gaps:
//! one blank row between rows of samples and two before the last one.
//!
//! Keys: Up/Down or k/j scroll the page three rows, clamped to the page.
//! Ctrl+C quits, as upstream; `q` and Esc also quit (local addition). A
//! terminal resize redraws the page, the key hint and the clamp at the new
//! size (local addition: upstream keeps its first width and key hint position
//! and re-clamps on the next key).
//!
//! Run with: cargo run --example `35_ascii_font`

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "35_ascii_font - ASCII font demo (port of upstream fonts.ts)

USAGE:
    35_ascii_font [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS:
    Up / k                  Scroll up three rows
    Down / j                Scroll down three rows
    q / Esc / Ctrl+C        Quit
";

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

/// `renderer.setBackgroundColor("#000028")`, also each sample's background.
const SCREEN_BG: Rgba = Rgba::from_rgb_hex(0x00_0028);
/// The page is a frame buffer cleared to opaque black, the default of
/// `OptimizedBuffer.clear()`, so `SCREEN_BG` shows only behind glyph cells
/// and below the end of the page.
const PAGE_BG: Rgba = Rgba::BLACK;
/// Upstream's scroll instructions: yellow, from row 1, 32 columns from the
/// right, word-wrapped at the screen width.
const INSTRUCTIONS: &str = "USE J/K OR ARROW KEYS TO SCROLL";
const INSTRUCTIONS_FG: Rgba = Rgba::from_rgb_hex(0xFF_FF00);
const INSTRUCTIONS_RIGHT: i64 = 32;
/// `handleKeyPress`: one key press scrolls three rows.
const SCROLL_STEP: u32 = 3;
/// Blank columns between two glyphs (upstream `letterspace_size` is 1).
const LETTERSPACE: u32 = 1;

const GLYPH_COLS: u32 = 5;
const GLYPH_ROWS: u32 = 7;

/// One 5x7 glyph: a byte per row, top first; bit 4 is the leftmost column.
type Glyph = [u8; 7];

/// Original glyphs. `*` is left out on purpose: upstream's `tiny` font has no
/// `*` either, so the symbol sample shows the missing-glyph fallback.
const FONT: [(char, Glyph); 48] = [
    (' ', [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
    ('A', [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('B', [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E]),
    ('C', [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E]),
    ('D', [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C]),
    ('E', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F]),
    ('F', [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10]),
    ('G', [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E]),
    ('H', [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('I', [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('J', [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C]),
    ('K', [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11]),
    ('L', [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F]),
    ('M', [0x11, 0x1B, 0x15, 0x11, 0x11, 0x11, 0x11]),
    ('N', [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11]),
    ('O', [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('P', [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10]),
    ('Q', [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D]),
    ('R', [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11]),
    ('S', [0x0E, 0x11, 0x10, 0x0E, 0x01, 0x11, 0x0E]),
    ('T', [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04]),
    ('U', [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E]),
    ('V', [0x11, 0x11, 0x11, 0x11, 0x0A, 0x0A, 0x04]),
    ('W', [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11]),
    ('X', [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11]),
    ('Y', [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04]),
    ('Z', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F]),
    ('0', [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E]),
    ('1', [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('2', [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F]),
    ('3', [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E]),
    ('4', [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02]),
    ('5', [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E]),
    ('6', [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E]),
    ('7', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E]),
    ('9', [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C]),
    ('!', [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04]),
    ('@', [0x0E, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0F]),
    ('#', [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A]),
    ('$', [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04]),
    ('%', [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03]),
    ('&', [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D]),
    ('(', [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02]),
    (')', [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08]),
    ('+', [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00]),
    ('-', [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00]),
    ('=', [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00]),
];

/// Quadrant blocks indexed by `top-left | top-right << 1 | bottom-left << 2 |
/// bottom-right << 3`.
const QUADRANTS: [&str; 16] = [
    " ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█",
];

fn glyph_for(ch: char) -> Option<Glyph> {
    FONT.iter().find(|(c, _)| *c == ch).map(|&(_, glyph)| glyph)
}

/// Whether pixel `(col, row)` of `glyph` is set; pixels outside it are not.
fn pixel(glyph: Glyph, col: u32, row: u32) -> bool {
    col < GLYPH_COLS
        && glyph
            .get(row as usize)
            .is_some_and(|bits| (bits >> (GLYPH_COLS - 1 - col)) & 1 == 1)
}

/// The two local glyph sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
    /// One pixel per cell, 5x7 cells; stands in for block, shade and slick.
    Large,
    /// 2x2 pixels per quadrant-block cell, 3x4 cells; stands in for tiny.
    Small,
}

impl Size {
    /// Cells covering `pixels` pixels along one axis.
    const fn cells(self, pixels: u32) -> u32 {
        match self {
            Self::Large => pixels,
            Self::Small => pixels.div_ceil(2),
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Large => "large",
            Self::Small => "small",
        }
    }

    /// What cell `(col, row)` of a glyph shows, or `None` when it is blank:
    /// blank glyph cells are not drawn, as upstream skips spaces.
    fn cell(self, glyph: Glyph, col: u32, row: u32) -> Option<&'static str> {
        match self {
            Self::Large => pixel(glyph, col, row).then_some("█"),
            Self::Small => {
                let (x, y) = (col * 2, row * 2);
                let mask = usize::from(pixel(glyph, x, y))
                    | (usize::from(pixel(glyph, x + 1, y)) << 1)
                    | (usize::from(pixel(glyph, x, y + 1)) << 2)
                    | (usize::from(pixel(glyph, x + 1, y + 1)) << 3);
                (mask != 0).then(|| QUADRANTS[mask])
            }
        }
    }
}

/// One `renderFontToFrameBuffer` call of the upstream demo.
#[derive(Clone, Copy, Debug)]
struct Sample {
    text: &'static str,
    x: u32,
    /// Page row of the sample's top edge.
    y: u32,
    size: Size,
    /// The sample's first upstream color.
    fg: u32,
}

/// Samples, one array per row of the page, top to bottom: upstream's strings,
/// order, x offsets and first colors. `FONTS` also has `#6464FF`, and HI,
/// 2025, COOL and STYLE have `#00FFFF`, `#80FF80`, `#6496C8` and `#FF64FF`
/// second colors; the single-plane bitmap has nothing to draw them on.
const ROWS: [&[(&str, u32, Size, u32)]; 12] = [
    &[("FONTS", 5, Size::Large, 0xFF_6464)],
    &[("TINY FONT DEMO", 5, Size::Small, 0xFF_FFFF)],
    &[("HELLO WORLD", 5, Size::Small, 0xFF_FF00)],
    &[("1234567890", 5, Size::Small, 0x00_FF00)],
    &[("!@#$%&*()+-=", 5, Size::Small, 0xFF_00FF)],
    &[("BLOCK FONT DEMO", 5, Size::Small, 0xFF_FFFF)],
    &[
        ("HI", 5, Size::Large, 0xFF_FF00),
        ("2025", 25, Size::Large, 0xFF_8000),
    ],
    &[("SHADE FONT DEMO", 5, Size::Small, 0xFF_FFFF)],
    &[("COOL", 5, Size::Large, 0xFF_C864)],
    &[("SLICK FONT DEMO", 5, Size::Small, 0xFF_FFFF)],
    &[("STYLE", 5, Size::Large, 0x64_FF64)],
    &[("ESC TO RETURN", 5, Size::Small, 0x80_8080)],
];

/// Place the samples: the first row at page row 1, one blank row between
/// rows and two before the last. The page ends one blank row after the last
/// sample, as upstream's 56-row page does. Returns the samples and the page
/// height.
fn layout() -> (Vec<Sample>, u32) {
    let mut samples = Vec::new();
    let mut y = 1u32;
    let mut bottom = y;
    for (index, row) in ROWS.iter().enumerate() {
        if index + 1 == ROWS.len() {
            y += 1;
        }
        for &(text, x, size, fg) in *row {
            samples.push(Sample {
                text,
                x,
                y,
                size,
                fg,
            });
            bottom = bottom.max(y + size.cells(GLYPH_ROWS));
        }
        y = bottom + 1;
    }
    (samples, bottom + 1)
}

/// `measureText`: the sample's width in cells and its count of characters
/// without a glyph.
fn measure(sample: &Sample) -> (u32, usize) {
    let advance = sample.size.cells(GLYPH_COLS);
    let count = sample.text.chars().count();
    let mut width = 0u32;
    let mut missing = 0usize;
    for (index, ch) in sample.text.chars().enumerate() {
        width += advance;
        if glyph_for(ch.to_ascii_uppercase()).is_none() {
            missing += 1;
        } else if index + 1 < count {
            width += LETTERSPACE;
        }
    }
    (width, missing)
}

/// Draw `sample` with its top edge at screen row `top`, which is negative
/// when the page is scrolled past it, following `renderFontToFrameBuffer`:
/// letters are upper-cased; a character without a glyph advances by the
/// space glyph's width and takes no letter spacing after it; drawing stops
/// at the first glyph that starts at or past the right edge; a glyph that
/// crosses the edge is clipped cell by cell; blank glyph cells keep what is
/// under them. Returns the number of glyphs started left of the right edge.
fn draw_sample(buffer: &mut OptimizedBuffer, sample: &Sample, top: i64) -> usize {
    let (width, height) = (buffer.width(), buffer.height());
    let style = Style::fg(Rgba::from_rgb_hex(sample.fg)).with_bg(SCREEN_BG);
    // Every local glyph, the space included, is GLYPH_COLS pixels wide.
    let advance = sample.size.cells(GLYPH_COLS);
    let rows = sample.size.cells(GLYPH_ROWS);
    let count = sample.text.chars().count();
    let mut x = sample.x;
    let mut drawn = 0usize;
    for (index, ch) in sample.text.chars().enumerate() {
        let Some(glyph) = glyph_for(ch.to_ascii_uppercase()) else {
            x += advance;
            continue;
        };
        if x >= width {
            break;
        }
        for row in 0..rows {
            let Ok(y) = u32::try_from(top + i64::from(row)) else {
                continue;
            };
            if y >= height {
                break;
            }
            for col in (0..advance).take_while(|col| x + col < width) {
                if let Some(cell) = sample.size.cell(glyph, col, row) {
                    buffer.draw_text(x + col, y, cell, style);
                }
            }
        }
        drawn += 1;
        x += advance;
        if index + 1 < count {
            x += LETTERSPACE;
        }
    }
    drawn
}

/// The page and the screen it is shown on.
struct FontsDemo {
    samples: Vec<Sample>,
    page_height: u32,
    width: u32,
    height: u32,
    scroll: u32,
}

impl FontsDemo {
    fn new(width: u32, height: u32) -> Self {
        let (samples, page_height) = layout();
        Self {
            samples,
            page_height,
            width,
            height,
            scroll: 0,
        }
    }

    /// `updateScrollPosition`: the offset stays within `0..=max_scroll()`.
    const fn max_scroll(&self) -> u32 {
        self.page_height.saturating_sub(self.height)
    }

    const fn scroll_up(&mut self) {
        let next = self.scroll.saturating_sub(SCROLL_STEP);
        let max = self.max_scroll();
        self.scroll = if next < max { next } else { max };
    }

    const fn scroll_down(&mut self) {
        let next = self.scroll + SCROLL_STEP;
        let max = self.max_scroll();
        self.scroll = if next < max { next } else { max };
    }

    /// Local addition: upstream keeps its first size and re-clamps on the
    /// next key; this example redraws at once and re-clamps here.
    const fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        let max = self.max_scroll();
        if self.scroll > max {
            self.scroll = max;
        }
    }

    /// Screen rows the page covers; any rows under them show `SCREEN_BG`.
    fn page_rows_on_screen(&self) -> u32 {
        self.page_height
            .saturating_sub(self.scroll)
            .min(self.height)
    }

    /// Samples with at least one row on screen.
    fn visible(&self) -> impl Iterator<Item = &Sample> {
        let (top, bottom) = (self.scroll, self.scroll + self.height);
        self.samples
            .iter()
            .filter(move |s| s.y < bottom && s.y + s.size.cells(GLYPH_ROWS) > top)
    }
}

fn render(buffer: &mut OptimizedBuffer, demo: &FontsDemo) {
    buffer.clear(SCREEN_BG);
    let page_rows = demo.page_rows_on_screen();
    buffer.fill_rect(0, 0, buffer.width(), page_rows, PAGE_BG);
    for sample in demo.visible() {
        draw_sample(buffer, sample, i64::from(sample.y) - i64::from(demo.scroll));
    }
    // The instructions do not scroll and are drawn over the page with no
    // background, so a space in them leaves the cell under it showing. As in
    // the pinned upstream core, a screen narrower than the 31-column text
    // wraps it onto the rows below row 1, and the negative `left` cuts the
    // start of every row. The pinned core also writes the character at
    // column -1 into the last column of the row above (0.5.14 does not);
    // that clipping defect is not copied.
    let style = Style::fg(INSTRUCTIONS_FG);
    let left = i64::from(buffer.width()) - INSTRUCTIONS_RIGHT;
    for (y, line) in (1u32..).zip(wrap_words(INSTRUCTIONS, buffer.width())) {
        for (offset, ch) in (0i64..).zip(line.chars()) {
            if let Ok(x) = u32::try_from(left + offset)
                && ch != ' '
            {
                buffer.draw_text(x, y, ch.encode_utf8(&mut [0; 4]), style);
            }
        }
    }
}

/// Word-wrap break characters, from `isAsciiWrapBreak` in upstream `utf8.zig`.
const WRAP_BREAKS: &[u8] = b" \t-/\\.,;:!?()[]{}";

/// The rows of the pinned upstream word wrap (`text-buffer-view.zig`) for
/// ASCII `text` at `width` columns. Text that fits is one row. Otherwise a
/// row ends after the last break character that fits in `width` together
/// with the break character itself, or at `width` when there is none.
fn wrap_words(text: &str, width: u32) -> impl Iterator<Item = &str> {
    let width = usize::try_from(width).map_or(usize::MAX, |w| w.max(1));
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = if rest.len() <= width {
            rest.len()
        } else {
            rest.as_bytes()
                .get(..width)
                .and_then(|head| head.iter().rposition(|b| WRAP_BREAKS.contains(b)))
                .map_or(width, |index| index + 1)
        };
        let (row, tail) = rest.split_at_checked(end)?;
        rest = tail;
        Some(row)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

/// `handleKeyPress` compares the key name only, so Shift does not change
/// what Up, Down, k and j do: J and K scroll as well.
fn handle_key(demo: &mut FontsDemo, key: KeyEvent) -> Flow {
    if key.event_type == KeyEventType::Release {
        return Flow::Continue;
    }
    if key.is_ctrl_c() || matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
        return Flow::Quit;
    }
    match key.code {
        KeyCode::Up => demo.scroll_up(),
        KeyCode::Down => demo.scroll_down(),
        KeyCode::Char(ch) => match ch.to_ascii_lowercase() {
            'k' => demo.scroll_up(),
            'j' => demo.scroll_down(),
            _ => {}
        },
        _ => {}
    }
    Flow::Continue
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
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let mut demo = FontsDemo::new(width, height);
    let mut applied_size = (term_w, term_h);
    let mut parser = InputParser::new();
    let mut pending = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        render(renderer.buffer(), &demo);
        renderer.present()?;

        // A zero-length read is the raw-mode timeout (100 ms), which is also
        // the tick that notices a terminal resize: the crate does not turn on
        // in-band resize reports, so the size is polled.
        let n = stdin.read(&mut buf)?;
        if let Ok(size) = terminal_size()
            && size != applied_size
        {
            applied_size = size;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
            let (width, height) = renderer.size();
            demo.resize(width, height);
        }

        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). On the raw-mode timeout the empty
        // feed releases a held lone ESC as the Escape key.
        let input = renderer.ingest(&buf[..n]);
        for event in pending.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    if handle_key(&mut demo, key) == Flow::Quit {
                        return Ok(());
                    }
                }
                Event::Resize(resize) => {
                    applied_size = (resize.width, resize.height);
                    renderer.resize(u32::from(resize.width), u32::from(resize.height))?;
                    let (width, height) = renderer.size();
                    demo.resize(width, height);
                }
                _ => {}
            }
        }
    }
}

/// One step of the headless script.
#[derive(Clone, Copy, Debug)]
enum ScriptAction {
    Start,
    Key(KeyEvent, usize),
    Resize(u32, u32),
}

/// The headless script: both scroll keys and their letter forms, past both
/// ends, a narrow resize with the page scrolled, a screen tall enough for the
/// whole page, and back to the starting size.
fn script(width: u32, height: u32) -> Vec<(&'static str, ScriptAction)> {
    let key = KeyEvent::key;
    let up = key(KeyCode::Up);
    let down = key(KeyCode::Down);
    vec![
        ("start", ScriptAction::Start),
        ("Down", ScriptAction::Key(down, 1)),
        ("j", ScriptAction::Key(key(KeyCode::Char('j')), 1)),
        ("k", ScriptAction::Key(key(KeyCode::Char('k')), 1)),
        ("Up", ScriptAction::Key(up, 1)),
        ("Up at the top", ScriptAction::Key(up, 1)),
        ("Down x30, past the end", ScriptAction::Key(down, 30)),
        (
            "J at the end",
            ScriptAction::Key(key(KeyCode::Char('J')), 1),
        ),
        ("resize to 40x10", ScriptAction::Resize(40, 10)),
        ("Down x30 at 40x10", ScriptAction::Key(down, 30)),
        ("resize to 120x80", ScriptAction::Resize(120, 80)),
        ("Down with the page on screen", ScriptAction::Key(down, 1)),
        ("resize back", ScriptAction::Resize(width, height)),
        ("K x2", ScriptAction::Key(key(KeyCode::Char('K')), 2)),
    ]
}

/// One line of evidence for the current state, read back from `buffer`.
/// `cut` counts samples on screen that pass the right edge. `tinted` counts
/// blank page cells whose background is not the page's black: a glyph
/// background leaking past its glyph. It stays zero. `below_page` counts the
/// screen rows past the end of the page, which show `SCREEN_BG`.
fn describe_step(label: &str, demo: &FontsDemo, buffer: &OptimizedBuffer) -> String {
    let last_row = (demo.scroll + demo.height).min(demo.page_height);
    let visible = demo.visible().count();
    let cut = demo
        .visible()
        .filter(|s| s.x + measure(s).0 > demo.width)
        .count();
    let lit = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
                && cell.content.as_char() != Some(' ')
        })
        .count();
    let page_rows = demo.page_rows_on_screen();
    let tinted = buffer
        .iter_cells()
        .filter(|&(_, y, cell)| {
            y < page_rows && cell.bg != PAGE_BG && cell.content.as_char().is_none_or(|ch| ch == ' ')
        })
        .count();
    let below_page = demo.height - page_rows;
    format!(
        "{label}: size={}x{} scroll={} max={} page_rows={}-{} samples={visible} cut={cut} lit={lit} tinted={tinted} below_page={below_page}",
        demo.width,
        demo.height,
        demo.scroll,
        demo.max_scroll(),
        demo.scroll,
        last_row.saturating_sub(1),
    )
}

fn run_headless(config: &Config) -> io::Result<()> {
    let width = u32::from(config.headless_size.0);
    let height = u32::from(config.headless_size.1);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut demo = FontsDemo::new(width, height);

    // The whole page at the headless width, as upstream's frame buffer holds it.
    let mut page = OptimizedBuffer::new(width, demo.page_height);
    page.clear(PAGE_BG);
    let mut sample_lines = Vec::with_capacity(demo.samples.len());
    for sample in &demo.samples {
        let drawn = draw_sample(&mut page, sample, i64::from(sample.y));
        let (text_width, missing) = measure(sample);
        sample_lines.push(format!(
            "\"{}\" {} x={} y={} width={text_width} height={} fg=#{:06X} missing_glyphs={missing} drawn={drawn}/{}",
            sample.text,
            sample.size.name(),
            sample.x,
            sample.y,
            sample.size.cells(GLYPH_ROWS),
            sample.fg,
            sample.text.chars().count() - missing,
        ));
    }
    let page_rows: Vec<String> = (0..page.height()).map(|row| row_text(&page, row)).collect();

    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render(&mut buffer, &demo);
    }
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let sample_rows: Vec<String> = (0..height.min(3))
        .map(|row| row_text(&buffer, row))
        .collect();

    let mut steps = Vec::new();
    for (label, action) in script(width, height) {
        match action {
            ScriptAction::Start => {}
            ScriptAction::Key(key, repeat) => {
                for _ in 0..repeat {
                    handle_key(&mut demo, key);
                }
            }
            ScriptAction::Resize(new_width, new_height) => demo.resize(new_width, new_height),
        }
        let mut frame = OptimizedBuffer::new(demo.width, demo.height);
        render(&mut frame, &demo);
        steps.push(describe_step(label, &demo, &frame));
    }

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"frames_rendered\": {},\n  \"page_height\": {},\n  \"samples\": {},\n  \"page_rows\": {},\n  \"non_space_cells\": {},\n  \"sample_rows\": {},\n  \"steps\": {}\n}}",
            frames,
            width,
            height,
            frames,
            demo.page_height,
            json_string_array(&sample_lines),
            json_string_array(&page_rows),
            non_space_cells,
            json_string_array(&sample_rows),
            json_string_array(&steps),
        );
    }

    Ok(())
}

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

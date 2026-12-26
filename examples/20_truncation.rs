//! Demo 20: Text Truncation
//!
//! Port of upstream `text-truncation-demo.ts` (anomalyco/opentui da5507e1): a
//! header, two columns of bordered panels sized as upstream's Yoga layout, and
//! a status footer. With truncation on and wrapping off, a line wider than its
//! panel is cut in the middle (`truncate_middle`); a line that fits is kept.
//!
//! Interactive (default): `t` toggles truncation (off at start, as upstream),
//! `w` cycles wrapping none, char, word, and panels follow terminal resizes.
//! Ctrl+C or `q` exits. Upstream's selection panel and `c` key are not ported;
//! its `r` key does nothing at the pinned commit (no `flexGrow` getter) and is left out.
//! Headless (`--headless`): reports rows read back from the painted
//! cells with truncation off and on, in both wrap modes, and at edge widths.
//!
//! Run with: cargo run --example `20_truncation`

use cellblit as opentui;
use opentui::buffer::{BoxOptions, BoxStyle, ClipRect};
use opentui::cell::CellContent;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::text::{StyledChunk, TextBuffer, TextBufferView, WrapMode};
use opentui::unicode::{
    display_width_with_method, graphemes_with_method, text_width, width_method,
};
use opentui::{GraphemePool, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "20_truncation - middle truncation and wrapping demo

USAGE:
    20_truncation [OPTIONS]

KEYS:
    t                       Toggle truncation
    w                       Cycle wrapping: none, char, word
    Ctrl+C, q               Exit

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

#[derive(Clone, Debug, Default)]
struct Config {
    headless: bool,
    headless_size: Option<(u16, u16)>,
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

const BG: Rgba = Rgba::from_rgb_hex(0x0D1117);
const PANEL_BG: Rgba = Rgba::from_rgb_hex(0x161B22);
const FRAME: Rgba = Rgba::from_rgb_hex(0x30363D);
const HEADER_FG: Rgba = Rgba::from_rgb_hex(0x58A6FF);
const FOOTER_FG: Rgba = Rgba::from_rgb_hex(0x8B949E);
// Upstream's named colors (`RGBA.ts`): cyan, yellow, magenta, green.
const CYAN: Rgba = Rgba::from_rgb_hex(0x00FFFF);
const YELLOW: Rgba = Rgba::from_rgb_hex(0xFFFF00);
const MAGENTA: Rgba = Rgba::from_rgb_hex(0xFF00FF);
const GREEN: Rgba = Rgba::from_rgb_hex(0x008000);

/// Upstream draws a three-cell ASCII ellipsis (`text-buffer-view.zig:181`).
const ELLIPSIS: &str = "...";
const ELLIPSIS_WIDTH: u32 = 3;
/// Rows and columns a bordered, padded panel spends outside its text.
const PANEL_CHROME: u32 = 4;
const PANELS_PER_COLUMN: usize = 3;

const LONG_LINE: &str = "This is a very long single line of text that will definitely exceed the width of most terminal windows and should be truncated when truncation is enabled";
const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvwxyz";
/// Emoji, kana, hanzi and hangul, all two cells wide, among narrow text.
const UNICODE_LINE: &str =
    "🌟 Unicode test: こんにちは世界 Hello World 你好世界 안녕하세요 🚀 More emoji: 🎨🎭🎪🎬🎮🎯";
const PARAGRAPH: &str = "This is a multiline text block that demonstrates how truncation works with word wrapping enabled. Each line that exceeds the viewport width will be truncated independently. Try resizing the terminal to see how it behaves!";
const FOUR_LINES: &str = "Line 1: This is a long line without wrapping\nLine 2: Another very long line that will be truncated when enabled\nLine 3: Short line\nLine 4: Yet another extremely long line with lots of text to demonstrate middle truncation behavior";
/// Base letters followed by combining accents, one cluster each.
const COMBINING: &str = "Cafe\u{301} cre\u{300}me bru\u{302}le\u{301}e nai\u{308}ve";

/// A run of panel text: characters, color (the panel's when `None`), bold.
type Run = (&'static str, Option<Rgba>, bool);

const fn plain(text: &'static str) -> Run {
    (text, None, false)
}

/// One bordered panel: title, colors, least height (upstream `minHeight`, or
/// its border and padding), whether it grows (`flexGrow: 1`), and its text.
struct Panel {
    title: &'static str,
    border: Rgba,
    fg: Rgba,
    min_height: u32,
    grows: bool,
    runs: &'static [Run],
}

#[rustfmt::skip]
const fn panel(title: &'static str, (border, fg): (u32, u32), min_height: u32, grows: bool, runs: &'static [Run]) -> Panel {
    let (border, fg) = (Rgba::from_rgb_hex(border), Rgba::from_rgb_hex(fg));
    Panel { title, border, fg, min_height, grows, runs }
}

/// The six panels in upstream order; the first three form the left column.
#[rustfmt::skip]
const PANELS: [Panel; 6] = [
    panel("Single Line Text 1", (0x58A6FF, 0xC9D1D9), 5, false, &[plain(LONG_LINE)]),
    panel("Single Line Text 2", (0x3FB950, 0x3FB950), 5, false, &[plain(ALPHABET)]),
    panel("Single Line Text 3 (Unicode)", (0xD29922, 0xD29922), 7, false, &[plain(UNICODE_LINE)]),
    panel("Multiline Text (Word Wrap)", (0xF778BA, 0xF778BA), 4, true, &[plain(PARAGRAPH)]),
    panel("Multiline Text", (0xBC8CFF, 0xBC8CFF), 4, true, &[plain(FOUR_LINES)]),
    panel("Styled Text with Truncation", (0xFF7B72, 0xC9D1D9), 4, true, &[
        ("Bold Cyan:", Some(CYAN), true), plain(" "),
        ("Yellow text", Some(YELLOW), false), plain(" "),
        ("and magenta", Some(MAGENTA), false), plain(" "),
        ("with green parts", Some(GREEN), false),
        plain(" and more styled text that goes on and on"),
    ]),
];

/// Edge widths for the headless report: name, text, and width bound.
#[rustfmt::skip]
const EDGE_CASES: [(&str, &str, u32); 9] = [
    ("fits", "short", 8), ("zero", ALPHABET, 0), ("one", ALPHABET, 1), ("three", ALPHABET, 3),
    ("four", ALPHABET, 4), ("five", ALPHABET, 5), ("wide-six", UNICODE_LINE, 6),
    ("wide-twenty", UNICODE_LINE, 20), ("combining", COMBINING, 11),
];
/// Wider than any edge bound, so a row that overran its bound would show.
const EDGE_SCRATCH_WIDTH: u32 = 24;

/// A run of text with its resolved style.
type Piece = (String, Style);

/// What the keys change: truncation on or off, and the wrap mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DemoState {
    truncate: bool,
    wrap: WrapMode,
}

/// Upstream starts with truncation off and no wrapping.
const START: DemoState = DemoState {
    truncate: false,
    wrap: WrapMode::None,
};

/// Upstream `cycleWrapMode`: none, then char, then word, then none.
const fn next_wrap(mode: WrapMode) -> WrapMode {
    match mode {
        WrapMode::None => WrapMode::Char,
        WrapMode::Char => WrapMode::Word,
        WrapMode::Word => WrapMode::None,
    }
}

const fn wrap_name(mode: WrapMode) -> &'static str {
    match mode {
        WrapMode::None => "NONE",
        WrapMode::Char => "CHAR",
        WrapMode::Word => "WORD",
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Area {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

const fn area(x: u32, y: u32, w: u32, h: u32) -> Area {
    Area { x, y, w, h }
}

/// Where one panel landed: its box, and the text area inside its padding.
#[derive(Clone, Copy, Debug)]
struct Placement {
    panel: usize,
    frame: Area,
    text: Area,
}

/// The screen split into header, content and footer, and the panel boxes.
struct Layout {
    header: Area,
    content: Area,
    footer: Area,
    panels: Vec<Placement>,
}

/// The style a panel gives unstyled text and the ellipsis.
const fn panel_style(panel: &Panel) -> Style {
    Style::fg(panel.fg).with_bg(PANEL_BG)
}

fn panel_pieces(panel: &Panel) -> Vec<Piece> {
    let pieces = panel.runs.iter().map(|&(text, fg, bold)| {
        let style = Style::fg(fg.unwrap_or(panel.fg)).with_bg(PANEL_BG);
        let style = if bold { style.with_bold() } else { style };
        (text.to_string(), style)
    });
    pieces.collect()
}

/// Split styled pieces at newlines into one list of pieces per line.
fn split_lines(pieces: &[Piece]) -> Vec<Vec<Piece>> {
    let mut lines: Vec<Vec<Piece>> = vec![Vec::new()];
    for (text, style) in pieces {
        for (index, part) in text.split('\n').enumerate() {
            if index > 0 {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut()
                && !part.is_empty()
            {
                line.push((part.to_string(), *style));
            }
        }
    }
    lines
}

/// Append one grapheme cluster, joining the last piece when styles match.
fn push_cluster(out: &mut Vec<Piece>, cluster: &str, style: Style) {
    match out.last_mut() {
        Some((text, last)) if *last == style => text.push_str(cluster),
        _ => out.push((cluster.to_string(), style)),
    }
}

fn line_width(line: &[Piece]) -> u32 {
    line.iter().map(|(text, _)| text_width(text)).sum()
}

/// How many of `widths`, taken in order, fit in `budget` columns.
fn fitting(widths: impl Iterator<Item = u32>, budget: u32) -> usize {
    let mut used = 0;
    widths
        .take_while(|w| {
            used += w;
            used <= budget
        })
        .count()
}

/// Cut one line to `width` columns in the middle, as upstream
/// `applyTruncation` (`text-buffer-view.zig:833-913`): a line that fits is
/// unchanged, a bound of 1 to 3 gives an empty line (upstream skips 0, where
/// nothing is drawn), and otherwise the prefix keeps `(width - 3) / 2`
/// columns, `...` follows, and the suffix keeps the rest. Upstream cuts by
/// column but draws no cluster that crosses a cut, so whole clusters match.
fn truncate_middle(line: &[Piece], width: u32, ellipsis_style: Style) -> Vec<Piece> {
    let method = width_method();
    let clusters: Vec<(&str, Style, u32)> = line
        .iter()
        .flat_map(|(text, style)| {
            graphemes_with_method(text, method)
                .map(move |g| (g, *style, display_width_with_method(g, method) as u32))
        })
        .collect();
    if clusters.iter().map(|c| c.2).sum::<u32>() <= width {
        return line.to_vec();
    }
    if width <= ELLIPSIS_WIDTH {
        return Vec::new();
    }

    let available = width - ELLIPSIS_WIDTH;
    let prefix_end = fitting(clusters.iter().map(|c| c.2), available / 2);
    let suffix_w = available - available / 2;
    let suffix_len = fitting(clusters.iter().rev().map(|c| c.2), suffix_w);
    // The sides cover fewer columns than the line, so they cannot overlap.
    let suffix_start = (clusters.len() - suffix_len).max(prefix_end);

    let mut out = Vec::new();
    for &(cluster, style, _) in &clusters[..prefix_end] {
        push_cluster(&mut out, cluster, style);
    }
    out.push((ELLIPSIS.to_string(), ellipsis_style));
    for &(cluster, style, _) in &clusters[suffix_start..] {
        push_cluster(&mut out, cluster, style);
    }
    out
}

/// Middle-truncate every line of `pieces` to `width` columns.
fn truncate_lines(pieces: &[Piece], width: u32, ellipsis_style: Style) -> Vec<Piece> {
    let mut out = Vec::new();
    for (index, line) in split_lines(pieces).iter().enumerate() {
        if index > 0 {
            out.push(("\n".to_string(), ellipsis_style));
        }
        out.extend(truncate_middle(line, width, ellipsis_style));
    }
    out
}

fn text_buffer(pieces: &[Piece]) -> TextBuffer {
    let chunks: Vec<StyledChunk<'_>> = pieces
        .iter()
        .map(|(text, style)| StyledChunk::new(text, *style))
        .collect();
    let mut buffer = TextBuffer::new();
    buffer.set_styled_text(&chunks);
    buffer
}

/// Lines and widest line of a panel's text at `width` columns, as upstream's
/// measure call, which measures width 0 unwrapped (`text-buffer-view.zig:933`).
fn measure(panel: &Panel, width: u32, wrap: WrapMode) -> (u32, u32) {
    let source = text_buffer(&panel_pieces(panel));
    let wrap = if width == 0 { WrapMode::None } else { wrap };
    let view = TextBufferView::new(&source).wrap_mode(wrap);
    let size = view.measure_for_dimensions(width, 1);
    let cells = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    (cells(size.line_count), cells(size.max_width))
}

/// Yoga's tolerance when it compares a layout value with a whole cell.
const YOGA_EPSILON: f64 = 1e-4;

/// Round a box edge to a cell, half up, as Yoga's `roundValueToPixelGrid`.
fn round_edge(value: f64) -> u32 {
    (value + 0.5 + YOGA_EPSILON).floor() as u32
}

/// Cells a Yoga text node covers from `start` for `size` (`PixelGrid.cpp:86-123`):
/// its start is floored, and its end is rounded up when `size` is fractional.
fn text_span(start: f64, size: f64) -> f64 {
    let end = if (YOGA_EPSILON..1.0 - YOGA_EPSILON).contains(&size.fract()) {
        (start + size - YOGA_EPSILON).ceil()
    } else {
        (start + size + YOGA_EPSILON).floor()
    };
    end - (start + YOGA_EPSILON).floor()
}

/// Sizes of flex items `(basis, least size, grows)` one cell apart, as Yoga's
/// `resolveFlexibleLength` (`CalculateLayout.cpp`, v3.2.1): spare space goes
/// to growing items equally; missing space comes out of each in proportion to
/// its basis, and an item held at its least size leaves the rest to the others.
fn flex_sizes<const N: usize>(available: u32, items: [(f64, f64, bool); N]) -> [f64; N] {
    let mut shrink: f64 = items.iter().map(|item| item.0).sum();
    let mut free = f64::from(available) - shrink - N.saturating_sub(1) as f64;
    if free < 0.0 {
        let mut held = 0.0;
        for (base, least, _) in items {
            if (free / shrink).mul_add(base, base) < least {
                (held, shrink) = (held + least - base, shrink - base);
            }
        }
        free -= held;
    }
    let growing = items.iter().filter(|item| item.2).count() as f64;
    items.map(|(base, least, grows)| {
        let size = match (free < 0.0, grows) {
            (true, _) if shrink > 0.0 => (free / shrink).mul_add(base, base),
            (true, _) => 0.0,
            (false, true) => base + free / growing,
            (false, false) => base,
        };
        size.max(least)
    })
}

/// A column's flex basis: its widest panel, with text measured and clamped to
/// `cap` columns as Yoga's at-most mode does (`native-renderable.zig:63-80`).
fn column_basis(first: usize, cap: u32, wrap: WrapMode) -> f64 {
    let panels = PANELS[first..first + PANELS_PER_COLUMN].iter();
    let widest = panels.map(|p| measure(p, cap, wrap).1.min(cap)).max();
    f64::from(widest.unwrap_or(0) + PANEL_CHROME)
}

/// Stack the panels from `PANELS[first]` down a column (`left`, `width`,
/// unrounded as Yoga leaves them) over `rows` (top, height). Line counts use
/// the fractional text width floored, as the measure call (`native-renderable.zig:63-80`).
fn place_column(col: (f64, f64), rows: (u32, u32), first: usize, wrap: WrapMode) -> Vec<Placement> {
    let ((left, width), chrome) = (col, f64::from(PANEL_CHROME));
    let text_w = (width - chrome).max(0.0);
    let panel = |i: usize| &PANELS[first + i];
    let measure_w = text_w.floor() as u32;
    let lines: [u32; PANELS_PER_COLUMN] =
        std::array::from_fn(|i| measure(panel(i), measure_w, wrap).0);
    let item = |i: usize| {
        let least = f64::from(panel(i).min_height);
        let base = f64::from(lines[i].saturating_add(PANEL_CHROME)).max(least);
        (base, least, panel(i).grows)
    };
    let sizes: [f64; PANELS_PER_COLUMN] = flex_sizes(rows.1, std::array::from_fn(item));
    // Text starts two cells inside the rounded box and rounds as a Yoga text
    // node, so the right column's text can run into its padding cell.
    let x = round_edge(left);
    let cells = text_span(left + 2.0, text_w).max(0.0) as u32;
    let (frame_w, mut top) = (round_edge(left + width) - x, f64::from(rows.0));
    let mut out = Vec::with_capacity(PANELS_PER_COLUMN);
    for (index, size) in sizes.into_iter().enumerate() {
        let y = round_edge(top);
        let frame = area(x, y, frame_w, round_edge(top + size) - y);
        // The text keeps its lines or shrinks to the space inside the padding;
        // text-node rounding can add up to two rows, into the padding and the
        // bottom border row. Upstream draws at least one (`Renderable.ts:1113`)
        // and keeps a border glyph under a text space; this renderer does not.
        let text_h = f64::from(lines[index]).min(size - chrome).max(0.0);
        let shown = text_span(top + 2.0, text_h).max(1.0) as u32;
        let (panel, text) = (first + index, area(x + 2, y + 2, cells, shown));
        out.push(Placement { panel, frame, text });
        top += size + 1.0;
    }
    out
}

/// Three-row header and footer around content with one cell of padding and
/// two columns one cell apart. Upstream's seven-row selection panel under the
/// footer is left out.
fn layout(width: u32, height: u32, wrap: WrapMode) -> Layout {
    let header_h = height.min(3);
    let footer_h = (height - header_h).min(3);
    let content = area(0, header_h, width, height - header_h - footer_h);
    let rows = (content.y + 1, content.h.saturating_sub(2));
    // Yoga bases each column on its widest text within the content width and
    // grows or shrinks both: an even split where both reach that width, else
    // uneven (upstream's boxes are 81 and 86 cells at 170x40, 36 and 37 in
    // word wrap at 76x31).
    let cap = width.saturating_sub(2 + PANEL_CHROME);
    let basis = |first| (column_basis(first, cap, wrap), 0.0, true);
    let bases = [basis(0), basis(PANELS_PER_COLUMN)];
    let [left_w, right_w] = flex_sizes(width.saturating_sub(2), bases);
    let columns = [
        ((1.0, left_w), 0),
        ((left_w + 2.0, right_w), PANELS_PER_COLUMN),
    ];
    let panels = columns.map(|(col, first)| place_column(col, rows, first, wrap));
    Layout {
        header: area(0, 0, width, header_h),
        content,
        footer: area(0, header_h + content.h, width, footer_h),
        panels: panels.concat(),
    }
}

fn header_pieces() -> Vec<Piece> {
    let text = "Text Truncation Demo - Press 'T' to toggle truncation";
    vec![(text.to_string(), Style::fg(HEADER_FG).with_bg(PANEL_BG))]
}

/// The status line, without upstream's `R: resize` and `C: clear selection`.
fn footer_pieces(state: DemoState) -> Vec<Piece> {
    let base = Style::fg(FOOTER_FG).with_bg(PANEL_BG);
    let key = Style::fg(CYAN).with_bg(PANEL_BG);
    let bold = |fg| Style::fg(fg).with_bg(PANEL_BG).with_bold();
    let status = if state.truncate {
        ("ENABLED", bold(GREEN))
    } else {
        ("DISABLED", bold(YELLOW))
    };
    let wrap_fg = if state.wrap == WrapMode::None {
        YELLOW
    } else {
        CYAN
    };
    #[rustfmt::skip]
    let parts = [
        ("Truncate: ", base), status, (" | Wrap: ", base), (wrap_name(state.wrap), bold(wrap_fg)),
        (" | ", base), ("T", key), (": toggle truncate | ", base), ("W", key),
        (": cycle wrap | ", base), ("Ctrl+C", key), (": exit", base),
    ];
    parts.map(|(text, style)| (text.to_string(), style)).into()
}

/// A bordered bar showing the first word-wrapped line of its text. The block
/// is centered by its widest line, the way Yoga centers a measured text node,
/// as in upstream's three-row header and footer.
fn draw_bar(buffer: &mut OptimizedBuffer, pool: &mut GraphemePool, bar: Area, pieces: &[Piece]) {
    if bar.w == 0 || bar.h == 0 {
        return;
    }
    let border = BoxStyle::single(Style::fg(FRAME).with_bg(PANEL_BG));
    let options = BoxOptions {
        fill: Some(PANEL_BG),
        ..BoxOptions::new(border)
    };
    buffer.draw_box_with_options(bar.x, bar.y, bar.w, bar.h, options);
    let inner_w = bar.w.saturating_sub(2);
    if inner_w == 0 || bar.h < 3 {
        return;
    }
    let source = text_buffer(pieces);
    let view = TextBufferView::new(&source)
        .viewport(0, 0, inner_w, 1)
        .wrap_mode(WrapMode::Word)
        .wrap_width(inner_w);
    let widest = u32::try_from(view.line_info().max_width).unwrap_or(inner_w);
    let offset = inner_w.saturating_sub(widest) / 2;
    let view = view.viewport(0, 0, inner_w - offset, 1);
    let (x, y) = ((bar.x + 1 + offset) as i32, (bar.y + 1) as i32);
    buffer.draw_text_buffer_view_with_pool(&view, pool, x, y);
}

/// A rounded panel with its title, and its text cut or wrapped per `state`.
fn draw_panel(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    placement: &Placement,
    state: DemoState,
) {
    let panel = &PANELS[placement.panel];
    let (frame, text) = (placement.frame, placement.text);
    let border = BoxStyle::rounded(Style::fg(panel.border).with_bg(PANEL_BG));
    let options = BoxOptions {
        fill: Some(PANEL_BG),
        title: Some(panel.title.to_string()),
        ..BoxOptions::new(border)
    };
    buffer.draw_box_with_options(frame.x, frame.y, frame.w, frame.h, options);
    if text.w == 0 || text.h == 0 {
        return;
    }

    let pieces = panel_pieces(panel);
    // Upstream cuts any laid-out line wider than the panel; wrapped ones fit.
    let shown = if state.truncate && state.wrap == WrapMode::None {
        truncate_lines(&pieces, text.w, panel_style(panel))
    } else {
        pieces
    };
    let source = text_buffer(&shown);
    let view = TextBufferView::new(&source)
        .viewport(0, 0, text.w, text.h)
        .wrap_mode(state.wrap)
        .wrap_width(text.w);
    buffer.draw_text_buffer_view_with_pool(&view, pool, text.x as i32, text.y as i32);
}

/// Draw the whole screen for `state` and return where everything landed.
fn render_scene(buffer: &mut OptimizedBuffer, pool: &mut GraphemePool, state: DemoState) -> Layout {
    let (width, height) = buffer.size();
    buffer.clear_with_pool(pool, BG);
    let layout = layout(width, height, state.wrap);

    draw_bar(buffer, pool, layout.header, &header_pieces());
    // Overflowing panels are cut where upstream paints the footer over them.
    let content = layout.content;
    buffer.push_scissor(ClipRect::new(0, content.y as i32, content.w, content.h));
    for placement in &layout.panels {
        draw_panel(buffer, pool, placement, state);
    }
    buffer.pop_scissor();
    draw_bar(buffer, pool, layout.footer, &footer_pieces(state));
    layout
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
    let mut state = START;

    let mut input = [0u8; 64];
    loop {
        // Poll the size so a resize reaches every panel's width, as upstream.
        if let Ok((w, h)) = terminal_size()
            && (u32::from(w), u32::from(h)) != renderer.size()
        {
            renderer.resize(u32::from(w), u32::from(h))?;
        }
        let (buffer, pool) = renderer.buffer_with_pool();
        render_scene(buffer, pool, state);
        renderer.present()?;

        // Take terminal probe replies out of the input, or one reads as a key
        // press (upstream #1034). A zero-length read is the raw-mode timeout,
        // so release bytes the filter holds mid-sequence.
        let n = io::stdin().read(&mut input)?;
        let pressed = if n > 0 {
            renderer.filter_input(&input[..n])
        } else {
            renderer.take_pending_input()
        };
        for byte in pressed {
            match byte {
                b't' | b'T' => state.truncate = !state.truncate,
                b'w' | b'W' => state.wrap = next_wrap(state.wrap),
                b'q' | b'Q' | 0x03 => return Ok(()),
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

/// The painted text of `w` cells of row `y` from column `x`, right-trimmed.
fn painted_row(buffer: &OptimizedBuffer, pool: &GraphemePool, x: u32, y: u32, w: u32) -> String {
    let mut out = String::new();
    for col in x..x.saturating_add(w) {
        if let Some(text) = buffer.cell_text(col, y, Some(pool)) {
            out.push_str(&text);
        }
    }
    out.trim_end().to_string()
}

/// The visible painted rows of one panel's text, trailing empty rows dropped.
fn panel_rows(
    buffer: &OptimizedBuffer,
    pool: &GraphemePool,
    layout: &Layout,
    at: &Placement,
) -> Vec<String> {
    let bottom = layout.content.y + layout.content.h;
    let text = at.text;
    let mut rows: Vec<String> = (text.y..text.y.saturating_add(text.h).min(bottom))
        .map(|y| painted_row(buffer, pool, text.x, y, text.w))
        .collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows
}

fn screen_rows(buffer: &OptimizedBuffer, pool: &GraphemePool) -> Vec<String> {
    let row = |y| painted_row(buffer, pool, 0, y, buffer.width());
    (0..buffer.height()).map(row).collect()
}

/// A descriptor per painted row, built from the cells, and the rows.
fn truncated_descriptors(
    buffer: &OptimizedBuffer,
    pool: &GraphemePool,
    layout: &Layout,
) -> (Vec<String>, Vec<String>) {
    let (mut descriptors, mut rows_out) = (Vec::new(), Vec::new());
    for placement in &layout.panels {
        let panel = &PANELS[placement.panel];
        let lines = split_lines(&panel_pieces(panel));
        let view_w = placement.text.w;
        let rows = panel_rows(buffer, pool, layout, placement);
        for (line, row) in rows.into_iter().enumerate() {
            let source_w = lines.get(line).map_or(0, |l| line_width(l));
            descriptors.push(format!(
                "panel=\"{}\" line={line} view_w={view_w} src_w={source_w} painted_w={} truncated={} text=\"{row}\"",
                panel.title,
                text_width(&row),
                source_w > view_w,
            ));
            rows_out.push(row);
        }
    }
    (descriptors, rows_out)
}

/// Paint each edge case as a panel line is painted, and read it back.
fn edge_descriptors() -> Vec<String> {
    let style = Style::fg(Rgba::from_rgb_hex(0xC9D1D9)).with_bg(PANEL_BG);
    let mut pool = GraphemePool::new();
    let mut scratch = OptimizedBuffer::new(EDGE_SCRATCH_WIDTH, 1);
    let mut out = Vec::with_capacity(EDGE_CASES.len());
    for (name, text, width) in EDGE_CASES {
        scratch.clear_with_pool(&mut pool, BG);
        let shown = truncate_lines(&[(text.to_string(), style)], width, style);
        if width > 0 {
            let source = text_buffer(&shown);
            let view = TextBufferView::new(&source).viewport(0, 0, width, 1);
            scratch.draw_text_buffer_view_with_pool(&view, &mut pool, 0, 0);
        }
        let row = painted_row(&scratch, &pool, 0, 0, EDGE_SCRATCH_WIDTH);
        out.push(format!(
            "case={name} w={width} src_w={} painted_w={} text=\"{row}\"",
            text_width(text),
            text_width(&row),
        ));
    }
    out
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size.unwrap_or((80, 24));
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(u32::from(width), u32::from(height));
    for _ in 0..frames {
        render_scene(&mut buffer, &mut pool, START);
    }
    let screen_start = json_string_array(&screen_rows(&buffer, &pool));

    let mut truncated = START;
    truncated.truncate = true;
    let layout = render_scene(&mut buffer, &mut pool, truncated);
    let screen_truncated = json_string_array(&screen_rows(&buffer, &pool));
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(
                cell.content,
                CellContent::Empty | CellContent::Continuation | CellContent::Char(' ')
            )
        })
        .count();
    let (break_points, sample_rows) = truncated_descriptors(&buffer, &pool, &layout);
    let points = json_string_array(&break_points);
    let samples = json_string_array(&sample_rows);

    // Wrapped lines fit their panel, so no ellipsis appears in either mode.
    let mut screen_wrapped = Vec::new();
    for wrap in [WrapMode::Char, WrapMode::Word] {
        render_scene(&mut buffer, &mut pool, DemoState { wrap, ..truncated });
        screen_wrapped.push(format!("truncate=true wrap={}", wrap_name(wrap)));
        screen_wrapped.extend(screen_rows(&buffer, &pool));
    }
    let screen_wrapped = json_string_array(&screen_wrapped);
    let edge_cases = json_string_array(&edge_descriptors());

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"break_points\": {points},\n  \"sample_rows\": {samples},\n  \"edge_cases\": {edge_cases},\n  \"non_space_cells\": {non_space_cells},\n  \"screen_start\": {screen_start},\n  \"screen_truncated\": {screen_truncated},\n  \"screen_wrapped\": {screen_wrapped}\n}}"
        );
    }
    Ok(())
}

fn invalid_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn parse_args(mut args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let value = args
                    .next()
                    .ok_or_else(|| invalid_input("missing value for --max-frames"))?;
                let frames = value.parse();
                config.max_frames =
                    Some(frames.map_err(|_| invalid_input("invalid --max-frames value"))?);
            }
            "--headless-size" => {
                let value = args
                    .next()
                    .ok_or_else(|| invalid_input("missing value for --headless-size"))?;
                config.headless_size = Some(parse_size(&value)?);
            }
            other => return Err(invalid_input(&format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
}

fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let invalid = || invalid_input("expected size in WxH format");
    let (w, h) = value.split_once('x').ok_or_else(invalid)?;
    let width = w.parse::<u16>().map_err(|_| invalid())?;
    let height = h.parse::<u16>().map_err(|_| invalid())?;
    Ok((width.max(1), height.max(1)))
}

fn json_string_array(values: &[String]) -> String {
    let quote = |value: &String| format!("\"{}\"", escape_json(value));
    let items: Vec<String> = values.iter().map(quote).collect();
    format!("[{}]", items.join(", "))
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

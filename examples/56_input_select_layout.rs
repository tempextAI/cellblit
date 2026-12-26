//! Demo 56: Input and Select Layout, a port of the upstream demo
//!
//! A header, two select lists side by side (colors and sizes, each option with
//! a description, and a scroll indicator when a list does not fit), a label
//! that repeats the typed text and both selections, a text input and a key-hint
//! footer. Layout, colors, keys and state rules come from the pinned upstream
//! source (`anomalyco/opentui` `da5507e1`, `input-select-layout-demo.ts` with
//! the `Select.ts`, `Input.ts` and `Box.ts` renderables it uses). The crate has
//! no select or input widget, so this example draws both with buffer
//! primitives and keeps their state itself.
//!
//! Keys: Tab and Shift+Tab move focus through the color list, the size list and
//! the input, starting on the color list. A focused list moves with Up/Down or
//! k/j, by five options with Shift+Up/Down, and wraps at both ends; Enter
//! selects the current option, which changes nothing on screen. The focused
//! input takes text up to 100 characters, Backspace, Delete or Ctrl+D,
//! Left/Right or Ctrl+B/F, Home/End or Ctrl+A/E, Ctrl+K and Ctrl+U. Ctrl+C
//! quits, as upstream; Esc, and `q` while a list has focus, also quit (local
//! additions). A resize lays the form out again and keeps every value.
//! Headless (`--headless`) replays a fixed key and resize script through
//! the same key handler and reads each step back from the rendered cells.
//!
//! Run with: cargo run --example `56_input_select_layout`

use cellblit as opentui;
use opentui::buffer::{BoxOptions, BoxStyle, ClipRect, TitleAlign};
use opentui::input::{
    Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType, KeyModifiers,
};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read, Write};

const HELP_TEXT: &str = "56_input_select_layout - input and select layout demo (port of upstream input-select-layout-demo.ts)

USAGE:
    56_input_select_layout [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS:
    Tab/Shift+Tab move focus; Up/Down or k/j move a list (Shift: five options);
    text edits the input; Ctrl+C or Esc quits, and q quits from a list.
";

const HEADER: &str = "INPUT & SELECT LAYOUT DEMO";
const FOOTER: &str = "TAB: focus next | SHIFT+TAB: focus prev | ARROWS/JK: navigate | ESC: quit";
const PLACEHOLDER: &str = "Type something here...";
/// The input's upstream `maxLength`.
const MAX_LENGTH: usize = 100;
/// Options moved by Shift+Up/Down; the upstream `fastScrollStep` default.
const FAST_STEP: usize = 5;
/// Focus index of the text input; 0 and 1 are the two lists.
const INPUT: usize = 2;
const FOCUS_NAMES: [&str; 3] = ["color", "size", "input"];

const fn rgb(hex: u32) -> Rgba {
    Rgba::from_rgb_hex(hex)
}

const WHITE: Rgba = rgb(0xFFFFFF);
/// The list panel, an unfocused list and an unfocused input.
const PANEL_BG: Rgba = rgb(0x1E293B);
const LIST_FOCUSED_BG: Rgba = rgb(0x2D3748);
const DESCRIPTION_FG: Rgba = rgb(0x94A3B8);
const INPUT_PANEL_BG: Rgba = rgb(0x0F172A);
const LABEL_FG: Rgba = rgb(0xF1F5F9);
const FIELD_FOCUSED_BG: Rgba = rgb(0x334155);

/// A box's fill (`None` keeps the parent's) and border color. The demo also
/// gives the list and input boxes a focused border color, but upstream boxes
/// are not focusable unless asked, so that color never shows.
type BoxColors = (Option<Rgba>, Rgba);
const HEADER_BOX: BoxColors = (Some(rgb(0x3B82F6)), rgb(0x2563EB));
const LIST_PANEL_BOX: BoxColors = (Some(PANEL_BG), rgb(0x475569));
const INNER_BOX: BoxColors = (None, rgb(0x475569));
const INPUT_PANEL_BOX: BoxColors = (Some(INPUT_PANEL_BG), rgb(0x334155));
const FOOTER_BOX: BoxColors = (Some(rgb(0x1E40AF)), rgb(0x1D4ED8));

/// One select list: its box title, its options (name and description) and
/// the background of its selected option.
struct List {
    title: &'static str,
    options: &'static [(&'static str, &'static str)],
    selected_bg: Rgba,
}

const LISTS: [List; 2] = [
    List {
        title: "Color Selection",
        options: &[
            ("Red", "A warm primary color"),
            ("Blue", "A cool primary color"),
            ("Green", "A natural color"),
            ("Purple", "A regal color"),
            ("Orange", "A vibrant color"),
            ("Teal", "A calming color"),
        ],
        selected_bg: rgb(0x3B82F6),
    },
    List {
        title: "Size Selection",
        options: &[
            ("Small", "Compact size (8px)"),
            ("Medium", "Standard size (12px)"),
            ("Large", "Big size (16px)"),
            ("Extra Large", "Huge size (20px)"),
        ],
        selected_bg: rgb(0x059669),
    },
];

#[derive(Clone, Debug, Default)]
struct Config {
    headless: bool,
    /// `None` means the default 80x24.
    headless_size: Option<(u16, u16)>,
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

/// The whole demo state: focus, each list's selected option, and the input's
/// text, cursor and horizontal scroll. The input counts one column per
/// character.
#[derive(Clone, Debug, Default)]
struct Form {
    focus: usize,
    selected: [usize; 2],
    value: Vec<char>,
    cursor: usize,
    scroll: usize,
}

impl Form {
    /// `Enter your text: "value" in Color (Size)`, the upstream label.
    fn label(&self) -> String {
        let mut text = String::from("Enter your text:");
        if !self.value.is_empty() {
            text.push_str(" \"");
            text.extend(&self.value);
            text.push('"');
        }
        let color = LISTS[0].options[self.selected[0]].0;
        let size = LISTS[1].options[self.selected[1]].0;
        format!("{text} in {color} ({size})")
    }

    /// Upstream `moveUp`/`moveDown` with `wrapSelection: true`: a move past
    /// either end lands on the opposite end.
    fn move_selection(&mut self, list: usize, down: bool, steps: usize) {
        let last = LISTS[list].options.len() - 1;
        let current = self.selected[list];
        self.selected[list] = if down {
            Some(current + steps)
                .filter(|&next| next <= last)
                .unwrap_or(0)
        } else {
            current.checked_sub(steps).unwrap_or(last)
        };
    }

    /// The upstream `Textarea` bindings this example ports. Other keys, such
    /// as Up/Down, word motion, selection or undo, leave the input alone.
    fn edit(&mut self, key: KeyEvent, width: usize) {
        let typing = !key.ctrl() && !key.alt();
        let ctrl = key.ctrl() && !key.alt();
        let plain = key.modifiers.is_empty();
        let len = self.value.len();
        match key.code {
            KeyCode::Char(c) if typing => {
                if len < MAX_LENGTH {
                    self.value.insert(self.cursor, c);
                    self.cursor += 1;
                }
            }
            KeyCode::Backspace if typing && self.cursor > 0 => {
                self.cursor -= 1;
                self.value.remove(self.cursor);
            }
            KeyCode::Delete if typing && self.cursor < len => {
                self.value.remove(self.cursor);
            }
            KeyCode::Char('d') if ctrl && self.cursor < len => {
                self.value.remove(self.cursor);
            }
            KeyCode::Left if plain => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Char('b') if ctrl => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right if plain => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Char('f') if ctrl => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home if plain => self.cursor = 0,
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::End if plain => self.cursor = len,
            KeyCode::Char('e') if ctrl => self.cursor = len,
            KeyCode::Char('k') if ctrl => self.value.truncate(self.cursor),
            KeyCode::Char('u') if ctrl => {
                self.value.drain(..self.cursor);
                self.cursor = 0;
            }
            _ => {}
        }
        self.follow_cursor(width);
    }

    /// Upstream `ensureCursorVisible` for a one-line view `width` columns
    /// wide: keep the cursor a fifth of the width away from either edge.
    fn follow_cursor(&mut self, width: usize) {
        if width == 0 {
            return;
        }
        let margin = (width / 5).max(1).min((width - 1) / 2);
        if self.cursor < self.scroll + margin {
            self.scroll = self.cursor.saturating_sub(margin);
        } else if self.cursor >= self.scroll + width - margin {
            self.scroll = self.cursor + margin + 1 - width;
        }
    }

    /// Upstream `setViewportSize` after a resize: drop scroll the text no
    /// longer needs, then bring the cursor back into view.
    fn fit_field(&mut self, width: usize) {
        self.scroll = self.scroll.min(self.value.len().saturating_sub(width));
        self.follow_cursor(width);
    }
}

/// Route one key as the upstream demo does: Tab and Shift+Tab move focus, and
/// every other key goes only to the focused control, so a control without
/// focus never changes. Returns `true` for a key that quits.
fn handle_key(form: &mut Form, key: KeyEvent, field_width: usize) -> bool {
    let plain = !key.ctrl() && !key.alt();
    let letter = plain && !key.shift();
    let step = if key.shift() { FAST_STEP } else { 1 };
    let list = form.focus;
    match key.code {
        _ if key.event_type == KeyEventType::Release => {}
        _ if key.is_ctrl_c() || key.code == KeyCode::Esc => return true,
        KeyCode::BackTab => form.focus = (form.focus + 2) % 3,
        KeyCode::Tab if key.shift() => form.focus = (form.focus + 2) % 3,
        KeyCode::Tab => form.focus = (form.focus + 1) % 3,
        _ if form.focus == INPUT => form.edit(key, field_width),
        KeyCode::Char('q') if letter => return true,
        KeyCode::Up if plain => form.move_selection(list, false, step),
        KeyCode::Down if plain => form.move_selection(list, true, step),
        KeyCode::Char('k') if letter => form.move_selection(list, false, 1),
        KeyCode::Char('j') if letter => form.move_selection(list, true, 1),
        // Enter is upstream's select-current: the demo answers its event by
        // writing the same label again.
        _ => {}
    }
    false
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

const fn rect(x: u32, y: u32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    const fn inner(self) -> Self {
        let Self { x, y, w, h } = self;
        rect(x + 1, y + 1, w.saturating_sub(2), h.saturating_sub(2))
    }
}

/// The upstream flex layout at one size: a 3-row header, the list panel on
/// the rows left over (at least 10), the 7-row input panel and a 3-row
/// footer, top to bottom. The two list boxes share the panel's inner width,
/// the left one taking an odd column, as the layout engine rounds it.
struct Layout {
    panel_h: u32,
    lists: [Rect; 2],
    input_y: u32,
    footer_y: u32,
}

fn layout(width: u32, height: u32) -> Layout {
    let panel_h = height.saturating_sub(13).max(10);
    let free = width.saturating_sub(6);
    let left_w = 2 + free.div_ceil(2);
    let right = rect(1 + left_w, 4, 2 + free / 2, panel_h - 2);
    Layout {
        panel_h,
        lists: [rect(1, 4, left_w, panel_h - 2), right],
        input_y: 3 + panel_h,
        footer_y: 10 + panel_h,
    }
}

/// Width of the input's one-row view at a terminal width.
const fn field_width(width: u32) -> usize {
    width.saturating_sub(4) as usize
}

/// Upstream word-wrap break characters (`isAsciiWrapBreak` in `utf8.zig`).
fn is_break(c: char) -> bool {
    " \t-/\\.,;:!?()[]{}".contains(c)
}

/// Upstream word wrap for one unstyled line, as the upstream demo draws it: a
/// line ends after the last break character that fits, a word that does not
/// fit starts the next line, and only a word longer than a whole line is cut
/// at the width.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut lines = Vec::new();
    let mut start = 0;
    while width > 0 && start < chars.len() {
        let end = if chars.len() - start <= width {
            chars.len()
        } else if let Some(at) = (start..start + width).rev().find(|&i| is_break(chars[i])) {
            at + 1
        } else {
            start + width
        };
        lines.push(chars[start..end].iter().collect());
        start = end;
    }
    lines
}

/// Fill `r` (when `fill` is given) and draw its single-line border with an
/// optional centered title. A filled upstream box draws its border over its
/// own background, so the border cells take the fill color.
fn panel(buffer: &mut OptimizedBuffer, r: Rect, (fill, border): BoxColors, title: &str) {
    if let Some(bg) = fill {
        buffer.fill_rect(r.x, r.y, r.w, r.h, bg);
    }
    let options = BoxOptions {
        title: (!title.is_empty()).then(|| title.to_string()),
        title_align: TitleAlign::Center,
        ..BoxOptions::new(BoxStyle::single(Style::fg(border)))
    };
    buffer.draw_box_with_options(r.x, r.y, r.w, r.h, options);
}

const fn clip(r: Rect) -> ClipRect {
    ClipRect::new(r.x as i32, r.y as i32, r.w, r.h)
}

/// The first option a list of `visible` rows shows: upstream
/// `updateScrollOffset` keeps the selection near the middle.
const fn scroll_offset(selected: usize, visible: usize, len: usize) -> usize {
    let centered = selected.saturating_sub(visible / 2);
    let last = len.saturating_sub(visible);
    if centered < last { centered } else { last }
}

/// Draw one upstream `SelectRenderable` into `r`: two rows per option (a
/// name with the `▶` marker on the selected one, then its description), the
/// selected option filled, and the scroll indicator when not all options fit.
fn draw_list(buffer: &mut OptimizedBuffer, r: Rect, index: usize, form: &Form) {
    let (list, selected) = (&LISTS[index], form.selected[index]);
    let focused = form.focus == index;
    buffer.push_scissor(clip(r));
    let bg = if focused { LIST_FOCUSED_BG } else { PANEL_BG };
    buffer.fill_rect(r.x, r.y, r.w, r.h, bg);
    let len = list.options.len();
    let visible = (r.h / 2).max(1) as usize;
    let offset = scroll_offset(selected, visible, len);
    for (row, (index, (name, description))) in
        (0..).zip(list.options.iter().enumerate().skip(offset).take(visible))
    {
        let y = r.y + 2 * row;
        if y + 1 >= r.y + r.h {
            break;
        }
        let chosen = index == selected;
        if chosen {
            buffer.fill_rect(r.x, y, r.w, 2, list.selected_bg);
        }
        let (marker, name_fg, description_fg) = match (chosen, focused) {
            (true, _) => ("▶ ", WHITE, rgb(0xCBD5E1)),
            (false, true) => ("  ", rgb(0xF7FAFC), DESCRIPTION_FG),
            (false, false) => ("  ", rgb(0xE2E8F0), DESCRIPTION_FG),
        };
        buffer.draw_text(r.x + 1, y, &format!("{marker}{name}"), Style::fg(name_fg));
        buffer.draw_text(r.x + 3, y + 1, description, Style::fg(description_fg));
    }
    if len > visible {
        let span = r.h.saturating_sub(2).max(1);
        let row = 1 + offset as u32 * span / (len - visible) as u32;
        let x = (r.x + r.w).saturating_sub(1);
        buffer.draw_text(x, r.y + row, "█", Style::fg(rgb(0x666666)));
    }
    buffer.pop_scissor();
}

/// Draw the input's one-row view into `r`: the placeholder while empty,
/// otherwise the text from the scroll column. Returns the cursor cell when
/// the input has focus, even below the screen, where the terminal keeps the
/// cursor on the last row as it does for upstream.
fn draw_field(buffer: &mut OptimizedBuffer, r: Rect, form: &Form) -> Option<(u32, u32)> {
    let focused = form.focus == INPUT;
    let bg = if focused { FIELD_FOCUSED_BG } else { PANEL_BG };
    buffer.fill_rect(r.x, r.y, r.w, r.h, bg);
    buffer.push_scissor(clip(r));
    if form.value.is_empty() {
        buffer.draw_text(r.x, r.y, PLACEHOLDER, Style::fg(rgb(0x64748B)));
    } else {
        let shown: String = form.value.iter().skip(form.scroll).collect();
        let fg = if focused { WHITE } else { LABEL_FG };
        buffer.draw_text(r.x, r.y, &shown, Style::fg(fg));
    }
    buffer.pop_scissor();
    let x = r.x + form.cursor.saturating_sub(form.scroll) as u32;
    focused.then_some((x, r.y))
}

/// Draw the whole form in upstream paint order (header, list panel, input
/// panel, footer) and return the cursor cell when the input has focus.
fn render(buffer: &mut OptimizedBuffer, form: &Form) -> Option<(u32, u32)> {
    let (width, height) = (buffer.width(), buffer.height());
    let lay = layout(width, height);
    let text_w = width.saturating_sub(2) as usize;
    buffer.clear(rgb(0x001122));

    // Header and footer text sit in a one-row box, so only the first wrapped
    // line shows.
    panel(buffer, rect(0, 0, width, 3), HEADER_BOX, "");
    if let Some(line) = wrap(HEADER, text_w).first() {
        buffer.draw_text(1, 1, line, Style::fg(WHITE));
    }

    panel(buffer, rect(0, 3, width, lay.panel_h), LIST_PANEL_BOX, "");
    for (index, list_box) in lay.lists.into_iter().enumerate() {
        panel(buffer, list_box, INNER_BOX, LISTS[index].title);
        draw_list(buffer, list_box.inner(), index, form);
    }

    panel(buffer, rect(0, lay.input_y, width, 7), INPUT_PANEL_BOX, "");
    let lines = wrap(&form.label(), text_w);
    let label_style = Style::fg(LABEL_FG).with_bg(INPUT_PANEL_BG);
    for (y, line) in (lay.input_y + 1..).zip(&lines) {
        buffer.draw_text(1, y, line, label_style);
    }
    // A long label pushes the input box down past the panel's bottom border,
    // as upstream's overflowing flex column does; the footer drawn next
    // covers whatever reaches it.
    let field_y = lay.input_y + 2 + lines.len() as u32;
    let field_box = rect(1, field_y, width.saturating_sub(2), 3);
    panel(buffer, field_box, INNER_BOX, "");
    let cursor = draw_field(buffer, field_box.inner(), form);

    panel(buffer, rect(0, lay.footer_y, width, 3), FOOTER_BOX, "");
    if let Some(line) = wrap(FOOTER, text_w).first() {
        buffer.draw_text(1, lay.footer_y + 1, line, Style::fg(rgb(0xDBEAFE)));
    }
    cursor
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        run_headless(&config)
    } else {
        run_interactive()
    }
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let mut form = Form::default();
    let mut applied = (term_w, term_h);
    let mut parser = InputParser::new();
    let mut pending = InputBuffer::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    let mut dirty = true;

    loop {
        // Draw only after a change, so an idle form writes nothing. The frame
        // leaves the cursor on its last cell, so it goes back to the input;
        // `set_cursor` does not flush, so stdout is flushed here.
        if dirty {
            let cursor = render(renderer.buffer(), &form);
            renderer.present()?;
            match cursor {
                Some((x, y)) => renderer.set_cursor(x, y, true)?,
                None => renderer.set_cursor(0, 0, false)?,
            }
            io::stdout().flush()?;
            dirty = false;
        }

        // A zero-length read is the raw-mode timeout (100 ms); the size is
        // polled then, as the crate does not turn on in-band resize reports.
        let n = stdin.read(&mut buf)?;
        let mut resize = terminal_size().ok().filter(|size| *size != applied);
        // Probe replies are taken out first (upstream anomalyco/opentui
        // #1034); on the timeout the empty feed releases a lone ESC.
        let input = renderer.ingest(&buf[..n]);
        for event in pending.feed(&input, &mut parser) {
            match event {
                Event::Key(key) => {
                    let width = field_width(renderer.size().0);
                    if handle_key(&mut form, key, width) {
                        return Ok(());
                    }
                    dirty = true;
                }
                Event::Resize(size) => resize = Some((size.width, size.height)),
                _ => {}
            }
        }
        if let Some(size) = resize {
            applied = size;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
            form.fit_field(field_width(u32::from(size.0)));
            dirty = true;
        }
    }
}

/// One step of the headless script.
enum Step {
    Keys(Vec<KeyEvent>),
    Resize(u32, u32),
}

fn keys(codes: &[KeyCode]) -> Step {
    Step::Keys(codes.iter().copied().map(KeyEvent::key).collect())
}

fn typed(text: &str) -> Step {
    Step::Keys(text.chars().map(KeyEvent::char).collect())
}

fn shift(code: KeyCode) -> Step {
    Step::Keys(vec![KeyEvent::new(code, KeyModifiers::SHIFT)])
}

fn ctrl(c: char) -> Step {
    Step::Keys(vec![KeyEvent::with_ctrl(KeyCode::Char(c))])
}

/// The headless script: both lists past both ends with single and fast
/// moves, letters sent to a list, list keys typed into the input, each ported
/// editing key, the 100-character limit, a long wrapped label, three resizes
/// with values set, and each way to quit.
fn script(width: u32, height: u32) -> Vec<(&'static str, Step)> {
    use KeyCode::{BackTab, Backspace, Char, Delete, Down, Enter, Esc, Left, Tab, Up};
    let lorem = "lorem ipsum dolor sit amet, ".repeat(4);
    let mut long = vec![KeyEvent::key(Tab)];
    long.extend(lorem.chars().map(KeyEvent::char));
    let ctrl_u_q = vec![KeyEvent::with_ctrl(Char('u')), KeyEvent::char('q')];
    let back_q = vec![KeyEvent::key(BackTab), KeyEvent::char('q')];
    vec![
        ("start", Step::Keys(Vec::new())),
        ("Down x2", keys(&[Down, Down])),
        ("Up x3, wrapping to the last color", keys(&[Up, Up, Up])),
        ("Shift+Down, wrapping to the first color", shift(Down)),
        ("k, wrapping to the last color", typed("k")),
        ("Enter on the color list", keys(&[Enter])),
        ("h and i on the color list", typed("hi")),
        ("Tab to the size list", keys(&[Tab])),
        ("j", typed("j")),
        ("Shift+Down, wrapping to the first size", shift(Down)),
        ("Up, wrapping to the last size", keys(&[Up])),
        ("Tab to the input", keys(&[Tab])),
        ("type Genesis", typed("Genesis")),
        ("j and k in the input", typed("jk")),
        ("Backspace x2", keys(&[Backspace, Backspace])),
        ("Left x3, Delete", keys(&[Left, Left, Left, Delete])),
        ("Up and Down in the input", keys(&[Up, Down])),
        ("Ctrl+A", ctrl('a')),
        ("Ctrl+E", ctrl('e')),
        ("Shift+Tab to the size list, Down", keys(&[BackTab, Down])),
        ("Tab, type 112 characters (100 are kept)", Step::Keys(long)),
        ("resize to 100x30", Step::Resize(100, 30)),
        ("resize to 60x20", Step::Resize(60, 20)),
        ("Ctrl+U, then q types into the input", Step::Keys(ctrl_u_q)),
        ("resize to the start size", Step::Resize(width, height)),
        ("Shift+Tab, q on the size list", Step::Keys(back_q)),
        ("Esc", keys(&[Esc])),
        ("Ctrl+C", ctrl('c')),
    ]
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size.unwrap_or((80, 24));
    let (width, height) = (u32::from(width), u32::from(height));
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut form = Form::default();
    let mut buffer = OptimizedBuffer::new(width, height);
    for _ in 0..frames {
        render(&mut buffer, &form);
    }
    let initial_frame: Vec<String> = (0..height)
        .map(|y| row_text(&buffer, 0, y, width))
        .collect();
    let non_space_cells = initial_frame.concat().chars().filter(|c| *c != ' ').count();

    let mut steps = Vec::new();
    for (step, action) in script(width, height) {
        let mut quit = false;
        match action {
            Step::Keys(keys) => {
                for key in keys {
                    quit |= handle_key(&mut form, key, field_width(buffer.width()));
                }
            }
            Step::Resize(w, h) => {
                buffer.resize(w, h);
                form.fit_field(field_width(w));
            }
        }
        let cursor = render(&mut buffer, &form);
        steps.push(record_step(step, &form, quit, &buffer, cursor));
    }

    if config.headless_dump_json {
        let (initial, steps) = (json_list(&initial_frame), steps.join(",\n"));
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"non_space_cells\": {non_space_cells},\n  \"initial_frame\": {initial},\n  \"steps\": [\n{steps}\n  ]\n}}"
        );
    }

    Ok(())
}

/// One script step as a JSON object: the state, then what the screen shows,
/// read back from the rendered cells.
fn record_step(
    step: &str,
    form: &Form,
    quit: bool,
    buffer: &OptimizedBuffer,
    cursor: Option<(u32, u32)>,
) -> String {
    let (width, height) = (buffer.width(), buffer.height());
    let lay = layout(width, height);
    let (value, focus): (String, _) = (form.value.iter().collect(), FOCUS_NAMES[form.focus]);
    let (color, size) = (
        LISTS[0].options[form.selected[0]].0,
        LISTS[1].options[form.selected[1]].0,
    );
    let (cursor_at, scroll) = (form.cursor, form.scroll);
    let state = format!(
        "focus={focus} color={color} size={size} value={value:?} cursor={cursor_at} scroll={scroll} quit={quit} screen={width}x{height}"
    );
    // The input box is found from the cells: the first corner under the label.
    let box_top = (lay.input_y + 1..height).find(|&y| char_at(buffer, 1, y) == Some('┌'));
    let label_end = box_top.map_or(height, |top| top - 1);
    let label: Vec<String> = (lay.input_y + 1..label_end)
        .map(|y| row_text(buffer, 1, y, width.saturating_sub(2)))
        .filter(|row| !row.is_empty())
        .collect();
    let field_row = box_top.map(|top| top + 1);
    let field_w = width.saturating_sub(4);
    let input = field_row.map_or_else(String::new, |y| row_text(buffer, 2, y, field_w));
    // A control looks focused when its background is the focused one.
    let mut focus_seen: Vec<&str> = (0..2)
        .filter(|&index| {
            let r = lay.lists[index].inner();
            (r.y..r.y + r.h)
                .filter_map(|y| buffer.get(r.x, y).map(|cell| cell.bg))
                .find(|bg| *bg != LISTS[index].selected_bg)
                == Some(LIST_FOCUSED_BG)
        })
        .map(|index| FOCUS_NAMES[index])
        .collect();
    if field_row.and_then(|y| buffer.get(2, y)).map(|cell| cell.bg) == Some(FIELD_FOCUSED_BG) {
        focus_seen.push(FOCUS_NAMES[INPUT]);
    }
    let lists = lay.lists.map(|r| read_list(buffer, r.inner()));
    let cursor = cursor.map_or_else(|| "hidden".to_string(), |(x, y)| format!("{x},{y}"));
    format!(
        "    {{\"step\": \"{}\", \"state\": \"{}\", \"focus_seen\": \"{}\", \"lists\": {}, \"label\": {}, \"input\": \"{}\", \"cursor\": \"{cursor}\"}}",
        escape_json(step),
        escape_json(&state),
        focus_seen.join(","),
        json_list(&lists),
        json_list(&label),
        escape_json(&input),
    )
}

/// `▶ Red, Blue, Green | bar row 1`: the option names a list shows, read
/// from its name rows, and the row of its scroll indicator.
fn read_list(buffer: &OptimizedBuffer, r: Rect) -> String {
    let names: Vec<String> = (0..r.h)
        .step_by(2)
        .map(|row| row_text(buffer, r.x + 1, r.y + row, r.w.saturating_sub(2)))
        .filter(|name| !name.is_empty())
        .collect();
    let bar_x = (r.x + r.w).saturating_sub(1);
    let bar = (0..r.h).find(|&row| char_at(buffer, bar_x, r.y + row) == Some('█'));
    let bar = bar.map_or_else(String::new, |row| format!(" | bar row {row}"));
    format!("{}{bar}", names.join(", "))
}

fn char_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<char> {
    buffer.get(x, y).and_then(|cell| cell.content.as_char())
}

/// The text of `w` cells from (`x`, `y`), trimmed at both ends.
fn row_text(buffer: &OptimizedBuffer, x: u32, y: u32, w: u32) -> String {
    let text: String = (x..x + w)
        .map(|col| char_at(buffer, col, y).unwrap_or(' '))
        .collect();
    text.trim().to_string()
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn flag_value(args: &mut impl Iterator<Item = String>, flag: &str) -> io::Result<String> {
    args.next()
        .ok_or_else(|| invalid(&format!("missing value for {flag}")))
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
                let value = flag_value(&mut args, "--max-frames")?;
                let frames = value.parse().map_err(|_| invalid("bad --max-frames"))?;
                config.max_frames = Some(frames);
            }
            "--headless-size" => {
                let value = flag_value(&mut args, "--headless-size")?;
                config.headless_size = Some(parse_size(&value)?);
            }
            other => return Err(invalid(&format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
}

fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let (w, h) = value
        .split_once('x')
        .ok_or_else(|| invalid("expected size in WxH format"))?;
    let width = w.parse::<u16>().map_err(|_| invalid("invalid width"))?;
    let height = h.parse::<u16>().map_err(|_| invalid("invalid height"))?;
    Ok((width.max(1), height.max(1)))
}

fn json_list(values: &[String]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|value| format!("\"{}\"", escape_json(value)))
        .collect();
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

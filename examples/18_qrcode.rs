//! Demo 18: QR Code — port of the pinned upstream `qrcode-demo.ts`
//!
//! A one-line URL field above a QR code painted as the pinned `QRCodeRenderable` paints it:
//! half-block glyphs, a quiet zone of four or more modules, and the largest scale up to the cap
//! that fits, centred; when none fits, "Resize terminal for QR" replaces the code. Ctrl+N preset,
//! Ctrl+T theme, Ctrl+A toggles the panel (error correction, scale cap, quiet zone), Tab and
//! Shift+Tab focus, Up/Down or k/j (Shift for five) on a select, wrapping. The field takes the
//! pinned textarea keys that need no selection or mouse (`Demo::edit`). As pinned, it asks for
//! `modifyOtherKeys`, then kitty keyboard flags after a reply. Esc and Ctrl+C quit; `q` is text.
//! Headless replays a fixed script through the same key handler.
//!
//! Run with: cargo run --example `18_qrcode` --features qrcode

use cellblit as opentui;
use opentui::input::{
    Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType, KeyModifiers,
};
use opentui::qrcode::{render_qrcode, render_qrcode_fullblock, render_qrcode_quarterblock};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use qrcode::bits::Bits;
use qrcode::optimize::Segment;
use qrcode::types::Mode::{Alphanumeric, Byte, Numeric};
use qrcode::{Color, EcLevel, QrCode, QrResult, Version};
use std::io::{self, Read, Write};
use std::{env, ops::Range};

const HELP_TEXT: &str = "18_qrcode - QR code demo (port of the pinned upstream qrcode-demo)
USAGE: 18_qrcode [-h] [--headless [--headless-dump-json] [--headless-size WxH] [--max-frames N]]";

#[derive(Clone, Debug, Default)]
#[rustfmt::skip]
struct Config { headless: bool, headless_dump_json: bool, headless_size: Option<(u16, u16)>, max_frames: Option<u64> }

#[rustfmt::skip]
const PRESET_URLS: [&str; 8] = [
    "https://tempext.ai/cellblit/", "https://github.com/tempextAI/cellblit", "https://docs.rs/cellblit",
    "https://tempextai.github.io/cellblit/", "https://www.iso.org/standard/83389.html",
    "https://en.wikipedia.org/wiki/ANSI_art", "https://matrix.org", "https://github.com/topics/tui",
];

/// Colour roles, in the field order of the pinned `DemoTheme`.
#[derive(Clone, Copy)]
#[rustfmt::skip]
enum Role {
    Background, Panel, PanelAlt, Accent, Accent2, Text, Muted,
    InputBg, InputFocusedBg, SelectionBg, QrFg, QrBg, QrFallback,
}

/// The twelve pinned themes, one row each in `Role` order.
#[rustfmt::skip]
const THEMES: [[u32; 13]; 12] = [
    [0x282a36, 0x343746, 0x44475a, 0xff79c6, 0xbd93f9, 0xf8f8f2, 0xbfbfbf, 0x1e1f29, 0x44475a, 0x6272a4, 0x5b2154, 0xffd6f1, 0xff79c6], // Dracula
    [0x1a1b26, 0x24283b, 0x292e42, 0x7aa2f7, 0xbb9af7, 0xc0caf5, 0xa9b1d6, 0x16161e, 0x2f3549, 0x3b4261, 0x1d4f91, 0xd8e6ff, 0x7aa2f7], // Tokyo Night
    [0x1e1e2e, 0x313244, 0x45475a, 0xcba6f7, 0xf5c2e7, 0xcdd6f4, 0xa6adc8, 0x181825, 0x45475a, 0x585b70, 0x6c3f99, 0xead7ff, 0xcba6f7], // Catppuccin Mocha
    [0x2d2a2e, 0x403e41, 0x4a474b, 0xffd866, 0xff6188, 0xfcfcfa, 0xc1c0c0, 0x221f22, 0x4a474b, 0x5b595c, 0x7a5010, 0xffe89a, 0xffd866], // Monokai Pro
    [0x262335, 0x2b213a, 0x34294f, 0xff7edb, 0x36f9f6, 0xf92aad, 0xc792ea, 0x1f1b2d, 0x34294f, 0x614d85, 0x80306f, 0xffd1f5, 0xff7edb], // SynthWave '84
    [0x0b1026, 0x111936, 0x1c2550, 0xfcee0a, 0x00f0ff, 0xfcee0a, 0x8ee6ff, 0x070b1a, 0x1c2550, 0x005f73, 0x4f4800, 0xfff36b, 0xfcee0a], // Cyberpunk 2077
    [0x2e3440, 0x3b4252, 0x434c5e, 0x88c0d0, 0xb48ead, 0xeceff4, 0xd8dee9, 0x242933, 0x434c5e, 0x5e81ac, 0x2f5f73, 0xc9edf5, 0x88c0d0], // Nord Aurora
    [0x282828, 0x3c3836, 0x504945, 0xfabd2f, 0xfe8019, 0xfbf1c7, 0xd5c4a1, 0x1d2021, 0x504945, 0x665c54, 0x6b4b00, 0xf3d38b, 0xfabd2f], // Gruvbox Material
    [0x1f1f28, 0x2a2a37, 0x363646, 0x7e9cd8, 0xff9e3b, 0xdcd7ba, 0xc8c093, 0x16161d, 0x363646, 0x54546d, 0x304f8a, 0xd7e4ff, 0x7e9cd8], // Kanagawa Wave
    [0x232136, 0x2a273f, 0x393552, 0xeb6f92, 0xc4a7e7, 0xe0def4, 0x908caa, 0x1f1d2e, 0x393552, 0x44415a, 0x83394f, 0xffd6df, 0xeb6f92], // Rosé Pine Moon
    [0x282c34, 0x31353f, 0x3e4451, 0x61afef, 0xc678dd, 0xabb2bf, 0x828997, 0x21252b, 0x3e4451, 0x3f5873, 0x245f8f, 0xd6ecff, 0x61afef], // One Dark Pro
    [0x011627, 0x0b2942, 0x16324f, 0x82aaff, 0xc792ea, 0xd6deeb, 0x7fdbca, 0x010d18, 0x16324f, 0x1d3b53, 0x0b4f85, 0xd6e8ff, 0x82aaff], // Night Owl
];

/// A select as pinned: label, first row in the panel, options as (value, text).
type Select = (&'static str, u32, &'static [(u32, &'static str)]);
/// The panel's selects, levels as indexes into `LEVELS`; they start on M, 8, 4.
#[rustfmt::skip]
const SELECTS: [Select; 3] = [
    ("Error correction", 0, &[(0, "L - 7% smallest"), (1, "M - 15% balanced"), (2, "Q - 25% durable"), (3, "H - 30% strongest")]),
    ("Scale cap", 6, &[(1, "Max scale 1"), (2, "Max scale 2"), (4, "Max scale 4"), (8, "Max scale 8"), (12, "Max scale 12")]),
    ("Quiet zone", 13, &[(4, "Quiet 4 ISO min"), (5, "Quiet 5"), (6, "Quiet 6"), (8, "Quiet 8 wide")]),
];
const LEVELS: [EcLevel; 4] = [EcLevel::L, EcLevel::M, EcLevel::Q, EcLevel::H];
const FOOTER: &str = "Tab focus | Ctrl+N next URL | Ctrl+T theme | Ctrl+A advanced | Esc quits";
const FALLBACK: &str = "Resize terminal for QR";
/// Width of the advanced panel, border and padding included.
const PANEL_WIDTH: u32 = 34;
/// Rows of panel content: three labels, thirteen options and two gaps.
const PANEL_ROWS: u32 = 18;
/// Options skipped by Shift+Up/Down; the pinned `fastScrollStep` default.
const FAST_STEP: usize = 5;
/// Quadrant glyphs by dark quarters: bits top left, top right, bottom left, bottom right.
const QUADRANTS: &str = " ▘▝▀▖▌▞▛▗▚▐▜▄▙▟█";

/// A QR code as a square grid of modules in row order, `true` for dark.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Modules(Vec<bool>);

impl Modules {
    /// Modules per side.
    const fn size(&self) -> u32 {
        self.0.len().isqrt() as u32
    }

    /// Whether module (`x`, `y`) is dark; anything outside the grid is light.
    fn get(&self, x: i64, y: i64) -> bool {
        let size = i64::from(self.size());
        (0..size).contains(&x) && (0..size).contains(&y) && self.0[(y * size + x) as usize]
    }
}

fn glyph(cell: &Cell) -> char {
    cell.content.as_char().unwrap_or(' ')
}

fn modules(code: &QrCode) -> Modules {
    Modules(code.to_colors().iter().map(|c| *c == Color::Dark).collect())
}

/// The pinned `makeOptimizedSegmentsInternal` with Kanji off: the split of `text` into numeric,
/// alphanumeric and byte runs with the fewest bits at version `v`, the first found on a tie, with
/// the 12-bit UTF-8 ECI header counted once a byte run is in. Returns the runs and that flag.
fn split(text: &str, v: Version) -> (Vec<Segment>, bool) {
    let (mut at, chars): (Vec<usize>, Vec<char>) = text.char_indices().unzip();
    at.push(text.len());
    let alnum = |c: char| c.is_ascii_digit() || c.is_ascii_uppercase() || " $%*+-./:".contains(c);
    // best[used][j]: the fewest bits for the first `j` characters, and the
    // start, `used` and mode of the last run; `used` is 1 after a byte run.
    let mut best = [0, 1].map(|_| vec![(usize::MAX, 0, 0, Byte); at.len()]);
    best[0][0].0 = 0;
    for (i, used) in (0..chars.len()).flat_map(|i| [(i, 0), (i, 1)]) {
        let from = best[used][i].0;
        for mode in [Numeric, Alphanumeric, Byte] {
            let to = used.max(usize::from(mode == Byte));
            for (j, c) in (i + 1..at.len()).zip(&chars[i..]) {
                let (begin, end) = (at[i], at[j]);
                let ok = mode == Byte || c.is_ascii_digit() || (mode == Alphanumeric && alnum(*c));
                if from == usize::MAX || !ok || (end - begin) >> mode.length_bits_count(v) > 0 {
                    break;
                }
                let bits = from + 12 * (to - used) + Segment { mode, begin, end }.encoded_len(v);
                if bits < best[to][j].0 {
                    best[to][j] = (bits, i, used, mode);
                }
            }
        }
    }
    let (mut j, mut runs) = (chars.len(), Vec::new());
    let mut used = usize::from(best[1][j].0 < best[0][j].0);
    let eci = used == 1;
    while j > 0 {
        let (_, i, before, mode) = best[used][j];
        let (begin, end) = (at[i], at[j]);
        runs.insert(0, Segment { mode, begin, end });
        (j, used) = (i, before);
    }
    (runs, eci)
}

/// Encode `payload` as the pinned `QRCode.encodeText` does at `LEVELS[level]`: the split above,
/// once per version range (1-9, 10-26, 27-40); the smallest version that holds it, then the
/// strongest level that still fits it (`boostEcl`). Returns the modules and the level used.
fn encode(payload: &str, level: usize) -> Result<(Modules, usize), String> {
    let splits = [1, 10, 27].map(|v| split(payload, Version::Normal(v)));
    let fit = |version: i16, ec: EcLevel| -> QrResult<Bits> {
        let (runs, eci) = &splits[(version as usize + 7) / 17];
        let mut bits = Bits::new(Version::Normal(version));
        eci.then(|| bits.push_eci_designator(26)).transpose()?;
        bits.push_segments(payload.as_bytes(), runs.iter().copied())?;
        bits.push_terminator(ec).map(|()| bits)
    };
    let name = char::from(b"LMQH"[level]);
    let too_long = || format!("{} bytes do not fit at level {name}", payload.len());
    let version = (1..=40).find(|v| fit(*v, LEVELS[level]).is_ok());
    let version = version.ok_or_else(too_long)?;
    let boost = |l: usize| Some((l, fit(version, LEVELS[l]).ok()?));
    let (level, bits) = (level..4).rev().find_map(boost).ok_or_else(too_long)?;
    let code = QrCode::with_bits(bits, LEVELS[level]).map_err(|e| e.to_string())?;
    Ok((modules(&code), level))
}

/// A painted code's scale (0 for the fallback text), x offset, and y offset in pixels.
type QrPaint = (u32, u32, u32);
/// One step of the headless script: keys, then a resize.
type Step = (Vec<KeyEvent>, Option<(u32, u32)>);

/// What a code is built from: the payload, each select's option and the theme.
/// The pinned `updateQRCode` applies them together, when the payload encodes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Inputs {
    payload: String,
    selected: [usize; 3],
    theme: usize,
}

impl Inputs {
    /// The selected value of select `select`.
    const fn value(&self, select: usize) -> u32 {
        SELECTS[select].2[self.selected[select]].0
    }

    const fn color(&self, role: Role) -> Rgba {
        Rgba::from_rgb_hex(THEMES[self.theme % THEMES.len()][role as usize])
    }

    fn summary(&self) -> String {
        let level = char::from(b"LMQH"[self.selected[0]]);
        let (cap, quiet) = (self.value(1), self.value(2));
        format!("level={level} cap={cap} quiet={quiet} theme={}", self.theme)
    }
}

/// Characters after which the pinned `findWrapBreaks` puts a word boundary.
const BREAKS: &str = " \t-/\\.,;:!?()[]{}\u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{202f}\u{205f}\u{3000}\u{200b}\u{ad}\u{2010}\u{3001}\u{3002}\u{ff01}\u{ff0c}\u{ff1a}\u{ff1f}";

#[derive(Default)]
struct Demo {
    width: u32,
    height: u32,
    text: Vec<char>,
    cursor: usize,
    /// The column Up and Down aim for, kept across consecutive vertical moves.
    desired: Option<usize>,
    /// Undo and redo stacks of (text, cursor), and the last restored cursor.
    history: [Vec<(Vec<char>, usize)>; 2],
    restored: Option<usize>,
    preset: usize,
    advanced: bool,
    /// `None` for the field, else the focused select.
    focus: Option<usize>,
    panel_scroll: u32,
    /// The active payload, the selects and the theme as they are now.
    live: Inputs,
    /// What the code on screen was built from; its modules and boosted level.
    shown: Inputs,
    code: (Modules, usize),
    /// The inputs last encoded, so a failing payload is not retried each frame.
    tried: Inputs,
    error: Option<String>,
}

impl Demo {
    /// The first preset at level M, scale cap 8 and quiet zone 4, encoded.
    fn new(width: u32, height: u32) -> io::Result<Self> {
        let mut demo = Self::default();
        (demo.width, demo.height, demo.live.selected) = (width, height, [1, 3, 0]);
        demo.text = PRESET_URLS[0].chars().collect();
        demo.sync();
        let error = demo.error.take().map(io::Error::other);
        error.map_or(Ok(demo), Err)
    }

    /// Rebuild the code when an input changed, from the trimmed field or else the preset URL. A
    /// payload that does not encode keeps the last code and its level, cap, quiet zone, colours.
    fn sync(&mut self) {
        let text: String = self.text.iter().collect();
        let trimmed = Some(text.trim()).filter(|t| !t.is_empty());
        self.live.payload = trimmed.unwrap_or(PRESET_URLS[self.preset]).to_string();
        if self.live != self.tried {
            match encode(&self.live.payload, self.live.selected[0]) {
                Ok(code) => (self.code, self.shown, self.error) = (code, self.live.clone(), None),
                Err(error) => self.error = Some(error),
            }
            self.tried = self.live.clone();
        }
    }

    /// Apply one key; `false` means quit. The demo's keys win, as pinned.
    fn handle_key(&mut self, key: KeyEvent) -> bool {
        let release = key.event_type == KeyEventType::Release;
        if release || key.is_ctrl_c() || key.code == KeyCode::Esc {
            return release;
        }
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                let order = &[None, Some(0), Some(1), Some(2)][..if self.advanced { 4 } else { 1 }];
                let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
                let back = key.code == KeyCode::BackTab || key.shift();
                let step = if back { order.len() - 1 } else { 1 };
                self.focus = order[(at + step) % order.len()];
                self.reveal_focus();
            }
            KeyCode::Char('n') if key.ctrl() => {
                self.preset = (self.preset + 1) % PRESET_URLS.len();
                self.text = PRESET_URLS[self.preset].chars().collect();
                // The pinned `setText` also clears the undo history.
                (self.cursor, self.desired, self.history) = (0, None, Default::default());
            }
            KeyCode::Char('t') if key.ctrl() => {
                self.live.theme = (self.live.theme + 1) % THEMES.len();
            }
            KeyCode::Char('a') if key.ctrl() => {
                self.advanced = !self.advanced;
                self.focus = self.focus.filter(|_| self.advanced);
            }
            _ => match self.focus {
                None => self.edit(key),
                Some(select) => self.select_key(select, key),
            },
        }
        true
    }

    /// The field's rows as (start, length) in `text`, each line cut every `w` characters
    /// (`wrapMode: "char"`), and the last row starting at or before the cursor (the pinned view's).
    fn rows(&self) -> (Vec<(usize, usize)>, usize) {
        let w = self.width.saturating_sub(4).max(1) as usize;
        let (mut rows, mut start) = (Vec::new(), 0);
        for line in self.text.split(|c| *c == '\n') {
            let n = line.len();
            rows.extend((0..n.div_ceil(w).max(1)).map(|i| (start + i * w, (n - i * w).min(w))));
            start += n + 1;
        }
        let row = rows.iter().rposition(|r| r.0 <= self.cursor).unwrap_or(0);
        (rows, row)
    }

    /// The pinned `TextareaRenderable` bindings that need no selection, then text. Modifier bits:
    /// Shift 1, Alt (upstream `meta`) 2, Ctrl 4, Super 8; as upstream reads them, kitty Meta (32)
    /// counts as Alt and Hyper (16) only stops a character from being typed.
    fn edit(&mut self, key: KeyEvent) {
        use KeyCode::{Backspace, Char, Delete, Down, End, Enter, Home, Left, Right, Up};
        let (rows, row) = self.rows();
        let (at, len, text) = (self.cursor, self.text.len(), &self.text);
        let newline = |c: &char| *c == '\n';
        let line_start = text[..at].iter().rposition(newline).map_or(0, |i| i + 1);
        let line_end = text[at..].iter().position(newline).map_or(len, |i| at + i);
        // Word moves stop after a break character on the line, else at the next or previous line.
        let breaks = |i: &usize| BREAKS.contains(text[*i]);
        let next_line = line_end + usize::from(line_end < len);
        let next_word = (at + 1..line_end).find(breaks).map_or(next_line, |i| i + 1);
        let prev_line = line_start.saturating_sub(1);
        let mut before = (line_start..at.saturating_sub(1)).rev();
        let prev_word = before.find(breaks).map_or(prev_line, |i| i + 1);
        let bits = key.modifiers.bits();
        let mods = (bits & 0b1111) | ((bits >> 4) & 2);
        if !matches!((key.code, mods), (Up | Down, 0)) {
            self.desired = None;
        }
        match (key.code, mods) {
            (Left, 0) | (Char('b'), 4) => self.cursor = at.saturating_sub(1),
            (Right, 0) | (Char('f'), 4) => self.cursor = (at + 1).min(len),
            (Up | Down, 0) => {
                // Row - 1 for Up, row + 1 for Down.
                let target = (row + 2 * usize::from(key.code == Down)).checked_sub(1);
                if let Some(target) = target.filter(|t| *t < rows.len()) {
                    let col = *self.desired.get_or_insert(at - rows[row].0);
                    self.cursor = stay(&rows, target, col);
                }
            }
            (Home, 0) | (Up, 8) => self.cursor = 0,
            (End, 0) | (Down, 8) => self.cursor = len,
            (Char('e'), 4) => self.cursor = if at == line_end { next_line } else { line_end },
            (Char('a'), 2) | (Left, 8) => self.cursor = rows[row].0,
            (Char('e'), 2) | (Right, 8) => self.cursor = stay(&rows, row, usize::MAX),
            (Char('f' | 'F'), 2) | (Right, 2 | 4) => self.cursor = next_word,
            (Char('b' | 'B'), 2) | (Left, 2 | 4) => self.cursor = prev_word,
            (Backspace, 0 | 1) => self.replace(at.saturating_sub(1)..at, ""),
            (Delete, 0 | 1) | (Char('d'), 4) => {
                self.snapshot(); // The pinned `deleteForward` keeps one more.
                self.replace(at..(at + 1).min(len), "");
            }
            (Char('w'), 4) | (Backspace, 2 | 4) => self.replace(prev_word..at, ""),
            (Char('d'), 2) | (Delete, 2 | 4) => self.replace(at..next_word, ""),
            (Char('d' | 'D'), 5) if line_end < len => self.replace(line_start..next_line, ""),
            (Char('d' | 'D'), 5) => self.replace(prev_line..line_end, ""),
            (Char('k'), 4) => self.replace(at..line_end, ""),
            (Char('u'), 4) if at > line_start => self.replace(line_start..at, ""),
            (Char('u'), 4) => self.replace(prev_line..at, ""),
            (Enter, 0) => self.replace(at..at, "\n"),
            (Char('-'), 4) | (Char('z'), 8) => self.restore(0),
            (Char('.'), 4) | (Char('z'), 9) => self.restore(1),
            (Char(_), 0 | 1) if bits & 16 != 0 => {} // Hyper held: not typed, as upstream.
            (Char(c), 0 | 1) if !c.is_control() => self.replace(at..at, &c.to_string()),
            _ => {}
        }
    }

    /// Replace `range` of the field with `text` and put the cursor after it.
    fn replace(&mut self, range: Range<usize>, text: &str) {
        if !range.is_empty() || !text.is_empty() {
            self.snapshot();
        }
        self.cursor = range.start + text.chars().count();
        self.text.splice(range, text.chars());
    }

    /// Keep the field for undo before an edit; an edit drops the redo stack.
    fn snapshot(&mut self) {
        self.history[0].push((self.text.clone(), self.cursor));
        (self.history[1], self.restored) = (Vec::new(), None);
    }

    /// Undo (`from` 0) or redo (1), keeping the field on the other stack.
    fn restore(&mut self, from: usize) {
        if let Some((text, cursor)) = self.history[from].pop() {
            let kept = self.restored.replace(cursor).unwrap_or(self.cursor);
            let now = std::mem::replace(&mut self.text, text);
            self.history[1 - from].push((now, kept));
            self.cursor = cursor;
        }
    }

    /// The pinned `Select` keys with `wrapSelection`; each move applies at once.
    fn select_key(&mut self, select: usize, key: KeyEvent) {
        use KeyCode::{Char, Down, Up};
        let (len, i) = (SELECTS[select].2.len(), &mut self.live.selected[select]);
        let step = if key.shift() { FAST_STEP } else { 1 };
        // Upstream matches these exactly: no Alt, Ctrl, Super or Meta (2, 4, 8, 32).
        match (key.code, key.modifiers.bits() & 0b10_1110 == 0) {
            (Up | Char('k'), true) => *i = i.checked_sub(step).unwrap_or(len - 1),
            (Down | Char('j'), true) => *i = Some(*i + step).filter(|n| *n < len).unwrap_or(0),
            _ => {}
        }
    }

    /// Scroll the focused select into view (`ensureFocusedAdvancedControlVisible`).
    const fn reveal_focus(&mut self) {
        let Some(select) = self.focus else { return };
        let (top, rows) = (SELECTS[select].1, SELECTS[select].2.len() as u32 + 1);
        // Rows of the panel's scroll view: the body less border and padding.
        let view = self.height.saturating_sub(8);
        if top < self.panel_scroll {
            self.panel_scroll = top;
        } else if top + rows > self.panel_scroll + view {
            self.panel_scroll = (top + rows).saturating_sub(view);
        }
    }

    /// Draw the frame; returns where the code went and the field cursor.
    fn render(&self, buf: &mut OptimizedBuffer) -> (QrPaint, Option<(u32, u32)>) {
        let (w, h) = (self.width, self.height);
        buf.clear(self.live.color(Role::Background));
        buf.fill_rect(0, 0, w, 3.min(h), self.live.color(Role::Panel));
        draw_box(buf, (0, 0, w, 3), self.live.color(Role::Accent));
        let field_w = w.saturating_sub(4) as usize;
        let field = [Role::InputBg, Role::InputFocusedBg][usize::from(self.focus.is_none())];
        buf.fill_rect(2, 1, field_w as u32, 1, self.live.color(field));
        // The one-row view shows the cursor's row; at a full row's end the cursor is one past it.
        let (rows, row) = self.rows();
        let (start, len) = rows[row];
        let (text, role): (Vec<char>, _) = if self.text.is_empty() {
            ("Type or paste a URL...".chars().collect(), Role::Muted)
        } else {
            (self.text[start..start + len].to_vec(), Role::Text)
        };
        let line: String = text.iter().take(field_w).collect();
        buf.draw_text(2, 1, &line, Style::fg(self.live.color(role)));
        let visible = self.focus.is_none() && h > 1 && field_w > 0;
        let cursor = visible.then(|| (2 + (self.cursor - start) as u32, 1));

        let body_h = h.saturating_sub(4);
        let panel_x = w.saturating_sub(PANEL_WIDTH * u32::from(self.advanced));
        buf.fill_rect(0, 3, panel_x, body_h, self.live.color(Role::Panel));
        let paint = self.paint_qr(buf, panel_x, body_h);
        if self.advanced {
            self.draw_panel(buf, panel_x, body_h);
        }
        let muted = Style::fg(self.live.color(Role::Muted));
        buf.draw_text(0, 3 + body_h, first_line(FOOTER, w as usize), muted);
        (paint, cursor)
    }

    fn draw_panel(&self, buf: &mut OptimizedBuffer, x: u32, h: u32) {
        buf.fill_rect(x, 3, PANEL_WIDTH, h, self.live.color(Role::PanelAlt));
        draw_box(buf, (x, 3, PANEL_WIDTH, h), self.live.color(Role::Accent2));
        let view = self.height.saturating_sub(8);
        let scroll = self.panel_scroll.min(PANEL_ROWS.saturating_sub(view));
        // The screen row of panel row `row`, when it is in view.
        let screen = |row: u32| (row >= scroll && row < scroll + view).then(|| 5 + row - scroll);
        for (select, (label, top, values)) in SELECTS.iter().enumerate() {
            let focused = self.focus == Some(select);
            let (mark, role) = [(" ", Role::Text), (">", Role::Accent)][usize::from(focused)];
            if let Some(row) = screen(*top) {
                let style = Style::fg(self.live.color(role)).with_bold();
                buf.draw_text(x + 2, row, &format!("{mark} {label}"), style);
            }
            for (row, (i, (_, name))) in (top + 1..).zip(values.iter().enumerate()) {
                let Some(row) = screen(row) else { continue };
                let (bg, fg, mark) = match (i == self.live.selected[select], focused) {
                    (true, true) => (Role::Accent, Role::QrBg, "▶"),
                    (true, false) => (Role::SelectionBg, Role::Text, "▶"),
                    (false, true) => (Role::InputFocusedBg, Role::Text, " "),
                    (false, false) => (Role::PanelAlt, Role::Text, " "),
                };
                buf.fill_rect(x + 2, row, PANEL_WIDTH - 4, 1, self.live.color(bg));
                let text = format!("{mark} {name}");
                buf.draw_text(x + 3, row, &text, Style::fg(self.live.color(fg)));
            }
        }
    }

    /// The pinned `QRCodeRenderable` paint into the `aw` x `ah` area at (0, 3): the largest scale
    /// up to the cap that fits, centred in half-cell steps, each pixel pair of every row it touches
    /// as a half-block glyph or a blank, dark on light; else the fallback text.
    fn paint_qr(&self, buf: &mut OptimizedBuffer, aw: u32, ah: u32) -> QrPaint {
        let (code, shown) = (&self.code.0, &self.shown);
        let (cap, quiet) = (shown.value(1), shown.value(2));
        let [fg, bg, fallback] = [Role::QrFg, Role::QrBg, Role::QrFallback].map(|r| shown.color(r));
        let total = code.size() + 2 * quiet;
        let scale = cap.min(aw / total).min(ah * 2 / total);
        if scale == 0 {
            let text: String = FALLBACK.chars().take(aw as usize).collect();
            let x = (aw - text.chars().count() as u32) / 2;
            if ah > 0 {
                buf.draw_text(x, 3 + ah / 2, &text, Style::fg(fallback));
            }
            return (0, 0, 0);
        }
        let side = total * scale;
        let (x_off, y_off_px) = ((aw - side) / 2, (ah * 2 - side) / 2);
        let module = |p: i64| p / i64::from(scale) - i64::from(quiet);
        let dark = |px: u32, py: i64| py >= 0 && code.get(module(i64::from(px)), module(py));
        for cy in 0..ah {
            let top = i64::from(cy * 2) - i64::from(y_off_px);
            if top + 1 < 0 || top >= i64::from(side) {
                continue;
            }
            for px in 0..side {
                let (up, down) = (usize::from(dark(px, top)), usize::from(dark(px, top + 1)));
                let ch = [[' ', '▄'], ['▀', '█']][up][down];
                buf.set(x_off + px, 3 + cy, Cell::new(ch, Style::fg(fg).with_bg(bg)));
            }
        }
        (scale, x_off, y_off_px)
    }
}

/// The index of column `col` on row `row`, kept on it (`clampVisualColToStayOnVisualRow`).
fn stay(rows: &[(usize, usize)], row: usize, col: usize) -> usize {
    let (start, len) = rows[row];
    let wraps = rows.get(row + 1).is_some_and(|next| next.0 == start + len);
    start + col.min(len - usize::from(wraps))
}

/// A rounded border in `color` over whatever background is already there.
fn draw_box(buf: &mut OptimizedBuffer, (x, y, w, h): (u32, u32, u32, u32), color: Rgba) {
    if w >= 2 && h >= 2 {
        let (style, inner) = (Style::fg(color), "─".repeat((w - 2) as usize));
        buf.draw_text(x, y, &format!("╭{inner}╮"), style);
        buf.draw_text(x, y + h - 1, &format!("╰{inner}╯"), style);
        for row in y + 1..y + h - 1 {
            buf.draw_text(x, row, "│", style);
            buf.draw_text(x + w - 1, row, "│", style);
        }
    }
}

/// The first line of `text` word-wrapped to `width`: the pinned one-row footer.
fn first_line(text: &str, width: usize) -> &str {
    let end = text
        .get(..=width)
        .map(|t| t.rfind(' ').filter(|end| *end > 0).unwrap_or(width));
    &text[..end.unwrap_or(text.len())]
}

fn parse_args(mut args: impl Iterator<Item = String>) -> io::Result<Config> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_string());
    let mut config = Config::default();
    while let Some(arg) = args.next() {
        let missing = bad(&format!("{arg} needs a value"));
        let value = || args.next().ok_or(missing);
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => config.max_frames = Some(value()?.parse().map_err(|_| bad(&arg))?),
            "--headless-size" => {
                let (size, parse) = (value()?, |v: &str| v.parse::<u16>().ok().map(|v| v.max(1)));
                let (w, h) = size.split_once('x').unwrap_or_default();
                config.headless_size = Some(parse(w).zip(parse(h)).ok_or_else(|| bad(&size))?);
            }
            other => return Err(bad(&format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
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
    // Key reports as pinned: `modifyOtherKeys` level 1, then kitty flags 5 (disambiguate, alternate
    // keys) once the terminal replies. Unlike this library, upstream ignores `KITTY_WINDOW_ID`.
    renderer.capabilities_mut().kitty_keyboard = false;
    let mut kitty = KeyReports(false);
    io::stdout().write_all(b"\x1b[>4;1m")?;
    let (width, height) = renderer.size();
    let mut demo = Demo::new(width, height)?;
    let (mut parser, mut input_buffer) = (InputParser::new(), InputBuffer::new());
    let (mut stdin, mut buf) = (io::stdin(), [0u8; 256]);
    loop {
        // Follow terminal resizes; the raw-mode read returns after 100 ms.
        if let Ok((w, h)) = terminal_size()
            && (u32::from(w), u32::from(h)) != renderer.size()
        {
            renderer.resize(u32::from(w), u32::from(h))?;
        }
        (demo.width, demo.height) = renderer.size();
        demo.sync();
        let (_, cursor) = demo.render(renderer.buffer());
        renderer.present()?;
        // The focused field shows the terminal cursor; flush the buffered move.
        let (x, y) = cursor.unwrap_or((0, 0));
        renderer.set_cursor(x, y, cursor.is_some())?;
        let push = !kitty.0 && renderer.capabilities().kitty_keyboard;
        kitty.0 |= push;
        io::stdout().write_all(if push { "\x1b[>4;0m\x1b[>5u" } else { "" }.as_bytes())?;
        io::stdout().flush()?;
        // A zero-length read is the raw-mode timeout. Probe replies are taken out before the parser
        // (upstream anomalyco/opentui #1034); on a timeout an empty feed turns a lone ESC into Esc.
        let n = stdin.read(&mut buf)?;
        let input = renderer.ingest(&buf[..n]);
        // An ESC byte before a control or non-ASCII byte: the parser's lone Esc, never `CSI 27 u`.
        let raw = input.windows(2).any(|w| matches!(w, [27, 0..32 | (127..)]));
        let mut events = input_buffer.feed(&input, &mut parser);
        if n == 0 {
            events.extend(input_buffer.feed(&[], &mut parser));
        }
        let mut events = events.into_iter().peekable();
        while let Some(event) = events.next() {
            match (event, events.peek_mut()) {
                // A raw Esc and the next key in the read are Alt+key, as upstream reads ESC and a
                // control byte (ESC CR is Alt+Enter); ESC Tab and ESC ESC with a character differ.
                (Event::Key(esc), Some(Event::Key(next))) if esc.code == KeyCode::Esc && raw => {
                    next.modifiers |= KeyModifiers::ALT;
                }
                (Event::Key(key), _) if !demo.handle_key(key) => return Ok(()),
                (Event::Resize(s), _) => renderer.resize(s.width.into(), s.height.into())?,
                _ => {}
            }
        }
    }
}

/// `true` once kitty flags replace `modifyOtherKeys`. Dropping it undoes either before the renderer
/// leaves the alternate screen and flushes, as the pinned `resetState` does; errors are ignored.
struct KeyReports(bool);
impl Drop for KeyReports {
    fn drop(&mut self) {
        let _ = io::stdout().write_all([&b"\x1b[>4;0m"[..], b"\x1b[<u"][usize::from(self.0)]);
    }
}

/// The fixed headless script: field edits, presets, themes, a payload only level L holds,
/// changes that keep the last valid code, every select past its ends, then resizes.
#[rustfmt::skip]
fn script(width: u32, height: u32) -> Vec<(&'static str, Step)> {
    use KeyCode::{BackTab, Backspace, Char, Down, End, Enter, Esc, Home, Left, Right, Tab, Up};
    // Keys as (code, modifier bits: Shift 1, Alt 2, Ctrl 4), then typed text.
    let keys = |keys: &[(KeyCode, u8)], text: &str| {
        let key = |&(code, bits)| KeyEvent::new(code, KeyModifiers::from_bits_truncate(bits));
        let typed = text.chars().map(KeyEvent::char);
        (keys.iter().map(key).chain(typed).collect(), None)
    };
    let plain = |codes: &[KeyCode]| (codes.iter().map(|c| KeyEvent::key(*c)).collect(), None);
    let resize = |w, h| (Vec::new(), Some((w, h)));
    let ctrl = |c| keys(&[(Char(c), 4)], "");
    let query = format!("/x?q={}", "a".repeat(52));
    vec![
        ("End, type /x?q= and 52 a", keys(&[(End, 0)], &query)),
        ("type b, Up", keys(&[(Char('b'), 0), (Up, 0)], "")),
        ("Down, Ctrl+W", keys(&[(Down, 0), (Char('w'), 4)], "")),
        ("Alt+B, Ctrl+K", keys(&[(Char('b'), 2), (Char('k'), 4)], "")),
        ("Ctrl+Left, Alt+D", keys(&[(Left, 4), (Char('d'), 2)], "")),
        ("Ctrl+-", ctrl('-')), ("Ctrl+.", ctrl('.')),
        ("Home, Ctrl+E", keys(&[(Home, 0), (Char('e'), 4)], "")), ("Ctrl+U", ctrl('u')),
        ("type 10 hiragana a", keys(&[], &"\u{3042}".repeat(10))), ("Enter, type x", keys(&[(Enter, 0)], "x")),
        ("Up, Ctrl+Shift+D", keys(&[(Up, 0), (Char('d'), 5)], "")),
        ("Right, Backspace", plain(&[Right, Backspace])), ("Ctrl+N", ctrl('n')),
        ("Ctrl+T", ctrl('t')), ("type 2400 x", keys(&[], &"x".repeat(2400))), ("Ctrl+T", ctrl('t')),
        ("resize 120x40", resize(120, 40)), ("Ctrl+A", ctrl('a')), ("Tab, Up", plain(&[Tab, Up])),
        ("Down, Tab, Up", plain(&[Down, Tab, Up])), ("Ctrl+N", ctrl('n')),
        ("Shift+Tab, Up, Up", plain(&[BackTab, Up, Up])), ("Tab, Shift+Down", keys(&[(Tab, 0), (Down, 1)], "")),
        ("Tab, Up", plain(&[Tab, Up])), ("Shift+Tab, Down", plain(&[BackTab, Down])), ("Tab, Tab", plain(&[Tab, Tab])),
        ("resize back", resize(width, height)), ("Ctrl+A", ctrl('a')), ("resize 40x10", resize(40, 10)),
        ("resize back", resize(width, height)), ("Esc", plain(&[Esc])),
    ]
}

/// One transcript line: the field, the code on screen and what it was built from, where it was
/// painted, how many painted pixels disagree with the grid (glyph, dark or light colour), then the
/// live selects and theme.
fn report(name: &str, demo: &Demo, paint: QrPaint, buf: &OptimizedBuffer) -> String {
    let ((code, ecl), shown, (rows, field_row)) = (&demo.code, &demo.shown, demo.rows());
    let ((scale, x_off, y_off), quiet) = (paint, shown.value(2));
    let (fg, bg) = (shown.color(Role::QrFg), shown.color(Role::QrBg));
    let side = (code.size() + 2 * quiet) * scale;
    let module = |p: u32| i64::from(p / scale.max(1)) - i64::from(quiet);
    let mut errors = 0;
    for (px, py) in (0..side).flat_map(|py| (0..side).map(move |px| (px, py))) {
        let y = y_off + py;
        let ok = buf.get(x_off + px, 3 + y / 2).is_some_and(|cell| {
            // Dark when the glyph is a full block or the half for this row.
            let g = glyph(cell);
            let dark = g == '█' || g == ['▄', '▀'][usize::from(y.is_multiple_of(2))];
            dark == code.get(module(px), module(py)) && cell.bg == bg && (g == ' ' || cell.fg == fg)
        });
        errors += u32::from(!ok);
    }
    let (top, tall) = (3 + y_off / 2, (y_off + side).div_ceil(2) - y_off / 2);
    let painted = match scale {
        0 => "fallback text".to_string(),
        _ => format!("scale={scale} code {side}x{tall} at {x_off},{top}"),
    };
    let (w, h, text, cursor) = (demo.width, demo.height, demo.text.len(), demo.cursor);
    let (rows, shown_len, size) = (rows.len(), shown.payload.len(), code.size());
    let (ecl, built) = (char::from(b"LMQH"[*ecl]), shown.summary());
    let (live, error) = (demo.live.summary(), demo.error.as_deref().unwrap_or("none"));
    let panel = ["off", "on"][usize::from(demo.advanced)];
    let focus = demo.focus.map_or("field", |select| SELECTS[select].0);
    format!(
        "{name} | {w}x{h} text={text} cursor={cursor} row={field_row}/{rows} shown={shown_len} modules={size} ecl={ecl} {built} {painted} pixel_errors={errors} error={error} | live {live} focus={focus} panel={panel}"
    )
}

/// The library's three renderings of `payload`, read back pixel by pixel (a quadrant glyph, or a
/// blank on the dark colour) against the crate's level-M grid inside a four-module quiet zone.
fn library_summaries(payload: &str) -> io::Result<Vec<String>> {
    let grid = modules(&QrCode::new(payload).map_err(io::Error::other)?);
    let (b, w) = (Rgba::BLACK, Rgba::WHITE);
    let renders = [
        ("full", 1, 1, render_qrcode_fullblock(payload, b, w)),
        ("half", 1, 2, render_qrcode(payload, b, w)),
        ("quarter", 2, 2, render_qrcode_quarterblock(payload, b, w)),
    ];
    let mut summaries = Vec::new();
    for (mode, cw, ch, render) in renders {
        let (cells, cols, rows) = render.map_err(io::Error::other)?;
        let mut errors = 0;
        for (i, cell) in (0u32..).zip(&cells) {
            let g = glyph(cell);
            let mask = QUADRANTS.chars().position(|q| q == g).unwrap_or(0);
            let mask = mask | (usize::from(g == ' ' && cell.bg == b) * 15);
            for (dx, dy) in (0..ch).flat_map(|dy| (0..cw).map(move |dx| (dx, dy))) {
                let (px, py) = (i % cols * cw + dx, i / cols * ch + dy);
                let dark = grid.get(i64::from(px) - 4, i64::from(py) - 4);
                errors += u32::from(((mask >> (dy * 2 + dx)) & 1 == 1) != dark);
            }
        }
        let (len, size) = (payload.len(), grid.size());
        let line = format!("mode={mode} payload_len={len} dims={cols}x{rows} modules={size}");
        summaries.push(format!("{line} pixel_errors={errors}"));
    }
    Ok(summaries)
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (w, h) = config.headless_size.unwrap_or((80, 24));
    let (width, height) = (u32::from(w), u32::from(h));
    let mut demo = Demo::new(width, height)?;
    let mut buffer = OptimizedBuffer::new(width, height);
    let frames = config.max_frames.unwrap_or(1).max(1);
    let paint = (0..frames).fold((0, 0, 0), |_, _| {
        demo.sync();
        demo.render(&mut buffer).0
    });
    let mut flow = vec![report("start", &demo, paint, &buffer)];
    for (name, (keys, size)) in script(width, height) {
        // Like the interactive loop, a key that quits ends the step.
        let running = keys.into_iter().all(|k| demo.handle_key(k));
        (demo.width, demo.height) = size.unwrap_or((demo.width, demo.height));
        demo.sync();
        let mut frame = OptimizedBuffer::new(demo.width, demo.height);
        let paint = demo.render(&mut frame).0;
        flow.push(report(name, &demo, paint, &frame) + [" | quit", ""][usize::from(running)]);
    }
    let code_summaries = library_summaries(PRESET_URLS[0])?;
    let sample_rows = [1, 4, 5, 12, height - 1].map(|y| {
        let cell = |x| buffer.get(x, y).map_or(' ', glyph);
        let row: String = (0..width).map(cell).collect();
        row.trim_end().to_string()
    });
    let cells = buffer.iter_cells();
    let non_space_cells = cells.filter(|(.., cell)| glyph(cell) != ' ').count();
    if config.headless_dump_json {
        let json = serde_json::json!({
            "config": { "max_frames": frames },
            "headless_size": { "width": width, "height": height },
            "frames_rendered": frames,
            "code_summaries": code_summaries,
            "flow": flow,
            "non_space_cells": non_space_cells,
            "sample_rows": sample_rows,
        });
        let text = serde_json::to_string_pretty(&json).map_err(io::Error::other)?;
        println!("{text}");
    }
    Ok(())
}

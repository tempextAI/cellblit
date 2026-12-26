//! Demo 22: Keypress Debug, a key, paste and raw-input inspector
//!
//! Port of the pinned upstream `keypress-debug-demo.ts` (`da5507e1`, task
//! ). `?` toggles help and Esc closes it, Shift+J shows the
//! latest event as JSON (`OTUI_KEYPRESS_DEBUG_SHOW_JSON=1` at start), Shift+L
//! clears and Ctrl+C quits; every other key is recorded with the bytes it
//! consumed, control characters escaped. Terminal replies and skipped bytes
//! are raw inputs, never keys. Kitty keyboard flags 7 are pushed once the
//! terminal reports support. The pinned Shift+S file export is not ported: a
//! key changes only the display. `--headless` replays a byte script.
//!
//! Run with: cargo run --example `22_input_debug`

use cellblit as opentui;
use opentui::ansi::{BRACKETED_PASTE_OFF, BRACKETED_PASTE_ON};
use opentui::buffer::{BoxOptions, BoxStyle, TitleAlign};
use opentui::input::{Event, InputParser, KeyCode, KeyEvent, ParseError};
use opentui::input::{KeyEventType as Kind, KeyModifiers as Mods};
use opentui::terminal::{ResponseScanner, TerminalResponse, enable_raw_mode, terminal_size};
use opentui::text::{TextBuffer, TextBufferView, WrapMode};
use opentui::unicode::{display_width, display_width_char};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::collections::VecDeque;
use std::fmt::Display;
use std::io::{self, Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE: &str = "22_input_debug [OPTIONS]
    --headless              Replay the fixed input script without a terminal
    --headless-size <WxH>   Headless buffer size (default: 80x24)
    --headless-dump-json    Print the headless result as JSON
    --max-frames <N>        Headless frames to render (default: 1)";
/// Events and raw inputs kept, as the pinned visible window; the oldest go.
const MAX_VISIBLE_EVENTS: usize = 120;
/// The pinned `{ events: true }`: disambiguate, event types, alternate keys.
const KITTY_FLAGS: u32 = 0b111;
const BG: u32 = 0x0D1117;
const FOOTER: &str = "Controls: ?:help  Shift+J:json  Shift+L:clear  Ctrl+C:quit";
const NOTE: &str = "capture is centered on parsed events; raw input stays in the session detail";
const FEED_HEADER: &str = "  ID  TIME         TYPE   KEY                NOTES
  --- ------------ ------ ------------------ ----------------------------------------";
const HELP: &str = "Keypress Debug

This demo now keeps the feed compact and centers the parsed key events.
Raw input is still captured, but it lives in the session detail instead of duplicating every row.

Controls
  ?       toggle help
  Shift+J toggle JSON for the latest parsed event
  Shift+L clear the current session
  Ctrl+C  quit

Tips
  The local parser does not report baseCode; the raw bytes of a Kitty
  alternate-key event in the detail pane still carry it.";
#[rustfmt::skip]
const MODS: [(Mods, &str, &str); 6] = [
    (Mods::CTRL, "Ctrl", "ctrl"), (Mods::ALT, "Alt", "alt"), (Mods::SHIFT, "Shift", "shift"),
    (Mods::SUPER, "Super", "super"), (Mods::HYPER, "Hyper", "hyper"), (Mods::META, "Meta", "meta"),
];
/// The headless clock: 2026-01-01T00:00:00Z, stepping 250 ms per script step.
const HEADLESS_EPOCH_MS: u64 = 1_767_225_600_000;
/// One read per step, an empty one a read timeout: plain, control, split,
/// unknown, invalid, reply, paste, kitty and wheel input, and the controls.
#[rustfmt::skip]
const SCRIPT: [&[u8]; 29] = [
    b"q", b"L", b"\x01", b"\x08", b"\x7f", b"\x1bx", b"\x1b\x7f", b"\xc3", b"\xa9",
    "\u{65e5}".as_bytes(), b"\x1b[", b"A", b"\x1b[99z", b"\xff", b"\x1b", b"", b"",
    b"\x1bP>|kitty(0.39.1)\x1b\\", b"\x1b[?7u\x1b[?62;22cz", b"\x1b[200~hi \x1b[31m",
    b"red\x1b[201~", b"\x1b[97;6u", b"\x1b[97;1:2u", b"\x1b[97;1:3u", b"\x1b[<64;10;8M",
    b"\x1b[106:74;2u", b"?", b"\x1b[27u", b"\x03",
];

/// A parsed event: a key and the bytes it consumed, or a paste body and text.
#[derive(Clone, Debug)]
enum Snapshot {
    Key(KeyEvent, Vec<u8>),
    Paste(Vec<u8>, String),
}

/// A feed entry: id, milliseconds since the epoch, event.
#[derive(Clone, Debug)]
struct Entry(u64, u64, Snapshot);

/// A raw input: `key` bytes, the debug text of a terminal `reply` or report
/// (which escapes control characters), or `dropped` bytes the parser skipped.
#[derive(Clone, Debug)]
struct Raw(&'static str, Vec<u8>);

impl Raw {
    fn display(&self) -> String {
        match self.0 {
            "reply" => format!("reply {}", String::from_utf8_lossy(&self.1)),
            "dropped" => format!("{} (dropped)", quote(&self.1)),
            _ => quote(&self.1),
        }
    }
}

/// A parsed event, `None` for skipped bytes, and the bytes consumed.
type Decoded = (Option<Event>, Vec<u8>);

/// `InputBuffer::feed`'s hold-and-retry loop, keeping each event's bytes,
/// which `InputBuffer` does not report. A held paste starts with its marker.
#[derive(Debug, Default)]
struct Decoder {
    parser: InputParser,
    pending: Vec<u8>,
}

impl Decoder {
    fn feed(&mut self, bytes: &[u8]) -> Vec<Decoded> {
        self.pending.extend_from_slice(bytes);
        let (mut out, mut offset) = (Vec::new(), 0);
        while offset < self.pending.len() {
            let rest = &self.pending[offset..];
            let (event, used) = match self.parser.parse(rest) {
                Ok((_, 0)) | Err(ParseError::Incomplete | ParseError::Empty) => break,
                Ok((event, used)) => (Some(event), used.min(rest.len())),
                Err(ParseError::UnrecognizedSequence(seq)) => {
                    (None, seq.len().clamp(1, rest.len()))
                }
                Err(ParseError::InvalidUtf8) => (None, 1),
                Err(_) => break,
            };
            out.push((event, rest[..used].to_vec()));
            offset += used;
        }
        if bytes.is_empty() && self.pending[offset..] == [0x1b] {
            out.push((Some(KeyEvent::key(KeyCode::Esc).into()), vec![0x1b]));
            offset += 1;
        }
        self.pending.drain(..offset);
        out
    }
}

#[derive(Debug, Default)]
struct Debugger {
    decoder: Decoder,
    events: VecDeque<Entry>,
    raw: VecDeque<Raw>,
    event_count: u64,
    raw_count: u64,
    show_help: bool,
    show_json: bool,
    /// Name and version from an XTVERSION reply, and `TERM` until one comes.
    terminal: Option<String>,
    env_terminal: Option<String>,
    kitty_supported: bool,
    /// The kitty keyboard flags pushed, once the terminal reported support.
    kitty_pushed: Option<u32>,
    now: u64,
}

fn push_capped<T>(queue: &mut VecDeque<T>, item: T) {
    if queue.len() == MAX_VISIBLE_EVENTS {
        queue.pop_front();
    }
    queue.push_back(item);
}

impl Debugger {
    fn push_raw(&mut self, kind: &'static str, bytes: Vec<u8>) {
        self.raw_count += 1;
        push_capped(&mut self.raw, Raw(kind, bytes));
    }

    fn push_kitty(&mut self) -> Option<String> {
        let push = self.kitty_supported && self.kitty_pushed.is_none();
        self.kitty_pushed = self.kitty_pushed.or_else(|| push.then_some(KITTY_FLAGS));
        push.then(|| format!("\x1b[>{KITTY_FLAGS}u"))
    }

    /// One filtered read: replies, then the decoder, which a timeout always
    /// reaches and a read the filter kept entirely does not. True on Ctrl+C.
    fn input(&mut self, replies: &[TerminalResponse], bytes: &[u8], timeout: bool) -> bool {
        for reply in replies {
            match reply {
                TerminalResponse::XtVersion { name, version } => {
                    let name = format!("{name} {version}");
                    self.terminal = Some(name.trim_end().escape_debug().to_string());
                }
                TerminalResponse::KittyKeyboard { .. } => self.kitty_supported = true,
                _ => {}
            }
            self.push_raw("reply", format!("{reply:?}").into_bytes());
        }
        let decoded = (timeout || !bytes.is_empty()).then(|| self.decoder.feed(bytes));
        decoded.into_iter().flatten().any(|item| self.handle(item))
    }

    /// One input, as the pinned input, key and paste handlers take it.
    fn handle(&mut self, (event, bytes): Decoded) -> bool {
        let snapshot = match event {
            Some(Event::Key(key)) => {
                self.push_raw("key", bytes.clone());
                if key.event_type != Kind::Release
                    && let Some(quit) = self.control(key, &bytes)
                {
                    return quit;
                }
                Snapshot::Key(key, bytes)
            }
            Some(Event::Paste(paste)) => {
                let body = bytes.get(6..bytes.len().saturating_sub(6));
                Snapshot::Paste(body.unwrap_or_default().to_vec(), paste.content)
            }
            // The pinned renderer takes mouse reports before input handlers.
            Some(Event::Mouse(_)) => return false,
            other => {
                let reply = other.map(|event| format!("{event:?}").into_bytes());
                let kind = pick(reply.is_some(), "reply", "dropped");
                self.push_raw(kind, reply.unwrap_or(bytes));
                return false;
            }
        };
        self.event_count += 1;
        let entry = Entry(self.event_count, self.now, snapshot);
        push_capped(&mut self.events, entry);
        false
    }

    /// The pinned controls: `Some(quit)` when the key acted, unrecorded.
    fn control(&mut self, key: KeyEvent, bytes: &[u8]) -> Option<bool> {
        let shift = |c: char| {
            key.code == KeyCode::Char(c.to_ascii_uppercase())
                || (key.code == KeyCode::Char(c) && key.modifiers.contains(Mods::SHIFT))
        };
        if key.is_ctrl_c() {
            return Some(true);
        } else if bytes == b"?" {
            self.show_help = !self.show_help;
        } else if self.show_help && key.code == KeyCode::Esc {
            self.show_help = false;
        } else if shift('j') {
            self.show_json = !self.show_json;
        } else if shift('l') {
            (self.event_count, self.raw_count) = (0, 0);
            self.events.clear();
            self.raw.clear();
        } else {
            return None;
        }
        Some(false)
    }

    fn terminal(&self) -> (&str, &str) {
        match (&self.terminal, &self.env_terminal) {
            (Some(name), _) => (name, "XTVERSION"),
            (None, Some(term)) => (term, "TERM"),
            (None, None) => ("unknown", "none"),
        }
    }

    fn status_text(&self) -> String {
        let latest = match self.events.back().map(|entry| &entry.2) {
            None => "none".to_string(),
            Some(Snapshot::Paste(body, _)) => format!("paste {}B", body.len()),
            Some(Snapshot::Key(key, _)) => combo(*key),
        };
        let (events, raw, terminal) = (self.event_count, self.raw_count, self.terminal().0);
        let visible = self.events.len();
        let json = on(self.show_json);
        format!(
            "Keypress Debug | events {events} | visible {visible} | raw {raw} | kitty on | json {json}\nlatest {latest} | terminal {terminal} | {NOTE}"
        )
    }

    fn feed_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = FEED_HEADER.lines().map(str::to_string).collect();
        let latest = self.events.back().map(|entry| entry.0);
        for entry in &self.events {
            lines.push(event_row(entry, Some(entry.0) == latest));
        }
        if latest.is_none() {
            lines.push("  --  waiting for parsed input events --".into());
        }
        lines
    }

    fn detail_text(&self) -> String {
        let (name, source) = self.terminal();
        let last_raw = self.raw.back().map_or_else(|| "-".into(), Raw::display);
        let kitty = pick(
            self.kitty_pushed.is_some(),
            "on (pushed)",
            "on (not pushed)",
        );
        let mut lines = vec![
            "Session".to_string(),
            field("terminal", format!("{name} ({source})")),
            field("kitty kb", kitty),
            field("raw inputs", self.raw_count),
            field("parsed events", self.event_count),
            field("last raw", truncate_end(&last_raw, 56)),
            String::new(),
            "Latest Event".into(),
        ];
        let Some(Entry(id, millis, snapshot)) = self.events.back() else {
            lines.push("no parsed event yet".into());
            return lines.join("\n");
        };
        let kind = match snapshot {
            Snapshot::Paste(..) => "paste",
            Snapshot::Key(key, _) if key.event_type == Kind::Release => "keyrelease",
            Snapshot::Key(..) => "keypress",
        };
        let time = field("time", iso_time(*millis));
        lines.extend([field("index", format!("#{id}")), field("type", kind), time]);
        match snapshot {
            Snapshot::Paste(body, text) => lines.extend([
                field("bytes", body.len()),
                field("text", quote(text.as_bytes())),
                field("metadata", "-"),
            ]),
            Snapshot::Key(key, bytes) => {
                let repeated = pick(key.event_type == Kind::Repeat, "yes", "no");
                let number = pick(is_number(key.code), "yes", "no");
                lines.extend([
                    field("combo", combo(*key)),
                    field("name", quote(key_name(key.code).as_bytes())),
                    field("sequence", quote(&sequence(*key, bytes))),
                    field("raw", quote(bytes)),
                    field("source", source_of(bytes)),
                    field("event type", event_type(*key)),
                    field("modifiers", modifiers_label(key.modifiers)),
                    field("code", "-"),
                    field("base code", "-"),
                    format!("flags         repeated={repeated} caps=- num=- number={number}"),
                ]);
            }
        }
        if self.show_json {
            let json = snapshot_json(snapshot).render(0);
            lines.extend([String::new(), "JSON".into(), json]);
        }
        lines.join("\n")
    }
}

/// A JSON value, written as `JSON.stringify(value, null, 2)` writes it.
enum Json {
    Str(String),
    Num(u64),
    Bool(bool),
    List(Vec<Self>),
    Map(Vec<(&'static str, Self)>),
}

impl Json {
    fn render(&self, depth: usize) -> String {
        let items: Vec<(Option<&str>, &Self)> = match self {
            Self::Str(text) => return quote(text.as_bytes()),
            Self::Num(number) => return number.to_string(),
            Self::Bool(flag) => return flag.to_string(),
            Self::List(values) => values.iter().map(|v| (None, v)).collect(),
            Self::Map(fields) => fields.iter().map(|(k, v)| (Some(*k), v)).collect(),
        };
        let (pad, list) = ("  ".repeat(depth + 1), matches!(self, Self::List(_)));
        let lines = items.iter().map(|(key, value)| {
            let key = key.map_or_default(|key| format!("\"{key}\": "));
            format!("{pad}{key}{}", value.render(depth + 1))
        });
        let body = lines.collect::<Vec<_>>().join(",\n");
        let (open, close) = if list { ("[", "]") } else { ("{", "}") };
        if body.is_empty() {
            return format!("{open}{close}");
        }
        format!("{open}\n{body}\n{}{close}", "  ".repeat(depth))
    }
}

/// The pinned snapshot with local modifier names; fields the parser does not
/// report are left out, as `JSON.stringify` leaves out undefined ones.
fn snapshot_json(snapshot: &Snapshot) -> Json {
    let text = |bytes: &[u8]| Json::Str(String::from_utf8_lossy(bytes).into());
    let (key, bytes) = match snapshot {
        Snapshot::Key(key, bytes) => (key, bytes),
        Snapshot::Paste(body, content) => {
            let bytes = body.iter().map(|byte| Json::Num(u64::from(*byte)));
            let size = ("byteLength", Json::Num(body.len() as u64));
            let bytes = ("bytes", Json::List(bytes.collect()));
            return Json::Map(vec![size, bytes, ("text", text(content.as_bytes()))]);
        }
    };
    let mut fields = vec![("name", Json::Str(key_name(key.code)))];
    for (flag, _, name) in MODS {
        fields.push((name, Json::Bool(key.modifiers.contains(flag))));
    }
    fields.extend([
        ("sequence", text(&sequence(*key, bytes))),
        ("raw", text(bytes)),
        ("eventType", Json::Str(event_type(*key))),
        ("source", text(source_of(bytes).as_bytes())),
        ("number", Json::Bool(is_number(key.code))),
        ("repeated", Json::Bool(key.event_type == Kind::Repeat)),
    ]);
    Json::Map(fields)
}

fn field(label: &str, value: impl Display) -> String {
    format!("{label:<14}{value}")
}

/// One feed row; `raw=` where the sequence differs from the bytes.
fn event_row(Entry(id, millis, snapshot): &Entry, latest: bool) -> String {
    let head = format!("{} {id:03} {}", pick(latest, ">", " "), clock(*millis));
    let (key, bytes) = match snapshot {
        Snapshot::Key(key, bytes) => (key, bytes),
        Snapshot::Paste(body, text) => {
            let preview = truncate_end(&quote(text.as_bytes()), 30);
            let size = body.len();
            return format!("{head} paste  Paste              bytes={size} text={preview}");
        }
    };
    let kind = pick(key.event_type == Kind::Release, "up", "down");
    let name = truncate_end(&combo(*key), 18);
    let sequence = sequence(*key, bytes);
    let same = sequence == *bytes;
    let note = truncate_end(&quote(if same { &sequence } else { bytes }), 20);
    let (source, label) = (source_of(bytes), pick(same, "seq", "raw"));
    let note = format!("src={source} {label}={note}");
    let repeat = pick(key.event_type == Kind::Repeat, " repeat", "");
    format!("{head} {kind:<6} {name:<18} {note}{repeat}")
}

/// The pinned key name: lower case, `escape`, `return`, `space` and so on.
fn key_name(code: KeyCode) -> String {
    match code {
        KeyCode::Char(' ') | KeyCode::Null => "space".into(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Esc => "escape".into(),
        KeyCode::Enter => "return".into(),
        KeyCode::F(n) => format!("f{n}"),
        other => format!("{other:?}").to_lowercase(),
    }
}

fn modifiers_label(modifiers: Mods) -> String {
    let held = MODS.iter().filter(|(flag, ..)| modifiers.contains(*flag));
    let label = held.map(|(_, name, _)| *name).collect::<Vec<_>>().join("+");
    if label.is_empty() { "-".into() } else { label }
}

/// The pinned combo: modifiers, then the key name, capitalized or `U+XXXX`.
fn combo(key: KeyEvent) -> String {
    let name = key_name(key.code);
    let first = name.chars().next().unwrap_or(' ');
    let name = match name.as_str() {
        "escape" | "return" | "backspace" | "space" | "tab" => {
            format!("{}{}", first.to_ascii_uppercase(), &name[1..])
        }
        _ if first.is_control() => format!("U+{:04X}", u32::from(first)),
        _ => name,
    };
    if key.modifiers.is_empty() {
        return name;
    }
    format!("{}+{name}", modifiers_label(key.modifiers))
}

/// `kitty` for `CSI ... u` or a key with an event-type field, else `raw`.
fn source_of(bytes: &[u8]) -> &'static str {
    let kitty = bytes.ends_with(b"u") || bytes.contains(&b':');
    pick(bytes.starts_with(b"\x1b[") && kitty, "kitty", "raw")
}

/// The pinned `sequence`: a kitty character key's text, otherwise the bytes.
fn sequence(key: KeyEvent, bytes: &[u8]) -> Vec<u8> {
    match key.code {
        KeyCode::Char(c) if source_of(bytes) == "kitty" => c.to_string().into_bytes(),
        _ => bytes.to_vec(),
    }
}

fn event_type(key: KeyEvent) -> String {
    format!("{:?}", key.event_type).to_lowercase()
}

const fn is_number(code: KeyCode) -> bool {
    matches!(code, KeyCode::Char(c) if c.is_ascii_digit())
}

const fn pick<'a>(flag: bool, yes: &'a str, no: &'a str) -> &'a str {
    if flag { yes } else { no }
}

const fn on(flag: bool) -> &'static str {
    pick(flag, "on", "off")
}

/// Quoted with `JSON.stringify` escapes and `\uXXXX` for every other control
/// character, so nothing received reaches the screen as one; `\xNN` for bytes
/// that are not UTF-8.
fn quote(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for chunk in bytes.utf8_chunks() {
        for ch in chunk.valid().chars() {
            match ch {
                '"' | '\\' | '\n' | '\r' | '\t' => out.extend(ch.escape_default()),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
                c => out.push(c),
            }
        }
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02x}"));
        }
    }
    out + "\""
}

/// The pinned `truncate`: past `max` characters keep `max - 3` and add `...`.
fn truncate_end(text: &str, max: usize) -> String {
    if max <= 3 || text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max - 3).chain("...".chars()).collect()
}

/// A feed line cut to `width` columns around a middle `...`, as at the pin.
fn truncate_middle(text: &str, width: usize) -> String {
    if display_width(text) <= width || width <= 3 {
        return text.to_string();
    }
    let head = fit(text.chars(), (width - 3) / 2);
    let tail = fit(text.chars().rev(), (width - 3).div_ceil(2));
    format!("{head}...{}", tail.chars().rev().collect::<String>())
}

fn fit(chars: impl Iterator<Item = char>, mut room: usize) -> String {
    let take = |c: char| {
        room = room.checked_sub(display_width_char(c))?;
        Some(c)
    };
    chars.map_while(take).collect()
}

/// `HH:MM:SS.mmm` in UTC; the pinned demo uses local time.
fn clock(millis: u64) -> String {
    let secs = millis / 1000;
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    format!("{h:02}:{m:02}:{s:02}.{:03}", millis % 1000)
}

/// UTC ISO 8601 with milliseconds, as JavaScript `toISOString` writes it.
fn iso_time(millis: u64) -> String {
    // H. Hinnant's `civil_from_days`, for days since 1970-01-01.
    let z = millis / 86_400_000 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{}Z", clock(millis))
}

type Rect = (u32, u32, u32, u32);

/// The pinned status, feed, 42% detail pane, help box and footer, in cells:
/// `(x, y, width, height)`.
const fn layout(w: u32, h: u32) -> [Rect; 5] {
    let inner = w.saturating_sub(2);
    let body = h.saturating_sub(5);
    let detail_w = (inner * 42 + 50) / 100;
    let feed_w = inner.saturating_sub(detail_w + 1);
    let help_x = (w * 12 + 50) / 100;
    let help_w = ((w * 88 + 50) / 100).saturating_sub(help_x);
    [
        (1, 1, inner, 2),
        (1, 3, feed_w, body),
        (feed_w + 2, 3, detail_w, body),
        (help_x, 3, help_w, 16),
        (1, h.saturating_sub(2), inner, 1),
    ]
}

/// Clipped text: word-wrapped for `None`, else unwrapped from line `top`.
fn draw_text(buf: &mut OptimizedBuffer, area: Rect, text: &str, style: Style, top: Option<u32>) {
    let mut lines = TextBuffer::with_text(text);
    lines.set_default_style(style);
    let mode = top.map_or(WrapMode::Word, |_| WrapMode::None);
    let view = TextBufferView::new(&lines).viewport(0, 0, area.2, area.3);
    let view = view.wrap_mode(mode).scroll(0, top.unwrap_or(0));
    view.render_to(buf, area.0 as i32, area.1 as i32);
}

/// A filled, titled box; the help box is double-lined and centered.
fn panel(buf: &mut OptimizedBuffer, area: Rect, title: &str, colors: (u32, u32), help: bool) {
    let (x, y, w, h) = area;
    if w < 2 || h < 2 {
        return;
    }
    let fill = Rgba::from_rgb_hex(colors.1);
    let style = Style::fg(Rgba::from_rgb_hex(colors.0)).with_bg(fill);
    let glyphs = if help {
        BoxStyle::double(style)
    } else {
        BoxStyle::single(style)
    };
    let mut options = BoxOptions::new(glyphs);
    (options.fill, options.title) = (Some(fill), Some(title.into()));
    options.title_align = if help {
        TitleAlign::Center
    } else {
        TitleAlign::Left
    };
    buf.draw_box_with_options(x, y, w, h, options);
}

/// Paint every pane; both modes share it.
fn draw_scene(buf: &mut OptimizedBuffer, debugger: &Debugger) {
    let [status, feed, detail, help, footer] = layout(buf.width(), buf.height());
    let style = |fg, bg| Style::fg(Rgba::from_rgb_hex(fg)).with_bg(Rgba::from_rgb_hex(bg));
    buf.clear(Rgba::from_rgb_hex(BG));
    let status_text = debugger.status_text();
    draw_text(buf, status, &status_text, style(0xE6EDF3, BG), None);
    draw_text(buf, footer, FOOTER, style(0x8B949E, BG), Some(0));

    // Padding rows and a left padding column; the feed follows its bottom.
    // Text reaches the next whole cell of the pinned 58:42 split.
    let inner = buf.width().saturating_sub(2);
    let text_w = |percent: u32, pad: u32| (percent * inner).div_ceil(100).saturating_sub(pad);
    let (x, y, _, h) = feed;
    let area = (x + 2, y + 1, text_w(58, 5), h.saturating_sub(2));
    let (lines, width) = (debugger.feed_lines(), area.2 as usize);
    let cut: Vec<String> = lines.iter().map(|l| truncate_middle(l, width)).collect();
    let top = (cut.len() as u32 + 2).saturating_sub(area.3);
    panel(buf, feed, "Event Feed", (0x58A6FF, 0x0F1722), false);
    let text = format!("\n{}\n", cut.join("\n"));
    draw_text(buf, area, &text, style(0xC9D1D9, 0x0F1722), Some(top));

    let (x, y, _, h) = detail;
    let area = (x + 2, y + 1, text_w(42, 4), h.saturating_sub(2));
    let colors = (0xA371F7, 0x111827);
    panel(buf, detail, "Session / Latest Event", colors, false);
    let text = format!("\n{}", debugger.detail_text());
    draw_text(buf, area, &text, style(0xE6EDF3, 0x111827), None);

    if debugger.show_help {
        let (x, y, w, h) = help;
        panel(buf, help, "Help", (0x4ECDC4, BG), true);
        let area = (x + 2, y + 2, w.saturating_sub(4), h.saturating_sub(4));
        draw_text(buf, area, HELP, style(0xE6EDF3, BG), None);
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|arg| arg == name);
    let value = |name: &str| args.iter().skip_while(|arg| *arg != name).nth(1);
    if flag("-h") || flag("--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if !flag("--headless") {
        return run_interactive();
    }
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid {what}"));
    let size = value("--headless-size").map_or(Some((80, 24)), |size| {
        let (w, h) = size.split_once('x')?;
        Some((w.parse::<u16>().ok()?.max(1), h.parse::<u16>().ok()?.max(1)))
    });
    let size = size.ok_or_else(|| bad("--headless-size, expected WxH"))?;
    let frames = value("--max-frames").map_or(Some(1), |frames| frames.parse().ok());
    let frames = frames.ok_or_else(|| bad("--max-frames"))?;
    run_headless(size, frames, flag("--headless-dump-json"));
    Ok(())
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;
    let env = std::env::var("OTUI_KEYPRESS_DEBUG_SHOW_JSON").unwrap_or_default();
    let term = renderer.capabilities().term_name.as_deref();
    let mut debugger = Debugger {
        env_terminal: term.map(|name| name.escape_debug().to_string()),
        show_json: ["true", "1", "on", "yes"].contains(&env.to_lowercase().as_str()),
        ..Debugger::default()
    };

    let mut out = io::stdout();
    out.write_all(BRACKETED_PASTE_ON.as_bytes())?;
    out.flush()?;
    let result = interactive_loop(&mut renderer, &mut debugger);
    // Undo these modes before the renderer restores the terminal, on error too.
    let pop = pick(debugger.kitty_pushed.is_some(), "\x1b[<u", "");
    let restore = out.write_all(format!("{pop}{BRACKETED_PASTE_OFF}").as_bytes());
    result.and(restore).and_then(|()| out.flush())
}

fn interactive_loop(renderer: &mut Renderer, debugger: &mut Debugger) -> io::Result<()> {
    let (mut size, mut buf) = (terminal_size().unwrap_or((80, 24)), [0u8; 4096]);
    loop {
        // Poll the size; the raw-mode read returns after 100 ms without input.
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
        }
        // As at the pin, push the flags once the terminal reports support.
        debugger.kitty_supported |= renderer.capabilities().kitty_keyboard;
        if let Some(push) = debugger.push_kitty() {
            let mut out = io::stdout();
            out.write_all(push.as_bytes())?;
            out.flush()?;
        }
        draw_scene(renderer.buffer(), debugger);
        renderer.present()?;

        let n = io::stdin().lock().read(&mut buf)?;
        let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
        debugger.now = elapsed.map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(0));
        // Replies come out before the parser (upstream #1034). A zero-length
        // read is the timeout: release what the filter holds and still feed
        // the decoder, so that a held lone ESC becomes Escape.
        let mut replies = Vec::new();
        let input = if n > 0 {
            renderer.filter_input_with_responses(&buf[..n], |reply| replies.push(reply.clone()))
        } else {
            renderer.take_pending_input()
        };
        if debugger.input(&replies, &input, n == 0) {
            return Ok(());
        }
    }
}

fn run_headless((w, h): (u16, u16), frames: u64, json: bool) {
    let (mut debugger, mut scanner) = (Debugger::default(), ResponseScanner::new());
    let mut transcript = Vec::new();
    for (step, bytes) in (1..).zip(SCRIPT) {
        debugger.now = HEADLESS_EPOCH_MS + step * 250;
        let scanned = (!bytes.is_empty()).then(|| scanner.feed(bytes));
        let (replies, input) = scanned.map_or_else(
            || (Vec::new(), scanner.take_pending()),
            |scanned| (scanned.responses, scanned.passthrough),
        );
        let quit = debugger.input(&replies, &input, bytes.is_empty());
        let pushed = debugger.push_kitty().is_some();
        let note = pick(pushed, " -> kitty flags pushed", pick(quit, " -> quit", ""));
        let quoted = quote(bytes);
        let read = pick(bytes.is_empty(), "timeout", &quoted);
        let state = format!("events {} raw {}", debugger.event_count, debugger.raw_count);
        let (help, shown) = (on(debugger.show_help), on(debugger.show_json));
        let latest = debugger.events.back().map(|e| event_row(e, false));
        let latest = latest.unwrap_or_default();
        let latest = latest.trim_start();
        transcript.push(format!(
            "{read}{note} | {state} help {help} json {shown} | {latest}"
        ));
        if quit {
            break;
        }
    }

    let mut buf = OptimizedBuffer::new(w.into(), h.into());
    let frames = frames.max(1);
    for _ in 0..frames {
        draw_scene(&mut buf, &debugger);
    }
    if !json {
        return;
    }
    let cell = |x, y| buf.get(x, y).and_then(|c| c.content.as_char());
    let row = |y| (0..buf.width()).map(move |x| cell(x, y).unwrap_or(' '));
    let rows: Vec<String> = (0..buf.height()).map(|y| row(y).collect()).collect();
    let rows: Vec<String> = rows.iter().map(|row| row.trim_end().into()).collect();
    let non_space = rows.concat().chars().filter(|c| *c != ' ').count() as u64;
    let list = |values: Vec<String>| Json::List(values.into_iter().map(Json::Str).collect());
    let raw_rows = debugger.raw.iter().map(Raw::display).collect();
    let doc = Json::Map(vec![
        ("headless_size", Json::Str(format!("{w}x{h}"))),
        ("frames_rendered", Json::Num(frames)),
        ("non_space_cells", Json::Num(non_space)),
        ("transcript", list(transcript)),
        ("raw_inputs", list(raw_rows)),
        ("sample_rows", list(rows)),
    ]);
    println!("{}", doc.render(0));
}

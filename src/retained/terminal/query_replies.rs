//! Replies to terminal queries that `vt100` passes through unanswered, and
//! the scanner that finds where OSC strings and full resets end in the bytes
//! fed to it.

use crate::color::Rgba;

/// Replies the embedded terminal owes the child for queries `vt100` passes
/// through unanswered, collected while it parses output.
///
/// Upstream answers through Ghostty's defaults (15eb073f, #1595): Primary,
/// Secondary and Tertiary Device Attributes, the status report and the
/// cursor position report. A program that waits for one of them, such as
/// fish 4.1 and later at startup, would otherwise stall for seconds.
///
/// Upstream also gives Ghostty default colours (17abb968, #1615), so OSC 10,
/// 11 and 12 queries get a reply, a set of one default colour is drawn, and
/// reverse video (`CSI ? 5 h`) takes effect.
#[derive(Debug)]
pub(super) struct QueryReplies {
    pub(super) pending: Vec<u8>,
    /// Default foreground set by OSC 10; falls back to host default or white when unset.
    pub(super) fg: Option<Rgba>,
    /// Default background set by OSC 11; falls back to host default or configured bg when unset.
    pub(super) bg: Option<Rgba>,
    /// Cursor colour set by OSC 12; falls back to host default cursor or effective fg when unset.
    pub(super) cursor: Option<Rgba>,
    /// Host default foreground configured via `set_default_colors` (`anomalyco/opentui` PR #2281).
    pub(super) default_fg: Option<Rgba>,
    /// Host default background configured via `set_default_colors`.
    pub(super) default_bg: Option<Rgba>,
    /// Host default cursor colour configured via `set_default_colors`.
    pub(super) default_cursor: Option<Rgba>,
    /// The renderable's own background, or black.
    pub(super) configured_bg: Rgba,
    /// Whether the OSC string being dispatched ended with BEL rather than ST.
    pub(super) bel_terminated: bool,
    /// Reverse video (DECSCNM, `CSI ? 5 h`).
    pub(super) reverse_video: bool,
    /// Mode 1035 is off (`CSI ? 1035 l`), so keypad keys may send VT100
    /// application-keypad bytes while DECKPAM is set. False by default and
    /// after a full reset, when mode 1035 is on.
    pub(super) keypad_application_allowed: bool,
    /// Child Kitty keyboard protocol flag stack (`CSI > flags u` / `CSI < n u` / `CSI = flags ; mode u`).
    pub(super) kitty_keyboard_stack: Vec<u8>,
    /// Child xterm `modifyOtherKeys` level (`CSI > 4 ; level m`), 0..=2.
    pub(super) modify_other_keys: u8,
    /// Cell pixel size `(width_px, height_px)` reported by `CSI 14 t` and `CSI 16 t`.
    pub(super) cell_pixel_size: (u16, u16),
    /// Synchronized output mode (DECSET 2026, `CSI ? 2026 h` / `l`).
    pub(super) sync_output: bool,
    /// Monotonic generation incremented on each DEC 2026 state transition.
    pub(super) sync_generation: u64,
    /// Timestamp when the active DEC 2026 hold opened (`None` when inactive).
    pub(super) sync_started_at: Option<std::time::Instant>,
    /// Unicode grapheme-cluster width mode (DECSET 2027, `CSI ? 2027 h` / `l`).
    pub(super) grapheme_cluster_mode: bool,
    /// 256-colour terminal palette, initialized from [`default_palette`].
    pub(super) palette: [Rgba; 256],
    /// Baseline 256-colour palette restored on OSC 104, `DECSTR`, and `RIS`.
    pub(super) default_palette: [Rgba; 256],
    /// Tracks which palette indices hold active child OSC 4 overrides.
    pub(super) palette_overridden: [bool; 256],
}

impl Default for QueryReplies {
    fn default() -> Self {
        let base_palette = default_palette();
        Self {
            pending: Vec::new(),
            fg: None,
            bg: None,
            cursor: None,
            default_fg: None,
            default_bg: None,
            default_cursor: None,
            configured_bg: Rgba::default(),
            bel_terminated: false,
            reverse_video: false,
            keypad_application_allowed: false,
            kitty_keyboard_stack: Vec::new(),
            modify_other_keys: 0,
            cell_pixel_size: (8, 16),
            sync_output: false,
            sync_generation: 0,
            sync_started_at: None,
            grapheme_cluster_mode: false,
            palette: base_palette,
            default_palette: base_palette,
            palette_overridden: [false; 256],
        }
    }
}

pub(super) fn default_palette() -> [Rgba; 256] {
    std::array::from_fn(|index| Rgba::from_256_color(index as u8))
}

const MAX_KITTY_KEYBOARD_STACK: usize = 64;

impl QueryReplies {
    pub(super) fn kitty_keyboard_flags(&self) -> u8 {
        self.kitty_keyboard_stack.last().copied().unwrap_or(0)
    }

    pub(super) fn set_default_colors(&mut self, colors: &crate::terminal::TerminalColors) {
        self.default_fg = colors.default_foreground;
        self.default_bg = colors.default_background;
        self.default_cursor = colors.cursor_color;
        for index in 0..256_usize {
            let entry = colors
                .palette
                .get(index)
                .copied()
                .flatten()
                .unwrap_or_else(|| Rgba::from_256_color(index as u8));
            self.default_palette[index] = entry;
            if !self.palette_overridden[index] {
                self.palette[index] = entry;
            }
        }
    }

    pub(super) fn clear_default_colors(&mut self) {
        self.default_fg = None;
        self.default_bg = None;
        self.default_cursor = None;
        self.default_palette = default_palette();
        for index in 0..256_usize {
            if !self.palette_overridden[index] {
                self.palette[index] = self.default_palette[index];
            }
        }
    }

    pub(super) fn effective_fg(&self) -> Rgba {
        self.fg.or(self.default_fg).unwrap_or(Rgba::WHITE)
    }

    pub(super) fn effective_bg(&self, state_bg: Option<Rgba>) -> Rgba {
        self.bg
            .or(self.default_bg)
            .or(state_bg)
            .unwrap_or(Rgba::BLACK)
    }

    pub(super) fn effective_cursor(&self) -> Option<Rgba> {
        self.cursor.or(self.default_cursor)
    }

    pub(super) fn reset_palette(&mut self) {
        self.palette = self.default_palette;
        self.palette_overridden = [false; 256];
    }

    pub(super) fn reset_palette_entry(&mut self, index: u8) {
        let idx = usize::from(index);
        self.palette[idx] = self.default_palette[idx];
        self.palette_overridden[idx] = false;
    }

    fn dynamic_colour(&self, code: u16) -> Rgba {
        let fg = self.effective_fg();
        match code {
            10 => fg,
            11 => self.bg.or(self.default_bg).unwrap_or(self.configured_bg),
            _ => self.cursor.or(self.default_cursor).unwrap_or(fg),
        }
    }

    fn push_osc_rgb_reply(&mut self, code: u16, index: Option<u8>, colour: Rgba) {
        let (r, g, b) = colour.to_rgb_u8();
        let r16 = u16::from(r) * 0x101;
        let g16 = u16::from(g) * 0x101;
        let b16 = u16::from(b) * 0x101;
        let terminator: &[u8] = if self.bel_terminated {
            b"\x07"
        } else {
            b"\x1b\\"
        };
        let reply = index.map_or_else(
            || format!("\x1b]{code};rgb:{r16:04x}/{g16:04x}/{b16:04x}"),
            |idx| format!("\x1b]{code};{idx};rgb:{r16:04x}/{g16:04x}/{b16:04x}"),
        );
        self.pending.extend_from_slice(reply.as_bytes());
        self.pending.extend_from_slice(terminator);
    }

    /// Return the 256-colour palette, reverse video, mode 1035, Kitty keyboard
    /// stack, and `modifyOtherKeys` to their defaults, as a full reset
    /// (`ESC c`) does. The OSC 10, 11 and 12 colours stay, as in xterm.
    /// `vt100` handles the reset itself and does not call back, so the byte
    /// scanner reports it.
    pub(super) fn full_reset(&mut self) {
        self.reset_palette();
        self.reverse_video = false;
        self.keypad_application_allowed = false;
        self.kitty_keyboard_stack.clear();
        self.modify_other_keys = 0;
        if self.sync_output {
            self.sync_output = false;
            self.sync_started_at = None;
            self.sync_generation = self.sync_generation.saturating_add(1);
        }
        self.grapheme_cluster_mode = false;
    }

    fn slot(&mut self, code: u16) -> &mut Option<Rgba> {
        match code {
            10 => &mut self.fg,
            11 => &mut self.bg,
            _ => &mut self.cursor,
        }
    }
    fn handle_decrpm(&mut self, mode: u16) {
        let status = match mode {
            2026 => Some(if self.sync_output { 1_u8 } else { 2_u8 }),
            2027 => Some(if self.grapheme_cluster_mode {
                1_u8
            } else {
                2_u8
            }),
            5 => Some(if self.reverse_video { 1_u8 } else { 2_u8 }),
            1035 => Some(if self.keypad_application_allowed {
                2_u8
            } else {
                1_u8
            }),
            _ => None,
        };
        if let Some(code) = status {
            self.pending
                .extend_from_slice(format!("\x1b[?{mode};{code}$y").as_bytes());
        }
    }

    fn handle_dec_private_mode(&mut self, params: &[&[u16]], set: bool) {
        for param in params {
            match *param {
                [5] => self.reverse_video = set,
                [1035] => self.keypad_application_allowed = !set,
                [2026] => {
                    if self.sync_output != set {
                        self.sync_output = set;
                        self.sync_generation = self.sync_generation.saturating_add(1);
                        self.sync_started_at = set.then(std::time::Instant::now);
                    }
                }
                [2027] => self.grapheme_cluster_mode = set,
                _ => {}
            }
        }
    }

    fn handle_kitty_keyboard_csi(&mut self, i1: Option<u8>, params: &[&[u16]], first: u16) {
        match i1 {
            Some(b'>') => {
                if self.kitty_keyboard_stack.len() >= MAX_KITTY_KEYBOARD_STACK {
                    self.kitty_keyboard_stack.remove(0);
                }
                self.kitty_keyboard_stack.push((first & 0x1f) as u8);
            }
            Some(b'<') => {
                let pop_count = usize::from(first.max(1)).min(self.kitty_keyboard_stack.len());
                let new_len = self.kitty_keyboard_stack.len() - pop_count;
                self.kitty_keyboard_stack.truncate(new_len);
            }
            Some(b'=') => {
                let masked = (first & 0x1f) as u8;
                let mode = params
                    .get(1)
                    .and_then(|param| param.first())
                    .copied()
                    .unwrap_or(1);
                if self.kitty_keyboard_stack.is_empty() {
                    self.kitty_keyboard_stack.push(0);
                }
                if let Some(top) = self.kitty_keyboard_stack.last_mut() {
                    match mode {
                        2 => *top |= masked,
                        3 => *top &= !masked,
                        _ => *top = masked,
                    }
                }
            }
            Some(b'?') => {
                self.pending.extend_from_slice(
                    format!("\x1b[?{}u", self.kitty_keyboard_flags()).as_bytes(),
                );
            }
            _ => {}
        }
    }

    fn handle_window_ops(&mut self, screen: &vt100::Screen, op: u16) {
        match op {
            14 => {
                let (rows, cols) = screen.size();
                let height_px =
                    u32::from(rows.get()).saturating_mul(u32::from(self.cell_pixel_size.1));
                let width_px =
                    u32::from(cols.get()).saturating_mul(u32::from(self.cell_pixel_size.0));
                self.pending
                    .extend_from_slice(format!("\x1b[4;{height_px};{width_px}t").as_bytes());
            }
            16 => {
                let (cell_w, cell_h) = self.cell_pixel_size;
                self.pending
                    .extend_from_slice(format!("\x1b[6;{cell_h};{cell_w}t").as_bytes());
            }
            18 => {
                let (rows, cols) = screen.size();
                self.pending
                    .extend_from_slice(format!("\x1b[8;{rows};{cols}t").as_bytes());
            }
            _ => {}
        }
    }
}

impl vt100::Callbacks for QueryReplies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        let first = params
            .first()
            .and_then(|param| param.first())
            .copied()
            .unwrap_or(0);
        if i1 == Some(b'?') && i2 == Some(b'$') && c == 'p' {
            self.handle_decrpm(first);
            return;
        }
        if i2.is_some() {
            return;
        }
        if i1 == Some(b'?') && matches!(c, 'h' | 'l') {
            self.handle_dec_private_mode(params, c == 'h');
            return;
        }
        if c == 'u' {
            self.handle_kitty_keyboard_csi(i1, params, first);
            return;
        }
        let second = params
            .get(1)
            .and_then(|param| param.first())
            .copied()
            .unwrap_or(0);
        match (i1, c, first) {
            (Some(b'>'), 'm', 4) => self.modify_other_keys = second.min(2) as u8,
            (None, 'c', 0) => self.pending.extend_from_slice(b"\x1b[?62;22c"),
            (Some(b'>'), 'c', 0) => self.pending.extend_from_slice(b"\x1b[>1;0;0c"),
            (Some(b'='), 'c', 0) => self.pending.extend_from_slice(b"\x1bP!|00000000\x1b\\"),
            (Some(b'!'), 'p', 0) => self.reset_palette(),
            (None, 'n', 5) => self.pending.extend_from_slice(b"\x1b[0n"),
            (None, 'n', 6) => {
                let (row, col) = screen.cursor_position();
                self.pending.extend_from_slice(
                    format!("\x1b[{};{}R", u32::from(row) + 1, u32::from(col) + 1).as_bytes(),
                );
            }
            (Some(b'>'), 'q', 0) => {
                self.pending.extend_from_slice(
                    format!("\x1bP>|cellblit {}\x1b\\", env!("CARGO_PKG_VERSION"))
                        .as_bytes(),
                );
            }
            (None, 't', op) => self.handle_window_ops(screen, op),
            _ => {}
        }
    }

    fn unhandled_osc(&mut self, _screen: &mut vt100::Screen, params: &[&[u8]]) {
        let Some(code) = params
            .first()
            .and_then(|code| std::str::from_utf8(code).ok())
            .and_then(|code| code.parse::<u16>().ok())
        else {
            return;
        };
        match code {
            // OSC 4 carries one or more `<index>;<spec>` pairs.
            4 => {
                let mut pairs = params.get(1..).unwrap_or_default().iter();
                while let (Some(&index_bytes), Some(&spec_bytes)) = (pairs.next(), pairs.next()) {
                    let Some(index) = parse_palette_index(index_bytes) else {
                        continue;
                    };
                    if spec_bytes == b"?" {
                        self.push_osc_rgb_reply(4, Some(index), self.palette[usize::from(index)]);
                    } else if let Some(colour) = parse_x_colour(spec_bytes) {
                        let idx = usize::from(index);
                        self.palette[idx] = colour;
                        self.palette_overridden[idx] = true;
                    }
                }
            }
            // As in xterm, each further parameter is the next colour, so
            // `OSC 10 ; ? ; ?` asks for the foreground and the background.
            10..=12 => {
                for (code, value) in (code..=12).zip(params.get(1..).unwrap_or_default()) {
                    if *value == b"?" {
                        self.push_osc_rgb_reply(code, None, self.dynamic_colour(code));
                    } else if let Some(colour) = parse_x_colour(value) {
                        *self.slot(code) = Some(colour);
                    }
                }
            }
            // OSC 104 resets all 256 entries when empty (or with a single empty
            // parameter), or only the listed valid indices otherwise.
            104 => {
                let args = params.get(1..).unwrap_or_default();
                if args.is_empty() || matches!(args, [first] if first.is_empty()) {
                    self.reset_palette();
                } else {
                    for raw in args {
                        if let Some(index) = parse_palette_index(raw) {
                            self.reset_palette_entry(index);
                        }
                    }
                }
            }
            110..=112 => *self.slot(code - 100) = None,
            _ => {}
        }
    }
}

/// Parse an unsigned decimal palette index in `0..=255`.
fn parse_palette_index(raw: &[u8]) -> Option<u8> {
    let text = std::str::from_utf8(raw).ok()?;
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u8>().ok()
}

/// Parse an X11 colour specification: `rgb:R/G/B` with one to four hex
/// digits per channel, or `#` followed by 3, 6, 9 or 12 hex digits.
fn parse_x_colour(spec: &[u8]) -> Option<Rgba> {
    let spec = std::str::from_utf8(spec).ok()?;
    let channel = |digits: &str| -> Option<u8> {
        if digits.is_empty()
            || digits.len() > 4
            || !digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return None;
        }
        let value = u32::from_str_radix(digits, 16).ok()?;
        let max = (1_u32 << (4 * digits.len())) - 1;
        u8::try_from((value * 255 + max / 2) / max).ok()
    };
    if let Some(rest) = spec.strip_prefix("rgb:") {
        let mut parts = rest.split('/');
        let (r, g, b) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        return Some(Rgba::from_rgb_u8(channel(r)?, channel(g)?, channel(b)?));
    }
    let hex = spec.strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 6 | 9 | 12) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let width = hex.len() / 3;
    // In the `#` form each channel's digits are its high bits.
    let high = |digits: &str| -> Option<u8> {
        let value = u32::from_str_radix(digits, 16).ok()?;
        u8::try_from(match width {
            1 => value << 4,
            2 => value,
            3 => value >> 4,
            _ => value >> 8,
        })
        .ok()
    };
    Some(Rgba::from_rgb_u8(
        high(&hex[..width])?,
        high(&hex[width..2 * width])?,
        high(&hex[2 * width..])?,
    ))
}

/// A point in the bytes fed to the screen model where the embedded terminal
/// must act between two calls to the parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanEvent {
    /// The byte ends an OSC string.
    OscEnd { bel_terminated: bool },
    /// The byte ends a full reset (`ESC c`).
    FullReset,
}

/// Tracks where OSC strings and full resets end in the bytes fed to the
/// screen model, as `vte` reads them: BEL ends an OSC string, and so do ESC
/// (the start of ST), CAN and SUB. ESC starts a new escape sequence in any
/// state, so `ESC c` is a full reset even right after an OSC string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OscScan {
    Ground,
    Escape,
    Osc,
}

impl OscScan {
    /// Advance by one byte. Return an event when the byte ends an OSC string
    /// or a full reset.
    pub(super) fn advance(&mut self, byte: u8) -> Option<ScanEvent> {
        match (*self, byte) {
            (Self::Osc, 0x07) => {
                *self = Self::Ground;
                Some(ScanEvent::OscEnd {
                    bel_terminated: true,
                })
            }
            (Self::Osc, 0x1b) => {
                *self = Self::Escape;
                Some(ScanEvent::OscEnd {
                    bel_terminated: false,
                })
            }
            (Self::Osc, 0x18 | 0x1a) => {
                *self = Self::Ground;
                Some(ScanEvent::OscEnd {
                    bel_terminated: false,
                })
            }
            (Self::Osc, _) => None,
            (_, 0x1b) => {
                *self = Self::Escape;
                None
            }
            (Self::Escape, b']') => {
                *self = Self::Osc;
                None
            }
            (Self::Escape, b'c') => {
                *self = Self::Ground;
                Some(ScanEvent::FullReset)
            }
            _ => {
                *self = Self::Ground;
                None
            }
        }
    }
}

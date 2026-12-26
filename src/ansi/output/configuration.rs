use super::{
    AnsiWriter, Cell, CellColorIntent, ColorMode, CursorPlan, LinkPolicy, LinkState, Rgba,
    TextAttributes, UnderlineStyle, keep_first_error, plan_cursor_move,
};
use crate::ansi;
use std::io::Write;

impl<W: Write> AnsiWriter<W> {
    /// Create a new ANSI writer wrapping the given output.
    pub fn new(writer: W) -> Self {
        Self::with_color_mode(writer, ColorMode::TrueColor)
    }

    /// Create a new ANSI writer with specified color mode.
    pub fn with_color_mode(writer: W, color_mode: ColorMode) -> Self {
        Self::with_buffer(writer, color_mode, Vec::with_capacity(8192))
    }

    /// Create a writer that encodes into `buffer`, emptied first, so a
    /// renderer can keep one buffer across frames instead of allocating one
    /// per frame. [`into_buffer`](Self::into_buffer) hands it back.
    pub(crate) fn with_buffer(writer: W, color_mode: ColorMode, mut buffer: Vec<u8>) -> Self {
        buffer.clear();
        Self {
            writer,
            buffer,
            color_mode,
            link_policy: LinkPolicy::default(),
            pending_error: None,
            current_fg: None,
            current_bg: None,
            current_attrs: TextAttributes::empty(),
            link_state: LinkState::Closed,
            styled_underlines: false,
            explicit_width: false,
            current_underline: UnderlineStyle::None,
            current_underline_rgb: None,
            current_overline: false,
            cursor_row: 0,
            cursor_col: 0,
            row_origin: 0,
        }
    }

    /// Set the terminal row that row 0 of this writer maps to.
    ///
    /// Rows passed to [`move_cursor`](Self::move_cursor) stay relative to the
    /// origin; absolute moves (`CUP`, `VPA`) add it, and relative moves need
    /// nothing. A renderer that draws a footer below the top of the screen
    /// sets the footer's first terminal row here. The default is 0.
    pub fn set_row_origin(&mut self, origin: u32) {
        self.row_origin = origin;
    }

    /// The terminal row that row 0 of this writer maps to.
    #[must_use]
    pub fn row_origin(&self) -> u32 {
        self.row_origin
    }

    /// Move the cursor to row 0, column 0 with an absolute move, and track it
    /// there.
    ///
    /// With a zero origin this writes `ESC [ H`; otherwise a `CUP` to the
    /// origin row.
    pub fn write_home(&mut self) {
        if self.row_origin == 0 {
            self.write_str("\x1b[H");
            self.cursor_row = 0;
            self.cursor_col = 0;
        } else {
            self.move_cursor_absolute(0, 0);
        }
    }

    /// Move the cursor with an absolute `CUP`, whatever the tracked position,
    /// and track it there. `row` is relative to the row origin.
    ///
    /// [`move_cursor`](Self::move_cursor) plans from the tracked position,
    /// which is wrong after bytes the writer did not track (raw writes,
    /// newlines) and after a write that left the cursor waiting to wrap at the
    /// last column. This move is right after either.
    pub fn move_cursor_absolute(&mut self, row: u32, col: u32) {
        let result =
            CursorPlan::Absolute.emit(&mut self.buffer, (row.saturating_add(self.row_origin), col));
        keep_first_error(&mut self.pending_error, result);
        self.cursor_row = row;
        self.cursor_col = col;
    }

    /// Set the color output mode.
    pub fn set_color_mode(&mut self, mode: ColorMode) {
        if self.color_mode != mode {
            self.color_mode = mode;
            self.current_fg = None;
            self.current_bg = None;
        }
    }

    /// Get the current color output mode.
    #[must_use]
    pub fn color_mode(&self) -> ColorMode {
        self.color_mode
    }

    /// Set which hyperlinks this writer may emit.
    ///
    /// A policy that is not enabled makes the writer emit no OSC 8 bytes at
    /// all — neither opens nor closes — which is what a terminal without
    /// hyperlink support needs. Hyperlink support is never inferred from
    /// `COLORTERM`; that variable travels over ssh and says nothing about
    /// OSC 8 (upstream PR #879).
    pub fn set_link_policy(&mut self, policy: LinkPolicy) {
        self.link_policy = policy;
    }

    /// Get the hyperlink emission policy.
    #[must_use]
    pub fn link_policy(&self) -> &LinkPolicy {
        &self.link_policy
    }

    /// Set whether the terminal draws styled underlines (SGR `4:n`) and
    /// underline colours (SGR `58`).
    ///
    /// When off, which is the default, a cell with a curly, double, dotted or
    /// dashed underline gets a plain underline (SGR `4`) and no underline
    /// colour, and no colon sub-parameter is ever written: a terminal that
    /// does not parse `4:3` may read it as underline plus italic. The
    /// renderer sets this from [`Capabilities::styled_underlines`](crate::terminal::Capabilities::styled_underlines).
    pub fn set_styled_underlines(&mut self, enabled: bool) {
        self.styled_underlines = enabled;
    }

    /// Whether styled underlines and underline colours are written.
    #[must_use]
    pub fn styled_underlines(&self) -> bool {
        self.styled_underlines
    }

    /// Set whether multi-cell graphemes are wrapped in OSC 66 explicit-width
    /// sequences (`\x1b]66;w=N;...\x1b\\`), with `N` capped at 7 cells (GH #36).
    pub fn set_explicit_width(&mut self, enabled: bool) {
        self.explicit_width = enabled;
    }

    /// Whether OSC 66 explicit-width wrapping is enabled for wide graphemes.
    #[must_use]
    pub fn explicit_width(&self) -> bool {
        self.explicit_width
    }

    /// Declare the terminal's OSC 8 link state unknown.
    ///
    /// A frame cut short — a partial write, a crash, a resize mid-flush — can
    /// leave a link open in the terminal, and every character painted after it
    /// inherits that link. After this call the writer emits an explicit close
    /// before the first unlinked cell, so a repaint always starts from a known
    /// state (upstream PR #1230). It is a no-op when hyperlinks are not being
    /// emitted, which keeps the zero-OSC-8-bytes guarantee exact.
    pub fn mark_link_state_unknown(&mut self) {
        if self.link_policy.is_enabled() {
            self.link_state = LinkState::Unknown;
        }
    }

    /// Reset all state tracking.
    pub fn reset_state(&mut self) {
        self.current_fg = None;
        self.current_bg = None;
        self.current_attrs = TextAttributes::empty();
        self.link_state = LinkState::Closed;
        self.clear_extended_state();
        self.cursor_row = 0;
        self.cursor_col = 0;
    }

    /// Write raw bytes to the buffer.
    pub fn write_raw(&mut self, data: &[u8]) {
        self.buffer.extend_from_slice(data);
    }

    /// Write a raw string to the buffer.
    pub fn write_str(&mut self, s: &str) {
        self.buffer.extend_from_slice(s.as_bytes());
    }

    /// Move cursor to position, emitting the cheapest sequence.
    ///
    /// Every candidate is priced in bytes before anything is written (see
    /// `plan_cursor_move`); ties keep the absolute `CUP`. The predicted cost
    /// equals the emitted byte count, and a test holds that invariant.
    pub fn move_cursor(&mut self, row: u32, col: u32) {
        if row == self.cursor_row && col == self.cursor_col {
            return;
        }
        // Plan in terminal rows: relative moves are the same either way, and
        // absolute moves and their byte costs need the origin added.
        let from = (
            self.cursor_row.saturating_add(self.row_origin),
            self.cursor_col,
        );
        let to = (row.saturating_add(self.row_origin), col);
        let plan = plan_cursor_move(from, to);
        let result = plan.emit(&mut self.buffer, to);
        keep_first_error(&mut self.pending_error, result);
        self.cursor_row = row;
        self.cursor_col = col;
    }

    /// Set foreground color if different from current.
    ///
    /// The tier — truecolor, 256-color, ANSI-16, or nothing — comes from the
    /// writer's [`ColorMode`], which the renderer derives from the terminal's
    /// detected `ColorSupport`.
    pub fn set_fg(&mut self, color: Rgba) {
        self.set_fg_with_intent(color, CellColorIntent::Rgba);
    }

    /// Set foreground colour without discarding terminal palette intent.
    ///
    /// Explicit intent selects the terminal colour; `color` remains the
    /// fallback used when a 16-colour terminal cannot address an index.
    pub fn set_fg_with_intent(&mut self, color: Rgba, intent: CellColorIntent) {
        let (color, intent) = terminal_default(color, intent);
        if self.current_fg != Some((color, intent)) {
            self.write_intended_color(color, intent, true);
            self.current_fg = Some((color, intent));
        }
    }

    /// Set background color if different from current.
    ///
    /// Tier selection matches [`Self::set_fg`].
    pub fn set_bg(&mut self, color: Rgba) {
        self.set_bg_with_intent(color, CellColorIntent::Rgba);
    }

    /// Set background colour without discarding terminal palette intent.
    pub fn set_bg_with_intent(&mut self, color: Rgba, intent: CellColorIntent) {
        let (color, intent) = terminal_default(color, intent);
        if self.current_bg != Some((color, intent)) {
            self.write_intended_color(color, intent, false);
            self.current_bg = Some((color, intent));
        }
    }

    /// Apply both independent colour planes of a cell.
    pub(super) fn set_cell_colors(&mut self, cell: &Cell) {
        self.set_fg_with_intent(cell.fg, cell.fg_intent);
        self.set_bg_with_intent(cell.bg, cell.bg_intent);
    }

    fn write_intended_color(&mut self, color: Rgba, intent: CellColorIntent, foreground: bool) {
        if self.color_mode == ColorMode::NoColor {
            return;
        }
        let base = if foreground { 30 } else { 40 };
        let default = if foreground {
            ansi::color::FG_DEFAULT
        } else {
            ansi::color::BG_DEFAULT
        };
        match intent {
            CellColorIntent::Default => self.write_str(default),
            CellColorIntent::Named(named) => {
                let index = named.index();
                self.write_sgr_code(if index < 8 {
                    base + index
                } else {
                    base + 60 + index - 8
                });
            }
            // Indices 0 to 15 are the ANSI16 palette, which every colour tier
            // addresses directly.
            CellColorIntent::Indexed(index)
                if self.color_mode == ColorMode::Color16 && index < 16 =>
            {
                self.write_sgr_code(if index < 8 {
                    base + index
                } else {
                    base + 60 + index - 8
                });
            }
            CellColorIntent::Indexed(index) if self.color_mode != ColorMode::Color16 => {
                self.buffer.reserve(11);
                self.buffer.extend_from_slice(if foreground {
                    b"\x1b[38;5;"
                } else {
                    b"\x1b[48;5;"
                });
                ansi::push_u8_decimal(&mut self.buffer, index);
                self.buffer.push(b'm');
            }
            CellColorIntent::Rgba if color.is_transparent() => self.write_str(default),
            CellColorIntent::Rgba | CellColorIntent::Indexed(_) => {
                // Preserve legacy palette recognition only for RGBA callers.
                // An explicit index falls back to the available 16-colour tier.
                if let Some(index) = self.palette_index(color) {
                    self.write_sgr_code(if index < 8 {
                        base + index
                    } else {
                        base + 60 + index - 8
                    });
                } else if self.color_mode == ColorMode::TrueColor {
                    let (r, g, b) = color.to_rgb_u8();
                    self.buffer.reserve(19);
                    self.buffer.extend_from_slice(if foreground {
                        b"\x1b[38;2;"
                    } else {
                        b"\x1b[48;2;"
                    });
                    ansi::push_u8_decimal(&mut self.buffer, r);
                    self.buffer.push(b';');
                    ansi::push_u8_decimal(&mut self.buffer, g);
                    self.buffer.push(b';');
                    ansi::push_u8_decimal(&mut self.buffer, b);
                    self.buffer.push(b'm');
                } else {
                    let result = if foreground {
                        ansi::write_fg_color_with_mode(&mut self.buffer, color, self.color_mode)
                    } else {
                        ansi::write_bg_color_with_mode(&mut self.buffer, color, self.color_mode)
                    };
                    keep_first_error(&mut self.pending_error, result);
                }
            }
        }
    }

    /// The ANSI-16 index to emit for `color`, or `None` to use [`ColorMode`].
    ///
    /// Below truecolor, a color that is exactly one of the 16 named terminal
    /// colors goes out as SGR 30-37/90-97 rather than as a palette index, so
    /// the user's own theme decides how it looks (upstream #852). Truecolor
    /// terminals get the exact RGB they can render, so the substitution would
    /// only lose fidelity there.
    fn palette_index(&self, color: Rgba) -> Option<u8> {
        match self.color_mode {
            ColorMode::Color256 | ColorMode::Color16 => color.ansi_16_exact(),
            ColorMode::TrueColor | ColorMode::NoColor => None,
        }
    }

    /// Write a single-parameter SGR sequence.
    #[inline]
    fn write_sgr_code(&mut self, code: u8) {
        self.buffer.reserve(6);
        self.buffer.extend_from_slice(b"\x1b[");
        ansi::push_u8_decimal(&mut self.buffer, code);
        self.buffer.push(b'm');
    }
}

/// The writer's cache key for a colour: a transparent RGBA colour is written
/// as the terminal default, so it shares the default intent's key and a run
/// mixing the two writes the default once.
fn terminal_default(color: Rgba, intent: CellColorIntent) -> (Rgba, CellColorIntent) {
    match intent {
        CellColorIntent::Rgba if color.is_transparent() => {
            (Rgba::TRANSPARENT, CellColorIntent::Default)
        }
        CellColorIntent::Default => (Rgba::TRANSPARENT, CellColorIntent::Default),
        _ => (color, intent),
    }
}

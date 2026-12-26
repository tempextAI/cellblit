//! Constant ANSI escape sequences.

/// Reset all attributes to default.
pub const RESET: &str = "\x1b[0m";

/// Clear entire screen.
pub const CLEAR_SCREEN: &str = "\x1b[2J";

/// Erase scrollback buffer (may not be supported by all terminals).
pub const ERASE_SCROLLBACK: &str = "\x1b[3J";

/// Clear from cursor to end of screen.
pub const CLEAR_SCREEN_BELOW: &str = "\x1b[J";

/// Clear from cursor to beginning of screen.
pub const CLEAR_SCREEN_ABOVE: &str = "\x1b[1J";

/// Clear entire line.
pub const CLEAR_LINE: &str = "\x1b[2K";

/// Clear from cursor to end of line.
pub const CLEAR_LINE_RIGHT: &str = "\x1b[K";

/// Clear from cursor to beginning of line.
pub const CLEAR_LINE_LEFT: &str = "\x1b[1K";

/// Hide cursor.
pub const CURSOR_HIDE: &str = "\x1b[?25l";

/// Show cursor.
pub const CURSOR_SHOW: &str = "\x1b[?25h";

/// Save cursor position (DEC).
pub const CURSOR_SAVE: &str = "\x1b7";

/// Restore cursor position (DEC).
pub const CURSOR_RESTORE: &str = "\x1b8";

/// Move cursor to home position (1,1).
pub const CURSOR_HOME: &str = "\x1b[H";

/// Reset cursor color to default (OSC 112).
pub const CURSOR_COLOR_RESET: &str = "\x1b]112\x07";

/// Generate cursor color sequence (OSC 12).
///
/// Uses the OSC 12 sequence to set cursor color to an RGB value.
#[must_use]
pub fn cursor_color(r: u8, g: u8, b: u8) -> String {
    format!("\x1b]12;#{r:02x}{g:02x}{b:02x}\x07")
}

/// Set terminal background color (OSC 11).
///
/// Upstream parity: mirrors anomalyco/opentui `setTerminalBgColorOutput`
/// (commit 8de7a016, 2026-04-16). Terminals that honor OSC 11 sync their
/// chrome/gutter background to the renderer-supplied color — useful for
/// Ghostty, iTerm2, WezTerm where the terminal chrome otherwise reads as
/// a different color than the TUI canvas. Terminals that don't support
/// OSC 11 silently ignore the sequence.
#[must_use]
pub fn set_terminal_bg_color(r: u8, g: u8, b: u8) -> String {
    format!("\x1b]11;rgb:{r:02x}/{g:02x}/{b:02x}\x07")
}

/// Reset terminal background color to terminal default (OSC 111).
///
/// Upstream parity: mirrors anomalyco/opentui `resetTerminalBgColor`
/// (commit 8de7a016, 2026-04-16). Emit during renderer shutdown / restore
/// so the terminal returns to its user-configured default background.
pub const TERMINAL_BG_COLOR_RESET: &str = "\x1b]111\x07";

/// Enable alternative screen buffer.
pub const ALT_SCREEN_ON: &str = "\x1b[?1049h";

/// Disable alternative screen buffer.
pub const ALT_SCREEN_OFF: &str = "\x1b[?1049l";

/// Enable mouse tracking (all events).
pub const MOUSE_ON: &str = "\x1b[?1003h\x1b[?1006h";

/// Disable mouse tracking.
pub const MOUSE_OFF: &str = "\x1b[?1003l\x1b[?1006l";

/// Enable click-only mouse tracking (DECSET 1000 press/release with SGR 1006 coordinates).
///
/// Leaves motion reporting (DECSET 1002 and 1003) disabled so terminals keep
/// native drag selection while still reporting clicks and wheel events.
pub const MOUSE_CLICKS_ON: &str = "\x1b[?1000h\x1b[?1006h";

/// Disable click-only mouse tracking (DECRST 1000 and SGR 1006).
pub const MOUSE_CLICKS_OFF: &str = "\x1b[?1000l\x1b[?1006l";

/// Enable bracketed paste mode.
pub const BRACKETED_PASTE_ON: &str = "\x1b[?2004h";

/// Disable bracketed paste mode.
pub const BRACKETED_PASTE_OFF: &str = "\x1b[?2004l";

/// Enable focus tracking.
pub const FOCUS_ON: &str = "\x1b[?1004h";

/// Disable focus tracking.
pub const FOCUS_OFF: &str = "\x1b[?1004l";

/// Subscribe to color-scheme change notifications (DECSET 2031).
///
/// Upstream evidence: anomalyco/opentui #513. While mode 2031 is set the
/// terminal sends `CSI ? 997 ; 1 n` when it switches to a dark scheme and
/// `CSI ? 997 ; 2 n` when it switches to a light one, unprompted. Terminals
/// that do not implement the mode ignore the sequence and never answer.
pub const COLOR_SCHEME_UPDATES_ON: &str = "\x1b[?2031h";

/// Unsubscribe from color-scheme change notifications (DECRST 2031).
///
/// Must be sent before the application exits, or the terminal keeps sending
/// `CSI ? 997 ; Ps n` notices to whatever owns the terminal next.
pub const COLOR_SCHEME_UPDATES_OFF: &str = "\x1b[?2031l";

/// Enable Unicode grapheme cluster width mode (DECSET 2027, upstream PR #1986).
pub const UNICODE_GRAPHEME_ON: &str = "\x1b[?2027h";

/// Disable Unicode grapheme cluster width mode (DECRST 2027, upstream PR #1986).
pub const UNICODE_GRAPHEME_OFF: &str = "\x1b[?2027l";

/// Request terminal size (XTWINOPS).
pub const REQUEST_SIZE: &str = "\x1b[18t";

/// Terminal capability query sequences.
pub mod query {
    /// Primary device attributes (DA1).
    pub const DEVICE_ATTRIBUTES: &str = "\x1b[c";
    /// Secondary device attributes (DA2).
    pub const DEVICE_ATTRIBUTES_SECONDARY: &str = "\x1b[>c";
    /// XTVERSION query.
    pub const XTVERSION: &str = "\x1b[>0q";
    /// Pixel resolution query.
    pub const PIXEL_RESOLUTION: &str = "\x1b[14t";
    /// Kitty keyboard protocol query.
    pub const KITTY_KEYBOARD: &str = "\x1b[?u";
    /// DECRPM query for synchronized output mode 2026 (GH #33 / upstream PR #1851).
    pub const DECRPM_SYNCHRONIZED_OUTPUT: &str = "\x1b[?2026$p";
    /// DECRPM query for Unicode grapheme cluster mode 2027 (GH #61 / upstream PR #1920).
    pub const DECRPM_UNICODE_GRAPHEME: &str = "\x1b[?2027$p";
    /// Device status report for the current cursor position.
    pub const CURSOR_POSITION: &str = "\x1b[6n";
    /// XTGETTCAP query for the terminal's OSC 52 (`Ms`) entry.
    pub const OSC52: &str = "\x1bP+q4d73\x1b\\";
    /// XTGETTCAP query for 24-bit color (`RGB`, GH #65 / upstream PR #1941).
    pub const TRUECOLOR_RGB: &str = "\x1bP+q524742\x1b\\";
    /// XTGETTCAP query for 24-bit color (`Tc`, sent separately from `RGB`).
    pub const TRUECOLOR_TC: &str = "\x1bP+q5463\x1b\\";
    /// OSC 66 explicit-width probe, containing one space.
    pub const EXPLICIT_WIDTH: &str = "\x1b]66;w=1; \x1b\\";
    /// OSC 66 scaled-text probe, containing one space scaled to 2 cells.
    pub const SCALED_TEXT: &str = "\x1b]66;s=2; \x1b\\";
}

/// Set window title prefix.
pub const TITLE_PREFIX: &str = "\x1b]0;";

/// Set window title suffix.
pub const TITLE_SUFFIX: &str = "\x1b\\";

/// Soft reset (RIS).
pub const SOFT_RESET: &str = "\x1bc";

/// Cursor style constants.
pub mod cursor_style {
    /// Block cursor (blinking).
    pub const BLOCK_BLINK: &str = "\x1b[1 q";
    /// Block cursor (steady).
    pub const BLOCK_STEADY: &str = "\x1b[2 q";
    /// Underline cursor (blinking).
    pub const UNDERLINE_BLINK: &str = "\x1b[3 q";
    /// Underline cursor (steady).
    pub const UNDERLINE_STEADY: &str = "\x1b[4 q";
    /// Bar cursor (blinking).
    pub const BAR_BLINK: &str = "\x1b[5 q";
    /// Bar cursor (steady).
    pub const BAR_STEADY: &str = "\x1b[6 q";
    /// Default cursor style.
    pub const DEFAULT: &str = "\x1b[0 q";
}

/// Synchronous update sequences (for flicker-free rendering).
pub mod sync {
    /// Begin synchronized update.
    pub const BEGIN: &str = "\x1b[?2026h";
    /// End synchronized update.
    pub const END: &str = "\x1b[?2026l";
}

/// Color reset sequences.
pub mod color {
    /// Reset foreground to default.
    pub const FG_DEFAULT: &str = "\x1b[39m";
    /// Reset background to default.
    pub const BG_DEFAULT: &str = "\x1b[49m";
}

/// Attribute reset sequences.
pub mod attr {
    /// Reset bold/dim.
    pub const RESET_INTENSITY: &str = "\x1b[22m";
    /// Reset italic.
    pub const RESET_ITALIC: &str = "\x1b[23m";
    /// Reset underline.
    pub const RESET_UNDERLINE: &str = "\x1b[24m";
    /// Reset blink.
    pub const RESET_BLINK: &str = "\x1b[25m";
    /// Reset inverse.
    pub const RESET_INVERSE: &str = "\x1b[27m";
    /// Reset hidden.
    pub const RESET_HIDDEN: &str = "\x1b[28m";
    /// Reset strikethrough.
    pub const RESET_STRIKETHROUGH: &str = "\x1b[29m";
}

#[cfg(test)]
mod tests;

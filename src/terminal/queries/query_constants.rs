pub use crate::ansi::sequences::query::DECRPM_UNICODE_GRAPHEME;
pub use crate::ansi::sequences::query::DEVICE_ATTRIBUTES as DA1;
pub use crate::ansi::sequences::query::DEVICE_ATTRIBUTES_SECONDARY as DA2;
pub use crate::ansi::sequences::query::KITTY_KEYBOARD;
pub use crate::ansi::sequences::query::OSC52;
pub use crate::ansi::sequences::query::PIXEL_RESOLUTION;
pub use crate::ansi::sequences::query::TRUECOLOR_RGB;
pub use crate::ansi::sequences::query::TRUECOLOR_TC;
pub use crate::ansi::sequences::query::XTVERSION;

/// Cursor save and the startup-position report requested before queries.
pub const CURSOR_PROBE_PREFIX: &str = concat!("\x1b[s", "\x1b[6n");

/// OSC 66 explicit-width and scaled-text reports.
///
/// A terminal that implements OSC 66 draws each one-space payload at the
/// home position, the second one scaled to two rows and two columns.
/// [`Terminal::query_capabilities`](crate::terminal::Terminal::query_capabilities)
/// therefore sends this probe only on the alternate screen, where those
/// cells belong to the application.
pub const OSC66_PROBE: &str = concat!(
    "\x1b[H",
    "\x1b]66;w=1; \x1b\\",
    "\x1b[6n",
    "\x1b[H",
    "\x1b]66;s=2; \x1b\\",
    "\x1b[6n"
);

/// Restore the cursor saved before capability queries.
pub const CURSOR_PROBE_SUFFIX: &str = "\x1b[u";

/// Query direct Kitty graphics transmission without storing an image.
pub const KITTY_GRAPHICS: &str = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";
const _: () = assert!(crate::terminal::graphics::KITTY_CAPABILITY_PROBE_IMAGE_ID == 31);

/// XTSMGRAPHICS read of the sixel color register count: `CSI ? 1 ; 1 S`.
///
/// The second parameter is the action, and 1 means "read the current
/// value"; nothing is set by this query.
pub const XTSMGRAPHICS_COLOR_REGISTERS: &str = "\x1b[?1;1S";

/// XTSMGRAPHICS read of the maximum sixel geometry: `CSI ? 2 ; 1 S`.
pub const XTSMGRAPHICS_SIXEL_GEOMETRY: &str = "\x1b[?2;1S";

/// Query the terminal's default foreground color (OSC 10).
pub const DEFAULT_FOREGROUND_COLOR: &str = "\x1b]10;?\x1b\\";

/// Query the terminal's default background color (OSC 11).
pub const DEFAULT_BACKGROUND_COLOR: &str = "\x1b]11;?\x1b\\";

/// Query the terminal's text cursor color (OSC 12).
pub const CURSOR_COLOR: &str = "\x1b]12;?\x1b\\";

/// Query one indexed palette entry (OSC 4).
#[must_use]
pub fn palette_color(index: u8) -> String {
    format!("\x1b]4;{index};?\x1b\\")
}

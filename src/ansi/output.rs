//! Buffered ANSI output writer with state tracking.

use crate::ansi::ColorMode;
use crate::cell::{Cell, CellColorIntent};
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPolicy;
use crate::style::{ExtendedStyle, TextAttributes, UnderlineStyle};
use std::io::{self, Write};

/// The underline colour the terminal holds: RGB or a palette index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnderlineInk {
    Rgb(u8, u8, u8),
    Indexed(u8),
}

/// What the writer believes the terminal's OSC 8 link state to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkState {
    /// A previous frame may have left a link open; the next unlinked cell
    /// must emit an explicit close before it is written.
    Unknown,
    /// No link region is open.
    Closed,
    /// The link with this ID is open.
    Open(u32),
}

/// Keep the first encode error so [`AnsiWriter::flush`] can return it.
///
/// The encoders write into a `Vec<u8>`, which does not fail today; if an
/// encoder ever does, the setter has no `Result` to return, so the error waits
/// for the next flush instead of being lost. Only the kind is kept: an
/// `io::Error` field would take `UnwindSafe` away from `AnsiWriter`, which
/// callers of 0.27.0 may rely on.
fn keep_first_error(slot: &mut Option<io::ErrorKind>, result: io::Result<()>) {
    if let Err(error) = result {
        slot.get_or_insert(error.kind());
    }
}

/// Buffered writer that tracks ANSI state to minimize escape sequences.
pub struct AnsiWriter<W: Write> {
    writer: W,
    buffer: Vec<u8>,

    // Color output mode
    color_mode: ColorMode,

    // Which hyperlinks may be emitted
    link_policy: LinkPolicy,

    // First encode error since the last flush
    pending_error: Option<io::ErrorKind>,

    // Current state for delta encoding
    current_fg: Option<(Rgba, CellColorIntent)>,
    current_bg: Option<(Rgba, CellColorIntent)>,
    current_attrs: TextAttributes,
    link_state: LinkState,

    // Extended styles: whether the terminal draws styled and coloured
    // underlines, and the underline style, underline colour and overline it
    // currently shows.
    styled_underlines: bool,
    // Whether the terminal honors OSC 66 explicit cell-width sequences
    // (`\x1b]66;w=N;...\x1b\\`, width capped at 7 cells per GH #36).
    explicit_width: bool,
    current_underline: UnderlineStyle,
    current_underline_rgb: Option<UnderlineInk>,
    current_overline: bool,

    // Cursor position
    cursor_row: u32,
    cursor_col: u32,
    // Terminal row that cursor row 0 maps to.
    row_origin: u32,
}

mod cells;
mod configuration;
mod cursor;
mod styling;

use cursor::{CursorPlan, plan_cursor_move};

#[cfg(test)]
mod tests {
    mod core;
    mod links;
    mod misc;
    mod state;
}

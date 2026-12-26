//! Pure measurement of text as an [`EditBuffer`](super::EditBuffer) draws it.

use super::EditBuffer;
use crate::text::view::cluster_width;
use crate::unicode::WidthMethod;

const DEFAULT_EDIT_TAB_WIDTH: u8 = 4;

/// Return the display offset at the end of `text` in an edit buffer with the
/// given width method and tab width.
///
/// The result includes control notation, a fixed-width tab, and one cell for
/// each LF, CR, or CRLF line break. The function does not allocate or retain
/// `text`. `None` selects the tab width of a new edit buffer. A width of zero
/// also selects that default. Other widths use the edit-buffer rule: values
/// below 2 become 2, values above 254 become 254, and odd values round up.
#[must_use]
pub fn measure_edit_text(text: &str, width_method: WidthMethod, tab_width: Option<u8>) -> usize {
    measure_edit_text_with_tab_width(text, width_method, effective_tab_width(tab_width))
}

pub(super) fn effective_tab_width(tab_width: Option<u8>) -> usize {
    let tab_width = tab_width.unwrap_or(DEFAULT_EDIT_TAB_WIDTH);
    if tab_width == 0 {
        return usize::from(DEFAULT_EDIT_TAB_WIDTH);
    }
    let tab_width = tab_width.clamp(2, 254);
    usize::from(tab_width + tab_width % 2)
}

fn measure_edit_text_with_tab_width(
    text: &str,
    width_method: WidthMethod,
    tab_width: usize,
) -> usize {
    let mut offset = 0usize;
    let mut remaining = text;

    loop {
        let break_start = remaining.find(['\r', '\n']).unwrap_or(remaining.len());
        offset = offset.saturating_add(measure_line(
            &remaining[..break_start],
            width_method,
            tab_width,
        ));
        if break_start == remaining.len() {
            return offset;
        }

        offset = offset.saturating_add(1);
        let break_len = usize::from(remaining[break_start..].starts_with("\r\n")) + 1;
        remaining = &remaining[break_start + break_len..];
    }
}

fn measure_line(line: &str, width_method: WidthMethod, tab_width: usize) -> usize {
    crate::unicode::graphemes_with_method(line, width_method).fold(0usize, |width, grapheme| {
        let grapheme_width = if grapheme == "\t" {
            tab_width
        } else {
            cluster_width(grapheme, width_method, true)
        };
        width.saturating_add(grapheme_width)
    })
}

impl EditBuffer {
    /// Return the display offset at the end of `text` without storing it.
    ///
    /// This uses this editor's width method and tab-width setting. It includes
    /// control notation, fixed-width tabs, and one cell per LF, CR, or CRLF
    /// line break. The buffer text, cursor, undo history, and callbacks stay
    /// unchanged.
    #[must_use]
    pub fn measure_text(&self, text: &str) -> usize {
        measure_edit_text(
            text,
            self.buffer().width_method(),
            Some(self.buffer().tab_width()),
        )
    }
}

//! IME preedit / composition state and visual overlay rendering for
//! [`InputRenderable`](super::InputRenderable) and
//! [`TextareaRenderable`](super::TextareaRenderable).
//!
//! Mirrors native OS IME composition (`NSTextInputClient`, Windows TSF,
//! Wayland text-input, `anomalyco/rune` `#3410`): active preedit text renders
//! underlined at the visual caret without mutating the underlying
//! [`EditBuffer`](crate::text::EditBuffer) or undo stack until committed.

use crate::buffer::{OptimizedBuffer, fit_text_to_width};
use crate::style::{Style, TextAttributes};
use crate::text::EditorView;
use crate::unicode::{graphemes, is_terminal_control};

/// Uncommitted IME composition (preedit) state bridged from a host shell or
/// terminal input layer into a retained text editor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImePreedit {
    /// Active composition text (empty means no active composition).
    pub text: String,
    /// Optional highlighted clause/caret range in character offsets within `text`.
    pub cursor_range: Option<(usize, usize)>,
}

impl ImePreedit {
    /// Create an IME preedit with no highlighted clause range.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cursor_range: None,
        }
    }

    /// Create an IME preedit with a highlighted character range `[start, end)`.
    ///
    /// Endpoints are normalized so `start <= end <= text.chars().count()`.
    #[must_use]
    pub fn with_cursor_range(text: impl Into<String>, start: usize, end: usize) -> Self {
        let text = text.into();
        let len = text.chars().count();
        let s = start.min(len);
        let e = end.min(len);
        let range = if s <= e { (s, e) } else { (e, s) };
        Self {
            text,
            cursor_range: Some(range),
        }
    }

    /// Whether the composition text is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Character count of [`Self::text`].
    #[must_use]
    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    /// Strip line breaks and map clause endpoints to the retained characters.
    #[must_use]
    pub(super) fn into_single_line(self) -> Self {
        let Some((start, end)) = self.cursor_range else {
            return Self::new(super::single_line(&self.text));
        };
        let mut text = self.text;
        let (mut index, mut new_start, mut new_end) = (0, 0, 0);
        text.retain(|ch| {
            let keep = !matches!(ch, '\r' | '\n');
            new_start += usize::from(keep && index < start);
            new_end += usize::from(keep && index < end);
            index += 1;
            keep
        });
        Self {
            text,
            cursor_range: Some((new_start.min(new_end), new_start.max(new_end))),
        }
    }
}

/// Draw the preedit at the editor's visible caret after drawing the editor.
pub(super) fn draw_ime_preedit_for_core(
    core: &super::EditorCore,
    editor: &EditorView,
    buffer: &mut OptimizedBuffer,
    (x, y): (u32, u32),
    (width, height): (u32, u32),
    base_style: Style,
) {
    let Some(preedit) = core.ime_preedit.as_ref() else {
        return;
    };
    let cursor = editor.visual_cursor(width, height);
    let (scroll_x, scroll_y) = editor.scroll();
    let Some(col) = cursor.visual_col.checked_sub(scroll_x) else {
        return;
    };
    let Some(row) = cursor.visual_row.checked_sub(scroll_y) else {
        return;
    };
    let col = col.saturating_add(editor.gutter_width());
    if col >= width || row >= height {
        return;
    }

    let method = editor.edit_buffer().buffer().width_method();
    crate::unicode::with_width_method(method, || {
        draw_ime_preedit_overlay(
            buffer,
            x.saturating_add(col),
            y.saturating_add(row),
            x.saturating_add(width),
            preedit,
            base_style,
        );
    });
}

/// Draw a masked IME preedit overlay starting at `(col, row)`, substituting
/// `mask_char` for every grapheme cluster so hidden secure inputs never leak
/// uncommitted composition text into the buffer.
pub(super) fn draw_ime_preedit_masked(
    buffer: &mut OptimizedBuffer,
    col: u32,
    row: u32,
    right: u32,
    preedit: &ImePreedit,
    mask_char: char,
    base_style: Style,
) {
    let mut masked = String::new();
    let mut clause_start = 0_usize;
    let mut clause_end = 0_usize;
    let mut char_idx = 0_usize;
    let mut masked_idx = 0_usize;
    for cluster in graphemes(&preedit.text) {
        let cluster_chars = cluster.chars().count();
        if cluster != "\t" && cluster.chars().any(is_terminal_control) {
            char_idx += cluster_chars;
            continue;
        }
        if let Some((start, end)) = preedit.cursor_range {
            if char_idx < start {
                clause_start = masked_idx + 1;
            }
            if char_idx < end {
                clause_end = masked_idx + 1;
            }
        }
        masked.push(mask_char);
        char_idx += cluster_chars;
        masked_idx += 1;
    }
    let masked_preedit = ImePreedit {
        text: masked,
        cursor_range: preedit.cursor_range.map(|_| (clause_start, clause_end)),
    };
    draw_ime_preedit_overlay(buffer, col, row, right, &masked_preedit, base_style);
}

/// Draw whole clusters on one row. Underline the composition and invert the
/// clusters that overlap its active clause.
fn draw_ime_preedit_overlay(
    buffer: &mut OptimizedBuffer,
    mut col: u32,
    row: u32,
    right: u32,
    preedit: &ImePreedit,
    base_style: Style,
) {
    let right = right.min(buffer.width());
    let mut char_idx = 0;
    for cluster in graphemes(&preedit.text) {
        let start_idx = char_idx;
        char_idx += cluster.chars().count();
        if cluster != "\t" && cluster.chars().any(is_terminal_control) {
            continue;
        }
        let (fitted, width) = fit_text_to_width(cluster, right.saturating_sub(col), false);
        if fitted.is_empty() {
            break;
        }
        if width == 0 {
            continue;
        }
        let highlighted = preedit.cursor_range.is_some_and(|(start, end)| {
            if start == end {
                start_idx == start
            } else {
                start_idx < end && char_idx > start
            }
        });
        let mut attributes = base_style.attributes | TextAttributes::UNDERLINE;
        if highlighted {
            attributes |= TextAttributes::INVERSE;
        }
        // A parent scissor can clip inside the editor viewport. Avoid the
        // buffer's partial-tab and clipped-wide-glyph fallback writes.
        if buffer.is_visible(col, row) && buffer.is_visible(col + width - 1, row) {
            buffer.draw_text(
                col,
                row,
                cluster,
                Style {
                    attributes,
                    ..base_style
                },
            );
        }
        col += width;
    }
}

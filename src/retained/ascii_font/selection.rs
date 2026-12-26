//! `AsciiFontSelectionHelper`: upstream `ASCIIFontSelectionHelper`
//! (`lib/selection.ts` at `da5507e1`).

use std::ops::Range;

use super::{AsciiFontName, coordinate_to_character_index};
use crate::retained::selection::LocalSelectionBounds;

/// Turns a renderer-level selection into a character range of one line of
/// ASCII-font text. Port of upstream `ASCIIFontSelectionHelper` at the stable
/// pin `da5507e1`.
///
/// Upstream builds the helper with two getters for the text and the font.
/// Here each call takes the text and font instead, so the helper owns only
/// the selected range.
///
/// The range follows the pinned rules, which read the anchor as the start and
/// the focus as the end:
///
/// - Nothing is selected when the anchor is below the text's last row or the
///   focus is above its first row.
/// - The range starts at 0, or, when the anchor is on one of the text's rows
///   and right of column 0, at the character boundary nearest the anchor
///   ([`coordinate_to_character_index`]).
/// - The range ends after the last character, or, when the focus is on one of
///   the text's rows, at the boundary nearest the focus (0 when the focus is
///   left of column 0).
/// - A range that would be empty or reversed selects nothing. So, as at the
///   pin, a selection dragged right to left on one row selects nothing.
///
/// The reviewed head `32d67005` replaced these rules with an ordered,
/// cell-inclusive range; this helper keeps the pinned ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AsciiFontSelectionHelper {
    selection: Option<Range<usize>>,
}

impl AsciiFontSelectionHelper {
    /// A helper with nothing selected.
    #[must_use]
    pub const fn new() -> Self {
        Self { selection: None }
    }

    /// Whether a range is selected: upstream `hasSelection`.
    #[must_use]
    pub const fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    /// The selected range of character indexes: upstream `getSelection`,
    /// whose `{ start, end }` is `start..end` here.
    #[must_use]
    pub fn selection(&self) -> Option<Range<usize>> {
        self.selection.clone()
    }

    /// Upstream `shouldStartSelection`: whether a press at local cell
    /// `(local_x, local_y)` of a `width` by `height` text may start a
    /// selection. Any cell inside the text may.
    #[must_use]
    pub fn should_start_selection(
        &self,
        text: &str,
        font: AsciiFontName,
        local_x: i32,
        local_y: i32,
        width: u32,
        height: u32,
    ) -> bool {
        if local_x < 0
            || i64::from(local_x) >= i64::from(width)
            || local_y < 0
            || i64::from(local_y) >= i64::from(height)
        {
            return false;
        }
        // Upstream also requires `0 <= index <= text.length`, which every
        // index meets.
        let index = coordinate_to_character_index(local_x, text, font);
        index <= text.chars().count()
    }

    /// Upstream `onLocalSelectionChanged`: apply a selection in the text's
    /// local cells, or clear it with `None`, and return whether the selected
    /// range changed.
    ///
    /// `height` is the text's height in rows. Upstream also takes the width,
    /// which the pinned rules do not read.
    pub fn on_local_selection_changed(
        &mut self,
        text: &str,
        font: AsciiFontName,
        selection: Option<&LocalSelectionBounds>,
        height: u32,
    ) -> bool {
        let previous = self.selection.take();
        let Some(bounds) = selection else {
            return previous.is_some();
        };
        let last_row = i64::from(height) - 1;
        let (start_x, start_y) = (bounds.anchor_x, i64::from(bounds.anchor_y));
        let (end_x, end_y) = (bounds.focus_x, i64::from(bounds.focus_y));
        if last_row < start_y || end_y < 0 {
            return previous.is_some();
        }
        let length = text.chars().count();
        let mut start = 0;
        let mut end = length;
        if start_y >= 0 && start_x > 0 {
            start = coordinate_to_character_index(start_x, text, font);
        }
        if end_y <= last_row {
            end = if end_x >= 0 {
                coordinate_to_character_index(end_x, text, font)
            } else {
                0
            };
        }
        if start < end && end <= length {
            self.selection = Some(start..end);
        }
        previous != self.selection
    }
}

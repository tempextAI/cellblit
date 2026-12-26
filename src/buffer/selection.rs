//! Screen-coordinate text selection over a cell buffer.
//!
//! A selection is two points on the screen: where the drag started (the
//! anchor) and where it is now (the focus). The text between them follows the
//! flow of the lines, the way a selection behaves in any editor or browser:
//! the first row is taken from the anchor to the end of the row, whole rows in
//! between are taken entirely, and the last row is taken up to the focus. It is
//! not a rectangle, so dragging across a wrapped paragraph yields the sentence
//! a reader sees rather than a column of it.
//!
//! The end point is exclusive: dragging from column 2 to column 5 takes
//! columns 2, 3 and 4.
//!
//! Two operations are offered on [`OptimizedBuffer`], and they are deliberately
//! the only two: paint the selected cells, and read the selected text back.
//! Deciding what a drag means, when to copy, and where the text goes is the
//! application's business, not the renderer's.

use super::OptimizedBuffer;
use crate::cell::CellContent;
use crate::grapheme_pool;
use crate::style::Style;

/// A run of selected text on screen, from an anchor point to a focus point.
///
/// The two points may be given in either order; the drag that produced them
/// may run up the screen as easily as down. [`ScreenSelection::normalized`]
/// puts them back into reading order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenSelection {
    /// Column where the drag started.
    pub anchor_x: u32,
    /// Row where the drag started.
    pub anchor_y: u32,
    /// Column where the drag currently is.
    pub focus_x: u32,
    /// Row where the drag currently is.
    pub focus_y: u32,
}

impl ScreenSelection {
    /// Create a selection from an anchor point and a focus point.
    #[must_use]
    pub fn new(anchor_x: u32, anchor_y: u32, focus_x: u32, focus_y: u32) -> Self {
        Self {
            anchor_x,
            anchor_y,
            focus_x,
            focus_y,
        }
    }

    /// The two points in reading order, as `(start_x, start_y, end_x, end_y)`.
    ///
    /// The start is whichever point comes first going down the screen and then
    /// across; the end is the other one.
    #[must_use]
    pub fn normalized(&self) -> (u32, u32, u32, u32) {
        if (self.anchor_y, self.anchor_x) <= (self.focus_y, self.focus_x) {
            (self.anchor_x, self.anchor_y, self.focus_x, self.focus_y)
        } else {
            (self.focus_x, self.focus_y, self.anchor_x, self.anchor_y)
        }
    }

    /// Whether the selection covers no cells, because the two points coincide.
    ///
    /// A click that never became a drag is empty, which is how a caller tells a
    /// click on a button apart from a selection of one character.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.anchor_x == self.focus_x && self.anchor_y == self.focus_y
    }

    /// Whether the cell at `(x, y)` falls inside the selection.
    ///
    /// Rows above the start and below the end are outside. On the start row the
    /// selection runs from the start column to the end of the row; on the end
    /// row it runs from the beginning of the row up to, but not including, the
    /// end column. A selection confined to one row is the span between the two
    /// columns.
    #[must_use]
    pub fn contains(&self, x: u32, y: u32) -> bool {
        let (start_x, start_y, end_x, end_y) = self.normalized();
        if y < start_y || y > end_y {
            return false;
        }
        if start_y == end_y {
            return x >= start_x && x < end_x;
        }
        if y == start_y {
            return x >= start_x;
        }
        if y == end_y {
            return x < end_x;
        }
        true
    }

    /// The half-open column range selected on row `y`, given the row width.
    ///
    /// Returns `None` when the row lies outside the selection.
    #[must_use]
    pub fn row_range(&self, y: u32, width: u32) -> Option<(u32, u32)> {
        let (start_x, start_y, end_x, end_y) = self.normalized();
        if y < start_y || y > end_y {
            return None;
        }
        let from = if y == start_y { start_x } else { 0 };
        let to = if y == end_y { end_x } else { width };
        let from = from.min(width);
        let to = to.min(width);
        if from >= to { None } else { Some((from, to)) }
    }
}

impl OptimizedBuffer {
    /// Paint `style` over every cell the selection covers.
    ///
    /// The cells keep their content; only their colours and attributes change,
    /// so this runs over a finished frame to show what is selected without
    /// redrawing anything.
    pub fn apply_selection_style(&mut self, selection: ScreenSelection, style: Style) {
        if selection.is_empty() {
            return;
        }
        let (width, height) = self.size();
        for y in 0..height {
            let Some((from, to)) = selection.row_range(y, width) else {
                continue;
            };
            for x in from..to {
                if let Some(cell) = self.get_mut(x, y) {
                    cell.apply_style(style);
                }
            }
        }
    }

    /// Read back the text the selection covers.
    ///
    /// Rows are joined with newlines and trailing blanks are dropped from each
    /// row, because a cell buffer is padded with spaces out to its full width
    /// and copying that padding would paste a block of whitespace after every
    /// line. Continuation cells, the second half of a double-width character,
    /// contribute nothing: the character was already emitted by the cell that
    /// starts it.
    ///
    /// An empty selection yields an empty string.
    #[must_use]
    pub fn selected_text(&self, selection: ScreenSelection) -> String {
        if selection.is_empty() {
            return String::new();
        }
        let (width, height) = self.size();
        let mut rows: Vec<String> = Vec::new();
        let mut saw_row = false;

        for y in 0..height {
            let Some((from, to)) = selection.row_range(y, width) else {
                if saw_row {
                    break;
                }
                continue;
            };
            saw_row = true;

            let mut row = String::new();
            for x in from..to {
                let Some(cell) = self.get(x, y) else { continue };
                match cell.content {
                    CellContent::Char(c) => row.push(c),
                    CellContent::Empty => row.push(' '),
                    CellContent::Continuation => {}
                    CellContent::Grapheme(id) => match grapheme_pool::resolve_global(id) {
                        Some(text) => row.push_str(&text),
                        None => {
                            for _ in 0..id.width() {
                                row.push(' ');
                            }
                        }
                    },
                }
            }
            rows.push(row.trim_end().to_string());
        }

        rows.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    fn two_line_buffer() -> OptimizedBuffer {
        let mut buf = OptimizedBuffer::new(20, 3);
        buf.draw_text(0, 0, "hello world", Style::NONE);
        buf.draw_text(0, 1, "second line", Style::NONE);
        buf
    }

    #[test]
    fn drag_across_two_lines_takes_the_text_between_the_points_not_a_rectangle() {
        let buf = two_line_buffer();
        // Both points sit at column 6. A rectangular selection would take one
        // column and yield "w\ns"; a text selection runs to the end of the
        // first row and into the second.
        let text = buf.selected_text(ScreenSelection::new(6, 0, 6, 1));
        assert_eq!(text, "world\nsecond");
    }

    #[test]
    fn selected_text_matches_what_is_on_screen() {
        let buf = two_line_buffer();
        let sel = ScreenSelection::new(0, 0, 11, 1);
        assert_eq!(buf.selected_text(sel), "hello world\nsecond line");
    }

    #[test]
    fn selected_text_drops_the_blank_padding_after_each_line() {
        let buf = two_line_buffer();
        // The buffer is 20 columns wide but the text is shorter, so every row
        // ends in spaces that must not reach the clipboard.
        let text = buf.selected_text(ScreenSelection::new(0, 0, 11, 1));
        assert!(
            !text.lines().any(|line| line.ends_with(' ')),
            "copied text kept the buffer padding: {text:?}"
        );
    }

    #[test]
    fn dragging_upward_selects_the_same_text_as_dragging_down() {
        let buf = two_line_buffer();
        let down = buf.selected_text(ScreenSelection::new(6, 0, 6, 1));
        let up = buf.selected_text(ScreenSelection::new(6, 1, 6, 0));
        assert_eq!(down, up);
    }

    #[test]
    fn a_click_that_never_moved_selects_nothing() {
        let buf = two_line_buffer();
        let sel = ScreenSelection::new(4, 0, 4, 0);
        assert!(sel.is_empty());
        assert_eq!(buf.selected_text(sel), "");
    }

    #[test]
    fn selection_within_one_row_is_the_span_between_the_columns() {
        let buf = two_line_buffer();
        assert_eq!(buf.selected_text(ScreenSelection::new(0, 0, 5, 0)), "hello");
    }

    #[test]
    fn the_end_point_is_not_itself_selected() {
        let sel = ScreenSelection::new(2, 0, 5, 0);
        assert!(sel.contains(2, 0));
        assert!(sel.contains(4, 0));
        assert!(!sel.contains(5, 0));
    }

    #[test]
    fn rows_outside_the_selection_are_untouched() {
        let sel = ScreenSelection::new(3, 1, 3, 2);
        assert!(!sel.contains(3, 0));
        assert!(!sel.contains(3, 3));
        assert!(sel.contains(19, 1));
        assert!(sel.contains(0, 2));
    }

    #[test]
    fn styling_paints_the_selected_cells_and_leaves_their_text_alone() -> Result<(), &'static str> {
        let mut buf = two_line_buffer();
        let highlight = Rgba::rgb(0.0, 0.0, 1.0);
        buf.apply_selection_style(
            ScreenSelection::new(6, 0, 11, 0),
            Style::NONE.with_bg(highlight),
        );

        let selected = buf.get(6, 0).ok_or("cell inside the selection")?;
        assert_eq!(selected.bg, highlight, "selected cell was not highlighted");
        assert_eq!(
            selected.content.as_char(),
            Some('w'),
            "highlighting changed the text"
        );

        let outside = buf.get(5, 0).ok_or("cell before the selection")?;
        assert_ne!(outside.bg, highlight, "highlight leaked past the selection");
        Ok(())
    }

    #[test]
    fn styling_an_empty_selection_changes_nothing() -> Result<(), &'static str> {
        let mut buf = two_line_buffer();
        let highlight = Rgba::rgb(1.0, 0.0, 0.0);
        let before = buf
            .get(4, 0)
            .copied()
            .ok_or("cell before empty selection")?;
        buf.apply_selection_style(
            ScreenSelection::new(4, 0, 4, 0),
            Style::NONE.with_bg(highlight),
        );
        let after = buf.get(4, 0).copied().ok_or("cell after empty selection")?;
        assert!(before.bits_eq(&after));
        assert_eq!(after.content.as_char(), Some('o'));
        assert_ne!(after.bg, highlight);

        // Differential control: a non-empty selection over (4, 0) applies the highlight.
        buf.apply_selection_style(
            ScreenSelection::new(4, 0, 5, 0),
            Style::NONE.with_bg(highlight),
        );
        let highlighted = buf
            .get(4, 0)
            .copied()
            .ok_or("cell after non-empty selection")?;
        assert_eq!(highlighted.bg, highlight);
        assert_eq!(highlighted.content.as_char(), Some('o'));
        assert_ne!(after.bg, highlighted.bg);
        Ok(())
    }
}

//! Line color, sign and number accessors of [`LineNumberRenderable`].
//!
//! Port of the public members of upstream `LineNumberRenderable`
//! (survey copy `.scratch/surveys/upstream/LineNumberRenderable.ts`,
//! :601-734). Each setter changes the gutter, marks the node dirty, and
//! places the target again, because signs, the offset and custom numbers
//! change the gutter width.

use std::collections::{BTreeMap, BTreeSet};

use super::LineNumberRenderable;
use crate::color::Rgba;
use crate::retained::base::Renderable;
use crate::retained::line_number::{LineColor, LineSign};
use crate::text::LineInfoProvider;

impl<T: Renderable + LineInfoProvider> LineNumberRenderable<T> {
    /// Mark the node dirty and place the target after a gutter change.
    fn gutter_changed(&mut self) {
        self.mark_dirty();
        self.place_target();
    }

    /// Set the colors of `line` (upstream `setLineColor`).
    pub fn set_line_color(&mut self, line: usize, color: impl Into<LineColor>) {
        self.gutter.set_line_color(line, color.into());
        self.gutter_changed();
    }

    /// Remove the colors of `line` (upstream `clearLineColor`).
    pub fn clear_line_color(&mut self, line: usize) {
        self.gutter.clear_line_color(line);
        self.gutter_changed();
    }

    /// Remove the colors of every line (upstream `clearAllLineColors`).
    pub fn clear_all_line_colors(&mut self) {
        self.gutter.clear_all_line_colors();
        self.gutter_changed();
    }

    /// Replace every line color with `colors` (upstream `setLineColors`).
    pub fn set_line_colors(&mut self, colors: BTreeMap<usize, LineColor>) {
        self.gutter.clear_all_line_colors();
        for (line, color) in colors {
            self.gutter.set_line_color(line, color);
        }
        self.gutter_changed();
    }

    /// The (gutter, content) colors by line (upstream `getLineColors`).
    #[must_use]
    pub fn line_colors(&self) -> (&BTreeMap<usize, Rgba>, &BTreeMap<usize, Rgba>) {
        (
            self.gutter.line_colors_gutter(),
            self.gutter.line_colors_content(),
        )
    }

    /// Color lines `start` to `end`, both included (upstream
    /// `highlightLines`).
    pub fn highlight_lines(&mut self, start: usize, end: usize, color: impl Into<LineColor>) {
        let color = color.into();
        for line in start..=end {
            self.gutter.set_line_color(line, color);
        }
        self.gutter_changed();
    }

    /// Remove the colors of lines `start` to `end`, both included (upstream
    /// `clearHighlightLines`).
    pub fn clear_highlight_lines(&mut self, start: usize, end: usize) {
        for line in start..=end {
            self.gutter.clear_line_color(line);
        }
        self.gutter_changed();
    }

    /// Set the sign of `line` (upstream `setLineSign`).
    pub fn set_line_sign(&mut self, line: usize, sign: LineSign) {
        self.gutter.set_line_sign(line, sign);
        self.gutter_changed();
    }

    /// Remove the sign of `line` (upstream `clearLineSign`).
    pub fn clear_line_sign(&mut self, line: usize) {
        self.gutter.clear_line_sign(line);
        self.gutter_changed();
    }

    /// Remove the sign of every line (upstream `clearAllLineSigns`).
    pub fn clear_all_line_signs(&mut self) {
        self.gutter.clear_all_line_signs();
        self.gutter_changed();
    }

    /// Replace every line sign with `signs` (upstream `setLineSigns`).
    pub fn set_line_signs(&mut self, signs: BTreeMap<usize, LineSign>) {
        self.gutter.clear_all_line_signs();
        for (line, sign) in signs {
            self.gutter.set_line_sign(line, sign);
        }
        self.gutter_changed();
    }

    /// The sign of each line that has one (upstream `getLineSigns`).
    #[must_use]
    pub fn line_signs(&self) -> &BTreeMap<usize, LineSign> {
        self.gutter.line_signs()
    }

    /// The number added to each counted line number (upstream
    /// `lineNumberOffset` getter).
    #[must_use]
    pub fn line_number_offset(&self) -> usize {
        self.gutter.line_number_offset()
    }

    /// Set the number added to each counted line number (upstream
    /// `lineNumberOffset` setter).
    pub fn set_line_number_offset(&mut self, offset: usize) {
        self.gutter.set_line_number_offset(offset);
        self.gutter_changed();
    }

    /// The lines that show no number (upstream `getHideLineNumbers`).
    #[must_use]
    pub fn hide_line_numbers(&self) -> &BTreeSet<usize> {
        self.gutter.hide_line_numbers()
    }

    /// Set the lines that show no number (upstream `setHideLineNumbers`).
    pub fn set_hide_line_numbers(&mut self, lines: BTreeSet<usize>) {
        self.gutter.set_hide_line_numbers(lines);
        self.gutter_changed();
    }

    /// The custom number of each line that has one (upstream
    /// `getLineNumbers`).
    #[must_use]
    pub fn line_numbers(&self) -> &BTreeMap<usize, usize> {
        self.gutter.line_numbers()
    }

    /// Set the custom number of each line (upstream `setLineNumbers`).
    pub fn set_line_numbers(&mut self, numbers: BTreeMap<usize, usize>) {
        self.gutter.set_line_numbers(numbers);
        self.gutter_changed();
    }
}

//! Line numbers, line signs and line colors for a gutter beside a text node.
//!
//! Port of the option types and the gutter state of upstream
//! `src/renderables/LineNumberRenderable.ts` of `anomalyco/opentui`: the
//! `LineSign`, `LineColorConfig` and `LineNumberOptions` types, the line
//! color parse rule (`parseLineColor` and `darkenColor`), the sign widths
//! (`calculateSignWidths`), the displayed number and the gutter width
//! (`calculateWidth`).
//!
//! Written differences from upstream:
//!
//! - A [`LineColorConfig`] with no gutter color and a content color sets
//!   only the content color. Upstream treats an object without a `gutter`
//!   key as a plain color and passes the object itself to `parseColor`.
//! - Colors are [`Rgba`] values; upstream also accepts color strings.
//! - The line number offset is a `usize`, so it cannot be negative.
//! - Line maps and sets are `BTreeMap` and `BTreeSet` in place of `Map` and
//!   `Set`, so they iterate in line order.

use std::collections::{BTreeMap, BTreeSet};

use crate::color::Rgba;
use crate::unicode::display_width;

#[path = "line_number_draw.rs"]
mod draw;

/// Markers drawn before and after the line number of one line (upstream
/// `LineSign`). An empty string counts as no sign.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineSign {
    /// Text drawn before the line number.
    pub before: Option<String>,
    /// Color of the `before` text.
    pub before_color: Option<Rgba>,
    /// Text drawn after the line number.
    pub after: Option<String>,
    /// Color of the `after` text.
    pub after_color: Option<Rgba>,
}

/// Separate gutter and content colors for one line (upstream
/// `LineColorConfig`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineColorConfig {
    /// Background of the line's gutter cells.
    pub gutter: Option<Rgba>,
    /// Background of the line's content cells.
    pub content: Option<Rgba>,
}

/// The color of one line: one plain color, or separate gutter and content
/// colors (upstream `string | RGBA | LineColorConfig`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineColor {
    /// The gutter takes the color and the content a darker copy of it.
    Plain(Rgba),
    /// Each side as given; see [`LineColor::resolve`].
    Config(LineColorConfig),
}

impl From<Rgba> for LineColor {
    fn from(color: Rgba) -> Self {
        Self::Plain(color)
    }
}

impl From<LineColorConfig> for LineColor {
    fn from(config: LineColorConfig) -> Self {
        Self::Config(config)
    }
}

/// The color with r, g and b times 0.8 and alpha kept (upstream
/// `darkenColor`).
fn darken(color: Rgba) -> Rgba {
    Rgba::new(color.r * 0.8, color.g * 0.8, color.b * 0.8, color.a)
}

impl LineColor {
    /// The (gutter, content) colors under the upstream parse rule: a plain
    /// color, or a config with only a gutter color, gives the content a
    /// darker copy of the gutter color; a `None` side is left unset.
    #[must_use]
    pub fn resolve(self) -> (Option<Rgba>, Option<Rgba>) {
        match self {
            Self::Plain(color) => (Some(color), Some(darken(color))),
            Self::Config(config) => {
                let content = config.content.or_else(|| config.gutter.map(darken));
                (config.gutter, content)
            }
        }
    }
}

/// Options of a line number gutter (upstream `LineNumberOptions`).
#[derive(Clone, Debug, PartialEq)]
pub struct LineNumberOptions {
    /// Color of the line numbers.
    pub fg: Rgba,
    /// Background of the gutter.
    pub bg: Rgba,
    /// Smallest gutter width in cells, signs not counted.
    pub min_width: u32,
    /// Blank cells between the line number and the content.
    pub padding_right: u32,
    /// Colors by source line.
    pub line_colors: BTreeMap<usize, LineColor>,
    /// Signs by source line.
    pub line_signs: BTreeMap<usize, LineSign>,
    /// Added to every line number that is not a custom number.
    pub line_number_offset: usize,
    /// Source lines drawn without a number.
    pub hide_line_numbers: BTreeSet<usize>,
    /// Custom numbers by source line, in place of the counted number.
    pub line_numbers: BTreeMap<usize, usize>,
    /// Whether the gutter is shown.
    pub show_line_numbers: bool,
}

impl Default for LineNumberOptions {
    fn default() -> Self {
        Self {
            fg: Rgba::from_rgba_u8(0x88, 0x88, 0x88, 255),
            bg: Rgba::TRANSPARENT,
            min_width: 3,
            padding_right: 1,
            line_colors: BTreeMap::new(),
            line_signs: BTreeMap::new(),
            line_number_offset: 0,
            hide_line_numbers: BTreeSet::new(),
            line_numbers: BTreeMap::new(),
            show_line_numbers: true,
        }
    }
}

/// The state of the gutter column (upstream `GutterRenderable`, which is not
/// exported): colors, numbering, signs and the widths that follow from them.
#[derive(Clone, Debug)]
pub(crate) struct LineNumberGutter {
    fg: Rgba,
    bg: Rgba,
    min_width: u32,
    padding_right: u32,
    line_number_offset: usize,
    hide_line_numbers: BTreeSet<usize>,
    line_numbers: BTreeMap<usize, usize>,
    line_colors_gutter: BTreeMap<usize, Rgba>,
    line_colors_content: BTreeMap<usize, Rgba>,
    line_signs: BTreeMap<usize, LineSign>,
    /// Widest `before` sign in display columns; kept in step by every sign
    /// setter.
    max_before_width: u32,
    /// Widest `after` sign in display columns.
    max_after_width: u32,
}

impl LineNumberGutter {
    /// A gutter with the given options; each line color is parsed with
    /// [`LineColor::resolve`].
    pub(crate) fn new(options: &LineNumberOptions) -> Self {
        let mut gutter = Self {
            fg: options.fg,
            bg: options.bg,
            min_width: options.min_width,
            padding_right: options.padding_right,
            line_number_offset: options.line_number_offset,
            hide_line_numbers: options.hide_line_numbers.clone(),
            line_numbers: options.line_numbers.clone(),
            line_colors_gutter: BTreeMap::new(),
            line_colors_content: BTreeMap::new(),
            line_signs: options.line_signs.clone(),
            max_before_width: 0,
            max_after_width: 0,
        };
        for (&line, &color) in &options.line_colors {
            gutter.set_line_color(line, color);
        }
        gutter.recalculate_sign_widths();
        gutter
    }

    pub(crate) fn fg(&self) -> Rgba {
        self.fg
    }

    pub(crate) fn set_fg(&mut self, fg: Rgba) {
        self.fg = fg;
    }

    pub(crate) fn bg(&self) -> Rgba {
        self.bg
    }

    pub(crate) fn set_bg(&mut self, bg: Rgba) {
        self.bg = bg;
    }

    pub(crate) fn padding_right(&self) -> u32 {
        self.padding_right
    }

    pub(crate) fn line_number_offset(&self) -> usize {
        self.line_number_offset
    }

    pub(crate) fn set_line_number_offset(&mut self, offset: usize) {
        self.line_number_offset = offset;
    }

    pub(crate) fn hide_line_numbers(&self) -> &BTreeSet<usize> {
        &self.hide_line_numbers
    }

    pub(crate) fn set_hide_line_numbers(&mut self, lines: BTreeSet<usize>) {
        self.hide_line_numbers = lines;
    }

    pub(crate) fn line_numbers(&self) -> &BTreeMap<usize, usize> {
        &self.line_numbers
    }

    pub(crate) fn set_line_numbers(&mut self, numbers: BTreeMap<usize, usize>) {
        self.line_numbers = numbers;
    }

    pub(crate) fn line_colors_gutter(&self) -> &BTreeMap<usize, Rgba> {
        &self.line_colors_gutter
    }

    pub(crate) fn line_colors_content(&self) -> &BTreeMap<usize, Rgba> {
        &self.line_colors_content
    }

    /// Set the colors of `line`. A side that [`LineColor::resolve`] leaves
    /// as `None` keeps its earlier color, as upstream sets only the sides it
    /// has.
    pub(crate) fn set_line_color(&mut self, line: usize, color: LineColor) {
        let (gutter, content) = color.resolve();
        if let Some(gutter) = gutter {
            self.line_colors_gutter.insert(line, gutter);
        }
        if let Some(content) = content {
            self.line_colors_content.insert(line, content);
        }
    }

    pub(crate) fn clear_line_color(&mut self, line: usize) {
        self.line_colors_gutter.remove(&line);
        self.line_colors_content.remove(&line);
    }

    pub(crate) fn clear_all_line_colors(&mut self) {
        self.line_colors_gutter.clear();
        self.line_colors_content.clear();
    }

    pub(crate) fn line_signs(&self) -> &BTreeMap<usize, LineSign> {
        &self.line_signs
    }

    pub(crate) fn set_line_sign(&mut self, line: usize, sign: LineSign) {
        self.line_signs.insert(line, sign);
        self.recalculate_sign_widths();
    }

    pub(crate) fn clear_line_sign(&mut self, line: usize) {
        self.line_signs.remove(&line);
        self.recalculate_sign_widths();
    }

    pub(crate) fn clear_all_line_signs(&mut self) {
        self.line_signs.clear();
        self.recalculate_sign_widths();
    }

    /// (widest before sign, widest after sign) in display columns (upstream
    /// `calculateSignWidths`).
    pub(crate) fn sign_widths(&self) -> (u32, u32) {
        (self.max_before_width, self.max_after_width)
    }

    /// Recompute the widest signs from all lines; an empty string counts as
    /// no sign, as upstream tests `if (sign.before)`.
    fn recalculate_sign_widths(&mut self) {
        let widest = |text: Option<&str>| -> u32 {
            text.filter(|text| !text.is_empty()).map_or(0, |text| {
                u32::try_from(display_width(text)).unwrap_or(u32::MAX)
            })
        };
        self.max_before_width = 0;
        self.max_after_width = 0;
        for sign in self.line_signs.values() {
            self.max_before_width = self.max_before_width.max(widest(sign.before.as_deref()));
            self.max_after_width = self.max_after_width.max(widest(sign.after.as_deref()));
        }
    }

    /// `None` when the line is hidden; else its custom number, else
    /// `line + 1 + offset`.
    pub(crate) fn displayed_number(&self, line: usize) -> Option<usize> {
        if self.hide_line_numbers.contains(&line) {
            return None;
        }
        let counted = line
            .saturating_add(1)
            .saturating_add(self.line_number_offset);
        Some(self.line_numbers.get(&line).copied().unwrap_or(counted))
    }

    /// Gutter width in cells for a target with this many visual lines
    /// (upstream `calculateWidth`, which counts visual lines, not source
    /// lines). The largest number is the line count plus the offset, or a
    /// larger custom number; the width is the larger of `min_width` and its
    /// digits plus `padding_right` plus one left cell, plus the widest signs.
    pub(crate) fn width(&self, virtual_line_count: usize) -> u32 {
        let counted = virtual_line_count.saturating_add(self.line_number_offset);
        let max_line = self
            .line_numbers
            .values()
            .copied()
            .fold(counted, usize::max);
        let digits = max_line.checked_ilog10().map_or(1, |log| log + 1);
        let base = self
            .min_width
            .max(digits.saturating_add(self.padding_right).saturating_add(1));
        base.saturating_add(self.max_before_width)
            .saturating_add(self.max_after_width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const EPSILON: f32 = 1e-6;

    fn close(a: Rgba, b: Rgba) -> bool {
        (a.r - b.r).abs() < EPSILON
            && (a.g - b.g).abs() < EPSILON
            && (a.b - b.b).abs() < EPSILON
            && (a.a - b.a).abs() < EPSILON
    }

    fn sign(before: &str, after: &str) -> LineSign {
        LineSign {
            before: Some(before.to_owned()),
            after: Some(after.to_owned()),
            ..LineSign::default()
        }
    }

    const RED: Rgba = Rgba::new(1.0, 0.5, 0.25, 0.6);
    const BLUE: Rgba = Rgba::new(0.0, 0.0, 1.0, 1.0);
    const GREEN: Rgba = Rgba::new(0.0, 0.5, 0.0, 0.3);

    #[test]
    fn a_plain_color_darkens_the_content_side() -> TestResult {
        let (gutter, content) = LineColor::Plain(RED).resolve();
        let content = content.ok_or("a plain color sets the content side")?;
        assert_eq!(gutter, Some(RED));
        assert!(close(content, Rgba::new(0.8, 0.4, 0.2, 0.6)));
        assert!((content.a - RED.a).abs() < EPSILON, "alpha is kept");
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_color(4, RED.into());
        let stored = state.line_colors_content().get(&4).ok_or("content color")?;
        assert!(close(*stored, content));
        Ok(())
    }

    #[test]
    fn a_config_with_both_sides_keeps_each_side() -> TestResult {
        let config = LineColorConfig {
            gutter: Some(RED),
            content: Some(BLUE),
        };
        let (gutter, content) = LineColor::from(config).resolve();
        let gutter = gutter.ok_or("the gutter side is set")?;
        assert!(close(gutter, RED));
        assert_eq!(content, Some(BLUE));
        assert_ne!(content, Some(Rgba::new(0.8, 0.4, 0.2, 0.6)));
        Ok(())
    }

    #[test]
    fn a_config_with_only_a_gutter_darkens_it_for_the_content() -> TestResult {
        let config = LineColorConfig {
            gutter: Some(GREEN),
            content: None,
        };
        let (gutter, content) = LineColor::Config(config).resolve();
        let content = content.ok_or("the content side is filled from the gutter")?;
        assert_eq!(gutter, Some(GREEN));
        assert!(close(content, Rgba::new(0.0, 0.4, 0.0, 0.3)));
        assert!((content.a - 0.3).abs() < EPSILON, "alpha is kept");
        Ok(())
    }

    #[test]
    fn a_config_with_only_content_sets_no_gutter_color() -> TestResult {
        let config = LineColorConfig {
            gutter: None,
            content: Some(BLUE),
        };
        let (gutter, content) = LineColor::Config(config).resolve();
        assert_eq!(gutter, None);
        assert_eq!(content, Some(BLUE));
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_color(2, config.into());
        let stored = state.line_colors_content().get(&2).ok_or("content color")?;
        assert_eq!(*stored, BLUE);
        assert!(state.line_colors_gutter().is_empty());
        Ok(())
    }

    #[test]
    fn an_empty_config_sets_neither_side_and_keeps_earlier_colors() -> TestResult {
        let (gutter, content) = LineColor::Config(LineColorConfig::default()).resolve();
        assert_eq!(gutter, None);
        assert_eq!(content, None);
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_color(1, LineColor::Plain(RED));
        state.set_line_color(1, LineColor::Config(LineColorConfig::default()));
        let kept = state
            .line_colors_gutter()
            .get(&1)
            .ok_or("gutter color kept")?;
        assert_eq!(*kept, RED);
        assert_eq!(state.line_colors_content().len(), 1);
        Ok(())
    }

    #[test]
    fn new_parses_the_line_colors_of_the_options() -> TestResult {
        let mut options = LineNumberOptions::default();
        options.line_colors.insert(0, LineColor::Plain(RED));
        options.line_colors.insert(
            3,
            LineColor::Config(LineColorConfig {
                gutter: None,
                content: Some(BLUE),
            }),
        );
        let mut state = LineNumberGutter::new(&options);
        let gutter = state.line_colors_gutter().get(&0).ok_or("line 0 gutter")?;
        assert_eq!(*gutter, RED);
        let content = state
            .line_colors_content()
            .get(&3)
            .ok_or("line 3 content")?;
        assert_eq!(*content, BLUE);
        assert!(!state.line_colors_gutter().contains_key(&3));
        state.clear_line_color(0);
        assert!(!state.line_colors_content().contains_key(&0));
        state.clear_all_line_colors();
        assert!(state.line_colors_content().is_empty());
        Ok(())
    }

    #[test]
    fn the_default_width_follows_the_digit_count() -> TestResult {
        let options = LineNumberOptions::default();
        assert_eq!(options.fg, Rgba::from_rgba_u8(0x88, 0x88, 0x88, 255));
        assert_eq!(options.bg, Rgba::TRANSPARENT);
        assert!(options.show_line_numbers);
        let state = LineNumberGutter::new(&options);
        let first = state.displayed_number(0).ok_or("line 0 is shown")?;
        assert_eq!(first, 1);
        assert_eq!(state.width(0), 3);
        assert_eq!(state.width(9), 3);
        assert_eq!(state.width(10), 4);
        assert_eq!(state.width(99), 4);
        assert_eq!(state.width(100), 5);
        Ok(())
    }

    #[test]
    fn min_width_sets_the_smallest_gutter() -> TestResult {
        let options = LineNumberOptions {
            min_width: 6,
            padding_right: 2,
            ..LineNumberOptions::default()
        };
        let state = LineNumberGutter::new(&options);
        let last = state.displayed_number(9).ok_or("line 9 is shown")?;
        assert_eq!(last, 10);
        assert_eq!(state.padding_right(), 2);
        assert_eq!(state.width(10), 6);
        assert_eq!(state.width(999), 6);
        // Four digits plus two padding plus one left cell exceed the minimum.
        assert_eq!(state.width(1000), 7);
        Ok(())
    }

    #[test]
    fn the_offset_adds_to_the_numbers_and_the_width() -> TestResult {
        let options = LineNumberOptions {
            line_number_offset: 5,
            ..LineNumberOptions::default()
        };
        let mut state = LineNumberGutter::new(&options);
        let first = state.displayed_number(0).ok_or("line 0 is shown")?;
        assert_eq!(first, 6);
        assert_eq!(state.width(4), 3);
        assert_eq!(state.width(5), 4);
        state.set_line_number_offset(95);
        assert_eq!(state.line_number_offset(), 95);
        assert_eq!(state.width(5), 5);
        Ok(())
    }

    #[test]
    fn a_custom_number_larger_than_the_count_widens_the_gutter() -> TestResult {
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_numbers(BTreeMap::from([(0, 1000)]));
        let custom = state.displayed_number(0).ok_or("line 0 is shown")?;
        assert_eq!(custom, 1000);
        assert_eq!(state.width(3), 6);
        state.set_line_numbers(BTreeMap::from([(0, 1)]));
        assert_eq!(state.line_numbers().len(), 1);
        // A custom number smaller than the count does not shrink the gutter.
        assert_eq!(state.width(100), 5);
        Ok(())
    }

    #[test]
    fn sign_widths_use_the_widest_sign_by_display_width() -> TestResult {
        let mut options = LineNumberOptions::default();
        options.line_signs.insert(0, sign("界", ""));
        options.line_signs.insert(1, sign("+", "ab"));
        options.line_signs.insert(2, sign("", "x"));
        let state = LineNumberGutter::new(&options);
        let wide = state.line_signs().get(&0).ok_or("line 0 sign")?;
        assert_eq!(wide.before.as_deref(), Some("界"));
        assert_eq!(state.sign_widths(), (2, 2));
        assert_eq!(state.width(9), 3 + 2 + 2);
        Ok(())
    }

    #[test]
    fn an_empty_sign_string_counts_as_no_sign() -> TestResult {
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_sign(0, sign("", ""));
        let empty = state.line_signs().get(&0).ok_or("line 0 sign")?;
        assert_eq!(empty.after.as_deref(), Some(""));
        assert_eq!(state.sign_widths(), (0, 0));
        state.set_line_sign(1, sign("", "~"));
        assert_eq!(state.sign_widths(), (0, 1));
        assert_eq!(state.width(9), 4);
        Ok(())
    }

    #[test]
    fn sign_widths_shrink_after_clear_line_sign() -> TestResult {
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_sign(0, sign("界界", "!"));
        state.set_line_sign(1, sign("-", ""));
        let kept = state.line_signs().get(&1).ok_or("line 1 sign")?;
        assert_eq!(kept.before.as_deref(), Some("-"));
        assert_eq!(state.sign_widths(), (4, 1));
        state.clear_line_sign(0);
        assert_eq!(state.sign_widths(), (1, 0));
        assert_eq!(state.width(9), 4);
        state.clear_all_line_signs();
        assert_eq!(state.sign_widths(), (0, 0));
        Ok(())
    }

    #[test]
    fn displayed_number_covers_hidden_custom_and_default_lines() -> TestResult {
        let options = LineNumberOptions {
            line_number_offset: 10,
            hide_line_numbers: BTreeSet::from([1, 3]),
            line_numbers: BTreeMap::from([(2, 42), (3, 7)]),
            ..LineNumberOptions::default()
        };
        let state = LineNumberGutter::new(&options);
        let default = state.displayed_number(0).ok_or("line 0 is shown")?;
        assert_eq!(default, 11);
        assert_eq!(state.displayed_number(1), None);
        assert_eq!(state.displayed_number(2), Some(42));
        // A hidden line with a custom number stays hidden.
        assert_eq!(state.displayed_number(3), None);
        assert!(state.hide_line_numbers().contains(&3));
        Ok(())
    }

    #[test]
    fn set_line_color_with_a_none_side_leaves_the_other_map_unchanged() -> TestResult {
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_line_color(3, LineColor::Plain(RED));
        let only_content = LineColorConfig {
            gutter: None,
            content: Some(BLUE),
        };
        state.set_line_color(3, only_content.into());
        let gutter = state.line_colors_gutter().get(&3).ok_or("gutter color")?;
        assert_eq!(*gutter, RED);
        let content = state.line_colors_content().get(&3).ok_or("content color")?;
        assert_eq!(*content, BLUE);
        let only_gutter = LineColorConfig {
            gutter: Some(GREEN),
            content: None,
        };
        state.set_line_color(3, only_gutter.into());
        let content = state.line_colors_content().get(&3).ok_or("content color")?;
        assert!(close(*content, Rgba::new(0.0, 0.4, 0.0, 0.3)));
        assert_eq!(state.line_colors_gutter().get(&3), Some(&GREEN));
        Ok(())
    }

    #[test]
    fn the_color_setters_store_what_they_are_given() -> TestResult {
        let mut state = LineNumberGutter::new(&LineNumberOptions::default());
        state.set_fg(BLUE);
        state.set_bg(GREEN);
        state.set_hide_line_numbers(BTreeSet::from([0]));
        assert_eq!(state.fg(), BLUE);
        assert_eq!(state.bg(), GREEN);
        assert_eq!(state.displayed_number(0), None);
        let second = state.displayed_number(1).ok_or("line 1 is shown")?;
        assert_eq!(second, 2);
        Ok(())
    }
}

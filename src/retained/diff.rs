//! `DiffRenderable` — a unified patch as a node in the retained tree.
//!
//! Takes the text of a unified diff and draws it either as one interleaved
//! column or as two side-by-side files. Both layouts are built on
//! [`CodeRenderable`], so the diff gets the same syntax highlighting, gutter,
//! and scrolling as any other code in the tree; the diff-specific part is
//! deciding which rows exist, what each row's number is, and which rows carry
//! an added or removed mark.
//!
//! # Parsing
//!
//! [`parse_patch`] reads the unified format directly rather than through a
//! general patch library: the renderable needs hunk headers and the per-line
//! markers, and nothing else. A multi-file patch keeps only its first file,
//! matching upstream.
//!
//! # Wrapping and row alignment
//!
//! With the default [`WrapMode::None`] the code
//! views truncate long lines, so one logical line is one row and the two
//! sides of a split view stay level by themselves.
//!
//! [`set_wrap_mode`](DiffRenderable::set_wrap_mode) makes both sides wrap. In
//! split view a line that wraps to three rows on one side then needs two
//! padding rows on the other, or the files drift apart. The split view counts
//! each line's rows from the code view's wrap layout and pads the shorter
//! side, as `src/renderables/Diff.ts` of `anomalyco/opentui` does.
//!
//! Wrapped rows are counted at `state.width`, or else at the width of the
//! last draw; the split padding and the hunk offsets come from that count.
//! When that width changes, the next lifecycle pass lays the diff out again
//! before the frame draws. Until the first draw with no `state.width`, the
//! sides are not aligned and the hunk offsets are logical indexes.

use std::cell::Cell;

use crate::highlight::Theme;
use crate::retained::base::{Renderable, RenderableOptions, RenderableState, options_to_state};
use crate::retained::code::{CodeOptions, CodeRenderable};
use crate::retained::diff_wrap;
use crate::text::{DiffMark, WrapMode};

/// Which layout a [`DiffRenderable`] draws.
mod parser;
pub use parser::{
    DiffParseError, DiffRow, DiffView, Hunk, Patch, parse_patch, split_rows, unified_rows,
};

/// Gutter layout for a [`DiffRenderable`].
///
/// Mirrors upstream `DiffGutterOptions`. Set it with
/// [`DiffRenderable::set_gutter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiffGutterOptions {
    /// Columns before the line numbers, painted in each row's gutter color.
    /// Upstream default: 1.
    pub padding_left: u32,
    /// Columns between the line numbers and the diff-mark column. Upstream
    /// default: 1.
    pub padding_right: u32,
    /// Reserve room for at least this many line-number digits, and always
    /// keep the diff-mark column. Give several diffs the same value to line
    /// up their code columns. Upstream default: unset.
    pub min_digits: Option<u32>,
}

impl Default for DiffGutterOptions {
    fn default() -> Self {
        Self {
            padding_left: 1,
            padding_right: 1,
            min_digits: None,
        }
    }
}

/// How a [`DiffRenderable`] is built.
///
/// Mirrors upstream `DiffRenderableOptions`. Upstream's twelve color options
/// are one [`Theme`] plus [`DiffMark`]'s own colors here, which already carry
/// upstream's values: added `#1a4d1a` on `#22c55e`, removed `#4d1a1a` on
/// `#ef4444`.
#[derive(Clone, Debug)]
pub struct DiffOptions {
    /// The unified diff text.
    pub diff: String,
    /// Which layout to draw. Upstream default: unified.
    pub view: DiffView,
    /// The language to highlight both sides as.
    pub filetype: Option<String>,
    /// Token, gutter, and background colors.
    pub theme: Theme,
    /// Whether the gutters show line numbers. Upstream default: true.
    pub show_line_numbers: bool,
    /// Whether scrolling one side of a split view scrolls the other.
    /// Upstream default: false.
    pub sync_scroll: bool,
    /// How both sides wrap long lines. `None` keeps [`WrapMode::None`];
    /// upstream defaults to word wrapping.
    pub wrap_mode: Option<WrapMode>,
    /// Position, size, and visibility in the tree.
    pub renderable: RenderableOptions,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            diff: String::new(),
            view: DiffView::Unified,
            filetype: None,
            theme: Theme::default(),
            show_line_numbers: true,
            sync_scroll: false,
            wrap_mode: None,
            renderable: RenderableOptions::default(),
        }
    }
}

/// A unified patch drawn in the retained tree.
#[derive(Debug)]
pub struct DiffRenderable {
    /// Tree state: position, size, visibility, children, dirty flag.
    pub state: RenderableState,
    diff: String,
    view: DiffView,
    filetype: Option<String>,
    theme: Theme,
    shared_theme: Option<std::sync::Arc<Theme>>,
    show_line_numbers: bool,
    sync_scroll: bool,
    gutter: DiffGutterOptions,
    patch: Option<Patch>,
    parse_error: Option<DiffParseError>,
    left: CodeRenderable,
    right: Option<CodeRenderable>,
    hunk_rows: Vec<u32>,
    wrap_mode: WrapMode,
    /// The box width the last layout counted wrapped rows at (split padding
    /// and hunk offsets), or `None` when the last layout counted none.
    aligned_width: Option<u32>,
    /// The box width of the last draw. A `Cell` because drawing takes `&self`.
    drawn_width: Cell<Option<u32>>,
}

impl DiffRenderable {
    /// Build a diff renderable and lay the patch out.
    #[must_use]
    pub fn new(id: impl Into<String>, options: DiffOptions) -> Self {
        let DiffOptions {
            diff,
            view,
            filetype,
            theme,
            show_line_numbers,
            sync_scroll,
            wrap_mode,
            renderable,
        } = options;

        let wrap_mode = wrap_mode.unwrap_or(WrapMode::None);
        let mut state = options_to_state(renderable);
        state.id = id.into();

        let mut left = CodeRenderable::new(
            "diff-left",
            CodeOptions {
                filetype: filetype.clone(),
                theme: theme.clone(),
                show_line_numbers,
                ..CodeOptions::default()
            },
        );
        left.set_wrap_mode(wrap_mode);

        let mut diff_renderable = Self {
            state,
            diff,
            view,
            filetype,
            theme,
            shared_theme: None,
            show_line_numbers,
            sync_scroll,
            gutter: DiffGutterOptions::default(),
            patch: None,
            parse_error: None,
            left,
            right: None,
            hunk_rows: Vec::new(),
            wrap_mode,
            aligned_width: None,
            drawn_width: Cell::new(None),
        };
        diff_renderable.rebuild();
        diff_renderable
    }

    /// Build a diff renderable from patch text.
    #[must_use]
    pub fn from_diff(
        id: impl Into<String>,
        diff: impl Into<String>,
        renderable: RenderableOptions,
    ) -> Self {
        Self::new(
            id,
            DiffOptions {
                diff: diff.into(),
                renderable,
                ..DiffOptions::default()
            },
        )
    }

    /// The patch text.
    #[must_use]
    pub fn diff(&self) -> &str {
        &self.diff
    }

    /// Replace the patch text and lay it out again.
    pub fn set_diff(&mut self, diff: impl Into<String>) {
        let diff = diff.into();
        if self.diff == diff {
            return;
        }
        self.diff = diff;
        self.rebuild();
        self.mark_dirty();
    }

    /// Which layout is drawn.
    #[must_use]
    pub const fn view(&self) -> DiffView {
        self.view
    }

    /// How both sides wrap long lines. The default is [`WrapMode::None`];
    /// upstream defaults to word wrapping.
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }

    /// Set how both sides wrap long lines and lay the patch out again.
    ///
    /// In split view with a wrap mode set, the sides are padded so each pair
    /// of rows starts level. The padding uses `state.width`, or else the
    /// width of the last draw; a lifecycle pass aligns again when that width
    /// changes.
    pub fn set_wrap_mode(&mut self, mode: WrapMode) {
        if self.wrap_mode == mode {
            return;
        }
        self.wrap_mode = mode;
        self.left.set_wrap_mode(mode);
        if let Some(right) = self.right.as_mut() {
            right.set_wrap_mode(mode);
        }
        self.rebuild();
        self.mark_dirty();
    }

    /// Switch layout and lay the patch out again.
    pub fn set_view(&mut self, view: DiffView) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.rebuild();
        self.mark_dirty();
    }

    /// The language both sides are highlighted as.
    #[must_use]
    pub fn filetype(&self) -> Option<&str> {
        self.filetype.as_deref()
    }

    /// Set the language for both sides.
    pub fn set_filetype(&mut self, filetype: Option<&str>) {
        if self.filetype.as_deref() == filetype {
            return;
        }
        self.filetype = filetype.map(str::to_owned);
        self.left.set_filetype(filetype);
        if let Some(right) = self.right.as_mut() {
            right.set_filetype(filetype);
        }
        // Re-tokenizing cleared and reset the content, and with it the numbers
        // and marks the layout had attached.
        self.rebuild();
        self.mark_dirty();
    }

    /// Replace the color theme on both sides.
    pub fn set_theme(&mut self, theme: Theme) {
        self.shared_theme = None;
        self.theme = theme;
        self.left.set_theme(self.theme.clone());
        if let Some(right) = self.right.as_mut() {
            right.set_theme(self.theme.clone());
        }
        self.mark_dirty();
    }

    /// Share a syntax highlighting [`Theme`] across both diff panes without
    /// duplicating its palette storage (upstream PR #2190).
    pub fn set_shared_theme(&mut self, theme: impl Into<std::sync::Arc<Theme>>) {
        let arc = theme.into();
        self.theme = (*arc).clone();
        self.left.set_shared_theme(std::sync::Arc::clone(&arc));
        if let Some(right) = self.right.as_mut() {
            right.set_shared_theme(std::sync::Arc::clone(&arc));
        }
        self.shared_theme = Some(arc);
        self.mark_dirty();
    }

    /// Return a shared handle to this diff widget's active [`Theme`].
    #[must_use]
    pub fn shared_theme(&self) -> std::sync::Arc<Theme> {
        self.shared_theme.as_ref().map_or_else(
            || std::sync::Arc::new(self.theme.clone()),
            std::sync::Arc::clone,
        )
    }

    /// Whether the gutters show line numbers.
    #[must_use]
    pub const fn show_line_numbers(&self) -> bool {
        self.show_line_numbers
    }

    /// Set whether the gutters show line numbers.
    pub fn set_show_line_numbers(&mut self, show: bool) {
        self.show_line_numbers = show;
        self.left.set_show_line_numbers(show);
        if let Some(right) = self.right.as_mut() {
            right.set_show_line_numbers(show);
        }
        self.mark_dirty();
    }

    /// Whether scrolling one side of a split view scrolls the other.
    #[must_use]
    pub const fn sync_scroll(&self) -> bool {
        self.sync_scroll
    }

    /// Set whether the two sides scroll together. Turning it on brings the
    /// right side to the left side's offset immediately, so the two are level
    /// before the next scroll rather than after it.
    pub fn set_sync_scroll(&mut self, sync_scroll: bool) {
        self.sync_scroll = sync_scroll;
        if sync_scroll {
            let offset = self.left.scroll_offset();
            if let Some(right) = self.right.as_mut() {
                right.set_scroll_offset(offset);
            }
        }
        self.mark_dirty();
    }

    /// The gutter layout of both sides.
    #[must_use]
    pub const fn gutter(&self) -> DiffGutterOptions {
        self.gutter
    }

    /// Set the gutter layout of both sides and lay the patch out again.
    ///
    /// Mirrors upstream's `gutter` setter: nothing changes when the value is
    /// the same.
    pub fn set_gutter(&mut self, gutter: DiffGutterOptions) {
        if self.gutter == gutter {
            return;
        }
        self.gutter = gutter;
        self.rebuild();
        self.mark_dirty();
    }

    /// Why the patch could not be parsed, if it could not.
    ///
    /// The renderable still draws in that case: the raw text is shown as plain
    /// content, which is more useful than an empty box when a patch arrives
    /// truncated.
    #[must_use]
    pub const fn parse_error(&self) -> Option<&DiffParseError> {
        self.parse_error.as_ref()
    }

    /// The parsed patch, if the text parsed.
    #[must_use]
    pub const fn patch(&self) -> Option<&Patch> {
        self.patch.as_ref()
    }

    /// The visual row each hunk starts at.
    ///
    /// With no wrapping, one logical line is one visual row, so these are the
    /// logical indexes. With a wrap mode set and a known width when the patch
    /// was laid out (`state.width`, or else the width of the last draw), they
    /// count the wrapped rows of the left column
    /// above each hunk. In split view the offsets index the left column,
    /// which is also the right column's index because the two are padded
    /// level.
    #[must_use]
    pub fn hunk_row_offsets(&self) -> &[u32] {
        &self.hunk_rows
    }

    /// How many rows the diff has.
    ///
    /// With no wrapping, or while no width is known (no `state.width` and
    /// no draw yet), this is the logical row count. With a wrap mode set and
    /// a known width it is the visual rows of the left column at the width
    /// of the last layout; the aligned split sides have equal heights.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.left_rows_at(self.aligned_width.or_else(|| self.alignment_width()))
    }

    /// How many rows the diff needs in a box `width` cells wide.
    ///
    /// With no wrapping this is the logical row count, whatever the width.
    /// With a wrap mode set it is the visual rows at `width`. In split view
    /// the two sides are counted at their pane widths and leveled the way
    /// the alignment pass pads them, from the parsed patch rather than the
    /// stored sides, whose padding was built for the width they were laid
    /// out at.
    #[must_use]
    pub fn measure(&self, width: u32) -> u32 {
        let rows = match (self.view, self.patch.as_ref()) {
            (DiffView::Split, Some(patch)) => diff_wrap::pane_widths(self.wrap_mode, Some(width))
                .map_or_else(
                    || self.left.line_count(),
                    |widths| self.split_rows_at(patch, widths),
                ),
            _ => self.left_rows_at(Some(width)),
        };
        u32::try_from(rows).unwrap_or(u32::MAX)
    }

    /// The rows of the stored left column in a box `box_width` cells wide:
    /// visual rows when a wrap applies, else the logical row count.
    fn left_rows_at(&self, box_width: Option<u32>) -> usize {
        self.left_width(box_width).map_or_else(
            || self.left.line_count(),
            |width| self.left.view().visual_row_count_at(width),
        )
    }

    /// The width the left column wraps at in a box `box_width` cells wide, or
    /// `None` when no wrap applies: the mode is [`WrapMode::None`], or the
    /// width is unknown or zero.
    fn left_width(&self, box_width: Option<u32>) -> Option<u32> {
        let (left, _) = diff_wrap::pane_widths(self.wrap_mode, box_width)?;
        if self.right.is_some() {
            Some(left)
        } else {
            box_width
        }
    }

    /// The leveled visual rows of the split layout of `patch` at the pane
    /// widths `(left, right)`, counted on unhighlighted measurement sides so
    /// measuring skips syntax tokenization.
    fn split_rows_at(&self, patch: &Patch, (left_width, right_width): (u32, u32)) -> usize {
        let (left_rows, right_rows) = split_rows(patch);
        let mut left = self.new_measure_side("diff-measure-left");
        let mut right = self.new_measure_side("diff-measure-right");
        Self::fill_side(&mut left, &left_rows, self.gutter);
        Self::fill_side(&mut right, &right_rows, self.gutter);
        let left_counts = diff_wrap::visual_row_counts(&left, left_width, left_rows.len());
        let right_counts = diff_wrap::visual_row_counts(&right, right_width, right_rows.len());
        let rows = left_rows.len().max(right_rows.len());
        diff_wrap::leveled_row_count(&left_counts, &right_counts, rows)
    }

    /// A lightweight code renderable without syntax highlighting for wrap-row
    /// measurement and split alignment passes.
    fn new_measure_side(&self, id: &str) -> CodeRenderable {
        let mut side = CodeRenderable::new(
            id,
            CodeOptions {
                filetype: None,
                theme: self.theme.clone(),
                show_line_numbers: self.show_line_numbers,
                ..CodeOptions::default()
            },
        );
        side.set_wrap_mode(self.wrap_mode);
        side
    }

    /// Move the logical hunk offsets to the visual rows of the left column
    /// when it wraps at `left_width`. Does nothing when no wrap applies.
    fn wrap_hunk_offsets(&mut self, left_width: Option<u32>) {
        if self.wrap_mode == WrapMode::None {
            return;
        }
        let Some(width) = left_width.filter(|width| *width > 0) else {
            return;
        };
        let sources = self.left.view().line_column_info_at(width).line_sources;
        self.hunk_rows = diff_wrap::hunk_visual_offsets(&self.hunk_rows, &sources);
    }

    /// The left column — the whole diff in unified view, the old file in
    /// split view.
    #[must_use]
    pub const fn left(&self) -> &CodeRenderable {
        &self.left
    }

    /// The right column: the new file in split view, absent in unified view.
    #[must_use]
    pub const fn right(&self) -> Option<&CodeRenderable> {
        self.right.as_ref()
    }

    /// The index of the first visible row.
    #[must_use]
    pub fn scroll_offset(&self) -> u32 {
        self.left.scroll_offset()
    }

    /// Set the index of the first visible row, moving both sides when
    /// [`sync_scroll`](Self::sync_scroll) is on.
    pub fn set_scroll_offset(&mut self, offset: u32) {
        self.left.set_scroll_offset(offset);
        if self.sync_scroll
            && let Some(right) = self.right.as_mut()
        {
            right.set_scroll_offset(offset);
        }
        self.mark_dirty();
    }

    /// Scroll by a signed row delta, moving both sides when
    /// [`sync_scroll`](Self::sync_scroll) is on.
    pub fn scroll_by(&mut self, delta: i64) {
        self.left.scroll_by(delta);
        if self.sync_scroll {
            let offset = self.left.scroll_offset();
            if let Some(right) = self.right.as_mut() {
                right.set_scroll_offset(offset);
            }
        }
        self.mark_dirty();
    }

    /// Jump so that hunk `index` is the first visible row.
    ///
    /// Returns whether there was such a hunk.
    pub fn scroll_to_hunk(&mut self, index: usize) -> bool {
        let Some(offset) = self.hunk_rows.get(index).copied() else {
            return false;
        };
        self.set_scroll_offset(offset);
        true
    }

    /// Parse the patch and rebuild both columns from it.
    fn rebuild(&mut self) {
        self.hunk_rows.clear();
        self.aligned_width = None;

        match parse_patch(&self.diff) {
            Ok(patch) => {
                self.parse_error = None;
                match self.view {
                    DiffView::Unified => {
                        let rows = unified_rows(&patch);
                        Self::fill_side(&mut self.left, &rows, self.gutter);
                        self.hunk_rows = hunk_row_offsets(&rows);
                        let width = self.alignment_width().filter(|width| *width > 0);
                        self.wrap_hunk_offsets(width);
                        if self.wrap_mode != WrapMode::None {
                            self.aligned_width = width;
                        }
                        self.right = None;
                    }
                    DiffView::Split => {
                        let (mut left_rows, mut right_rows) = split_rows(&patch);
                        if let Some((left_width, right_width)) =
                            diff_wrap::pane_widths(self.wrap_mode, self.alignment_width())
                        {
                            self.aligned_width = Some(left_width + right_width);
                            let mut left_measure = self.new_measure_side("diff-align-left");
                            let mut right_measure = self.new_measure_side("diff-align-right");
                            Self::fill_side(&mut left_measure, &left_rows, self.gutter);
                            Self::fill_side(&mut right_measure, &right_rows, self.gutter);
                            let left_counts = diff_wrap::visual_row_counts(
                                &left_measure,
                                left_width,
                                left_rows.len(),
                            );
                            let right_counts = diff_wrap::visual_row_counts(
                                &right_measure,
                                right_width,
                                right_rows.len(),
                            );
                            (left_rows, right_rows) = diff_wrap::align_wrapped_rows(
                                &left_rows,
                                &right_rows,
                                &left_counts,
                                &right_counts,
                            );
                        }

                        Self::fill_side(&mut self.left, &left_rows, self.gutter);

                        let mut right = self.right.take().unwrap_or_else(|| {
                            CodeRenderable::new(
                                "diff-right",
                                CodeOptions {
                                    filetype: self.filetype.clone(),
                                    theme: self.theme.clone(),
                                    show_line_numbers: self.show_line_numbers,
                                    ..CodeOptions::default()
                                },
                            )
                        });
                        right.set_wrap_mode(self.wrap_mode);
                        Self::fill_side(&mut right, &right_rows, self.gutter);
                        self.hunk_rows = hunk_row_offsets(&left_rows);
                        let left_width =
                            diff_wrap::pane_widths(self.wrap_mode, self.alignment_width())
                                .map(|(left, _)| left);
                        self.wrap_hunk_offsets(left_width);
                        self.right = Some(right);
                    }
                }
                self.patch = Some(patch);
            }
            Err(error) => {
                // Showing the raw text beats showing nothing: a patch usually
                // fails to parse because it arrived truncated, and the part
                // that did arrive is still worth reading.
                self.parse_error = Some(error);
                self.patch = None;
                self.left.set_content(self.diff.clone());
                let mut view = self.left.view_mut();
                view.clear_marks();
                apply_gutter(&mut view, self.gutter);
                drop(view);
                self.right = None;
            }
        }
    }

    /// The box width wrapped rows are counted at: `state.width` when set,
    /// else the width of the last draw.
    fn alignment_width(&self) -> Option<u32> {
        self.state.width.or_else(|| self.drawn_width.get())
    }

    /// Whether the last layout counted wrapped rows at a width other than
    /// the one it would count at now. A patch that failed to parse has no
    /// hunks or sides to lay out, so it never needs it.
    fn needs_realign(&self) -> bool {
        self.patch.is_some()
            && matches!(self.wrap_mode, WrapMode::Word | WrapMode::Char)
            && self
                .alignment_width()
                .is_some_and(|width| width > 0 && Some(width) != self.aligned_width)
    }

    /// Put one column's rows into a code renderable: the text, then the
    /// per-row numbers and marks the layout decided.
    fn fill_side(side: &mut CodeRenderable, rows: &[DiffRow], gutter: DiffGutterOptions) {
        let mut content = rows
            .iter()
            .map(|row| row.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        // `str::lines()` drops a single trailing empty line after a final `\n`;
        // preserve trailing empty padding rows inserted by split alignment.
        if rows.last().is_some_and(|row| row.content.is_empty()) {
            content.push('\n');
        }
        // Force the content through even when the text is unchanged: the
        // numbers and marks below are cleared by set_content, and a layout
        // switch can produce identical text with different numbering.
        side.clear_content();
        side.set_content(content);

        let mut view = side.view_mut();
        view.apply_gutter_and_annotations(
            0,
            gutter.padding_left,
            gutter.padding_right,
            gutter.min_digits.unwrap_or(0),
            gutter.min_digits.is_some(),
            rows.iter()
                .enumerate()
                .map(|(index, row)| (index, row.line_number)),
            rows.iter()
                .enumerate()
                .filter_map(|(index, row)| row.mark.map(|mark| (index, mark))),
        );
    }
}

/// Give one column the diff's gutter layout.
///
mod render;
use render::{apply_gutter, hunk_row_offsets};

#[cfg(test)]
mod tests;

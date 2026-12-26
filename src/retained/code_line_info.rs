//! The line info of [`CodeRenderable`].
//!
//! Port of upstream `lineInfo` and `getLineSources` on `CodeRenderable`
//! (`src/renderables/Code.ts` of `anomalyco/opentui`), whose record shape is
//! `LineInfo` in `src/types.ts`. Upstream reads its text view's line info and
//! remaps the row sources when conceal dropped lines.
//!
//! Written differences from upstream:
//!
//! - With a conceal map (see `code_conceal_lines.rs`), the rows are laid
//!   out from the drawn lines, wrapped when a wrap mode is set, and
//!   `line_sources` is remapped through the map, as upstream does;
//!   `line_count` counts the rendered lines and `virtual_line_count` the
//!   drawn rows, as upstream counts its rendered text. Without a map, the rows
//!   are laid out from the source lines, also where a chunk callback or a
//!   non-empty conceal text changed the drawn lines; upstream lays out the
//!   drawn text there.
//! - Upstream keeps the mapped info and clears it when the wrap mode, the
//!   size or the text changes. Here the info is laid out on each call from
//!   the current content, mode and width, so it cannot go stale.

use super::CodeRenderable;
use crate::text::{LineColumnInfo, LineInfoProvider};

impl CodeRenderable {
    /// The layout of every rendered row in display columns (upstream
    /// `lineInfo`): start column, width, source line and wrap index of each
    /// row, and the width of the widest source line.
    ///
    /// The lines wrap at the renderable's current viewport width less the
    /// gutter: the viewport set with
    /// [`set_viewport`](CodeRenderable::set_viewport) when there is one,
    /// otherwise the width the renderable was last drawn at. Before the first
    /// draw, with no viewport set, the width is zero and the lines do not
    /// wrap. With [`WrapMode::None`](crate::text::WrapMode::None) each source
    /// line is one row.
    ///
    /// When conceal dropped lines, the rows are laid out from the drawn
    /// lines and `line_sources` gives the source line of each row, as
    /// upstream remaps them. Otherwise each rendered line is a source line.
    #[must_use]
    pub fn line_info(&self) -> LineColumnInfo {
        self.view.borrow().line_column_info_at(self.layout_width())
    }

    /// Source lines of the rendered rows `start..start + count` (upstream
    /// `getLineSources`). The range is clamped to the rows that exist, so a
    /// start past the end or a zero count gives an empty vector.
    #[must_use]
    pub fn line_sources(&self, start: usize, count: usize) -> Vec<usize> {
        self.line_info().line_sources_in(start, count)
    }

    /// The width the line info wraps at: the viewport override, otherwise
    /// the viewport of the last draw.
    fn layout_width(&self) -> u32 {
        self.viewport_override
            .get()
            .map_or_else(|| self.view.borrow().viewport().width, |rect| rect.width)
    }
}

/// The renderable reports the layout of [`CodeRenderable::line_info`], so a
/// line-number gutter can read it as upstream's `LineNumberRenderable` reads
/// a code renderable.
impl LineInfoProvider for CodeRenderable {
    fn line_column_info(&self) -> LineColumnInfo {
        self.line_info()
    }

    /// The rendered line count, as upstream's text buffer counts the
    /// rendered text: the drawn rows while concealed lines are dropped.
    fn line_count(&self) -> usize {
        self.mapped_line_count()
            .unwrap_or_else(|| self.view.borrow().line_count())
    }

    fn virtual_line_count(&self) -> usize {
        self.line_info().virtual_line_count()
    }

    /// The first visible row: a source line without wrapping, a wrapped row
    /// while lines wrap.
    fn scroll_y(&self) -> usize {
        usize::try_from(self.view.borrow().scroll_offset()).unwrap_or(usize::MAX)
    }

    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        CodeRenderable::line_sources(self, start_line, line_count)
    }
}

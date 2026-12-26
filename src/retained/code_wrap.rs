//! The wrap mode of [`CodeRenderable`].
//!
//! Port of upstream `wrapMode` on `CodeRenderable` (`src/renderables/Code.ts`
//! of `anomalyco/opentui`), which it takes from `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts`). The mode is kept on the
//! [`CodeView`](crate::text::CodeView), which wraps each line at the box
//! width less the gutter and draws each wrapped row on its own screen row.
//!
//! Written difference from upstream: upstream's default is `"word"`. Here
//! the default is [`WrapMode::None`], so callers that never set a mode, such
//! as the diff view and the Markdown code block, keep truncating long lines.

use super::CodeRenderable;
use crate::retained::base::Renderable;
use crate::text::{WrapIndent, WrapMode};

impl CodeRenderable {
    /// How lines wrap. The default is [`WrapMode::None`]: a long line is
    /// truncated at the box edge.
    #[must_use]
    pub fn wrap_mode(&self) -> WrapMode {
        self.view.borrow().wrap_mode()
    }

    /// Set how lines wrap: not at all ([`WrapMode::None`]), at any character
    /// ([`WrapMode::Char`]), or at word breaks ([`WrapMode::Word`]).
    ///
    /// While lines wrap, each wrapped row is drawn on its own row with a
    /// blank gutter, the scroll offset counts rows, and
    /// [`measure`](CodeRenderable::measure) reports the row count at the
    /// width it is given. The renderable is marked dirty only when the mode
    /// changes. A change to a wrapping mode scrolls back to column 0, as
    /// upstream.
    pub fn set_wrap_mode(&mut self, mode: WrapMode) {
        if self.wrap_mode() == mode {
            return;
        }
        if mode != WrapMode::None {
            self.view.borrow_mut().set_scroll_x(0);
        }
        self.view.borrow_mut().set_wrap_mode(mode);
        self.mark_dirty();
    }

    /// Return the hanging indentation mode for soft-wrapped continuation lines
    /// (`anomalyco/opentui` PR #1346).
    #[must_use]
    pub fn wrap_indent(&self) -> WrapIndent {
        self.view.borrow().wrap_indent()
    }

    /// Set hanging indentation for soft-wrapped continuation lines.
    pub fn set_wrap_indent(&mut self, indent: WrapIndent) {
        if self.wrap_indent() == indent {
            return;
        }
        self.view.borrow_mut().set_wrap_indent(indent);
        self.mark_dirty();
    }

    /// Tab stop width in cells (upstream issue #2077).
    #[must_use]
    pub fn tab_width(&self) -> u8 {
        self.view.borrow().tab_width()
    }

    /// Set tab stop width in cells (upstream issue #2077).
    pub fn set_tab_width(&mut self, width: u8) {
        self.view.borrow_mut().set_tab_width(width.max(1));
        self.mark_dirty();
    }

    /// First-line indent in cells (negative for hanging indent; upstream issue #2077).
    #[must_use]
    pub fn first_line_indent(&self) -> i32 {
        self.view.borrow().first_line_indent()
    }

    /// Set first-line indent in cells (negative for hanging indent; upstream issue #2077).
    pub fn set_first_line_indent(&mut self, indent: i32) {
        if self.first_line_indent() == indent {
            return;
        }
        self.view.borrow_mut().set_first_line_indent(indent);
        self.mark_dirty();
    }

    /// The row count for [`measure`](CodeRenderable::measure): the line
    /// count without wrapping, the wrapped row count at `width` otherwise.
    pub(super) fn measure_rows(&self, width: u32) -> u32 {
        let view = self.view.borrow();
        let rows = if view.wrap_mode() == WrapMode::None {
            self.mapped_line_count()
                .unwrap_or_else(|| view.line_count())
        } else {
            view.visual_row_count_at(width)
        };
        u32::try_from(rows).unwrap_or(u32::MAX)
    }
}

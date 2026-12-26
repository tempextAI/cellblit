//! The line info of [`TextRenderable`].
//!
//! Port of upstream `lineInfo`, `lineCount`, `virtualLineCount`, `scrollY`
//! and `getLineSources` on `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts` of `anomalyco/opentui`), which
//! read the renderable's text view.
//!
//! Written differences from upstream:
//!
//! - Upstream's text view keeps the width of its last layout. Here the rows
//!   wrap at the width that the draw uses: the width set on the renderable
//!   when there is one, otherwise the width of the last draw. Before the
//!   first draw, with no width set, the width is zero and the lines do not
//!   wrap.
//! - Text built with [`TextRenderable::new`] draws without wrapping while it
//!   stays on the legacy draw path, so its rows do not wrap either.

use super::TextRenderable;
use crate::buffer::OptimizedBuffer;
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, draw_at_signed_origin, reach_to_frame_edge, rect_from_box,
};
use crate::text::{LineColumnInfo, LineInfoProvider, TextBufferView};

impl TextRenderable {
    /// Re-measure when the session width method changes (GH #83).
    pub(super) fn sync_width_method(&mut self, method: crate::unicode::WidthMethod) {
        if self.text_buffer.width_method() == method {
            return;
        }
        self.text_buffer.set_width_method(method);
        self.clear_line_cache();
        self.layout_size.set(None);
        self.clamp_known_scroll();
        self.mark_dirty();
    }

    /// Draw unwrapped legacy text using this renderable's synced width method (GH #83).
    pub(super) fn render_legacy(&self, buffer: &mut OptimizedBuffer) {
        if self.content.is_empty() {
            return;
        }
        let style = self.default_style();
        let width = self
            .state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(buffer.width(), self.state.left));
        let height = self
            .state
            .height
            .unwrap_or_else(|| u32::try_from(self.content.lines().count()).unwrap_or(u32::MAX));
        self.layout_size.set(Some((width, height)));

        crate::unicode::with_width_method(self.text_buffer.width_method(), || {
            draw_at_signed_origin(
                buffer,
                self.state.left,
                self.state.top,
                u32::MAX,
                u32::MAX,
                |buffer, x, y| buffer.draw_text(x, y, &self.content, style),
            );
        });
    }

    /// Paint bounds for viewport culling (GH #39).
    ///
    /// Legacy unwrapped text draws past explicit `state.width`/`state.height`
    /// via `draw_text`, so report the full extent through the frame right edge
    /// and line count to avoid false culling.
    pub(super) fn compute_paint_bounds(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        if self.legacy_rendering && self.selection_range.is_none() {
            if self.content.is_empty() {
                return Some(Rect::new(0, 0, 0, 0));
            }
            let width = reach_to_frame_edge(frame_width, self.state.left);
            let lines = self
                .content
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                .saturating_add(1);
            let height = u32::try_from(lines).unwrap_or(u32::MAX);
            return Some(
                rect_from_box(self.state.left, self.state.top, width, height)
                    .unwrap_or_else(|| Rect::new(0, 0, 0, 0)),
            );
        }
        if let (Some(w), Some(h)) = (self.state.width, self.state.height) {
            if w == 0 || h == 0 {
                return Some(Rect::new(0, 0, 0, 0));
            }
            return Some(
                rect_from_box(self.state.left, self.state.top, w, h)
                    .unwrap_or_else(|| Rect::new(0, 0, 0, 0)),
            );
        }
        self.hit_rect(frame_width, frame_height)
    }

    /// Read the layout of the draw: its width, wrap mode and alignment, from
    /// the line cache that the draw fills.
    fn read_draw_layout<'a, R>(&'a self, read: impl FnOnce(&TextBufferView<'a>) -> R) -> R {
        let cache = std::mem::take(&mut *self.line_cache.borrow_mut());
        let view = TextBufferView::new(&self.text_buffer)
            .viewport(0, 0, self.layout_width(), 0)
            .wrap_mode(self.effective_wrap_mode())
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .text_align(self.text_align)
            .with_line_cache(cache);
        let out = read(&view);
        *self.line_cache.borrow_mut() = view.take_line_cache();
        out
    }

    /// The rows the text takes at `width`, with the draw's wrap mode and
    /// alignment. Text on the legacy draw path does not wrap, so its rows
    /// are its lines.
    pub(super) fn rows_at(&self, width: u32) -> u32 {
        let view = TextBufferView::new(&self.text_buffer)
            .viewport(0, 0, width, 0)
            .wrap_mode(self.effective_wrap_mode())
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .text_align(self.text_align);
        u32::try_from(LineInfoProvider::virtual_line_count(&view)).unwrap_or(u32::MAX)
    }

    /// The width the rows wrap at: the set width, otherwise the width of the
    /// last draw.
    fn layout_width(&self) -> u32 {
        self.state
            .width
            .or_else(|| self.layout_size.get().map(|(width, _)| width))
            .unwrap_or(0)
    }
}

/// The renderable reports the layout it draws, so a line-number gutter can
/// read it as upstream's `LineNumberRenderable` reads a text renderable.
impl LineInfoProvider for TextRenderable {
    fn line_column_info(&self) -> LineColumnInfo {
        self.read_draw_layout(LineInfoProvider::line_column_info)
    }

    fn line_count(&self) -> usize {
        self.text_buffer.len_lines()
    }

    fn virtual_line_count(&self) -> usize {
        self.read_draw_layout(LineInfoProvider::virtual_line_count)
    }

    /// The first visible row, as the last draw clamped it: a source line
    /// without wrapping, a wrapped row while lines wrap.
    fn scroll_y(&self) -> usize {
        usize::try_from(self.scroll_y.get()).unwrap_or(usize::MAX)
    }

    fn line_sources(&self, start_line: usize, line_count: usize) -> Vec<usize> {
        self.read_draw_layout(|view| LineInfoProvider::line_sources(view, start_line, line_count))
    }
}

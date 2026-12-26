//! Rendering, selection, and [`Renderable`] implementation for [`TextRenderable`].

use super::{TextRenderable, build_styled_chunks, cells_u32};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::input::KeyModifiers;
use crate::renderer::Rect;
use crate::retained::base::{
    LifecyclePass, Renderable, RenderableEvent, RenderableState, reach_to_frame_edge, rect_from_box,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType, ScrollDirection};
use crate::retained::selection::LocalSelectionBounds;
use crate::style::{Style, TextAttributes};
use crate::text::{SelectionOccupancy, TextBuffer, TextBufferView, ViewLineCache, WrapMode};

impl TextRenderable {
    fn selection_style(&self) -> Style {
        let bg = self.selection_bg.or(self.inherited_selection_bg);
        let fg = self.selection_fg.or(self.inherited_selection_fg);
        bg.map_or(
            Style {
                fg: None,
                bg: None,
                attributes: TextAttributes::INVERSE,
            },
            |bg| Style {
                fg,
                bg: Some(bg),
                attributes: TextAttributes::empty(),
            },
        )
    }

    fn selection_view(&self, width: u32, height: u32) -> TextBufferView<'_> {
        TextBufferView::new(&self.text_buffer)
            .viewport(0, 0, width, height)
            .wrap_mode(self.effective_wrap_mode())
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .text_align(self.text_align)
            .selection_occupancy(SelectionOccupancy::Cell)
            .scroll(self.scroll_x.get(), self.scroll_y.get())
    }

    fn render_styled(&self, buffer: &mut OptimizedBuffer) {
        self.render_styled_with_buffer(&self.text_buffer, self.effective_wrap_mode(), true, buffer);
    }

    fn render_styled_with_buffer(
        &self,
        text_buffer: &TextBuffer,
        wrap_mode: WrapMode,
        use_line_cache: bool,
        buffer: &mut OptimizedBuffer,
    ) {
        let x = self.state.left.max(0) as u32;
        let y = self.state.top.max(0) as u32;
        let width = self
            .state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(buffer.width(), self.state.left));
        if width == 0 {
            return;
        }

        let cache = if use_line_cache {
            std::mem::take(&mut *self.line_cache.borrow_mut())
        } else {
            ViewLineCache::default()
        };
        let layout_view = TextBufferView::new(text_buffer)
            .viewport(x, y, width, 0)
            .wrap_mode(wrap_mode)
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .text_align(self.text_align)
            .with_line_cache(cache);
        let line_info = layout_view.line_info();
        let height = self
            .state
            .height
            .unwrap_or_else(|| cells_u32(line_info.virtual_line_count()));
        let max_scroll_y = cells_u32(line_info.virtual_line_count()).saturating_sub(height);
        // Unwrapped lines limit horizontal scroll; measure them only when needed.
        let scroll_x = match self.scroll_x.get() {
            0 => 0,
            requested if wrap_mode == WrapMode::None => {
                requested.min(cells_u32(line_info.max_width).saturating_sub(width))
            }
            requested => {
                let logical_width = TextBufferView::new(text_buffer).line_info().max_width;
                requested.min(cells_u32(logical_width).saturating_sub(width))
            }
        };
        let scroll_y = self.scroll_y.get().min(max_scroll_y);
        self.scroll_x.set(scroll_x);
        self.scroll_y.set(scroll_y);
        self.layout_size.set(Some((width, height)));

        let cache = layout_view.take_line_cache();
        let mut view = TextBufferView::new(text_buffer)
            .viewport(x, y, width, height)
            .wrap_mode(wrap_mode)
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .text_align(self.text_align)
            .truncate(self.truncate)
            .scroll(scroll_x, scroll_y)
            .with_line_cache(cache);
        if let Some(indicator) = self.tab_indicator {
            let color = self.tab_indicator_color.or(self.state.fg);
            view = view.tab_indicator(indicator, color.unwrap_or(Rgba::WHITE));
        }
        if let Some((start, end)) = self.selection_range {
            view.set_selection(start, end, self.selection_style());
        }
        // The view clips a negative origin itself.
        view.render_to(buffer, self.state.left, self.state.top);
        if use_line_cache {
            *self.line_cache.borrow_mut() = view.take_line_cache();
        }
    }

    fn apply_local_selection(
        &mut self,
        selection: LocalSelectionBounds,
        force_start: bool,
    ) -> bool {
        let (width, height) = self.selection_size();
        let view = self.selection_view(width, height);
        let endpoints = if force_start || selection.is_start || self.selection_endpoints.is_none() {
            view.local_selection_endpoints(
                (selection.anchor_x, selection.anchor_y),
                (selection.focus_x, selection.focus_y),
            )
        } else {
            self.selection_endpoints.and_then(|(anchor, _)| {
                view.local_selection_offset(selection.focus_x, selection.focus_y)
                    .map(|focus| (anchor, focus))
            })
        };
        let range = endpoints.and_then(|(anchor, focus)| {
            view.selection_range_for(anchor, focus, selection.behavior)
        });
        let changed =
            self.selection_range != range || self.selection_behavior != selection.behavior;
        self.selection_endpoints = endpoints;
        self.selection_range = range;
        self.selection_behavior = selection.behavior;
        if changed {
            self.mark_dirty();
        }
        self.selection_text().is_some()
    }

    pub(super) fn reapply_last_selection(&mut self) {
        if let Some(bounds) = self.last_selection {
            self.apply_local_selection(bounds, true);
        }
    }
}

impl Renderable for TextRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn measured_height(&self, width: u32) -> Option<u32> {
        Some(self.rows_at(self.state.width.unwrap_or(width)))
    }

    fn selectable(&self) -> bool {
        self.selectable
    }

    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        if !self.selectable || local_x < 0 || local_y < 0 {
            return false;
        }
        let (width, height) = self.selection_size();
        i64::from(local_x) < i64::from(width) && i64::from(local_y) < i64::from(height)
    }

    fn on_selection_changed(&mut self, selection: Option<&LocalSelectionBounds>) -> bool {
        let Some(selection) = selection else {
            let changed = self.selection_range.take().is_some();
            self.selection_endpoints = None;
            self.last_selection = None;
            if changed {
                self.mark_dirty();
            }
            return false;
        };
        self.last_selection = Some(*selection);
        self.apply_local_selection(*selection, false)
    }

    fn selection_text(&self) -> Option<String> {
        let (start, end) = self.selection_range?;
        if start >= end {
            return None;
        }
        Some(self.text_buffer.rope().slice(start..end).to_string())
    }

    fn has_selection(&self) -> bool {
        self.selection_range.is_some()
    }

    fn clear_selection(&mut self) {
        self.selection_endpoints = None;
        self.last_selection = None;
        if self.selection_range.take().is_some() {
            self.mark_dirty();
        }
    }

    fn hit_rect(&self, frame_width: u32, _frame_height: u32) -> Option<Rect> {
        let width = self
            .state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(frame_width, self.state.left));
        let height = self.state.height.unwrap_or_else(|| {
            if self.legacy_rendering {
                u32::try_from(self.content.lines().count()).unwrap_or(u32::MAX)
            } else {
                cells_u32(self.line_info(width).virtual_line_count())
            }
        });
        rect_from_box(self.state.left, self.state.top, width, height)
    }

    fn paint_bounds(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.compute_paint_bounds(frame_width, frame_height)
    }

    fn on_width_method_changed(&mut self, method: crate::unicode::WidthMethod) {
        self.sync_width_method(method);
    }

    fn on_lifecycle_pass(&mut self, _pass: LifecyclePass) {
        self.sync_text_nodes();
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        self.on_lifecycle_pass(pass);
        let bg = ctx.selection_bg();
        let fg = ctx.selection_fg();
        if self.inherited_selection_bg != bg || self.inherited_selection_fg != fg {
            self.inherited_selection_bg = bg;
            self.inherited_selection_fg = fg;
            if self.has_selection() {
                self.mark_dirty();
            }
        }
    }

    fn destroy(&mut self) {
        let Some(mut listeners) = self.state.begin_destroy() else {
            return;
        };
        self.root_text_node.clear();
        listeners.emit(RenderableEvent::Destroyed);
        for child in &mut self.state.children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state.children.clear();
    }

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
        if event.kind != RenderableMouseEventType::Scroll {
            return;
        }
        let Some(scroll) = event.scroll else {
            return;
        };
        // One wheel step moves only the innermost scroller that can move:
        // skip a step a node inside took, and take it only when the offset
        // moved (upstream 6fff9169).
        if event.scroll_taker().is_some() {
            return;
        }
        let shift = event.modifiers.contains(KeyModifiers::SHIFT);
        let before = (self.scroll_y(), self.scroll_x());
        match scroll.direction.turned_by_shift(shift) {
            ScrollDirection::Up => {
                self.set_scroll_y(self.scroll_y().saturating_sub(scroll.delta));
            }
            ScrollDirection::Down => {
                self.set_scroll_y(self.scroll_y().saturating_add(scroll.delta));
            }
            ScrollDirection::Left if self.wrap_mode == WrapMode::None && !self.truncate => {
                self.set_scroll_x(self.scroll_x().saturating_sub(scroll.delta));
            }
            ScrollDirection::Right if self.wrap_mode == WrapMode::None && !self.truncate => {
                self.set_scroll_x(self.scroll_x().saturating_add(scroll.delta));
            }
            ScrollDirection::Left | ScrollDirection::Right => {}
        }
        if (self.scroll_y(), self.scroll_x()) != before {
            event.take_scroll();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if !self.has_manual_styled_text && self.root_text_node.is_dirty() {
            let parent_style = self.root_node_style();
            let chunks = self.root_text_node.gather_chunks_readonly(&parent_style);
            if !chunks.is_empty() || !self.legacy_rendering {
                let mut temp_buffer = TextBuffer::new();
                temp_buffer.set_width_method(self.text_buffer.width_method());
                let defaults = self.default_style();
                let styled_chunks = build_styled_chunks(&chunks, defaults);
                temp_buffer.set_styled_text(&styled_chunks);
                self.render_styled_with_buffer(&temp_buffer, self.wrap_mode, false, buffer);
                return;
            }
        }
        if !self.legacy_rendering || self.selection_range.is_some() {
            self.render_styled(buffer);
            return;
        }
        self.render_legacy(buffer);
    }
}

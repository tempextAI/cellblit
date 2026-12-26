use super::{
    LifecyclePass, MarkdownRenderable, OptimizedBuffer, Rect, RenderContext, Renderable,
    RenderableState,
};

impl Renderable for MarkdownRenderable {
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
        Some(self.measure(self.state.width.unwrap_or(width)))
    }

    fn on_lifecycle_pass_with_context(
        &mut self,
        _pass: LifecyclePass,
        context: &mut RenderContext,
    ) {
        if let Some(method) = self.width_method {
            crate::unicode::with_width_method(method, || self.reconcile(context));
        } else {
            self.reconcile(context);
        }
    }

    fn on_width_method_changed(&mut self, method: crate::unicode::WidthMethod) {
        if self.width_method != Some(method) {
            self.width_method = Some(method);
            self.invalidate_look();
            self.mark_dirty();
        }
    }

    fn hit_rect(&self, frame_width: u32, _frame_height: u32) -> Option<Rect> {
        let width = self.content_width(frame_width);
        let height = self.state.height.map_or_else(
            || self.measure(width),
            |limit| self.measure(width).min(limit),
        );
        crate::retained::base::rect_from_box(self.state.left, self.state.top, width, height)
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.content.is_empty() {
            return;
        }

        let width = self.content_width(buffer.width());
        if width == 0 {
            return;
        }

        // Fill or reuse the shared layout cache (and kept streaming prefix rows).
        self.ensure_paint_layout(width);
        let cache = self.stream_rows.borrow();
        let height = self
            .state
            .height
            .map_or(cache.total_rows, |limit| cache.total_rows.min(limit));
        if height == 0 {
            return;
        }

        buffer.draw_buffer_region(
            self.state.left,
            self.state.top,
            &cache.scratch,
            0,
            0,
            width,
            height,
            true,
        );
    }
}

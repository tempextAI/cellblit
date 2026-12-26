use crate::buffer::OptimizedBuffer;
use crate::renderer::Rect;
use crate::retained::base::{
    LifecyclePass, Renderable, RenderableHandle, RenderableState, SidebandPass, rect_from_box,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{HitRegistration, RenderableMouseEvent};
use crate::retained::render_command::RenderCommand;

use super::into_view::{IntoViewTarget, find_child_rect};
use super::{
    AfterLayoutCallback, AnchorTarget, ScrollAnchor, ScrollBoxRenderable, ScrollChangeCallback,
    ScrollChangeEvent,
};

impl ScrollBoxRenderable {
    /// Pin the descendant identified by `handle` at its current viewport row
    /// across layout changes (such as prepended backfill) until released with
    /// [`release_anchor`](Self::release_anchor) (GH #31 / upstream PR #1811).
    pub fn anchor(&mut self, handle: RenderableHandle) {
        let target = IntoViewTarget::Handle(handle);
        let viewport_offset = find_child_rect(
            &self.state.children,
            &target,
            self.opts.content_width,
            self.opts.content_height,
        )
        .map(|(l, t, _, _)| {
            (
                l.saturating_sub(i32::try_from(self.scroll_left).unwrap_or(i32::MAX)),
                (i64::from(t) + i64::from(self.padding_top) - i64::from(self.scroll_top))
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            )
        });
        self.anchor = Some(ScrollAnchor {
            target: AnchorTarget::Handle(handle),
            viewport_offset,
        });
    }

    /// Pin the descendant identified by `id` at its current viewport row across
    /// layout changes until released (GH #31 / upstream PR #1811).
    pub fn anchor_id(&mut self, id: impl Into<String>) {
        let id = id.into();
        let target = IntoViewTarget::Id(id.clone());
        let viewport_offset = find_child_rect(
            &self.state.children,
            &target,
            self.opts.content_width,
            self.opts.content_height,
        )
        .map(|(l, t, _, _)| {
            (
                l.saturating_sub(i32::try_from(self.scroll_left).unwrap_or(i32::MAX)),
                (i64::from(t) + i64::from(self.padding_top) - i64::from(self.scroll_top))
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            )
        });
        self.anchor = Some(ScrollAnchor {
            target: AnchorTarget::Id(id),
            viewport_offset,
        });
    }

    /// Release any active viewport anchor (GH #31 / upstream PR #1811).
    pub fn release_anchor(&mut self) {
        self.anchor = None;
    }

    /// Handle of the currently anchored descendant, if anchored by handle.
    #[must_use]
    pub fn anchor_handle(&self) -> Option<RenderableHandle> {
        match self.anchor.as_ref().map(|a| &a.target) {
            Some(AnchorTarget::Handle(handle)) => Some(*handle),
            _ => None,
        }
    }

    /// Register a one-shot callback that runs once after layout resolution and
    /// before paint on the next lifecycle pass (GH #31 / upstream PR #1811).
    pub fn after_layout(&mut self, callback: impl FnOnce(&mut Self) + 'static) {
        self.after_layout_callbacks
            .push(AfterLayoutCallback(Box::new(callback)));
        self.mark_dirty();
    }

    /// Current scroll offset and geometry snapshot (GH #28 / upstream PR #1798).
    #[must_use]
    pub fn scroll_state(&self) -> ScrollChangeEvent {
        let vp = self.viewport();
        ScrollChangeEvent {
            scroll_left: self.scroll_left,
            scroll_top: self.scroll_top,
            viewport_width: vp.width,
            viewport_height: vp.height,
            content_width: self.opts.content_width,
            content_height: self.opts.content_height,
        }
    }

    /// Register a per-frame listener notified once per lifecycle pass whenever
    /// scroll offsets, viewport dimensions, or content dimensions changed
    /// (GH #28 / upstream PRs #1798, #1805).
    pub fn set_on_scroll_change(&mut self, callback: impl FnMut(ScrollChangeEvent) + 'static) {
        self.on_scroll_change = Some(ScrollChangeCallback(Box::new(callback)));
        self.last_reported_scroll = Some(self.scroll_state());
    }

    /// Remove any registered per-frame scroll-change listener.
    pub fn clear_on_scroll_change(&mut self) {
        self.on_scroll_change = None;
        self.last_reported_scroll = None;
    }

    /// Apply any active viewport anchor. Returns `(anchor_active, offset_moved)`.
    pub(super) fn apply_anchor(&mut self) -> (bool, bool) {
        let Some(anchor) = self.anchor.clone() else {
            return (false, false);
        };
        let target = match &anchor.target {
            AnchorTarget::Handle(h) => IntoViewTarget::Handle(*h),
            AnchorTarget::Id(id) => IntoViewTarget::Id(id.clone()),
        };
        let Some((left, top, _, _)) = find_child_rect(
            &self.state.children,
            &target,
            self.opts.content_width,
            self.opts.content_height,
        ) else {
            return (false, false);
        };
        let padded_top = i64::from(top) + i64::from(self.padding_top);
        let Some((off_x, off_y)) = anchor.viewport_offset else {
            if let Some(slot) = self.anchor.as_mut() {
                slot.viewport_offset = Some((
                    left.saturating_sub(i32::try_from(self.scroll_left).unwrap_or(i32::MAX)),
                    (padded_top - i64::from(self.scroll_top))
                        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                ));
            }
            return (true, false);
        };
        let desired_top =
            (padded_top - i64::from(off_y)).clamp(0, i64::from(self.max_scroll_top())) as u32;
        let desired_left =
            (i64::from(left) - i64::from(off_x)).clamp(0, i64::from(self.max_scroll_left())) as u32;
        if desired_top != self.scroll_top || desired_left != self.scroll_left {
            self.scroll_top = desired_top;
            self.scroll_left = desired_left;
            return (true, true);
        }
        (true, false)
    }

    pub(super) fn emit_scroll_change_if_needed(&mut self) {
        if self.on_scroll_change.is_none() {
            return;
        }
        let current = self.scroll_state();
        if self.last_reported_scroll == Some(current) {
            return;
        }
        self.last_reported_scroll = Some(current);
        if let Some(mut listener) = self.on_scroll_change.take() {
            (listener.0)(current);
            if self.on_scroll_change.is_none() {
                self.on_scroll_change = Some(listener);
            }
        }
    }
}

impl Renderable for ScrollBoxRenderable {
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

    fn hit_rect(&self, _frame_width: u32, _frame_height: u32) -> Option<Rect> {
        rect_from_box(
            self.state.left,
            self.state.top,
            self.outer_width(),
            self.outer_height(),
        )
    }

    fn register_hits(
        &self,
        registration: &mut HitRegistration<'_>,
        frame_width: u32,
        frame_height: u32,
    ) {
        if !self.visible() {
            return;
        }
        if let Some(rect) = self.hit_rect(frame_width, frame_height) {
            registration.register(self.handle(), rect);
        }
        let viewport = self.viewport();
        let Some(clip) = rect_from_box(
            self.state.left,
            self.state.top,
            viewport.width,
            viewport.height,
        ) else {
            return;
        };
        let offset_x = i64::from(self.state.left) - i64::from(self.scroll_left);
        let offset_y =
            i64::from(self.state.top) + i64::from(self.padding_top) - i64::from(self.scroll_top);
        let content_width = self.opts.content_width.max(1);
        let content_height = self.opts.content_height.max(1);
        let cull_window = if self.viewport_culling {
            let (vy0, vis_h) = if self.scroll_top < self.padding_top {
                let pad_rows = self.padding_top - self.scroll_top;
                let remaining = viewport.height.saturating_sub(pad_rows);
                (0, remaining.min(self.opts.content_height))
            } else {
                let src_y = self.scroll_top - self.padding_top;
                let remaining = self.opts.content_height.saturating_sub(src_y);
                (src_y, viewport.height.min(remaining))
            };
            let vx0 = self.scroll_left;
            let vx1 = vx0.saturating_add(viewport.width).min(content_width);
            let vy1 = vy0.saturating_add(vis_h).min(content_height);
            Some((vx0, vy0, vx1, vy1))
        } else {
            None
        };
        registration.with_space(offset_x, offset_y, Some(clip), |registration| {
            if let Some((vx0, vy0, vx1, vy1)) = cull_window {
                if vx0 < vx1 && vy0 < vy1 {
                    registration.register_children_culled(
                        &self.state.children,
                        frame_width,
                        frame_height,
                        content_width,
                        content_height,
                        vx0,
                        vy0,
                        vx1,
                        vy1,
                    );
                }
            } else {
                registration.register_children(&self.state.children, frame_width, frame_height);
            }
        });
    }

    /// Moves the children's sideband output by the content offset less the
    /// scroll, and clips it to the viewport on screen, as their cells and
    /// hits are. A viewport wholly off the screen gives an empty clip.
    fn child_sideband_pass<'a>(&self, pass: SidebandPass<'a>) -> SidebandPass<'a> {
        let viewport = self.viewport();
        let screen_left = pass.origin.0.saturating_add(self.state.left);
        let screen_top = pass.origin.1.saturating_add(self.state.top);
        let clip = rect_from_box(screen_left, screen_top, viewport.width, viewport.height)
            .unwrap_or(Rect::new(0, 0, 0, 0));
        let scroll_left = i32::try_from(self.scroll_left).unwrap_or(i32::MAX);
        let scroll_top = i32::try_from(self.scroll_top).unwrap_or(i32::MAX);
        let top_with_pad = self.state.top.saturating_add_unsigned(self.padding_top);
        pass.within(
            self.state.left.saturating_sub(scroll_left),
            top_with_pad.saturating_sub(scroll_top),
            Some(clip),
        )
    }

    /// Draws the scroll box's surface, the visible window of its children,
    /// and its scrollbars. The children are drawn here, into the shared
    /// child-render buffer at content coordinates, because the default walk
    /// would draw them into the frame unclipped and unscrolled.
    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        if let Some(background) = self.opts.background_color
            && let Some((x, y, width, height)) = self.frame_rect(self.viewport())
        {
            buffer.fill_rect(x, y, width, height, background);
        }
        self.render_content(buffer, delta_time);
        self.render_scrollbars(buffer);
    }

    /// Overridden so that the children are drawn only once, by
    /// [`Renderable::render`].
    fn render_recursive(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        if !self.visible() {
            return;
        }
        self.render_before(buffer, delta_time);
        self.render(buffer, delta_time);
        self.render_after(buffer, delta_time);
    }

    /// Appends nothing, because [`Renderable::render`] draws the children.
    /// The render commands therefore do not draw them a second time.
    fn collect_child_render_commands<'a>(&'a self, _commands: &mut Vec<RenderCommand<'a>>) {}

    /// Bring the offsets back into range when [`Renderable::set_width`] or
    /// [`Renderable::set_height`] resizes a visible box. Upstream re-clamps
    /// through the bar's `viewportSize` setter (`ScrollBar.ts:83-90`).
    fn on_resize(&mut self, _width: Option<u32>, _height: Option<u32>) {
        let (applied_x, applied_y) = self.apply_pending_scroll();
        let applied_iv = self.apply_pending_into_view();
        let (_, anchored) = self.apply_anchor();
        let clamped = self.clamp_offsets();
        if applied_x || applied_y || applied_iv || anchored {
            self.sync_manual_scroll_state();
            self.mark_dirty();
        } else if clamped {
            self.mark_dirty();
        }
    }

    /// Resolve deferred scroll requests, viewport anchors, one-shot
    /// `after_layout` callbacks, offset clamping, and per-frame scroll-change
    /// notifications before paint (GH #28, #31 / upstream PRs #1805, #1811).
    fn on_lifecycle_pass(&mut self, _pass: LifecyclePass) {
        let mut changed = false;
        let (applied_x, applied_y) = self.apply_pending_scroll();
        changed |= applied_x || applied_y;
        changed |= self.apply_pending_into_view();
        changed |= self.apply_anchor().1;
        if self.clamp_offsets() {
            changed = true;
        }
        if !self.after_layout_callbacks.is_empty() {
            let callbacks = std::mem::take(&mut self.after_layout_callbacks);
            for cb in callbacks {
                (cb.0)(self);
            }
            let (ax2, ay2) = self.apply_pending_scroll();
            changed |= ax2 || ay2;
            changed |= self.apply_pending_into_view();
            changed |= self.apply_anchor().1;
            if self.clamp_offsets() {
                changed = true;
            }
        }
        if changed {
            self.sync_manual_scroll_state();
            self.mark_dirty();
        }
        self.emit_scroll_change_if_needed();
    }

    /// Take a wheel step that no renderable below took, when
    /// [`set_wheel_scrolling`](ScrollBoxRenderable::set_wheel_scrolling) is
    /// on, and mark it taken.
    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
        self.wheel_default(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::HitGrid;
    use crate::retained::base::{RenderableOptions, RootRenderable};
    use crate::retained::box_widget::{BoxRenderable, BoxWidgetOptions};
    use crate::retained::scroll_box::ScrollBoxOptions;
    use std::collections::HashMap;

    #[test]
    fn scroll_box_register_hits_culls_offscreen_children_and_preserves_z_order() {
        let mut sb = ScrollBoxRenderable::new(
            "sb",
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(20),
                height: Some(5),
                ..RenderableOptions::default()
            },
            ScrollBoxOptions {
                content_width: 20,
                content_height: 200,
                ..ScrollBoxOptions::default()
            },
        );
        sb.set_viewport_culling(true);
        let offscreen_top = BoxRenderable::new(
            "off-top",
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(10),
                height: Some(2),
                ..RenderableOptions::default()
            },
            BoxWidgetOptions::default(),
        );
        let off_top_handle = offscreen_top.handle();
        let vis_high_z = BoxRenderable::new(
            "vis-high-z",
            RenderableOptions {
                left: 0,
                top: 50,
                width: Some(10),
                height: Some(2),
                z_index: 5,
                ..RenderableOptions::default()
            },
            BoxWidgetOptions::default(),
        );
        let vis_high_handle = vis_high_z.handle();
        let vis_low_z = BoxRenderable::new(
            "vis-low-z",
            RenderableOptions {
                left: 0,
                top: 50,
                width: Some(10),
                height: Some(2),
                z_index: 1,
                ..RenderableOptions::default()
            },
            BoxWidgetOptions::default(),
        );
        let vis_low_handle = vis_low_z.handle();
        let offscreen_bottom = BoxRenderable::new(
            "off-bottom",
            RenderableOptions {
                left: 0,
                top: 150,
                width: Some(10),
                height: Some(2),
                ..RenderableOptions::default()
            },
            BoxWidgetOptions::default(),
        );
        let off_bottom_handle = offscreen_bottom.handle();
        sb.add(Box::new(offscreen_top));
        sb.add(Box::new(vis_high_z));
        sb.add(Box::new(vis_low_z));
        sb.add(Box::new(offscreen_bottom));
        sb.set_scroll_top(50);

        let mut root = RootRenderable::new("root");
        root.add(Box::new(sb));

        let mut grid = HitGrid::new(20, 10);
        let mut handles = Vec::new();
        let mut rects = HashMap::new();
        let mut reg = HitRegistration::new(&mut grid, &mut handles, &mut rects, 20, 10, None);
        root.register_hits(&mut reg, 20, 10);

        // Offscreen children must be culled before reaching hit registration.
        assert!(!rects.contains_key(&off_top_handle));
        assert!(!rects.contains_key(&off_bottom_handle));
        assert!(rects.contains_key(&vis_low_handle));
        assert!(rects.contains_key(&vis_high_handle));

        // Overlapping visible child with higher z_index wins despite earlier insertion order.
        assert_eq!(
            grid.test(2, 0).map(|id| handles[id as usize]),
            Some(vis_high_handle)
        );
        // Outside scroll viewport (y >= 5) hits nothing.
        assert_eq!(grid.test(2, 6), None);
    }
}

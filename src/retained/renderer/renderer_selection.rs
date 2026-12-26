use super::{
    CliRenderer, Clock, LastSelectionClick, Renderable, RenderableHandle, Rgba, SelectionBehavior,
    find_renderable_by_handle_mut, notify_selection_recursive, renderable_path,
};

impl CliRenderer {
    /// Default background color for selections on renderables that do not set
    /// their own `selection_bg` (upstream PRs #2196, #2198).
    #[must_use]
    pub const fn selection_bg(&self) -> Option<Rgba> {
        self.selection_bg
    }

    /// Default foreground color for selections on renderables that do not set
    /// their own `selection_fg` (upstream PRs #2196, #2198).
    #[must_use]
    pub const fn selection_fg(&self) -> Option<Rgba> {
        self.selection_fg
    }

    /// Default `(background, foreground)` colors for selections on renderables
    /// that leave either color unset (upstream PRs #2196, #2198).
    #[must_use]
    pub const fn selection_colors(&self) -> (Option<Rgba>, Option<Rgba>) {
        (self.selection_bg, self.selection_fg)
    }

    /// Set or clear the renderer's default selection colors (upstream PRs
    /// #2196, #2198).
    ///
    /// Renderables without their own `selection_bg` or `selection_fg` use
    /// these defaults per color at draw time; clearing `bg` back to `None`
    /// restores inverted selection cells where no widget background is set.
    /// Changing the defaults schedules a repaint so existing selections
    /// update on the next frame.
    pub fn set_selection_colors(&mut self, bg: Option<Rgba>, fg: Option<Rgba>) {
        if self.selection_bg != bg || self.selection_fg != fg {
            self.selection_bg = bg;
            self.selection_fg = fg;
            self.render_requested = true;
            self.clean_frame_state = None;
        }
    }
    pub(super) fn next_click_behavior(
        &mut self,
        target: RenderableHandle,
        x: u32,
        y: u32,
    ) -> SelectionBehavior {
        let now = self.clock.now();
        let count = self.last_selection_click.map_or(1, |last| {
            let close_in_time = now.duration_since(last.time) <= crate::input::MULTI_CLICK_INTERVAL;
            let distance = last.x.abs_diff(x).max(last.y.abs_diff(y));
            if last.handle == target
                && close_in_time
                && distance <= crate::input::MULTI_CLICK_DISTANCE
            {
                last.count
                    .saturating_add(1)
                    .min(crate::input::MAX_CLICK_COUNT)
            } else {
                1
            }
        });
        self.last_selection_click = Some(LastSelectionClick {
            handle: target,
            count,
            time: now,
            x,
            y,
        });
        match count {
            1 => SelectionBehavior::Cell,
            2 => SelectionBehavior::Word,
            _ => SelectionBehavior::Line,
        }
    }

    pub(super) fn finish_selection(&mut self) {
        if let Some(selection) = &mut self.selection {
            let anchor_handle = selection.anchor_handle;
            selection.is_dragging = false;
            selection.is_start = false;
            self.selection_finished = true;
            self.selection_update_pending = false;
            self.reset_autoscroll_ancestors(anchor_handle);
            self.notify_selection();
        }
    }

    pub(super) fn clear_renderer_selection(&mut self, clear_last_click: bool) {
        if let Some(selection) = self.selection.take() {
            self.reset_autoscroll_ancestors(selection.anchor_handle);
            for handle in selection.touched {
                if let Some(renderable) = find_renderable_by_handle_mut(&mut self.root, handle) {
                    renderable.on_selection_changed(None);
                }
            }
            self.clean_frame_state = None;
        }
        self.selection_containers.clear();
        self.selection_update_pending = false;
        if clear_last_click {
            self.last_selection_click = None;
        }
    }

    fn reset_autoscroll_ancestors(&mut self, anchor_handle: RenderableHandle) {
        let path = renderable_path(&self.root, anchor_handle);
        for handle in path {
            if let Some(node) = find_renderable_by_handle_mut(&mut self.root, handle) {
                if let Some(scroll_box) =
                    node.downcast_mut::<crate::retained::ScrollBoxRenderable>()
                {
                    scroll_box.reset_edge_auto_scroll();
                }
                #[cfg(feature = "terminal-embed")]
                if let Some(term) = node.downcast_mut::<crate::retained::TerminalRenderable>() {
                    term.reset_selection_autoscroll();
                }
            }
        }
    }

    pub(super) fn update_selection_container(&mut self, focus: RenderableHandle) {
        let Some(selection) = &self.selection else {
            return;
        };
        let anchor_path = renderable_path(&self.root, selection.anchor_handle);
        let focus_path = renderable_path(&self.root, focus);
        let mut common = self.root.handle();
        for (left, right) in anchor_path.iter().zip(focus_path.iter()) {
            if left != right {
                break;
            }
            common = *left;
        }
        self.selection_containers.clear();
        self.selection_containers.push(common);
    }

    pub(super) fn notify_selection(&mut self) {
        let Some(mut selection) = self.selection.take() else {
            return;
        };
        let container = self
            .selection_containers
            .last()
            .copied()
            .unwrap_or_else(|| self.root.handle());
        let bounds = selection.signed_bounds();
        let previous = std::mem::take(&mut selection.touched);
        let mut selected = Vec::new();
        let mut touched = Vec::new();
        if let Some(container) = find_renderable_by_handle_mut(&mut self.root, container) {
            notify_selection_recursive(
                container,
                &self.hit_rects,
                bounds,
                &selection,
                &mut selected,
                &mut touched,
            );
        }
        for handle in previous {
            if !touched.contains(&handle)
                && let Some(renderable) = find_renderable_by_handle_mut(&mut self.root, handle)
            {
                renderable.on_selection_changed(None);
            }
        }
        selected.sort_by_key(|handle| {
            self.hit_rects
                .get(handle)
                .map_or((i64::MAX, i64::MAX), |rect| (rect.y, rect.x))
        });
        selection.selected = selected;
        selection.touched = touched;
        self.selection = Some(selection);
        self.render_requested = true;
        self.clean_frame_state = None;
    }

    fn refresh_active_selection(&mut self) {
        let Some((focus_x, focus_y)) = self.selection.as_ref().and_then(|selection| {
            selection.is_dragging.then(|| {
                let x = u32::try_from(selection.focus.0.max(0)).unwrap_or(0);
                let y = u32::try_from(selection.focus.1.max(0)).unwrap_or(0);
                (x, y)
            })
        }) else {
            return;
        };
        self.update_selection(focus_x, focus_y);
    }

    pub(super) fn flush_pending_selection_update(&mut self) {
        if !std::mem::take(&mut self.selection_update_pending) {
            return;
        }
        if !self
            .selection
            .as_ref()
            .is_some_and(super::Selection::is_dragging)
        {
            return;
        }
        self.rebuild_hit_grid();
        self.refresh_active_selection();
    }

    /// Re-evaluate an active drag selection at the latest pointer position
    /// after content scrolls or moves underneath it (upstream issue #1757).
    ///
    /// Idempotent across repeated calls with an unchanged pointer, layout, and
    /// content. Also schedules a pre-paint re-evaluation on the next frame so
    /// calls made before a scroll mutation take effect on the following render.
    pub fn request_selection_update(&mut self) {
        if !self
            .selection
            .as_ref()
            .is_some_and(super::Selection::is_dragging)
        {
            return;
        }
        self.rebuild_hit_grid();
        self.refresh_active_selection();
        self.selection_update_pending = true;
        self.render_requested = true;
        self.clean_frame_state = None;
    }

    /// Advance drag edge auto-scroll for the active selection's scrollable
    /// owner (`ScrollBoxRenderable` or `TerminalRenderable`) when the pointer
    /// leaves its bounds (upstream issue #1930).
    ///
    /// Returns `true` when scrolling advanced by at least one row or column
    /// and the active selection was refreshed against the moved content.
    pub fn step_selection_autoscroll(&mut self, delta_time_secs: f64) -> bool {
        if !delta_time_secs.is_finite() || delta_time_secs <= 0.0 {
            return false;
        }
        let Some((anchor_handle, focus_x, focus_y)) = self.selection.as_ref().and_then(|sel| {
            sel.is_dragging
                .then_some((sel.anchor_handle, sel.focus.0, sel.focus.1))
        }) else {
            return false;
        };

        #[cfg(feature = "terminal-embed")]
        if let Some(rect) = self.hit_rects.get(&anchor_handle).copied()
            && let Some(node) = find_renderable_by_handle_mut(&mut self.root, anchor_handle)
            && let Some(term) = node.downcast_mut::<crate::retained::TerminalRenderable>()
        {
            let (local_x, local_y) = rect.local(i64::from(focus_x), i64::from(focus_y));
            let scrolled = term.step_selection_autoscroll(local_x, local_y, delta_time_secs) != 0;
            if scrolled {
                self.render_requested = true;
                self.clean_frame_state = None;
                return true;
            }
            return false;
        }

        let path = renderable_path(&self.root, anchor_handle);
        let mut scrolled = false;
        for handle in path.into_iter().rev() {
            let Some(rect) = self.hit_rects.get(&handle).copied() else {
                continue;
            };
            let Some(node) = find_renderable_by_handle_mut(&mut self.root, handle) else {
                continue;
            };
            let Some(scroll_box) = node.downcast_mut::<crate::retained::ScrollBoxRenderable>()
            else {
                continue;
            };
            let viewport_width = scroll_box.viewport_width();
            let viewport_height = scroll_box.viewport_height();
            let local_x = i64::from(focus_x).saturating_sub(rect.x);
            let local_y = i64::from(focus_y).saturating_sub(rect.y);
            let outside_x = local_x < 0 || local_x >= i64::from(viewport_width);
            let outside_y = local_y < 0 || local_y >= i64::from(viewport_height);
            if !outside_x && !outside_y {
                scroll_box.reset_edge_auto_scroll();
                return false;
            }
            let (dx, dy) = scroll_box.step_selection_scroll(local_x, local_y, delta_time_secs);
            if dx != 0 || dy != 0 {
                scrolled = true;
                break;
            }
        }
        if scrolled {
            self.rebuild_hit_grid();
            self.refresh_active_selection();
        }
        scrolled
    }
}

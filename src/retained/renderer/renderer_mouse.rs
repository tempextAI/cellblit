use super::{
    BTreeMap, CliRenderer, MouseButton, MouseDispatch, MouseEvent, Renderable, RenderableHandle,
    RenderableMouseEventType, Rgba, Selection, SelectionBehavior, clear_selection_recursive,
    find_renderable_by_handle, find_renderable_by_handle_mut, has_selection_recursive,
    mouse_bubble_chain, raw_event_kind,
};

impl CliRenderer {
    /// Dispatch one terminal mouse event through the retained tree.
    ///
    /// In split-footer mode the event's row is a terminal row; events above
    /// the footer are dropped.
    pub fn dispatch_mouse(&mut self, raw: &MouseEvent) -> MouseDispatch {
        let Some(local) = self.footer_local_event(raw) else {
            return MouseDispatch::default();
        };
        let raw = &local;
        self.latest_pointer = Some(*raw);
        let hit = self.hit_target(raw.x, raw.y);
        let mut result = MouseDispatch::default();

        if !raw.is_scroll() {
            self.dispatch_hover_change(raw, hit, &mut result);
        }

        let kind = raw_event_kind(raw, self.pressed_renderable.is_some());
        self.record_pointer_transition(raw, kind, hit);

        if self.finish_lost_drag_capture(raw, kind, &mut result) {
            return result;
        }
        if self.try_dispatch_selection_mouse(raw, kind, hit, &mut result) {
            return result;
        }
        if self.dispatch_captured_mouse(raw, kind, hit, &mut result) {
            return result;
        }

        self.dispatch_target_mouse(raw, kind, hit, &mut result);
        result
    }

    fn record_pointer_transition(
        &mut self,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        hit: Option<RenderableHandle>,
    ) {
        if kind == RenderableMouseEventType::Drag && raw.button == MouseButton::Left {
            self.last_drag = Some(*raw);
        }
        if kind == RenderableMouseEventType::Down {
            self.last_over_renderable = hit;
        }
    }

    fn finish_lost_drag_capture(
        &mut self,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        result: &mut MouseDispatch,
    ) -> bool {
        // A left press while a drag gesture is still captured means the
        // earlier release was lost (remote link, multiplexer, resize). End
        // that drag for its owner at the last drag point (without a Drop)
        // before any handler sees the new press. After upstream PR #2065.
        if kind == RenderableMouseEventType::Down
            && raw.button == MouseButton::Left
            && let Some(lost) = self.captured_renderable.take()
        {
            let end_event = self.last_drag.take().unwrap_or(*raw);
            self.pressed_renderable = None;
            self.left_pressed_renderable = None;
            result.handled |= self.send_mouse_event(
                Some(lost),
                &end_event,
                RenderableMouseEventType::DragEnd,
                None,
                false,
            );
            result.handled |= self.send_mouse_event(
                Some(lost),
                &end_event,
                RenderableMouseEventType::Up,
                None,
                false,
            );
            self.render_requested = true;
            if self.destroyed {
                return true;
            }
        }
        false
    }

    fn is_selection_dragging(&self) -> bool {
        self.selection.as_ref().is_some_and(Selection::is_dragging)
    }

    fn try_dispatch_selection_down(
        &mut self,
        raw: &MouseEvent,
        hit: Option<RenderableHandle>,
        result: &mut MouseDispatch,
    ) -> bool {
        if raw.ctrl {
            if let Some(selection) = &mut self.selection {
                selection.is_dragging = true;
                self.update_selection(raw.x, raw.y);
                self.left_pressed_renderable = None;
                result.target = hit;
                result.handled = true;
                return true;
            }
            return false;
        }

        // A press can only follow a release, so a left press while a selection
        // still drags means its mouse-up was lost (a remote session, a
        // multiplexer, a resize mid-drag). Without this reset the gate below
        // refuses every later press and selection stops working for the
        // session. After upstream PR #1498 (open, issue #1497).
        if self.is_selection_dragging() {
            self.clear_renderer_selection(false);
            self.captured_renderable = None;
        }
        if !self.is_selection_dragging()
            && let Some(target) = hit
            && self.can_start_selection(target, raw.x, raw.y)
        {
            let behavior = self.next_click_behavior(target, raw.x, raw.y);
            self.start_selection(target, raw.x, raw.y, behavior);
            self.pressed_renderable = Some(target);
            // A press that starts a selection ends the earlier left press;
            // the selection, not a node, owns the drag.
            self.left_pressed_renderable = None;
            result.target = Some(target);
            result.handled |= self.send_mouse_event(
                Some(target),
                raw,
                RenderableMouseEventType::Down,
                None,
                false,
            );
            return true;
        }
        false
    }

    fn try_dispatch_selection_mouse(
        &mut self,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        hit: Option<RenderableHandle>,
        result: &mut MouseDispatch,
    ) -> bool {
        match kind {
            RenderableMouseEventType::Down if raw.button == MouseButton::Left => {
                self.try_dispatch_selection_down(raw, hit, result)
            }
            RenderableMouseEventType::Drag if self.is_selection_dragging() => {
                self.update_selection(raw.x, raw.y);
                result.target = hit;
                result.handled |=
                    self.send_mouse_event(hit, raw, RenderableMouseEventType::Drag, None, true);
                true
            }
            RenderableMouseEventType::Up
                if raw.button == MouseButton::Left && self.is_selection_dragging() =>
            {
                // Upstream finishes at the last drag focus; the release point does
                // not move it.
                result.target = hit;
                result.handled |=
                    self.send_mouse_event(hit, raw, RenderableMouseEventType::Up, None, true);
                self.finish_selection();
                self.pressed_renderable = None;
                self.left_pressed_renderable = None;
                true
            }
            _ => false,
        }
    }

    fn dispatch_captured_mouse(
        &mut self,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        hit: Option<RenderableHandle>,
        result: &mut MouseDispatch,
    ) -> bool {
        let Some(captured) = self.captured_renderable else {
            return false;
        };
        if kind != RenderableMouseEventType::Up {
            result.target = Some(captured);
            result.handled |= self.send_mouse_event(Some(captured), raw, kind, None, false);
            return true;
        }

        // A release over the drag source or inside it is no drop, and the
        // source has its Up already. After upstream b9bad68e (#1716).
        let over_source =
            hit.is_some_and(|hit| mouse_bubble_chain(&self.root, hit).contains(&captured));
        result.target = Some(captured);
        result.handled |= self.send_mouse_event(
            Some(captured),
            raw,
            RenderableMouseEventType::DragEnd,
            None,
            false,
        );
        result.handled |= self.send_mouse_event(
            Some(captured),
            raw,
            RenderableMouseEventType::Up,
            None,
            false,
        );
        if hit.is_some() && !over_source {
            result.handled |= self.send_mouse_event(
                hit,
                raw,
                RenderableMouseEventType::Drop,
                Some(captured),
                false,
            );
        }
        self.last_over_renderable = Some(captured);
        self.captured_renderable = None;
        self.last_drag = None;
        self.render_requested = true;
        if over_source {
            self.record_press(raw, kind, hit);
            return true;
        }
        false
    }

    fn dispatch_target_mouse(
        &mut self,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        hit: Option<RenderableHandle>,
        result: &mut MouseDispatch,
    ) {
        // A left drag goes to the node that got the left press, wherever the
        // pointer is; with no such node it goes to the hit. After upstream
        // b9bad68e (#1716).
        let drag_source = (kind == RenderableMouseEventType::Drag
            && raw.button == MouseButton::Left)
            .then(|| self.left_pressed_renderable.or(hit))
            .flatten();
        let default_prevented = if let Some(target) = drag_source.or(hit) {
            if drag_source.is_some() {
                self.captured_renderable = Some(target);
            } else if kind != RenderableMouseEventType::Up {
                self.captured_renderable = None;
            }
            result.target.get_or_insert(target);
            let (handled, prevented) =
                self.send_mouse_event_with_result(Some(target), raw, kind, None, false);
            result.handled |= handled;
            prevented
        } else {
            self.captured_renderable = None;
            self.last_over_renderable = None;
            false
        };

        self.record_press(raw, kind, hit);

        // A press of any button clears the selection, as at the stable pin
        // `da5507e1`; the reviewed head clears it on a left press only.
        if kind == RenderableMouseEventType::Down
            && !default_prevented
            && (self.selection.is_some() || has_selection_recursive(&self.root))
        {
            self.clear_selection();
        }
    }

    /// Record a press on `hit`, or end the press on a release. Any button
    /// sets `pressed_renderable`; only the left button, or a release that
    /// names no button as legacy mouse modes report it, changes the node a
    /// left drag goes to.
    pub(super) fn record_press(
        &mut self,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        hit: Option<RenderableHandle>,
    ) {
        let pressed = match kind {
            RenderableMouseEventType::Down => hit,
            RenderableMouseEventType::Up => None,
            _ => return,
        };
        self.pressed_renderable = pressed;
        if raw.button == MouseButton::Left
            || (kind == RenderableMouseEventType::Up && raw.button == MouseButton::None)
        {
            self.left_pressed_renderable = pressed;
        }
    }

    /// Current renderer-level selection.
    #[must_use]
    pub const fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// Selected text in screen reading order.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let selection = self.selection.as_ref()?;
        let mut rows: BTreeMap<i64, Vec<(i64, String)>> = BTreeMap::new();
        for handle in &selection.touched {
            let (Some(rect), Some(renderable)) = (
                self.hit_rects.get(handle),
                find_renderable_by_handle(&self.root, *handle),
            ) else {
                continue;
            };
            let Some(text) = renderable.selection_text().filter(|text| !text.is_empty()) else {
                continue;
            };
            for (row, line) in text.split('\n').enumerate() {
                let Ok(row) = u32::try_from(row) else {
                    continue;
                };
                rows.entry(rect.y.saturating_add(i64::from(row)))
                    .or_default()
                    .push((rect.x, line.to_string()));
            }
        }
        let mut output: Vec<String> = Vec::with_capacity(rows.len());
        for segments in rows.values_mut() {
            segments.sort_by_key(|(x, _)| *x);
            output.push(segments.iter().map(|(_, text)| text.as_str()).collect());
        }
        Some(output.join("\n"))
    }

    /// Clear renderer-level and renderable-local selection state.
    pub fn clear_selection(&mut self) {
        if let Some(selection) = self.selection.take() {
            for handle in selection.touched {
                if let Some(renderable) = find_renderable_by_handle_mut(&mut self.root, handle) {
                    renderable.on_selection_changed(None);
                }
            }
        }
        clear_selection_recursive(&mut self.root);
        self.selection_containers.clear();
        self.selection_update_pending = false;
        self.last_selection_click = None;
        self.render_requested = true;
        self.clean_frame_state = None;
    }

    /// Begin a renderer-level selection at a screen cell.
    ///
    /// The renderer measures from the placements it records while drawing
    /// each frame, with or without mouse tracking (`use_mouse`). Before the
    /// first frame, or for a target the last frame did not place, this clears
    /// any selection and starts none.
    pub fn start_selection(
        &mut self,
        target: RenderableHandle,
        x: u32,
        y: u32,
        behavior: SelectionBehavior,
    ) {
        self.clear_renderer_selection(false);
        let Some(rect) = self.hit_rects.get(&target).copied() else {
            return;
        };
        let anchor = (
            i32::try_from(x).unwrap_or(i32::MAX),
            i32::try_from(y).unwrap_or(i32::MAX),
        );
        let offset = rect.local(i64::from(x), i64::from(y));
        self.selection = Some(Selection::new(target, offset, anchor, behavior));
        let container = find_renderable_by_handle(&self.root, target)
            .and_then(Renderable::parent_handle)
            .unwrap_or_else(|| self.root.handle());
        self.selection_containers.push(container);
        self.notify_selection();
    }

    /// Move the current selection focus to a screen cell.
    pub fn update_selection(&mut self, x: u32, y: u32) {
        let Some(selection) = &mut self.selection else {
            return;
        };
        if let Some(rect) = self.hit_rects.get(&selection.anchor_handle) {
            let to_i32 = |value: i64| {
                i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
            };
            selection.anchor_screen = (
                to_i32(rect.x.saturating_add(i64::from(selection.anchor_offset.0))),
                to_i32(rect.y.saturating_add(i64::from(selection.anchor_offset.1))),
            );
        }
        selection.focus = (
            i32::try_from(x).unwrap_or(i32::MAX),
            i32::try_from(y).unwrap_or(i32::MAX),
        );
        selection.is_start = false;
        if let Some(hit) = self.hit_target(x, y) {
            self.update_selection_container(hit);
        }
        self.notify_selection();
    }

    /// Return and reset the one-shot selection-finished flag.
    #[must_use]
    pub fn take_selection_finished(&mut self) -> bool {
        std::mem::take(&mut self.selection_finished)
    }

    /// Whether [`CliRenderer::destroy`] has run.
    ///
    /// The equivalent of upstream's `isDestroyed`. It becomes true exactly
    /// once and never returns to false. A destroyed renderer no longer holds a
    /// terminal, so its rendering methods write nothing.
    #[must_use]
    pub const fn is_destroyed(&self) -> bool {
        self.destroyed
    }

    /// Set the background color.
    pub fn set_background_color(&mut self, color: impl Into<Rgba>) {
        self.config.background_color = color.into();
    }
}

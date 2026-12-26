use super::{EditorView, TextBufferView, ViewLineCache, WrapMode};

impl EditorView {
    /// Whether this view follows the cursor after a cursor change.
    fn follows_cursor(&self) -> bool {
        self.selection.is_none() || self.selection_follow_cursor
    }

    /// Settle a pending scroll with the stored viewport, when one exists.
    pub(super) fn settle_stored_viewport(&self) {
        if let Some(viewport) = self.viewport {
            self.settle_deferred_scroll(viewport.width, viewport.height);
        }
    }

    /// Apply a pending cursor scroll for `viewport_width` and `viewport_height`.
    ///
    /// Edits and cursor moves only record that a scroll is due. This method
    /// lets an application settle the view before its next frame. Visual and
    /// layout queries, and [`render_to`](Self::render_to), call it themselves.
    pub fn settle(&self, viewport_width: u32, viewport_height: u32) {
        self.settle_deferred_scroll(viewport_width, viewport_height);
    }

    pub(super) fn settle_deferred_scroll(&self, viewport_width: u32, viewport_height: u32) {
        if self.follow_pending.get() && self.follows_cursor() {
            self.follow_cursor(viewport_width, viewport_height);
            self.follow_pending.set(false);
        }
    }

    /// Scroll to make cursor visible without changing selection state.
    fn follow_cursor(&self, viewport_width: u32, viewport_height: u32) {
        let cursor = self.edit_buffer.cursor();
        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        let margin_rows = (viewport_height as f32 * self.scroll_margin).ceil() as u32;
        let margin_cols = (text_width as f32 * self.scroll_margin).ceil() as u32;

        let (visual_row, visual_col) = self.with_cached_view(text_width, viewport_height, |view| {
            view.visual_position_for_offset(cursor.offset)
        });
        let mut scroll_y = self.scroll_y.get();
        let mut scroll_x = self.scroll_x.get();

        // The scroll position can sit near `u32::MAX` after a width override,
        // so visible-range edges saturate instead of overflowing.
        if visual_row < scroll_y.saturating_add(margin_rows) {
            scroll_y = visual_row.saturating_sub(margin_rows);
        } else if visual_row >= scroll_y.saturating_add(viewport_height.saturating_sub(margin_rows))
        {
            scroll_y = visual_row.saturating_sub(viewport_height.saturating_sub(margin_rows + 1));
        }

        if self.wrap_mode == WrapMode::None {
            if visual_col < scroll_x.saturating_add(margin_cols) {
                scroll_x = visual_col.saturating_sub(margin_cols);
            } else if visual_col >= scroll_x.saturating_add(text_width.saturating_sub(margin_cols))
            {
                scroll_x = visual_col.saturating_sub(text_width.saturating_sub(margin_cols + 1));
            }
        } else {
            scroll_x = 0;
        }

        self.scroll_y.set(scroll_y);
        self.scroll_x.set(scroll_x);
    }

    /// Scroll to make cursor visible at once.
    pub fn scroll_to_cursor(&mut self, viewport_width: u32, viewport_height: u32) {
        self.follow_cursor(viewport_width, viewport_height);
        self.follow_pending.set(false);
        if self.selection_follow_cursor {
            self.local_selection_endpoints = None;
            if let Some(selection) = &mut self.selection {
                selection.end = self.edit_buffer.cursor().offset;
            }
        }
    }

    /// Move the cursor into the visible viewport when scrolling pushed it
    /// outside the scroll margins, landing on the target wrapped visual row at
    /// the cursor's visual column without moving the viewport (upstream PR #2076).
    ///
    /// Reuses a vertical goal column remembered by [`move_up_visual`](Self::move_up_visual)
    /// or [`move_down_visual`](Self::move_down_visual) without recording a new
    /// one of its own. Placeholder rows of an empty buffer are skipped.
    pub fn make_cursor_visible(&mut self, viewport_width: u32, viewport_height: u32) {
        if viewport_width == 0 || viewport_height == 0 || self.edit_buffer.buffer().is_empty() {
            return;
        }
        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        if text_width == 0 {
            return;
        }
        let cursor = self.edit_buffer.cursor();
        let byte_offset = self.edit_buffer.buffer().rope().char_to_byte(cursor.offset);
        let saved_goal = self.edit_buffer.vertical_goal_column();
        let raw_margin = (viewport_height as f32 * self.scroll_margin).ceil() as u32;
        let margin_lines = raw_margin.min(viewport_height.saturating_sub(1) / 2);
        let scroll_y = self.scroll_y.get();
        let top_limit = scroll_y.saturating_add(margin_lines);
        let bottom_limit = scroll_y
            .saturating_add(viewport_height)
            .saturating_sub(margin_lines);

        let target_offset = self.with_virtual_lines(text_width, viewport_height, |vlines| {
            if vlines.is_empty() {
                return None;
            }
            let current_vline_idx = Self::find_vline_index(vlines, byte_offset);
            let current_visual_row = u32::try_from(current_vline_idx).unwrap_or(u32::MAX);
            if current_visual_row >= top_limit && current_visual_row < bottom_limit {
                return None;
            }
            let target_visual_row = if current_visual_row < top_limit {
                top_limit
            } else {
                bottom_limit.saturating_sub(1)
            } as usize;
            let target_vline = vlines.get(target_visual_row)?;
            let current_vline = &vlines[current_vline_idx];
            let visual_col = saved_goal.unwrap_or_else(|| {
                current_vline
                    .pad_cols
                    .saturating_add(self.visual_col_in_vline(current_vline, cursor.offset))
            });
            let target_col = visual_col.saturating_sub(target_vline.pad_cols);
            let has_continuation = vlines
                .get(target_visual_row + 1)
                .is_some_and(|next| next.source_line == target_vline.source_line);
            Some(self.offset_at_cell_in_vline_clamped(target_vline, target_col, has_continuation))
        });

        if let Some(target_offset) = target_offset {
            if self.selected_range().is_some() {
                self.edit_buffer.set_cursor_by_offset_raw(target_offset);
            } else {
                self.edit_buffer.set_cursor_by_offset_with_flags(
                    target_offset,
                    crate::text::EditCursorFlags::KEEP_OUTSIDE,
                );
            }
            if let Some(goal) = saved_goal {
                self.edit_buffer.set_vertical_goal(goal);
            }
        }
    }

    /// Set scroll position.
    pub fn set_scroll(&mut self, x: u32, y: u32) {
        self.scroll_x.set(x);
        self.scroll_y.set(y);
        self.follow_pending.set(false);
    }

    /// Get scroll position.
    #[must_use]
    pub fn scroll(&self) -> (u32, u32) {
        (self.scroll_x.get(), self.scroll_y.get())
    }

    /// A text view laid out as the last frame laid it out.
    ///
    /// The text width is the one in the carried layout cache. Before the
    /// first frame it is the viewport width less the gutter, or zero (no
    /// wrapping) without a viewport. The cache key ignores the height.
    pub(crate) fn layout_view(&self) -> TextBufferView<'_> {
        self.settle_stored_viewport();
        let text_width = self
            .line_cache
            .borrow()
            .layout_width()
            .or_else(|| {
                self.viewport
                    .map(|viewport| viewport.width.saturating_sub(self.gutter_width()))
            })
            .unwrap_or(0);
        self.text_view(text_width, 0)
            .scroll(self.scroll_x.get(), self.scroll_y.get())
    }

    /// The layout cache carried between frames.
    pub(crate) fn layout_cache(&self) -> std::cell::Ref<'_, ViewLineCache> {
        self.line_cache.borrow()
    }

    /// Move cursor up one visual line (accounts for wrapping).
    ///
    /// In wrapped mode, this moves up within a wrapped line segment.
    /// In non-wrapped mode, this is equivalent to move_up().
    pub fn move_up_visual(&mut self, viewport_width: u32, viewport_height: u32) {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        self.follow_pending.set(true);
        let has_selection = self.selected_range().is_some();
        if self.wrap_mode == WrapMode::None {
            if self.edit_buffer.cursor().row == 0 {
                // Upstream PR #1190: up at the first line clamps to the
                // buffer start instead of doing nothing, so shift+up can
                // still extend a selection to the start.
                self.edit_buffer.set_cursor_by_offset_raw(0);
            } else if has_selection {
                self.edit_buffer.move_up_raw();
            } else {
                self.edit_buffer.move_up();
            }
            return;
        }

        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        let cursor = self.edit_buffer.cursor();
        let byte_offset = self.edit_buffer.buffer().rope().char_to_byte(cursor.offset);
        let saved_goal = self.edit_buffer.vertical_goal_column();

        let target = self.with_virtual_lines(text_width, viewport_height, |vlines| {
            let current_vline_idx = Self::find_vline_index(vlines, byte_offset);
            if current_vline_idx == 0 {
                return None;
            }
            let current_vline = &vlines[current_vline_idx];
            let visual_col = saved_goal.unwrap_or_else(|| {
                current_vline
                    .pad_cols
                    .saturating_add(self.visual_col_in_vline(current_vline, cursor.offset))
            });
            let prev_vline = &vlines[current_vline_idx - 1];
            let target_col = visual_col.saturating_sub(prev_vline.pad_cols);
            let target_offset = self.offset_at_cell_in_vline(prev_vline, target_col);
            Some((target_offset, visual_col))
        });

        let Some((target_offset, visual_col)) = target else {
            // Upstream PR #1190: clamp to the buffer start at the first
            // visual line instead of doing nothing.
            self.edit_buffer.set_cursor_by_offset_raw(0);
            return;
        };

        if has_selection {
            self.edit_buffer.set_cursor_by_offset_raw(target_offset);
        } else {
            self.edit_buffer
                .set_cursor_vertical_offset(target_offset, None);
        }
        self.edit_buffer.set_vertical_goal(visual_col);
    }

    /// Move cursor down one visual line (accounts for wrapping).
    ///
    /// In wrapped mode, this moves down within a wrapped line segment.
    /// In non-wrapped mode, this is equivalent to move_down().
    pub fn move_down_visual(&mut self, viewport_width: u32, viewport_height: u32) {
        self.settle_deferred_scroll(viewport_width, viewport_height);
        self.follow_pending.set(true);
        let has_selection = self.selected_range().is_some();
        if self.wrap_mode == WrapMode::None {
            if self.edit_buffer.cursor().row + 1 >= self.edit_buffer.buffer().len_lines() {
                // Upstream PR #1190: down at the last line clamps to the
                // buffer end instead of doing nothing.
                let end = self.edit_buffer.buffer().len_chars();
                self.edit_buffer.set_cursor_by_offset_raw(end);
            } else if has_selection {
                self.edit_buffer.move_down_raw();
            } else {
                self.edit_buffer.move_down();
            }
            return;
        }

        let gutter_width = if self.line_numbers {
            self.gutter_width()
        } else {
            0
        };
        let text_width = viewport_width.saturating_sub(gutter_width);
        let cursor = self.edit_buffer.cursor();
        let byte_offset = self.edit_buffer.buffer().rope().char_to_byte(cursor.offset);
        let saved_goal = self.edit_buffer.vertical_goal_column();

        let target = self.with_virtual_lines(text_width, viewport_height, |vlines| {
            let current_vline_idx = Self::find_vline_index(vlines, byte_offset);
            if current_vline_idx + 1 >= vlines.len() {
                return None;
            }
            let current_vline = &vlines[current_vline_idx];
            let visual_col = saved_goal.unwrap_or_else(|| {
                current_vline
                    .pad_cols
                    .saturating_add(self.visual_col_in_vline(current_vline, cursor.offset))
            });
            let next_vline = &vlines[current_vline_idx + 1];
            let target_col = visual_col.saturating_sub(next_vline.pad_cols);
            let target_offset = self.offset_at_cell_in_vline(next_vline, target_col);
            Some((target_offset, visual_col))
        });

        let Some((target_offset, visual_col)) = target else {
            // Upstream PR #1190: clamp to the buffer end at the last visual
            // line instead of doing nothing.
            let end = self.edit_buffer.buffer().len_chars();
            self.edit_buffer.set_cursor_by_offset_raw(end);
            return;
        };

        if has_selection {
            self.edit_buffer.set_cursor_by_offset_raw(target_offset);
        } else {
            self.edit_buffer
                .set_cursor_vertical_offset(target_offset, Some(cursor.offset));
        }
        self.edit_buffer.set_vertical_goal(visual_col);
    }
}

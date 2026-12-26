use super::{EditorView, OptimizedBuffer, TextBufferView, VirtualLine, WrapMode};

impl EditorView {
    /// Find the character offset of the grapheme covering a visual column.
    ///
    /// A click and a vertical move both name the grapheme they land on:
    /// the second column of a wide (CJK) grapheme, or any column of an
    /// expanded tab, resolves to that grapheme's start rather than to the
    /// position after it.
    pub(super) fn offset_at_cell_in_vline(&self, vline: &VirtualLine, target_col: usize) -> usize {
        self.offset_at_cell_in_vline_clamped(vline, target_col, false)
    }

    /// Like [`offset_at_cell_in_vline`](Self::offset_at_cell_in_vline), but when
    /// `has_continuation` is true (the next virtual line is a soft-wrap
    /// continuation of the same logical line), a `target_col` at or past the
    /// row's width clamps to the start of the row's last grapheme instead of
    /// `byte_end`, keeping the cursor on `vline` rather than advancing onto
    /// the continuation row (upstream PR #2076).
    pub(super) fn offset_at_cell_in_vline_clamped(
        &self,
        vline: &VirtualLine,
        target_col: usize,
        has_continuation: bool,
    ) -> usize {
        let rope = self.edit_buffer.buffer().rope();
        let char_start = rope.byte_to_char(vline.byte_start);
        let char_end = rope.byte_to_char(vline.byte_end);
        let slice = rope.slice(char_start..char_end);
        let mut stack_buf = [0u8; 512];
        let line_owned: String;
        let line: &str =
            if let Some(s) = crate::text::rope::borrow_or_copy_rope_slice(slice, &mut stack_buf) {
                s
            } else {
                line_owned = slice.to_string();
                &line_owned
            };

        let method = self.edit_buffer.buffer().width_method();
        let tab_width = self.edit_buffer.buffer().tab_width().max(1) as usize;

        let mut current_col = 0usize;
        let mut char_offset = char_start;
        let mut last_grapheme_start: Option<usize> = None;

        for grapheme in crate::unicode::graphemes_with_method(line, method) {
            let g_width = if grapheme == "\t" {
                let offset = current_col % tab_width;
                tab_width - offset
            } else {
                crate::text::view::cluster_width(
                    grapheme,
                    method,
                    self.edit_buffer.buffer().control_notation(),
                )
            };

            // Zero-width clusters occupy no column, so they never cover the
            // target; skipping them keeps the offset on a visible grapheme.
            // A width override can make `g_width` any `usize`.
            let next_col = current_col.saturating_add(g_width);
            if target_col < next_col {
                return char_offset;
            }

            last_grapheme_start = Some(char_offset);
            current_col = next_col;
            char_offset += grapheme.chars().count();
        }

        if has_continuation && let Some(last_start) = last_grapheme_start {
            return last_start;
        }

        // Past the last grapheme: the end of the line, before any newline.
        char_offset.min(char_end)
    }

    /// Calculate the visual column of a character offset within a virtual line.
    pub(super) fn visual_col_in_vline(&self, vline: &VirtualLine, char_offset: usize) -> usize {
        let rope = self.edit_buffer.buffer().rope();
        let char_start = rope.byte_to_char(vline.byte_start);
        let char_end = rope.byte_to_char(vline.byte_end).min(char_offset);
        let slice = rope.slice(char_start..char_end);
        let mut stack_buf = [0u8; 512];
        let line_owned: String;
        let line: &str =
            if let Some(s) = crate::text::rope::borrow_or_copy_rope_slice(slice, &mut stack_buf) {
                s
            } else {
                line_owned = slice.to_string();
                &line_owned
            };

        let method = self.edit_buffer.buffer().width_method();
        let tab_width = self.edit_buffer.buffer().tab_width().max(1) as usize;

        let mut width = 0usize;
        for grapheme in crate::unicode::graphemes_with_method(line, method) {
            // A width override can make a grapheme any `usize` wide.
            let grapheme_width = if grapheme == "\t" {
                tab_width - width % tab_width
            } else {
                crate::text::view::cluster_width(
                    grapheme,
                    method,
                    self.edit_buffer.buffer().control_notation(),
                )
            };
            width = width.saturating_add(grapheme_width);
        }

        width
    }

    /// Render to output buffer.
    pub fn render_to(
        &mut self,
        output: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) {
        self.edit_buffer
            .highlighted_buffer_mut()
            .update_highlighting();
        let (x, y, width, height) = if let Some(viewport) = self.viewport {
            (viewport.x, viewport.y, viewport.width, viewport.height)
        } else {
            (x, y, width, height)
        };
        self.settle_deferred_scroll(width, height);

        let gutter_width = self.gutter_width();
        let text_x = x + gutter_width;
        let text_width = width.saturating_sub(gutter_width);

        // Render line numbers if enabled
        if self.line_numbers {
            self.render_line_numbers(output, x, y, gutter_width, height);
        }

        // Create a view and render text. The layout cache comes from the
        // previous frame and goes back afterwards, so an unchanged document
        // is laid out once, not once per frame.
        let mut view = self
            .text_view(text_width, height)
            .scroll(self.scroll_x.get(), self.scroll_y.get())
            .with_line_cache(std::mem::take(&mut *self.line_cache.borrow_mut()));
        if let Some((ch, color)) = self.tab_indicator {
            view = view.tab_indicator(ch, color);
        }

        if let Some(sel) = self.selection {
            view.set_selection(sel.start, sel.end, sel.style);
        }
        if let Some(local) = self.local_selection {
            view.set_local_selection(
                local.anchor_x,
                local.anchor_y,
                local.focus_x,
                local.focus_y,
                local.style,
            );
        }

        view.render_to(output, text_x as i32, y as i32);

        // Render cursor
        self.render_cursor(output, &view, text_x, y, text_width, height);
        *self.line_cache.borrow_mut() = view.take_line_cache();
    }

    pub(super) fn render_line_numbers(
        &self,
        output: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) {
        let start_line = self.scroll_y.get() as usize;
        let end_line = (start_line + height as usize).min(self.edit_buffer.buffer().len_lines());
        let cursor_row = self.edit_buffer.cursor().row;

        let col_width = width as usize;
        let num_width = col_width.saturating_sub(1);
        for (offset, line_num) in (start_line..end_line).enumerate() {
            let display_num = line_num + 1;
            let style = if line_num == cursor_row {
                self.line_number_style.with_bold()
            } else {
                self.line_number_style
            };

            if col_width <= 32 {
                let mut buf = [b' '; 32];
                let mut digits = [0u8; 20];
                let mut n = display_num;
                let mut digit_len = 0usize;
                loop {
                    digits[digit_len] = b'0' + (n % 10) as u8;
                    n /= 10;
                    digit_len += 1;
                    if n == 0 {
                        break;
                    }
                }
                let out_len = digit_len.max(num_width) + 1;
                if out_len <= buf.len() {
                    let digit_start = out_len - 1 - digit_len;
                    for i in 0..digit_len {
                        buf[digit_start + i] = digits[digit_len - 1 - i];
                    }
                    if let Ok(s) = std::str::from_utf8(&buf[..out_len]) {
                        output.draw_text(x, y + offset as u32, s, style);
                        continue;
                    }
                }
            }
            let s = format!("{display_num:>num_width$} ");
            output.draw_text(x, y + offset as u32, &s, style);
        }
    }

    pub(super) fn render_cursor(
        &self,
        output: &mut OptimizedBuffer,
        view: &TextBufferView<'_>,
        text_x: u32,
        text_y: u32,
        width: u32,
        height: u32,
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let cursor = self.edit_buffer.cursor();
        // Width-aware in both wrap modes.
        let (visual_row, visual_col) = view.visual_position_for_offset(cursor.offset);

        let scroll_y = self.scroll_y.get();
        if visual_row < scroll_y {
            return;
        }

        let visible_row = visual_row - scroll_y;
        if visible_row >= height {
            return;
        }
        let visible_col = if self.wrap_mode == WrapMode::None {
            let scroll_x = self.scroll_x.get();
            if visual_col < scroll_x {
                return;
            }
            let col = visual_col - scroll_x;
            if col >= width {
                return;
            }
            col
        } else {
            // Upstream PR #2306: a full wrapped row leaves visual_col == width;
            // clamp inside the row so the painted caret stays inside the viewport
            // instead of spilling onto an adjacent border or sibling cell.
            visual_col.min(width.saturating_sub(1))
        };

        let cursor_x = text_x.saturating_add(visible_col);
        let cursor_y = text_y.saturating_add(visible_row);

        if let Some(cell) = output.get_mut(cursor_x, cursor_y) {
            cell.apply_style(self.cursor_style);
        }
    }
}

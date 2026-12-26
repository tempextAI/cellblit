//! Rendering implementation for [`SelectRenderable`].

use super::SelectRenderable;
use super::options::SelectOption;
use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::color::Rgba;
use crate::retained::ascii_font::{RenderFontOptions, render_font_to_frame_buffer};
use crate::retained::base::{Renderable, RenderableState, rect_from_box};
use crate::style::Style;

impl Renderable for SelectRenderable {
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

    /// Recompute the visible count from the new height, then the scroll
    /// offset (:332-336).
    fn on_resize(&mut self, _width: Option<u32>, height: Option<u32>) {
        self.update_visible_items(height.unwrap_or(0));
        self.mark_dirty();
    }

    /// Draw the list inside the node rectangle (:171-248), at the node's
    /// opacity.
    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let opacity = self.state.opacity;
        if opacity < 1.0 {
            buffer.push_opacity(opacity);
        }
        let width = self.state.width.unwrap_or(0);
        let height = self.state.height.unwrap_or(0);
        buffer.push_scissor(ClipRect::new(
            self.state.left,
            self.state.top,
            width,
            height,
        ));
        self.draw(buffer, width, height);
        buffer.pop_scissor();
        if opacity < 1.0 {
            buffer.pop_opacity();
        }
    }

    /// `render` applies the opacity itself, so the render commands push none
    /// and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }

    /// Store the flag like the base method; a change while focused also
    /// blurs the node, as upstream's `visible` setter does
    /// (`Renderable.ts:346-366`).
    fn set_visible(&mut self, v: bool) {
        self.store_visible(v);
    }
}

impl SelectRenderable {
    /// Fill the node with the background, then draw each visible entry and
    /// the scroll indicator (:173-230). The background is the focused one
    /// while focused (:174).
    fn draw(&self, buffer: &mut OptimizedBuffer, width: u32, height: u32) {
        let left = i64::from(self.state.left);
        let top = i64::from(self.state.top);
        let background = if self.focused {
            self.focused_background_color
        } else {
            self.background_color
        };
        fill(buffer, left, top, width, height, background);
        if self.options.is_empty() {
            return;
        }
        let lines = self.lines_per_item.max(1);
        let end = self
            .scroll_offset
            .saturating_add(self.max_visible_items)
            .min(self.options.len());
        for (row, index) in (0_u64..).zip(self.scroll_offset..end) {
            let item_y = row.saturating_mul(u64::from(lines));
            if item_y.saturating_add(u64::from(lines) - 1) >= u64::from(height) {
                break;
            }
            let (Ok(item_y), Some(option)) = (u32::try_from(item_y), self.options.get(index))
            else {
                break;
            };
            self.draw_entry(
                buffer,
                option,
                index == self.selected_index,
                item_y,
                width,
                height,
            );
        }
        if self.show_scroll_indicator && self.options.len() > self.max_visible_items {
            self.draw_scroll_indicator(buffer, width, height);
        }
    }

    /// Draw one entry whose first row is `item_y` rows below the node top
    /// (:193-225).
    fn draw_entry(
        &self,
        buffer: &mut OptimizedBuffer,
        option: &SelectOption,
        selected: bool,
        item_y: u32,
        width: u32,
        height: u32,
    ) {
        let left = i64::from(self.state.left);
        let y = i64::from(self.state.top) + i64::from(item_y);
        let name_rows = self.name_rows();
        if selected {
            let rows = name_rows.saturating_add(u32::from(self.show_description));
            fill(buffer, left, y, width, rows, self.selected_background_color);
        }
        let (indicator, indicator_width) = match (self.show_selection_indicator, selected) {
            (false, _) => ("", 0),
            (true, true) => ("\u{25b6} ", 2),
            (true, false) => ("  ", 2),
        };
        let name_color = if selected {
            self.selected_text_color
        } else if self.focused {
            self.focused_text_color
        } else {
            self.text_color
        };
        if let Some(font) = self.font {
            if self.show_selection_indicator && selected {
                draw_plain_text(buffer, left + 1, y, indicator, name_color);
            }
            if let (Ok(font_x), Ok(font_y)) =
                (i32::try_from(left + 1 + indicator_width), i32::try_from(y))
            {
                let colors = [name_color];
                let font_options = RenderFontOptions::new(&option.name)
                    .with_position(font_x, font_y)
                    .with_color(&colors)
                    .with_background_color(Rgba::TRANSPARENT)
                    .with_font(font);
                render_font_to_frame_buffer(buffer, &font_options);
            }
        } else {
            let name = format!("{indicator}{}", option.name);
            draw_plain_text(buffer, left + 1, y, &name, name_color);
        }
        if self.show_description && item_y.saturating_add(name_rows) < height {
            let color = if selected {
                self.selected_description_color
            } else {
                self.description_color
            };
            let x = left + 1 + indicator_width;
            draw_plain_text(
                buffer,
                x,
                y + i64::from(name_rows),
                &option.description,
                color,
            );
        }
    }

    /// Draw `█` in the last column at `1 + floor(offset / max_offset *
    /// max(1, height - 2))` rows below the node top (:234-247). Integer
    /// arithmetic gives the same floor.
    fn draw_scroll_indicator(&self, buffer: &mut OptimizedBuffer, width: u32, height: u32) {
        let max_offset = self.options.len().saturating_sub(self.max_visible_items);
        if width == 0 || max_offset == 0 {
            return;
        }
        let track = u64::from(height.saturating_sub(2).max(1));
        let offset = u64::try_from(self.scroll_offset).unwrap_or(u64::MAX);
        let max_offset = u64::try_from(max_offset).unwrap_or(u64::MAX);
        let step = offset.saturating_mul(track) / max_offset;
        let y = i64::from(self.state.top) + 1 + i64::try_from(step).unwrap_or(i64::MAX);
        let x = i64::from(self.state.left) + i64::from(width) - 1;
        draw_plain_text(buffer, x, y, "\u{2588}", SCROLL_INDICATOR_COLOR);
    }
}

/// Upstream's scroll indicator color, `#666666` (:246).
const SCROLL_INDICATOR_COLOR: Rgba = Rgba::from_rgb_u8(102, 102, 102);

/// Fill `width` x `height` cells from (`x`, `y`), clipped at the buffer's
/// top and left edges. `fill_rect` skips a fully transparent color.
fn fill(buffer: &mut OptimizedBuffer, x: i64, y: i64, width: u32, height: u32, color: Rgba) {
    let (Ok(left), Ok(top)) = (i32::try_from(x), i32::try_from(y)) else {
        return;
    };
    if let Some(rect) = rect_from_box(left, top, width, height) {
        buffer.fill_rect(rect.x, rect.y, rect.width, rect.height, color);
    }
}

/// Draw `text` from (`x`, `y`) in `color` with no background, so each cell
/// keeps the background below it. A row above the buffer is skipped; left
/// of the buffer the leading `char`s are dropped, one cell for each.
fn draw_plain_text(buffer: &mut OptimizedBuffer, x: i64, y: i64, text: &str, color: Rgba) {
    let Ok(row) = u32::try_from(y) else {
        return;
    };
    let skip = usize::try_from(x.min(0).unsigned_abs()).unwrap_or(usize::MAX);
    let visible = text
        .char_indices()
        .nth(skip)
        .map_or("", |(at, _)| &text[at..]);
    let column = u32::try_from(x.max(0)).unwrap_or(u32::MAX);
    buffer.draw_text(column, row, visible, Style::fg(color));
}

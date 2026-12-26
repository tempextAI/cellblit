//! Filterable multi-select checkbox `SelectorRenderable` with live filter input.

use crate::buffer::{
    OptimizedBuffer, VerticalScrollbarState, VerticalScrollbarStyle, draw_vertical_scrollbar,
};
use crate::color::Rgba;
use crate::input::{KeyCode, KeyEvent};
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::style::Style;

/// One selectable option inside a [`SelectorRenderable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorOption {
    /// Stable option identifier.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Whether this option is currently checked.
    pub selected: bool,
    /// When `true`, checking this option clears all other options (e.g., `"all"`).
    pub exclusive: bool,
}

impl SelectorOption {
    /// Create an unchecked, non-exclusive option.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            exclusive: false,
        }
    }

    /// Set initial selected state.
    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Mark this option as mutually exclusive with other options.
    #[must_use]
    pub const fn with_exclusive(mut self, exclusive: bool) -> Self {
        self.exclusive = exclusive;
        self
    }
}

/// Configuration options for [`SelectorRenderable`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct SelectorOptions {
    /// Shared retained geometry and visibility options.
    pub renderable: RenderableOptions,
    /// Selector heading.
    pub title: String,
    /// Ordered options.
    pub options: Vec<SelectorOption>,
    /// Placeholder text shown when the filter input is empty.
    pub filter_placeholder: String,
    /// Background color.
    pub background_color: Rgba,
    /// Normal option foreground color.
    pub text_color: Rgba,
    /// Highlighted row foreground color.
    pub cursor_color: Rgba,
    /// Highlighted row background color.
    pub cursor_background_color: Rgba,
    /// Muted/placeholder color.
    pub muted_color: Rgba,
}

impl Default for SelectorOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            title: String::new(),
            options: Vec::new(),
            filter_placeholder: "Type to filter...".to_owned(),
            background_color: Rgba::from_rgb_hex(0x161822),
            text_color: Rgba::from_rgb_hex(0xD8DEF6),
            cursor_color: Rgba::from_rgb_hex(0x7AA2F7),
            cursor_background_color: Rgba::from_rgb_hex(0x2B314A),
            muted_color: Rgba::from_rgb_hex(0x7F88AE),
        }
    }
}

impl SelectorOptions {
    /// Create selector options with a title and option list.
    #[must_use]
    pub fn new(title: impl Into<String>, options: Vec<SelectorOption>) -> Self {
        Self {
            title: title.into(),
            options,
            ..Self::default()
        }
    }
}

/// Filterable multi-select checkbox list with exclusive-item handling and inline filter bar.
#[derive(Debug)]
pub struct SelectorRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: SelectorOptions,
    filter: String,
    cursor: usize,
    scroll: usize,
}

impl SelectorRenderable {
    /// Create a new [`SelectorRenderable`].
    #[must_use]
    pub fn new(options: SelectorOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        Self {
            state,
            options,
            filter: String::new(),
            cursor: 0,
            scroll: 0,
        }
    }

    /// Return the current filter query.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Replace the filter query and clamp cursor to the filtered set.
    pub fn set_filter(&mut self, query: impl Into<String>) {
        self.filter = query.into();
        let count = self.filtered_indices().len();
        if count == 0 {
            self.cursor = 0;
            self.scroll = 0;
        } else {
            self.cursor = self.cursor.min(count - 1);
            self.scroll = self.scroll.min(self.cursor);
        }
        self.mark_dirty();
    }

    /// Return option indices matching the active filter query.
    #[must_use]
    pub fn filtered_indices(&self) -> Vec<usize> {
        let query = self.filter.to_lowercase();
        self.options
            .options
            .iter()
            .enumerate()
            .filter(|(_, opt)| {
                query.is_empty()
                    || opt.label.to_lowercase().contains(&query)
                    || opt.id.to_lowercase().contains(&query)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Return the current cursor index within [`Self::filtered_indices`].
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// Move cursor up one filtered row.
    pub fn move_up(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor -= 1;
        if self.cursor < self.scroll {
            self.scroll = self.cursor;
        }
        self.mark_dirty();
        true
    }

    /// Move cursor down one filtered row.
    pub fn move_down(&mut self) -> bool {
        let count = self.filtered_indices().len();
        if count == 0 || self.cursor + 1 >= count {
            return false;
        }
        self.cursor += 1;
        self.mark_dirty();
        true
    }

    /// Toggle the option currently under the cursor, honoring `exclusive` flags.
    pub fn toggle_current(&mut self) -> bool {
        let filtered = self.filtered_indices();
        let Some(&opt_idx) = filtered.get(self.cursor) else {
            return false;
        };
        let Some((was_selected, is_exclusive)) = self
            .options
            .options
            .get(opt_idx)
            .map(|o| (o.selected, o.exclusive))
        else {
            return false;
        };
        let next_selected = !was_selected;
        if next_selected {
            if is_exclusive {
                for (i, opt) in self.options.options.iter_mut().enumerate() {
                    opt.selected = i == opt_idx;
                }
            } else {
                for opt in &mut self.options.options {
                    if opt.exclusive {
                        opt.selected = false;
                    }
                }
                if let Some(target) = self.options.options.get_mut(opt_idx) {
                    target.selected = true;
                }
            }
        } else if let Some(target) = self.options.options.get_mut(opt_idx) {
            target.selected = false;
        }
        self.mark_dirty();
        true
    }

    /// Return IDs of all currently checked options in original order.
    #[must_use]
    pub fn selected_ids(&self) -> Vec<&str> {
        self.options
            .options
            .iter()
            .filter(|o| o.selected)
            .map(|o| o.id.as_str())
            .collect()
    }

    /// Handle keyboard input (`Up`/`Down`, `Space`, filter chars, `Backspace`, `Esc`).
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Up => self.move_up(),
            KeyCode::Down => self.move_down(),
            KeyCode::Char(' ') => self.toggle_current(),
            KeyCode::Backspace => {
                if self.filter.pop().is_some() {
                    let q = self.filter.clone();
                    self.set_filter(q);
                    true
                } else {
                    false
                }
            }
            KeyCode::Esc => {
                if self.filter.is_empty() {
                    false
                } else {
                    self.set_filter("");
                    true
                }
            }
            KeyCode::Char(c) if !c.is_control() => {
                let mut next = self.filter.clone();
                next.push(c);
                self.set_filter(next);
                true
            }
            _ => false,
        }
    }

    /// Render the selector inside `area`.
    pub fn render_at(&self, buffer: &mut OptimizedBuffer, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        buffer.fill_rect(
            area.x,
            area.y,
            area.width,
            area.height,
            self.options.background_color,
        );

        // Row 0: filter input bar.
        let filter_text = if self.filter.is_empty() {
            format!("/ {}", self.options.filter_placeholder)
        } else {
            format!("/ {}", self.filter)
        };
        let filter_fg = if self.filter.is_empty() {
            self.options.muted_color
        } else {
            self.options.text_color
        };
        let clipped_filter: String = filter_text.chars().take(area.width as usize).collect();
        buffer.draw_text(
            area.x,
            area.y,
            &clipped_filter,
            Style::fg(filter_fg).with_bg(self.options.background_color),
        );

        if area.height < 2 {
            return;
        }

        let list_y = area.y.saturating_add(1);
        let list_h = area.height.saturating_sub(1);
        let filtered = self.filtered_indices();

        if filtered.is_empty() {
            let msg: String = "No matching items"
                .chars()
                .take(area.width as usize)
                .collect();
            buffer.draw_text(
                area.x,
                list_y,
                &msg,
                Style::fg(self.options.muted_color).with_bg(self.options.background_color),
            );
            return;
        }

        let viewport_rows = list_h as usize;
        let scroll = if self.cursor >= self.scroll.saturating_add(viewport_rows) {
            self.cursor + 1 - viewport_rows
        } else {
            self.scroll.min(self.cursor)
        };

        let needs_scrollbar = filtered.len() > viewport_rows && area.width > 2;
        let row_w = if needs_scrollbar {
            area.width.saturating_sub(1)
        } else {
            area.width
        };

        for (vis_idx, &opt_idx) in filtered.iter().skip(scroll).take(viewport_rows).enumerate() {
            let Some(opt) = self.options.options.get(opt_idx) else {
                continue;
            };
            let row_y = list_y.saturating_add(u32::try_from(vis_idx).unwrap_or(u32::MAX));
            let is_cursor = scroll + vis_idx == self.cursor;
            let bg = if is_cursor {
                self.options.cursor_background_color
            } else {
                self.options.background_color
            };
            let fg = if is_cursor {
                self.options.cursor_color
            } else {
                self.options.text_color
            };
            buffer.fill_rect(area.x, row_y, row_w, 1, bg);
            let mark = if opt.selected { "[x]" } else { "[ ]" };
            let text = format!("{mark} {}", opt.label);
            let clipped: String = text.chars().take(row_w as usize).collect();
            let style = if is_cursor {
                Style::fg(fg).with_bg(bg).with_bold()
            } else {
                Style::fg(fg).with_bg(bg)
            };
            buffer.draw_text(area.x, row_y, &clipped, style);
        }

        if needs_scrollbar {
            let _drawn = draw_vertical_scrollbar(
                buffer,
                area.x.saturating_add(area.width).saturating_sub(1),
                list_y,
                list_h,
                VerticalScrollbarState::new(filtered.len(), viewport_rows, scroll),
                &VerticalScrollbarStyle::default(),
            );
        }
    }
}

impl Renderable for SelectorRenderable {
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

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.state.left < 0 || self.state.top < 0 {
            return;
        }
        let rect = Rect::new(
            self.state.left as u32,
            self.state.top as u32,
            self.state.width.unwrap_or(0),
            self.state.height.unwrap_or(0),
        );
        self.render_at(buffer, rect);
    }
}

//! Two-pane `SideRailRenderable` pairing a fixed-width selectable navigation rail
//! with a scrollable body region.

use std::fmt;

use unicode_width::UnicodeWidthStr;

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::input::{KeyCode, KeyEvent};
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
    render_children,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType, ScrollDirection};
use crate::style::Style;
use crate::terminal::MouseButton;

/// One navigation entry in the left rail of a [`SideRailRenderable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideRailItem {
    /// Stable identifier for this rail entry.
    pub id: String,
    /// Display label rendered in the left rail.
    pub label: String,
    /// Optional right-aligned badge (for example, a count or short tag).
    pub badge: Option<String>,
}

impl SideRailItem {
    /// Create a rail item with no badge.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            badge: None,
        }
    }

    /// Attach a right-aligned badge to this rail item.
    #[must_use]
    pub fn with_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }
}

/// Hit-test result for [`SideRailRenderable::hit_test`] and [`SideRailRenderable::handle_click`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SideRailHit {
    /// Clicked the rail item at the given zero-based index.
    Item(usize),
    /// Clicked inside the right body region.
    Body,
}

/// Callback invoked when the selected rail item changes.
pub type SideRailSelectCallback = Box<dyn FnMut(usize, &SideRailItem)>;

/// Configuration options for [`SideRailRenderable`].
#[non_exhaustive]
pub struct SideRailOptions {
    /// Shared retained geometry, visibility, and z-index options.
    pub renderable: RenderableOptions,
    /// Fixed width of the left navigation rail in cells.
    pub rail_width: u32,
    /// Ordered navigation items shown in the left rail.
    pub items: Vec<SideRailItem>,
    /// Initial selected rail item index.
    pub selected: usize,
    /// Total logical line count inside the scrollable body region.
    pub content_lines: usize,
    /// Whether to draw a 1-column `│` vertical divider between the rail and the body.
    pub show_divider: bool,
    /// Left rail background color.
    pub rail_background_color: Rgba,
    /// Body pane background color.
    pub body_background_color: Rgba,
    /// Vertical divider foreground color.
    pub divider_color: Rgba,
    /// Unselected rail item foreground color.
    pub item_color: Rgba,
    /// Selected rail item foreground color.
    pub selected_item_color: Rgba,
    /// Selected rail item background color.
    pub selected_background_color: Rgba,
    /// Badge foreground color.
    pub badge_color: Rgba,
    /// Callback invoked when the selected rail item changes.
    pub on_select: Option<SideRailSelectCallback>,
}

impl Default for SideRailOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            rail_width: 16,
            items: Vec::new(),
            selected: 0,
            content_lines: 0,
            show_divider: true,
            rail_background_color: Rgba::from_rgb_hex(0x1E2233),
            body_background_color: Rgba::TRANSPARENT,
            divider_color: Rgba::from_rgb_hex(0x3B4261),
            item_color: Rgba::from_rgb_hex(0x7F88AE),
            selected_item_color: Rgba::from_rgb_hex(0x7AA2F7),
            selected_background_color: Rgba::from_rgb_hex(0x2B314A),
            badge_color: Rgba::from_rgb_hex(0x7F88AE),
            on_select: None,
        }
    }
}

impl SideRailOptions {
    /// Create side-rail options for a list of items.
    #[must_use]
    pub fn new(items: Vec<SideRailItem>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }

    /// Set shared renderable options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the fixed width of the left rail.
    #[must_use]
    pub fn with_rail_width(mut self, width: u32) -> Self {
        self.rail_width = width;
        self
    }

    /// Set the initial selected rail item index.
    #[must_use]
    pub fn with_selected(mut self, selected: usize) -> Self {
        self.selected = selected;
        self
    }

    /// Set the total scrollable content line count in the body region.
    #[must_use]
    pub fn with_content_lines(mut self, lines: usize) -> Self {
        self.content_lines = lines;
        self
    }

    /// Set whether to draw a vertical divider between rail and body.
    #[must_use]
    pub fn with_show_divider(mut self, show: bool) -> Self {
        self.show_divider = show;
        self
    }

    /// Set the selection change callback.
    #[must_use]
    pub fn with_on_select(mut self, cb: impl FnMut(usize, &SideRailItem) + 'static) -> Self {
        self.on_select = Some(Box::new(cb));
        self
    }
}

impl fmt::Debug for SideRailOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SideRailOptions")
            .field("renderable", &self.renderable)
            .field("rail_width", &self.rail_width)
            .field("items", &self.items)
            .field("selected", &self.selected)
            .field("content_lines", &self.content_lines)
            .field("show_divider", &self.show_divider)
            .finish_non_exhaustive()
    }
}

/// Two-pane split container with a selectable left navigation rail and a scrollable body region.
pub struct SideRailRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: SideRailOptions,
    scroll_offset: usize,
}

impl fmt::Debug for SideRailRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SideRailRenderable")
            .field("state", &self.state)
            .field("selected", &self.options.selected)
            .field("scroll_offset", &self.scroll_offset)
            .finish_non_exhaustive()
    }
}

impl SideRailRenderable {
    /// Create a new [`SideRailRenderable`].
    #[must_use]
    pub fn new(mut options: SideRailOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        if options.items.is_empty() {
            options.selected = 0;
        } else if options.selected >= options.items.len() {
            options.selected = options.items.len() - 1;
        }
        Self {
            state,
            options,
            scroll_offset: 0,
        }
    }

    /// Return the currently selected rail index.
    #[must_use]
    pub const fn selected_index(&self) -> usize {
        self.options.selected
    }

    /// Return the currently selected rail item, if any.
    #[must_use]
    pub fn selected_item(&self) -> Option<&SideRailItem> {
        self.options.items.get(self.options.selected)
    }

    /// Return all rail items.
    #[must_use]
    pub fn items(&self) -> &[SideRailItem] {
        &self.options.items
    }

    /// Select a rail item by index. Returns `false` if out of bounds.
    pub fn set_selected(&mut self, index: usize) -> bool {
        if index >= self.options.items.len() {
            return false;
        }
        self.options.selected = index;
        self.mark_dirty();
        if let (Some(cb), Some(item)) = (
            self.options.on_select.as_mut(),
            self.options.items.get(index),
        ) {
            cb(index, item);
        }
        true
    }

    /// Move selection up by one item. Returns `false` if already at the top or empty.
    pub fn move_up(&mut self) -> bool {
        if self.options.items.is_empty() || self.options.selected == 0 {
            return false;
        }
        self.set_selected(self.options.selected - 1)
    }

    /// Move selection down by one item. Returns `false` if already at the bottom or empty.
    pub fn move_down(&mut self) -> bool {
        if self.options.items.is_empty() || self.options.selected + 1 >= self.options.items.len() {
            return false;
        }
        self.set_selected(self.options.selected + 1)
    }

    /// Compute the body region rectangle `(x, y, width, height)` in screen coordinates.
    #[must_use]
    pub fn body_rect(&self) -> (u32, u32, u32, u32) {
        let Some((x, y, w, h)) = self.outer_rect() else {
            return (0, 0, 0, 0);
        };
        let rail_w = self.options.rail_width.min(w);
        let div_w = u32::from(self.options.show_divider && w > rail_w);
        let body_x = x.saturating_add(rail_w).saturating_add(div_w);
        let body_w = w.saturating_sub(rail_w).saturating_sub(div_w);
        (body_x, y, body_w, h)
    }

    /// Return the current vertical scroll offset of the body region.
    #[must_use]
    pub const fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// Return the maximum valid vertical scroll offset for the current height and `content_lines`.
    #[must_use]
    pub fn max_scroll_offset(&self) -> usize {
        let viewport_h = self.state.height.unwrap_or(0) as usize;
        self.options.content_lines.saturating_sub(viewport_h)
    }

    /// Update the total logical line count of the body region and clamp `scroll_offset`.
    pub fn set_content_lines(&mut self, lines: usize) {
        self.options.content_lines = lines;
        let max_off = self.max_scroll_offset();
        if self.scroll_offset > max_off {
            self.scroll_offset = max_off;
        }
        self.mark_dirty();
    }

    /// Scroll the body vertically by `delta` lines, clamped to `0..=max_scroll_offset()`.
    pub fn scroll_body_by(&mut self, delta: isize) -> usize {
        let max_off = self.max_scroll_offset();
        let next = if delta >= 0 {
            self.scroll_offset
                .saturating_add(delta as usize)
                .min(max_off)
        } else {
            self.scroll_offset.saturating_sub(delta.unsigned_abs())
        };
        if next != self.scroll_offset {
            self.scroll_offset = next;
            self.mark_dirty();
        }
        self.scroll_offset
    }

    /// Hit-test a cell coordinate against the rail items and body pane.
    #[must_use]
    pub fn hit_test(&self, col: u32, row: u32) -> Option<SideRailHit> {
        let (x, y, w, h) = self.outer_rect()?;
        if col < x || row < y || col >= x.saturating_add(w) || row >= y.saturating_add(h) {
            return None;
        }
        let rail_w = self.options.rail_width.min(w);
        if col < x.saturating_add(rail_w) {
            let idx = (row - y) as usize;
            if idx < self.options.items.len() {
                return Some(SideRailHit::Item(idx));
            }
            return None;
        }
        let (body_x, _, body_w, _) = self.body_rect();
        if col >= body_x && col < body_x.saturating_add(body_w) {
            return Some(SideRailHit::Body);
        }
        None
    }

    /// Handle a left click at `(col, row)`, selecting a rail item if hit.
    pub fn handle_click(&mut self, col: u32, row: u32) -> Option<SideRailHit> {
        let hit = self.hit_test(col, row)?;
        if let SideRailHit::Item(index) = hit
            && !self.set_selected(index)
        {
            return None;
        }
        Some(hit)
    }

    /// Handle keyboard navigation (`Up`/`Down`/`k`/`j` for rail, `PageUp`/`PageDown` for body scroll).
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        let page_step = isize::try_from(self.state.height.unwrap_or(1).max(1)).unwrap_or(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_up(),
            KeyCode::Down | KeyCode::Char('j') => self.move_down(),
            KeyCode::PageDown => {
                let before = self.scroll_offset;
                self.scroll_body_by(page_step) != before
            }
            KeyCode::PageUp => {
                let before = self.scroll_offset;
                self.scroll_body_by(-page_step) != before
            }
            _ => false,
        }
    }

    fn outer_rect(&self) -> Option<(u32, u32, u32, u32)> {
        if self.state.left < 0 || self.state.top < 0 {
            return None;
        }
        let w = self.state.width.unwrap_or(0);
        let h = self.state.height.unwrap_or(0);
        if w == 0 || h == 0 {
            return None;
        }
        Some((self.state.left as u32, self.state.top as u32, w, h))
    }
}

impl Renderable for SideRailRenderable {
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

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        match event.kind {
            RenderableMouseEventType::Down if event.button == MouseButton::Left => {
                if self.handle_click(event.x, event.y).is_some() {
                    event.stop_propagation();
                    event.prevent_default();
                    ctx.request_render();
                }
            }
            RenderableMouseEventType::Scroll => {
                if self.hit_test(event.x, event.y) == Some(SideRailHit::Body)
                    && let Some(scroll) = event.scroll
                {
                    let step = isize::try_from(scroll.delta.max(1)).unwrap_or(1);
                    let delta = match scroll.direction {
                        ScrollDirection::Down => step,
                        ScrollDirection::Up => -step,
                        ScrollDirection::Left | ScrollDirection::Right => 0,
                    };
                    if delta != 0 {
                        let before = self.scroll_offset;
                        if self.scroll_body_by(delta) != before {
                            event.stop_propagation();
                            event.prevent_default();
                            ctx.request_render();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        let Some((x, y, w, h)) = self.outer_rect() else {
            return;
        };
        if x >= buffer.width() || y >= buffer.height() {
            return;
        }
        let draw_w = w.min(buffer.width().saturating_sub(x));
        let draw_h = h.min(buffer.height().saturating_sub(y));
        let rail_w = self.options.rail_width.min(draw_w);

        if self.options.rail_background_color.a > 0.0 && rail_w > 0 {
            buffer.fill_rect(x, y, rail_w, draw_h, self.options.rail_background_color);
        }

        for (idx, item) in self.options.items.iter().enumerate() {
            let row_offset = u32::try_from(idx).unwrap_or(u32::MAX);
            if row_offset >= draw_h {
                break;
            }
            let row_y = y.saturating_add(row_offset);
            let selected = idx == self.options.selected;
            let row_bg = if selected {
                self.options.selected_background_color
            } else {
                self.options.rail_background_color
            };
            if row_bg.a > 0.0 && rail_w > 0 {
                buffer.fill_rect(x, row_y, rail_w, 1, row_bg);
            }
            let prefix = if selected { "▸ " } else { "  " };
            let fg = if selected {
                self.options.selected_item_color
            } else {
                self.options.item_color
            };
            let style = if selected {
                Style::fg(fg).with_bg(row_bg).with_bold()
            } else {
                Style::fg(fg).with_bg(row_bg)
            };

            let badge_w = item.badge.as_deref().map_or(0, |b| {
                u32::try_from(UnicodeWidthStr::width(b))
                    .unwrap_or(0)
                    .saturating_add(1)
            });
            let label_budget = rail_w.saturating_sub(2).saturating_sub(badge_w) as usize;
            let clipped_label: String = item.label.chars().take(label_budget).collect();
            let line = format!("{prefix}{clipped_label}");
            buffer.draw_text(x, row_y, &line, style);

            if let Some(badge) = item.badge.as_deref()
                && !badge.is_empty()
                && badge_w < rail_w
            {
                let bw = u32::try_from(UnicodeWidthStr::width(badge)).unwrap_or(0);
                let badge_x = x
                    .saturating_add(rail_w)
                    .saturating_sub(bw)
                    .saturating_sub(1);
                buffer.draw_text(
                    badge_x,
                    row_y,
                    badge,
                    Style::fg(self.options.badge_color).with_bg(row_bg),
                );
            }
        }

        if self.options.show_divider && draw_w > rail_w {
            let div_x = x.saturating_add(rail_w);
            let div_style =
                Style::fg(self.options.divider_color).with_bg(self.options.body_background_color);
            for row in 0..draw_h {
                buffer.set(div_x, y.saturating_add(row), Cell::new('│', div_style));
            }
        }

        let (body_x, body_y, body_w, body_h) = self.body_rect();
        if self.options.body_background_color.a > 0.0
            && body_w > 0
            && body_h > 0
            && body_x < buffer.width()
            && body_y < buffer.height()
        {
            let bw = body_w.min(buffer.width().saturating_sub(body_x));
            let bh = body_h.min(buffer.height().saturating_sub(body_y));
            buffer.fill_rect(body_x, body_y, bw, bh, self.options.body_background_color);
        }

        render_children(&self.state.children, buffer, delta_time);
    }
}

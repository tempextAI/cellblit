//! Centered modal `PopupRenderable` overlay with background clear and top-border tab strip.

use unicode_width::UnicodeWidthStr;

use crate::buffer::{BoxStyle, OptimizedBuffer};
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::style::Style;

/// Configuration options for [`PopupRenderable`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct PopupOptions {
    /// Shared retained geometry and visibility options.
    pub renderable: RenderableOptions,
    /// Title rendered along the top-left border.
    pub title: String,
    /// Optional tab labels rendered right-aligned on the top border.
    pub tabs: Vec<String>,
    /// Active tab index when `tabs` is non-empty.
    pub active_tab: usize,
    /// Desired outer width (clamped to viewport).
    pub max_width: u32,
    /// Desired outer height (clamped to viewport).
    pub max_height: u32,
    /// Border drawing style.
    pub border_style: BoxStyle,
    /// Opaque background fill color that clears occluded content beneath the popup.
    pub background_color: Rgba,
    /// Border foreground color.
    pub border_color: Rgba,
    /// Title foreground color.
    pub title_color: Rgba,
    /// Inactive tab foreground color.
    pub tab_color: Rgba,
    /// Active tab foreground color.
    pub active_tab_color: Rgba,
    /// Active tab background color.
    pub active_tab_background_color: Rgba,
}

impl Default for PopupOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            title: String::new(),
            tabs: Vec::new(),
            active_tab: 0,
            max_width: 60,
            max_height: 16,
            border_style: BoxStyle::single(Style::fg(Rgba::from_rgb_hex(0x3B4261))),
            background_color: Rgba::from_rgb_hex(0x161822),
            border_color: Rgba::from_rgb_hex(0x3B4261),
            title_color: Rgba::from_rgb_hex(0x7AA2F7),
            tab_color: Rgba::from_rgb_hex(0x7F88AE),
            active_tab_color: Rgba::from_rgb_hex(0x161822),
            active_tab_background_color: Rgba::from_rgb_hex(0x7AA2F7),
        }
    }
}

impl PopupOptions {
    /// Create popup options with a title and outer dimensions.
    #[must_use]
    pub fn new(title: impl Into<String>, max_width: u32, max_height: u32) -> Self {
        Self {
            title: title.into(),
            max_width,
            max_height,
            ..Self::default()
        }
    }

    /// Set top-border tabs.
    #[must_use]
    pub fn with_tabs(mut self, tabs: Vec<String>) -> Self {
        self.tabs = tabs;
        self
    }

    /// Set active tab index.
    #[must_use]
    pub fn with_active_tab(mut self, idx: usize) -> Self {
        self.active_tab = idx;
        self
    }
}

/// Centered modal overlay clearing occluded cells, drawing a bordered frame, title, and top-border tabs.
#[derive(Debug)]
pub struct PopupRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: PopupOptions,
}

impl PopupRenderable {
    /// Create a new [`PopupRenderable`].
    #[must_use]
    pub fn new(mut options: PopupOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        if options.tabs.is_empty() {
            options.active_tab = 0;
        } else if options.active_tab >= options.tabs.len() {
            options.active_tab = options.tabs.len() - 1;
        }
        Self { state, options }
    }

    /// Compute a centered rectangle clamped inside `viewport`.
    #[must_use]
    pub fn centered_rect(viewport: Rect, width: u32, height: u32) -> Rect {
        let w = width.min(viewport.width);
        let h = height.min(viewport.height);
        let x = viewport
            .x
            .saturating_add(viewport.width.saturating_sub(w) / 2);
        let y = viewport
            .y
            .saturating_add(viewport.height.saturating_sub(h) / 2);
        Rect::new(x, y, w, h)
    }

    /// Return the 1-cell inset inner content area of a popup rectangle.
    #[must_use]
    pub fn inner_rect(popup: Rect) -> Rect {
        if popup.width < 2 || popup.height < 2 {
            return Rect::new(popup.x, popup.y, 0, 0);
        }
        Rect::new(
            popup.x.saturating_add(1),
            popup.y.saturating_add(1),
            popup.width.saturating_sub(2),
            popup.height.saturating_sub(2),
        )
    }

    /// Return the active top-border tab index.
    #[must_use]
    pub const fn active_tab(&self) -> usize {
        self.options.active_tab
    }

    /// Set the active tab index. Returns `false` if out of bounds.
    pub fn set_active_tab(&mut self, idx: usize) -> bool {
        if idx >= self.options.tabs.len() {
            return false;
        }
        self.options.active_tab = idx;
        self.mark_dirty();
        true
    }

    /// Advance to the next tab (wrapping). Returns `false` if no tabs exist.
    pub fn next_tab(&mut self) -> bool {
        if self.options.tabs.is_empty() {
            return false;
        }
        let next = (self.options.active_tab + 1) % self.options.tabs.len();
        self.set_active_tab(next)
    }

    /// Move to the previous tab (wrapping). Returns `false` if no tabs exist.
    pub fn prev_tab(&mut self) -> bool {
        if self.options.tabs.is_empty() {
            return false;
        }
        let len = self.options.tabs.len();
        let prev = (self.options.active_tab + len - 1) % len;
        self.set_active_tab(prev)
    }

    /// Render the modal centered inside `viewport` and return its inner content [`Rect`].
    pub fn render_in(&self, buffer: &mut OptimizedBuffer, viewport: Rect) -> Rect {
        let popup = Self::centered_rect(viewport, self.options.max_width, self.options.max_height);
        if popup.width < 2 || popup.height < 2 {
            return Rect::new(popup.x, popup.y, 0, 0);
        }

        // Clear all occluded cells beneath the popup.
        buffer.fill_rect(
            popup.x,
            popup.y,
            popup.width,
            popup.height,
            self.options.background_color,
        );

        let mut border = self.options.border_style.clone();
        border.style = Style::fg(self.options.border_color).with_bg(self.options.background_color);
        buffer.draw_box(popup.x, popup.y, popup.width, popup.height, border);

        // Draw top-left title.
        let title_right = if !self.options.title.is_empty() && popup.width > 4 {
            let formatted = format!(" {} ", self.options.title);
            let max_title = popup.width.saturating_sub(3) as usize;
            let clipped: String = formatted.chars().take(max_title).collect();
            let cw = u32::try_from(UnicodeWidthStr::width(clipped.as_str())).unwrap_or(0);
            buffer.draw_text(
                popup.x.saturating_add(2),
                popup.y,
                &clipped,
                Style::fg(self.options.title_color)
                    .with_bg(self.options.background_color)
                    .with_bold(),
            );
            popup.x.saturating_add(2).saturating_add(cw)
        } else {
            popup.x.saturating_add(1)
        };

        // Draw right-aligned top-border tabs if room remains (falling back to compact labels when tight).
        if !self.options.tabs.is_empty() {
            let right_edge = popup.x.saturating_add(popup.width).saturating_sub(2);
            let avail = right_edge.saturating_sub(title_right);
            let padded: Vec<String> = self.options.tabs.iter().map(|t| format!(" {t} ")).collect();
            let measure = |items: &[String]| -> u32 {
                items.iter().enumerate().fold(0_u32, |acc, (idx, p)| {
                    let w = u32::try_from(UnicodeWidthStr::width(p.as_str())).unwrap_or(0);
                    acc.saturating_add(w).saturating_add(u32::from(idx > 0))
                })
            };
            let padded_w = measure(&padded);
            let (chosen, total_w) = if padded_w <= avail {
                (padded, padded_w)
            } else {
                let compact_w = measure(&self.options.tabs);
                (self.options.tabs.clone(), compact_w)
            };
            if right_edge > title_right && total_w <= avail {
                let mut tx = right_edge.saturating_sub(total_w);
                for (idx, pill) in chosen.iter().enumerate() {
                    let style = if idx == self.options.active_tab {
                        Style::fg(self.options.active_tab_color)
                            .with_bg(self.options.active_tab_background_color)
                            .with_bold()
                    } else {
                        Style::fg(self.options.tab_color).with_bg(self.options.background_color)
                    };
                    buffer.draw_text(tx, popup.y, pill, style);
                    let w = u32::try_from(UnicodeWidthStr::width(pill.as_str())).unwrap_or(0);
                    tx = tx.saturating_add(w).saturating_add(1);
                }
            }
        }

        Self::inner_rect(popup)
    }
}

impl Renderable for PopupRenderable {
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
        let viewport = Rect::new(0, 0, buffer.width(), buffer.height());
        let _inner = self.render_in(buffer, viewport);
    }
}

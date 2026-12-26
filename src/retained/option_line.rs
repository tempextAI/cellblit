//! Interactive single-row `OptionLineRenderable` with inline toggle and stepper controls.

use std::fmt;

use unicode_width::UnicodeWidthStr;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::input::{KeyCode, KeyEvent};
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType};
use crate::style::Style;
use crate::terminal::MouseButton;

/// Control mode for an [`OptionLineRenderable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionLineKind {
    /// Boolean on/off toggle.
    Toggle {
        /// Current boolean state.
        value: bool,
        /// Label displayed when `value` is `true`.
        on_label: String,
        /// Label displayed when `value` is `false`.
        off_label: String,
    },
    /// Multi-option wrapping stepper.
    Stepper {
        /// Ordered option labels.
        options: Vec<String>,
        /// Active zero-based option index.
        index: usize,
    },
}

impl OptionLineKind {
    /// Construct a toggle with default `"on"` / `"off"` labels.
    #[must_use]
    pub fn toggle(value: bool) -> Self {
        Self::Toggle {
            value,
            on_label: "on".to_owned(),
            off_label: "off".to_owned(),
        }
    }

    /// Construct a stepper over `options` starting at `index`.
    #[must_use]
    pub fn stepper(options: Vec<String>, index: usize) -> Self {
        let clamped = if options.is_empty() {
            0
        } else {
            index.min(options.len() - 1)
        };
        Self::Stepper {
            options,
            index: clamped,
        }
    }
}

/// Callback invoked when the option line value changes.
pub type OptionLineChangeCallback = Box<dyn FnMut(&OptionLineKind)>;

/// Configuration options for [`OptionLineRenderable`].
#[non_exhaustive]
pub struct OptionLineOptions {
    /// Shared retained geometry, visibility, and z-index options.
    pub renderable: RenderableOptions,
    /// Setting row label.
    pub label: String,
    /// Toggle or stepper control mode.
    pub kind: OptionLineKind,
    /// Whether this row is currently selected/highlighted.
    pub selected: bool,
    /// Optional fixed width for the label column so stacked rows align cleanly.
    pub label_width: Option<u32>,
    /// Unselected background color.
    pub background_color: Rgba,
    /// Selected row background color.
    pub selected_background_color: Rgba,
    /// Unselected label color.
    pub label_color: Rgba,
    /// Selected label color.
    pub selected_label_color: Rgba,
    /// Value text foreground color.
    pub value_color: Rgba,
    /// Chevron (`‹` / `›`) foreground color.
    pub chevron_color: Rgba,
    /// Callback invoked on value change.
    pub on_change: Option<OptionLineChangeCallback>,
}

impl OptionLineOptions {
    /// Create options for a labeled setting row.
    #[must_use]
    pub fn new(label: impl Into<String>, kind: OptionLineKind) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            label: label.into(),
            kind,
            selected: false,
            label_width: None,
            background_color: Rgba::TRANSPARENT,
            selected_background_color: Rgba::from_rgb_hex(0x2B314A),
            label_color: Rgba::from_rgb_hex(0xD8DEF6),
            selected_label_color: Rgba::from_rgb_hex(0x7AA2F7),
            value_color: Rgba::from_rgb_hex(0xD8DEF6),
            chevron_color: Rgba::from_rgb_hex(0x7F88AE),
            on_change: None,
        }
    }

    /// Set shared renderable options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set whether the row starts selected.
    #[must_use]
    pub fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Set a fixed label column width.
    #[must_use]
    pub fn with_label_width(mut self, width: u32) -> Self {
        self.label_width = Some(width);
        self
    }

    /// Set the change callback.
    #[must_use]
    pub fn with_on_change(mut self, cb: impl FnMut(&OptionLineKind) + 'static) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }
}

impl fmt::Debug for OptionLineOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OptionLineOptions")
            .field("renderable", &self.renderable)
            .field("label", &self.label)
            .field("kind", &self.kind)
            .field("selected", &self.selected)
            .field("label_width", &self.label_width)
            .finish_non_exhaustive()
    }
}

/// Interactive single-row setting control with toggle or stepper indicator.
pub struct OptionLineRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: OptionLineOptions,
}

impl fmt::Debug for OptionLineRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OptionLineRenderable")
            .field("state", &self.state)
            .field("label", &self.options.label)
            .field("kind", &self.options.kind)
            .field("selected", &self.options.selected)
            .finish_non_exhaustive()
    }
}

impl OptionLineRenderable {
    /// Create a new [`OptionLineRenderable`].
    #[must_use]
    pub fn new(options: OptionLineOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        Self { state, options }
    }

    /// Return the row label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.options.label
    }

    /// Return the current control kind and state.
    #[must_use]
    pub const fn kind(&self) -> &OptionLineKind {
        &self.options.kind
    }

    /// Return the active display text for the current toggle or stepper value.
    #[must_use]
    pub fn value_text(&self) -> &str {
        match &self.options.kind {
            OptionLineKind::Toggle {
                value,
                on_label,
                off_label,
            } => {
                if *value {
                    on_label.as_str()
                } else {
                    off_label.as_str()
                }
            }
            OptionLineKind::Stepper { options, index } => {
                options.get(*index).map_or("", String::as_str)
            }
        }
    }

    /// Return the boolean state if this option line is a toggle.
    #[must_use]
    pub const fn toggle_value(&self) -> Option<bool> {
        match self.options.kind {
            OptionLineKind::Toggle { value, .. } => Some(value),
            OptionLineKind::Stepper { .. } => None,
        }
    }

    /// Return the active index if this option line is a non-empty stepper.
    #[must_use]
    pub fn stepper_index(&self) -> Option<usize> {
        match &self.options.kind {
            OptionLineKind::Stepper { options, index } if !options.is_empty() => Some(*index),
            _ => None,
        }
    }

    /// Return whether this row is highlighted as selected.
    #[must_use]
    pub const fn is_selected(&self) -> bool {
        self.options.selected
    }

    /// Set whether this row is highlighted as selected.
    pub fn set_selected(&mut self, selected: bool) {
        self.options.selected = selected;
        self.mark_dirty();
    }

    /// Toggle a boolean option or step a stepper forward. Returns `false` if the stepper is empty.
    pub fn step_next(&mut self) -> bool {
        let changed = match &mut self.options.kind {
            OptionLineKind::Toggle { value, .. } => {
                *value = !*value;
                true
            }
            OptionLineKind::Stepper { options, index } => {
                if options.is_empty() {
                    false
                } else {
                    *index = (*index + 1) % options.len();
                    true
                }
            }
        };
        if changed {
            self.mark_dirty();
            if let Some(cb) = self.options.on_change.as_mut() {
                cb(&self.options.kind);
            }
        }
        changed
    }

    /// Toggle a boolean option or step a stepper backward. Returns `false` if the stepper is empty.
    pub fn step_prev(&mut self) -> bool {
        let changed = match &mut self.options.kind {
            OptionLineKind::Toggle { value, .. } => {
                *value = !*value;
                true
            }
            OptionLineKind::Stepper { options, index } => {
                if options.is_empty() {
                    false
                } else {
                    *index = (*index + options.len() - 1) % options.len();
                    true
                }
            }
        };
        if changed {
            self.mark_dirty();
            if let Some(cb) = self.options.on_change.as_mut() {
                cb(&self.options.kind);
            }
        }
        changed
    }

    /// Handle `Space`, `Enter`, `Left`, and `Right` key events.
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right => self.step_next(),
            KeyCode::Left => self.step_prev(),
            _ => false,
        }
    }

    /// Render this option line at `(x, y)` across `width` cells.
    pub fn render_at(&self, buffer: &mut OptimizedBuffer, x: u32, y: u32, width: u32) {
        if width == 0 || y >= buffer.height() || x >= buffer.width() {
            return;
        }
        let draw_width = width.min(buffer.width().saturating_sub(x));
        let bg = if self.options.selected {
            self.options.selected_background_color
        } else {
            self.options.background_color
        };
        if bg.a > 0.0 {
            buffer.fill_rect(x, y, draw_width, 1, bg);
        }

        let end_x = x.saturating_add(draw_width);
        let prefix = if self.options.selected { "▸ " } else { "  " };
        let label_fg = if self.options.selected {
            self.options.selected_label_color
        } else {
            self.options.label_color
        };
        let label_style = if self.options.selected {
            Style::fg(label_fg).with_bg(bg).with_bold()
        } else {
            Style::fg(label_fg).with_bg(bg)
        };
        buffer.draw_text(x, y, prefix, label_style);

        let label_x = x.saturating_add(2);
        if label_x >= end_x {
            return;
        }
        buffer.draw_text(label_x, y, &self.options.label, label_style);

        let label_cells = u32::try_from(UnicodeWidthStr::width(self.options.label.as_str()))
            .unwrap_or(0)
            .saturating_add(2);
        let col_offset = self.options.label_width.unwrap_or(label_cells);
        let value_x = label_x.saturating_add(col_offset);
        if value_x.saturating_add(3) >= end_x {
            return;
        }

        let chevron_style = Style::fg(self.options.chevron_color).with_bg(bg);
        let value_style = if self.options.selected {
            Style::fg(self.options.value_color).with_bg(bg).with_bold()
        } else {
            Style::fg(self.options.value_color).with_bg(bg)
        };

        buffer.draw_text(value_x, y, "‹ ", chevron_style);
        let text = self.value_text();
        let text_x = value_x.saturating_add(2);
        if text_x < end_x {
            buffer.draw_text(text_x, y, text, value_style);
            let text_w = u32::try_from(UnicodeWidthStr::width(text)).unwrap_or(0);
            let right_x = text_x.saturating_add(text_w);
            if right_x.saturating_add(1) < end_x {
                buffer.draw_text(right_x, y, " ›", chevron_style);
            }
        }
    }

    fn value_start_offset(&self) -> u32 {
        let label_cells = u32::try_from(UnicodeWidthStr::width(self.options.label.as_str()))
            .unwrap_or(0)
            .saturating_add(2);
        2_u32.saturating_add(self.options.label_width.unwrap_or(label_cells))
    }
}

impl Renderable for OptionLineRenderable {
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
        if event.kind != RenderableMouseEventType::Down || event.button != MouseButton::Left {
            return;
        }
        let (local_x, local_y) = event.local_position();
        if local_y != 0 || local_x < 0 {
            return;
        }
        let left_chevron = self.value_start_offset();
        let changed = if (local_x as u32) <= left_chevron.saturating_add(1)
            && (local_x as u32) >= left_chevron
        {
            self.step_prev()
        } else {
            self.step_next()
        };
        if changed {
            event.stop_propagation();
            event.prevent_default();
            ctx.request_render();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.state.left < 0 || self.state.top < 0 {
            return;
        }
        let width = self.state.width.unwrap_or(0);
        self.render_at(buffer, self.state.left as u32, self.state.top as u32, width);
    }
}

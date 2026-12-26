//! Pace-marked `ProgressBarRenderable` with semantic threshold color roles.

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::style::Style;

/// Visual glyph family for a [`ProgressBarRenderable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ProgressBarStyle {
    /// Solid block fill (`█` / `░`).
    #[default]
    Solid,
    /// Thin horizontal rule fill (`━` / `─`).
    Thin,
}

/// Semantic threshold role resolved from the current fraction and [`ProgressBarThresholds`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProgressBarRole {
    /// Healthy utilization / ample remaining capacity.
    Plenty,
    /// Approaching limit.
    Warning,
    /// At or past critical threshold.
    Critical,
}

/// Threshold boundaries separating [`ProgressBarRole::Plenty`], [`ProgressBarRole::Warning`],
/// and [`ProgressBarRole::Critical`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressBarThresholds {
    /// Threshold at which the bar enters the warning role.
    pub warning: f64,
    /// Threshold at which the bar enters the critical role.
    pub critical: f64,
}

impl Default for ProgressBarThresholds {
    fn default() -> Self {
        Self {
            warning: 0.70,
            critical: 0.90,
        }
    }
}

impl ProgressBarThresholds {
    /// Construct custom warning and critical thresholds.
    #[must_use]
    pub const fn new(warning: f64, critical: f64) -> Self {
        Self { warning, critical }
    }
}

/// Color palette for a [`ProgressBarRenderable`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressBarColors {
    /// Fill color for [`ProgressBarRole::Plenty`].
    pub plenty: Rgba,
    /// Fill color for [`ProgressBarRole::Warning`].
    pub warning: Rgba,
    /// Fill color for [`ProgressBarRole::Critical`].
    pub critical: Rgba,
    /// Unfilled track color.
    pub track: Rgba,
    /// Pace marker glyph color.
    pub pace_marker: Rgba,
    /// Background color under bar cells.
    pub background: Rgba,
}

impl Default for ProgressBarColors {
    fn default() -> Self {
        Self {
            plenty: Rgba::from_rgb_hex(0x9ECE6A),
            warning: Rgba::from_rgb_hex(0xE0AF68),
            critical: Rgba::from_rgb_hex(0xF7768E),
            track: Rgba::from_rgb_hex(0x3B4261),
            pace_marker: Rgba::from_rgb_hex(0xD8DEF6),
            background: Rgba::TRANSPARENT,
        }
    }
}

/// Configuration options for [`ProgressBarRenderable`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ProgressBarOptions {
    /// Shared retained geometry, visibility, and z-index options.
    pub renderable: RenderableOptions,
    /// Current fill fraction in `0.0..=1.0`.
    pub fraction: f64,
    /// Optional pace target fraction in `0.0..=1.0` where the pace glyph is drawn.
    pub pace_fraction: Option<f64>,
    /// Solid or thin bar glyph style.
    pub style: ProgressBarStyle,
    /// Glyph drawn at the pace marker position (default `'┃'`).
    pub pace_glyph: char,
    /// Threshold boundaries for semantic color roles.
    pub thresholds: ProgressBarThresholds,
    /// When `false` (default), higher fractions are worse (`>= warning`, `>= critical`).
    /// When `true`, lower fractions are worse (`<= warning`, `<= critical`, e.g., `% remaining`).
    pub invert_thresholds: bool,
    /// Semantic role, track, and pace colors.
    pub colors: ProgressBarColors,
}

impl Default for ProgressBarOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            fraction: 0.0,
            pace_fraction: None,
            style: ProgressBarStyle::Solid,
            pace_glyph: '┃',
            thresholds: ProgressBarThresholds::default(),
            invert_thresholds: false,
            colors: ProgressBarColors::default(),
        }
    }
}

impl ProgressBarOptions {
    /// Create progress bar options with an initial fraction.
    #[must_use]
    pub fn new(fraction: f64) -> Self {
        Self {
            fraction,
            ..Self::default()
        }
    }

    /// Set shared renderable options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the optional pace target fraction.
    #[must_use]
    pub fn with_pace_fraction(mut self, pace: Option<f64>) -> Self {
        self.pace_fraction = pace;
        self
    }

    /// Set the glyph style (`Solid` or `Thin`).
    #[must_use]
    pub fn with_style(mut self, style: ProgressBarStyle) -> Self {
        self.style = style;
        self
    }

    /// Set the pace marker glyph.
    #[must_use]
    pub fn with_pace_glyph(mut self, glyph: char) -> Self {
        self.pace_glyph = glyph;
        self
    }

    /// Set custom warning and critical thresholds.
    #[must_use]
    pub fn with_thresholds(mut self, thresholds: ProgressBarThresholds) -> Self {
        self.thresholds = thresholds;
        self
    }

    /// Set whether lower fractions are treated as worse (`% remaining` semantics).
    #[must_use]
    pub fn with_invert_thresholds(mut self, invert: bool) -> Self {
        self.invert_thresholds = invert;
        self
    }

    /// Set custom role, track, and pace colors.
    #[must_use]
    pub fn with_colors(mut self, colors: ProgressBarColors) -> Self {
        self.colors = colors;
        self
    }
}

fn clamp_unit(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// Horizontal quota/progress bar with optional inline pace marker and threshold color roles.
#[derive(Debug)]
pub struct ProgressBarRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: ProgressBarOptions,
}

impl ProgressBarRenderable {
    /// Create a new [`ProgressBarRenderable`].
    #[must_use]
    pub fn new(mut options: ProgressBarOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        options.fraction = clamp_unit(options.fraction);
        options.pace_fraction = options.pace_fraction.map(clamp_unit);
        Self { state, options }
    }

    /// Return the clamped fraction in `0.0..=1.0`.
    #[must_use]
    pub fn fraction(&self) -> f64 {
        clamp_unit(self.options.fraction)
    }

    /// Update the bar fraction (clamped into `0.0..=1.0`).
    pub fn set_fraction(&mut self, fraction: f64) {
        self.options.fraction = clamp_unit(fraction);
        self.mark_dirty();
    }

    /// Return the optional clamped pace fraction.
    #[must_use]
    pub fn pace_fraction(&self) -> Option<f64> {
        self.options.pace_fraction.map(clamp_unit)
    }

    /// Update the optional pace fraction.
    pub fn set_pace_fraction(&mut self, pace: Option<f64>) {
        self.options.pace_fraction = pace.map(clamp_unit);
        self.mark_dirty();
    }

    /// Resolve the semantic threshold role for the current fraction.
    #[must_use]
    pub fn role(&self) -> ProgressBarRole {
        let fraction = self.fraction();
        let thresholds = self.options.thresholds;
        if self.options.invert_thresholds {
            if fraction <= thresholds.critical {
                ProgressBarRole::Critical
            } else if fraction <= thresholds.warning {
                ProgressBarRole::Warning
            } else {
                ProgressBarRole::Plenty
            }
        } else if fraction >= thresholds.critical {
            ProgressBarRole::Critical
        } else if fraction >= thresholds.warning {
            ProgressBarRole::Warning
        } else {
            ProgressBarRole::Plenty
        }
    }

    /// Resolve the active fill color for the current role.
    #[must_use]
    pub fn fill_color(&self) -> Rgba {
        match self.role() {
            ProgressBarRole::Plenty => self.options.colors.plenty,
            ProgressBarRole::Warning => self.options.colors.warning,
            ProgressBarRole::Critical => self.options.colors.critical,
        }
    }

    /// Compute the zero-based cell column for the pace marker inside a bar of `width` cells.
    #[must_use]
    pub fn pace_column(&self, width: u32) -> Option<u32> {
        if width == 0 {
            return None;
        }
        let pace = self.pace_fraction()?;
        let col = (pace * f64::from(width)).round();
        let clamped = if col <= 0.0 {
            0
        } else {
            (col as u32).min(width.saturating_sub(1))
        };
        Some(clamped)
    }

    /// Render the progress bar at `(x, y)` across `width` cells.
    pub fn render_at(&self, buffer: &mut OptimizedBuffer, x: u32, y: u32, width: u32) {
        if width == 0 || y >= buffer.height() || x >= buffer.width() {
            return;
        }
        let (filled_glyph, track_glyph) = match self.options.style {
            ProgressBarStyle::Solid => ('█', '░'),
            ProgressBarStyle::Thin => ('━', '─'),
        };
        let filled_cols = (self.fraction() * f64::from(width)).round() as u32;
        let pace_col = self.pace_column(width);
        let fill_style = Style::fg(self.fill_color()).with_bg(self.options.colors.background);
        let track_style =
            Style::fg(self.options.colors.track).with_bg(self.options.colors.background);
        let pace_style =
            Style::fg(self.options.colors.pace_marker).with_bg(self.options.colors.background);

        let visible_w = width.min(buffer.width().saturating_sub(x));
        for col in 0..visible_w {
            let cell = if pace_col == Some(col) {
                Cell::new(self.options.pace_glyph, pace_style)
            } else if col < filled_cols {
                Cell::new(filled_glyph, fill_style)
            } else {
                Cell::new(track_glyph, track_style)
            };
            buffer.set(x.saturating_add(col), y, cell);
        }
    }
}

impl Renderable for ProgressBarRenderable {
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
        let width = self.state.width.unwrap_or(0);
        self.render_at(buffer, self.state.left as u32, self.state.top as u32, width);
    }
}

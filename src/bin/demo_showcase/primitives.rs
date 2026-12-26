use super::{Instant, Rgba, Style, easing};

/// Animation clock for frame-based timing.
///
/// Provides:
/// - `t`: monotonic animation time in seconds (doesn't advance when paused)
/// - `dt`: delta time for the current frame (clamped to avoid huge jumps)
/// - Automatic pause handling when terminal focus is lost
#[derive(Clone, Debug)]
pub struct AnimationClock {
    /// Monotonic animation time in seconds.
    ///
    /// Only advances when not paused. Use for animations.
    pub t: f32,
    /// Delta time for the current frame in seconds.
    ///
    /// Clamped to `[0.0, MAX_DT]` to avoid huge jumps after resize/backgrounding.
    pub dt: f32,
    /// Last update instant for computing dt.
    last_instant: Instant,
    /// Whether animation time should advance.
    paused: bool,
}

impl Default for AnimationClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationClock {
    /// Maximum delta time to prevent huge jumps after backgrounding/resize.
    ///
    /// At 60fps, normal dt ≈ 0.0167s. Cap at 0.1s (10fps equivalent).
    pub const MAX_DT: f32 = 0.1;

    /// Minimum delta time to ensure animations always progress.
    ///
    /// Prevents dt = 0 issues when frames are extremely fast.
    pub const MIN_DT: f32 = 0.001;

    /// Create a new animation clock starting at t=0.
    #[must_use]
    pub fn new() -> Self {
        Self {
            t: 0.0,
            dt: 0.0,
            last_instant: Instant::now(),
            paused: false,
        }
    }

    /// Update the clock for a new frame.
    ///
    /// Call this once at the start of each frame, before any animation updates.
    /// Pass the current pause state from the app.
    pub fn tick(&mut self, paused: bool) {
        let now = Instant::now();
        let raw_dt = now.duration_since(self.last_instant).as_secs_f32();
        self.last_instant = now;

        // Clamp dt to avoid huge jumps
        self.dt = raw_dt.clamp(Self::MIN_DT, Self::MAX_DT);

        // Update pause state
        self.paused = paused;

        // Only advance animation time when not paused
        if !self.paused {
            self.t += self.dt;
        }
    }

    /// Check if the clock is paused.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Set the pause state directly.
    pub const fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Get animation time with a phase offset (useful for staggered animations).
    #[must_use]
    pub fn t_offset(&self, offset: f32) -> f32 {
        self.t + offset
    }

    /// Get a pulsing value for the current time.
    ///
    /// Convenience method that calls `easing::pulse(self.t, omega)`.
    #[must_use]
    pub fn pulse(&self, omega: f32) -> f32 {
        easing::pulse(self.t, omega)
    }
}

// ============================================================================
// Layout Helpers
// ============================================================================

/// A rectangle with signed origin (allows off-screen positioning).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

// Allow u32 to i32 casts in Rect methods - values are validated to be small enough.
#[allow(clippy::cast_possible_wrap)]
impl Rect {
    /// Create a new rectangle.
    #[must_use]
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    /// Create a rectangle from origin 0,0.
    #[must_use]
    pub const fn from_size(w: u32, h: u32) -> Self {
        Self { x: 0, y: 0, w, h }
    }

    /// Shrink the rectangle by `pad` on all sides.
    #[must_use]
    pub const fn inset(self, pad: u32) -> Self {
        let pad2 = pad.saturating_mul(2);
        Self {
            x: self.x.saturating_add(pad as i32),
            y: self.y.saturating_add(pad as i32),
            w: self.w.saturating_sub(pad2),
            h: self.h.saturating_sub(pad2),
        }
    }

    /// Split horizontally: left gets `left_w`, right gets the rest.
    #[must_use]
    pub const fn split_h(self, left_w: u32) -> (Self, Self) {
        let left_w = if left_w > self.w { self.w } else { left_w };
        let left = Self {
            x: self.x,
            y: self.y,
            w: left_w,
            h: self.h,
        };
        let right = Self {
            x: self.x.saturating_add(left_w as i32),
            y: self.y,
            w: self.w.saturating_sub(left_w),
            h: self.h,
        };
        (left, right)
    }

    /// Split vertically: top gets `top_h`, bottom gets the rest.
    #[must_use]
    pub const fn split_v(self, top_h: u32) -> (Self, Self) {
        let top_h = if top_h > self.h { self.h } else { top_h };
        let top = Self {
            x: self.x,
            y: self.y,
            w: self.w,
            h: top_h,
        };
        let bottom = Self {
            x: self.x,
            y: self.y.saturating_add(top_h as i32),
            w: self.w,
            h: self.h.saturating_sub(top_h),
        };
        (top, bottom)
    }

    /// Clamp to fit within given bounds (from origin 0,0).
    #[must_use]
    pub const fn clamp_to(self, max_w: u32, max_h: u32) -> Self {
        let new_w = if self.w > max_w { max_w } else { self.w };
        let new_h = if self.h > max_h { max_h } else { self.h };
        Self {
            x: self.x,
            y: self.y,
            w: new_w,
            h: new_h,
        }
    }

    /// Check if the rectangle is empty (zero width or height).
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// Get right edge (x + w).
    #[must_use]
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.w as i32)
    }

    /// Get bottom edge (y + h).
    #[must_use]
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h as i32)
    }
}

/// Layout mode based on terminal size (from `DEMO_SHOWCASE_RESILIENCE.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutMode {
    /// Full layout: 80+ x 24+ with all panels visible.
    #[default]
    Full,
    /// Compact layout: 60-79 x 16-23 — sidebar collapses to icons.
    Compact,
    /// Minimal layout: 40-59 x 12-15 — single panel, no sidebar.
    Minimal,
    /// Terminal too small to display anything useful.
    TooSmall,
}

impl LayoutMode {
    /// Compute layout mode from terminal dimensions.
    #[must_use]
    pub const fn from_size(width: u32, height: u32) -> Self {
        if width < 40 || height < 12 {
            Self::TooSmall
        } else if width < 60 || height < 16 {
            Self::Minimal
        } else if width < 80 || height < 24 {
            Self::Compact
        } else {
            Self::Full
        }
    }
}

/// Layout constants for the showcase panels.
pub mod layout {
    /// Height of the top bar.
    pub const TOP_BAR_HEIGHT: u32 = 1;
    /// Height of the status bar.
    pub const STATUS_BAR_HEIGHT: u32 = 1;
    /// Sidebar width in full layout mode.
    pub const SIDEBAR_WIDTH_FULL: u32 = 20;
    /// Sidebar width in compact layout mode (icons only).
    pub const SIDEBAR_WIDTH_COMPACT: u32 = 4;
    /// Preview panel width ratio (percentage of remaining space).
    pub const PREVIEW_WIDTH_RATIO: u32 = 40;
    /// Minimum width for the editor panel.
    pub const EDITOR_MIN_WIDTH: u32 = 30;
    /// Logs panel height in full layout mode.
    pub const LOGS_HEIGHT_FULL: u32 = 6;
    /// Logs panel height in compact layout mode.
    pub const LOGS_HEIGHT_COMPACT: u32 = 4;
    /// Minimum terminal width.
    pub const MIN_WIDTH: u32 = 40;
    /// Minimum terminal height.
    pub const MIN_HEIGHT: u32 = 12;
}

// ============================================================================
// Theme System
// ============================================================================

/// Available UI themes for the showcase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiTheme {
    /// Synthwave Professional (dark, neon accents).
    #[default]
    SynthwaveDark,
    /// Light theme with paper-like appearance.
    PaperLight,
    /// Solarized-inspired low eye strain theme.
    Solarized,
    /// High contrast for accessibility / limited terminals.
    HighContrast,
}

impl UiTheme {
    /// All themes in order.
    pub const ALL: [Self; 4] = [
        Self::SynthwaveDark,
        Self::PaperLight,
        Self::Solarized,
        Self::HighContrast,
    ];

    /// Get display name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::SynthwaveDark => "Synthwave",
            Self::PaperLight => "Paper",
            Self::Solarized => "Solarized",
            Self::HighContrast => "High Contrast",
        }
    }

    /// Cycle to next theme.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::SynthwaveDark => Self::PaperLight,
            Self::PaperLight => Self::Solarized,
            Self::Solarized => Self::HighContrast,
            Self::HighContrast => Self::SynthwaveDark,
        }
    }

    /// Is this a dark theme?
    #[must_use]
    pub const fn is_dark(self) -> bool {
        match self {
            Self::SynthwaveDark | Self::Solarized | Self::HighContrast => true,
            Self::PaperLight => false,
        }
    }

    /// Get the tokens (colors) for this theme.
    #[must_use]
    pub fn tokens(self) -> Theme {
        match self {
            Self::SynthwaveDark => Theme::synthwave(),
            Self::PaperLight => Theme::paper_light(),
            Self::Solarized => Theme::solarized(),
            Self::HighContrast => Theme::high_contrast(),
        }
    }
}

/// Color tokens for the UI.
///
/// Each theme provides a complete set of colors for consistent styling.
pub struct Theme {
    /// Primary background (darkest / app background).
    pub bg0: Rgba,
    /// Secondary background (panels).
    pub bg1: Rgba,
    /// Tertiary background (raised surfaces / borders).
    pub bg2: Rgba,
    /// Primary foreground (main text).
    pub fg0: Rgba,
    /// Secondary foreground (labels).
    pub fg1: Rgba,
    /// Muted foreground (hints, disabled).
    pub fg2: Rgba,
    /// Primary accent (brand color / links / focus).
    pub accent_primary: Rgba,
    /// Secondary accent (highlights / hover).
    pub accent_secondary: Rgba,
    /// Success color.
    pub accent_success: Rgba,
    /// Warning color.
    pub accent_warning: Rgba,
    /// Error color.
    pub accent_error: Rgba,
    /// Selection background.
    pub selection_bg: Rgba,
    /// Focus border color.
    pub focus_border: Rgba,
}

impl Theme {
    /// Synthwave Professional theme (dark, neon accents).
    #[must_use]
    pub fn synthwave() -> Self {
        Self {
            bg0: Rgba::from_hex("#0f1220").unwrap_or(Rgba::BLACK),
            bg1: Rgba::from_hex("#151a2e").unwrap_or(Rgba::BLACK),
            bg2: Rgba::from_hex("#1d2440").unwrap_or(Rgba::BLACK),
            fg0: Rgba::from_hex("#e6e6e6").unwrap_or(Rgba::WHITE),
            fg1: Rgba::from_hex("#aeb6d6").unwrap_or(Rgba::WHITE),
            fg2: Rgba::from_hex("#6c7396").unwrap_or(Rgba::WHITE),
            accent_primary: Rgba::from_hex("#4dd6ff").unwrap_or(Rgba::rgb(0.0, 1.0, 1.0)),
            accent_secondary: Rgba::from_hex("#ff4fd8").unwrap_or(Rgba::rgb(1.0, 0.0, 1.0)),
            accent_success: Rgba::from_hex("#2bff88").unwrap_or(Rgba::GREEN),
            accent_warning: Rgba::from_hex("#ffb020").unwrap_or(Rgba::rgb(1.0, 0.7, 0.1)),
            accent_error: Rgba::from_hex("#ff4455").unwrap_or(Rgba::RED),
            selection_bg: Rgba::from_hex("#2a335c").unwrap_or(Rgba::rgb(0.16, 0.2, 0.36)),
            focus_border: Rgba::from_hex("#4dd6ff").unwrap_or(Rgba::rgb(0.0, 1.0, 1.0)),
        }
    }

    /// Paper Light theme (light, paper-like).
    #[must_use]
    pub fn paper_light() -> Self {
        Self {
            bg0: Rgba::from_hex("#f7f7fb").unwrap_or(Rgba::WHITE),
            bg1: Rgba::from_hex("#ffffff").unwrap_or(Rgba::WHITE),
            bg2: Rgba::from_hex("#eef0f7").unwrap_or(Rgba::WHITE),
            fg0: Rgba::from_hex("#1a1b26").unwrap_or(Rgba::BLACK),
            fg1: Rgba::from_hex("#3a3f5a").unwrap_or(Rgba::BLACK),
            fg2: Rgba::from_hex("#6a6f8a").unwrap_or(Rgba::BLACK),
            accent_primary: Rgba::from_hex("#2a6fff").unwrap_or(Rgba::BLUE),
            accent_secondary: Rgba::from_hex("#7b61ff").unwrap_or(Rgba::rgb(1.0, 0.0, 1.0)),
            accent_success: Rgba::from_hex("#00a86b").unwrap_or(Rgba::GREEN),
            accent_warning: Rgba::from_hex("#ff8a00").unwrap_or(Rgba::rgb(1.0, 0.55, 0.0)),
            accent_error: Rgba::from_hex("#e53935").unwrap_or(Rgba::RED),
            selection_bg: Rgba::from_hex("#dbe6ff").unwrap_or(Rgba::rgb(0.86, 0.9, 1.0)),
            focus_border: Rgba::from_hex("#2a6fff").unwrap_or(Rgba::BLUE),
        }
    }

    /// Solarized-inspired theme (low eye strain).
    #[must_use]
    pub fn solarized() -> Self {
        Self {
            bg0: Rgba::from_hex("#002b36").unwrap_or(Rgba::BLACK),
            bg1: Rgba::from_hex("#073642").unwrap_or(Rgba::BLACK),
            bg2: Rgba::from_hex("#0b4452").unwrap_or(Rgba::BLACK),
            fg0: Rgba::from_hex("#eee8d5").unwrap_or(Rgba::WHITE),
            fg1: Rgba::from_hex("#93a1a1").unwrap_or(Rgba::WHITE),
            fg2: Rgba::from_hex("#657b83").unwrap_or(Rgba::WHITE),
            accent_primary: Rgba::from_hex("#2aa198").unwrap_or(Rgba::rgb(0.0, 1.0, 1.0)),
            accent_secondary: Rgba::from_hex("#268bd2").unwrap_or(Rgba::BLUE),
            accent_success: Rgba::from_hex("#859900").unwrap_or(Rgba::GREEN),
            accent_warning: Rgba::from_hex("#b58900").unwrap_or(Rgba::rgb(0.7, 0.55, 0.0)),
            accent_error: Rgba::from_hex("#dc322f").unwrap_or(Rgba::RED),
            selection_bg: Rgba::from_hex("#0d5161").unwrap_or(Rgba::rgb(0.05, 0.32, 0.38)),
            focus_border: Rgba::from_hex("#2aa198").unwrap_or(Rgba::rgb(0.0, 1.0, 1.0)),
        }
    }

    /// High contrast theme (accessibility / limited terminals).
    #[must_use]
    pub fn high_contrast() -> Self {
        Self {
            bg0: Rgba::BLACK,
            bg1: Rgba::BLACK,
            bg2: Rgba::from_hex("#111111").unwrap_or(Rgba::BLACK),
            fg0: Rgba::WHITE,
            fg1: Rgba::from_hex("#e0e0e0").unwrap_or(Rgba::WHITE),
            fg2: Rgba::from_hex("#a0a0a0").unwrap_or(Rgba::WHITE),
            accent_primary: Rgba::rgb(0.0, 1.0, 1.0),
            accent_secondary: Rgba::rgb(1.0, 0.0, 1.0),
            accent_success: Rgba::GREEN,
            accent_warning: Rgba::rgb(1.0, 1.0, 0.0),
            accent_error: Rgba::RED,
            selection_bg: Rgba::from_hex("#333333").unwrap_or(Rgba::rgb(0.2, 0.2, 0.2)),
            focus_border: Rgba::rgb(1.0, 1.0, 0.0),
        }
    }

    /// Lerp (linear interpolate) between two colors.
    ///
    /// `t = 0.0` returns `a`, `t = 1.0` returns `b`.
    #[must_use]
    pub fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
        Rgba::new(
            (b.r - a.r).mul_add(t, a.r),
            (b.g - a.g).mul_add(t, a.g),
            (b.b - a.b).mul_add(t, a.b),
            (b.a - a.a).mul_add(t, a.a),
        )
    }

    /// Create a horizontal gradient style iterator.
    ///
    /// Returns an iterator that yields colors from `start` to `end`
    /// over `steps` columns.
    #[allow(clippy::cast_precision_loss)] // Precision loss acceptable for gradient steps
    pub fn gradient(start: Rgba, end: Rgba, steps: u32) -> impl Iterator<Item = Rgba> {
        (0..steps).map(move |i| {
            let t = if steps > 1 {
                i as f32 / (steps - 1) as f32
            } else {
                0.0
            };
            Self::lerp(start, end, t)
        })
    }
}

// ============================================================================
// Style Builders
// ============================================================================

/// Pre-built styles for common UI elements.
pub struct Styles;

impl Styles {
    /// Header style: bold with primary accent.
    #[must_use]
    pub fn header(theme: &Theme) -> Style {
        Style::builder().fg(theme.fg0).bg(theme.bg1).bold().build()
    }

    /// Panel border style (unfocused).
    #[must_use]
    pub fn border(theme: &Theme) -> Style {
        Style::builder().fg(theme.fg2).bg(theme.bg0).build()
    }

    /// Panel border style (focused).
    #[must_use]
    pub fn border_focused(theme: &Theme) -> Style {
        Style::builder()
            .fg(theme.focus_border)
            .bg(theme.bg0)
            .bold()
            .build()
    }

    /// Selection style.
    #[must_use]
    pub fn selection(theme: &Theme) -> Style {
        Style::builder()
            .fg(theme.fg0)
            .bg(theme.selection_bg)
            .build()
    }

    /// Muted/hint text style.
    #[must_use]
    pub fn muted(theme: &Theme) -> Style {
        Style::builder().fg(theme.fg2).bg(theme.bg0).build()
    }

    /// Status bar style.
    #[must_use]
    pub fn status_bar(theme: &Theme) -> Style {
        Style::builder().fg(theme.fg1).bg(theme.bg2).build()
    }

    /// Key hint style (hotkeys in status bar).
    #[must_use]
    pub fn key_hint(theme: &Theme) -> Style {
        Style::builder().fg(theme.fg0).bg(theme.bg2).bold().build()
    }

    /// Link style.
    #[must_use]
    pub fn link(theme: &Theme) -> Style {
        Style::builder()
            .fg(theme.accent_primary)
            .underline()
            .build()
    }

    /// Error style.
    #[must_use]
    pub fn error(theme: &Theme) -> Style {
        Style::builder().fg(theme.accent_error).bold().build()
    }

    /// Success style.
    #[must_use]
    pub fn success(theme: &Theme) -> Style {
        Style::builder().fg(theme.accent_success).bold().build()
    }

    /// Warning style.
    #[must_use]
    pub fn warning(theme: &Theme) -> Style {
        Style::builder().fg(theme.accent_warning).build()
    }
}

// ============================================================================
// Overlay System
// ============================================================================

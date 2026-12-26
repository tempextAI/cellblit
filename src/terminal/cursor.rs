//! Cursor state and styles.

use crate::color::Rgba;

/// Cursor shape style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorStyle {
    /// Block cursor (█).
    #[default]
    Block,
    /// Underline cursor (_).
    Underline,
    /// Vertical bar cursor (|).
    Bar,
}

impl CursorStyle {
    /// Return the upstream OpenTUI boundary name for this cursor style
    /// (`"block"`, `"underline"`, or `"line"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Underline => "underline",
            Self::Bar => "line",
        }
    }

    /// Parse an upstream OpenTUI cursor style name (`"block"`, `"underline"`,
    /// or `"line"`).
    ///
    /// Returns `None` for any other string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "block" => Some(Self::Block),
            "underline" => Some(Self::Underline),
            "line" => Some(Self::Bar),
            _ => None,
        }
    }
}

/// Cursor style and appearance options.
///
/// Mirrors upstream `CursorStyleOptions` (`types.ts:85-90`). Optional fields
/// leave the corresponding property unchanged when applied to an existing
/// [`CursorState`] via [`CursorState::apply_style_options`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CursorStyleOptions {
    /// Cursor shape style.
    pub style: CursorStyle,
    /// Whether the cursor blinks (`None` leaves blinking unchanged or uses the
    /// default `true` when building a fresh [`CursorState`]).
    pub blinking: Option<bool>,
    /// Cursor color (`None` leaves the color unchanged or uses the terminal
    /// default when building a fresh [`CursorState`]).
    pub color: Option<Rgba>,
}

impl CursorStyleOptions {
    /// Create cursor style options for `style` with unspecified blinking and
    /// color.
    #[must_use]
    pub const fn new(style: CursorStyle) -> Self {
        Self {
            style,
            blinking: None,
            color: None,
        }
    }

    /// Set the cursor shape style.
    #[must_use]
    pub const fn with_style(mut self, style: CursorStyle) -> Self {
        self.style = style;
        self
    }

    /// Set whether the cursor blinks.
    #[must_use]
    pub const fn with_blinking(mut self, blinking: bool) -> Self {
        self.blinking = Some(blinking);
        self
    }

    /// Set the cursor color.
    #[must_use]
    pub const fn with_color(mut self, color: Rgba) -> Self {
        self.color = Some(color);
        self
    }

    /// Clear any explicit cursor color.
    #[must_use]
    pub const fn without_color(mut self) -> Self {
        self.color = None;
        self
    }
}

impl From<CursorStyle> for CursorStyleOptions {
    fn from(style: CursorStyle) -> Self {
        Self::new(style)
    }
}

impl From<CursorState> for CursorStyleOptions {
    fn from(state: CursorState) -> Self {
        Self {
            style: state.style,
            blinking: Some(state.blinking),
            color: state.color,
        }
    }
}

impl From<&CursorState> for CursorStyleOptions {
    fn from(state: &CursorState) -> Self {
        Self::from(*state)
    }
}

impl From<CursorStyleOptions> for CursorState {
    fn from(options: CursorStyleOptions) -> Self {
        Self {
            x: 0,
            y: 0,
            visible: true,
            style: options.style,
            blinking: options.blinking.unwrap_or(true),
            color: options.color,
        }
    }
}

impl From<CursorStyleOptions> for CursorStyle {
    fn from(options: CursorStyleOptions) -> Self {
        options.style
    }
}

/// Cursor state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorState {
    /// X position (column).
    pub x: u32,
    /// Y position (row).
    pub y: u32,
    /// Whether cursor is visible.
    pub visible: bool,
    /// Cursor style.
    pub style: CursorStyle,
    /// Whether cursor is blinking.
    pub blinking: bool,
    /// Cursor color (None = terminal default).
    pub color: Option<Rgba>,
}

impl Default for CursorState {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            visible: true,
            style: CursorStyle::Block,
            blinking: true,
            color: None,
        }
    }
}

impl CursorState {
    /// Create a new cursor state at origin.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a cursor at a specific position.
    #[must_use]
    pub fn at(x: u32, y: u32) -> Self {
        Self {
            x,
            y,
            visible: true,
            style: CursorStyle::Block,
            blinking: true,
            color: None,
        }
    }

    /// Set cursor color.
    pub fn set_color(&mut self, color: Option<Rgba>) {
        self.color = color;
    }

    /// Set position.
    pub fn set_position(&mut self, x: u32, y: u32) {
        self.x = x;
        self.y = y;
    }

    /// Get position as tuple.
    #[must_use]
    pub fn position(&self) -> (u32, u32) {
        (self.x, self.y)
    }

    /// Extract this cursor's style, blinking, and color as [`CursorStyleOptions`].
    #[must_use]
    pub const fn style_options(&self) -> CursorStyleOptions {
        CursorStyleOptions {
            style: self.style,
            blinking: Some(self.blinking),
            color: self.color,
        }
    }

    /// Apply [`CursorStyleOptions`] to this cursor without altering position or
    /// visibility.
    ///
    /// Optional fields (`blinking: None`, `color: None`) leave the existing
    /// values on `self` unchanged.
    pub const fn apply_style_options(&mut self, options: CursorStyleOptions) {
        self.style = options.style;
        if let Some(blinking) = options.blinking {
            self.blinking = blinking;
        }
        if let Some(color) = options.color {
            self.color = Some(color);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::uninlined_format_args)]
    use super::*;

    #[test]
    fn test_cursor_state() {
        let mut cursor = CursorState::new();
        assert!(cursor.visible);
        assert_eq!(cursor.style, CursorStyle::Block);

        cursor.set_position(10, 5);
        assert_eq!(cursor.position(), (10, 5));
    }

    // =============================================
    // Comprehensive Cursor Tests
    // =============================================

    // --- CursorStyle ---

    #[test]
    fn test_cursor_style_default_is_block() {
        assert_eq!(CursorStyle::default(), CursorStyle::Block);
    }

    #[test]
    fn test_cursor_style_variants_are_distinct() {
        assert_ne!(CursorStyle::Block, CursorStyle::Underline);
        assert_ne!(CursorStyle::Block, CursorStyle::Bar);
        assert_ne!(CursorStyle::Underline, CursorStyle::Bar);
    }

    // --- CursorState::new / default ---

    #[test]
    fn test_cursor_new_defaults() {
        let c = CursorState::new();
        assert_eq!(c.x, 0);
        assert_eq!(c.y, 0);
        assert!(c.visible);
        assert_eq!(c.style, CursorStyle::Block);
        assert!(c.blinking);
        assert!(c.color.is_none());
    }

    #[test]
    fn test_cursor_default_matches_new() {
        let a = CursorState::new();
        let b = CursorState::default();
        assert_eq!(a.x, b.x);
        assert_eq!(a.y, b.y);
        assert_eq!(a.visible, b.visible);
        assert_eq!(a.style, b.style);
        assert_eq!(a.blinking, b.blinking);
        assert_eq!(a.color.is_none(), b.color.is_none());
    }

    // --- CursorState::at ---

    #[test]
    fn test_cursor_at_origin() {
        let c = CursorState::at(0, 0);
        assert_eq!(c.position(), (0, 0));
        assert!(c.visible);
        assert_eq!(c.style, CursorStyle::Block);
        assert!(c.blinking);
        assert!(c.color.is_none());
    }

    #[test]
    fn test_cursor_at_arbitrary_position() {
        let c = CursorState::at(42, 99);
        assert_eq!(c.x, 42);
        assert_eq!(c.y, 99);
    }

    #[test]
    fn test_cursor_at_large_coordinates() {
        let c = CursorState::at(u32::MAX, u32::MAX);
        assert_eq!(c.position(), (u32::MAX, u32::MAX));
    }

    // --- set_position / position ---

    #[test]
    fn test_set_position_to_origin() {
        let mut c = CursorState::at(10, 20);
        c.set_position(0, 0);
        assert_eq!(c.position(), (0, 0));
    }

    #[test]
    fn test_set_position_multiple_times() {
        let mut c = CursorState::new();
        c.set_position(1, 2);
        assert_eq!(c.position(), (1, 2));
        c.set_position(100, 200);
        assert_eq!(c.position(), (100, 200));
        c.set_position(0, 0);
        assert_eq!(c.position(), (0, 0));
    }

    #[test]
    fn test_set_position_preserves_other_fields() {
        let mut c = CursorState::new();
        c.visible = false;
        c.style = CursorStyle::Bar;
        c.blinking = false;
        c.set_position(5, 10);
        assert!(!c.visible);
        assert_eq!(c.style, CursorStyle::Bar);
        assert!(!c.blinking);
    }

    // --- set_color ---

    #[test]
    fn test_set_color_some() {
        let mut c = CursorState::new();
        let color = Rgba::new(1.0, 0.0, 0.0, 1.0);
        c.set_color(Some(color));
        assert!(c.color.is_some());
    }

    #[test]
    fn test_set_color_none() {
        let mut c = CursorState::new();
        c.set_color(Some(Rgba::new(0.0, 1.0, 0.0, 1.0)));
        c.set_color(None);
        assert!(c.color.is_none());
    }

    #[test]
    fn test_set_color_preserves_position() {
        let mut c = CursorState::at(7, 3);
        c.set_color(Some(Rgba::new(0.0, 0.0, 1.0, 1.0)));
        assert_eq!(c.position(), (7, 3));
    }

    // --- Visibility ---

    #[test]
    fn test_visibility_toggle() {
        let mut c = CursorState::new();
        assert!(c.visible);
        c.visible = false;
        assert!(!c.visible);
        c.visible = true;
        assert!(c.visible);
    }

    // --- Style mutation ---

    #[test]
    fn test_style_change_to_all_variants() {
        let mut c = CursorState::new();
        assert_eq!(c.style, CursorStyle::Block);

        c.style = CursorStyle::Underline;
        assert_eq!(c.style, CursorStyle::Underline);

        c.style = CursorStyle::Bar;
        assert_eq!(c.style, CursorStyle::Bar);

        c.style = CursorStyle::Block;
        assert_eq!(c.style, CursorStyle::Block);
    }

    // --- Blinking ---

    #[test]
    fn test_blinking_default_true() {
        let c = CursorState::new();
        assert!(c.blinking);
    }

    #[test]
    fn test_blinking_toggle() {
        let mut c = CursorState::at(4, 9);
        c.style = CursorStyle::Underline;
        c.set_color(Some(Rgba::from_rgb_u8(10, 20, 30)));
        assert!(c.blinking);

        c.blinking = false;
        assert!(!c.blinking);
        assert_eq!(c.position(), (4, 9));
        assert_eq!(c.style, CursorStyle::Underline);
        assert!(c.visible);
        assert_eq!(c.color, Some(Rgba::from_rgb_u8(10, 20, 30)));

        c.blinking = true;
        assert!(c.blinking);
        assert_eq!(c.position(), (4, 9));
        assert_eq!(c.style, CursorStyle::Underline);
    }

    // --- Clone ---

    #[test]
    fn test_cursor_state_clone() {
        let mut c = CursorState::at(15, 25);
        c.visible = false;
        c.style = CursorStyle::Bar;
        c.blinking = false;
        c.set_color(Some(Rgba::new(1.0, 1.0, 0.0, 0.5)));

        let cloned = c;
        assert_eq!(cloned.x, 15);
        assert_eq!(cloned.y, 25);
        assert!(!cloned.visible);
        assert_eq!(cloned.style, CursorStyle::Bar);
        assert!(!cloned.blinking);
        assert!(cloned.color.is_some());
    }

    // --- Debug ---

    #[test]
    fn test_cursor_state_debug() {
        let c = CursorState::new();
        let s = format!("{c:?}");
        assert_eq!(
            s,
            "CursorState { x: 0, y: 0, visible: true, style: Block, blinking: true, color: None }"
        );

        let mut moved = CursorState::at(3, 7);
        moved.visible = false;
        moved.style = CursorStyle::Bar;
        moved.blinking = false;
        let moved_s = format!("{moved:?}");
        assert_eq!(
            moved_s,
            "CursorState { x: 3, y: 7, visible: false, style: Bar, blinking: false, color: None }"
        );
        assert_ne!(s, moved_s);
    }

    // --- CursorStyle upstream names & CursorStyleOptions ---

    #[test]
    fn cursor_style_upstream_names_round_trip_and_reject_unknown() {
        let cases = [
            (CursorStyle::Block, "block"),
            (CursorStyle::Underline, "underline"),
            (CursorStyle::Bar, "line"),
        ];
        for (style, name) in cases {
            assert_eq!(style.as_upstream_name(), name);
            assert_eq!(CursorStyle::from_upstream_name(name), Some(style));
        }

        // Negative controls: non-upstream names must return None.
        assert_eq!(CursorStyle::from_upstream_name("bar"), None);
        assert_eq!(CursorStyle::from_upstream_name("BLOCK"), None);
        assert_eq!(CursorStyle::from_upstream_name("default"), None);
        assert_eq!(CursorStyle::from_upstream_name(""), None);
    }

    #[test]
    fn cursor_style_options_builders_and_state_conversions() {
        let default_opts = CursorStyleOptions::default();
        assert_eq!(default_opts.style, CursorStyle::Block);
        assert_eq!(default_opts.blinking, None);
        assert_eq!(default_opts.color, None);

        let red = Rgba::from_rgb_u8(255, 0, 0);
        let built = CursorStyleOptions::new(CursorStyle::Underline)
            .with_style(CursorStyle::Bar)
            .with_blinking(false)
            .with_color(red);
        assert_eq!(built.style, CursorStyle::Bar);
        assert_eq!(built.blinking, Some(false));
        assert_eq!(built.color, Some(red));
        assert_eq!(CursorStyle::from(built), CursorStyle::Bar);

        let cleared = built.without_color();
        assert_eq!(cleared.color, None);

        let from_style = CursorStyleOptions::from(CursorStyle::Underline);
        assert_eq!(from_style.style, CursorStyle::Underline);
        assert_eq!(from_style.blinking, None);
        assert_eq!(from_style.color, None);

        // CursorStyleOptions -> CursorState fills defaults for unspecified fields.
        let default_state = CursorState::from(from_style);
        assert_eq!(default_state.position(), (0, 0));
        assert!(default_state.visible, "fresh cursor state must be visible");
        assert_eq!(default_state.style, CursorStyle::Underline);
        assert!(
            default_state.blinking,
            "unspecified blinking must default to true"
        );
        assert_eq!(default_state.color, None);

        // Apply partial options: position, visibility, blinking, and existing color stay intact.
        let mut existing = CursorState::at(9, 4);
        existing.visible = false;
        existing.blinking = false;
        existing.set_color(Some(red));
        existing.apply_style_options(CursorStyleOptions::new(CursorStyle::Underline));
        assert_eq!(existing.position(), (9, 4));
        assert!(
            !existing.visible,
            "apply_style_options must not alter visibility"
        );
        assert_eq!(existing.style, CursorStyle::Underline);
        assert!(
            !existing.blinking,
            "blinking: None must preserve existing blinking=false"
        );
        assert_eq!(
            existing.color,
            Some(red),
            "color: None must preserve existing color"
        );

        // Round-trip CursorState -> CursorStyleOptions -> CursorState.
        let extracted = existing.style_options();
        assert_eq!(extracted, CursorStyleOptions::from(&existing));
        assert_eq!(extracted, CursorStyleOptions::from(existing));
        assert_eq!(extracted.style, CursorStyle::Underline);
        assert_eq!(extracted.blinking, Some(false));
        assert_eq!(extracted.color, Some(red));
    }
}

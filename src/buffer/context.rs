//! Drawing context with composable transforms for layout systems.
//!
//! `DrawContext` provides inherited positioning, clipping, and z-index
//! state for draw operations. It enables responsive layouts where child
//! elements are positioned relative to their parent without manual
//! coordinate math.
//!
//! # Example
//!
//! ```ignore
//! let ctx = DrawContext::new(80, 24)
//!     .with_position(Position::Pct(0.25, 0.10))
//!     .with_clip(0, 0, 40, 12);
//! buffer.draw_text_ctx(0, 0, "Hello", Style::default(), Some(&ctx));
//! ```

use crate::style::Style;

/// Positioning mode for draw operations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Position {
    /// Absolute cell coordinates.
    Absolute(u32, u32),
    /// Percentage of parent dimensions (0.0–1.0).
    Pct(f64, f64),
    /// Fraction of parent dimensions (numerator / denominator for x, y).
    Fraction((u32, u32), (u32, u32)),
}

impl Position {
    /// Resolve this position to absolute coordinates given parent dimensions.
    #[must_use]
    pub fn resolve(self, parent_w: u32, parent_h: u32) -> (u32, u32) {
        match self {
            Self::Absolute(x, y) => (x, y),
            Self::Pct(x_pct, y_pct) => {
                let x = (x_pct.clamp(0.0, 1.0) * (parent_w.saturating_sub(1)) as f64) as u32;
                let y = (y_pct.clamp(0.0, 1.0) * (parent_h.saturating_sub(1)) as f64) as u32;
                (x, y)
            }
            Self::Fraction((nx, dx), (ny, dy)) => {
                let x = (parent_w.saturating_sub(1) * nx)
                    .checked_div(dx)
                    .unwrap_or(0);
                let y = (parent_h.saturating_sub(1) * ny)
                    .checked_div(dy)
                    .unwrap_or(0);
                (x, y)
            }
        }
    }
}

/// Clipping rectangle within a draw context.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClipRect {
    /// Left column of the clip rectangle, in cells.
    pub x: u32,
    /// Top row of the clip rectangle, in cells.
    pub y: u32,
    /// Width in cells; points at or past `x + width` are clipped.
    pub width: u32,
    /// Height in rows; points at or past `y + height` are clipped.
    pub height: u32,
}

impl ClipRect {
    /// Create a new clip rectangle.
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Composable drawing context with inherited transforms.
///
/// A `DrawContext` chains positioning, clipping, z-index, and style
/// inheritance. Child elements resolve their coordinates relative to
/// the parent context.
#[derive(Clone, Debug)]
pub struct DrawContext {
    /// Viewport dimensions this context operates within.
    pub viewport_w: u32,
    /// Viewport height in rows; `viewport_w` above is the width in cells.
    pub viewport_h: u32,
    /// Inherited position offset. Children draw relative to this.
    pub offset: Position,
    /// Optional clipping rectangle within the viewport.
    pub clip: Option<ClipRect>,
    /// Z-index for layer ordering (higher = on top).
    pub z_index: i32,
    /// Inherited style applied to all children.
    pub inherited_style: Style,
}

impl DrawContext {
    /// Create a new root context for the given viewport dimensions.
    #[must_use]
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        Self {
            viewport_w,
            viewport_h,
            offset: Position::Absolute(0, 0),
            clip: None,
            z_index: 0,
            inherited_style: Style::default(),
        }
    }

    /// Create a child context with an additional position offset.
    #[must_use]
    pub fn with_position(mut self, position: Position) -> Self {
        self.offset = position;
        self
    }

    /// Create a child context with a clipping rectangle.
    #[must_use]
    pub fn with_clip(mut self, x: u32, y: u32, width: u32, height: u32) -> Self {
        self.clip = Some(ClipRect::new(x, y, width, height));
        self
    }

    /// Create a child context with a z-index.
    #[must_use]
    pub const fn with_z_index(mut self, z: i32) -> Self {
        self.z_index = z;
        self
    }

    /// Create a child context with inherited style.
    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.inherited_style = style;
        self
    }

    /// Resolve a draw coordinate through this context.
    #[must_use]
    pub fn resolve(&self, local_x: u32, local_y: u32) -> (u32, u32) {
        let (ox, oy) = self.offset.resolve(self.viewport_w, self.viewport_h);
        (ox.saturating_add(local_x), oy.saturating_add(local_y))
    }

    /// Check if a point is within the clip bounds.
    #[must_use]
    pub fn is_visible(&self, x: u32, y: u32) -> bool {
        self.clip.as_ref().is_none_or(|clip| {
            x >= clip.x
                && x < clip.x.saturating_add(clip.width)
                && y >= clip.y
                && y < clip.y.saturating_add(clip.height)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_absolute() {
        let pos = Position::Absolute(10, 20);
        assert_eq!(pos.resolve(100, 50), (10, 20));
    }

    #[test]
    fn position_pct() {
        let pos = Position::Pct(0.5, 0.25);
        assert_eq!(pos.resolve(100, 40), (49, 9));
        assert_eq!(Position::Pct(0.0, 0.0).resolve(100, 40), (0, 0));
        assert_eq!(Position::Pct(1.0, 1.0).resolve(100, 40), (99, 39));
        assert_eq!(Position::Pct(0.5, 0.5).resolve(1, 1), (0, 0));
        assert_ne!(
            pos.resolve(100, 40),
            Position::Pct(0.25, 0.5).resolve(100, 40)
        );
    }

    #[test]
    fn position_pct_clamped() {
        let pos = Position::Pct(2.0, -1.0);
        let (x, y) = pos.resolve(100, 40);
        assert_eq!(x, 99); // clamped to 1.0
        assert_eq!(y, 0); // clamped to 0.0
        assert_eq!(
            pos.resolve(100, 40),
            Position::Pct(1.0, 0.0).resolve(100, 40)
        );
        assert_eq!(Position::Pct(-0.5, 3.5).resolve(100, 40), (0, 39));
        assert_eq!(Position::Pct(2.0, 2.0).resolve(0, 0), (0, 0));
    }

    #[test]
    fn position_fraction() {
        let pos = Position::Fraction((1, 2), (3, 4));
        let (x, y) = pos.resolve(100, 40);
        assert_eq!(x, 49); // 99 * 1 / 2 = 49
        assert_eq!(y, 29); // 39 * 3 / 4 = 29
        assert_eq!(
            Position::Fraction((1, 1), (1, 1)).resolve(100, 40),
            (99, 39)
        );
        assert_eq!(Position::Fraction((1, 0), (3, 0)).resolve(100, 40), (0, 0));
        assert_eq!(
            Position::Fraction((1, 4), (1, 2)).resolve(100, 40),
            (24, 19)
        );
    }

    #[test]
    fn draw_context_resolve() {
        let ctx = DrawContext::new(80, 24).with_position(Position::Absolute(10, 5));
        assert_eq!(ctx.resolve(0, 0), (10, 5));
        assert_eq!(ctx.resolve(3, 2), (13, 7));
    }

    #[test]
    fn draw_context_clip_visibility() {
        let ctx = DrawContext::new(80, 24).with_clip(10, 5, 30, 10);
        assert!(ctx.is_visible(10, 5));
        assert!(ctx.is_visible(39, 14));
        assert!(!ctx.is_visible(9, 5));
        assert!(!ctx.is_visible(40, 5));
    }
}

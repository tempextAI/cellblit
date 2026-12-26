//! `ArrowRenderable`: one cell that shows an arrow glyph.
//!
//! Port of upstream `ArrowOptions` and `ArrowRenderable` (`ScrollBar.ts`
//! lines 307-423, @opentui/core 0.5.14). A scroll bar uses two of them as its
//! start and end buttons; an application can also use one on its own.
//!
//! # Defaults
//!
//! The glyphs are `▲`, `▼`, `◀` and `▶` (`:339-345`). The foreground is opaque
//! white, the background fully transparent, and no attributes are set
//! (`:335-337`). [`ArrowOptions::arrow_chars`] replaces any of the four
//! glyphs.
//!
//! # Width
//!
//! With no width option, or a width of 0, the arrow's width is
//! [`display_width`] of its glyph, as upstream's `if (!options.width)` sets
//! `stringWidth` of the glyph (`:347-349`). The width follows the global
//! width method: the default glyphs are ambiguous-width characters, 1 cell
//! wide under the default method and 2 under the East Asian Width method.
//! Which method upstream's `stringWidth` matches is not shown in its source.
//! The height is left as given.
//!
//! # Drawing
//!
//! [`Renderable::render`] draws the glyph at `(left, top)` with the
//! foreground, background and attributes, through
//! [`OptimizedBuffer::draw_text`], as upstream draws with `drawText`
//! (`:404-407`). The whole glyph string is drawn, grapheme by grapheme, and
//! each cell is blended, so the transparent default background lets the cell
//! below show through. Whether upstream's `drawText` blends the background
//! is not shown in its source.
//!
//! # Differences from upstream
//!
//! - Upstream's `getArrowChar` returns `"?"` for an unknown direction
//!   (`:419-420`). [`ArrowDirection`] is a closed set, so no such case exists.
//! - Colors are [`Rgba`] values; upstream also takes color strings, which
//!   [`Rgba::from_hex`] parses. Attributes are [`TextAttributes`], where
//!   upstream takes a number.

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::style::{Style, TextAttributes};
use crate::unicode::display_width;

/// Upstream default foreground, `RGBA.fromValues(1, 1, 1, 1)`.
const DEFAULT_FOREGROUND: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
/// Upstream default background, `RGBA.fromValues(0, 0, 0, 0)`.
const DEFAULT_BACKGROUND: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.0);

/// Which way an arrow points: upstream's `"up" | "down" | "left" | "right"`.
///
/// The set is closed, as upstream's is, so the enum is exhaustive and a
/// caller can match on it without a wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArrowDirection {
    /// Points up. Default glyph `▲`.
    Up,
    /// Points down. Default glyph `▼`.
    Down,
    /// Points left. Default glyph `◀`.
    Left,
    /// Points right. Default glyph `▶`.
    Right,
}

/// Glyph overrides for an arrow: upstream's `arrowChars` option.
///
/// A `Some` replaces the glyph for that direction; a `None` keeps the
/// current one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArrowChars {
    /// Glyph for [`ArrowDirection::Up`].
    pub up: Option<String>,
    /// Glyph for [`ArrowDirection::Down`].
    pub down: Option<String>,
    /// Glyph for [`ArrowDirection::Left`].
    pub left: Option<String>,
    /// Glyph for [`ArrowDirection::Right`].
    pub right: Option<String>,
}

/// Options for an [`ArrowRenderable`]: upstream `ArrowOptions`.
///
/// `#[non_exhaustive]`: start from [`ArrowOptions::new`] and set the rest
/// with the `with_*` methods or by assigning the public fields.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ArrowOptions {
    /// Shared retained options: id, position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// Which way the arrow points. Required, as upstream.
    pub direction: ArrowDirection,
    /// Glyph color. Default opaque white.
    pub foreground_color: Rgba,
    /// Cell background. Default fully transparent.
    pub background_color: Rgba,
    /// Text attributes. Default none.
    pub attributes: TextAttributes,
    /// Glyph overrides, merged over the defaults.
    pub arrow_chars: ArrowChars,
}

impl ArrowOptions {
    /// Options for an arrow pointing `direction`, with every other option at
    /// upstream's default.
    #[must_use]
    pub fn new(direction: ArrowDirection) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            direction,
            foreground_color: DEFAULT_FOREGROUND,
            background_color: DEFAULT_BACKGROUND,
            attributes: TextAttributes::empty(),
            arrow_chars: ArrowChars::default(),
        }
    }

    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the glyph color.
    #[must_use]
    pub fn with_foreground_color(mut self, color: Rgba) -> Self {
        self.foreground_color = color;
        self
    }

    /// Set the cell background.
    #[must_use]
    pub fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = color;
        self
    }

    /// Set the text attributes.
    #[must_use]
    pub fn with_attributes(mut self, attributes: TextAttributes) -> Self {
        self.attributes = attributes;
        self
    }

    /// Set the glyph overrides.
    #[must_use]
    pub fn with_arrow_chars(mut self, arrow_chars: ArrowChars) -> Self {
        self.arrow_chars = arrow_chars;
        self
    }
}

/// The four glyphs in use, after the overrides are merged.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Glyphs {
    up: String,
    down: String,
    left: String,
    right: String,
}

impl Glyphs {
    /// Upstream `{ ...this._arrowChars, ...value }`: each `Some` replaces.
    fn merge(&mut self, overrides: ArrowChars) {
        let ArrowChars {
            up,
            down,
            left,
            right,
        } = overrides;
        if let Some(up) = up {
            self.up = up;
        }
        if let Some(down) = down {
            self.down = down;
        }
        if let Some(left) = left {
            self.left = left;
        }
        if let Some(right) = right {
            self.right = right;
        }
    }

    /// Upstream `getArrowChar`.
    fn get(&self, direction: ArrowDirection) -> &str {
        match direction {
            ArrowDirection::Up => &self.up,
            ArrowDirection::Down => &self.down,
            ArrowDirection::Left => &self.left,
            ArrowDirection::Right => &self.right,
        }
    }
}

impl Default for Glyphs {
    fn default() -> Self {
        Self {
            up: "▲".to_owned(),
            down: "▼".to_owned(),
            left: "◀".to_owned(),
            right: "▶".to_owned(),
        }
    }
}

/// A retained arrow: upstream `ArrowRenderable`.
pub struct ArrowRenderable {
    /// Shared retained state: position, size, visibility, and the rest.
    pub state: RenderableState,
    direction: ArrowDirection,
    foreground_color: Rgba,
    background_color: Rgba,
    attributes: TextAttributes,
    glyphs: Glyphs,
}

impl fmt::Debug for ArrowRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArrowRenderable")
            .field("state", &self.state)
            .field("direction", &self.direction)
            .field("foreground_color", &self.foreground_color)
            .field("background_color", &self.background_color)
            .field("attributes", &self.attributes)
            .field("glyphs", &self.glyphs)
            .finish()
    }
}

impl ArrowRenderable {
    /// Create an arrow from its options.
    #[must_use]
    pub fn new(options: ArrowOptions) -> Self {
        let ArrowOptions {
            renderable,
            direction,
            foreground_color,
            background_color,
            attributes,
            arrow_chars,
        } = options;
        let mut glyphs = Glyphs::default();
        glyphs.merge(arrow_chars);
        let mut state = options_to_state_with_default_id(renderable);
        if state.width.is_none_or(|width| width == 0) {
            let width = display_width(glyphs.get(direction));
            state.width = Some(u32::try_from(width).unwrap_or(u32::MAX));
        }
        Self {
            state,
            direction,
            foreground_color,
            background_color,
            attributes,
            glyphs,
        }
    }

    /// Which way the arrow points.
    #[must_use]
    pub const fn direction(&self) -> ArrowDirection {
        self.direction
    }

    /// Point the arrow `direction`. A change marks the arrow dirty. The width
    /// is not measured again, as upstream measures it only when constructed.
    pub fn set_direction(&mut self, direction: ArrowDirection) {
        if self.direction != direction {
            self.direction = direction;
            self.mark_dirty();
        }
    }

    /// The glyph color.
    #[must_use]
    pub const fn foreground_color(&self) -> Rgba {
        self.foreground_color
    }

    /// Set the glyph color. A change marks the arrow dirty.
    pub fn set_foreground_color(&mut self, color: Rgba) {
        if self.foreground_color != color {
            self.foreground_color = color;
            self.mark_dirty();
        }
    }

    /// The cell background.
    #[must_use]
    pub const fn background_color(&self) -> Rgba {
        self.background_color
    }

    /// Set the cell background. A change marks the arrow dirty.
    pub fn set_background_color(&mut self, color: Rgba) {
        if self.background_color != color {
            self.background_color = color;
            self.mark_dirty();
        }
    }

    /// The text attributes.
    #[must_use]
    pub const fn attributes(&self) -> TextAttributes {
        self.attributes
    }

    /// Set the text attributes. A change marks the arrow dirty.
    pub fn set_attributes(&mut self, attributes: TextAttributes) {
        if self.attributes != attributes {
            self.attributes = attributes;
            self.mark_dirty();
        }
    }

    /// Merge `arrow_chars` into the current glyphs and mark the arrow dirty,
    /// as upstream's `arrowChars` setter does (`:396-402`).
    pub fn set_arrow_chars(&mut self, arrow_chars: ArrowChars) {
        self.glyphs.merge(arrow_chars);
        self.mark_dirty();
    }
}

impl Renderable for ArrowRenderable {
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

    /// Upstream `renderSelf`: the glyph at `(left, top)`. A cell outside the
    /// buffer is skipped.
    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let glyph = self.glyphs.get(self.direction);
        let (Ok(x), Ok(y)) = (
            u32::try_from(self.state.left),
            u32::try_from(self.state.top),
        ) else {
            return;
        };
        let opacity = self.state.opacity;
        if opacity < 1.0 {
            buffer.push_opacity(opacity);
        }
        let style = Style::fg(self.foreground_color)
            .with_bg(self.background_color)
            .with_attributes(self.attributes);
        buffer.draw_text(x, y, glyph, style);
        if opacity < 1.0 {
            buffer.pop_opacity();
        }
    }

    /// `render` applies the opacity itself, so the render commands push none
    /// and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }
}

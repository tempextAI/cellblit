//! BoxRenderable — renders a bordered box with optional title, fill, and children.

use crate::buffer::{
    BORDER_CHARS, BorderCharacters, BorderCharsRecord, BorderSides, BorderStyle, BoxBorderGlyphs,
    BoxOptions, BoxSideColors, BoxSideStyles, BoxSides, BoxStyle, OptimizedBuffer, TitleAlign,
};
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, draw_at_signed_origin, options_to_state,
    rect_from_box,
};
use crate::style::Style;

/// Border style matching upstream opentui.
///
/// This is wider than upstream's four-name [`BorderStyle`]: `Round` is
/// upstream's `"rounded"`, `Bold` is `"heavy"`, and `Ascii` and `None` have
/// no upstream name. Convert an upstream style, such as the result of
/// `parse_border_style`, with `BoxBorderStyle::from`, and convert back with
/// `BorderStyle::try_from`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxBorderStyle {
    /// Single-line box-drawing characters; the default.
    #[default]
    Single,
    /// Double-line box-drawing characters.
    Double,
    /// Single lines with rounded corners, upstream's `"rounded"`.
    Round,
    /// Heavy-line box-drawing characters, upstream's `"heavy"`.
    Bold,
    /// ASCII `+` corners, `-` horizontal edges and `|` vertical edges.
    Ascii,
    /// No preset border: the box draws a border only when a custom border is set, with single-line characters for the parts it leaves out.
    None,
}

impl From<BorderStyle> for BoxBorderStyle {
    fn from(style: BorderStyle) -> Self {
        match style {
            BorderStyle::Single => Self::Single,
            BorderStyle::Double => Self::Double,
            BorderStyle::Rounded => Self::Round,
            BorderStyle::Heavy => Self::Bold,
        }
    }
}

/// Convert a retained box style to its upstream name. `Ascii` and `None`
/// have no upstream name; the error returns the style unchanged.
impl TryFrom<BoxBorderStyle> for BorderStyle {
    type Error = BoxBorderStyle;

    fn try_from(style: BoxBorderStyle) -> Result<Self, Self::Error> {
        match style {
            BoxBorderStyle::Single => Ok(Self::Single),
            BoxBorderStyle::Double => Ok(Self::Double),
            BoxBorderStyle::Round => Ok(Self::Rounded),
            BoxBorderStyle::Bold => Ok(Self::Heavy),
            BoxBorderStyle::Ascii | BoxBorderStyle::None => Err(style),
        }
    }
}

impl BorderCharsRecord {
    /// Upstream's `BorderChars[style]`: the entry for a retained box style.
    ///
    /// `Round` reads upstream's `rounded` entry and `Bold` reads `heavy`.
    /// `Ascii` and `None` are not keys of upstream's record, so they return
    /// `None`, where upstream reads `undefined`.
    #[must_use]
    pub fn get(&self, style: BoxBorderStyle) -> Option<&BorderCharacters> {
        BorderStyle::try_from(style)
            .ok()
            .map(|style| self.for_style(style))
    }
}

impl BoxBorderStyle {
    /// Return the matching upstream `BorderChars` entry when one exists.
    #[must_use]
    pub fn border_characters(self) -> Option<BorderCharacters> {
        BorderStyle::try_from(self)
            .ok()
            .map(|style| BORDER_CHARS.for_style(style).clone())
    }

    fn to_box_style(self, style: Style) -> Option<BoxStyle> {
        match self {
            Self::Single => Some(BoxStyle::single(style)),
            Self::Double => Some(BoxStyle::double(style)),
            Self::Round => Some(BoxStyle::rounded(style)),
            Self::Bold => Some(BoxStyle::heavy(style)),
            Self::Ascii => Some(BoxStyle::ascii(style)),
            Self::None => None,
        }
    }
}

/// Options specific to BoxRenderable.
#[derive(Clone, Debug, Default)]
pub struct BoxWidgetOptions {
    /// Background color; it fills the whole box when `should_fill` is true, else it colors only the border cells. `None` leaves the background unchanged.
    pub background_color: Option<Rgba>,
    /// Whether to draw the border; `false` by default.
    pub border: bool,
    /// Preset border characters; [`BoxBorderStyle::Single`] by default.
    pub border_style: BoxBorderStyle,
    /// Border foreground color; `None` draws the border white.
    pub border_color: Option<Rgba>,
    /// Text drawn in the top border row; it shows only when the border and its top side are on and the box is at least 4 cells wider than the title.
    pub title: Option<String>,
    /// Title foreground color; `None` uses the border color.
    pub title_color: Option<Rgba>,
    /// Title position in the top border; left, 2 cells from the corner, by default.
    pub title_alignment: TitleAlign,
    /// Whether to fill the whole box area with `background_color`; `false` by default.
    pub should_fill: bool,
}

impl BoxWidgetOptions {
    /// Set whether to draw the border.
    #[must_use]
    pub const fn with_border(mut self, border: bool) -> Self {
        self.border = border;
        self
    }

    /// Set the preset border style (also enables the border).
    #[must_use]
    pub const fn with_border_style(mut self, border_style: BoxBorderStyle) -> Self {
        self.border = true;
        self.border_style = border_style;
        self
    }

    /// Set the border foreground color.
    #[must_use]
    pub const fn with_border_color(mut self, color: Rgba) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Set the background color.
    #[must_use]
    pub const fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = Some(color);
        self
    }

    /// Set the top-border title text (also enables the border).
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.border = true;
        self.title = Some(title.into());
        self
    }

    /// Set the title foreground color.
    #[must_use]
    pub const fn with_title_color(mut self, color: Rgba) -> Self {
        self.title_color = Some(color);
        self
    }

    /// Set the title alignment in the top border.
    #[must_use]
    pub const fn with_title_alignment(mut self, alignment: TitleAlign) -> Self {
        self.title_alignment = alignment;
        self
    }

    /// Set whether to fill the interior with `background_color`.
    #[must_use]
    pub const fn with_should_fill(mut self, should_fill: bool) -> Self {
        self.should_fill = should_fill;
        self
    }
}

/// A custom border character cannot occupy exactly one terminal cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidBorderGlyph(pub char);

impl std::fmt::Display for InvalidBorderGlyph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "border glyph {:?} must be a printable one-cell character",
            self.0
        )
    }
}

impl std::error::Error for InvalidBorderGlyph {}

/// A renderable that draws a bordered box with optional title and background fill.
///
/// # Focus lives in the application, not here
///
/// This type used to carry `focused`/`focusable` state and pick a different
/// border color while focused. Focus is an application concept — which element
/// input is directed at — and this is a renderer-first crate: the box draws a
/// border in the color it is given. An application that highlights the focused
/// element owns the focus state and calls
/// [`set_border_color`](Self::set_border_color) when it moves, which also
/// leaves it free to signal focus some other way (title, fill, attributes).
#[derive(Debug)]
pub struct BoxRenderable {
    /// Shared renderable state: ID, position, size, visibility and children. Width and height of `None` draw as 1 cell; the box does not move or clip its children.
    pub state: RenderableState,
    box_opts: BoxWidgetOptions,
    sides: BoxSides,
    custom_border: Option<BoxBorderGlyphs>,
    side_colors: BoxSideColors,
    side_styles: BoxSideStyles,
}

impl BoxRenderable {
    /// Create a box with the ID `id`, which replaces any ID in `options`. All four border sides are on and no custom border is set.
    pub fn new(
        id: impl Into<String>,
        options: RenderableOptions,
        box_opts: BoxWidgetOptions,
    ) -> Self {
        let mut state = options_to_state(options);
        state.id = id.into();
        Self {
            state,
            box_opts,
            sides: BoxSides::default(),
            custom_border: None,
            side_colors: BoxSideColors::new(),
            side_styles: BoxSideStyles::new(),
        }
    }

    /// Set the title text and mark the box for a repaint; the title shows only with the border on.
    pub fn set_title(&mut self, title: impl Into<String>) {
        self.box_opts.title = Some(title.into());
        self.mark_dirty();
    }

    /// Turn the border on or off and mark the box for a repaint.
    pub fn set_border(&mut self, border: bool) {
        self.box_opts.border = border;
        self.mark_dirty();
    }

    /// Choose visible sides; the border must also be enabled with `set_border`.
    pub fn set_border_sides(&mut self, sides: BoxSides) {
        self.sides = sides;
        self.mark_dirty();
    }

    /// Set custom corner and edge characters, or restore the selected preset.
    ///
    /// Only the characters are used; colors still come from the box options.
    /// Invalid characters leave the current border unchanged.
    pub fn set_custom_border(
        &mut self,
        border: Option<BoxStyle>,
    ) -> Result<(), InvalidBorderGlyph> {
        self.set_custom_border_glyphs(border.as_ref().map(BoxBorderGlyphs::from))
    }

    /// Override some border characters, or restore the selected border preset.
    ///
    /// An absent character falls back to the preset named by
    /// [`BoxWidgetOptions::border_style`], so overriding two characters keeps
    /// the other four. Corners apply only where two sides meet; a vertical-only
    /// side uses its vertical character at both endpoints. Invalid characters
    /// preserve the old border.
    ///
    /// Upstream's `customBorderChars` is a [`BorderCharacters`] table; pass it
    /// as `Some(BoxBorderGlyphs::from(&chars))`.
    pub fn set_custom_border_glyphs(
        &mut self,
        border: Option<BoxBorderGlyphs>,
    ) -> Result<(), InvalidBorderGlyph> {
        if let Some(border) = &border {
            for ch in [
                border.top_left,
                border.top_right,
                border.bottom_left,
                border.bottom_right,
                border.horizontal,
                border.vertical,
            ]
            .into_iter()
            .flatten()
            {
                if crate::unicode::is_terminal_control(ch)
                    || crate::unicode::display_width_char(ch) != 1
                {
                    return Err(InvalidBorderGlyph(ch));
                }
            }
        }
        self.custom_border = border;
        self.mark_dirty();
        Ok(())
    }

    /// Set the border color, or `None` to fall back to white.
    pub fn set_border_color(&mut self, color: Option<Rgba>) {
        self.box_opts.border_color = color;
        self.mark_dirty();
    }

    /// The border color from the options or [`set_border_color`](Self::set_border_color); `None` means the border draws white.
    #[must_use]
    pub fn border_color(&self) -> Option<Rgba> {
        self.box_opts.border_color
    }

    /// Replace all per-side border colour overrides (`anomalyco/opentui` PR #2114/#2115).
    pub fn set_border_side_colors(&mut self, colors: BoxSideColors) {
        if self.side_colors != colors {
            self.side_colors = colors;
            self.mark_dirty();
        }
    }

    /// Current per-side border colour overrides.
    #[must_use]
    pub const fn border_side_colors(&self) -> BoxSideColors {
        self.side_colors
    }

    /// Set or clear the colour override for one border side.
    pub fn set_border_color_for(&mut self, side: BorderSides, color: Option<Rgba>) {
        if self.side_colors.get(side) != color {
            self.side_colors.set(side, color);
            self.mark_dirty();
        }
    }

    /// Colour override for one border side, if set.
    #[must_use]
    pub const fn border_color_for(&self, side: BorderSides) -> Option<Rgba> {
        self.side_colors.get(side)
    }

    /// Replace all per-side border style overrides (`anomalyco/opentui` PR #2114/#2115).
    pub fn set_border_side_styles(&mut self, styles: BoxSideStyles) {
        if self.side_styles != styles {
            self.side_styles = styles;
            self.mark_dirty();
        }
    }

    /// Current per-side border style overrides.
    #[must_use]
    pub const fn border_side_styles(&self) -> BoxSideStyles {
        self.side_styles
    }

    /// Set or clear the style override for one border side.
    pub fn set_border_style_for(&mut self, side: BorderSides, style: Option<BorderStyle>) {
        if self.side_styles.get(side) != style {
            self.side_styles.set(side, style);
            self.mark_dirty();
        }
    }

    /// Style override for one border side, if set.
    #[must_use]
    pub const fn border_style_for(&self, side: BorderSides) -> Option<BorderStyle> {
        self.side_styles.get(side)
    }

    /// Set the fill background color, or `None` to leave the interior unfilled.
    pub fn set_background_color(&mut self, color: Option<Rgba>) {
        self.box_opts.background_color = color;
        self.mark_dirty();
    }

    /// The fill background color from options or [`set_background_color`](Self::set_background_color).
    #[must_use]
    pub fn background_color(&self) -> Option<Rgba> {
        self.box_opts.background_color
    }

    fn border_style(&self) -> Style {
        let color = self.box_opts.border_color.unwrap_or(Rgba::WHITE);
        Style {
            fg: Some(color),
            bg: if self.box_opts.should_fill {
                None
            } else {
                self.box_opts.background_color
            },
            attributes: crate::style::TextAttributes::empty(),
        }
    }
}

impl Renderable for BoxRenderable {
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

    fn hit_rect(&self, _frame_width: u32, _frame_height: u32) -> Option<Rect> {
        rect_from_box(
            self.state.left,
            self.state.top,
            self.state.width.unwrap_or(1),
            self.state.height.unwrap_or(1),
        )
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let width = self.state.width.unwrap_or(1);
        let height = self.state.height.unwrap_or(1);

        if width == 0 || height == 0 {
            return;
        }

        draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            width,
            height,
            |buffer, x, y| self.draw_box(buffer, x, y, width, height),
        );
    }
}

impl BoxRenderable {
    fn draw_box(&self, buffer: &mut OptimizedBuffer, x: u32, y: u32, width: u32, height: u32) {
        // Background fill
        if self.box_opts.should_fill {
            if let Some(bg) = self.box_opts.background_color {
                buffer.fill_box_rect(x, y, width, height, bg);
            }
        }

        // Border
        if self.box_opts.border {
            let style = self.border_style();

            if let Some(box_style) = self.box_opts.border_style.to_box_style(style).or_else(|| {
                (self.custom_border.is_some() || !self.side_styles.is_empty())
                    .then(|| BoxStyle::single(style))
            }) {
                let preset = BoxBorderGlyphs::from(&box_style);
                let opts = BoxOptions {
                    style: box_style,
                    sides: self.sides,
                    fill: None,
                    title: self.box_opts.title.clone(),
                    title_align: self.box_opts.title_alignment,
                };

                if self.side_colors.is_empty() && self.side_styles.is_empty() {
                    let glyphs = self
                        .custom_border
                        .map_or(preset, |custom| custom.or(preset));
                    crate::buffer::draw_box_with_glyphs(
                        buffer,
                        x,
                        y,
                        width,
                        height,
                        opts,
                        self.box_opts.title_color,
                        glyphs,
                    );
                } else {
                    let base_border_style = BorderStyle::try_from(self.box_opts.border_style).ok();
                    crate::buffer::draw_box_with_side_overrides(
                        buffer,
                        x,
                        y,
                        width,
                        height,
                        opts,
                        self.box_opts.title_color,
                        preset,
                        self.custom_border,
                        base_border_style,
                        self.side_styles,
                        self.side_colors,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellContent;

    #[test]
    fn test_box_renderable_basic() {
        let mut buf = OptimizedBuffer::new(80, 24);
        let bbox = BoxRenderable::new(
            "box1",
            RenderableOptions {
                left: 5,
                top: 3,
                width: Some(20),
                height: Some(5),
                ..Default::default()
            },
            BoxWidgetOptions {
                border: true,
                border_style: BoxBorderStyle::Single,
                border_color: Some(Rgba::WHITE),
                ..Default::default()
            },
        );
        bbox.render(&mut buf, 0.0);

        assert_ne!(
            buf.get(5, 3).map(|cell| cell.content),
            Some(CellContent::Empty)
        );
    }

    #[test]
    fn test_box_renderable_with_title() {
        let mut buf = OptimizedBuffer::new(80, 24);
        let title_color = Rgba::from_rgb_u8(255, 255, 0);
        let bbox = BoxRenderable::new(
            "box2",
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(30),
                height: Some(5),
                ..Default::default()
            },
            BoxWidgetOptions {
                border: true,
                title: Some("My Box".into()),
                title_color: Some(title_color),
                ..Default::default()
            },
        );
        bbox.render(&mut buf, 0.0);

        let top_row: String = (0..30)
            .filter_map(|x| buf.get(x, 0).and_then(|c| c.content.as_char()))
            .collect();
        assert_eq!(top_row, "┌─My Box─────────────────────┐");
        assert_eq!(buf.get(2, 0).map(|c| c.fg), Some(title_color));
        assert_eq!(buf.get(7, 0).map(|c| c.fg), Some(title_color));
        assert_eq!(buf.get(0, 0).map(|c| c.fg), Some(Rgba::WHITE));
        assert_eq!(buf.get(8, 0).map(|c| c.fg), Some(Rgba::WHITE));
        assert_ne!(buf.get(0, 0).map(|c| c.fg), Some(title_color));
    }

    #[test]
    fn test_box_renderable_background_fill() {
        let mut buf = OptimizedBuffer::new(80, 24);
        let fill_color = Rgba::from_rgb_u8(50, 50, 50);
        let bbox = BoxRenderable::new(
            "box3",
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(10),
                height: Some(3),
                ..Default::default()
            },
            BoxWidgetOptions {
                should_fill: true,
                background_color: Some(fill_color),
                border: false,
                ..Default::default()
            },
        );
        bbox.render(&mut buf, 0.0);

        assert_eq!(buf.get(5, 1).map(|cell| cell.bg), Some(fill_color));
    }

    /// The border color is a drawing property the application drives; the box
    /// keeps no focus state of its own. An application that highlights the
    /// focused element sets the color when focus moves.
    #[test]
    fn border_color_is_settable_and_drives_the_drawn_border() {
        let mut buf = OptimizedBuffer::new(20, 5);
        let highlight = Rgba::from_rgb_u8(0, 170, 255);
        let mut bbox = BoxRenderable::new(
            "box4",
            RenderableOptions {
                width: Some(10),
                height: Some(3),
                ..Default::default()
            },
            BoxWidgetOptions {
                border: true,
                ..Default::default()
            },
        );

        bbox.render(&mut buf, 0.0);
        assert_eq!(buf.get(0, 0).map(|cell| cell.fg), Some(Rgba::WHITE));
        assert_eq!(bbox.border_color(), None);

        bbox.set_border_color(Some(highlight));
        bbox.render(&mut buf, 0.0);

        assert_eq!(buf.get(0, 0).map(|cell| cell.fg), Some(highlight));
        assert!(bbox.is_dirty(), "a color change must request a repaint");
    }

    /// GH #41 (upstream PR #1797): a partly off-screen box places its title
    /// against its own edges, not against its visible region, for every alignment.
    #[test]
    fn offscreen_box_title_aligns_against_box_edges_for_all_alignments() {
        for align in [TitleAlign::Left, TitleAlign::Center, TitleAlign::Right] {
            let make = |left: i32| {
                BoxRenderable::new(
                    "titled",
                    RenderableOptions {
                        left,
                        top: 0,
                        width: Some(14),
                        height: Some(3),
                        ..Default::default()
                    },
                    BoxWidgetOptions {
                        border: true,
                        title: Some("Title".to_owned()),
                        title_alignment: align,
                        ..Default::default()
                    },
                )
            };

            // Full reference rendered fully on screen at left = 10 in a 40-wide buffer.
            let mut full = OptimizedBuffer::new(40, 3);
            make(10).render(&mut full, 0.0);

            // Partly off the left edge (left = -3 in a 20-wide buffer).
            let mut left_off = OptimizedBuffer::new(20, 3);
            make(-3).render(&mut left_off, 0.0);
            for x in 0..11u32 {
                assert_eq!(
                    left_off.get(x, 0).map(|c| c.content),
                    full.get(x + 13, 0).map(|c| c.content),
                    "align={align:?} left=-3 mismatch at col {x}"
                );
            }

            // Partly off the right edge (left = 12, width = 14 in a 20-wide buffer).
            let mut right_off = OptimizedBuffer::new(20, 3);
            make(12).render(&mut right_off, 0.0);
            for x in 12..20u32 {
                assert_eq!(
                    right_off.get(x, 0).map(|c| c.content),
                    full.get(10 + (x - 12), 0).map(|c| c.content),
                    "align={align:?} left=12 mismatch at col {x}"
                );
            }
        }
    }
}

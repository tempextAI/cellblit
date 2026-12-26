//! Options and units of [`ScrollBarRenderable`](super::ScrollBarRenderable):
//! upstream `ScrollUnit`, `ScrollBarOptions` and the `arrowOptions` and
//! `trackOptions` shapes (`ScrollBar.ts:10-18`). Line numbers refer to
//! `ScrollBar.ts` in `@opentui/core` 0.5.14.

use std::fmt;

use crate::color::Rgba;
use crate::retained::arrow::ArrowChars;
use crate::retained::base::RenderableOptions;
use crate::retained::slider::SliderOrientation;
use crate::style::TextAttributes;

/// The unit of a [`ScrollBarRenderable::scroll_by`](super::ScrollBarRenderable::scroll_by) delta: upstream
/// `ScrollUnit`.
///
/// The set is closed, as upstream's is, so the enum is exhaustive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollUnit {
    /// Cells. Upstream's default unit.
    #[default]
    Absolute,
    /// Multiples of the viewport size.
    Viewport,
    /// Multiples of the scroll size.
    Content,
    /// Multiples of the scroll step, which is 1 when unset.
    Step,
}

/// Called with the new position each time the bar's slider value changes.
pub type ScrollBarChangeCallback = Box<dyn FnMut(f64)>;

/// Arrow options for a [`ScrollBarRenderable`](super::ScrollBarRenderable): upstream `arrowOptions`,
/// `Omit<ArrowOptions, "direction">`.
///
/// Each field is optional; `None` leaves the arrow's value as it is.
/// `#[non_exhaustive]`: start from [`ScrollBarArrowOptions::new`] and set the
/// rest with the `with_*` methods or by assigning the public fields.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollBarArrowOptions {
    /// Glyph color.
    pub foreground_color: Option<Rgba>,
    /// Cell background.
    pub background_color: Option<Rgba>,
    /// Text attributes.
    pub attributes: Option<TextAttributes>,
    /// Glyph overrides, merged over the current glyphs.
    pub arrow_chars: Option<ArrowChars>,
}

impl ScrollBarArrowOptions {
    /// Options that change nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the glyph color.
    #[must_use]
    pub const fn with_foreground_color(mut self, color: Rgba) -> Self {
        self.foreground_color = Some(color);
        self
    }

    /// Set the cell background.
    #[must_use]
    pub const fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = Some(color);
        self
    }

    /// Set the text attributes.
    #[must_use]
    pub const fn with_attributes(mut self, attributes: TextAttributes) -> Self {
        self.attributes = Some(attributes);
        self
    }

    /// Set the glyph overrides.
    #[must_use]
    pub fn with_arrow_chars(mut self, arrow_chars: ArrowChars) -> Self {
        self.arrow_chars = Some(arrow_chars);
        self
    }
}

/// Track options for a [`ScrollBarRenderable`](super::ScrollBarRenderable): the part of upstream
/// `trackOptions` (`Partial<SliderOptions>`) that does not break the bar's
/// own control of the slider.
///
/// Each field is optional; `None` leaves the slider's value as it is.
/// `#[non_exhaustive]`: start from [`ScrollBarTrackOptions::new`] and set the
/// rest with the `with_*` methods or by assigning the public fields.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollBarTrackOptions {
    /// The slider's view-port size, which sets the thumb length.
    pub view_port_size: Option<f64>,
    /// Thumb color.
    pub foreground_color: Option<Rgba>,
    /// Track color.
    pub background_color: Option<Rgba>,
}

impl ScrollBarTrackOptions {
    /// Options that change nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the slider's view-port size.
    #[must_use]
    pub const fn with_view_port_size(mut self, size: f64) -> Self {
        self.view_port_size = Some(size);
        self
    }

    /// Set the thumb color.
    #[must_use]
    pub const fn with_foreground_color(mut self, color: Rgba) -> Self {
        self.foreground_color = Some(color);
        self
    }

    /// Set the track color.
    #[must_use]
    pub const fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = Some(color);
        self
    }
}

/// Options for a [`ScrollBarRenderable`](super::ScrollBarRenderable): upstream `ScrollBarOptions`.
///
/// `#[non_exhaustive]`: start from [`ScrollBarOptions::new`] and set the rest
/// with the `with_*` methods or by assigning the public fields.
#[non_exhaustive]
pub struct ScrollBarOptions {
    /// Shared retained options: id, position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// Which way the bar runs. Required, as upstream.
    pub orientation: SliderOrientation,
    /// Called with the new position after each slider value change.
    pub on_change: Option<ScrollBarChangeCallback>,
    /// Colors, attributes and glyphs for both arrows. When given, an unset
    /// foreground takes the background color (:153-160).
    pub arrow_options: Option<ScrollBarArrowOptions>,
    /// View-port size and colors for the slider (:121-148).
    pub track_options: Option<ScrollBarTrackOptions>,
    /// Whether the start and end arrows are visible. Default `false`, as
    /// upstream's `showArrows`.
    pub show_arrows: bool,
}

impl ScrollBarOptions {
    /// Options for a bar running `orientation`, with every other option at
    /// upstream's default.
    #[must_use]
    pub fn new(orientation: SliderOrientation) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            orientation,
            on_change: None,
            arrow_options: None,
            track_options: None,
            show_arrows: false,
        }
    }

    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set whether the start and end arrows are visible.
    #[must_use]
    pub const fn with_show_arrows(mut self, show_arrows: bool) -> Self {
        self.show_arrows = show_arrows;
        self
    }

    /// Set the callback that receives each new position.
    #[must_use]
    pub fn with_on_change(mut self, on_change: impl FnMut(f64) + 'static) -> Self {
        self.on_change = Some(Box::new(on_change));
        self
    }

    /// Set the arrow options.
    #[must_use]
    pub fn with_arrow_options(mut self, arrow_options: ScrollBarArrowOptions) -> Self {
        self.arrow_options = Some(arrow_options);
        self
    }

    /// Set the track options.
    #[must_use]
    pub fn with_track_options(mut self, track_options: ScrollBarTrackOptions) -> Self {
        self.track_options = Some(track_options);
        self
    }
}

impl fmt::Debug for ScrollBarOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScrollBarOptions")
            .field("renderable", &self.renderable)
            .field("orientation", &self.orientation)
            .field("on_change", &self.on_change.as_ref().map(|_| "callback"))
            .field("arrow_options", &self.arrow_options)
            .field("track_options", &self.track_options)
            .field("show_arrows", &self.show_arrows)
            .finish()
    }
}

//! Text styling with attributes and colors.
//!
//! This module provides types for styling text in the terminal:
//!
//! - [`TextAttributes`]: Bitflags for bold, italic, underline, etc.
//! - [`Style`]: Complete styling including colors, attributes, and hyperlinks
//! - [`StyleBuilder`]: Fluent builder for constructing styles
//!
//! # Examples
//!

use crate::color::Rgba;
use bitflags::bitflags;

#[cfg(feature = "anstyle")]
#[path = "style_anstyle.rs"]
mod anstyle_conv;
#[cfg(feature = "anstyle")]
pub use anstyle_conv::{color_from_anstyle, style_from_anstyle};

bitflags! {
    /// Text rendering attributes (bold, italic, underline, etc.).
    ///
    /// Attributes are represented as bitflags and can be combined using
    /// bitwise OR. Not all terminals support all attributes.
    ///
    /// Link IDs are packed into the upper 24 bits to match the Zig spec.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
    pub struct TextAttributes: u32 {
        /// Bold/increased intensity.
        const BOLD          = 0x01;
        /// Dim/decreased intensity.
        const DIM           = 0x02;
        /// Italic (not widely supported).
        const ITALIC        = 0x04;
        /// Underlined text.
        const UNDERLINE     = 0x08;
        /// Blinking text (rarely supported).
        const BLINK         = 0x10;
        /// Swapped foreground/background.
        const INVERSE       = 0x20;
        /// Hidden/invisible text.
        const HIDDEN        = 0x40;
        /// Strikethrough text.
        const STRIKETHROUGH = 0x80;
    }
}

impl TextAttributes {
    /// Mask for the lower 8 bits containing style flags.
    pub const FLAGS_MASK: u32 = 0x0000_00FF;
    /// Mask for the upper 24 bits containing link ID.
    pub const LINK_ID_MASK: u32 = 0xFFFF_FF00;
    /// Bit shift for link ID storage.
    pub const LINK_ID_SHIFT: u32 = 8;
    /// Maximum link ID that fits in 24 bits.
    pub const MAX_LINK_ID: u32 = 0x00FF_FFFF;

    /// Extract the link ID (if any).
    #[must_use]
    pub const fn link_id(self) -> Option<u32> {
        let id = (self.bits() & Self::LINK_ID_MASK) >> Self::LINK_ID_SHIFT;
        if id == 0 { None } else { Some(id) }
    }

    /// Return attributes with a link ID set (masked to 24 bits).
    #[must_use]
    pub const fn with_link_id(self, link_id: u32) -> Self {
        let id = link_id & Self::MAX_LINK_ID;
        let bits = (self.bits() & Self::FLAGS_MASK) | (id << Self::LINK_ID_SHIFT);
        Self::from_bits_retain(bits)
    }

    /// Clear the link ID, preserving style flags.
    #[must_use]
    pub const fn clear_link_id(self) -> Self {
        Self::from_bits_retain(self.bits() & Self::FLAGS_MASK)
    }

    /// Return only the style flags (link ID cleared).
    #[must_use]
    pub const fn flags_only(self) -> Self {
        Self::from_bits_retain(self.bits() & Self::FLAGS_MASK)
    }

    /// Merge attributes: OR flags, prefer `other` link ID when set.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        let flags = (self.bits() | other.bits()) & Self::FLAGS_MASK;
        let link_bits = if (other.bits() & Self::LINK_ID_MASK) != 0 {
            other.bits() & Self::LINK_ID_MASK
        } else {
            self.bits() & Self::LINK_ID_MASK
        };
        Self::from_bits_retain(flags | link_bits)
    }

    /// Set the link ID in place.
    pub fn set_link_id(&mut self, link_id: u32) {
        *self = self.with_link_id(link_id);
    }
}

/// Complete text style including colors, attributes, and optional hyperlink.
///
/// Styles are immutable and cheap to copy. Use the builder methods to create
/// modified versions, or [`Style::merge`] to combine multiple styles.
///
/// # Default Values
///
/// `None` for colors means "use terminal default" rather than a specific color.
/// This allows styled text to respect the user's terminal theme.
///
/// # Hyperlinks
///
/// Link IDs are packed into [`TextAttributes`] (bits 8-31) and reference
/// URLs stored in a [`LinkPool`](crate::LinkPool).
/// Terminals supporting OSC 8 will render these as clickable links.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    /// Foreground color (None = terminal default).
    pub fg: Option<Rgba>,
    /// Background color (None = terminal default).
    pub bg: Option<Rgba>,
    /// Text rendering attributes.
    pub attributes: TextAttributes,
}

impl Style {
    /// Empty style with no colors or attributes.
    pub const NONE: Self = Self {
        fg: None,
        bg: None,
        attributes: TextAttributes::empty(),
    };

    /// Create a new style builder.
    #[must_use]
    pub fn builder() -> StyleBuilder {
        StyleBuilder::default()
    }

    /// Create a style with only foreground color.
    #[must_use]
    pub const fn fg(color: Rgba) -> Self {
        Self {
            fg: Some(color),
            bg: None,
            attributes: TextAttributes::empty(),
        }
    }

    /// Create a style with only background color.
    #[must_use]
    pub const fn bg(color: Rgba) -> Self {
        Self {
            fg: None,
            bg: Some(color),
            attributes: TextAttributes::empty(),
        }
    }

    /// Create a bold style.
    #[must_use]
    pub const fn bold() -> Self {
        Self {
            fg: None,
            bg: None,
            attributes: TextAttributes::BOLD,
        }
    }

    /// Create an italic style.
    #[must_use]
    pub const fn italic() -> Self {
        Self {
            fg: None,
            bg: None,
            attributes: TextAttributes::ITALIC,
        }
    }

    /// Create an underline style.
    #[must_use]
    pub const fn underline() -> Self {
        Self {
            fg: None,
            bg: None,
            attributes: TextAttributes::UNDERLINE,
        }
    }

    /// Create a dim style.
    #[must_use]
    pub const fn dim() -> Self {
        Self {
            fg: None,
            bg: None,
            attributes: TextAttributes::DIM,
        }
    }

    /// Create an inverse (swapped fg/bg) style.
    #[must_use]
    pub const fn inverse() -> Self {
        Self {
            fg: None,
            bg: None,
            attributes: TextAttributes::INVERSE,
        }
    }

    /// Create a strikethrough style.
    #[must_use]
    pub const fn strikethrough() -> Self {
        Self {
            fg: None,
            bg: None,
            attributes: TextAttributes::STRIKETHROUGH,
        }
    }

    /// Return a new style with the specified foreground color.
    #[must_use]
    pub const fn with_fg(self, color: Rgba) -> Self {
        Self {
            fg: Some(color),
            ..self
        }
    }

    /// Return a new style with the specified background color.
    #[must_use]
    pub const fn with_bg(self, color: Rgba) -> Self {
        Self {
            bg: Some(color),
            ..self
        }
    }

    /// Return a new style with the specified attributes added.
    #[must_use]
    pub const fn with_attributes(self, attrs: TextAttributes) -> Self {
        Self {
            attributes: self.attributes.merge(attrs),
            ..self
        }
    }

    /// Return a new style with the bold attribute added.
    #[must_use]
    pub const fn with_bold(self) -> Self {
        self.with_attributes(TextAttributes::BOLD)
    }

    /// Return a new style with the italic attribute added.
    #[must_use]
    pub const fn with_italic(self) -> Self {
        self.with_attributes(TextAttributes::ITALIC)
    }

    /// Return a new style with the underline attribute added.
    #[must_use]
    pub const fn with_underline(self) -> Self {
        self.with_attributes(TextAttributes::UNDERLINE)
    }

    /// Return a new style with a hyperlink ID.
    #[must_use]
    pub const fn with_link(self, link_id: u32) -> Self {
        Self {
            attributes: self.attributes.with_link_id(link_id),
            ..self
        }
    }

    /// Check if this style has any non-default properties.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fg.is_none() && self.bg.is_none() && self.attributes.is_empty()
    }

    /// Merge two styles, with `other` taking precedence for set values.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        Self {
            fg: other.fg.or(self.fg),
            bg: other.bg.or(self.bg),
            attributes: self.attributes.merge(other.attributes),
        }
    }

    /// Hash every field that affects rendering without allocating.
    pub(crate) fn hash_bits<H: std::hash::Hasher>(&self, state: &mut H) {
        let Self { fg, bg, attributes } = *self;
        match fg {
            Some(color) => {
                state.write_u8(1);
                color.hash_bits(state);
            }
            None => state.write_u8(0),
        }
        match bg {
            Some(color) => {
                state.write_u8(1);
                color.hash_bits(state);
            }
            None => state.write_u8(0),
        }
        state.write_u32(attributes.bits());
    }
}

/// Builder for creating styles fluently.
#[derive(Clone, Debug, Default)]
pub struct StyleBuilder {
    style: Style,
}

impl StyleBuilder {
    /// Set foreground color.
    #[must_use]
    pub fn fg(mut self, color: Rgba) -> Self {
        self.style.fg = Some(color);
        self
    }

    /// Set background color.
    #[must_use]
    pub fn bg(mut self, color: Rgba) -> Self {
        self.style.bg = Some(color);
        self
    }

    /// Add bold attribute.
    #[must_use]
    pub fn bold(mut self) -> Self {
        self.style.attributes |= TextAttributes::BOLD;
        self
    }

    /// Add dim attribute.
    #[must_use]
    pub fn dim(mut self) -> Self {
        self.style.attributes |= TextAttributes::DIM;
        self
    }

    /// Add italic attribute.
    #[must_use]
    pub fn italic(mut self) -> Self {
        self.style.attributes |= TextAttributes::ITALIC;
        self
    }

    /// Add underline attribute.
    #[must_use]
    pub fn underline(mut self) -> Self {
        self.style.attributes |= TextAttributes::UNDERLINE;
        self
    }

    /// Add blink attribute.
    #[must_use]
    pub fn blink(mut self) -> Self {
        self.style.attributes |= TextAttributes::BLINK;
        self
    }

    /// Add inverse attribute.
    #[must_use]
    pub fn inverse(mut self) -> Self {
        self.style.attributes |= TextAttributes::INVERSE;
        self
    }

    /// Add hidden attribute.
    #[must_use]
    pub fn hidden(mut self) -> Self {
        self.style.attributes |= TextAttributes::HIDDEN;
        self
    }

    /// Add strikethrough attribute.
    #[must_use]
    pub fn strikethrough(mut self) -> Self {
        self.style.attributes |= TextAttributes::STRIKETHROUGH;
        self
    }

    /// Set hyperlink ID.
    #[must_use]
    pub fn link(mut self, link_id: u32) -> Self {
        self.style.attributes = self.style.attributes.with_link_id(link_id);
        self
    }

    /// Build the final style.
    #[must_use]
    pub fn build(self) -> Style {
        self.style
    }
}

/// Named switches for [`create_text_attributes`].
///
/// This is the options record of upstream `createTextAttributes`
/// (`utils.ts:4`). The stable pin `da5507e1` has eight switches; `reverse`
/// exists only at the reviewed head `32d67005`.
///
/// Every switch is off by default. The record is `#[non_exhaustive]`, so a
/// later upstream switch is not a breaking change: start from
/// [`TextAttributeOptions::new`] and use the `with_*` methods or the fields.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub struct TextAttributeOptions {
    /// Set [`TextAttributes::BOLD`].
    pub bold: bool,
    /// Set [`TextAttributes::ITALIC`].
    pub italic: bool,
    /// Set [`TextAttributes::UNDERLINE`].
    pub underline: bool,
    /// Set [`TextAttributes::DIM`].
    pub dim: bool,
    /// Set [`TextAttributes::BLINK`].
    pub blink: bool,
    /// Set [`TextAttributes::INVERSE`].
    pub inverse: bool,
    /// Upstream's alias of `inverse`: also sets [`TextAttributes::INVERSE`].
    /// Reviewed head only: upstream added it after the stable pin `da5507e1`.
    pub reverse: bool,
    /// Set [`TextAttributes::HIDDEN`].
    pub hidden: bool,
    /// Set [`TextAttributes::STRIKETHROUGH`].
    pub strikethrough: bool,
}

impl TextAttributeOptions {
    /// Every switch off.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bold: false,
            italic: false,
            underline: false,
            dim: false,
            blink: false,
            inverse: false,
            reverse: false,
            hidden: false,
            strikethrough: false,
        }
    }

    /// Set the `bold` switch.
    #[must_use]
    pub const fn with_bold(mut self, on: bool) -> Self {
        self.bold = on;
        self
    }

    /// Set the `italic` switch.
    #[must_use]
    pub const fn with_italic(mut self, on: bool) -> Self {
        self.italic = on;
        self
    }

    /// Set the `underline` switch.
    #[must_use]
    pub const fn with_underline(mut self, on: bool) -> Self {
        self.underline = on;
        self
    }

    /// Set the `dim` switch.
    #[must_use]
    pub const fn with_dim(mut self, on: bool) -> Self {
        self.dim = on;
        self
    }

    /// Set the `blink` switch.
    #[must_use]
    pub const fn with_blink(mut self, on: bool) -> Self {
        self.blink = on;
        self
    }

    /// Set the `inverse` switch.
    #[must_use]
    pub const fn with_inverse(mut self, on: bool) -> Self {
        self.inverse = on;
        self
    }

    /// Set the `reverse` switch, the alias of `inverse` (reviewed head only).
    #[must_use]
    pub const fn with_reverse(mut self, on: bool) -> Self {
        self.reverse = on;
        self
    }

    /// Set the `hidden` switch.
    #[must_use]
    pub const fn with_hidden(mut self, on: bool) -> Self {
        self.hidden = on;
        self
    }

    /// Set the `strikethrough` switch.
    #[must_use]
    pub const fn with_strikethrough(mut self, on: bool) -> Self {
        self.strikethrough = on;
        self
    }
}

/// Build style flags from named switches, as upstream `createTextAttributes`
/// does.
///
/// The result has no link ID. Its bits equal upstream's return value for the
/// same switches, from `0` with every switch off to `0xFF` with all of them on.
#[must_use]
pub const fn create_text_attributes(options: TextAttributeOptions) -> TextAttributes {
    const fn flag(on: bool, attribute: TextAttributes) -> u32 {
        if on { attribute.bits() } else { 0 }
    }
    TextAttributes::from_bits_retain(
        flag(options.bold, TextAttributes::BOLD)
            | flag(options.italic, TextAttributes::ITALIC)
            | flag(options.underline, TextAttributes::UNDERLINE)
            | flag(options.dim, TextAttributes::DIM)
            | flag(options.blink, TextAttributes::BLINK)
            | flag(options.inverse || options.reverse, TextAttributes::INVERSE)
            | flag(options.hidden, TextAttributes::HIDDEN)
            | flag(options.strikethrough, TextAttributes::STRIKETHROUGH),
    )
}

/// How a cell's underline is drawn: the sub-parameter of SGR `4`.
///
/// Upstream OpenTUI has no underline styles; this is an addition over its
/// plain on/off underline. [`TextAttributes::UNDERLINE`] still draws a
/// single underline; an [`ExtendedStyle`] with a visible underline style
/// takes precedence over it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum UnderlineStyle {
    /// No styled underline (SGR `4:0`).
    #[default]
    None,
    /// Straight single underline (SGR `4:1`), the same as SGR `4`.
    Single,
    /// Double underline (SGR `4:2`).
    Double,
    /// Curly underline (SGR `4:3`), conventionally used to mark an error.
    Curly,
    /// Dotted underline (SGR `4:4`).
    Dotted,
    /// Dashed underline (SGR `4:5`).
    Dashed,
}

impl UnderlineStyle {
    /// The SGR `4` sub-parameter for this style.
    #[must_use]
    pub const fn sgr_parameter(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Single => 1,
            Self::Double => 2,
            Self::Curly => 3,
            Self::Dotted => 4,
            Self::Dashed => 5,
        }
    }

    /// Whether this style draws a line.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::None)
    }

    const fn from_bits(bits: u32) -> Self {
        match bits {
            1 => Self::Single,
            2 => Self::Double,
            3 => Self::Curly,
            4 => Self::Dotted,
            5 => Self::Dashed,
            _ => Self::None,
        }
    }
}

/// Underline style, underline colour and overline for one cell.
///
/// These do not fit [`TextAttributes`], whose low 8 bits match upstream's
/// attribute byte and whose upper 24 bits hold the hyperlink ID. They are
/// packed into one `u32` stored in every [`Cell`](crate::Cell), so every
/// path that copies, composites or compares cells carries them with no extra
/// work:
///
/// | Bits | Meaning |
/// | --- | --- |
/// | 0-2 | [`UnderlineStyle`] |
/// | 3 | overline (SGR `53`) |
/// | 4 | an underline colour is set |
/// | 5 | underline colour is a palette index (SGR `58;5;n`) instead of RGB |
/// | 8-31 | underline colour as 8-bit red, green and blue (SGR `58`), or palette index in bits 8-15 when bit 5 is set |
///
/// The underline colour is kept at 8 bits per channel because SGR `58`
/// carries no more. [`ExtendedStyle::NONE`] (all zero) emits nothing, so a
/// cell without an extended style renders exactly as it did before this type
/// existed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct ExtendedStyle(u32);

impl ExtendedStyle {
    /// No underline style, no underline colour, no overline.
    pub const NONE: Self = Self(0);

    const UNDERLINE_MASK: u32 = 0b111;
    const OVERLINE: u32 = 1 << 3;
    const HAS_COLOR: u32 = 1 << 4;
    /// The colour field holds a palette index, not RGB.
    const COLOR_INDEXED: u32 = 1 << 5;
    const COLOR_SHIFT: u32 = 8;

    /// A style with only an underline of the given kind.
    #[must_use]
    pub const fn underline(style: UnderlineStyle) -> Self {
        Self::NONE.with_underline(style)
    }

    /// A style with only an overline.
    #[must_use]
    pub const fn overline() -> Self {
        Self::NONE.with_overline(true)
    }

    /// Return a copy with the underline style replaced.
    #[must_use]
    pub const fn with_underline(self, style: UnderlineStyle) -> Self {
        Self((self.0 & !Self::UNDERLINE_MASK) | style.sgr_parameter() as u32)
    }

    /// Return a copy with the underline colour set, reduced to 8 bits per
    /// channel as SGR `58` requires. Alpha is ignored.
    #[must_use]
    pub fn with_underline_color(self, color: crate::color::Rgba) -> Self {
        let (r, g, b) = color.to_rgb_u8();
        let rgb = ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
        Self((self.0 & 0xFF & !Self::COLOR_INDEXED) | Self::HAS_COLOR | (rgb << Self::COLOR_SHIFT))
    }

    /// Return a copy whose underline colour is terminal palette entry
    /// `index`, written as SGR `58;5;index` so the terminal's theme decides
    /// the colour. Indices 0 to 15 are the named ANSI colours.
    #[must_use]
    pub const fn with_underline_index(self, index: u8) -> Self {
        Self(
            (self.0 & 0xFF)
                | Self::HAS_COLOR
                | Self::COLOR_INDEXED
                | ((index as u32) << Self::COLOR_SHIFT),
        )
    }

    /// The underline colour's palette index, if it was set as one.
    #[must_use]
    pub const fn underline_index(self) -> Option<u8> {
        if self.0 & Self::HAS_COLOR == 0 || self.0 & Self::COLOR_INDEXED == 0 {
            return None;
        }
        Some((self.0 >> Self::COLOR_SHIFT) as u8)
    }

    /// Return a copy with no underline colour, so the underline takes the
    /// text colour.
    #[must_use]
    pub const fn without_underline_color(self) -> Self {
        Self(self.0 & 0xFF & !Self::HAS_COLOR & !Self::COLOR_INDEXED)
    }

    /// Return a copy with the overline set or cleared.
    #[must_use]
    pub const fn with_overline(self, overline: bool) -> Self {
        if overline {
            Self(self.0 | Self::OVERLINE)
        } else {
            Self(self.0 & !Self::OVERLINE)
        }
    }

    /// The underline style.
    #[must_use]
    pub const fn underline_style(self) -> UnderlineStyle {
        UnderlineStyle::from_bits(self.0 & Self::UNDERLINE_MASK)
    }

    /// The underline colour as 8-bit red, green and blue, if one is set as
    /// RGB. A palette-index colour ([`Self::underline_index`]) has no RGB
    /// here: the terminal's theme decides it.
    #[must_use]
    pub const fn underline_rgb(self) -> Option<(u8, u8, u8)> {
        if self.0 & Self::HAS_COLOR == 0 || self.0 & Self::COLOR_INDEXED != 0 {
            return None;
        }
        let rgb = self.0 >> Self::COLOR_SHIFT;
        Some(((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
    }

    /// The underline colour, if one is set.
    #[must_use]
    pub const fn underline_color(self) -> Option<crate::color::Rgba> {
        match self.underline_rgb() {
            Some((r, g, b)) => Some(crate::color::Rgba::from_rgb_u8(r, g, b)),
            None => None,
        }
    }

    /// Whether the overline is set.
    #[must_use]
    pub const fn has_overline(self) -> bool {
        self.0 & Self::OVERLINE != 0
    }

    /// Whether this style draws or changes anything.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The packed value, for serialisation.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Rebuild a style from [`bits`](Self::bits). Unknown underline values
    /// read as no underline.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        let underline =
            UnderlineStyle::from_bits(bits & Self::UNDERLINE_MASK).sgr_parameter() as u32;
        Self((bits & !Self::UNDERLINE_MASK & !0b1100_0000) | underline)
    }
}

#[cfg(test)]
#[path = "style_tests.rs"]
mod tests;

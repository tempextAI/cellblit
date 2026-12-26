use super::{ColorInput, ColorParseError, Rgba, parse_color_input};

/// The provenance of a theme colour, carried alongside it.
///
/// A consumer's quantiser leaves a colour that already speaks the terminal's own
/// palette untouched instead of re-quantising it to truecolour.
///
/// This is a theme-layer tag, deliberately not a field on [`Rgba`]: it is read
/// where a theme is bound and quantised, never once a colour has landed in a
/// cell, and adding it to `Rgba` would grow the most-copied field in every cell
/// for no rendering benefit (the f32 decision in `ARCHITECTURE.md` §2).
///
/// Upstream's `ColorIntent` union has a third case, `"rgb"`. Here a colour with
/// `"rgb"` intent is a [`ThemedColor`] whose [`intent`](ThemedColor::intent) is
/// `None`, and upstream's `slot` is the `Indexed` index (0 for the other cases).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorIntent {
    /// The terminal's own default foreground or background.
    Default,
    /// A specific palette index, carried so the colour can emit indexed SGR
    /// (`ESC[38;5;{n}m`) rather than truecolour.
    Indexed(u8),
}

/// An [`Rgba`] paired with its theme [`ColorIntent`], mirroring the upstream
/// `RGBA` object's `intent` tag.
///
/// Colours reach a consumer's quantiser as `ThemedColor`; the stamping
/// constructors ([`from_index`](Self::from_index),
/// [`default_foreground`](Self::default_foreground),
/// [`default_background`](Self::default_background)) set the intent, and a plain
/// colour ([`plain`](Self::plain) or `From<Rgba>`) carries none. The renderer
/// stores bare [`Rgba`]; call [`color`](Self::color) to drop the tag when a
/// colour is committed to a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemedColor {
    color: Rgba,
    intent: Option<ColorIntent>,
}

impl ThemedColor {
    /// A colour with no provenance tag; a quantiser treats it as truecolour.
    #[must_use]
    pub const fn plain(color: Rgba) -> Self {
        Self {
            color,
            intent: None,
        }
    }

    /// A colour drawn from a palette index, tagged [`ColorIntent::Indexed`].
    /// `fallback` is the resolved colour it renders as under truecolour; the
    /// index is carried so a consumer can instead emit indexed SGR.
    #[must_use]
    pub const fn from_index(index: u8, fallback: Rgba) -> Self {
        Self {
            color: fallback,
            intent: Some(ColorIntent::Indexed(index)),
        }
    }

    /// The terminal's default foreground, tagged [`ColorIntent::Default`].
    #[must_use]
    pub const fn default_foreground(fallback: Rgba) -> Self {
        Self {
            color: fallback,
            intent: Some(ColorIntent::Default),
        }
    }

    /// The terminal's default background, tagged [`ColorIntent::Default`].
    #[must_use]
    pub const fn default_background(fallback: Rgba) -> Self {
        Self {
            color: fallback,
            intent: Some(ColorIntent::Default),
        }
    }

    /// The resolved colour, without its intent tag — what a cell stores.
    #[must_use]
    pub const fn color(self) -> Rgba {
        self.color
    }

    /// The colour's provenance tag, or `None` for a plain colour.
    #[must_use]
    pub const fn intent(self) -> Option<ColorIntent> {
        self.intent
    }

    /// Upstream OpenTUI's `RGBA.slot`: the palette index of a color with
    /// [`ColorIntent::Indexed`], and 0 for any other color.
    #[must_use]
    pub const fn slot(self) -> u8 {
        match self.intent {
            Some(ColorIntent::Indexed(index)) => index,
            _ => 0,
        }
    }
}

impl From<Rgba> for ThemedColor {
    fn from(color: Rgba) -> Self {
        Self::plain(color)
    }
}

/// The input to [`normalize_color_value`]: upstream OpenTUI's `ColorInput`
/// (`string | RGBA`) with the `RGBA` case carrying its intent.
///
/// Upstream's `RGBA` object stores its intent (`"rgb"`, `"indexed"` or
/// `"default"`), and [`ColorInput::Rgba`] cannot. The `Themed` case is the
/// Rust counterpart of an upstream `RGBA`; a bare [`Rgba`] converts to it with
/// `"rgb"` intent.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ThemedColorInput {
    /// A color string parsed by upstream's `parseColor` rules.
    String(String),
    /// A resolved color and its intent, passed through unchanged.
    Themed(ThemedColor),
}

impl From<&str> for ThemedColorInput {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for ThemedColorInput {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<Rgba> for ThemedColorInput {
    fn from(value: Rgba) -> Self {
        Self::Themed(ThemedColor::plain(value))
    }
}

impl From<ThemedColor> for ThemedColorInput {
    fn from(value: ThemedColor) -> Self {
        Self::Themed(value)
    }
}

impl From<ColorInput> for ThemedColorInput {
    fn from(value: ColorInput) -> Self {
        match value {
            ColorInput::String(color) => Self::String(color),
            ColorInput::Rgba(color) => Self::from(color),
        }
    }
}

/// A normalized color: upstream OpenTUI's `NormalizedColorValue` record,
/// `{ rgba: RGBA }`.
///
/// `rgba` keeps the intent tag, as upstream's `RGBA` does; call
/// [`ThemedColor::color`] for the bare [`Rgba`] a cell stores.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct NormalizedColorValue {
    /// The resolved color and its intent.
    pub rgba: ThemedColor,
}

impl NormalizedColorValue {
    /// Wrap an already resolved color.
    #[must_use]
    pub const fn new(rgba: ThemedColor) -> Self {
        Self { rgba }
    }
}

/// Normalize an optional color with upstream OpenTUI's `normalizeColorValue`
/// behavior.
///
/// `None` (upstream `null` or `undefined`) returns `Ok(None)`. A string is
/// parsed by [`parse_color_input`] and has `"rgb"` intent (no
/// [`ColorIntent`]), including the magenta fallback for malformed hex. A
/// [`ThemedColorInput::Themed`] color is returned unchanged, so indexed and
/// default intent survive, as an upstream `RGBA` passes through.
///
/// # Errors
///
/// Returns [`ColorParseError`] for the strings `constructor` and `__proto__`
/// in any letter case, where upstream's `parseColor` throws.
pub fn normalize_color_value(
    value: Option<ThemedColorInput>,
) -> Result<Option<NormalizedColorValue>, ColorParseError> {
    value
        .map(|value| {
            let rgba = match value {
                ThemedColorInput::String(color) => {
                    ThemedColor::plain(parse_color_input(&ColorInput::String(color))?)
                }
                ThemedColorInput::Themed(color) => color,
            };
            Ok(NormalizedColorValue::new(rgba))
        })
        .transpose()
}

/// A terminal's colour record: its indexed palette plus optional default
/// foreground and background.
///
/// A consumer binds this from its capability layer.
/// [`indexed_palette`](Self::indexed_palette) walks the palette into
/// intent-stamped [`ThemedColor`]s so each slot can emit indexed SGR.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalColors {
    /// Palette slots as provided, lowest index first. A `None` slot falls back
    /// to the standard 256-colour value for that index.
    pub palette: Vec<Option<Rgba>>,
    /// The terminal's default background, if known.
    pub default_background: Option<Rgba>,
    /// The terminal's default foreground, if known.
    pub default_foreground: Option<Rgba>,
}

impl TerminalColors {
    /// Walk the first `size` palette indices into intent-stamped colours.
    ///
    /// Each slot becomes [`ThemedColor::from_index`], using the provided colour
    /// or, where a slot is absent, the standard 256-colour value for that index
    /// ([`Rgba::from_256_color`]). `size` is capped at 256, since an index is a
    /// `u8`.
    #[must_use]
    pub fn indexed_palette(&self, size: usize) -> Vec<ThemedColor> {
        let size = size.min(usize::from(u8::MAX) + 1);
        (0..size)
            .map(|i| {
                // i < 256 by the cap above, so the conversion never saturates.
                let index = u8::try_from(i).unwrap_or(u8::MAX);
                let color = self
                    .palette
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| Rgba::from_256_color(index));
                ThemedColor::from_index(index, color)
            })
            .collect()
    }
}

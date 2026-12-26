use super::Rgba;
use std::fmt;

/// A string or resolved color matching upstream OpenTUI's `ColorInput` union.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorInput {
    /// A color string parsed by upstream's `parseColor` rules.
    String(String),
    /// An already resolved upstream-compatible color.
    Rgba(Rgba),
}

impl From<&str> for ColorInput {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for ColorInput {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<Rgba> for ColorInput {
    fn from(value: Rgba) -> Self {
        Self::Rgba(value)
    }
}

/// An upstream `parseColor` failure caused by an inherited object property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorParseError;

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "`constructor` and `__proto__` are not colors; upstream parseColor throws for them",
        )
    }
}

impl std::error::Error for ColorParseError {}

const CSS_COLOR_NAMES: [(&str, Rgba); 28] = [
    ("black", Rgba::from_rgb_u8(0x00, 0x00, 0x00)),
    ("white", Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF)),
    ("red", Rgba::from_rgb_u8(0xFF, 0x00, 0x00)),
    ("green", Rgba::from_rgb_u8(0x00, 0x80, 0x00)),
    ("blue", Rgba::from_rgb_u8(0x00, 0x00, 0xFF)),
    ("yellow", Rgba::from_rgb_u8(0xFF, 0xFF, 0x00)),
    ("cyan", Rgba::from_rgb_u8(0x00, 0xFF, 0xFF)),
    ("magenta", Rgba::from_rgb_u8(0xFF, 0x00, 0xFF)),
    ("silver", Rgba::from_rgb_u8(0xC0, 0xC0, 0xC0)),
    ("gray", Rgba::from_rgb_u8(0x80, 0x80, 0x80)),
    ("grey", Rgba::from_rgb_u8(0x80, 0x80, 0x80)),
    ("maroon", Rgba::from_rgb_u8(0x80, 0x00, 0x00)),
    ("olive", Rgba::from_rgb_u8(0x80, 0x80, 0x00)),
    ("lime", Rgba::from_rgb_u8(0x00, 0xFF, 0x00)),
    ("aqua", Rgba::from_rgb_u8(0x00, 0xFF, 0xFF)),
    ("teal", Rgba::from_rgb_u8(0x00, 0x80, 0x80)),
    ("navy", Rgba::from_rgb_u8(0x00, 0x00, 0x80)),
    ("fuchsia", Rgba::from_rgb_u8(0xFF, 0x00, 0xFF)),
    ("purple", Rgba::from_rgb_u8(0x80, 0x00, 0x80)),
    ("orange", Rgba::from_rgb_u8(0xFF, 0xA5, 0x00)),
    ("brightblack", Rgba::from_rgb_u8(0x66, 0x66, 0x66)),
    ("brightred", Rgba::from_rgb_u8(0xFF, 0x66, 0x66)),
    ("brightgreen", Rgba::from_rgb_u8(0x66, 0xFF, 0x66)),
    ("brightblue", Rgba::from_rgb_u8(0x66, 0x66, 0xFF)),
    ("brightyellow", Rgba::from_rgb_u8(0xFF, 0xFF, 0x66)),
    ("brightcyan", Rgba::from_rgb_u8(0x66, 0xFF, 0xFF)),
    ("brightmagenta", Rgba::from_rgb_u8(0xFF, 0x66, 0xFF)),
    ("brightwhite", Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF)),
];

/// Parse a color input with upstream OpenTUI's `parseColor` behavior.
///
/// This accepts `transparent`, upstream's CSS name table, and the 3, 4, 6,
/// and 8 digit forms handled by `hexToRgb`. Malformed hex falls back to
/// magenta through [`Rgba::from_hex_js`], as upstream does.
///
/// # Errors
///
/// Returns [`ColorParseError`] for `constructor` and `__proto__` in any case,
/// where upstream reads inherited non-string values and throws in `hexToRgb`.
pub fn parse_color_input(color: &ColorInput) -> Result<Rgba, ColorParseError> {
    let color = match color {
        ColorInput::String(color) => color,
        ColorInput::Rgba(color) => return Ok(*color),
    };

    let lower = color.to_lowercase();
    if lower == "transparent" {
        return Ok(Rgba::from_values_js(0.0, 0.0, 0.0, 0.0));
    }
    if matches!(lower.as_str(), "constructor" | "__proto__") {
        return Err(ColorParseError);
    }
    if let Some((_, color)) = CSS_COLOR_NAMES.iter().find(|(name, _)| *name == lower) {
        return Ok(*color);
    }
    Ok(Rgba::from_hex_js(color))
}

/// Parse an OpenTUI-compatible color input.
///
/// Accepts `transparent`, the CSS color names supported by upstream
/// `@opentui/core`, and `#RGB`/`#RRGGBB`/`#RRGGBBAA` hex strings. Invalid
/// strings fall back to magenta, matching upstream `hexToRgb` behavior.
#[must_use]
pub fn parse_color(color: &str) -> Rgba {
    let lower = color.to_ascii_lowercase();
    match lower.as_str() {
        "transparent" => Rgba::TRANSPARENT,
        "black" => Rgba::from_rgb_u8(0x00, 0x00, 0x00),
        "white" => Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF),
        "red" => Rgba::from_rgb_u8(0xFF, 0x00, 0x00),
        "green" => Rgba::from_rgb_u8(0x00, 0x80, 0x00),
        "blue" => Rgba::from_rgb_u8(0x00, 0x00, 0xFF),
        "yellow" => Rgba::from_rgb_u8(0xFF, 0xFF, 0x00),
        "cyan" | "aqua" => Rgba::from_rgb_u8(0x00, 0xFF, 0xFF),
        "magenta" | "fuchsia" => Rgba::from_rgb_u8(0xFF, 0x00, 0xFF),
        "silver" => Rgba::from_rgb_u8(0xC0, 0xC0, 0xC0),
        "gray" | "grey" => Rgba::from_rgb_u8(0x80, 0x80, 0x80),
        "maroon" => Rgba::from_rgb_u8(0x80, 0x00, 0x00),
        "olive" => Rgba::from_rgb_u8(0x80, 0x80, 0x00),
        "lime" => Rgba::from_rgb_u8(0x00, 0xFF, 0x00),
        "teal" => Rgba::from_rgb_u8(0x00, 0x80, 0x80),
        "navy" => Rgba::from_rgb_u8(0x00, 0x00, 0x80),
        "purple" => Rgba::from_rgb_u8(0x80, 0x00, 0x80),
        "orange" => Rgba::from_rgb_u8(0xFF, 0xA5, 0x00),
        "brightblack" => Rgba::from_rgb_u8(0x66, 0x66, 0x66),
        "brightred" => Rgba::from_rgb_u8(0xFF, 0x66, 0x66),
        "brightgreen" => Rgba::from_rgb_u8(0x66, 0xFF, 0x66),
        "brightblue" => Rgba::from_rgb_u8(0x66, 0x66, 0xFF),
        "brightyellow" => Rgba::from_rgb_u8(0xFF, 0xFF, 0x66),
        "brightcyan" => Rgba::from_rgb_u8(0x66, 0xFF, 0xFF),
        "brightmagenta" => Rgba::from_rgb_u8(0xFF, 0x66, 0xFF),
        "brightwhite" => Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF),
        _ => Rgba::from_hex(color).unwrap_or_else(|| Rgba::from_rgb_u8(0xFF, 0x00, 0xFF)),
    }
}

/// Upstream OpenTUI's `hexToRgb`: [`Rgba::from_hex_js`] as a free function.
///
/// One leading `#` is removed, and the 3, 4, 6, and 8 digit forms are read.
/// Other input gives opaque magenta and logs a warning through `tracing`. The
/// warning escapes control characters and keeps at most 128 characters of the
/// input, where upstream writes the whole input to `console.warn`.
#[must_use]
pub fn hex_to_rgb(hex: &str) -> Rgba {
    Rgba::from_hex_js(hex)
}

/// [`Rgba::from_hsv`] as a free function; upstream's `hsvToRgb` is [`Rgba::from_hsv_js`].
#[must_use]
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Rgba {
    Rgba::from_hsv(h, s, v)
}

/// OpenTUI-compatible lowercase hex formatter.
#[must_use]
pub fn rgb_to_hex(rgb: Rgba) -> String {
    let (r, g, b, a) = rgb.to_rgba_u8();
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

impl From<&str> for Rgba {
    fn from(value: &str) -> Self {
        parse_color(value)
    }
}

/// `0xRRGGBB` literal to an opaque colour; see [`Rgba::from_rgb_hex`].
impl From<u32> for Rgba {
    fn from(hex: u32) -> Self {
        Self::from_rgb_hex(hex)
    }
}

impl From<String> for Rgba {
    fn from(value: String) -> Self {
        parse_color(&value)
    }
}

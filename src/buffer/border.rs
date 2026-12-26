//! Border character tables matching OpenTUI's `lib/border.ts`.

use std::sync::LazyLock;

use super::drawing::TitleAlign;
use crate::color::{ColorInput, Rgba};

/// Upstream's `BorderChars.single` characters, in `borderCharsToArray` order.
const SINGLE: [char; 11] = ['┌', '┐', '└', '┘', '─', '│', '┬', '┴', '├', '┤', '┼'];
/// Upstream's `BorderChars.double` characters, in `borderCharsToArray` order.
const DOUBLE: [char; 11] = ['╔', '╗', '╚', '╝', '═', '║', '╦', '╩', '╠', '╣', '╬'];
/// Upstream's `BorderChars.rounded` characters, in `borderCharsToArray` order.
const ROUNDED: [char; 11] = ['╭', '╮', '╰', '╯', '─', '│', '┬', '┴', '├', '┤', '┼'];
/// Upstream's `BorderChars.heavy` characters, in `borderCharsToArray` order.
const HEAVY: [char; 11] = ['┏', '┓', '┗', '┛', '━', '┃', '┳', '┻', '┣', '┫', '╋'];

/// One member of upstream OpenTUI's `BorderStyle` string union.
///
/// The default is `Single`, the default `fallback` of upstream's
/// `parseBorderStyle`. The retained box uses the wider `BoxBorderStyle`:
/// `From<BorderStyle>` converts this type into it, and `TryFrom` converts
/// back where an upstream name exists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BorderStyle {
    /// Upstream's `"single"`.
    #[default]
    Single,
    /// Upstream's `"double"`.
    Double,
    /// Upstream's `"rounded"`.
    Rounded,
    /// Upstream's `"heavy"`.
    Heavy,
}

impl BorderStyle {
    /// Every style, in the order of upstream's private `VALID_BORDER_STYLES`.
    pub const ALL: &'static [Self] = &[Self::Single, Self::Double, Self::Rounded, Self::Heavy];

    /// Return the upstream string for this style.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Double => "double",
            Self::Rounded => "rounded",
            Self::Heavy => "heavy",
        }
    }

    /// Return the style whose upstream string is exactly `value`.
    ///
    /// The match is case-sensitive and does not trim, like upstream's
    /// `VALID_BORDER_STYLES.includes`.
    #[must_use]
    pub fn from_name(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|style| style.as_str() == value)
    }
}

/// Upstream's `isValidBorderStyle`: whether `value` names a [`BorderStyle`].
///
/// Upstream accepts any JavaScript value and returns `false` for a value that
/// is not a string. Rust callers can pass only strings, so that case does not
/// occur here.
#[must_use]
pub fn is_valid_border_style(value: &str) -> bool {
    BorderStyle::from_name(value).is_some()
}

/// Upstream's `parseBorderStyle`: read a style name, or use `fallback`.
///
/// `None` stands for upstream's `undefined` and `null`: it returns `fallback`
/// without a warning. A string that names no style returns `fallback` and
/// logs upstream's warning text through `tracing` at warn level, so the host
/// decides where the message goes. The warning repeats the whole name in
/// double quotes, unescaped, as upstream's template string does. Upstream's
/// default `fallback` is `"single"`; pass `BorderStyle::default()` for the
/// same result.
#[must_use]
pub fn parse_border_style(value: Option<&str>, fallback: BorderStyle) -> BorderStyle {
    let Some(value) = value else {
        return fallback;
    };
    if let Some(style) = BorderStyle::from_name(value) {
        return style;
    }
    let valid: Vec<&str> = BorderStyle::ALL
        .iter()
        .copied()
        .map(BorderStyle::as_str)
        .collect();
    let valid = valid.join(", ");
    tracing::warn!(
        "Invalid borderStyle \"{value}\", falling back to \"{}\". Valid values are: {valid}",
        fallback.as_str()
    );
    fallback
}

/// The eleven strings in upstream OpenTUI's `BorderCharacters` interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BorderCharacters {
    /// Upstream's `topLeft` corner.
    pub top_left: String,
    /// Upstream's `topRight` corner.
    pub top_right: String,
    /// Upstream's `bottomLeft` corner.
    pub bottom_left: String,
    /// Upstream's `bottomRight` corner.
    pub bottom_right: String,
    /// Upstream's horizontal edge.
    pub horizontal: String,
    /// Upstream's vertical edge.
    pub vertical: String,
    /// Upstream's `topT` junction.
    pub top_t: String,
    /// Upstream's `bottomT` junction.
    pub bottom_t: String,
    /// Upstream's `leftT` junction.
    pub left_t: String,
    /// Upstream's `rightT` junction.
    pub right_t: String,
    /// Upstream's cross junction.
    pub cross: String,
}

impl BorderCharacters {
    fn from_table(table: [char; 11]) -> Self {
        let [
            top_left,
            top_right,
            bottom_left,
            bottom_right,
            horizontal,
            vertical,
            top_t,
            bottom_t,
            left_t,
            right_t,
            cross,
        ] = table.map(String::from);
        Self {
            top_left,
            top_right,
            bottom_left,
            bottom_right,
            horizontal,
            vertical,
            top_t,
            bottom_t,
            left_t,
            right_t,
            cross,
        }
    }

    /// Return upstream OpenTUI's `BorderChars.single` table entry.
    #[must_use]
    pub fn single() -> Self {
        Self::from_table(SINGLE)
    }

    /// Return upstream OpenTUI's `BorderChars.double` table entry.
    #[must_use]
    pub fn double() -> Self {
        Self::from_table(DOUBLE)
    }

    /// Return upstream OpenTUI's `BorderChars.rounded` table entry.
    #[must_use]
    pub fn rounded() -> Self {
        Self::from_table(ROUNDED)
    }

    /// Return upstream OpenTUI's `BorderChars.heavy` table entry.
    #[must_use]
    pub fn heavy() -> Self {
        Self::from_table(HEAVY)
    }
}

/// Upstream OpenTUI's `BorderChars` record: one [`BorderCharacters`] entry per
/// border style, in upstream's key order.
///
/// Look an entry up by [`BorderStyle`] with [`BorderCharsRecord::for_style`],
/// or by retained box style with `BorderCharsRecord::get`, which lives beside
/// `BoxBorderStyle` in the retained module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BorderCharsRecord {
    /// Upstream's `single` entry.
    pub single: BorderCharacters,
    /// Upstream's `double` entry.
    pub double: BorderCharacters,
    /// Upstream's `rounded` entry.
    pub rounded: BorderCharacters,
    /// Upstream's `heavy` entry.
    pub heavy: BorderCharacters,
}

impl BorderCharsRecord {
    /// Upstream's `BorderChars[style]`.
    #[must_use]
    pub const fn for_style(&self, style: BorderStyle) -> &BorderCharacters {
        match style {
            BorderStyle::Single => &self.single,
            BorderStyle::Double => &self.double,
            BorderStyle::Rounded => &self.rounded,
            BorderStyle::Heavy => &self.heavy,
        }
    }
}

/// Upstream OpenTUI's `BorderChars` table, built on first use.
pub static BORDER_CHARS: LazyLock<BorderCharsRecord> = LazyLock::new(|| BorderCharsRecord {
    single: BorderCharacters::single(),
    double: BorderCharacters::double(),
    rounded: BorderCharacters::rounded(),
    heavy: BorderCharacters::heavy(),
});

/// Upstream's `borderCharsToArray`: the first code point of each of the eleven
/// strings, in upstream's order from `top_left` to `cross`.
///
/// An empty string gives `0`: upstream's `codePointAt(0)` returns `undefined`
/// there, and a `Uint32Array` stores that as `0`.
#[must_use]
pub fn border_chars_to_array(chars: &BorderCharacters) -> [u32; 11] {
    [
        &chars.top_left,
        &chars.top_right,
        &chars.bottom_left,
        &chars.bottom_right,
        &chars.horizontal,
        &chars.vertical,
        &chars.top_t,
        &chars.bottom_t,
        &chars.left_t,
        &chars.right_t,
        &chars.cross,
    ]
    .map(|value| value.chars().next().map_or(0, u32::from))
}

/// The code point of each character, for the compile-time array table.
const fn code_points(table: [char; 11]) -> [u32; 11] {
    let mut points = [0; 11];
    let mut index = 0;
    while index < points.len() {
        points[index] = table[index] as u32;
        index += 1;
    }
    points
}

/// Upstream OpenTUI's `BorderCharArrays` record: the
/// [`border_chars_to_array`] form of each [`BORDER_CHARS`] entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BorderCharArraysRecord {
    /// Upstream's `single` entry.
    pub single: [u32; 11],
    /// Upstream's `double` entry.
    pub double: [u32; 11],
    /// Upstream's `rounded` entry.
    pub rounded: [u32; 11],
    /// Upstream's `heavy` entry.
    pub heavy: [u32; 11],
}

impl BorderCharArraysRecord {
    /// Upstream's `BorderCharArrays[style]`.
    #[must_use]
    pub const fn for_style(&self, style: BorderStyle) -> &[u32; 11] {
        match style {
            BorderStyle::Single => &self.single,
            BorderStyle::Double => &self.double,
            BorderStyle::Rounded => &self.rounded,
            BorderStyle::Heavy => &self.heavy,
        }
    }
}

/// Upstream OpenTUI's `BorderCharArrays` table, computed at compile time from
/// the same characters as [`BORDER_CHARS`].
pub static BORDER_CHAR_ARRAYS: BorderCharArraysRecord = BorderCharArraysRecord {
    single: code_points(SINGLE),
    double: code_points(DOUBLE),
    rounded: code_points(ROUNDED),
    heavy: code_points(HEAVY),
};

/// One member of upstream OpenTUI's `BorderSides` string union.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderSides {
    /// The top border side.
    Top,
    /// The right border side.
    Right,
    /// The bottom border side.
    Bottom,
    /// The left border side.
    Left,
}

/// The four booleans in upstream OpenTUI's `BorderSidesConfig` interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BorderSidesConfig {
    /// Whether the top border is enabled.
    pub top: bool,
    /// Whether the right border is enabled.
    pub right: bool,
    /// Whether the bottom border is enabled.
    pub bottom: bool,
    /// Whether the left border is enabled.
    pub left: bool,
}

/// Rust's form of upstream's `boolean | BorderSides[]` border value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BorderSetting {
    /// An upstream boolean border value.
    Enabled(bool),
    /// An upstream array of named border sides.
    Sides(Vec<BorderSides>),
}

/// Convert side booleans as upstream's `getBorderFromSides` helper does.
#[must_use]
pub fn get_border_from_sides(sides: BorderSidesConfig) -> BorderSetting {
    let mut result = Vec::new();
    if sides.top {
        result.push(BorderSides::Top);
    }
    if sides.right {
        result.push(BorderSides::Right);
    }
    if sides.bottom {
        result.push(BorderSides::Bottom);
    }
    if sides.left {
        result.push(BorderSides::Left);
    }
    if result.is_empty() {
        BorderSetting::Enabled(false)
    } else {
        BorderSetting::Sides(result)
    }
}

/// Convert an upstream border value as its `getBorderSides` helper does.
#[must_use]
pub fn get_border_sides(border: &BorderSetting) -> BorderSidesConfig {
    match border {
        BorderSetting::Enabled(true) => BorderSidesConfig {
            top: true,
            right: true,
            bottom: true,
            left: true,
        },
        BorderSetting::Sides(sides) => BorderSidesConfig {
            top: sides.contains(&BorderSides::Top),
            right: sides.contains(&BorderSides::Right),
            bottom: sides.contains(&BorderSides::Bottom),
            left: sides.contains(&BorderSides::Left),
        },
        BorderSetting::Enabled(false) => BorderSidesConfig::default(),
    }
}

/// Upstream OpenTUI's `BorderConfig` record.
///
/// Upstream exports this record as a type only; no upstream function reads
/// it. Build it with [`BorderConfig::new`] and set the optional fields
/// directly.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BorderConfig {
    /// Upstream's `borderStyle`.
    pub border_style: BorderStyle,
    /// Upstream's `border`: `true`, `false`, or a list of sides.
    pub border: BorderSetting,
    /// Upstream's optional `borderColor`.
    pub border_color: Option<ColorInput>,
    /// Upstream's optional `customBorderChars`.
    pub custom_border_chars: Option<BorderCharacters>,
}

impl BorderConfig {
    /// Build a config from upstream's two required fields. The optional
    /// fields start as `None`.
    #[must_use]
    pub const fn new(border_style: BorderStyle, border: BorderSetting) -> Self {
        Self {
            border_style,
            border,
            border_color: None,
            custom_border_chars: None,
        }
    }
}

/// Upstream OpenTUI's `BoxDrawOptions` record.
///
/// Upstream exports this record as a type only; its `OptimizedBuffer.drawBox`
/// takes a different inline type. The coordinates use the native `drawBox`
/// types: signed `x` and `y`, unsigned `width` and `height`. Upstream's
/// optional `shouldFill`, `titleAlignment`, and `bottomTitleAlignment` are
/// plain fields here. An absent upstream value reads as `false` or
/// [`TitleAlign::Left`], which is how upstream's `drawBox` treats it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct BoxDrawOptions {
    /// Upstream's `x`.
    pub x: i32,
    /// Upstream's `y`.
    pub y: i32,
    /// Upstream's `width`.
    pub width: u32,
    /// Upstream's `height`.
    pub height: u32,
    /// Upstream's `borderStyle`.
    pub border_style: BorderStyle,
    /// Upstream's `border`: `true`, `false`, or a list of sides.
    pub border: BorderSetting,
    /// Upstream's `borderColor`.
    pub border_color: ColorInput,
    /// Upstream's optional `customBorderChars`.
    pub custom_border_chars: Option<BorderCharacters>,
    /// Upstream's `backgroundColor`.
    pub background_color: ColorInput,
    /// Upstream's `shouldFill`.
    pub should_fill: bool,
    /// Upstream's optional `title`.
    pub title: Option<String>,
    /// Upstream's `titleAlignment`.
    pub title_alignment: TitleAlign,
    /// Upstream's optional `bottomTitle`.
    pub bottom_title: Option<String>,
    /// Upstream's `bottomTitleAlignment`.
    pub bottom_title_alignment: TitleAlign,
}

impl BoxDrawOptions {
    /// Build draw options from upstream's eight required fields. The optional
    /// fields start as `None`, `should_fill` starts as `false`, and both
    /// alignments start as [`TitleAlign::Left`].
    #[must_use]
    pub fn new(
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        border_style: BorderStyle,
        border: BorderSetting,
        border_color: impl Into<ColorInput>,
        background_color: impl Into<ColorInput>,
    ) -> Self {
        Self {
            x,
            y,
            width,
            height,
            border_style,
            border,
            border_color: border_color.into(),
            custom_border_chars: None,
            background_color: background_color.into(),
            should_fill: false,
            title: None,
            title_alignment: TitleAlign::Left,
            bottom_title: None,
            bottom_title_alignment: TitleAlign::Left,
        }
    }
}

/// Which corner of a box two perpendicular border sides meet at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BoxCorner {
    /// Top-left corner (top + left sides).
    TopLeft,
    /// Top-right corner (top + right sides).
    TopRight,
    /// Bottom-left corner (bottom + left sides).
    BottomLeft,
    /// Bottom-right corner (bottom + right sides).
    BottomRight,
}

/// Per-side [`BorderStyle`] overrides for a box (`anomalyco/opentui` PR #2114/#2115).
///
/// Any side left as `None` inherits the box's base border style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxSideStyles {
    /// Optional style override for the top edge.
    pub top: Option<BorderStyle>,
    /// Optional style override for the right edge.
    pub right: Option<BorderStyle>,
    /// Optional style override for the bottom edge.
    pub bottom: Option<BorderStyle>,
    /// Optional style override for the left edge.
    pub left: Option<BorderStyle>,
}

impl BoxSideStyles {
    /// Empty per-side style overrides (all sides inherit the base style).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            top: None,
            right: None,
            bottom: None,
            left: None,
        }
    }

    /// Override the top side style.
    #[must_use]
    pub const fn with_top(mut self, style: BorderStyle) -> Self {
        self.top = Some(style);
        self
    }

    /// Override the right side style.
    #[must_use]
    pub const fn with_right(mut self, style: BorderStyle) -> Self {
        self.right = Some(style);
        self
    }

    /// Override the bottom side style.
    #[must_use]
    pub const fn with_bottom(mut self, style: BorderStyle) -> Self {
        self.bottom = Some(style);
        self
    }

    /// Override the left side style.
    #[must_use]
    pub const fn with_left(mut self, style: BorderStyle) -> Self {
        self.left = Some(style);
        self
    }

    /// Look up the style override for `side`.
    #[must_use]
    pub const fn get(self, side: BorderSides) -> Option<BorderStyle> {
        match side {
            BorderSides::Top => self.top,
            BorderSides::Right => self.right,
            BorderSides::Bottom => self.bottom,
            BorderSides::Left => self.left,
        }
    }

    /// Set or clear the style override for `side`.
    pub const fn set(&mut self, side: BorderSides, style: Option<BorderStyle>) {
        match side {
            BorderSides::Top => self.top = style,
            BorderSides::Right => self.right = style,
            BorderSides::Bottom => self.bottom = style,
            BorderSides::Left => self.left = style,
        }
    }

    /// Whether no side has an override.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.top.is_none() && self.right.is_none() && self.bottom.is_none() && self.left.is_none()
    }
}

/// Per-side border foreground colour overrides for a box (`anomalyco/opentui` PR #2114/#2115).
///
/// Any side left as `None` inherits the box's base border colour.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxSideColors {
    /// Optional colour override for the top edge and top corners.
    pub top: Option<Rgba>,
    /// Optional colour override for the right edge.
    pub right: Option<Rgba>,
    /// Optional colour override for the bottom edge and bottom corners.
    pub bottom: Option<Rgba>,
    /// Optional colour override for the left edge.
    pub left: Option<Rgba>,
}

impl BoxSideColors {
    /// Empty per-side colour overrides (all sides inherit the base colour).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            top: None,
            right: None,
            bottom: None,
            left: None,
        }
    }

    /// Override the top side colour.
    #[must_use]
    pub const fn with_top(mut self, color: Rgba) -> Self {
        self.top = Some(color);
        self
    }

    /// Override the right side colour.
    #[must_use]
    pub const fn with_right(mut self, color: Rgba) -> Self {
        self.right = Some(color);
        self
    }

    /// Override the bottom side colour.
    #[must_use]
    pub const fn with_bottom(mut self, color: Rgba) -> Self {
        self.bottom = Some(color);
        self
    }

    /// Override the left side colour.
    #[must_use]
    pub const fn with_left(mut self, color: Rgba) -> Self {
        self.left = Some(color);
        self
    }

    /// Look up the colour override for `side`.
    #[must_use]
    pub const fn get(self, side: BorderSides) -> Option<Rgba> {
        match side {
            BorderSides::Top => self.top,
            BorderSides::Right => self.right,
            BorderSides::Bottom => self.bottom,
            BorderSides::Left => self.left,
        }
    }

    /// Set or clear the colour override for `side`.
    pub const fn set(&mut self, side: BorderSides, color: Option<Rgba>) {
        match side {
            BorderSides::Top => self.top = color,
            BorderSides::Right => self.right = color,
            BorderSides::Bottom => self.bottom = color,
            BorderSides::Left => self.left = color,
        }
    }

    /// Whether no side has an override.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.top.is_none() && self.right.is_none() && self.bottom.is_none() && self.left.is_none()
    }
}

/// Return the `(horizontal, vertical)` edge glyphs for a [`BorderStyle`].
pub const fn border_style_edges(style: BorderStyle) -> (char, char) {
    match style {
        BorderStyle::Single | BorderStyle::Rounded => ('─', '│'),
        BorderStyle::Double => ('═', '║'),
        BorderStyle::Heavy => ('━', '┃'),
    }
}

/// Resolve the box-drawing corner glyph where a `horizontal` border style
/// meets a `vertical` border style (`anomalyco/opentui` PR #2114).
///
/// Covers all combinations of [`BorderStyle`], using Unicode mixed
/// single/double (`╒╓╕╖╘╙╛╜`) and light/heavy (`┍┎┑┒┕┖┙┚`) joins where
/// defined and letting the horizontal style take precedence where Unicode
/// defines no mixed glyph (`Double` + `Heavy`, `Single` + `Rounded`).
#[must_use]
pub const fn box_corner_char(
    corner: BoxCorner,
    horizontal: BorderStyle,
    vertical: BorderStyle,
) -> char {
    let corners = match (horizontal, vertical) {
        (BorderStyle::Single, BorderStyle::Single | BorderStyle::Rounded) => ['┌', '┐', '└', '┘'],
        (BorderStyle::Rounded, BorderStyle::Single | BorderStyle::Rounded) => ['╭', '╮', '╰', '╯'],
        (BorderStyle::Double, BorderStyle::Double | BorderStyle::Heavy) => ['╔', '╗', '╚', '╝'],
        (BorderStyle::Heavy, BorderStyle::Heavy | BorderStyle::Double) => ['┏', '┓', '┗', '┛'],
        (BorderStyle::Double, BorderStyle::Single | BorderStyle::Rounded) => ['╒', '╕', '╘', '╛'],
        (BorderStyle::Single | BorderStyle::Rounded, BorderStyle::Double) => ['╓', '╖', '╙', '╜'],
        (BorderStyle::Heavy, BorderStyle::Single | BorderStyle::Rounded) => ['┍', '┑', '┕', '┙'],
        (BorderStyle::Single | BorderStyle::Rounded, BorderStyle::Heavy) => ['┎', '┒', '┖', '┚'],
    };
    match corner {
        BoxCorner::TopLeft => corners[0],
        BoxCorner::TopRight => corners[1],
        BoxCorner::BottomLeft => corners[2],
        BoxCorner::BottomRight => corners[3],
    }
}

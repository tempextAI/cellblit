//! Owned styled-text chunks matching OpenTUI's `lib/styled-text.ts` helpers.

use crate::color::{ColorInput, ColorParseError, Rgba, parse_color_input};
use crate::style::TextAttributes;

/// The inline link object stored on upstream OpenTUI's `TextChunk.link` field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextChunkLink {
    /// The link destination mirrored from upstream's `{ url: string }` object.
    pub url: String,
}

/// An owned run of text and optional styling matching OpenTUI's `TextChunk`.
#[derive(Clone, Debug, PartialEq)]
pub struct TextChunk {
    /// The text carried by this upstream-compatible chunk.
    pub text: String,
    /// The optional foreground color from upstream's `fg` field.
    pub fg: Option<Rgba>,
    /// The optional background color from upstream's `bg` field.
    pub bg: Option<Rgba>,
    /// The optional bit set from upstream's `attributes` field.
    pub attributes: Option<TextAttributes>,
    /// The optional link object from upstream's `link` field. Drawing reads
    /// only the link ID in [`attributes`](Self::attributes), not this field.
    /// To set that ID from a [`LinkPool`](crate::LinkPool), pass the text
    /// through [`allocate_styled_text_links`](crate::allocate_styled_text_links)
    /// or [`TextRenderable::set_styled_content_with_links`](crate::TextRenderable::set_styled_content_with_links).
    pub link: Option<TextChunkLink>,
}

/// An owned list of [`TextChunk`] values matching OpenTUI's `StyledText`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyledText {
    /// The chunks held by upstream's `StyledText.chunks` property.
    pub chunks: Vec<TextChunk>,
}

impl StyledText {
    /// Construct a styled value as upstream's `StyledText` constructor does.
    #[must_use]
    pub fn new(chunks: Vec<TextChunk>) -> Self {
        Self { chunks }
    }

    /// Join chunk text in order, without applying or emitting styling.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.chunks
            .iter()
            .map(|chunk| chunk.text.as_str())
            .collect()
    }

    /// True when this value consists of a single unstyled chunk matching `text`.
    #[must_use]
    pub(crate) fn is_single_unstyled_text(&self, text: &str) -> bool {
        let [chunk] = self.chunks.as_slice() else {
            return false;
        };
        chunk.fg.is_none()
            && chunk.bg.is_none()
            && chunk.attributes.is_none()
            && chunk.link.is_none()
            && chunk.text == text
    }
}

impl From<&str> for StyledText {
    /// Convert a string as upstream's `stringToStyledText` helper does.
    fn from(content: &str) -> Self {
        Self::from(content.to_owned())
    }
}

impl From<String> for StyledText {
    /// Convert an owned string as upstream's `stringToStyledText` helper does.
    fn from(content: String) -> Self {
        Self::new(vec![TextChunk {
            text: content,
            fg: None,
            bg: None,
            attributes: None,
            link: None,
        }])
    }
}

/// A color accepted by the styled-text helpers, matching upstream's `Color` alias.
pub type Color = ColorInput;

/// A value accepted by styled-text helpers, matching upstream's `StylableInput` union.
#[derive(Clone, Debug, PartialEq)]
pub enum StylableInput {
    /// A JavaScript string, boolean, or number converted to its text form.
    Text(String),
    /// An existing chunk whose styling will be preserved or extended.
    Chunk(TextChunk),
}

impl StylableInput {
    fn into_chunk(self) -> TextChunk {
        match self {
            Self::Text(text) => TextChunk {
                text,
                fg: None,
                bg: None,
                attributes: None,
                link: None,
            },
            Self::Chunk(chunk) => chunk,
        }
    }
}

impl From<&str> for StylableInput {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for StylableInput {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<bool> for StylableInput {
    fn from(value: bool) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<TextChunk> for StylableInput {
    fn from(value: TextChunk) -> Self {
        Self::Chunk(value)
    }
}

macro_rules! impl_number_input {
    ($($type:ty),+ $(,)?) => {
        $(
            impl From<$type> for StylableInput {
                fn from(value: $type) -> Self {
                    Self::Text(value.to_string())
                }
            }
        )+
    };
}

impl_number_input!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

/// Optional style fields matching OpenTUI's `StyleAttrs` interface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleAttrs {
    /// The optional foreground color passed to upstream's `applyStyle`.
    pub fg: Option<Color>,
    /// The optional background color passed to upstream's `applyStyle`.
    pub bg: Option<Color>,
    /// Whether to add upstream's bold attribute.
    pub bold: bool,
    /// Whether to add upstream's italic attribute.
    pub italic: bool,
    /// Whether to add upstream's underline attribute.
    pub underline: bool,
    /// Whether to add upstream's strikethrough attribute.
    pub strikethrough: bool,
    /// Whether to add upstream's dim attribute.
    pub dim: bool,
    /// Whether to add upstream's reverse attribute.
    pub reverse: bool,
    /// Whether to add upstream's blink attribute.
    pub blink: bool,
}

impl StyleAttrs {
    fn text_attributes(&self) -> TextAttributes {
        let mut attributes = TextAttributes::empty();
        attributes.set(TextAttributes::BOLD, self.bold);
        attributes.set(TextAttributes::ITALIC, self.italic);
        attributes.set(TextAttributes::UNDERLINE, self.underline);
        attributes.set(TextAttributes::STRIKETHROUGH, self.strikethrough);
        attributes.set(TextAttributes::DIM, self.dim);
        attributes.set(TextAttributes::INVERSE, self.reverse);
        attributes.set(TextAttributes::BLINK, self.blink);
        attributes
    }
}

fn apply_resolved_style(
    input: impl Into<StylableInput>,
    fg: Option<Rgba>,
    bg: Option<Rgba>,
    attributes: TextAttributes,
) -> TextChunk {
    let mut chunk = input.into().into_chunk();
    if let Some(fg) = fg {
        chunk.fg = Some(fg);
    }
    if let Some(bg) = bg {
        chunk.bg = Some(bg);
    }
    chunk.attributes = Some(chunk.attributes.unwrap_or_default() | attributes);
    chunk
}

/// Apply optional colors and text attributes as upstream's `applyStyle` does.
///
/// # Errors
///
/// Returns [`ColorParseError`] for the inherited JavaScript object keys for
/// which upstream calls `hexToRgb` with a non-string value.
pub fn apply_style(
    input: impl Into<StylableInput>,
    style: &StyleAttrs,
) -> Result<TextChunk, ColorParseError> {
    let parse_optional = |color: &Option<Color>| match color {
        Some(ColorInput::String(color)) if color.is_empty() => Ok(None),
        Some(color) => parse_color_input(color).map(Some),
        None => Ok(None),
    };
    let fg = parse_optional(&style.fg)?;
    let bg = parse_optional(&style.bg)?;
    Ok(apply_resolved_style(input, fg, bg, style.text_attributes()))
}

macro_rules! foreground_helper {
    ($name:ident, $doc:literal, $color:expr) => {
        #[doc = $doc]
        #[must_use]
        pub fn $name(input: impl Into<StylableInput>) -> TextChunk {
            apply_resolved_style(input, Some($color), None, TextAttributes::empty())
        }
    };
}

macro_rules! background_helper {
    ($name:ident, $doc:literal, $color:expr) => {
        #[doc = $doc]
        #[must_use]
        pub fn $name(input: impl Into<StylableInput>) -> TextChunk {
            apply_resolved_style(input, None, Some($color), TextAttributes::empty())
        }
    };
}

macro_rules! attribute_helper {
    ($name:ident, $doc:literal, $attribute:expr) => {
        #[doc = $doc]
        #[must_use]
        pub fn $name(input: impl Into<StylableInput>) -> TextChunk {
            apply_resolved_style(input, None, None, $attribute)
        }
    };
}

foreground_helper!(
    black,
    "Set the foreground to upstream's `black` color.",
    Rgba::from_rgb_u8(0x00, 0x00, 0x00)
);
foreground_helper!(
    red,
    "Set the foreground to upstream's `red` color.",
    Rgba::from_rgb_u8(0xFF, 0x00, 0x00)
);
foreground_helper!(
    green,
    "Set the foreground to upstream's `green` color.",
    Rgba::from_rgb_u8(0x00, 0x80, 0x00)
);
foreground_helper!(
    yellow,
    "Set the foreground to upstream's `yellow` color.",
    Rgba::from_rgb_u8(0xFF, 0xFF, 0x00)
);
foreground_helper!(
    blue,
    "Set the foreground to upstream's `blue` color.",
    Rgba::from_rgb_u8(0x00, 0x00, 0xFF)
);
foreground_helper!(
    magenta,
    "Set the foreground to upstream's `magenta` color.",
    Rgba::from_rgb_u8(0xFF, 0x00, 0xFF)
);
foreground_helper!(
    cyan,
    "Set the foreground to upstream's `cyan` color.",
    Rgba::from_rgb_u8(0x00, 0xFF, 0xFF)
);
foreground_helper!(
    white,
    "Set the foreground to upstream's `white` color.",
    Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF)
);
foreground_helper!(
    bright_black,
    "Set the foreground to upstream's `brightBlack` color.",
    Rgba::from_rgb_u8(0x66, 0x66, 0x66)
);
foreground_helper!(
    bright_red,
    "Set the foreground to upstream's `brightRed` color.",
    Rgba::from_rgb_u8(0xFF, 0x66, 0x66)
);
foreground_helper!(
    bright_green,
    "Set the foreground to upstream's `brightGreen` color.",
    Rgba::from_rgb_u8(0x66, 0xFF, 0x66)
);
foreground_helper!(
    bright_yellow,
    "Set the foreground to upstream's `brightYellow` color.",
    Rgba::from_rgb_u8(0xFF, 0xFF, 0x66)
);
foreground_helper!(
    bright_blue,
    "Set the foreground to upstream's `brightBlue` color.",
    Rgba::from_rgb_u8(0x66, 0x66, 0xFF)
);
foreground_helper!(
    bright_magenta,
    "Set the foreground to upstream's `brightMagenta` color.",
    Rgba::from_rgb_u8(0xFF, 0x66, 0xFF)
);
foreground_helper!(
    bright_cyan,
    "Set the foreground to upstream's `brightCyan` color.",
    Rgba::from_rgb_u8(0x66, 0xFF, 0xFF)
);
foreground_helper!(
    bright_white,
    "Set the foreground to upstream's `brightWhite` color.",
    Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF)
);

background_helper!(
    bg_black,
    "Set the background to upstream's `black` color.",
    Rgba::from_rgb_u8(0x00, 0x00, 0x00)
);
background_helper!(
    bg_red,
    "Set the background to upstream's `red` color.",
    Rgba::from_rgb_u8(0xFF, 0x00, 0x00)
);
background_helper!(
    bg_green,
    "Set the background to upstream's `green` color.",
    Rgba::from_rgb_u8(0x00, 0x80, 0x00)
);
background_helper!(
    bg_yellow,
    "Set the background to upstream's `yellow` color.",
    Rgba::from_rgb_u8(0xFF, 0xFF, 0x00)
);
background_helper!(
    bg_blue,
    "Set the background to upstream's `blue` color.",
    Rgba::from_rgb_u8(0x00, 0x00, 0xFF)
);
background_helper!(
    bg_magenta,
    "Set the background to upstream's `magenta` color.",
    Rgba::from_rgb_u8(0xFF, 0x00, 0xFF)
);
background_helper!(
    bg_cyan,
    "Set the background to upstream's `cyan` color.",
    Rgba::from_rgb_u8(0x00, 0xFF, 0xFF)
);
background_helper!(
    bg_white,
    "Set the background to upstream's `white` color.",
    Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF)
);

attribute_helper!(
    bold,
    "Add upstream's bold text attribute.",
    TextAttributes::BOLD
);
attribute_helper!(
    italic,
    "Add upstream's italic text attribute.",
    TextAttributes::ITALIC
);
attribute_helper!(
    underline,
    "Add upstream's underline text attribute.",
    TextAttributes::UNDERLINE
);
attribute_helper!(
    strikethrough,
    "Add upstream's strikethrough text attribute.",
    TextAttributes::STRIKETHROUGH
);
attribute_helper!(
    dim,
    "Add upstream's dim text attribute.",
    TextAttributes::DIM
);
attribute_helper!(
    reverse,
    "Add upstream's reverse text attribute.",
    TextAttributes::INVERSE
);
attribute_helper!(
    blink,
    "Add upstream's blink text attribute.",
    TextAttributes::BLINK
);

/// Set a custom foreground color as upstream's curried `fg(color)` helper does.
///
/// Rust takes the input as a second argument instead of returning a closure.
///
/// # Errors
///
/// Returns [`ColorParseError`] where upstream throws while parsing the color.
pub fn fg(
    color: impl Into<ColorInput>,
    input: impl Into<StylableInput>,
) -> Result<TextChunk, ColorParseError> {
    let color = parse_color_input(&color.into())?;
    Ok(apply_resolved_style(
        input,
        Some(color),
        None,
        TextAttributes::empty(),
    ))
}

/// Set a custom background color as upstream's curried `bg(color)` helper does.
///
/// Rust takes the input as a second argument instead of returning a closure.
///
/// # Errors
///
/// Returns [`ColorParseError`] where upstream throws while parsing the color.
pub fn bg(
    color: impl Into<ColorInput>,
    input: impl Into<StylableInput>,
) -> Result<TextChunk, ColorParseError> {
    let color = parse_color_input(&color.into())?;
    Ok(apply_resolved_style(
        input,
        None,
        Some(color),
        TextAttributes::empty(),
    ))
}

/// Set a link as upstream's curried `link(url)` helper does.
///
/// Rust takes the input as a second argument instead of returning a closure.
#[must_use]
pub fn link(url: impl Into<String>, input: impl Into<StylableInput>) -> TextChunk {
    let mut chunk = input.into().into_chunk();
    chunk.link = Some(TextChunkLink { url: url.into() });
    chunk
}

/// Combine template fragments and values as upstream's `t` helper does.
///
/// `strings` should contain one more entry than `values`, as a JavaScript
/// template literal does. Extra values are ignored and missing values leave
/// only the remaining string fragments.
#[must_use]
pub fn t(strings: &[&str], values: impl IntoIterator<Item = StylableInput>) -> StyledText {
    let values: Vec<StylableInput> = values.into_iter().collect();
    let mut chunks = Vec::new();
    for (index, raw) in strings.iter().enumerate() {
        if !raw.is_empty() {
            chunks.push(TextChunk {
                text: (*raw).to_owned(),
                fg: None,
                bg: None,
                attributes: Some(TextAttributes::empty()),
                link: None,
            });
        }
        if let Some(value) = values.get(index) {
            let mut chunk = value.clone().into_chunk();
            if matches!(value, StylableInput::Text(_)) {
                chunk.attributes = Some(TextAttributes::empty());
            }
            chunks.push(chunk);
        }
    }
    StyledText::new(chunks)
}

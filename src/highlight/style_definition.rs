//! Upstream syntax-style records and scope-table conversion.
//!
//! These types are the Rust form of the records that upstream OpenTUI exports
//! from `packages/core/src/syntax-style.ts` at the stable pin `da5507e1`. The
//! file is unchanged at the reviewed head `32d67005`.
//!
//! Unlike [`Style`], these records keep each flag as an `Option<bool>`. When
//! styles merge, an unset flag keeps the earlier value and `Some(false)`
//! clears it. The methods of upstream's `SyntaxStyle` class are on
//! [`SyntaxStyleRegistry`](super::SyntaxStyleRegistry).

use crate::color::{ColorInput, ColorParseError, Rgba, parse_color_input};
use crate::style::{Style, TextAttributes};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A resolved syntax style whose fields may each be unset.
///
/// This is upstream's `StyleDefinition`. [`convert_theme_to_styles`] returns
/// it, and [`SyntaxStyleRegistry::get_style`](super::SyntaxStyleRegistry::get_style)
/// returns the one registered under a name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct StyleDefinition {
    /// Foreground color, or `None` when the style sets none.
    pub fg: Option<Rgba>,
    /// Background color, or `None` when the style sets none.
    pub bg: Option<Rgba>,
    /// Bold, or `None` when the style leaves it unset.
    pub bold: Option<bool>,
    /// Italic, or `None` when the style leaves it unset.
    pub italic: Option<bool>,
    /// Underline, or `None` when the style leaves it unset.
    pub underline: Option<bool>,
    /// Dim, or `None` when the style leaves it unset.
    pub dim: Option<bool>,
}

impl StyleDefinition {
    /// A definition that sets no field.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            fg: None,
            bg: None,
            bold: None,
            italic: None,
            underline: None,
            dim: None,
        }
    }

    /// This definition with the foreground color set.
    #[must_use]
    pub const fn with_fg(mut self, color: Rgba) -> Self {
        self.fg = Some(color);
        self
    }

    /// This definition with the background color set.
    #[must_use]
    pub const fn with_bg(mut self, color: Rgba) -> Self {
        self.bg = Some(color);
        self
    }

    /// This definition with bold set to `bold`.
    #[must_use]
    pub const fn with_bold(mut self, bold: bool) -> Self {
        self.bold = Some(bold);
        self
    }

    /// This definition with italic set to `italic`.
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = Some(italic);
        self
    }

    /// This definition with underline set to `underline`.
    #[must_use]
    pub const fn with_underline(mut self, underline: bool) -> Self {
        self.underline = Some(underline);
        self
    }

    /// This definition with dim set to `dim`.
    #[must_use]
    pub const fn with_dim(mut self, dim: bool) -> Self {
        self.dim = Some(dim);
        self
    }

    /// The attribute bits for the four flags.
    ///
    /// Upstream's `createTextAttributes` computes the same bits. A flag adds
    /// its bit only when it is `Some(true)`.
    #[must_use]
    pub fn attributes(&self) -> TextAttributes {
        [
            (self.bold, TextAttributes::BOLD),
            (self.italic, TextAttributes::ITALIC),
            (self.underline, TextAttributes::UNDERLINE),
            (self.dim, TextAttributes::DIM),
        ]
        .into_iter()
        .filter(|(flag, _)| *flag == Some(true))
        .fold(TextAttributes::empty(), |bits, (_, bit)| bits | bit)
    }

    /// Copy every field that `other` sets over this definition.
    ///
    /// This is one step of upstream's `mergeStyles`: a set color replaces the
    /// color, and a set flag replaces the flag, including `Some(false)`.
    fn overlay(&mut self, other: &Self) {
        self.fg = other.fg.or(self.fg);
        self.bg = other.bg.or(self.bg);
        self.bold = other.bold.or(self.bold);
        self.italic = other.italic.or(self.italic);
        self.underline = other.underline.or(self.underline);
        self.dim = other.dim.or(self.dim);
    }
}

impl From<StyleDefinition> for Style {
    /// The cell style for a definition: its colors and its attribute bits.
    fn from(definition: StyleDefinition) -> Self {
        Self {
            fg: definition.fg,
            bg: definition.bg,
            attributes: definition.attributes(),
        }
    }
}

impl From<Style> for StyleDefinition {
    /// The definition for a cell style.
    ///
    /// Each of the bold, italic, underline, and dim bits that the style sets
    /// becomes `Some(true)`, and each clear bit becomes `None`. The record has
    /// no field for the other attribute bits or a link ID, so they are not
    /// carried.
    fn from(style: Style) -> Self {
        let flag = |bit: TextAttributes| style.attributes.contains(bit).then_some(true);
        Self {
            fg: style.fg,
            bg: style.bg,
            bold: flag(TextAttributes::BOLD),
            italic: flag(TextAttributes::ITALIC),
            underline: flag(TextAttributes::UNDERLINE),
            dim: flag(TextAttributes::DIM),
        }
    }
}

/// A syntax style as a caller writes it, with colors not yet parsed.
///
/// This is upstream's `StyleDefinitionInput`, the argument of
/// [`SyntaxStyleRegistry::register_style`](super::SyntaxStyleRegistry::register_style).
/// A color is a [`ColorInput`]. Registration parses it with upstream's
/// `parseColor` rules, and an empty string counts as no color.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct StyleDefinitionInput {
    /// Foreground color, or `None` when the style sets none.
    pub fg: Option<ColorInput>,
    /// Background color, or `None` when the style sets none.
    pub bg: Option<ColorInput>,
    /// Bold, or `None` when the style leaves it unset.
    pub bold: Option<bool>,
    /// Italic, or `None` when the style leaves it unset.
    pub italic: Option<bool>,
    /// Underline, or `None` when the style leaves it unset.
    pub underline: Option<bool>,
    /// Dim, or `None` when the style leaves it unset.
    pub dim: Option<bool>,
}

impl StyleDefinitionInput {
    /// An input that sets no field.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            fg: None,
            bg: None,
            bold: None,
            italic: None,
            underline: None,
            dim: None,
        }
    }

    /// This input with the foreground color set.
    #[must_use]
    pub fn with_fg(mut self, color: impl Into<ColorInput>) -> Self {
        self.fg = Some(color.into());
        self
    }

    /// This input with the background color set.
    #[must_use]
    pub fn with_bg(mut self, color: impl Into<ColorInput>) -> Self {
        self.bg = Some(color.into());
        self
    }

    /// This input with bold set to `bold`.
    #[must_use]
    pub fn with_bold(mut self, bold: bool) -> Self {
        self.bold = Some(bold);
        self
    }

    /// This input with italic set to `italic`.
    #[must_use]
    pub fn with_italic(mut self, italic: bool) -> Self {
        self.italic = Some(italic);
        self
    }

    /// This input with underline set to `underline`.
    #[must_use]
    pub fn with_underline(mut self, underline: bool) -> Self {
        self.underline = Some(underline);
        self
    }

    /// This input with dim set to `dim`.
    #[must_use]
    pub fn with_dim(mut self, dim: bool) -> Self {
        self.dim = Some(dim);
        self
    }

    /// The definition that upstream's `registerStyle` stores for this input.
    pub(super) fn resolve(&self) -> Result<StyleDefinition, ColorParseError> {
        Ok(StyleDefinition {
            fg: resolve_color(self.fg.as_ref())?,
            bg: resolve_color(self.bg.as_ref())?,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            dim: self.dim,
        })
    }
}

impl From<StyleDefinition> for StyleDefinitionInput {
    /// The input that registers `definition` unchanged.
    fn from(definition: StyleDefinition) -> Self {
        Self {
            fg: definition.fg.map(ColorInput::Rgba),
            bg: definition.bg.map(ColorInput::Rgba),
            bold: definition.bold,
            italic: definition.italic,
            underline: definition.underline,
            dim: definition.dim,
        }
    }
}

/// Parse an optional color as upstream does: a falsy value is no color.
///
/// Upstream tests `style.fg ? parseColor(style.fg) : null`. The only falsy
/// [`ColorInput`] is the empty string.
fn resolve_color(color: Option<&ColorInput>) -> Result<Option<Rgba>, ColorParseError> {
    match color {
        None => Ok(None),
        Some(ColorInput::String(text)) if text.is_empty() => Ok(None),
        Some(color) => parse_color_input(color).map(Some),
    }
}

/// The result of merging named syntax styles.
///
/// This is upstream's `MergedStyle`, which
/// [`SyntaxStyleRegistry::merge_styles`](super::SyntaxStyleRegistry::merge_styles)
/// returns. `attributes` is a [`TextAttributes`] set rather than a number. Its
/// bits have upstream's values: bold 1, dim 2, italic 4, and underline 8.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MergedStyle {
    /// Foreground color, or `None` when no merged style sets one.
    pub fg: Option<Rgba>,
    /// Background color, or `None` when no merged style sets one.
    pub bg: Option<Rgba>,
    /// The attribute bits of the merged flags.
    pub attributes: TextAttributes,
}

impl MergedStyle {
    /// Merge definitions in order, so a later definition wins for each field
    /// it sets.
    pub(super) fn from_definitions<'a>(
        definitions: impl IntoIterator<Item = &'a StyleDefinition>,
    ) -> Self {
        let mut merged = StyleDefinition::new();
        for definition in definitions {
            merged.overlay(definition);
        }
        Self {
            fg: merged.fg,
            bg: merged.bg,
            attributes: merged.attributes(),
        }
    }
}

impl From<MergedStyle> for Style {
    /// The cell style for a merged style.
    fn from(merged: MergedStyle) -> Self {
        Self {
            fg: merged.fg,
            bg: merged.bg,
            attributes: merged.attributes,
        }
    }
}

/// The style half of an upstream `ThemeTokenStyle` rule.
///
/// Upstream declares this record inline in `ThemeTokenStyle`. Its colors are
/// named `foreground` and `background`, where [`StyleDefinitionInput`] uses
/// `fg` and `bg`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ThemeStyleInput {
    /// Foreground color, or `None` when the rule sets none.
    pub foreground: Option<ColorInput>,
    /// Background color, or `None` when the rule sets none.
    pub background: Option<ColorInput>,
    /// Bold, or `None` when the rule leaves it unset.
    pub bold: Option<bool>,
    /// Italic, or `None` when the rule leaves it unset.
    pub italic: Option<bool>,
    /// Underline, or `None` when the rule leaves it unset.
    pub underline: Option<bool>,
    /// Dim, or `None` when the rule leaves it unset.
    pub dim: Option<bool>,
}

impl ThemeStyleInput {
    /// A rule style that sets no field.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            foreground: None,
            background: None,
            bold: None,
            italic: None,
            underline: None,
            dim: None,
        }
    }

    /// This rule style with the foreground color set.
    #[must_use]
    pub fn with_foreground(mut self, color: impl Into<ColorInput>) -> Self {
        self.foreground = Some(color.into());
        self
    }

    /// This rule style with the background color set.
    #[must_use]
    pub fn with_background(mut self, color: impl Into<ColorInput>) -> Self {
        self.background = Some(color.into());
        self
    }

    /// This rule style with bold set to `bold`.
    #[must_use]
    pub fn with_bold(mut self, bold: bool) -> Self {
        self.bold = Some(bold);
        self
    }

    /// This rule style with italic set to `italic`.
    #[must_use]
    pub fn with_italic(mut self, italic: bool) -> Self {
        self.italic = Some(italic);
        self
    }

    /// This rule style with underline set to `underline`.
    #[must_use]
    pub fn with_underline(mut self, underline: bool) -> Self {
        self.underline = Some(underline);
        self
    }

    /// This rule style with dim set to `dim`.
    #[must_use]
    pub fn with_dim(mut self, dim: bool) -> Self {
        self.dim = Some(dim);
        self
    }

    /// The definition that upstream's `convertThemeToStyles` builds.
    fn resolve(&self) -> Result<StyleDefinition, ColorParseError> {
        Ok(StyleDefinition {
            fg: resolve_color(self.foreground.as_ref())?,
            bg: resolve_color(self.background.as_ref())?,
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            dim: self.dim,
        })
    }
}

/// One rule of a scope-keyed theme, in upstream's exact form.
///
/// This is upstream's `ThemeTokenStyle`. The older Rust type
/// [`ThemeTokenStyle`](super::ThemeTokenStyle) keeps that name and holds a
/// resolved [`Style`], which cannot leave a flag unset. Use this type with
/// [`convert_theme_to_styles`] and
/// [`SyntaxStyleRegistry::from_theme_tokens`](super::SyntaxStyleRegistry::from_theme_tokens).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ThemeTokenStyleInput {
    /// The scope names this rule covers, such as `"keyword.control"`.
    pub scope: Vec<String>,
    /// The style for those scopes.
    pub style: ThemeStyleInput,
}

impl ThemeTokenStyleInput {
    /// A rule covering a single scope.
    #[must_use]
    pub fn new(scope: impl Into<String>, style: ThemeStyleInput) -> Self {
        Self {
            scope: vec![scope.into()],
            style,
        }
    }

    /// A rule covering several scopes.
    #[must_use]
    pub fn for_scopes<I, S>(scopes: I, style: ThemeStyleInput) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            scope: scopes.into_iter().map(Into::into).collect(),
            style,
        }
    }
}

/// Flatten a scope-keyed theme into one style definition per scope name.
///
/// This is upstream's `convertThemeToStyles`. Upstream returns a JavaScript
/// record. This function returns the entries of that record in the order
/// that `Object.entries` lists them:
///
/// - Names that are array indices, such as `"2"` or `"10"`, come first in
///   numeric order. An array index has only digits, no leading zero, and a
///   value below 2^32 - 1.
/// - Other names follow in the order of their first appearance.
/// - A later rule for a name replaces its definition and keeps its position.
/// - The scope `__proto__` is dropped. Upstream assigns each scope on a plain
///   object, and that assignment sets the object's prototype instead of
///   adding an entry.
///
/// A rule's colors are parsed with upstream's `parseColor` rules, and an
/// empty color string counts as no color. A flag is copied when it is set,
/// including `Some(false)`.
///
/// # Errors
///
/// Returns [`ColorParseError`] where upstream's `parseColor` throws, for the
/// color strings `constructor` and `__proto__` in any letter case, such as
/// `__PROTO__`.
pub fn convert_theme_to_styles(
    theme: &[ThemeTokenStyleInput],
) -> Result<Vec<(String, StyleDefinition)>, ColorParseError> {
    let mut entries: Vec<(String, StyleDefinition)> = Vec::new();
    let mut positions: HashMap<&str, usize> = HashMap::new();
    for rule in theme {
        let definition = rule.style.resolve()?;
        for scope in &rule.scope {
            if scope == "__proto__" {
                continue;
            }
            match positions.entry(scope.as_str()) {
                Entry::Occupied(slot) => {
                    if let Some(entry) = entries.get_mut(*slot.get()) {
                        entry.1 = definition;
                    }
                }
                Entry::Vacant(slot) => {
                    slot.insert(entries.len());
                    entries.push((scope.clone(), definition));
                }
            }
        }
    }
    // A stable sort keeps the other names in first-appearance order.
    entries.sort_by_key(|(name, _)| array_index(name).map_or((1, 0), |index| (0, index)));
    Ok(entries)
}

/// The numeric value of `name` when JavaScript treats it as an array index.
///
/// An object lists its array-index keys before its other keys, in numeric
/// order. An array index is the canonical decimal form of an integer from 0
/// to 2^32 - 2.
fn array_index(name: &str) -> Option<u32> {
    const MAX_ARRAY_INDEX: u32 = u32::MAX - 1;
    let canonical = !name.is_empty()
        && name.bytes().all(|byte| byte.is_ascii_digit())
        && (name == "0" || !name.starts_with('0'));
    if !canonical {
        return None;
    }
    name.parse::<u32>()
        .ok()
        .filter(|index| *index <= MAX_ARRAY_INDEX)
}

/// Upstream `SyntaxStyle`'s merged-style cache.
///
/// Entries are keyed by the merged style names joined with `:`. As upstream,
/// registering a style does not clear this cache, so a merge that is already
/// cached keeps its result until the cache is cleared. The mutex lets a
/// registry shared behind `&` or `Arc` fill its cache.
/// Maximum number of distinct composite style keys cached per registry.
const MAX_MERGED_STYLE_CACHE_ENTRIES: usize = 4_096;

#[derive(Debug, Default)]
pub(super) struct MergedStyleCache(Mutex<HashMap<String, MergedStyle>>);

impl MergedStyleCache {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, MergedStyle>> {
        // The lock is never held across a panic, so a poisoned map is intact.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cached merge for `key`, computing and storing it on a miss without
    /// allocating a `String` on cache hits.
    pub(super) fn get_or_merge(
        &self,
        key: &str,
        merge: impl FnOnce() -> MergedStyle,
    ) -> MergedStyle {
        let mut entries = self.entries();
        if let Some(&cached) = entries.get(key) {
            return cached;
        }
        if entries.len() >= MAX_MERGED_STYLE_CACHE_ENTRIES {
            if entries.capacity() > 512 {
                *entries = HashMap::new();
            } else {
                entries.clear();
            }
        }
        let value = merge();
        entries.insert(key.to_owned(), value);
        value
    }

    /// The number of cached merges.
    pub(super) fn len(&self) -> usize {
        self.entries().len()
    }

    /// Remove every cached merge.
    pub(super) fn clear(&self) {
        let mut entries = self.entries();
        if entries.capacity() > 512 {
            *entries = HashMap::new();
        } else {
            entries.clear();
        }
    }
}

impl Clone for MergedStyleCache {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.entries().clone()))
    }
}

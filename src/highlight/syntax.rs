//! Syntax style definitions and registry.

use super::style_definition::{
    MergedStyle, MergedStyleCache, StyleDefinition, StyleDefinitionInput, ThemeTokenStyleInput,
    convert_theme_to_styles,
};
use crate::color::ColorParseError;
use crate::highlight::theme::Theme;
use crate::highlight::token::TokenKind;
use crate::style::Style;
use std::collections::HashMap;

/// One rule in a scope-keyed theme: the scopes it covers and the style to
/// apply to them.
///
/// This mirrors upstream OpenTUI's `ThemeTokenStyle`, the element type its
/// `SyntaxStyle.fromTheme` consumes (pinned head `da5507e1`,
/// `packages/core/src/syntax-style.ts`). A rule names one or more scopes
/// because themes routinely give several scopes the same style.
///
/// This type holds a resolved [`Style`], so it cannot leave a flag unset or
/// set one to `false`. [`ThemeTokenStyleInput`] is upstream's exact form, with
/// [`ColorInput`](crate::color::ColorInput) colors and optional flags.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeTokenStyle {
    /// The scope names this rule covers, such as `"keyword.control"`.
    pub scope: Vec<String>,
    /// The style to apply to them.
    pub style: Style,
}

impl ThemeTokenStyle {
    /// A rule covering a single scope.
    #[must_use]
    pub fn new(scope: impl Into<String>, style: Style) -> Self {
        Self {
            scope: vec![scope.into()],
            style,
        }
    }

    /// A rule covering several scopes.
    #[must_use]
    pub fn for_scopes<I, S>(scopes: I, style: Style) -> Self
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

/// Named style for syntax highlighting.
#[derive(Clone, Debug)]
pub struct SyntaxStyle {
    /// Unique identifier.
    pub id: u32,
    /// Human-readable name.
    pub name: String,
    /// The style to apply.
    pub style: Style,
}

impl SyntaxStyle {
    /// Create a new syntax style.
    #[must_use]
    pub fn new(id: u32, name: impl Into<String>, style: Style) -> Self {
        Self {
            id,
            name: name.into(),
            style,
        }
    }

    /// The style a theme gives one token kind, as a named registry entry.
    ///
    /// The entry's id is the token kind's own index and its name is the
    /// kind's scope name, so an entry built from a theme is addressable both
    /// ways and two themes produce entries that line up by id.
    #[must_use]
    pub fn from_theme(theme: &Theme, kind: TokenKind) -> Self {
        Self::new(
            u32::try_from(kind.as_usize()).unwrap_or(u32::MAX),
            kind.scope_name(),
            *theme.style_for(kind),
        )
    }
}

/// Registry of syntax styles for a theme or language.
///
/// This registry is the Rust counterpart of upstream OpenTUI's `SyntaxStyle`
/// class (`packages/core/src/syntax-style.ts` at `da5507e1`). Upstream members
/// map to Rust as follows:
///
/// | Upstream | Rust |
/// | --- | --- |
/// | `SyntaxStyle.create()` | [`SyntaxStyleRegistry::new`] |
/// | `SyntaxStyle.fromTheme(theme)` | [`SyntaxStyleRegistry::from_theme_tokens`] |
/// | `SyntaxStyle.fromStyles(styles)` | [`SyntaxStyleRegistry::from_styles`] |
/// | `registerStyle(name, style)` | [`SyntaxStyleRegistry::register_style`] |
/// | `resolveStyleId(name)` | [`SyntaxStyleRegistry::id_for_name`] |
/// | `getStyleId(name)` | [`SyntaxStyleRegistry::get_style_id`] |
/// | `getStyleCount()` | [`SyntaxStyleRegistry::len`] |
/// | `getStyle(name)` | [`SyntaxStyleRegistry::get_style`] |
/// | `mergeStyles(...names)` | [`SyntaxStyleRegistry::merge_styles`] |
/// | `clearCache()` | [`SyntaxStyleRegistry::clear_cache`] |
/// | `getCacheSize()` | [`SyntaxStyleRegistry::get_cache_size`] |
/// | `getAllStyles()` | [`SyntaxStyleRegistry::get_all_styles`] |
/// | `getRegisteredNames()` | [`SyntaxStyleRegistry::get_registered_names`] |
/// | `destroy()` | `Drop` |
///
/// Upstream's `ptr` returns a native handle, and this crate has no native
/// handle. Upstream's `clearNameCache` clears a copy of the native name map.
/// This registry reads its one name map directly, so it has no such copy to
/// clear. Neither member has a Rust counterpart.
///
/// The methods [`register`](Self::register),
/// [`register_with_id`](Self::register_with_id),
/// [`from_theme`](Self::from_theme), and
/// [`from_scope_table`](Self::from_scope_table) keep their own id rules.
/// They also record each style's [`StyleDefinition`], so
/// [`get_style`](Self::get_style) and [`merge_styles`](Self::merge_styles)
/// see every registered style. That definition keeps the colors and the bold,
/// italic, underline, and dim bits of the [`Style`]. It does not keep the
/// other attribute bits or a link ID.
#[derive(Clone, Debug, Default)]
pub struct SyntaxStyleRegistry {
    styles: HashMap<u32, SyntaxStyle>,
    by_name: HashMap<String, u32>,
    next_id: u32,
    /// Upstream's `styleDefs`: the definition last registered under each name.
    definitions: HashMap<String, StyleDefinition>,
    /// Registered names in first-registration order, as upstream's `Map` keeps them.
    names: Vec<String>,
    /// Upstream's `mergedCache`.
    merged: MergedStyleCache,
}

impl SyntaxStyleRegistry {
    /// Create a new empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a registry holding every token kind's style from a theme.
    ///
    /// One entry per [`TokenKind`], keyed by the kind's index and named by its
    /// scope name. A kind the theme says nothing about gets the theme's
    /// default style, which is what [`Theme::style_for`] already resolves, so
    /// the registry is total: every kind has an entry.
    ///
    /// This is the crate-native counterpart to
    /// [`SyntaxStyleRegistry::from_scope_table`]. Use this one when the theme
    /// is a [`Theme`]; use that one when the theme arrives as scope strings.
    #[must_use]
    pub fn from_theme(theme: &Theme) -> Self {
        let mut registry = Self::new();
        for kind in TokenKind::ALL {
            registry.register_with_id(
                u32::try_from(kind.as_usize()).unwrap_or(u32::MAX),
                kind.scope_name(),
                *theme.style_for(kind),
            );
        }
        registry
    }

    /// Build a registry from a scope-keyed theme table.
    ///
    /// This is the equivalent of upstream OpenTUI's
    /// `SyntaxStyle.fromTheme(theme: ThemeTokenStyle[])`: a whole scope table
    /// compiles into one registry, rather than a single style being wrapped
    /// one at a time.
    ///
    /// Every scope in every rule becomes an entry under its own name, so a
    /// scope the crate does not know is still addressable by name. A scope
    /// that resolves to a [`TokenKind`] also takes that kind's id, which makes
    /// it reachable by id; later rules win over earlier ones for the same
    /// scope, matching how theme files layer.
    ///
    /// [`from_theme_tokens`](Self::from_theme_tokens) takes upstream's exact
    /// rule form and assigns upstream's ids.
    #[must_use]
    pub fn from_scope_table(rules: &[ThemeTokenStyle]) -> Self {
        let mut registry = Self::new();
        // Ids below this belong to the token kinds, so an unknown scope must
        // never be handed one of them.
        registry.next_id = u32::try_from(TokenKind::COUNT).unwrap_or(u32::MAX);
        for rule in rules {
            for scope in &rule.scope {
                match TokenKind::from_scope_name(scope) {
                    Some(kind) => registry.register_with_id(
                        u32::try_from(kind.as_usize()).unwrap_or(u32::MAX),
                        scope.clone(),
                        rule.style,
                    ),
                    None => {
                        registry.register(scope.clone(), rule.style);
                    }
                }
            }
        }
        registry
    }

    /// Build a registry from upstream's scope-keyed theme rules.
    ///
    /// This is upstream's `SyntaxStyle.fromTheme`. It registers each entry of
    /// [`convert_theme_to_styles`] in that function's order, as
    /// [`register_style`](Self::register_style) does. The ids are therefore
    /// 1, 2, 3, and so on in entry order.
    ///
    /// # Errors
    ///
    /// Returns [`ColorParseError`] where upstream's `parseColor` throws.
    pub fn from_theme_tokens(theme: &[ThemeTokenStyleInput]) -> Result<Self, ColorParseError> {
        let mut registry = Self::new();
        for (name, definition) in convert_theme_to_styles(theme)? {
            registry.register_definition(name, definition);
        }
        Ok(registry)
    }

    /// Build a registry from named style inputs.
    ///
    /// This is upstream's `SyntaxStyle.fromStyles`. It registers the pairs in
    /// iteration order with [`register_style`](Self::register_style).
    ///
    /// The id order can differ from upstream. Upstream takes a JavaScript
    /// record and registers in `Object.entries` order: array-index names such
    /// as `"2"` first, in ascending numeric order, and then the other names in
    /// insertion order. For `[("b", ..), ("2", ..)]` upstream gives `"2"` id 1
    /// and `b` id 2, and this method gives `b` id 1 and `"2"` id 2. Pass the
    /// pairs in upstream's order to get its ids. A `HashMap` iterates in no
    /// fixed order, so its ids can change from run to run.
    ///
    /// # Errors
    ///
    /// Returns [`ColorParseError`] where upstream's `parseColor` throws.
    pub fn from_styles<I, N>(styles: I) -> Result<Self, ColorParseError>
    where
        I: IntoIterator<Item = (N, StyleDefinitionInput)>,
        N: Into<String>,
    {
        let mut registry = Self::new();
        for (name, style) in styles {
            registry.register_style(name, &style)?;
        }
        Ok(registry)
    }

    /// Register a style with auto-generated ID.
    pub fn register(&mut self, name: impl Into<String>, style: Style) -> u32 {
        let id = self.next_id;
        self.next_id += 1;

        let name = name.into();
        self.remember(&name, StyleDefinition::from(style));
        if let Some(old_id) = self.by_name.insert(name.clone(), id)
            && old_id != id
        {
            self.styles.remove(&old_id);
        }
        self.styles.insert(id, SyntaxStyle::new(id, name, style));

        id
    }

    /// Register a style with a specific ID.
    pub fn register_with_id(&mut self, id: u32, name: impl Into<String>, style: Style) {
        let name = name.into();
        self.remember(&name, StyleDefinition::from(style));
        if let Some(old_id) = self.by_name.insert(name.clone(), id)
            && old_id != id
        {
            self.styles.remove(&old_id);
        }
        self.styles.insert(id, SyntaxStyle::new(id, name, style));
        self.next_id = self.next_id.max(id.saturating_add(1));
    }

    /// Register a style under `name` and return its id.
    ///
    /// This is upstream's `registerStyle`. Colors are parsed with upstream's
    /// `parseColor` rules, and an empty color string counts as no color. A
    /// name that is already registered keeps its id and takes the new style.
    /// A new name takes the next free id, and the first id is 1. Ids stop
    /// growing at `u32::MAX`.
    ///
    /// As upstream, registering does not clear the
    /// [`merge_styles`](Self::merge_styles) cache. Call
    /// [`clear_cache`](Self::clear_cache) after replacing a style that has
    /// already been merged.
    ///
    /// # Errors
    ///
    /// Returns [`ColorParseError`] where upstream's `parseColor` throws, for
    /// the color strings `constructor` and `__proto__` in any letter case,
    /// such as `Constructor`. The registry is then unchanged.
    pub fn register_style(
        &mut self,
        name: impl Into<String>,
        style: &StyleDefinitionInput,
    ) -> Result<u32, ColorParseError> {
        let definition = style.resolve()?;
        Ok(self.register_definition(name.into(), definition))
    }

    /// Register a resolved definition with upstream's id rule.
    fn register_definition(&mut self, name: String, definition: StyleDefinition) -> u32 {
        let id = self.by_name.get(&name).copied().unwrap_or_else(|| {
            let id = self.next_id.max(1);
            self.next_id = id.saturating_add(1);
            id
        });
        self.remember(&name, definition);
        self.by_name.insert(name.clone(), id);
        self.styles
            .insert(id, SyntaxStyle::new(id, name, Style::from(definition)));
        id
    }

    /// Record the definition for `name`, keeping first-registration order.
    fn remember(&mut self, name: &str, definition: StyleDefinition) {
        if self
            .definitions
            .insert(name.to_owned(), definition)
            .is_none()
        {
            self.names.push(name.to_owned());
        }
    }

    /// The id for `name`, falling back to its base scope.
    ///
    /// This is upstream's `getStyleId`. An exact name wins. Otherwise a dotted
    /// name falls back to the part before its first dot, so
    /// `"keyword.control.flow"` falls back to `"keyword"` and not to
    /// `"keyword.control"`. [`id_for_name`](Self::id_for_name) is the exact
    /// lookup, upstream's `resolveStyleId`.
    #[must_use]
    pub fn get_style_id(&self, name: &str) -> Option<u32> {
        self.id_for_name(name)
            .or_else(|| base_scope(name).and_then(|base| self.id_for_name(base)))
    }

    /// The definition registered for `name`, falling back to its base scope.
    ///
    /// This is upstream's `getStyle`, with the fallback rule of
    /// [`get_style_id`](Self::get_style_id).
    #[must_use]
    pub fn get_style(&self, name: &str) -> Option<&StyleDefinition> {
        self.definitions
            .get(name)
            .or_else(|| base_scope(name).and_then(|base| self.definitions.get(base)))
    }

    /// Merge the named styles in order.
    ///
    /// This is upstream's `mergeStyles`. Each name resolves through
    /// [`get_style`](Self::get_style), and a name with no style is skipped.
    /// A later style wins for each field it sets, so `Some(false)` clears a
    /// flag that an earlier style set. With no names, or no styles found, the
    /// result has no colors and no attributes.
    ///
    /// As upstream, results are cached under the names joined with `:`. A
    /// cached result is returned until [`clear_cache`](Self::clear_cache) runs,
    /// even when a style is registered again in the meantime. The lists
    /// `["a", "b"]` and `["a:b"]` share one cache entry, as they do upstream.
    pub fn merge_styles<S: AsRef<str>>(&self, names: &[S]) -> MergedStyle {
        let compute = || {
            MergedStyle::from_definitions(
                names
                    .iter()
                    .filter_map(|name| self.get_style(name.as_ref())),
            )
        };
        match names {
            [] => self.merged.get_or_merge("", compute),
            [only] => self.merged.get_or_merge(only.as_ref(), compute),
            _ => {
                let total_len: usize = names
                    .iter()
                    .map(|name| name.as_ref().len())
                    .sum::<usize>()
                    .saturating_add(names.len().saturating_sub(1));
                if total_len <= 128 {
                    let mut buf = [0u8; 128];
                    let mut pos = 0usize;
                    for (idx, name) in names.iter().enumerate() {
                        if idx > 0 {
                            buf[pos] = b':';
                            pos += 1;
                        }
                        let bytes = name.as_ref().as_bytes();
                        buf[pos..pos + bytes.len()].copy_from_slice(bytes);
                        pos += bytes.len();
                    }
                    if let Ok(key) = std::str::from_utf8(&buf[..pos]) {
                        return self.merged.get_or_merge(key, compute);
                    }
                }
                let mut key = String::with_capacity(total_len);
                for (idx, name) in names.iter().enumerate() {
                    if idx > 0 {
                        key.push(':');
                    }
                    key.push_str(name.as_ref());
                }
                self.merged.get_or_merge(&key, compute)
            }
        }
    }

    /// Remove every cached [`merge_styles`](Self::merge_styles) result.
    ///
    /// This is upstream's `clearCache`. Registered styles are kept.
    pub fn clear_cache(&self) {
        self.merged.clear();
    }

    /// The number of cached [`merge_styles`](Self::merge_styles) results.
    ///
    /// This is upstream's `getCacheSize`.
    #[must_use]
    pub fn get_cache_size(&self) -> usize {
        self.merged.len()
    }

    /// Every registered name with its definition, in first-registration order.
    ///
    /// This is upstream's `getAllStyles`. A name registered again keeps its
    /// first position and shows its last definition.
    pub fn get_all_styles(&self) -> impl Iterator<Item = (&str, &StyleDefinition)> {
        self.names.iter().filter_map(|name| {
            self.definitions
                .get(name)
                .map(|definition| (name.as_str(), definition))
        })
    }

    /// Every registered name, in first-registration order.
    ///
    /// This is upstream's `getRegisteredNames`.
    #[must_use]
    pub fn get_registered_names(&self) -> &[String] {
        &self.names
    }

    /// Get a style by ID.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&SyntaxStyle> {
        self.styles.get(&id)
    }

    /// Get a style by name.
    #[must_use]
    pub fn get_by_name(&self, name: &str) -> Option<&SyntaxStyle> {
        self.by_name.get(name).and_then(|id| self.styles.get(id))
    }

    /// Get style ID by name.
    #[must_use]
    pub fn id_for_name(&self, name: &str) -> Option<u32> {
        self.by_name.get(name).copied()
    }

    /// Get the style (Style struct) by ID.
    #[must_use]
    pub fn style(&self, id: u32) -> Option<Style> {
        self.styles.get(&id).map(|s| s.style)
    }

    /// Check if a style with the given ID exists.
    #[must_use]
    pub fn contains(&self, id: u32) -> bool {
        self.styles.contains_key(&id)
    }

    /// Get the number of registered styles.
    ///
    /// This is upstream's `getStyleCount`. [`register`](Self::register) gives
    /// a repeated name a new id, and each id counts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.styles.len()
    }

    /// Check if empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    /// Iterate over all styles.
    pub fn iter(&self) -> impl Iterator<Item = &SyntaxStyle> {
        self.styles.values()
    }

    /// Clear all styles, their definitions, and the merge cache.
    pub fn clear(&mut self) {
        self.styles.clear();
        self.by_name.clear();
        self.next_id = 0;
        self.definitions.clear();
        self.names.clear();
        self.merged.clear();
    }
}

/// The part of a dotted scope name before its first dot.
///
/// Upstream takes `name.split(".")[0]` when the name contains a dot.
fn base_scope(name: &str) -> Option<&str> {
    name.split_once('.').map(|(base, _)| base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    #[test]
    fn test_registry_basic() -> Result<(), &'static str> {
        let mut registry = SyntaxStyleRegistry::new();
        let expected_style = Style::fg(Rgba::BLUE).with_bold();
        let id = registry.register("keyword", expected_style);

        assert_eq!(registry.len(), 1);
        assert!(registry.contains(id));
        let entry = registry.get(id).ok_or("missing registered style")?;
        assert_eq!(entry.id, id);
        assert_eq!(entry.name, "keyword");
        assert_eq!(entry.style, expected_style);
        assert_eq!(registry.get(id + 1).map(|s| s.id), None);
        Ok(())
    }

    #[test]
    fn test_registry_by_name() -> Result<(), &'static str> {
        let mut registry = SyntaxStyleRegistry::new();
        let id = registry.register("string", Style::fg(Rgba::GREEN));

        let style = registry
            .get_by_name("string")
            .ok_or("missing style by name")?;
        assert_eq!(style.id, id);
        assert_eq!(style.name, "string");
        assert_eq!(style.style.fg, Some(Rgba::GREEN));
        assert_eq!(style.style.bg, None);
        assert_eq!(registry.id_for_name("string"), Some(id));
        assert_eq!(registry.id_for_name("unknown"), None);
        Ok(())
    }

    #[test]
    fn test_registry_with_id() {
        let mut registry = SyntaxStyleRegistry::new();
        registry.register_with_id(100, "comment", Style::dim());

        assert!(registry.contains(100));
        assert_eq!(registry.id_for_name("comment"), Some(100));
    }

    #[test]
    fn test_scope_names_round_trip_for_every_kind() {
        for kind in TokenKind::ALL {
            assert_eq!(
                TokenKind::from_scope_name(kind.scope_name()),
                Some(kind),
                "scope name for {kind:?} did not resolve back to it"
            );
        }
    }

    #[test]
    fn test_scope_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for kind in TokenKind::ALL {
            assert!(
                seen.insert(kind.scope_name()),
                "duplicate scope name {}",
                kind.scope_name()
            );
        }
    }

    #[test]
    fn test_from_scope_name_takes_the_longest_known_prefix() {
        // An unknown child scope resolves to its nearest known ancestor.
        assert_eq!(
            TokenKind::from_scope_name("keyword.control.conditional"),
            Some(TokenKind::KeywordControl)
        );
        // Not the shorter "keyword", which is also a prefix.
        assert_ne!(
            TokenKind::from_scope_name("keyword.control.conditional"),
            Some(TokenKind::Keyword)
        );
        assert_eq!(
            TokenKind::from_scope_name("keyword"),
            Some(TokenKind::Keyword)
        );
        // A prefix that is not a scope boundary must not match.
        assert_eq!(TokenKind::from_scope_name("keywordish"), None);
        assert_eq!(TokenKind::from_scope_name("nonsense.scope"), None);
    }

    #[test]
    fn test_syntax_style_from_theme() {
        let theme = Theme::dark();
        let style = SyntaxStyle::from_theme(&theme, TokenKind::Keyword);
        assert_eq!(style.id, 0);
        assert_eq!(style.name, "keyword");
        assert_eq!(style.style, *theme.style_for(TokenKind::Keyword));
    }

    #[test]
    fn test_registry_from_theme_is_total() -> Result<(), &'static str> {
        let theme = Theme::dark();
        let registry = SyntaxStyleRegistry::from_theme(&theme);
        assert_eq!(registry.len(), TokenKind::COUNT);

        for kind in TokenKind::ALL {
            let id = u32::try_from(kind.as_usize()).map_err(|_| "token kind index overflow")?;
            let entry = registry.get(id).ok_or("missing entry for token kind")?;
            assert_eq!(entry.name, kind.scope_name());
            assert_eq!(entry.style, *theme.style_for(kind));
            assert_eq!(registry.id_for_name(kind.scope_name()), Some(id));
        }
        Ok(())
    }

    #[test]
    fn test_registry_from_theme_differs_between_themes() -> Result<(), &'static str> {
        let dark = SyntaxStyleRegistry::from_theme(&Theme::dark());
        let light = SyntaxStyleRegistry::from_theme(&Theme::light());
        // Same shape, different content: the styles come from the theme.
        assert_eq!(dark.len(), light.len());
        let kind = TokenKind::Keyword;
        let id = u32::try_from(kind.as_usize()).map_err(|_| "token kind index overflow")?;
        let dark_entry = dark.get(id).ok_or("missing dark keyword style")?;
        let light_entry = light.get(id).ok_or("missing light keyword style")?;
        assert_eq!(dark_entry.name, "keyword");
        assert_eq!(light_entry.name, "keyword");
        assert_ne!(
            dark_entry.style, light_entry.style,
            "dark and light gave the same keyword style"
        );
        Ok(())
    }

    #[test]
    fn test_registry_from_scope_table() -> Result<(), &'static str> {
        let bold = Style::bold();
        let plain = Style::NONE;
        let rules = vec![
            ThemeTokenStyle::for_scopes(["keyword", "keyword.control"], bold),
            ThemeTokenStyle::new("some.vendor.scope", plain),
        ];

        let registry = SyntaxStyleRegistry::from_scope_table(&rules);
        let keyword_id =
            u32::try_from(TokenKind::Keyword.as_usize()).map_err(|_| "keyword index overflow")?;
        let control_id = u32::try_from(TokenKind::KeywordControl.as_usize())
            .map_err(|_| "keyword.control index overflow")?;
        let kind_count =
            u32::try_from(TokenKind::COUNT).map_err(|_| "token kind count overflow")?;

        // Known scopes take their token kind's id.
        assert_eq!(registry.id_for_name("keyword"), Some(keyword_id));
        assert_eq!(registry.id_for_name("keyword.control"), Some(control_id));
        let keyword_entry = registry
            .get_by_name("keyword")
            .ok_or("missing keyword entry")?;
        assert_eq!(keyword_entry.style, bold);

        // An unknown scope is still addressable by name, and never takes an id
        // that belongs to a token kind.
        let vendor_id = registry
            .id_for_name("some.vendor.scope")
            .ok_or("missing vendor scope id")?;
        assert!(vendor_id >= kind_count);
        let vendor_entry = registry
            .get_by_name("some.vendor.scope")
            .ok_or("missing vendor scope entry")?;
        assert_eq!(vendor_entry.style, plain);
        Ok(())
    }

    #[test]
    fn test_scope_table_later_rules_win() -> Result<(), &'static str> {
        let first = Style::bold();
        let second = Style::italic();
        let rules = vec![
            ThemeTokenStyle::new("keyword", first),
            ThemeTokenStyle::new("keyword", second),
            ThemeTokenStyle::new("custom.scope", first),
            ThemeTokenStyle::new("custom.scope", second),
        ];
        let registry = SyntaxStyleRegistry::from_scope_table(&rules);
        let keyword_id =
            u32::try_from(TokenKind::Keyword.as_usize()).map_err(|_| "keyword index overflow")?;
        assert_eq!(registry.len(), 2);
        assert_eq!(registry.id_for_name("keyword"), Some(keyword_id));
        let keyword_entry = registry
            .get_by_name("keyword")
            .ok_or("missing keyword entry")?;
        assert_eq!(keyword_entry.name, "keyword");
        assert_eq!(keyword_entry.style, second);
        assert_ne!(keyword_entry.style, first);
        let custom_entry = registry
            .get_by_name("custom.scope")
            .ok_or("missing custom.scope entry")?;
        assert_eq!(custom_entry.name, "custom.scope");
        assert_eq!(custom_entry.style, second);
        assert_ne!(custom_entry.style, first);
        Ok(())
    }
}

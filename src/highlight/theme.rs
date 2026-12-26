use crate::color::Rgba;
use crate::highlight::token::TokenKind;
use crate::style::Style;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Debug, PartialEq)]
struct ThemePalette {
    name: String,
    styles: [Option<Style>; TokenKind::COUNT],
    /// Styles for one token kind in one language, set by
    /// [`Theme::set_language_style`].
    language_styles: Vec<(String, TokenKind, Style)>,
}

/// A syntax highlighting theme that maps token kinds to styles and editor chrome colors.
///
/// Cloning a `Theme` is O(1) and heap-allocation-free: the token style table is
/// shared behind an `Arc` and copied on write when mutated (upstream PR #2190).
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    palette: Arc<ThemePalette>,
    default_style: Style,

    background: Rgba,
    foreground: Rgba,
    selection: Rgba,
    cursor: Rgba,
    line_number: Rgba,
    line_number_active: Rgba,
    gutter: Rgba,
}

impl Theme {
    /// Create a new theme with sensible defaults.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            palette: Arc::new(ThemePalette {
                name: name.into(),
                styles: [None; TokenKind::COUNT],
                language_styles: Vec::new(),
            }),
            default_style: Style::default(),
            background: Rgba::BLACK,
            foreground: Rgba::WHITE,
            selection: Rgba::from_rgb_u8(80, 80, 80),
            cursor: Rgba::WHITE,
            line_number: Rgba::from_rgb_u8(120, 120, 120),
            line_number_active: Rgba::WHITE,
            gutter: Rgba::from_rgb_u8(24, 24, 24),
        }
    }

    /// Return a shared default theme handle (upstream PR #2190).
    #[must_use]
    pub fn default_shared() -> Arc<Self> {
        static SHARED: OnceLock<Arc<Theme>> = OnceLock::new();
        Arc::clone(SHARED.get_or_init(|| Arc::new(Self::dark())))
    }

    /// Whether `self` and `other` share the same underlying palette allocation.
    #[must_use]
    pub fn shares_palette(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.palette, &other.palette)
    }

    /// Theme name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.palette.name
    }

    /// Get the style for a token kind (falls back to default style).
    #[must_use]
    pub fn style_for(&self, kind: TokenKind) -> &Style {
        self.palette.styles[kind.as_usize()]
            .as_ref()
            .unwrap_or(&self.default_style)
    }

    /// The style set for a token kind, without the default-style fallback.
    pub(crate) fn explicit_style(&self, kind: TokenKind) -> Option<&Style> {
        self.palette.styles[kind.as_usize()].as_ref()
    }

    /// Get the style for a token kind in one language.
    ///
    /// Returns the style set for this language and kind by
    /// [`set_language_style`](Self::set_language_style), or else exactly
    /// [`style_for`](Self::style_for). `language` is a tokenizer's name, as
    /// [`Tokenizer::name`](crate::highlight::Tokenizer::name) reports it,
    /// compared ignoring ASCII case.
    #[must_use]
    pub fn style_for_language(&self, language: &str, kind: TokenKind) -> &Style {
        self.palette
            .language_styles
            .iter()
            .find(|(name, k, _)| *k == kind && name.eq_ignore_ascii_case(language))
            .map_or_else(|| self.style_for(kind), |(_, _, style)| style)
    }

    /// Theme default style.
    #[must_use]
    pub const fn default_style(&self) -> Style {
        self.default_style
    }

    /// Set a style for a token kind.
    pub fn set_style(&mut self, kind: TokenKind, style: Style) -> &mut Self {
        Arc::make_mut(&mut self.palette).styles[kind.as_usize()] = Some(style);
        self
    }

    /// Builder-style style setter.
    #[must_use]
    pub fn with_style(mut self, kind: TokenKind, style: Style) -> Self {
        self.set_style(kind, style);
        self
    }

    /// Set a style for a token kind in one language only.
    ///
    /// `language` is a tokenizer's name, such as `diff` or `rust`, compared
    /// ignoring ASCII case. The diff tokenizer marks added lines
    /// [`TokenKind::Function`] and removed lines [`TokenKind::Error`]; this
    /// lets a theme colour them apart from functions and errors in code. A
    /// later call for the same language and kind replaces the earlier style.
    pub fn set_language_style(
        &mut self,
        language: impl Into<String>,
        kind: TokenKind,
        style: Style,
    ) -> &mut Self {
        let language = language.into();
        let palette = Arc::make_mut(&mut self.palette);
        if let Some(entry) = palette
            .language_styles
            .iter_mut()
            .find(|(name, k, _)| *k == kind && name.eq_ignore_ascii_case(&language))
        {
            entry.2 = style;
        } else {
            palette.language_styles.push((language, kind, style));
        }
        self
    }

    /// Builder-style per-language style setter.
    #[must_use]
    pub fn with_language_style(
        mut self,
        language: impl Into<String>,
        kind: TokenKind,
        style: Style,
    ) -> Self {
        self.set_language_style(language, kind, style);
        self
    }

    /// Builder-style default style setter.
    #[must_use]
    pub fn with_default_style(mut self, style: Style) -> Self {
        self.default_style = style;
        self
    }

    /// Builder-style background setter.
    #[must_use]
    pub fn with_background(mut self, color: Rgba) -> Self {
        self.background = color;
        self
    }

    /// Builder-style foreground setter.
    #[must_use]
    pub fn with_foreground(mut self, color: Rgba) -> Self {
        self.foreground = color;
        self.default_style.fg = Some(color);
        self
    }

    /// Builder-style selection color setter.
    #[must_use]
    pub fn with_selection(mut self, color: Rgba) -> Self {
        self.selection = color;
        self
    }

    /// Builder-style cursor color setter.
    #[must_use]
    pub fn with_cursor(mut self, color: Rgba) -> Self {
        self.cursor = color;
        self
    }

    /// Builder-style line number color setter.
    #[must_use]
    pub fn with_line_number(mut self, color: Rgba) -> Self {
        self.line_number = color;
        self
    }

    /// Builder-style active line number color setter.
    #[must_use]
    pub fn with_line_number_active(mut self, color: Rgba) -> Self {
        self.line_number_active = color;
        self
    }

    /// Builder-style gutter color setter.
    #[must_use]
    pub fn with_gutter(mut self, color: Rgba) -> Self {
        self.gutter = color;
        self
    }

    /// Theme background color.
    #[must_use]
    pub const fn background(&self) -> Rgba {
        self.background
    }

    /// Theme foreground color.
    #[must_use]
    pub const fn foreground(&self) -> Rgba {
        self.foreground
    }

    /// Theme selection color.
    #[must_use]
    pub const fn selection(&self) -> Rgba {
        self.selection
    }

    /// Theme cursor color.
    #[must_use]
    pub const fn cursor(&self) -> Rgba {
        self.cursor
    }

    /// Theme line number color.
    #[must_use]
    pub const fn line_number(&self) -> Rgba {
        self.line_number
    }

    /// Theme active line number color.
    #[must_use]
    pub const fn line_number_active(&self) -> Rgba {
        self.line_number_active
    }

    /// Theme gutter color.
    #[must_use]
    pub const fn gutter(&self) -> Rgba {
        self.gutter
    }

    /// Compute a deterministic, allocation-free 64-bit fingerprint over every
    /// rendering field of this theme.
    ///
    /// Suitable as a render-cache key without formatting [`Debug`] output.
    /// Excludes the theme name because it does not affect rendered output;
    /// hashes all chrome colors, `default_style`, token styles, and
    /// per-language overrides, with [`Rgba`] channels hashed by their `f32`
    /// bit patterns.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        use std::hash::Hasher as _;

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash_fingerprint(&mut hasher);
        hasher.finish()
    }

    /// Feed every rendering field of this theme into `hasher` without allocating.
    pub(crate) fn hash_fingerprint<H: std::hash::Hasher>(&self, hasher: &mut H) {
        let Self {
            palette,
            default_style,
            background,
            foreground,
            selection,
            cursor,
            line_number,
            line_number_active,
            gutter,
        } = self;

        default_style.hash_bits(hasher);
        background.hash_bits(hasher);
        foreground.hash_bits(hasher);
        selection.hash_bits(hasher);
        cursor.hash_bits(hasher);
        line_number.hash_bits(hasher);
        line_number_active.hash_bits(hasher);
        gutter.hash_bits(hasher);

        let ThemePalette {
            name: _,
            styles,
            language_styles,
        } = palette.as_ref();

        for slot in styles {
            match slot {
                Some(style) => {
                    hasher.write_u8(1);
                    style.hash_bits(hasher);
                }
                None => hasher.write_u8(0),
            }
        }

        hasher.write_usize(language_styles.len());
        for (language, kind, style) in language_styles {
            hasher.write_usize(language.len());
            for byte in language.bytes() {
                hasher.write_u8(byte.to_ascii_lowercase());
            }
            hasher.write_u8(*kind as u8);
            style.hash_bits(hasher);
        }
    }

    /// Dark theme inspired by popular editor palettes.
    #[must_use]
    pub fn dark() -> Self {
        static DARK: OnceLock<Theme> = OnceLock::new();
        DARK.get_or_init(Self::build_dark).clone()
    }

    fn build_dark() -> Self {
        let background = Rgba::from_rgb_hex(0x282a36);
        let foreground = Rgba::from_rgb_hex(0xf8f8f2);
        let comment = Rgba::from_rgb_hex(0x6272a4);
        let keyword = Rgba::from_rgb_hex(0xff79c6);
        let types = Rgba::from_rgb_hex(0x8be9fd);
        let string = Rgba::from_rgb_hex(0xf1fa8c);
        let number = Rgba::from_rgb_hex(0xbd93f9);
        let function = Rgba::from_rgb_hex(0x50fa7b);
        let selection = Rgba::from_rgb_hex(0x44475a);
        let gutter = Rgba::from_rgb_hex(0x21222c);

        Self::new("Dark")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(foreground)
            .with_line_number(comment)
            .with_line_number_active(foreground)
            .with_gutter(gutter)
            .with_style(TokenKind::Keyword, Style::fg(keyword))
            .with_style(TokenKind::KeywordControl, Style::fg(keyword))
            .with_style(TokenKind::KeywordModifier, Style::fg(keyword))
            .with_style(TokenKind::KeywordType, Style::fg(types).with_italic())
            .with_style(TokenKind::Type, Style::fg(types))
            .with_style(TokenKind::Function, Style::fg(function))
            .with_style(TokenKind::String, Style::fg(string))
            .with_style(TokenKind::StringEscape, Style::fg(string).with_bold())
            .with_style(TokenKind::Number, Style::fg(number))
            .with_style(TokenKind::Boolean, Style::fg(number))
            .with_style(TokenKind::Comment, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(comment).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(function))
            .with_style(TokenKind::Macro, Style::fg(function))
            .with_style(TokenKind::Operator, Style::fg(keyword))
            .with_style(TokenKind::Punctuation, Style::fg(foreground))
            .with_style(TokenKind::Lifetime, Style::fg(types))
            .with_style(TokenKind::Label, Style::fg(function))
            .with_style(TokenKind::Error, Style::fg(Rgba::RED).with_bold())
    }

    /// Light theme for bright environments.
    #[must_use]
    pub fn light() -> Self {
        static LIGHT: OnceLock<Theme> = OnceLock::new();
        LIGHT.get_or_init(Self::build_light).clone()
    }

    fn build_light() -> Self {
        let background = Rgba::from_rgb_hex(0xffffff);
        let foreground = Rgba::from_rgb_hex(0x24292e);
        let comment = Rgba::from_rgb_hex(0x6a737d);
        let keyword = Rgba::from_rgb_hex(0xd73a49);
        let types = Rgba::from_rgb_hex(0x005cc5);
        let string = Rgba::from_rgb_hex(0x032f62);
        let number = Rgba::from_rgb_hex(0x6f42c1);
        let function = Rgba::from_rgb_hex(0x22863a);
        let selection = Rgba::from_rgb_hex(0xcce5ff);
        let gutter = Rgba::from_rgb_hex(0xf6f8fa);

        Self::new("Light")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(foreground)
            .with_line_number(comment)
            .with_line_number_active(foreground)
            .with_gutter(gutter)
            .with_style(TokenKind::Keyword, Style::fg(keyword))
            .with_style(TokenKind::KeywordControl, Style::fg(keyword))
            .with_style(TokenKind::KeywordModifier, Style::fg(keyword))
            .with_style(TokenKind::KeywordType, Style::fg(types))
            .with_style(TokenKind::Type, Style::fg(types))
            .with_style(TokenKind::Function, Style::fg(function))
            .with_style(TokenKind::String, Style::fg(string))
            .with_style(TokenKind::StringEscape, Style::fg(string).with_bold())
            .with_style(TokenKind::Number, Style::fg(number))
            .with_style(TokenKind::Boolean, Style::fg(number))
            .with_style(TokenKind::Comment, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(comment).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(function))
            .with_style(TokenKind::Macro, Style::fg(function))
            .with_style(TokenKind::Operator, Style::fg(keyword))
            .with_style(TokenKind::Punctuation, Style::fg(foreground))
            .with_style(TokenKind::Lifetime, Style::fg(types))
            .with_style(TokenKind::Label, Style::fg(function))
            .with_style(TokenKind::Error, Style::fg(Rgba::RED).with_bold())
    }

    /// High-contrast theme for accessibility.
    #[must_use]
    pub fn high_contrast() -> Self {
        static HIGH_CONTRAST: OnceLock<Theme> = OnceLock::new();
        HIGH_CONTRAST.get_or_init(Self::build_high_contrast).clone()
    }

    fn build_high_contrast() -> Self {
        let background = Rgba::BLACK;
        let foreground = Rgba::WHITE;
        let accent = Rgba::from_rgb_hex(0x00ffff);
        let warning = Rgba::from_rgb_hex(0xffff00);
        let selection = Rgba::from_rgb_hex(0x333333);

        Self::new("High Contrast")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(foreground)
            .with_line_number(accent)
            .with_line_number_active(foreground)
            .with_gutter(Rgba::from_rgb_hex(0x111111))
            .with_style(TokenKind::Keyword, Style::fg(accent).with_bold())
            .with_style(TokenKind::KeywordControl, Style::fg(accent).with_bold())
            .with_style(TokenKind::KeywordModifier, Style::fg(accent).with_bold())
            .with_style(TokenKind::KeywordType, Style::fg(accent))
            .with_style(TokenKind::Type, Style::fg(accent))
            .with_style(TokenKind::Function, Style::fg(Rgba::from_rgb_hex(0x00ff00)))
            .with_style(TokenKind::String, Style::fg(warning))
            .with_style(TokenKind::Number, Style::fg(Rgba::from_rgb_hex(0xff00ff)))
            .with_style(TokenKind::Boolean, Style::fg(Rgba::from_rgb_hex(0xff00ff)))
            .with_style(TokenKind::Comment, Style::fg(Rgba::from_rgb_hex(0x888888)))
            .with_style(
                TokenKind::CommentBlock,
                Style::fg(Rgba::from_rgb_hex(0x888888)),
            )
            .with_style(
                TokenKind::CommentDoc,
                Style::fg(Rgba::from_rgb_hex(0x888888)),
            )
            .with_style(
                TokenKind::Attribute,
                Style::fg(Rgba::from_rgb_hex(0x00ff00)),
            )
            .with_style(TokenKind::Macro, Style::fg(Rgba::from_rgb_hex(0x00ff00)))
            .with_style(TokenKind::Operator, Style::fg(accent))
            .with_style(TokenKind::Punctuation, Style::fg(foreground))
            .with_style(TokenKind::Lifetime, Style::fg(accent))
            .with_style(TokenKind::Label, Style::fg(accent))
            .with_style(TokenKind::Error, Style::fg(Rgba::RED).with_bold())
    }

    /// Monochrome theme using styles instead of colors.
    #[must_use]
    pub fn monochrome() -> Self {
        static MONOCHROME: OnceLock<Theme> = OnceLock::new();
        MONOCHROME.get_or_init(Self::build_monochrome).clone()
    }

    fn build_monochrome() -> Self {
        let background = Rgba::BLACK;
        let foreground = Rgba::from_rgb_hex(0xe0e0e0);
        let selection = Rgba::from_rgb_hex(0x444444);

        Self::new("Monochrome")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(foreground)
            .with_line_number(Rgba::from_rgb_hex(0x666666))
            .with_line_number_active(foreground)
            .with_gutter(Rgba::from_rgb_hex(0x222222))
            .with_style(TokenKind::Keyword, Style::fg(foreground).with_bold())
            .with_style(TokenKind::KeywordControl, Style::fg(foreground).with_bold())
            .with_style(
                TokenKind::KeywordModifier,
                Style::fg(foreground).with_bold(),
            )
            .with_style(TokenKind::KeywordType, Style::fg(foreground))
            .with_style(TokenKind::Type, Style::fg(foreground))
            .with_style(TokenKind::Function, Style::fg(foreground))
            .with_style(TokenKind::String, Style::fg(foreground).with_underline())
            .with_style(TokenKind::Number, Style::fg(foreground))
            .with_style(TokenKind::Boolean, Style::fg(foreground))
            .with_style(TokenKind::Comment, Style::fg(foreground).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(foreground).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(foreground).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(foreground))
            .with_style(TokenKind::Macro, Style::fg(foreground))
            .with_style(TokenKind::Operator, Style::fg(foreground))
            .with_style(TokenKind::Punctuation, Style::fg(foreground))
            .with_style(TokenKind::Lifetime, Style::fg(foreground))
            .with_style(TokenKind::Label, Style::fg(foreground))
            .with_style(TokenKind::Error, Style::fg(Rgba::RED).with_bold())
    }

    /// Solarized dark theme.
    #[must_use]
    pub fn solarized_dark() -> Self {
        static SOLARIZED_DARK: OnceLock<Theme> = OnceLock::new();
        SOLARIZED_DARK
            .get_or_init(Self::build_solarized_dark)
            .clone()
    }

    fn build_solarized_dark() -> Self {
        let background = Rgba::from_rgb_hex(0x002b36);
        let foreground = Rgba::from_rgb_hex(0x839496);
        let comment = Rgba::from_rgb_hex(0x586e75);
        let keyword = Rgba::from_rgb_hex(0x268bd2);
        let types = Rgba::from_rgb_hex(0xb58900);
        let string = Rgba::from_rgb_hex(0x2aa198);
        let number = Rgba::from_rgb_hex(0xd33682);
        let selection = Rgba::from_rgb_hex(0x073642);
        let gutter = Rgba::from_rgb_hex(0x073642);

        Self::new("Solarized Dark")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(foreground)
            .with_line_number(comment)
            .with_line_number_active(foreground)
            .with_gutter(gutter)
            .with_style(TokenKind::Keyword, Style::fg(keyword))
            .with_style(TokenKind::KeywordControl, Style::fg(keyword))
            .with_style(TokenKind::KeywordModifier, Style::fg(keyword))
            .with_style(TokenKind::KeywordType, Style::fg(types))
            .with_style(TokenKind::Type, Style::fg(types))
            .with_style(TokenKind::Function, Style::fg(Rgba::from_rgb_hex(0x859900)))
            .with_style(TokenKind::String, Style::fg(string))
            .with_style(TokenKind::Number, Style::fg(number))
            .with_style(TokenKind::Boolean, Style::fg(number))
            .with_style(TokenKind::Comment, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(comment).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(keyword))
            .with_style(TokenKind::Macro, Style::fg(keyword))
            .with_style(TokenKind::Operator, Style::fg(keyword))
            .with_style(TokenKind::Punctuation, Style::fg(foreground))
            .with_style(TokenKind::Lifetime, Style::fg(types))
            .with_style(TokenKind::Label, Style::fg(types))
            .with_style(TokenKind::Error, Style::fg(Rgba::RED).with_bold())
    }

    /// Solarized light theme.
    #[must_use]
    pub fn solarized_light() -> Self {
        static SOLARIZED_LIGHT: OnceLock<Theme> = OnceLock::new();
        SOLARIZED_LIGHT
            .get_or_init(Self::build_solarized_light)
            .clone()
    }

    fn build_solarized_light() -> Self {
        let background = Rgba::from_rgb_hex(0xfdf6e3);
        let foreground = Rgba::from_rgb_hex(0x657b83);
        let comment = Rgba::from_rgb_hex(0x93a1a1);
        let keyword = Rgba::from_rgb_hex(0x268bd2);
        let types = Rgba::from_rgb_hex(0xb58900);
        let string = Rgba::from_rgb_hex(0x2aa198);
        let number = Rgba::from_rgb_hex(0xd33682);
        let selection = Rgba::from_rgb_hex(0xeee8d5);
        let gutter = Rgba::from_rgb_hex(0xeee8d5);

        Self::new("Solarized Light")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(foreground)
            .with_line_number(comment)
            .with_line_number_active(foreground)
            .with_gutter(gutter)
            .with_style(TokenKind::Keyword, Style::fg(keyword))
            .with_style(TokenKind::KeywordControl, Style::fg(keyword))
            .with_style(TokenKind::KeywordModifier, Style::fg(keyword))
            .with_style(TokenKind::KeywordType, Style::fg(types))
            .with_style(TokenKind::Type, Style::fg(types))
            .with_style(TokenKind::Function, Style::fg(Rgba::from_rgb_hex(0x859900)))
            .with_style(TokenKind::String, Style::fg(string))
            .with_style(TokenKind::Number, Style::fg(number))
            .with_style(TokenKind::Boolean, Style::fg(number))
            .with_style(TokenKind::Comment, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(comment).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(keyword))
            .with_style(TokenKind::Macro, Style::fg(keyword))
            .with_style(TokenKind::Operator, Style::fg(keyword))
            .with_style(TokenKind::Punctuation, Style::fg(foreground))
            .with_style(TokenKind::Lifetime, Style::fg(types))
            .with_style(TokenKind::Label, Style::fg(types))
            .with_style(TokenKind::Error, Style::fg(Rgba::RED).with_bold())
    }

    /// Genesis Dark Ink theme calibrated for terminal readability, reserving
    /// red hues strictly for [`TokenKind::Error`].
    #[must_use]
    pub fn dark_ink() -> Self {
        static DARK_INK: OnceLock<Theme> = OnceLock::new();
        DARK_INK.get_or_init(Self::build_dark_ink).clone()
    }

    fn build_dark_ink() -> Self {
        let background = Rgba::from_rgb_hex(0x100f0f);
        let foreground = Rgba::from_rgb_hex(0xecebe4);
        let secondary = Rgba::from_rgb_hex(0x9c9a93);
        let comment = Rgba::from_rgb_hex(0x6c6a64);
        let keyword = Rgba::from_rgb_hex(0x3aa99f);
        let types = Rgba::from_rgb_hex(0x5dc4ba);
        let function = Rgba::from_rgb_hex(0x4a7bd0);
        let string = Rgba::from_rgb_hex(0x879a39);
        let number = Rgba::from_rgb_hex(0xd0a215);
        let danger = Rgba::from_rgb_hex(0xd14d41);
        let selection = Rgba::from_rgb_hex(0x2e3b39);
        let gutter = Rgba::from_rgb_hex(0x171615);

        Self::new("Dark Ink")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(keyword)
            .with_line_number(comment)
            .with_line_number_active(secondary)
            .with_gutter(gutter)
            .with_style(TokenKind::Keyword, Style::fg(keyword))
            .with_style(TokenKind::KeywordControl, Style::fg(keyword))
            .with_style(TokenKind::KeywordModifier, Style::fg(keyword))
            .with_style(TokenKind::KeywordType, Style::fg(types))
            .with_style(TokenKind::Type, Style::fg(types))
            .with_style(TokenKind::Function, Style::fg(function))
            .with_style(TokenKind::String, Style::fg(string))
            .with_style(TokenKind::StringEscape, Style::fg(string).with_bold())
            .with_style(TokenKind::Number, Style::fg(number))
            .with_style(TokenKind::Boolean, Style::fg(number))
            .with_style(TokenKind::Constant, Style::fg(number))
            .with_style(TokenKind::Comment, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(comment).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(function))
            .with_style(TokenKind::Macro, Style::fg(function))
            .with_style(TokenKind::Operator, Style::fg(keyword))
            .with_style(TokenKind::Punctuation, Style::fg(secondary))
            .with_style(TokenKind::Lifetime, Style::fg(types))
            .with_style(TokenKind::Label, Style::fg(function))
            .with_style(TokenKind::Error, Style::fg(danger).with_bold())
    }

    /// Genesis Light Paper theme calibrated for bright environments, reserving
    /// red hues strictly for [`TokenKind::Error`].
    #[must_use]
    pub fn light_paper() -> Self {
        static LIGHT_PAPER: OnceLock<Theme> = OnceLock::new();
        LIGHT_PAPER.get_or_init(Self::build_light_paper).clone()
    }

    fn build_light_paper() -> Self {
        let background = Rgba::from_rgb_hex(0xf7f6f2);
        let foreground = Rgba::from_rgb_hex(0x181817);
        let secondary = Rgba::from_rgb_hex(0x5b5954);
        let comment = Rgba::from_rgb_hex(0x87847d);
        let keyword = Rgba::from_rgb_hex(0x2a8f86);
        let types = Rgba::from_rgb_hex(0x1f746c);
        let function = Rgba::from_rgb_hex(0x3663b0);
        let string = Rgba::from_rgb_hex(0x5f7a23);
        let number = Rgba::from_rgb_hex(0xb87a0e);
        let danger = Rgba::from_rgb_hex(0xc24136);
        let selection = Rgba::from_rgb_hex(0xe1f2f0);
        let gutter = Rgba::from_rgb_hex(0xefece5);

        Self::new("Light Paper")
            .with_background(background)
            .with_foreground(foreground)
            .with_selection(selection)
            .with_cursor(keyword)
            .with_line_number(comment)
            .with_line_number_active(secondary)
            .with_gutter(gutter)
            .with_style(TokenKind::Keyword, Style::fg(keyword))
            .with_style(TokenKind::KeywordControl, Style::fg(keyword))
            .with_style(TokenKind::KeywordModifier, Style::fg(keyword))
            .with_style(TokenKind::KeywordType, Style::fg(types))
            .with_style(TokenKind::Type, Style::fg(types))
            .with_style(TokenKind::Function, Style::fg(function))
            .with_style(TokenKind::String, Style::fg(string))
            .with_style(TokenKind::StringEscape, Style::fg(string).with_bold())
            .with_style(TokenKind::Number, Style::fg(number))
            .with_style(TokenKind::Boolean, Style::fg(number))
            .with_style(TokenKind::Constant, Style::fg(number))
            .with_style(TokenKind::Comment, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentBlock, Style::fg(comment).with_italic())
            .with_style(TokenKind::CommentDoc, Style::fg(comment).with_italic())
            .with_style(TokenKind::Attribute, Style::fg(function))
            .with_style(TokenKind::Macro, Style::fg(function))
            .with_style(TokenKind::Operator, Style::fg(keyword))
            .with_style(TokenKind::Punctuation, Style::fg(secondary))
            .with_style(TokenKind::Lifetime, Style::fg(types))
            .with_style(TokenKind::Label, Style::fg(function))
            .with_style(TokenKind::Error, Style::fg(danger).with_bold())
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

/// Themes keyed by lowercase name, with one current theme.
#[derive(Default)]
pub struct ThemeRegistry {
    themes: HashMap<String, Theme>,
    current: String,
    fallback: Theme,
}

impl ThemeRegistry {
    /// Create an empty registry with no current theme. The first theme
    /// registered becomes current; [`ThemeRegistry::current`] returns the
    /// dark fallback until then.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a registry with built-in themes ("dark" default).
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        registry.register(Theme::dark());
        registry.register(Theme::light());
        registry.register(Theme::high_contrast());
        registry.register(Theme::solarized_dark());
        registry.register(Theme::solarized_light());
        registry.register(Theme::monochrome());
        registry.register(Theme::dark_ink());
        registry.register(Theme::light_paper());
        registry.current = "dark".to_string();
        registry
    }

    /// Register a theme by name (case-insensitive).
    pub fn register(&mut self, theme: Theme) {
        let key = theme.name().to_ascii_lowercase();
        if self.current.is_empty() {
            self.current.clone_from(&key);
        }
        self.themes.insert(key, theme);
    }

    /// Get a theme by name (case-insensitive).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Theme> {
        self.themes.get(&name.to_ascii_lowercase())
    }

    /// Get the current theme.
    ///
    /// An empty registry returns the built-in dark fallback. Use
    /// [`ThemeRegistry::try_current`] to distinguish the fallback from a
    /// registered theme.
    #[must_use]
    pub fn current(&self) -> &Theme {
        self.themes.get(&self.current).unwrap_or(&self.fallback)
    }

    /// Get the current theme, or `None` when no theme is registered.
    #[must_use]
    pub fn try_current(&self) -> Option<&Theme> {
        self.themes.get(&self.current)
    }

    /// Set the current theme.
    pub fn set_current(&mut self, name: &str) -> Result<(), &'static str> {
        let key = name.to_ascii_lowercase();
        if self.themes.contains_key(&key) {
            self.current = key;
            Ok(())
        } else {
            Err("theme not found")
        }
    }

    /// List registered theme names.
    pub fn list(&self) -> impl Iterator<Item = &str> {
        self.themes.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_fallback_and_override() {
        let theme = Theme::new("Test").with_foreground(Rgba::WHITE);
        let default_style = *theme.style_for(TokenKind::Text);
        let keyword_style = *theme.style_for(TokenKind::Keyword);
        assert_eq!(default_style, keyword_style);

        let custom = Style::fg(Rgba::RED).with_bold();
        let themed = theme.with_style(TokenKind::Keyword, custom);
        assert_eq!(*themed.style_for(TokenKind::Keyword), custom);
        assert_eq!(*themed.style_for(TokenKind::String), default_style);
    }

    #[test]
    fn builtins_define_core_styles() {
        let theme = Theme::dark();
        assert!(theme.style_for(TokenKind::Keyword).fg.is_some());
        assert!(theme.style_for(TokenKind::String).fg.is_some());
        assert!(theme.style_for(TokenKind::Comment).fg.is_some());
    }

    #[test]
    fn registry_switching() {
        let mut registry = ThemeRegistry::with_builtins();
        assert!(registry.get("dark").is_some());
        assert_eq!(registry.current().name(), "Dark");
        assert!(registry.set_current("light").is_ok());
        assert_eq!(registry.current().name(), "Light");
    }

    #[test]
    fn empty_registry_has_no_current_theme_until_one_is_registered() {
        let mut registry = ThemeRegistry::new();
        assert!(registry.try_current().is_none());
        assert!(ThemeRegistry::default().try_current().is_none());

        registry.register(Theme::new("plain"));
        let current = registry.try_current().expect("registered theme is current");
        assert_eq!(current.name(), "plain");
        assert_eq!(registry.current().name(), "plain");
    }

    #[test]
    fn current_on_empty_registry_uses_dark_fallback() {
        let registry = ThemeRegistry::new();
        assert!(registry.list().next().is_none());
        assert_eq!(registry.current().name(), "Dark");
    }
}

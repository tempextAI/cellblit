//! Syntax highlighting and style management.

/// Text buffer with a tokenizer and a theme that turns each line into
/// styled text segments.
pub mod highlighted_buffer;
/// Built-in tokenizers, one module per language.
pub mod languages;
mod style_definition;
mod syntax;
/// Color themes that map token kinds to styles, and a registry of named
/// themes.
pub mod theme;
pub mod token;
pub mod tokenizer;

pub use highlighted_buffer::HighlightedBuffer;
pub use languages::universal::UniversalTokenizer;
pub use style_definition::{
    MergedStyle, StyleDefinition, StyleDefinitionInput, ThemeStyleInput, ThemeTokenStyleInput,
    convert_theme_to_styles,
};
pub use syntax::{SyntaxStyle, SyntaxStyleRegistry, ThemeTokenStyle};
pub use theme::{Theme, ThemeRegistry};
pub use token::{Token, TokenKind, TokenSpan};
pub use tokenizer::{
    CommentKind, HeredocKind, LineState, StringKind, Tokenizer, TokenizerRegistry,
    is_plain_fence_tag, normalize_fence_info,
};

#[cfg(test)]
mod tests;

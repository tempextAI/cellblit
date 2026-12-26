//! Token types for syntax highlighting.

use std::ops::Range;

/// Semantic token categories used by tokenizers and themes.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenKind {
    // Keywords
    /// A general keyword that is not a control, type, or modifier keyword,
    /// such as Rust `fn` or `let`.
    Keyword,
    /// A control-flow keyword, such as `if`, `match`, `while`, or `return`.
    KeywordControl,
    /// A keyword or built-in name for a type, such as Rust `u32` and
    /// `Option` or TypeScript `interface`.
    KeywordType,
    /// A modifier keyword, such as `pub`, `mut`, `async`, or `readonly`.
    KeywordModifier,

    // Literals
    /// A string literal. The YAML tokenizer also uses it for plain (unquoted) values.
    String,
    /// An escape sequence inside a string, such as `\n`.
    StringEscape,
    /// A numeric literal.
    Number,
    /// A boolean literal, such as `true` or Python `True`.
    Boolean,

    // Identifiers
    /// A name that no other kind covers, such as a variable. JSON and YAML
    /// use it for mapping keys.
    Identifier,
    /// A name that refers to a type, such as a struct or class name.
    Type,
    /// A constant value that is not a number, string, or boolean, such as JSON `null`.
    Constant,
    /// The name of a function at its definition or call.
    Function,
    /// A Rust macro name, such as `println!`, or a `$name` variable inside a macro.
    Macro,

    // Comments
    /// A line comment, such as `// ...` or `# ...`.
    Comment,
    /// A block comment, such as `/* ... */`.
    CommentBlock,
    /// A documentation comment, such as Rust `///` or a `/** ... */` block.
    CommentDoc,

    // Operators and punctuation
    /// An operator, such as `+`, `=`, or `&&`.
    Operator,
    /// Brackets, braces, parentheses, and other punctuation that is not an
    /// operator or a [`Delimiter`](Self::Delimiter).
    Punctuation,
    /// A separator between items, such as `:` and `,` in JSON and YAML.
    Delimiter,

    // Special
    /// An attribute or decorator, such as Rust `#[derive(...)]` or Python `@decorator`.
    Attribute,
    /// A Rust lifetime, such as `'a`.
    Lifetime,
    /// A label or name tag, such as a Rust loop label `'outer:`, a YAML
    /// anchor or alias, or a shell here-document delimiter such as `EOF`.
    Label,

    // Markup (for markdown, etc.)
    /// A markup heading, such as a Markdown `#` line.
    Heading,
    /// A markup link, such as Markdown `[text](url)`.
    Link,
    /// Emphasized markup text, such as Markdown `*text*` or `**text**`.
    Emphasis,
    /// Inline code in markup, such as Markdown `` `code` ``.
    CodeInline,
    /// A line of a fenced or indented code block in markup, fence lines included.
    CodeBlock,

    // Errors
    /// Text the tokenizer cannot read as valid input, such as a stray character in TOML.
    Error,

    // Default
    /// Plain text that fits no other kind.
    Text,
}

impl TokenKind {
    /// Every token kind, in declaration order, so that `ALL[k.as_usize()] == k`.
    pub const ALL: [TokenKind; 29] = [
        TokenKind::Keyword,
        TokenKind::KeywordControl,
        TokenKind::KeywordType,
        TokenKind::KeywordModifier,
        TokenKind::String,
        TokenKind::StringEscape,
        TokenKind::Number,
        TokenKind::Boolean,
        TokenKind::Identifier,
        TokenKind::Type,
        TokenKind::Constant,
        TokenKind::Function,
        TokenKind::Macro,
        TokenKind::Comment,
        TokenKind::CommentBlock,
        TokenKind::CommentDoc,
        TokenKind::Operator,
        TokenKind::Punctuation,
        TokenKind::Delimiter,
        TokenKind::Attribute,
        TokenKind::Lifetime,
        TokenKind::Label,
        TokenKind::Heading,
        TokenKind::Link,
        TokenKind::Emphasis,
        TokenKind::CodeInline,
        TokenKind::CodeBlock,
        TokenKind::Error,
        TokenKind::Text,
    ];

    /// Number of token kinds; the length of [`TokenKind::ALL`].
    pub const COUNT: usize = Self::ALL.len();

    /// Index of this kind in [`TokenKind::ALL`], from 0 to `COUNT - 1`.
    /// Themes use it to index their per-kind style tables.
    #[must_use]
    pub const fn as_usize(self) -> usize {
        self as usize
    }

    /// The TextMate-style scope name for this token kind.
    ///
    /// Themes elsewhere in the ecosystem are keyed by scope strings rather
    /// than by an enum, so this is the bridge between the two. It is the
    /// inverse of [`TokenKind::from_scope_name`] for every kind.
    #[must_use]
    pub const fn scope_name(self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::KeywordControl => "keyword.control",
            Self::KeywordType => "keyword.type",
            Self::KeywordModifier => "keyword.modifier",
            Self::String => "string",
            Self::StringEscape => "constant.character.escape",
            Self::Number => "constant.numeric",
            Self::Boolean => "constant.language.boolean",
            Self::Identifier => "variable",
            Self::Type => "entity.name.type",
            Self::Constant => "constant",
            Self::Function => "entity.name.function",
            Self::Macro => "entity.name.function.macro",
            Self::Comment => "comment.line",
            Self::CommentBlock => "comment.block",
            Self::CommentDoc => "comment.documentation",
            Self::Operator => "keyword.operator",
            Self::Punctuation => "punctuation",
            Self::Delimiter => "punctuation.delimiter",
            Self::Attribute => "meta.attribute",
            Self::Lifetime => "storage.modifier.lifetime",
            Self::Label => "entity.name.label",
            Self::Heading => "markup.heading",
            Self::Link => "markup.underline.link",
            Self::Emphasis => "markup.italic",
            Self::CodeInline => "markup.inline.raw",
            Self::CodeBlock => "markup.raw.block",
            Self::Error => "invalid.illegal",
            Self::Text => "text",
        }
    }

    /// The token kind a scope name refers to.
    ///
    /// Matching is longest-prefix, the way TextMate scopes nest: an unknown
    /// `keyword.control.conditional` resolves to [`TokenKind::KeywordControl`]
    /// because that is the longest known scope it starts with. A name that
    /// matches nothing returns `None`.
    #[must_use]
    pub fn from_scope_name(scope: &str) -> Option<Self> {
        let mut best: Option<Self> = None;
        let mut best_len = 0;
        for kind in Self::ALL {
            let name = kind.scope_name();
            let matches = scope == name
                || (scope.len() > name.len()
                    && scope.starts_with(name)
                    && scope.as_bytes()[name.len()] == b'.');
            if matches && name.len() >= best_len {
                best_len = name.len();
                best = Some(kind);
            }
        }
        best
    }
}

/// A token produced by a tokenizer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// Semantic category of the token.
    pub kind: TokenKind,
    /// Byte offset of the first byte of the token in the tokenized text.
    pub start: usize,
    /// Byte offset one past the last byte of the token; never less than `start`.
    pub end: usize,
}

impl Token {
    /// Create a token for the byte range `start..end`.
    /// With debug assertions on, panics when `start > end`.
    #[must_use]
    pub fn new(kind: TokenKind, start: usize, end: usize) -> Self {
        debug_assert!(start <= end, "token range must be start <= end");
        Self { kind, start, end }
    }

    /// Length of the token in bytes; 0 when `end <= start`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the token covers no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The byte range `start..end`, ready to index the source text.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// A token paired with its source text slice for rendering.
#[derive(Clone, Debug)]
pub struct TokenSpan<'a> {
    /// Semantic category of the text.
    pub kind: TokenKind,
    /// The source text the token covers.
    pub text: &'a str,
}

#[cfg(test)]
mod tests {
    use super::{Token, TokenKind, TokenSpan};

    #[test]
    fn token_construction_and_accessors() {
        let sample = Token::new(TokenKind::Keyword, 2, 8);
        assert_eq!(sample.kind, TokenKind::Keyword);
        assert_eq!(sample.start, 2);
        assert_eq!(sample.end, 8);
        assert_eq!(sample.len(), 6);
        assert!(!sample.is_empty());
        assert_eq!(sample.range(), 2..8);
    }

    #[test]
    fn token_empty_range() {
        let sample = Token::new(TokenKind::Text, 5, 5);
        assert_eq!(sample.len(), 0);
        assert!(sample.is_empty());
    }

    #[test]
    fn token_kind_is_copy() {
        fn assert_copy<T: Copy>() {}
        assert_copy::<TokenKind>();
    }

    #[test]
    fn token_span_holds_slice() {
        let source = "let x = 1;";
        let kw_token = Token::new(TokenKind::Keyword, 0, 3);
        let id_token = Token::new(TokenKind::Identifier, 4, 5);
        let num_token = Token::new(TokenKind::Number, 8, 9);

        let kw_span = TokenSpan {
            kind: kw_token.kind,
            text: &source[kw_token.range()],
        };
        let id_span = TokenSpan {
            kind: id_token.kind,
            text: &source[id_token.range()],
        };
        let cloned_id = id_span.clone();
        let num_span = TokenSpan {
            kind: num_token.kind,
            text: &source[num_token.range()],
        };

        assert_eq!(kw_span.text, "let");
        assert_eq!(kw_span.kind, TokenKind::Keyword);
        assert_eq!(kw_span.kind.scope_name(), "keyword");
        assert_eq!(id_span.text, "x");
        assert_eq!(id_span.kind, TokenKind::Identifier);
        assert_eq!(cloned_id.text, id_span.text);
        assert_eq!(cloned_id.kind, id_span.kind);
        assert_eq!(num_span.text, "1");
        assert_eq!(num_span.kind, TokenKind::Number);
        assert_ne!(kw_span.kind, id_span.kind);
        assert_ne!(id_span.kind, num_span.kind);
    }
}

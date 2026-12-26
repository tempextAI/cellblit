//! Tokenizer traits and line state for syntax highlighting.

use std::collections::HashMap;
use std::sync::Arc;

use super::token::Token;

/// Lexical state carried across lines for incremental tokenization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum LineState {
    /// No construct is open, so the next line starts fresh. This is the default.
    #[default]
    Normal,
    /// Inside a string literal that the previous line left open.
    InString(StringKind),
    /// Inside a block comment that the previous line left open.
    InComment(CommentKind),
    /// A raw string whose end is set by one small number: the `#` count of
    /// a Rust raw string, or the indentation each line of a YAML block
    /// scalar must reach.
    InRawString(u8),
    /// Inside the body of a here-document that an earlier line opened.
    InHeredoc(HeredocKind),
}

/// Kind of string literal left open at the end of a line, carried in
/// [`LineState::InString`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StringKind {
    /// A double-quoted string (`"`).
    Double,
    /// A single-quoted string (`'`).
    Single,
    /// A JavaScript template literal (`` ` ``). The Markdown tokenizer also
    /// uses it for an open fenced code block.
    Backtick,
    /// A string opened by three quote characters, as in Python and TOML
    /// multi-line strings.
    Triple,
}

/// Kind of block comment left open at the end of a line, carried in
/// [`LineState::InComment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommentKind {
    /// An ordinary block comment (`/* ... */`) at nesting depth 1.
    Block,
    /// A block doc comment (`/** ... */`, or Rust `/*! ... */`) at nesting
    /// depth 1.
    Doc,
    /// A Rust block comment open at the given nesting depth, 2 or more. A
    /// doc comment that nests this deep continues as this kind.
    Nested(u8),
}

/// Kind of here-document whose body continues past the end of a line,
/// carried in [`LineState::InHeredoc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeredocKind {
    /// A shell here-document whose delimiter is not known. The shell
    /// tokenizer carries [`ShellDelimiter`](Self::ShellDelimiter) instead;
    /// given this kind, it ends the body at the first line that is a single
    /// upper-case word such as `EOF`.
    Shell,
    /// A Ruby here-document. No built-in tokenizer produces it; the shell
    /// tokenizer ends it the same way as [`Shell`](Self::Shell).
    Ruby,
    /// A shell here-document whose body ends only at a line that holds its
    /// own delimiter. A line state is `Copy` and has no room for the
    /// delimiter text, so the value is a key the shell tokenizer derives
    /// from that text (its 32-bit FNV-1a hash after quote removal). Compare
    /// it only for equality.
    ShellDelimiter(u32),
}

/// Core tokenizer abstraction for syntax highlighting.
pub trait Tokenizer: Send + Sync {
    /// Human-readable name of this tokenizer.
    fn name(&self) -> &'static str;

    /// File extensions this tokenizer handles (e.g., `rs`, `rust`).
    fn extensions(&self) -> &'static [&'static str];

    /// Tokenize a single line given the state from the previous line.
    /// Returns: (tokens, state_at_end_of_line).
    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState);

    /// Tokenize an entire text by calling `tokenize_line` for each line.
    ///
    /// Handles both LF (`\n`) and CRLF (`\r\n`) line endings correctly by
    /// tracking the actual byte position in the original text rather than
    /// assuming a fixed line separator length.
    fn tokenize(&self, text: &str) -> Vec<Token> {
        let mut tokens = Vec::new();
        let mut state = LineState::Normal;
        let mut offset = 0usize;
        let bytes = text.as_bytes();

        for line in text.lines() {
            let (line_tokens, new_state) = self.tokenize_line(line, state);
            for mut token in line_tokens {
                token.start += offset;
                token.end += offset;
                tokens.push(token);
            }

            // Advance offset past the line content
            offset += line.len();

            // Advance past the line ending (LF, CRLF, or end of text)
            // Check for CRLF first, then LF
            if offset < bytes.len() {
                if bytes[offset] == b'\r' && offset + 1 < bytes.len() && bytes[offset + 1] == b'\n'
                {
                    offset += 2; // CRLF
                } else if bytes[offset] == b'\n' {
                    offset += 1; // LF
                } else if bytes[offset] == b'\r' {
                    offset += 1; // Bare CR (old Mac style)
                }
            }

            state = new_state;
        }

        tokens
    }
}

/// Whether a fenced-code tag denotes plain text, prose, logs, diagrams, or
/// math that should stay unhighlighted under universal (`auto`) fallback.
#[must_use]
pub fn is_plain_fence_tag(tag: &str) -> bool {
    let key = tag.trim().trim_start_matches('.').to_ascii_lowercase();
    matches!(
        key.as_str(),
        "text"
            | "txt"
            | "plain"
            | "plaintext"
            | "raw"
            | "none"
            | "nohighlight"
            | "no-highlight"
            | "log"
            | "logs"
            | "output"
            | "stdout"
            | "stderr"
            | "ascii"
            | "art"
            | "tree"
            | "csv"
            | "tsv"
            | "rst"
            | "restructuredtext"
            | "adoc"
            | "asciidoc"
            | "org"
            | "tex"
            | "latex"
            | "math"
            | "mermaid"
            | "dot"
            | "graphviz"
            | "plantuml"
            | "d2"
            | "svg"
    )
}

/// Normalize a fenced-code info string into a tokenizer lookup key.
///
/// A markdown info string carries more than the language: `` ```rs,ignore ``,
/// `` ```ts {1,3} ``, `` ```Bash ``. Only the first token names the language,
/// so take that token, lowercase it, and resolve the common aliases (`rs` to
/// `rust`, `py` to `python`, `yml` to `yaml`, and the rest) before any lookup.
/// Without this an alias lookup misses and the block renders unhighlighted
/// even though the tokenizer exists.
///
/// Returns `None` when the info string names no language.
///
/// ```
/// use cellblit::highlight::normalize_fence_info;
///
/// assert_eq!(normalize_fence_info("RS,ignore").as_deref(), Some("rust"));
/// assert_eq!(normalize_fence_info("cobol").as_deref(), Some("cobol"));
/// assert_eq!(normalize_fence_info("   ").as_deref(), None);
/// ```
#[must_use]
pub fn normalize_fence_info(info: &str) -> Option<String> {
    let first = info
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '{'))
        .find(|part| !part.is_empty())?;
    let key = first.trim_start_matches('.').to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    Some(fence_alias(&key).map_or(key, str::to_owned))
}

/// Canonical language name for a fence alias, or `None` when the key already
/// is (or may be) a canonical name.
fn fence_alias(key: &str) -> Option<&'static str> {
    Some(match key {
        "rs" => "rust",
        "py" | "py3" | "python3" | "pyi" => "python",
        "js" | "mjs" | "cjs" | "node" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "javascriptreact" => "jsx",
        "typescriptreact" | "ctsx" | "mtsx" => "tsx",
        "sh" | "bash" | "zsh" | "ksh" | "shellscript" => "shell",
        // A transcript of prompts and output, not a script.
        "console" | "shell-session" | "sh-session" => "shellsession",
        "md" | "mkd" | "mdown" => "markdown",
        "yml" => "yaml",
        "jsonc" | "json5" => "json",
        "htm" => "html",
        "cpp" | "cxx" | "cc" | "c++" => "cpp",
        "golang" => "go",
        "rb" => "ruby",
        "ps1" => "powershell",
        "tf" => "terraform",
        _ => return None,
    })
}

/// Registry for tokenizer lookup by extension or name.
#[derive(Default)]
pub struct TokenizerRegistry {
    tokenizers: Vec<Arc<dyn Tokenizer>>,
    by_extension: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
}

impl TokenizerRegistry {
    /// Create an empty registry with no tokenizers. Use
    /// [`TokenizerRegistry::with_builtins`] for the built-in languages.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a tokenizer. Later registrations override existing lookups.
    pub fn register(&mut self, tokenizer: Box<dyn Tokenizer>) {
        let tokenizer: Arc<dyn Tokenizer> = Arc::from(tokenizer);
        let index = self.tokenizers.len();
        let name_key = tokenizer.name().to_ascii_lowercase();
        self.by_name.insert(name_key, index);

        for ext in tokenizer.extensions() {
            let key = ext.trim_start_matches('.').to_ascii_lowercase();
            if !key.is_empty() {
                self.by_extension.insert(key, index);
            }
        }

        self.tokenizers.push(tokenizer);
    }

    /// Get tokenizer by file extension (case-insensitive, with or without dot).
    #[must_use]
    pub fn for_extension(&self, ext: &str) -> Option<&dyn Tokenizer> {
        let key = ext.trim_start_matches('.').to_ascii_lowercase();
        let index = self.by_extension.get(&key)?;
        self.tokenizers.get(*index).map(AsRef::as_ref)
    }

    /// Get tokenizer by file extension (case-insensitive, with or without dot).
    #[must_use]
    pub fn for_extension_shared(&self, ext: &str) -> Option<Arc<dyn Tokenizer>> {
        let key = ext.trim_start_matches('.').to_ascii_lowercase();
        let index = self.by_extension.get(&key)?;
        self.tokenizers.get(*index).cloned()
    }

    /// Get tokenizer by name (case-insensitive).
    #[must_use]
    pub fn by_name(&self, name: &str) -> Option<&dyn Tokenizer> {
        let key = name.to_ascii_lowercase();
        let index = self.by_name.get(&key)?;
        self.tokenizers.get(*index).map(AsRef::as_ref)
    }

    /// Get tokenizer by name (case-insensitive).
    #[must_use]
    pub fn by_name_shared(&self, name: &str) -> Option<Arc<dyn Tokenizer>> {
        let key = name.to_ascii_lowercase();
        let index = self.by_name.get(&key)?;
        self.tokenizers.get(*index).cloned()
    }

    /// Get tokenizer for a fenced-code info string.
    ///
    /// The string is normalized by [`normalize_fence_info`], then looked up by
    /// name and, failing that, by extension — so a language whose alias is not
    /// listed still resolves when a tokenizer claims that extension.
    #[must_use]
    pub fn for_fence_info(&self, info: &str) -> Option<&dyn Tokenizer> {
        let key = normalize_fence_info(info)?;
        self.by_name(&key).or_else(|| self.for_extension(&key))
    }

    /// Get tokenizer for a fenced-code info string (shared handle).
    #[must_use]
    pub fn for_fence_info_shared(&self, info: &str) -> Option<Arc<dyn Tokenizer>> {
        let key = normalize_fence_info(info)?;
        self.by_name_shared(&key)
            .or_else(|| self.for_extension_shared(&key))
    }

    /// Resolve a dedicated tokenizer for `info`, or fall back to the universal
    /// lexical tokenizer (`auto`) when `info` names an unrecognized code
    /// language that is not excluded by [`is_plain_fence_tag`].
    #[must_use]
    pub fn for_fence_info_or_auto(&self, info: &str) -> Option<&dyn Tokenizer> {
        if let Some(dedicated) = self.for_fence_info(info) {
            return Some(dedicated);
        }
        let key = normalize_fence_info(info)?;
        if is_plain_fence_tag(&key) {
            return None;
        }
        self.by_name("auto")
    }

    /// Shared-handle counterpart to [`Self::for_fence_info_or_auto`].
    #[must_use]
    pub fn for_fence_info_or_auto_shared(&self, info: &str) -> Option<Arc<dyn Tokenizer>> {
        if let Some(dedicated) = self.for_fence_info_shared(info) {
            return Some(dedicated);
        }
        let key = normalize_fence_info(info)?;
        if is_plain_fence_tag(&key) {
            return None;
        }
        self.by_name_shared("auto")
    }

    /// Create registry with all built-in tokenizers.
    #[must_use]
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        registry.register(Box::new(
            crate::highlight::languages::diff::DiffTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::javascript::JavaScriptTokenizer::javascript(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::javascript::JavaScriptTokenizer::typescript(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::javascript::JavaScriptTokenizer::jsx(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::javascript::JavaScriptTokenizer::tsx(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::json::JsonTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::markdown::MarkdownTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::python::PythonTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::rust::RustTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::shell::ShellTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::shell::ShellTokenizer::session(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::toml::TomlTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::universal::UniversalTokenizer::new(),
        ));
        registry.register(Box::new(
            crate::highlight::languages::yaml::YamlTokenizer::new(),
        ));
        registry
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommentKind, HeredocKind, LineState, StringKind, Tokenizer, TokenizerRegistry,
        normalize_fence_info,
    };
    use crate::highlight::{Token, TokenKind};

    struct StubTokenizer;

    impl Tokenizer for StubTokenizer {
        fn name(&self) -> &'static str {
            "Stub"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["rs", "RUST"]
        }

        fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
            let span = Token::new(TokenKind::Text, 0, line.len());
            (vec![span], state)
        }
    }

    #[test]
    fn line_state_default_is_normal() {
        assert_eq!(LineState::default(), LineState::Normal);
        let _ = LineState::InString(StringKind::Double);
        let _ = LineState::InComment(CommentKind::Block);
        let _ = LineState::InRawString(2);
        let _ = LineState::InHeredoc(HeredocKind::Shell);
    }

    #[test]
    fn tokenizer_default_tokenize_offsets_lines_lf() {
        let tokenizer = StubTokenizer;
        // LF line endings: "aa\nbbb" = 6 bytes total
        let tokens = tokenizer.tokenize("aa\nbbb");
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].range(), 0..2); // "aa" at bytes 0-2
        assert_eq!(tokens[1].range(), 3..6); // "bbb" at bytes 3-6
    }

    #[test]
    fn tokenizer_default_tokenize_offsets_lines_crlf() {
        let tokenizer = StubTokenizer;
        // CRLF line endings: "aa\r\nbbb" = 7 bytes total
        // Line 1: "aa" at bytes 0-2, then \r\n at bytes 2-4
        // Line 2: "bbb" at bytes 4-7
        let tokens = tokenizer.tokenize("aa\r\nbbb");
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].range(), 0..2); // "aa" at bytes 0-2
        assert_eq!(tokens[1].range(), 4..7); // "bbb" at bytes 4-7 (after \r\n)
    }

    #[test]
    fn tokenizer_default_tokenize_offsets_lines_mixed() {
        let tokenizer = StubTokenizer;
        // Mixed line endings: "a\nb\r\nc" = 7 bytes total
        // Line 1: "a" at byte 0, then \n at byte 1
        // Line 2: "b" at byte 2, then \r\n at bytes 3-5
        // Line 3: "c" at byte 5
        let tokens = tokenizer.tokenize("a\nb\r\nc");
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].range(), 0..1); // "a" at byte 0
        assert_eq!(tokens[1].range(), 2..3); // "b" at byte 2
        assert_eq!(tokens[2].range(), 5..6); // "c" at byte 5
    }

    #[test]
    fn tokenizer_handles_trailing_newline() {
        let tokenizer = StubTokenizer;
        // Trailing LF: "aa\n" = 3 bytes, single line
        let tokens = tokenizer.tokenize("aa\n");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].range(), 0..2);

        // Trailing CRLF: "aa\r\n" = 4 bytes, single line
        let tokens = tokenizer.tokenize("aa\r\n");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].range(), 0..2);
    }

    #[test]
    fn tokenizer_handles_empty_lines_crlf() {
        let tokenizer = StubTokenizer;
        // Empty line with CRLF: "a\r\n\r\nb" = 6 bytes
        // Line 1: "a" at byte 0, then \r\n at bytes 1-3
        // Line 2: "" (empty), then \r\n at bytes 3-5
        // Line 3: "b" at byte 5
        let tokens = tokenizer.tokenize("a\r\n\r\nb");
        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].range(), 0..1); // "a"
        assert_eq!(tokens[1].range(), 3..3); // empty line
        assert_eq!(tokens[2].range(), 5..6); // "b"
    }

    // A fence info string is written by hand and rarely canonical: only its
    // first token names the language, and the common short forms have to reach
    // the same tokenizer, or a ```rs block silently loses its highlighting.
    #[test]
    fn fence_info_normalizes_to_a_canonical_language() {
        let cases = [
            ("rs", "rust"),
            ("RS", "rust"),
            ("rs,ignore", "rust"),
            ("rs no_run", "rust"),
            ("ts {1,3}", "typescript"),
            ("PY", "python"),
            ("Bash", "shell"),
            ("console", "shellsession"),
            ("yml", "yaml"),
            (".rs", "rust"),
            ("cobol", "cobol"), // unknown languages pass through unchanged
        ];
        for (info, expected) in cases {
            assert_eq!(
                normalize_fence_info(info).as_deref(),
                Some(expected),
                "info string {info:?}"
            );
        }
        // A fence with no language has nothing to look up.
        assert_eq!(normalize_fence_info(""), None);
        assert_eq!(normalize_fence_info("  \t "), None);
        assert_eq!(normalize_fence_info(","), None);
    }

    // The registry must accept the raw info string, so callers do not each
    // reinvent the normalization (and disagree about it).
    #[test]
    fn registry_resolves_fence_info_through_aliases() {
        let registry = TokenizerRegistry::with_builtins();
        assert_eq!(
            registry.for_fence_info("rs,ignore").map(Tokenizer::name),
            Some("Rust")
        );
        assert_eq!(
            registry.for_fence_info_shared("PY").map(|t| t.name()),
            Some("Python")
        );
        // The fences agent output uses most must reach a built-in tokenizer,
        // or the block draws plain.
        for (info, expected) in [
            ("sh", "Shell"),
            ("bash", "Shell"),
            ("zsh", "Shell"),
            ("console", "ShellSession"),
            ("diff", "Diff"),
            ("patch", "Diff"),
            ("yaml", "YAML"),
            ("yml", "YAML"),
        ] {
            assert_eq!(
                registry.for_fence_info(info).map(Tokenizer::name),
                Some(expected),
                "fence {info:?}"
            );
        }
        assert!(registry.for_fence_info("cobol").is_none());
        assert!(registry.for_fence_info("").is_none());
    }

    #[test]
    fn registry_lookup_by_extension_and_name() {
        let mut registry = TokenizerRegistry::new();
        registry.register(Box::new(StubTokenizer));

        assert!(registry.for_extension("rs").is_some());
        assert!(registry.for_extension(".RS").is_some());
        assert!(registry.for_extension_shared("rs").is_some());
        assert!(registry.by_name("stub").is_some());
        assert!(registry.by_name("STUB").is_some());
        assert!(registry.by_name_shared("stub").is_some());
        assert!(registry.by_name("missing").is_none());
    }

    #[test]
    fn tokenizer_trait_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<StubTokenizer>();
    }
}

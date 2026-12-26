use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{LineState, StringKind, Tokenizer};

/// Tokenizer for TOML, registered as `TOML` for the `toml` extension.
///
/// A multi-line string that continues onto later lines ends at the first
/// `"""` or `'''` there, even when the other quote opened it.
pub struct TomlTokenizer;

impl Default for TomlTokenizer {
    fn default() -> Self {
        Self
    }
}

impl TomlTokenizer {
    /// Create a TOML tokenizer; the same value as `TomlTokenizer::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    fn scan_basic_string(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        line_len: usize,
        quote: char,
    ) -> (usize, bool) {
        let mut escaped = false;
        while let Some((idx, ch)) = chars.next() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == quote {
                return (idx + 1, true);
            }
        }
        (line_len, false)
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    fn scan_literal_string(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        line_len: usize,
        quote: char,
    ) -> (usize, bool) {
        while let Some((idx, ch)) = chars.next() {
            if ch == quote {
                return (idx + 1, true);
            }
        }
        (line_len, false)
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    fn scan_multiline_string(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        quote: char,
    ) -> (usize, bool) {
        let triple = if quote == '"' { "\"\"\"" } else { "'''" };
        while let Some((idx, ch)) = chars.next() {
            if ch == quote && line[idx..].starts_with(triple) {
                chars.next();
                chars.next();
                return (idx + 3, true);
            }
        }
        (line.len(), false)
    }

    /// Find the end of a multi-line string on a continuation line.
    ///
    /// The line state records only that a multi-line string is open, not
    /// which quote opened it, so the string ends at the first `"""` or `'''`.
    /// A `'''` inside a `"""` string, or the reverse, therefore ends it early;
    /// the Python tokenizer makes the same choice.
    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    fn scan_any_triple_end(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    ) -> (usize, bool) {
        while let Some((idx, ch)) = chars.next() {
            if (ch == '"' && line[idx..].starts_with("\"\"\""))
                || (ch == '\'' && line[idx..].starts_with("'''"))
            {
                chars.next();
                chars.next();
                return (idx + 3, true);
            }
        }
        (line.len(), false)
    }

    fn scan_number_like(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        start: usize,
        first: char,
    ) -> usize {
        let mut end = start + first.len_utf8();
        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii_digit()
                || c.is_ascii_hexdigit()
                || matches!(
                    c,
                    '_' | '.' | ':' | '+' | '-' | 'T' | 'Z' | 'e' | 'E' | 'x' | 'o' | 'b'
                )
            {
                chars.next();
                end = i + 1;
            } else {
                break;
            }
        }
        end
    }
}

type CharStream<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

struct TomlScanState {
    parsing_key: bool,
    inline_depth: usize,
}

impl TomlTokenizer {
    fn scan_section_header(idx: usize, chars: &mut CharStream<'_>) -> usize {
        let mut end_idx = idx + 1;
        let mut needed = 1usize;
        if matches!(chars.peek(), Some(&(_, '['))) {
            chars.next();
            needed = 2;
            end_idx = idx + 2;
        }
        for (i, c) in chars.by_ref() {
            end_idx = i + 1;
            if c == ']' {
                needed = needed.saturating_sub(1);
                if needed == 0 {
                    break;
                }
            }
        }
        end_idx
    }

    fn tokenize_quote(
        line: &str,
        idx: usize,
        quote: char,
        parsing_key: bool,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        let token_kind = if parsing_key {
            TokenKind::Identifier
        } else {
            TokenKind::String
        };
        let triple = if quote == '"' { "\"\"\"" } else { "'''" };
        if line[idx..].starts_with(triple) {
            chars.next();
            chars.next();
            let (end_idx, found_end) = Self::scan_multiline_string(line, chars, quote);
            if found_end {
                tokens.push(Token::new(token_kind, idx, end_idx));
                return None;
            }
            tokens.push(Token::new(token_kind, idx, line.len()));
            return Some(LineState::InString(StringKind::Triple));
        }

        let (end_idx, found_end) = if quote == '"' {
            Self::scan_basic_string(chars, line.len(), '"')
        } else {
            Self::scan_literal_string(chars, line.len(), '\'')
        };
        if found_end {
            tokens.push(Token::new(token_kind, idx, end_idx));
            None
        } else {
            tokens.push(Token::new(token_kind, idx, line.len()));
            let kind = if quote == '"' {
                StringKind::Double
            } else {
                StringKind::Single
            };
            Some(LineState::InString(kind))
        }
    }

    fn scan_bare_key(chars: &mut CharStream<'_>, start: usize, allow_dot: bool) -> usize {
        let mut end = start + 1;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_alphanumeric() || c == '_' || c == '-' || (allow_dot && c == '.') {
                chars.next();
                end = i + 1;
            } else {
                break;
            }
        }
        end
    }

    fn tokenize_bool_or_key(
        line: &str,
        idx: usize,
        keyword: &str,
        parsing_key: bool,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) {
        if line[idx..].starts_with(keyword) {
            tokens.push(Token::new(TokenKind::Boolean, idx, idx + keyword.len()));
            for _ in 0..keyword.len() - 1 {
                chars.next();
            }
        } else if parsing_key {
            let end = Self::scan_bare_key(chars, idx, false);
            tokens.push(Token::new(TokenKind::Identifier, idx, end));
        } else {
            tokens.push(Token::new(TokenKind::Error, idx, idx + 1));
        }
    }

    fn tokenize_step(
        line: &str,
        idx: usize,
        ch: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
        scan: &mut TomlScanState,
    ) -> Option<LineState> {
        match ch {
            '"' | '\'' => {
                return Self::tokenize_quote(line, idx, ch, scan.parsing_key, chars, tokens);
            }
            '=' => {
                tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
                scan.parsing_key = false;
            }
            ',' => {
                tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
                if scan.inline_depth > 0 {
                    scan.parsing_key = true;
                }
            }
            '{' | '}' | '[' | ']' => {
                tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                if ch == '{' {
                    scan.inline_depth = scan.inline_depth.saturating_add(1);
                    scan.parsing_key = true;
                } else if ch == '}' {
                    scan.inline_depth = scan.inline_depth.saturating_sub(1);
                }
            }
            c if c.is_ascii_digit()
                || ((c == '-' || c == '+')
                    && chars.peek().is_some_and(|&(_, next)| next.is_ascii_digit())) =>
            {
                let end = Self::scan_number_like(chars, idx, c);
                tokens.push(Token::new(TokenKind::Number, idx, end));
            }
            't' => Self::tokenize_bool_or_key(line, idx, "true", scan.parsing_key, chars, tokens),
            'f' => Self::tokenize_bool_or_key(line, idx, "false", scan.parsing_key, chars, tokens),
            c if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' => {
                let end = Self::scan_bare_key(chars, idx, true);
                let kind = if scan.parsing_key {
                    TokenKind::Identifier
                } else {
                    TokenKind::Error
                };
                tokens.push(Token::new(kind, idx, end));
            }
            _ => tokens.push(Token::new(TokenKind::Text, idx, idx + 1)),
        }
        None
    }
}

impl Tokenizer for TomlTokenizer {
    fn name(&self) -> &'static str {
        "TOML"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["toml"]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        let mut tokens = Vec::new();
        let mut chars = line.char_indices().peekable();
        let mut scan = TomlScanState {
            parsing_key: true,
            inline_depth: 0,
        };
        let mut at_line_start = true;

        if matches!(state, LineState::InString(StringKind::Triple)) {
            let (end_idx, found_end) = Self::scan_any_triple_end(line, &mut chars);
            if found_end {
                tokens.push(Token::new(TokenKind::String, 0, end_idx));
            } else {
                tokens.push(Token::new(TokenKind::String, 0, line.len()));
                return (tokens, LineState::InString(StringKind::Triple));
            }
        }

        while let Some((idx, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }

            if at_line_start {
                at_line_start = false;
                if ch == '[' {
                    let end_idx = Self::scan_section_header(idx, &mut chars);
                    tokens.push(Token::new(TokenKind::Type, idx, end_idx));
                    scan.parsing_key = false;
                    continue;
                }
            }

            if ch == '#' {
                tokens.push(Token::new(TokenKind::Comment, idx, line.len()));
                break;
            }

            if let Some(next_state) =
                Self::tokenize_step(line, idx, ch, &mut chars, &mut tokens, &mut scan)
            {
                return (tokens, next_state);
            }
        }

        (tokens, LineState::Normal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TomlTestResult = Result<(), &'static str>;

    #[test]
    fn test_toml_sections() -> TomlTestResult {
        let tokenizer = TomlTokenizer::new();
        let line = "[section.sub]";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

        assert_eq!(state, LineState::Normal);
        assert_eq!(tokens.len(), 1);
        let header = tokens
            .iter()
            .find(|token| token.kind == TokenKind::Type)
            .ok_or("section token")?;
        assert_eq!(&line[header.range()], "[section.sub]");
        Ok(())
    }

    #[test]
    fn test_toml_key_values() {
        let tokenizer = TomlTokenizer::new();
        let line = "key = \"value\"";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);
        let pairs: Vec<(TokenKind, &str)> = tokens
            .iter()
            .map(|token| (token.kind, &line[token.range()]))
            .collect();

        assert_eq!(state, LineState::Normal);
        assert_eq!(
            pairs,
            vec![
                (TokenKind::Identifier, "key"),
                (TokenKind::Operator, "="),
                (TokenKind::String, "\"value\""),
            ]
        );
    }

    #[test]
    fn test_toml_strings() {
        let tokenizer = TomlTokenizer::new();
        let line = "literal = 'no escapes'";
        let (tokens, _) = tokenizer.tokenize_line(line, LineState::Normal);

        assert!(tokens.iter().any(|token| token.kind == TokenKind::String));
    }

    #[test]
    fn test_toml_multiline_strings() -> TomlTestResult {
        let tokenizer = TomlTokenizer::new();

        let (tokens, state) = tokenizer.tokenize_line("multiline = \"\"\"start", LineState::Normal);
        assert_eq!(
            tokens.last().ok_or("missing multiline start token")?.kind,
            TokenKind::String
        );
        assert_eq!(state, LineState::InString(StringKind::Triple));

        let (tokens, state) = tokenizer.tokenize_line("middle", state);
        assert_eq!(tokens[0].kind, TokenKind::String);
        assert_eq!(state, LineState::InString(StringKind::Triple));

        let (tokens, state) = tokenizer.tokenize_line("end\"\"\"", state);
        assert_eq!(tokens[0].kind, TokenKind::String);
        assert_eq!(state, LineState::Normal);
        Ok(())
    }

    #[test]
    fn test_toml_numbers_and_dates() {
        let tokenizer = TomlTokenizer::new();
        let line = "int = 42 hex = 0xDEAD date = 2024-01-15";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

        let numbers: Vec<&str> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Number)
            .map(|token| &line[token.range()])
            .collect();
        assert_eq!(state, LineState::Normal);
        assert_eq!(numbers, vec!["42", "0xDEAD", "2024-01-15"]);
    }

    #[test]
    fn test_toml_arrays() {
        let tokenizer = TomlTokenizer::new();
        let line = "array = [1, 2]";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);
        let pairs: Vec<(TokenKind, &str)> = tokens
            .iter()
            .map(|token| (token.kind, &line[token.range()]))
            .collect();

        assert_eq!(state, LineState::Normal);
        assert_eq!(
            pairs,
            vec![
                (TokenKind::Identifier, "array"),
                (TokenKind::Operator, "="),
                (TokenKind::Punctuation, "["),
                (TokenKind::Number, "1"),
                (TokenKind::Operator, ","),
                (TokenKind::Number, "2"),
                (TokenKind::Punctuation, "]"),
            ]
        );
    }

    #[test]
    fn test_toml_inline_tables() {
        let tokenizer = TomlTokenizer::new();
        let line = "inline = { key = \"value\", other = 42 }";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

        let identifiers: Vec<&str> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Identifier)
            .map(|token| &line[token.range()])
            .collect();
        let strings: Vec<&str> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::String)
            .map(|token| &line[token.range()])
            .collect();
        let numbers: Vec<&str> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Number)
            .map(|token| &line[token.range()])
            .collect();
        assert_eq!(state, LineState::Normal);
        assert_eq!(identifiers, vec!["inline", "key", "other"]);
        assert_eq!(strings, vec!["\"value\""]);
        assert_eq!(numbers, vec!["42"]);
    }
}

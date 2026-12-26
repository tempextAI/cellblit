use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{LineState, StringKind, Tokenizer};

/// Tokenizer for Python, registered as `Python` for the `py`, `pyw`, and `pyi`
/// extensions.
pub struct PythonTokenizer;

impl Default for PythonTokenizer {
    fn default() -> Self {
        Self
    }
}

impl PythonTokenizer {
    /// Create a Python tokenizer; the same value as `PythonTokenizer::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    fn is_keyword(word: &str) -> Option<TokenKind> {
        match word {
            // Control flow
            "if" | "elif" | "else" | "for" | "while" | "break" | "continue" | "return"
            | "yield" | "pass" | "raise" | "try" | "except" | "finally" | "with" | "as"
            | "assert" => Some(TokenKind::KeywordControl),

            // Definitions and imports
            "def" | "class" | "lambda" | "global" | "nonlocal" | "import" | "from" => {
                Some(TokenKind::Keyword)
            }

            // Operators as keywords + None literal
            "and" | "or" | "not" | "in" | "is" | "None" => Some(TokenKind::Keyword),

            // Async
            "async" | "await" => Some(TokenKind::KeywordModifier),

            // Literals
            "True" | "False" => Some(TokenKind::Boolean),
            _ => None,
        }
    }

    fn parse_prefixed_string_start(line: &str, idx: usize) -> Option<(usize, char, bool, bool)> {
        let bytes = line.as_bytes();
        if idx >= bytes.len() {
            return None;
        }

        let mut pos = idx;
        let mut raw = false;
        let mut saw_prefix = false;

        while pos < bytes.len() {
            let lower = bytes[pos].to_ascii_lowercase();
            if matches!(lower, b'r' | b'u' | b'b' | b'f') {
                saw_prefix = true;
                if lower == b'r' {
                    raw = true;
                }
                pos += 1;
            } else {
                break;
            }
        }

        if !saw_prefix || pos >= bytes.len() {
            return None;
        }

        let quote = bytes[pos];
        if quote == b'\'' || quote == b'"' {
            let triple =
                pos + 2 < bytes.len() && bytes[pos + 1] == quote && bytes[pos + 2] == quote;
            Some((pos - idx, quote as char, triple, raw))
        } else {
            None
        }
    }

    fn scan_string_body(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        quote: char,
        triple: bool,
        raw: bool,
    ) -> (usize, bool) {
        let mut end_idx = 0;
        let mut found_end = false;
        let mut escaped = false;
        let triple_seq = if quote == '\'' { "'''" } else { "\"\"\"" };

        while let Some((idx, ch)) = chars.next() {
            end_idx = idx + ch.len_utf8();

            if triple {
                if ch == quote && line[idx..].starts_with(triple_seq) {
                    chars.next();
                    chars.next();
                    end_idx = idx + 3;
                    found_end = true;
                    break;
                }
                continue;
            }

            if !raw {
                if escaped {
                    escaped = false;
                    continue;
                }
                if ch == '\\' {
                    escaped = true;
                    continue;
                }
            }

            if ch == quote {
                found_end = true;
                break;
            }
        }

        if !found_end {
            end_idx = line.len();
        }

        (end_idx, found_end)
    }

    fn scan_any_triple_end(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    ) -> (usize, bool) {
        let mut end_idx = 0;
        let mut found_end = false;

        while let Some((idx, ch)) = chars.next() {
            end_idx = idx + ch.len_utf8();
            if ch == '\'' && line[idx..].starts_with("'''") {
                chars.next();
                chars.next();
                end_idx = idx + 3;
                found_end = true;
                break;
            }
            if ch == '"' && line[idx..].starts_with("\"\"\"") {
                chars.next();
                chars.next();
                end_idx = idx + 3;
                found_end = true;
                break;
            }
        }

        if !found_end {
            end_idx = line.len();
        }

        (end_idx, found_end)
    }
}

type CharStream<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

struct StringSpec {
    quote: char,
    triple: bool,
    raw: bool,
}

impl PythonTokenizer {
    const fn unterminated_string_state(quote: char, triple: bool) -> LineState {
        let kind = if triple {
            StringKind::Triple
        } else if quote == '"' {
            StringKind::Double
        } else {
            StringKind::Single
        };
        LineState::InString(kind)
    }

    const fn is_valid_digit(ch: char, base: u8) -> bool {
        match base {
            2 => ch == '0' || ch == '1',
            8 => ch.is_digit(8),
            16 => ch.is_ascii_hexdigit(),
            _ => ch.is_ascii_digit(),
        }
    }

    fn resume_state(
        line: &str,
        state: LineState,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        let (end_idx, found_end) = match state {
            LineState::InString(StringKind::Double) => {
                Self::scan_string_body(line, chars, '"', false, false)
            }
            LineState::InString(StringKind::Single) => {
                Self::scan_string_body(line, chars, '\'', false, false)
            }
            LineState::InString(StringKind::Triple) => Self::scan_any_triple_end(line, chars),
            _ => return None,
        };
        if found_end {
            tokens.push(Token::new(TokenKind::String, 0, end_idx));
            None
        } else {
            tokens.push(Token::new(TokenKind::String, 0, line.len()));
            Some(state)
        }
    }

    fn scan_decorator(chars: &mut CharStream<'_>, start: usize) -> usize {
        let mut end = start + 1;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_alphanumeric() || c == '_' || c == '.' {
                chars.next();
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        end
    }

    fn scan_and_push_string(
        line: &str,
        start: usize,
        spec: StringSpec,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        if spec.triple {
            chars.next();
            chars.next();
        }

        let (end_idx, found_end) =
            Self::scan_string_body(line, chars, spec.quote, spec.triple, spec.raw);
        if found_end {
            tokens.push(Token::new(TokenKind::String, start, end_idx));
            None
        } else {
            tokens.push(Token::new(TokenKind::String, start, line.len()));
            Some(Self::unterminated_string_state(spec.quote, spec.triple))
        }
    }

    fn tokenize_word_or_prefixed_string(
        line: &str,
        idx: usize,
        first: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        if matches!(first, 'r' | 'R' | 'u' | 'U' | 'b' | 'B' | 'f' | 'F')
            && let Some((prefix_len, quote, triple, raw)) =
                Self::parse_prefixed_string_start(line, idx)
        {
            for _ in 0..prefix_len.saturating_sub(1) {
                chars.next();
            }
            chars.next();
            let spec = StringSpec { quote, triple, raw };
            return Self::scan_and_push_string(line, idx, spec, chars, tokens);
        }

        let mut end = idx + first.len_utf8();
        while let Some(&(i, c)) = chars.peek() {
            if c.is_alphanumeric() || c == '_' {
                chars.next();
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        let word = &line[idx..end];
        let kind = Self::is_keyword(word).unwrap_or_else(|| {
            if word.chars().next().is_some_and(char::is_uppercase) {
                TokenKind::Type
            } else if matches!(chars.peek(), Some(&(_, '('))) {
                TokenKind::Function
            } else {
                TokenKind::Identifier
            }
        });
        tokens.push(Token::new(kind, idx, end));
        None
    }

    fn scan_radix_prefix(chars: &mut CharStream<'_>, first: char) -> (u8, usize) {
        if first != '0' {
            return (10, 0);
        }
        let base = match chars.peek() {
            Some(&(_, 'x' | 'X')) => 16,
            Some(&(_, 'b' | 'B')) => 2,
            Some(&(_, 'o' | 'O')) => 8,
            _ => return (10, 0),
        };
        chars.next();
        (base, 1)
    }

    fn is_decimal_dot(chars: &CharStream<'_>) -> bool {
        let mut temp = chars.clone();
        temp.next();
        !temp
            .peek()
            .is_some_and(|&(_, next_c)| next_c == '.' || !next_c.is_ascii_digit())
    }

    fn scan_number_digits(chars: &mut CharStream<'_>, base: u8, end: &mut usize) {
        while let Some(&(i, c)) = chars.peek() {
            let valid = c == '_'
                || Self::is_valid_digit(c, base)
                || (base == 10 && c == '.' && Self::is_decimal_dot(chars));
            if valid {
                chars.next();
                *end = i + c.len_utf8();
            } else {
                break;
            }
        }
    }

    fn scan_exponent(chars: &mut CharStream<'_>, end: &mut usize) {
        if let Some(&(i, 'e' | 'E')) = chars.peek() {
            chars.next();
            *end = i + 1;
            if let Some(&(j, '+' | '-')) = chars.peek() {
                chars.next();
                *end = j + 1;
            }
            while let Some(&(k, d)) = chars.peek() {
                if d.is_ascii_digit() || d == '_' {
                    chars.next();
                    *end = k + 1;
                } else {
                    break;
                }
            }
        }
    }

    fn scan_number(chars: &mut CharStream<'_>, start: usize, first: char) -> usize {
        let (base, extra) = Self::scan_radix_prefix(chars, first);
        let mut end = start + first.len_utf8() + extra;
        Self::scan_number_digits(chars, base, &mut end);
        if base == 10 {
            Self::scan_exponent(chars, &mut end);
        }
        if let Some(&(i, 'j' | 'J')) = chars.peek() {
            chars.next();
            end = i + 1;
        }
        end
    }

    fn tokenize_dot(line: &str, idx: usize, chars: &mut CharStream<'_>, tokens: &mut Vec<Token>) {
        if line[idx..].starts_with("...") {
            chars.next();
            chars.next();
            tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 3));
            return;
        }
        if chars.peek().is_some_and(|&(_, next)| next.is_ascii_digit()) {
            chars.next();
            let mut end = idx + 2;
            while let Some(&(i, c)) = chars.peek() {
                if c.is_ascii_digit() || c == '_' {
                    chars.next();
                    end = i + c.len_utf8();
                } else {
                    break;
                }
            }
            Self::scan_exponent(chars, &mut end);
            tokens.push(Token::new(TokenKind::Number, idx, end));
        } else {
            tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
        }
    }

    fn tokenize_symbol(idx: usize, ch: char, chars: &mut CharStream<'_>, tokens: &mut Vec<Token>) {
        match ch {
            ':' => {
                if matches!(chars.peek(), Some(&(_, '='))) {
                    chars.next();
                    tokens.push(Token::new(TokenKind::Operator, idx, idx + 2));
                } else {
                    tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                }
            }
            '-' => {
                let end = if matches!(chars.peek(), Some(&(_, '>'))) {
                    chars.next();
                    idx + 2
                } else {
                    idx + 1
                };
                tokens.push(Token::new(TokenKind::Operator, idx, end));
            }
            '*' | '/' | '=' | '!' | '<' | '>' => {
                let end = if let Some(&(i, next)) = chars.peek()
                    && (next == '=' || next == ch)
                {
                    chars.next();
                    i + 1
                } else {
                    idx + 1
                };
                tokens.push(Token::new(TokenKind::Operator, idx, end));
            }
            '+' | '%' | '^' | '&' | '|' | '~' => {
                tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
            }
            '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' => {
                tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
            }
            _ => {
                tokens.push(Token::new(TokenKind::Text, idx, idx + 1));
            }
        }
    }

    fn tokenize_non_comment(
        line: &str,
        idx: usize,
        ch: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        match ch {
            '\'' | '"' => {
                let triple = if ch == '\'' {
                    line[idx..].starts_with("'''")
                } else {
                    line[idx..].starts_with("\"\"\"")
                };
                let spec = StringSpec {
                    quote: ch,
                    triple,
                    raw: false,
                };
                Self::scan_and_push_string(line, idx, spec, chars, tokens)
            }
            c if c.is_alphabetic() || c == '_' => {
                Self::tokenize_word_or_prefixed_string(line, idx, c, chars, tokens)
            }
            c if c.is_ascii_digit() => {
                let end = Self::scan_number(chars, idx, c);
                tokens.push(Token::new(TokenKind::Number, idx, end));
                None
            }
            '.' => {
                Self::tokenize_dot(line, idx, chars, tokens);
                None
            }
            _ => {
                Self::tokenize_symbol(idx, ch, chars, tokens);
                None
            }
        }
    }
}

impl Tokenizer for PythonTokenizer {
    fn name(&self) -> &'static str {
        "Python"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["py", "pyw", "pyi"]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        let mut tokens = Vec::new();
        let mut chars = line.char_indices().peekable();
        if let Some(next_state) = Self::resume_state(line, state, &mut chars, &mut tokens) {
            return (tokens, next_state);
        }

        let mut line_start = tokens.is_empty();

        while let Some((idx, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }
            if line_start && ch == '@' {
                let end = Self::scan_decorator(&mut chars, idx);
                tokens.push(Token::new(TokenKind::Attribute, idx, end));
                line_start = false;
                continue;
            }
            line_start = false;

            if ch == '#' {
                tokens.push(Token::new(TokenKind::Comment, idx, line.len()));
                break;
            }
            if let Some(next_state) =
                Self::tokenize_non_comment(line, idx, ch, &mut chars, &mut tokens)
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

    #[test]
    fn test_definition_keywords() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("def class import from", LineState::Normal);

        assert_eq!(tokens.len(), 4);
        assert_eq!(tokens[0].kind, TokenKind::Keyword);
        assert_eq!(tokens[1].kind, TokenKind::Keyword);
        assert_eq!(tokens[2].kind, TokenKind::Keyword);
        assert_eq!(tokens[3].kind, TokenKind::Keyword);
    }

    #[test]
    fn test_control_keywords() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line(
            "if elif else for while break continue return yield pass",
            LineState::Normal,
        );

        assert_eq!(tokens.len(), 10);
        for token in tokens {
            assert_eq!(token.kind, TokenKind::KeywordControl);
        }
    }

    #[test]
    fn test_async_keywords() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("async await", LineState::Normal);

        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].kind, TokenKind::KeywordModifier);
        assert_eq!(tokens[1].kind, TokenKind::KeywordModifier);
    }

    #[test]
    fn test_boolean_and_none() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("True False None", LineState::Normal);

        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].kind, TokenKind::Boolean);
        assert_eq!(tokens[1].kind, TokenKind::Boolean);
        assert_eq!(tokens[2].kind, TokenKind::Keyword);
    }

    #[test]
    fn test_strings_and_prefixes() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line(
            "name = 'hi' \"there\" f\"f{a}\" r'raw' b\"bytes\"",
            LineState::Normal,
        );

        let strings: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::String)
            .collect();
        assert_eq!(strings.len(), 5);
    }

    #[test]
    fn test_triple_strings() {
        let tokenizer = PythonTokenizer::new();

        let (tokens, state) = tokenizer.tokenize_line("text = \"\"\"start", LineState::Normal);
        assert_eq!(tokens.last().unwrap().kind, TokenKind::String);
        assert_eq!(state, LineState::InString(StringKind::Triple));

        let (tokens, state) = tokenizer.tokenize_line("middle", state);
        assert_eq!(tokens[0].kind, TokenKind::String);
        assert_eq!(state, LineState::InString(StringKind::Triple));

        let (tokens, state) = tokenizer.tokenize_line("end\"\"\"", state);
        assert_eq!(tokens[0].kind, TokenKind::String);
        assert_eq!(state, LineState::Normal);
    }

    #[test]
    fn test_decorators() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("@decorator", LineState::Normal);

        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].kind, TokenKind::Attribute);
    }

    #[test]
    fn test_numbers_and_complex() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line(
            "42 3.14 1_000 0xFF 0o77 0b1010 1e10 3+4j",
            LineState::Normal,
        );

        let numbers: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Number)
            .collect();
        assert_eq!(numbers.len(), 9);
    }

    #[test]
    fn test_comments() {
        let tokenizer = PythonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("x = 1 # comment", LineState::Normal);

        assert_eq!(tokens.last().unwrap().kind, TokenKind::Comment);
    }
}

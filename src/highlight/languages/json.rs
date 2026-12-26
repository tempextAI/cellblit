use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{CommentKind, LineState, StringKind, Tokenizer};

/// Tokenizer for JSON, registered as `JSON` for the `json`, `jsonc`, and
/// `json5` extensions.
pub struct JsonTokenizer;

impl Default for JsonTokenizer {
    fn default() -> Self {
        Self
    }
}

impl JsonTokenizer {
    /// Create a JSON tokenizer; the same value as `JsonTokenizer::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    fn scan_block_comment(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        line_len: usize,
    ) -> (usize, bool) {
        while let Some((_idx, ch)) = chars.next() {
            if ch == '*' {
                if let Some(&(next_idx, '/')) = chars.peek() {
                    chars.next();
                    return (next_idx + 1, true);
                }
            }
        }

        (line_len, false)
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    fn scan_string_tokens(
        line: &str,
        start: usize,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    ) -> (Vec<Token>, usize, bool) {
        let mut tokens = Vec::new();
        let mut segment_start = start;

        while let Some((idx, ch)) = chars.next() {
            match ch {
                '\\' => {
                    if segment_start < idx {
                        tokens.push(Token::new(TokenKind::String, segment_start, idx));
                    }

                    if let Some(&(next_idx, next_ch)) = chars.peek() {
                        if matches!(next_ch, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') {
                            chars.next();
                            let end_idx = next_idx + next_ch.len_utf8();
                            tokens.push(Token::new(TokenKind::StringEscape, idx, end_idx));
                            segment_start = end_idx;
                            continue;
                        }
                        if next_ch == 'u' {
                            chars.next();
                            let mut end_idx = next_idx + 1;
                            let mut ok = true;
                            for _ in 0..4 {
                                if let Some((hex_idx, hex_ch)) = chars.next() {
                                    if hex_ch.is_ascii_hexdigit() {
                                        end_idx = hex_idx + 1;
                                    } else {
                                        ok = false;
                                    }
                                } else {
                                    ok = false;
                                    break;
                                }
                            }
                            let kind = if ok {
                                TokenKind::StringEscape
                            } else {
                                TokenKind::Error
                            };
                            tokens.push(Token::new(kind, idx, end_idx));
                            segment_start = end_idx;
                            continue;
                        }

                        chars.next();
                        let end_idx = next_idx + next_ch.len_utf8();
                        tokens.push(Token::new(TokenKind::Error, idx, end_idx));
                        segment_start = end_idx;
                        continue;
                    }

                    tokens.push(Token::new(TokenKind::Error, idx, idx + 1));
                    return (tokens, line.len(), false);
                }
                '"' => {
                    tokens.push(Token::new(TokenKind::String, segment_start, idx + 1));
                    return (tokens, idx + 1, true);
                }
                _ => {}
            }
        }

        if segment_start < line.len() {
            tokens.push(Token::new(TokenKind::String, segment_start, line.len()));
        }

        (tokens, line.len(), false)
    }

    fn scan_number(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        start: usize,
        first: char,
    ) -> usize {
        let mut end = start + first.len_utf8();

        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii_digit() {
                chars.next();
                end = i + 1;
            } else {
                break;
            }
        }

        if let Some(&(i, '.')) = chars.peek() {
            let mut temp = chars.clone();
            temp.next();
            if let Some((_, next_c)) = temp.peek() {
                if next_c.is_ascii_digit() {
                    chars.next();
                    end = i + 1;
                    while let Some(&(j, c)) = chars.peek() {
                        if c.is_ascii_digit() {
                            chars.next();
                            end = j + 1;
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        if let Some(&(i, c)) = chars.peek() {
            if c == 'e' || c == 'E' {
                chars.next();
                end = i + 1;
                if let Some(&(j, sign)) = chars.peek() {
                    if sign == '+' || sign == '-' {
                        chars.next();
                        end = j + 1;
                    }
                }
                while let Some(&(k, d)) = chars.peek() {
                    if d.is_ascii_digit() {
                        chars.next();
                        end = k + 1;
                    } else {
                        break;
                    }
                }
            }
        }

        end
    }

    fn resume_line_state(
        line: &str,
        state: LineState,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        match state {
            LineState::InComment(kind) => {
                let token_kind = if kind == CommentKind::Doc {
                    TokenKind::CommentDoc
                } else {
                    TokenKind::CommentBlock
                };
                let (end_idx, found_end) = Self::scan_block_comment(chars, line.len());
                if found_end {
                    tokens.push(Token::new(token_kind, 0, end_idx));
                    None
                } else {
                    tokens.push(Token::new(token_kind, 0, line.len()));
                    Some(LineState::InComment(kind))
                }
            }
            LineState::InString(StringKind::Double) => {
                let (mut string_tokens, end_idx, found_end) =
                    Self::scan_string_tokens(line, 0, chars);
                tokens.append(&mut string_tokens);
                if found_end {
                    (end_idx >= line.len()).then_some(LineState::Normal)
                } else {
                    Some(LineState::InString(StringKind::Double))
                }
            }
            _ => None,
        }
    }

    fn scan_slash(
        line: &str,
        idx: usize,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        if let Some(&(_, '/')) = chars.peek() {
            tokens.push(Token::new(TokenKind::Comment, idx, line.len()));
            return Some(LineState::Normal);
        }
        if let Some(&(_, '*')) = chars.peek() {
            chars.next();
            let (end_idx, found_end) = Self::scan_block_comment(chars, line.len());
            let token_kind = if line[idx..].starts_with("/**") {
                TokenKind::CommentDoc
            } else {
                TokenKind::CommentBlock
            };
            if found_end {
                tokens.push(Token::new(token_kind, idx, end_idx));
                return None;
            }
            tokens.push(Token::new(token_kind, idx, line.len()));
            let next_kind = if token_kind == TokenKind::CommentDoc {
                CommentKind::Doc
            } else {
                CommentKind::Block
            };
            return Some(LineState::InComment(next_kind));
        }
        tokens.push(Token::new(TokenKind::Error, idx, idx + 1));
        None
    }

    fn scan_quoted_string(
        line: &str,
        idx: usize,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        let (mut string_tokens, end_idx, found_end) = Self::scan_string_tokens(line, idx, chars);
        if found_end {
            let is_key = line[end_idx..]
                .chars()
                .find(|c| !c.is_whitespace())
                .is_some_and(|c| c == ':');
            if is_key {
                for token in &mut string_tokens {
                    if token.kind == TokenKind::String {
                        token.kind = TokenKind::Identifier;
                    }
                }
            }
            tokens.append(&mut string_tokens);
            None
        } else {
            tokens.append(&mut string_tokens);
            Some(LineState::InString(StringKind::Double))
        }
    }

    fn scan_keyword(
        line: &str,
        idx: usize,
        keyword: &str,
        kind: TokenKind,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        tokens: &mut Vec<Token>,
    ) {
        if line[idx..].starts_with(keyword) {
            tokens.push(Token::new(kind, idx, idx + keyword.len()));
            for _ in 1..keyword.len() {
                chars.next();
            }
        } else {
            tokens.push(Token::new(TokenKind::Error, idx, idx + 1));
        }
    }
}

impl Tokenizer for JsonTokenizer {
    fn name(&self) -> &'static str {
        "JSON"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["json", "jsonc", "json5"]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        let mut tokens = Vec::new();
        let mut chars = line.char_indices().peekable();

        if let Some(next_state) = Self::resume_line_state(line, state, &mut chars, &mut tokens) {
            return (tokens, next_state);
        }

        while let Some((idx, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }

            match ch {
                '/' => {
                    if let Some(next_state) = Self::scan_slash(line, idx, &mut chars, &mut tokens) {
                        return (tokens, next_state);
                    }
                }
                '"' => {
                    if let Some(next_state) =
                        Self::scan_quoted_string(line, idx, &mut chars, &mut tokens)
                    {
                        return (tokens, next_state);
                    }
                }
                '-' => {
                    if let Some(&(_, next)) = chars.peek()
                        && next.is_ascii_digit()
                    {
                        chars.next();
                        let end = Self::scan_number(&mut chars, idx, next);
                        tokens.push(Token::new(TokenKind::Number, idx, end));
                    } else {
                        tokens.push(Token::new(TokenKind::Error, idx, idx + 1));
                    }
                }
                c if c.is_ascii_digit() => {
                    let end = Self::scan_number(&mut chars, idx, c);
                    tokens.push(Token::new(TokenKind::Number, idx, end));
                }
                '{' | '}' | '[' | ']' => {
                    tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                }
                ':' | ',' => {
                    tokens.push(Token::new(TokenKind::Delimiter, idx, idx + 1));
                }
                't' => Self::scan_keyword(
                    line,
                    idx,
                    "true",
                    TokenKind::Boolean,
                    &mut chars,
                    &mut tokens,
                ),
                'f' => Self::scan_keyword(
                    line,
                    idx,
                    "false",
                    TokenKind::Boolean,
                    &mut chars,
                    &mut tokens,
                ),
                'n' => Self::scan_keyword(
                    line,
                    idx,
                    "null",
                    TokenKind::Constant,
                    &mut chars,
                    &mut tokens,
                ),
                _ => {
                    tokens.push(Token::new(TokenKind::Error, idx, idx + 1));
                }
            }
        }

        (tokens, LineState::Normal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_json_strings_and_keys() -> Result<(), &'static str> {
        let tokenizer = JsonTokenizer::new();
        let line = "\"name\": \"bob\"";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

        assert_eq!(state, LineState::Normal);
        let key = tokens
            .iter()
            .find(|token| token.kind == TokenKind::Identifier)
            .ok_or("missing key token")?;
        assert_eq!(&line[key.range()], "\"name\"");

        let value = tokens
            .iter()
            .find(|token| token.kind == TokenKind::String)
            .ok_or("missing value token")?;
        assert_eq!(&line[value.range()], "\"bob\"");
        assert_ne!(key.kind, value.kind);
        Ok(())
    }

    #[test]
    fn test_json_numbers() {
        let tokenizer = JsonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("0 -1 3.14 1e10 1E-2", LineState::Normal);

        let numbers: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Number)
            .collect();
        assert_eq!(numbers.len(), 5);
    }

    #[test]
    fn test_json_booleans_null() {
        let tokenizer = JsonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("true false null", LineState::Normal);

        assert_eq!(tokens[0].kind, TokenKind::Boolean);
        assert_eq!(tokens[1].kind, TokenKind::Boolean);
        assert_eq!(tokens[2].kind, TokenKind::Constant);
    }

    #[test]
    fn test_json_structure() {
        let tokenizer = JsonTokenizer::new();
        let (tokens, _) = tokenizer.tokenize_line("{ } [ ] : ,", LineState::Normal);

        let punct: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Punctuation)
            .collect();
        let delim: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Delimiter)
            .collect();

        assert_eq!(punct.len(), 4);
        assert_eq!(delim.len(), 2);
    }

    #[test]
    fn test_json_escapes() {
        let tokenizer = JsonTokenizer::new();
        let line = "\"a\\n\\u0041\"";
        let (tokens, _) = tokenizer.tokenize_line(line, LineState::Normal);

        let escapes: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::StringEscape)
            .collect();
        assert_eq!(escapes.len(), 2);
    }

    #[test]
    fn test_jsonc_comments() {
        let tokenizer = JsonTokenizer::new();

        let (line_tokens, line_state) = tokenizer.tokenize_line("// comment", LineState::Normal);
        assert_eq!(line_tokens, vec![Token::new(TokenKind::Comment, 0, 10)]);
        assert_eq!(line_state, LineState::Normal);

        let (block_tokens, block_state) = tokenizer.tokenize_line("/* block */", LineState::Normal);
        assert_eq!(
            block_tokens,
            vec![Token::new(TokenKind::CommentBlock, 0, 11)]
        );
        assert_eq!(block_state, LineState::Normal);

        let (doc_tokens, doc_state) = tokenizer.tokenize_line("/** doc */", LineState::Normal);
        assert_eq!(doc_tokens, vec![Token::new(TokenKind::CommentDoc, 0, 10)]);
        assert_eq!(doc_state, LineState::Normal);

        let (open_tokens, open_state) = tokenizer.tokenize_line("/* open", LineState::Normal);
        assert_eq!(open_tokens, vec![Token::new(TokenKind::CommentBlock, 0, 7)]);
        assert_eq!(open_state, LineState::InComment(CommentKind::Block));

        let (close_tokens, close_state) = tokenizer.tokenize_line("close */ 1", open_state);
        assert_eq!(
            close_tokens,
            vec![
                Token::new(TokenKind::CommentBlock, 0, 8),
                Token::new(TokenKind::Number, 9, 10),
            ]
        );
        assert_eq!(close_state, LineState::Normal);
    }

    #[test]
    fn test_json_invalid_escape() {
        let tokenizer = JsonTokenizer::new();
        let line = "\"bad\\q\"";
        let (tokens, _) = tokenizer.tokenize_line(line, LineState::Normal);

        assert!(tokens.iter().any(|token| token.kind == TokenKind::Error));
    }
}

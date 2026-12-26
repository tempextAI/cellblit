use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{CommentKind, LineState, StringKind, Tokenizer};

/// Tokenizer for Rust, registered as `Rust` for the `rs` extension.
pub struct RustTokenizer;

impl Default for RustTokenizer {
    fn default() -> Self {
        Self
    }
}

impl RustTokenizer {
    /// Create a Rust tokenizer; the same value as `RustTokenizer::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    fn is_keyword(word: &str) -> Option<TokenKind> {
        match word {
            // Control
            "if" | "else" | "match" | "loop" | "while" | "for" | "break" | "continue"
            | "return" => Some(TokenKind::KeywordControl),

            // Definitions and other keywords
            "fn" | "let" | "const" | "static" | "struct" | "enum" | "trait" | "impl" | "type"
            | "mod" | "use" | "crate" | "self" | "Self" | "super" | "where" | "as" | "in" => {
                Some(TokenKind::Keyword)
            }

            // Modifiers
            "pub" | "mut" | "ref" | "move" | "async" | "await" | "unsafe" | "extern" | "dyn" => {
                Some(TokenKind::KeywordModifier)
            }

            // Types (primitive)
            "bool" | "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32"
            | "i64" | "i128" | "isize" | "f32" | "f64" | "char" | "str" | "String" | "Vec"
            | "Option" | "Result" => Some(TokenKind::KeywordType),

            // Values
            "true" | "false" => Some(TokenKind::Boolean),

            _ => None,
        }
    }

    fn scan_block_comment(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        mut depth: u8,
        track_nested: bool,
    ) -> (usize, u8, bool) {
        let mut end_idx = 0;
        let mut found_end = false;

        while let Some((idx, ch)) = chars.next() {
            end_idx = idx + ch.len_utf8();

            if ch == '/' && track_nested {
                if let Some(&(next_idx, '*')) = chars.peek() {
                    chars.next();
                    depth = depth.saturating_add(1);
                    end_idx = next_idx + 1;
                    continue;
                }
            }

            if ch == '*' {
                if let Some(&(next_idx, '/')) = chars.peek() {
                    chars.next();
                    end_idx = next_idx + 1;
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        found_end = true;
                        break;
                    }
                }
            }
        }

        (end_idx, depth, found_end)
    }

    fn scan_raw_string_end(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        hashes: u8,
    ) -> (usize, bool) {
        let mut end_idx = 0;
        let mut found_end = false;

        while let Some((idx, ch)) = chars.next() {
            end_idx = idx + ch.len_utf8();
            if ch == '"' {
                let remaining = &line[idx + 1..];
                let mut match_hashes = true;
                if remaining.len() >= hashes as usize {
                    for h in remaining.chars().take(hashes as usize) {
                        if h != '#' {
                            match_hashes = false;
                            break;
                        }
                    }
                    if match_hashes {
                        for _ in 0..hashes {
                            chars.next();
                        }
                        end_idx = idx + 1 + hashes as usize;
                        found_end = true;
                        break;
                    }
                }
            }
        }

        (end_idx, found_end)
    }
}

type CharStream<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

enum StepAction {
    Continue,
    EndOfLine,
    Return(LineState),
}

impl RustTokenizer {
    const fn next_comment_kind(is_doc: bool, depth: u8) -> CommentKind {
        if is_doc && depth == 1 {
            CommentKind::Doc
        } else if depth > 1 {
            CommentKind::Nested(depth)
        } else {
            CommentKind::Block
        }
    }

    const fn is_valid_digit(ch: char, base: u8) -> bool {
        match base {
            2 => ch == '0' || ch == '1',
            8 => ch.is_digit(8),
            16 => ch.is_ascii_hexdigit(),
            _ => ch.is_ascii_digit(),
        }
    }

    fn scan_escaped_string(chars: &mut CharStream<'_>, quote: char) -> Option<usize> {
        let mut escaped = false;
        for (idx, ch) in chars.by_ref() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == quote {
                return Some(idx + ch.len_utf8());
            }
        }
        None
    }

    fn scan_double_string(
        line_len: usize,
        start: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        if let Some(end) = Self::scan_escaped_string(chars, '"') {
            tokens.push(Token::new(TokenKind::String, start, end));
            None
        } else {
            tokens.push(Token::new(TokenKind::String, start, line_len));
            Some(LineState::InString(StringKind::Double))
        }
    }

    fn finish_raw_string(
        line: &str,
        start: usize,
        hashes: u8,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        let (end_idx, found_end) = Self::scan_raw_string_end(line, chars, hashes);
        if found_end {
            tokens.push(Token::new(TokenKind::String, start, end_idx));
            None
        } else {
            tokens.push(Token::new(TokenKind::String, start, line.len()));
            Some(LineState::InRawString(hashes))
        }
    }

    fn count_raw_string_hashes(rest: &str) -> Option<usize> {
        let mut hashes = 0usize;
        for ch in rest.chars() {
            if ch == '#' {
                hashes += 1;
            } else if ch == '"' {
                return Some(hashes);
            } else {
                return None;
            }
        }
        None
    }

    fn scan_ident_tail(chars: &mut CharStream<'_>, mut end: usize) -> usize {
        while let Some(&(i, c)) = chars.peek() {
            if c.is_alphanumeric() || c == '_' {
                chars.next();
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        end
    }

    fn resume_block_comment(
        line_len: usize,
        kind: CommentKind,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        let (doc, initial_depth) = match kind {
            CommentKind::Doc => (true, 1),
            CommentKind::Nested(depth) => (false, depth.max(1)),
            CommentKind::Block => (false, 1),
        };
        let (end_idx, depth, found_end) = Self::scan_block_comment(chars, initial_depth, true);
        let token_kind = if doc {
            TokenKind::CommentDoc
        } else {
            TokenKind::CommentBlock
        };
        if found_end {
            tokens.push(Token::new(token_kind, 0, end_idx));
            None
        } else {
            tokens.push(Token::new(token_kind, 0, line_len));
            Some(LineState::InComment(Self::next_comment_kind(doc, depth)))
        }
    }

    fn resume_state(
        line: &str,
        state: LineState,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        match state {
            LineState::InComment(kind) => {
                Self::resume_block_comment(line.len(), kind, chars, tokens)
            }
            LineState::InString(StringKind::Double) => {
                Self::scan_double_string(line.len(), 0, chars, tokens)
            }
            LineState::InRawString(hashes) => {
                Self::finish_raw_string(line, 0, hashes, chars, tokens)
            }
            _ => None,
        }
    }

    fn tokenize_slash(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> StepAction {
        if matches!(chars.peek(), Some(&(_, '/'))) {
            let kind = if line[idx..].starts_with("///") || line[idx..].starts_with("//!") {
                TokenKind::CommentDoc
            } else {
                TokenKind::Comment
            };
            tokens.push(Token::new(kind, idx, line.len()));
            return StepAction::EndOfLine;
        }
        if matches!(chars.peek(), Some(&(_, '*'))) {
            let is_doc = line[idx..].starts_with("/**") || line[idx..].starts_with("/*!");
            chars.next();
            let (end_idx, depth, found_end) = Self::scan_block_comment(chars, 1, true);
            let token_kind = if is_doc {
                TokenKind::CommentDoc
            } else {
                TokenKind::CommentBlock
            };
            if found_end {
                tokens.push(Token::new(token_kind, idx, end_idx));
                return StepAction::Continue;
            }
            tokens.push(Token::new(token_kind, idx, line.len()));
            return StepAction::Return(LineState::InComment(Self::next_comment_kind(
                is_doc, depth,
            )));
        }
        tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
        StepAction::Continue
    }

    fn tokenize_ident(
        line: &str,
        idx: usize,
        first: char,
        in_attribute: bool,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) {
        let end = Self::scan_ident_tail(chars, idx + first.len_utf8());
        let word = &line[idx..end];
        let kind = Self::is_keyword(word).unwrap_or_else(|| {
            if word.chars().next().is_some_and(char::is_uppercase) {
                TokenKind::Type
            } else if in_attribute {
                TokenKind::Identifier
            } else if matches!(chars.peek(), Some(&(_, '('))) {
                TokenKind::Function
            } else if matches!(chars.peek(), Some(&(_, '!'))) {
                TokenKind::Macro
            } else {
                TokenKind::Identifier
            }
        });
        tokens.push(Token::new(kind, idx, end));
    }

    fn tokenize_b_prefix(
        line: &str,
        idx: usize,
        in_attribute: bool,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        match chars.peek().copied() {
            Some((_, '"')) => {
                chars.next();
                return Self::scan_double_string(line.len(), idx, chars, tokens);
            }
            Some((_, '\'')) => {
                chars.next();
                let end = Self::scan_escaped_string(chars, '\'').unwrap_or(line.len());
                tokens.push(Token::new(TokenKind::String, idx, end));
                return None;
            }
            Some((i, 'r')) => {
                if let Some(hashes) = Self::count_raw_string_hashes(&line[i + 1..]) {
                    chars.next();
                    for _ in 0..hashes {
                        chars.next();
                    }
                    chars.next();
                    return Self::finish_raw_string(line, idx, hashes as u8, chars, tokens);
                }
            }
            _ => {}
        }
        Self::tokenize_ident(line, idx, 'b', in_attribute, chars, tokens);
        None
    }

    fn tokenize_r_hash(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        if let Some(hashes) = Self::count_raw_string_hashes(&line[idx + 1..]) {
            for _ in 0..hashes {
                chars.next();
            }
            chars.next();
            Self::finish_raw_string(line, idx, hashes as u8, chars, tokens)
        } else {
            chars.next();
            let end = Self::scan_ident_tail(chars, idx + 2);
            tokens.push(Token::new(TokenKind::Identifier, idx, end));
            None
        }
    }

    fn tokenize_r_prefix(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        match chars.peek() {
            Some(&(_, '"')) => {
                chars.next();
                Self::finish_raw_string(line, idx, 0, chars, tokens)
            }
            Some(&(_, '#')) => Self::tokenize_r_hash(line, idx, chars, tokens),
            _ => {
                let end = Self::scan_ident_tail(chars, idx + 1);
                let kind = Self::is_keyword(&line[idx..end]).unwrap_or(TokenKind::Identifier);
                tokens.push(Token::new(kind, idx, end));
                None
            }
        }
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

    fn scan_number_suffix(chars: &mut CharStream<'_>, end: &mut usize) {
        if let Some(&(i, c)) = chars.peek()
            && c.is_ascii_alphabetic()
        {
            chars.next();
            *end = i + c.len_utf8();
            while let Some(&(j, s)) = chars.peek() {
                if s.is_alphanumeric() {
                    chars.next();
                    *end = j + 1;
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
        Self::scan_number_suffix(chars, &mut end);
        end
    }

    fn tokenize_single_quote(idx: usize, chars: &mut CharStream<'_>, tokens: &mut Vec<Token>) {
        let mut content_len = 0usize;
        let mut end = idx + 1;
        let mut terminated = false;

        while let Some(&(i, c)) = chars.peek() {
            if c == '\'' && content_len > 0 {
                chars.next();
                end = i + c.len_utf8();
                terminated = true;
                break;
            }
            if !c.is_alphanumeric() && c != '_' && c != '\\' {
                break;
            }
            chars.next();
            content_len += 1;
            end = i + c.len_utf8();
        }

        let kind = if terminated {
            TokenKind::String
        } else if matches!(chars.peek(), Some(&(_, ':'))) {
            TokenKind::Label
        } else {
            TokenKind::Lifetime
        };
        tokens.push(Token::new(kind, idx, end));
    }

    fn tokenize_hash(
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
        in_attribute: &mut bool,
    ) {
        match chars.peek() {
            Some(&(_, '[')) => {
                chars.next();
                tokens.push(Token::new(TokenKind::Attribute, idx, idx + 2));
                *in_attribute = true;
            }
            Some(&(_, '!')) => {
                chars.next();
                if matches!(chars.peek(), Some(&(_, '['))) {
                    chars.next();
                    tokens.push(Token::new(TokenKind::Attribute, idx, idx + 3));
                    *in_attribute = true;
                } else {
                    tokens.push(Token::new(TokenKind::Operator, idx, idx + 2));
                }
            }
            _ => {
                tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
            }
        }
    }

    fn tokenize_dollar(idx: usize, chars: &mut CharStream<'_>, tokens: &mut Vec<Token>) {
        if let Some(&(i, c)) = chars.peek()
            && (c.is_alphanumeric() || c == '_')
        {
            chars.next();
            let mut end = i + c.len_utf8();
            while let Some(&(j, s)) = chars.peek() {
                if s.is_alphanumeric() || s == '_' {
                    chars.next();
                    end = j + 1;
                } else {
                    break;
                }
            }
            tokens.push(Token::new(TokenKind::Macro, idx, end));
        } else {
            tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
        }
    }

    fn tokenize_step(
        line: &str,
        idx: usize,
        ch: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
        in_attribute: &mut bool,
    ) -> StepAction {
        match ch {
            '/' => return Self::tokenize_slash(line, idx, chars, tokens),
            'b' => {
                if let Some(next) = Self::tokenize_b_prefix(line, idx, *in_attribute, chars, tokens)
                {
                    return StepAction::Return(next);
                }
            }
            'r' => {
                if let Some(next) = Self::tokenize_r_prefix(line, idx, chars, tokens) {
                    return StepAction::Return(next);
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                Self::tokenize_ident(line, idx, c, *in_attribute, chars, tokens);
            }
            c if c.is_ascii_digit() => {
                let end = Self::scan_number(chars, idx, c);
                tokens.push(Token::new(TokenKind::Number, idx, end));
            }
            '"' => {
                if let Some(next) = Self::scan_double_string(line.len(), idx, chars, tokens) {
                    return StepAction::Return(next);
                }
            }
            '\'' => Self::tokenize_single_quote(idx, chars, tokens),
            ';' | ',' | '.' | ':' | '!' | '?' | '(' | ')' | '[' | ']' | '{' | '}' => {
                tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                if ch == ']' && *in_attribute {
                    *in_attribute = false;
                }
            }
            '+' | '-' | '*' | '%' | '^' | '&' | '|' | '=' | '<' | '>' => {
                tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
            }
            '#' => Self::tokenize_hash(idx, chars, tokens, in_attribute),
            '$' => Self::tokenize_dollar(idx, chars, tokens),
            _ => tokens.push(Token::new(TokenKind::Text, idx, idx + 1)),
        }
        StepAction::Continue
    }
}

impl Tokenizer for RustTokenizer {
    fn name(&self) -> &'static str {
        "Rust"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        let mut tokens = Vec::new();
        let mut chars = line.char_indices().peekable();
        if let Some(next_state) = Self::resume_state(line, state, &mut chars, &mut tokens) {
            return (tokens, next_state);
        }

        let mut in_attribute = false;
        while let Some((idx, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }
            match Self::tokenize_step(line, idx, ch, &mut chars, &mut tokens, &mut in_attribute) {
                StepAction::Continue => {}
                StepAction::EndOfLine => break,
                StepAction::Return(next_state) => return (tokens, next_state),
            }
        }

        (tokens, LineState::Normal)
    }
}

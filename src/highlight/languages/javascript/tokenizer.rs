use super::{CommentKind, JavaScriptTokenizer, LineState, StringKind, Token, TokenKind, Tokenizer};

type CharStream<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

enum StepAction {
    Continue,
    EndOfLine,
    Return(LineState),
}

impl JavaScriptTokenizer {
    fn resume_state(
        line: &str,
        state: LineState,
        chars: &mut CharStream<'_>,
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
            LineState::InString(kind @ (StringKind::Double | StringKind::Single)) => {
                let quote = if kind == StringKind::Double {
                    '"'
                } else {
                    '\''
                };
                let (end_idx, found_end) = Self::scan_string(chars, line.len(), quote);
                if found_end {
                    tokens.push(Token::new(TokenKind::String, 0, end_idx));
                    None
                } else {
                    tokens.push(Token::new(TokenKind::String, 0, line.len()));
                    Some(LineState::InString(kind))
                }
            }
            LineState::InString(StringKind::Backtick) => {
                let next_state = Self::scan_template_literal(line, chars, tokens, 0);
                (next_state != LineState::Normal).then_some(next_state)
            }
            _ => None,
        }
    }

    fn tokenize_slash(
        &self,
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
        can_start_regex: &mut bool,
    ) -> StepAction {
        if matches!(chars.peek(), Some(&(_, '/'))) {
            tokens.push(Token::new(TokenKind::Comment, idx, line.len()));
            return StepAction::EndOfLine;
        }
        if matches!(chars.peek(), Some(&(_, '*'))) {
            return Self::tokenize_block_comment(line, idx, chars, tokens, can_start_regex);
        }
        if self.jsx_mode && !*can_start_regex && line[idx + 1..].starts_with('>') {
            chars.next();
            tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 2));
            return StepAction::Continue;
        }
        if *can_start_regex {
            let (end_idx, found_end) = Self::scan_regex(line, chars);
            if found_end {
                tokens.push(Token::new(TokenKind::String, idx, end_idx));
                *can_start_regex = false;
            } else {
                tokens.push(Token::new(TokenKind::String, idx, line.len()));
            }
            return StepAction::Continue;
        }
        if let Some(&(next_idx, '=')) = chars.peek() {
            chars.next();
            tokens.push(Token::new(TokenKind::Operator, idx, next_idx + 1));
        } else {
            tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
        }
        *can_start_regex = true;
        StepAction::Continue
    }

    fn tokenize_block_comment(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
        can_start_regex: &mut bool,
    ) -> StepAction {
        let is_doc = line[idx..].starts_with("/**");
        chars.next();
        let (end_idx, found_end) = Self::scan_block_comment(chars, line.len());
        let token_kind = if is_doc {
            TokenKind::CommentDoc
        } else {
            TokenKind::CommentBlock
        };

        if found_end {
            tokens.push(Token::new(token_kind, idx, end_idx));
            *can_start_regex = true;
            StepAction::Continue
        } else {
            tokens.push(Token::new(token_kind, idx, line.len()));
            let next_kind = if is_doc {
                CommentKind::Doc
            } else {
                CommentKind::Block
            };
            StepAction::Return(LineState::InComment(next_kind))
        }
    }

    fn tokenize_quoted_string(
        line_len: usize,
        idx: usize,
        quote: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> Option<LineState> {
        let (end_idx, found_end) = Self::scan_string(chars, line_len, quote);
        if found_end {
            tokens.push(Token::new(TokenKind::String, idx, end_idx));
            None
        } else {
            tokens.push(Token::new(TokenKind::String, idx, line_len));
            let kind = if quote == '"' {
                StringKind::Double
            } else {
                StringKind::Single
            };
            Some(LineState::InString(kind))
        }
    }

    fn scan_prefixed_ident(chars: &mut CharStream<'_>, start: usize, allow_dot: bool) -> usize {
        let mut end = start + 1;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_alphanumeric() || c == '_' || (allow_dot && c == '.') {
                chars.next();
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        end
    }

    fn scan_leading_dot_float(chars: &mut CharStream<'_>, start: usize) -> usize {
        chars.next();
        let mut end = start + 2;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii_digit() || c == '_' {
                chars.next();
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        if let Some(&(i, 'e' | 'E')) = chars.peek() {
            chars.next();
            end = i + 1;
            if let Some(&(j, '+' | '-')) = chars.peek() {
                chars.next();
                end = j + 1;
            }
            while let Some(&(k, d)) = chars.peek() {
                if d.is_ascii_digit() || d == '_' {
                    chars.next();
                    end = k + 1;
                } else {
                    break;
                }
            }
        }
        end
    }

    fn tokenize_dot(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> bool {
        if line[idx..].starts_with("...") {
            chars.next();
            chars.next();
            tokens.push(Token::new(TokenKind::Operator, idx, idx + 3));
            return true;
        }
        if chars.peek().is_some_and(|&(_, next)| next.is_ascii_digit()) {
            let end = Self::scan_leading_dot_float(chars, idx);
            tokens.push(Token::new(TokenKind::Number, idx, end));
            return false;
        }
        tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
        true
    }

    fn tokenize_identifier(
        &self,
        line: &str,
        idx: usize,
        first: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> bool {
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
        if let Some(kind) = Self::is_keyword(word, self.typescript_mode) {
            tokens.push(Token::new(kind, idx, end));
            return true;
        }
        let kind = if word.chars().next().is_some_and(char::is_uppercase) {
            TokenKind::Type
        } else if matches!(chars.peek(), Some(&(_, '('))) {
            TokenKind::Function
        } else {
            TokenKind::Identifier
        };
        tokens.push(Token::new(kind, idx, end));
        false
    }

    fn tokenize_equals(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) {
        let mut end = idx + 1;
        if line[idx..].starts_with("===") || line[idx..].starts_with("!==") {
            chars.next();
            chars.next();
            end = idx + 3;
        } else if line[idx..].starts_with("=>") || matches!(chars.peek(), Some(&(_, '='))) {
            chars.next();
            end = idx + 2;
        }
        tokens.push(Token::new(TokenKind::Operator, idx, end));
    }

    fn tokenize_jsx_closing(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> bool {
        let name_start = idx + 2;
        let name_end = name_start + Self::jsx_name_len(&line[name_start..]);
        let gt = name_end + (line[name_end..].len() - line[name_end..].trim_start().len());
        if line[gt..].starts_with('>') {
            tokens.push(Token::new(TokenKind::Punctuation, idx, name_start));
            if name_end > name_start {
                tokens.push(Token::new(TokenKind::Type, name_start, name_end));
            }
            tokens.push(Token::new(TokenKind::Punctuation, gt, gt + 1));
            Self::skip_to(chars, gt + 1);
            false
        } else {
            tokens.push(Token::new(TokenKind::Operator, idx, idx + 1));
            true
        }
    }

    fn tokenize_jsx_opening(
        line: &str,
        idx: usize,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) {
        if line[idx + 1..].starts_with('>') {
            tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 2));
            Self::skip_to(chars, idx + 2);
        } else {
            let name_start = idx + 1;
            let name_end = name_start + Self::jsx_name_len(&line[name_start..]);
            tokens.push(Token::new(TokenKind::Punctuation, idx, name_start));
            tokens.push(Token::new(TokenKind::Type, name_start, name_end));
            Self::skip_to(chars, name_end);
        }
    }

    fn tokenize_lt(
        &self,
        line: &str,
        idx: usize,
        can_start_regex: bool,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) -> bool {
        if self.jsx_mode && line[idx + 1..].starts_with('/') {
            return Self::tokenize_jsx_closing(line, idx, chars, tokens);
        }
        if self.jsx_mode
            && can_start_regex
            && line[idx + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '>')
        {
            Self::tokenize_jsx_opening(line, idx, chars, tokens);
            return false;
        }
        Self::tokenize_compound_operator(idx, '<', chars, tokens);
        true
    }

    fn tokenize_compound_operator(
        idx: usize,
        ch: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
    ) {
        let end = if chars
            .peek()
            .is_some_and(|&(_, next)| next == '=' || next == ch)
        {
            chars.next();
            idx + 2
        } else {
            idx + 1
        };
        tokens.push(Token::new(TokenKind::Operator, idx, end));
    }

    fn tokenize_step(
        &self,
        line: &str,
        idx: usize,
        ch: char,
        chars: &mut CharStream<'_>,
        tokens: &mut Vec<Token>,
        can_start_regex: &mut bool,
    ) -> StepAction {
        match ch {
            '/' => return self.tokenize_slash(line, idx, chars, tokens, can_start_regex),
            '\'' | '"' => {
                if let Some(next) = Self::tokenize_quoted_string(line.len(), idx, ch, chars, tokens)
                {
                    return StepAction::Return(next);
                }
                *can_start_regex = false;
            }
            '`' => {
                let next_state = Self::scan_template_literal(line, chars, tokens, idx);
                *can_start_regex = false;
                if next_state != LineState::Normal {
                    return StepAction::Return(next_state);
                }
            }
            '@' => {
                let end = Self::scan_prefixed_ident(chars, idx, true);
                tokens.push(Token::new(TokenKind::Attribute, idx, end));
                *can_start_regex = false;
            }
            '#' => {
                let end = Self::scan_prefixed_ident(chars, idx, false);
                tokens.push(Token::new(TokenKind::Identifier, idx, end));
                *can_start_regex = false;
            }
            c if c.is_ascii_digit() => {
                let end = Self::scan_number(chars, idx, c);
                tokens.push(Token::new(TokenKind::Number, idx, end));
                *can_start_regex = false;
            }
            '.' => *can_start_regex = Self::tokenize_dot(line, idx, chars, tokens),
            c if c.is_alphabetic() || c == '_' => {
                *can_start_regex = self.tokenize_identifier(line, idx, c, chars, tokens);
            }
            '(' | '[' | '{' | ',' | ';' | ':' => {
                tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                *can_start_regex = true;
            }
            ')' | ']' | '}' => {
                tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                *can_start_regex = false;
            }
            '?' => {
                let end = if line[idx..].starts_with("??") || line[idx..].starts_with("?.") {
                    chars.next();
                    idx + 2
                } else {
                    idx + 1
                };
                tokens.push(Token::new(TokenKind::Operator, idx, end));
                *can_start_regex = true;
            }
            '=' => {
                Self::tokenize_equals(line, idx, chars, tokens);
                *can_start_regex = true;
            }
            '<' => *can_start_regex = self.tokenize_lt(line, idx, *can_start_regex, chars, tokens),
            '+' | '-' | '*' | '%' | '!' | '>' | '&' | '|' | '^' | '~' => {
                Self::tokenize_compound_operator(idx, ch, chars, tokens);
                *can_start_regex = true;
            }
            _ => {
                tokens.push(Token::new(TokenKind::Text, idx, idx + 1));
                *can_start_regex = false;
            }
        }
        StepAction::Continue
    }
}

impl Tokenizer for JavaScriptTokenizer {
    fn name(&self) -> &'static str {
        match (self.typescript_mode, self.jsx_mode) {
            (true, false) => "TypeScript",
            (false, false) => "JavaScript",
            (true, true) => "TSX",
            (false, true) => "JSX",
        }
    }

    fn extensions(&self) -> &'static [&'static str] {
        match (self.typescript_mode, self.jsx_mode) {
            (true, false) => &["ts", "mts", "cts"],
            (false, false) => &["js", "mjs", "cjs"],
            (true, true) => &["tsx"],
            (false, true) => &["jsx"],
        }
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        let mut tokens = Vec::new();
        let mut chars = line.char_indices().peekable();
        if let Some(next_state) = Self::resume_state(line, state, &mut chars, &mut tokens) {
            return (tokens, next_state);
        }

        let mut can_start_regex = tokens.is_empty();

        while let Some((idx, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }
            match self.tokenize_step(line, idx, ch, &mut chars, &mut tokens, &mut can_start_regex) {
                StepAction::Continue => {}
                StepAction::EndOfLine => break,
                StepAction::Return(next_state) => return (tokens, next_state),
            }
        }

        (tokens, LineState::Normal)
    }
}

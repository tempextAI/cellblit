use super::{JavaScriptTokenizer, LineState, StringKind, Token, TokenKind};

impl JavaScriptTokenizer {
    /// Plain JavaScript, registered as `JavaScript` for the `js`, `mjs`, and
    /// `cjs` extensions.
    #[must_use]
    pub fn javascript() -> Self {
        Self {
            typescript_mode: false,
            jsx_mode: false,
        }
    }

    /// TypeScript without JSX tags, registered as `TypeScript` for the `ts`,
    /// `mts`, and `cts` extensions. It adds the TypeScript type and modifier
    /// keywords, such as `interface` and `readonly`.
    #[must_use]
    pub fn typescript() -> Self {
        Self {
            typescript_mode: true,
            jsx_mode: false,
        }
    }

    /// JavaScript with JSX tags, for `.jsx` files.
    #[must_use]
    pub fn jsx() -> Self {
        Self {
            typescript_mode: false,
            jsx_mode: true,
        }
    }

    /// TypeScript with JSX tags, for `.tsx` files. Plain `.ts` stays on
    /// [`Self::typescript`] so that `<T>value` type assertions are not read as
    /// tags.
    #[must_use]
    pub fn tsx() -> Self {
        Self {
            typescript_mode: true,
            jsx_mode: true,
        }
    }

    /// Byte length of a JSX tag name at the start of `rest`.
    pub(super) fn jsx_name_len(rest: &str) -> usize {
        rest.char_indices()
            .find(|&(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '-' | '.' | ':')))
            .map_or(rest.len(), |(i, _)| i)
    }

    /// Skip `chars` up to byte offset `end`.
    pub(super) fn skip_to(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>, end: usize) {
        while let Some(&(i, _)) = chars.peek() {
            if i >= end {
                break;
            }
            chars.next();
        }
    }

    pub(super) fn is_typescript_keyword(word: &str) -> Option<TokenKind> {
        match word {
            "interface" | "type" | "enum" | "namespace" | "module" | "keyof" | "infer"
            | "never" | "unknown" | "any" => Some(TokenKind::KeywordType),
            "declare" | "readonly" | "abstract" | "private" | "protected" | "public" | "static"
            | "override" => Some(TokenKind::KeywordModifier),
            "implements" | "is" => Some(TokenKind::Keyword),
            _ => None,
        }
    }

    pub(super) fn is_keyword(word: &str, typescript: bool) -> Option<TokenKind> {
        let kind = match word {
            // Control flow
            "if" | "else" | "switch" | "case" | "default" | "for" | "while" | "do" | "break"
            | "continue" | "return" | "throw" | "try" | "catch" | "finally" => {
                Some(TokenKind::KeywordControl)
            }

            // Definitions
            "function" | "var" | "let" | "const" | "class" | "extends" | "import" | "export"
            | "from" | "as" | "this" | "super" => Some(TokenKind::Keyword),

            // Operator keywords
            "typeof" | "instanceof" | "in" | "of" | "new" | "delete" | "void" => {
                Some(TokenKind::Keyword)
            }

            // Modifiers
            "async" | "await" => Some(TokenKind::KeywordModifier),

            // Values
            "true" | "false" => Some(TokenKind::Boolean),
            "null" | "undefined" | "NaN" | "Infinity" => Some(TokenKind::Constant),

            _ => None,
        };

        if kind.is_some() {
            return kind;
        }

        if typescript {
            return Self::is_typescript_keyword(word);
        }

        None
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    pub(super) fn scan_block_comment(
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
    pub(super) fn scan_string(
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
                return (idx + ch.len_utf8(), true);
            }
        }

        (line_len, false)
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    pub(super) fn scan_regex(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    ) -> (usize, bool) {
        let mut escaped = false;
        let mut in_class = false;

        while let Some((idx, ch)) = chars.next() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '[' {
                in_class = true;
                continue;
            }
            if ch == ']' && in_class {
                in_class = false;
                continue;
            }
            if ch == '/' && !in_class {
                let mut end_idx = idx + ch.len_utf8();
                while let Some(&(flag_idx, flag)) = chars.peek() {
                    if flag.is_ascii_alphabetic() {
                        chars.next();
                        end_idx = flag_idx + 1;
                    } else {
                        break;
                    }
                }
                return (end_idx, true);
            }
        }

        (line.len(), false)
    }

    pub(super) fn scan_number(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        start: usize,
        first: char,
    ) -> usize {
        let mut end = start + first.len_utf8();
        let mut base = 10u8;

        if first == '0' {
            if let Some(&(_, prefix)) = chars.peek() {
                match prefix {
                    'x' | 'X' => {
                        chars.next();
                        end += 1;
                        base = 16;
                    }
                    'b' | 'B' => {
                        chars.next();
                        end += 1;
                        base = 2;
                    }
                    'o' | 'O' => {
                        chars.next();
                        end += 1;
                        base = 8;
                    }
                    _ => {}
                }
            }
        }

        let is_valid_digit = |ch: char, base: u8| match base {
            2 => ch == '0' || ch == '1',
            8 => ch.is_digit(8),
            16 => ch.is_ascii_hexdigit(),
            _ => ch.is_ascii_digit(),
        };

        while let Some(&(i, c)) = chars.peek() {
            if c == '_' || is_valid_digit(c, base) || (base == 10 && c == '.') {
                if c == '.' {
                    let mut temp = chars.clone();
                    temp.next();
                    if let Some((_, next_c)) = temp.peek() {
                        if *next_c == '.' {
                            break;
                        }
                    }
                }
                chars.next();
                end = i + c.len_utf8();
            } else {
                break;
            }
        }

        if base == 10 {
            if let Some(&(i, c)) = chars.peek() {
                if c == 'e' || c == 'E' {
                    chars.next();
                    end = i + c.len_utf8();
                    if let Some(&(j, sign)) = chars.peek() {
                        if sign == '+' || sign == '-' {
                            chars.next();
                            end = j + 1;
                        }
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
            }
        }

        if let Some(&(i, suffix)) = chars.peek() {
            if suffix == 'n' {
                chars.next();
                end = i + 1;
            }
        }

        end
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    pub(super) fn scan_interpolation(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        tokens: &mut Vec<Token>,
        expr_start: usize,
    ) -> Option<usize> {
        let mut depth = 1usize;
        let mut in_string: Option<char> = None;
        let mut escaped = false;
        let mut in_regex = false;
        let mut in_class = false;

        while let Some((idx, ch)) = chars.next() {
            if let Some(quote) = in_string {
                if escaped {
                    escaped = false;
                    continue;
                }
                if ch == '\\' {
                    escaped = true;
                    continue;
                }
                if ch == quote {
                    in_string = None;
                }
                continue;
            }

            if in_regex {
                if escaped {
                    escaped = false;
                    continue;
                }
                if ch == '\\' {
                    escaped = true;
                    continue;
                }
                if ch == '[' {
                    in_class = true;
                    continue;
                }
                if ch == ']' && in_class {
                    in_class = false;
                    continue;
                }
                if ch == '/' && !in_class {
                    in_regex = false;
                }
                continue;
            }

            match ch {
                '\'' | '"' | '`' => {
                    in_string = Some(ch);
                }
                '/' => {
                    if let Some(&(_, '/')) = chars.peek() {
                        if expr_start < idx {
                            tokens.push(Token::new(TokenKind::Text, expr_start, idx));
                        }
                        return None;
                    }
                    if let Some(&(_, '*')) = chars.peek() {
                        chars.next();
                        let (_end_idx, found_end) = Self::scan_block_comment(chars, line.len());
                        if !found_end {
                            if expr_start < line.len() {
                                tokens.push(Token::new(TokenKind::Text, expr_start, line.len()));
                            }
                            return None;
                        }
                    } else {
                        in_regex = true;
                    }
                }
                '{' => {
                    depth = depth.saturating_add(1);
                }
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        if expr_start < idx {
                            tokens.push(Token::new(TokenKind::Text, expr_start, idx));
                        }
                        tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 1));
                        return Some(idx + 1);
                    }
                }
                _ => {}
            }
        }

        if expr_start < line.len() {
            tokens.push(Token::new(TokenKind::Text, expr_start, line.len()));
        }

        None
    }

    // Peekable scanning is easier to read with while-let loops.
    #[allow(clippy::while_let_on_iterator)]
    pub(super) fn scan_template_literal(
        line: &str,
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        tokens: &mut Vec<Token>,
        mut segment_start: usize,
    ) -> LineState {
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
            if ch == '`' {
                tokens.push(Token::new(TokenKind::String, segment_start, idx + 1));
                return LineState::Normal;
            }
            if ch == '$' {
                if let Some(&(_, '{')) = chars.peek() {
                    if segment_start < idx {
                        tokens.push(Token::new(TokenKind::String, segment_start, idx));
                    }
                    chars.next();
                    tokens.push(Token::new(TokenKind::Punctuation, idx, idx + 2));
                    if let Some(end_idx) = Self::scan_interpolation(line, chars, tokens, idx + 2) {
                        segment_start = end_idx;
                        continue;
                    }
                    return LineState::InString(StringKind::Backtick);
                }
            }
        }

        tokens.push(Token::new(TokenKind::String, segment_start, line.len()));
        LineState::InString(StringKind::Backtick)
    }
}

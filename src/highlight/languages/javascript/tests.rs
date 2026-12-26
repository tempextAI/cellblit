use super::*;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_js_keywords() {
        let tokenizer = JavaScriptTokenizer::javascript();
        let (tokens, _) =
            tokenizer.tokenize_line("if else return function const class", LineState::Normal);

        assert_eq!(tokens.len(), 6);
        assert_eq!(tokens[0].kind, TokenKind::KeywordControl);
        assert_eq!(tokens[1].kind, TokenKind::KeywordControl);
        assert_eq!(tokens[2].kind, TokenKind::KeywordControl);
        assert_eq!(tokens[3].kind, TokenKind::Keyword);
        assert_eq!(tokens[4].kind, TokenKind::Keyword);
        assert_eq!(tokens[5].kind, TokenKind::Keyword);
    }

    #[test]
    fn test_js_strings() {
        let tokenizer = JavaScriptTokenizer::javascript();
        let (tokens, _) = tokenizer.tokenize_line("'a' \"b\"", LineState::Normal);

        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].kind, TokenKind::String);
        assert_eq!(tokens[1].kind, TokenKind::String);
    }

    #[test]
    fn test_js_template_literals() {
        let tokenizer = JavaScriptTokenizer::javascript();
        let line = "`hi ${name}`";
        let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

        assert_eq!(state, LineState::Normal);

        let strings: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::String)
            .collect();
        assert_eq!(strings.len(), 2);

        let punct: Vec<_> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Punctuation)
            .collect();
        assert_eq!(punct.len(), 2);
        assert_eq!(&line[punct[0].range()], "${");
        assert_eq!(&line[punct[1].range()], "}");
    }

    #[test]
    fn test_js_regex() {
        let tokenizer = JavaScriptTokenizer::javascript();
        let line = "const r = /ab+c/i;";
        let (tokens, _) = tokenizer.tokenize_line(line, LineState::Normal);

        let regex = tokens
            .iter()
            .find(|token| token.kind == TokenKind::String)
            .expect("regex token");
        assert_eq!(&line[regex.range()], "/ab+c/i");
    }

    #[test]
    fn test_ts_keywords() {
        let tokenizer = JavaScriptTokenizer::typescript();
        let (tokens, _) = tokenizer.tokenize_line("interface readonly public", LineState::Normal);

        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].kind, TokenKind::KeywordType);
        assert_eq!(tokens[1].kind, TokenKind::KeywordModifier);
        assert_eq!(tokens[2].kind, TokenKind::KeywordModifier);
    }

    #[test]
    fn test_js_comments() {
        let tokenizer = JavaScriptTokenizer::javascript();
        let (tokens, _) = tokenizer.tokenize_line("x = 1 // comment", LineState::Normal);

        assert_eq!(tokens.last().unwrap().kind, TokenKind::Comment);
    }
}

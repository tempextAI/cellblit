//! Behaviour tests for `tokens_to_highlights` and `line_start_offsets`.
//!
//! Upstream `CodeRenderable` hands `onHighlight` a list of `SimpleHighlight`
//! values: `[start, end, group, meta?]`, where `start..end` indexes the whole
//! content and `group` is a scope name such as `keyword`. These tests check
//! that the per-line tokens a `CodeView` holds turn into the same shape:
//! ranges into the whole content (byte offsets here; upstream counts UTF-16
//! code units), groups from `TokenKind::scope_name`, and no metadata.

use cellblit::highlight::languages::rust::RustTokenizer;
use cellblit::highlight::{LineState, Token, TokenKind, Tokenizer};
use cellblit::retained::{SimpleHighlight, line_start_offsets, tokens_to_highlights};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Per-line tokens for `content`, built the way `CodeView::highlight` builds
/// them: one `tokenize_line` call per `str::lines` line, carrying the state.
fn per_line_tokens(content: &str) -> Vec<Vec<Token>> {
    let tokenizer = RustTokenizer;
    let mut state = LineState::default();
    content
        .lines()
        .map(|line| {
            let (tokens, next) = tokenizer.tokenize_line(line, state);
            state = next;
            tokens
        })
        .collect()
}

/// Highlights for `content` through the public functions under test.
fn highlights_for(content: &str) -> Vec<SimpleHighlight> {
    let tokens = per_line_tokens(content);
    let starts = line_start_offsets(content);
    tokens_to_highlights(&tokens, &starts)
}

/// Fail with `message` unless `condition` holds.
fn check(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

/// The highlight whose text in `content` equals `text`.
fn find<'a>(
    content: &str,
    highlights: &'a [SimpleHighlight],
    text: &str,
) -> Option<&'a SimpleHighlight> {
    highlights
        .iter()
        .find(|h| content.get(h.start..h.end) == Some(text))
}

#[test]
fn multi_line_highlights_slice_the_whole_content_to_each_token_and_carry_its_scope_name()
-> TestResult {
    let content = "fn main() {\n    let total = 42;\n    total\n}\n";
    let tokens = per_line_tokens(content);
    let highlights = highlights_for(content);

    let flat: Vec<(&str, &Token)> = content
        .lines()
        .zip(&tokens)
        .flat_map(|(line, line_tokens)| {
            line_tokens
                .iter()
                .filter(|t| t.kind != TokenKind::Text)
                .map(move |t| (line, t))
        })
        .collect();
    check(
        highlights
            .iter()
            .all(|h| h.group != TokenKind::Text.scope_name()),
        "plain text gives no highlight, as upstream's captures do not",
    )?;
    check(
        highlights.len() == flat.len(),
        "one highlight per non-text token, in order",
    )?;
    check(!highlights.is_empty(), "a Rust snippet has tokens")?;

    for (highlight, (line, token)) in highlights.iter().zip(&flat) {
        let whole = content
            .get(highlight.start..highlight.end)
            .ok_or("highlight range is not a valid slice of the content")?;
        let local = line
            .get(token.start..token.end)
            .ok_or("token range is not a valid slice of its line")?;
        check(whole == local, "content[start..end] is the token text")?;
        check(
            highlight.group == token.kind.scope_name(),
            "group is the token kind's scope name",
        )?;
        check(
            highlight.meta.is_none(),
            "tokenizer highlights carry no meta",
        )?;
    }

    let number = find(content, &highlights, "42").ok_or("no highlight over `42`")?;
    check(
        number.group == TokenKind::Number.scope_name(),
        "`42` is grouped as constant.numeric",
    )?;
    let fn_keyword = find(content, &highlights, "fn").ok_or("no highlight over `fn`")?;
    check(fn_keyword.start == 0, "`fn` starts the content")?;
    check(
        fn_keyword.group.starts_with("keyword"),
        "`fn` is grouped under keyword",
    )?;
    Ok(())
}

#[test]
fn multi_byte_characters_before_a_token_shift_its_offsets_by_bytes_not_characters() -> TestResult {
    let content = "// héllo wörld\nlet s = \"日本\"; let n = 7;\n";
    let highlights = highlights_for(content);

    let seven = find(content, &highlights, "7").ok_or("no highlight over `7`")?;
    let byte_start = content.find('7').ok_or("content has no `7`")?;
    let char_start = content
        .char_indices()
        .position(|(_, c)| c == '7')
        .ok_or("content has no `7`")?;
    check(seven.start == byte_start, "start is the byte offset of `7`")?;
    check(seven.end == byte_start + 1, "end is one byte past `7`")?;
    check(
        seven.start != char_start,
        "the offset is not a character count",
    )?;
    Ok(())
}

#[test]
fn empty_input_gives_no_highlights() -> TestResult {
    check(
        line_start_offsets("").is_empty(),
        "empty content has no lines",
    )?;
    check(
        highlights_for("").is_empty(),
        "empty content has no highlights",
    )?;
    check(
        tokens_to_highlights(&[], &[]).is_empty(),
        "no tokens give no highlights",
    )?;
    Ok(())
}

#[test]
fn tokens_on_the_second_and_later_lines_are_offset_by_their_line_starts() -> TestResult {
    let content = "let a = 1;\nlet b = 2;\nlet c = 3;\n";
    check(
        line_start_offsets(content) == vec![0, 11, 22],
        "line starts follow each newline",
    )?;
    let highlights = highlights_for(content);
    let two = find(content, &highlights, "2").ok_or("no highlight over `2`")?;
    let three = find(content, &highlights, "3").ok_or("no highlight over `3`")?;
    check(two.start == 19 && two.end == 20, "`2` sits at 11 + 8")?;
    check(three.start == 30 && three.end == 31, "`3` sits at 22 + 8")?;

    let crlf = "let a = 1;\r\nlet b = 2;\r\n";
    check(
        line_start_offsets(crlf) == vec![0, 12],
        "a CRLF line ending counts both bytes",
    )?;
    let crlf_highlights = highlights_for(crlf);
    let crlf_two =
        find(crlf, &crlf_highlights, "2").ok_or("no highlight over `2` in CRLF content")?;
    check(crlf_two.start == 20, "`2` sits at 12 + 8 after a CRLF line")?;

    let tokens = vec![
        vec![Token::new(TokenKind::Keyword, 0, 3)],
        vec![
            Token::new(TokenKind::Text, 0, 4),
            Token::new(TokenKind::Number, 4, 5),
        ],
    ];
    let mapped = tokens_to_highlights(&tokens, &[0, 10]);
    check(
        mapped
            == vec![
                SimpleHighlight::new(0, 3, TokenKind::Keyword.scope_name()),
                SimpleHighlight::new(14, 15, TokenKind::Number.scope_name()),
            ],
        "the second line's token moves by its line start and plain text gives none",
    )?;
    Ok(())
}

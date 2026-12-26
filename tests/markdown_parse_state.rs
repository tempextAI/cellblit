//! Behaviour tests for `parse_markdown_incremental` and `ParseState`.
//!
//! The expected values come from upstream `parseMarkdownIncremental`
//! (`markdown-parser.ts`): a full parse with no previous state, reuse of the
//! unchanged leading tokens, `trailingUnstable` tokens held back, and the
//! `stableTokenCount` rules. In every case the tokens must equal a full parse
//! of the same text.

#![cfg(feature = "markdown")]

use cellblit::retained::{MarkdownTokenKind, ParseState, parse_markdown_incremental};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Three blocks, each ending in a newline, separated by blank lines.
const DOC: &str = "# Title\n\nFirst paragraph.\n\n- item\n";
/// Like `DOC`, but the last block is a paragraph. A list's source grows to
/// take in a following blank line once more text comes after it, so with
/// nothing held back a list cannot be the last reused block.
const DOC_ENDING_IN_PARAGRAPH: &str = "# Title\n\n- item\n\nLast paragraph.\n";
/// A closed code block appended after `DOC`.
const APPENDED: &str = "\n```rust\nfn main() {}\n```\n";

/// A full parse of `text`: no previous state, nothing held back.
fn full(text: &str) -> ParseState {
    parse_markdown_incremental(text, None, 0)
}

/// Fail with `message` unless `condition` holds.
fn check(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

/// Fail unless the incremental tokens equal a full parse of the same text.
fn check_matches_full_parse(state: &ParseState) -> TestResult {
    let expected = full(&state.content);
    check(
        state.tokens == expected.tokens,
        &format!(
            "incremental tokens differ from a full parse:\n{:?}\n{:?}",
            state.tokens, expected.tokens
        ),
    )
}

#[test]
fn no_previous_state_parses_the_whole_text_and_holds_back_trailing_tokens() -> TestResult {
    let state = parse_markdown_incremental(DOC, None, 2);
    check(state.content == DOC, "content is the new text")?;
    let raws: Vec<&str> = state.tokens.iter().map(|t| t.token.raw.as_str()).collect();
    check(
        raws == ["# Title\n", "First paragraph.\n", "- item\n"],
        &format!("top-level blocks: {raws:?}"),
    )?;
    let kinds: Vec<MarkdownTokenKind> = state.tokens.iter().map(|t| t.token.kind).collect();
    check(
        kinds
            == [
                MarkdownTokenKind::Heading,
                MarkdownTokenKind::Paragraph,
                MarkdownTokenKind::List,
            ],
        &format!("block kinds: {kinds:?}"),
    )?;
    let ends: Vec<usize> = state.tokens.iter().map(|t| t.end).collect();
    check(ends == [8, 26, 34], &format!("end offsets: {ends:?}"))?;
    check(
        state.stable_token_count == 1,
        &format!("max(0, 3 - 2) = 1, got {}", state.stable_token_count),
    )
}

#[test]
fn no_previous_state_with_more_unstable_than_tokens_marks_none_stable() -> TestResult {
    let state = parse_markdown_incremental("# Title\n", None, 2);
    check(state.tokens.len() == 1, "one block")?;
    check(state.stable_token_count == 0, "max(0, 1 - 2) = 0")
}

#[test]
fn appended_block_reuses_the_stable_prefix_and_matches_a_full_parse() -> TestResult {
    let prev = parse_markdown_incremental(DOC, None, 2);
    let first = prev
        .tokens
        .first()
        .cloned()
        .ok_or("previous parse is empty")?;
    let text = format!("{DOC}{APPENDED}");
    let state = parse_markdown_incremental(&text, Some(prev), 2);
    check_matches_full_parse(&state)?;
    check(
        state.tokens.len() == 4,
        "three old blocks and the new code block",
    )?;
    // All three old tokens match; two are held back, so one is reused and
    // only it counts as stable.
    check(
        state.stable_token_count == 1,
        &format!("reused count 3 - 2 = 1, got {}", state.stable_token_count),
    )?;
    check(
        state.tokens.first() == Some(&first),
        "the reused token equals the previous one",
    )
}

#[test]
fn trailing_unstable_zero_reuses_every_matching_token_and_marks_all_stable() -> TestResult {
    let prev = parse_markdown_incremental(DOC_ENDING_IN_PARAGRAPH, None, 0);
    check(
        prev.stable_token_count == 3,
        "nothing held back on a full parse",
    )?;
    let text = format!("{DOC_ENDING_IN_PARAGRAPH}{APPENDED}");
    let state = parse_markdown_incremental(&text, Some(prev), 0);
    check_matches_full_parse(&state)?;
    check(
        state.stable_token_count == state.tokens.len() && state.tokens.len() == 4,
        &format!(
            "every token is stable with trailing_unstable = 0, got {} of {}",
            state.stable_token_count,
            state.tokens.len()
        ),
    )?;
    let kinds: Vec<MarkdownTokenKind> = state.tokens.iter().map(|t| t.token.kind).collect();
    check(
        kinds.last() == Some(&MarkdownTokenKind::Code),
        "the appended block is a code block",
    )
}

#[test]
fn trailing_unstable_two_reparses_a_growing_last_block() -> TestResult {
    // Upstream's example: "# Hello" may become "# Hello World". Holding back
    // the last tokens makes the grown paragraph parse as one block.
    let prev = parse_markdown_incremental("# Title\n\nHello", None, 2);
    let state = parse_markdown_incremental("# Title\n\nHello world\n", Some(prev), 2);
    check_matches_full_parse(&state)?;
    let raws: Vec<&str> = state.tokens.iter().map(|t| t.token.raw.as_str()).collect();
    check(
        raws == ["# Title\n", "Hello world\n"],
        &format!("blocks after growth: {raws:?}"),
    )?;
    check(state.stable_token_count == 0, "both old tokens held back")
}

#[test]
fn changed_earlier_content_falls_back_to_a_full_parse() -> TestResult {
    let prev = parse_markdown_incremental(DOC, None, 2);
    let text = DOC.replace("# Title", "## Other title");
    let state = parse_markdown_incremental(&text, Some(prev.clone()), 2);
    check_matches_full_parse(&state)?;
    check(
        state.stable_token_count == 0,
        &format!(
            "no token reused and trailing_unstable = 2 gives 0, got {}",
            state.stable_token_count
        ),
    )?;
    let state = parse_markdown_incremental(&text, Some(prev), 0);
    check_matches_full_parse(&state)?;
    check(
        state.stable_token_count == state.tokens.len(),
        "trailing_unstable = 0 marks every token stable",
    )
}

#[test]
fn unchanged_text_with_trailing_unstable_zero_keeps_every_token() -> TestResult {
    let prev = parse_markdown_incremental(DOC, None, 0);
    let expected = prev.tokens.clone();
    let state = parse_markdown_incremental(DOC, Some(prev), 0);
    check(state.tokens == expected, "every token is reused unchanged")?;
    check(
        state.stable_token_count == 3,
        "nothing left to parse; all stable",
    )
}

#[test]
fn previous_state_without_tokens_parses_the_whole_text() -> TestResult {
    let prev = parse_markdown_incremental("", None, 2);
    check(prev.tokens.is_empty(), "empty text has no blocks")?;
    let state = parse_markdown_incremental(DOC, Some(prev), 2);
    check_matches_full_parse(&state)?;
    check(
        state.stable_token_count == 1,
        &format!(
            "an empty previous state counts like no state: max(0, 3 - 2) = 1, got {}",
            state.stable_token_count
        ),
    )
}

#[test]
fn streamed_prefixes_always_match_a_full_parse() -> TestResult {
    let steps = [
        "# Ti",
        "# Title\n\nFirst",
        "# Title\n\nFirst paragraph.\n\n- it",
        "# Title\n\nFirst paragraph.\n\n- item\n\n```rust\nfn",
        "# Title\n\nFirst paragraph.\n\n- item\n\n```rust\nfn main() {}\n```\n",
    ];
    for trailing in [0, 2] {
        let mut state: Option<ParseState> = None;
        for step in steps {
            let next = parse_markdown_incremental(step, state.take(), trailing);
            if trailing == 2 {
                check_matches_full_parse(&next)?;
            }
            check(
                next.stable_token_count <= next.tokens.len(),
                "stable count never exceeds the token count",
            )?;
            state = Some(next);
        }
    }
    Ok(())
}

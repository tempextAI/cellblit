//! Behaviour tests for `MarkdownRenderable::block_states` and
//! `stable_block_count`.
//!
//! The expected values come from upstream `MarkdownRenderable`: one
//! `BlockState` per top-level block in source order, `marginTop` from
//! `shouldAddTopLevelMargin`, `tracksInterBlockMargin` and
//! `canUpdateInPlace` true for a block the widget draws itself, and a stable
//! block count that holds back the last two blocks while streaming
//! (`trailingUnstable = 2`) and none once the document is finished.

#![cfg(feature = "markdown")]

use cellblit::retained::{
    BlockState, MarkdownOptions, MarkdownRenderable, MarkdownTokenKind,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A heading, a paragraph and a code block, separated by blank lines.
const DOC: &str = "# Title\n\nFirst paragraph.\n\n```rust\nfn main() {}\n```\n";
/// A paragraph appended after `DOC`.
const APPENDED: &str = "\nLast paragraph.\n";

/// Fail with `message` unless `condition` holds.
fn check(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn renderable(content: &str, streaming: bool) -> MarkdownRenderable {
    MarkdownRenderable::new(
        "doc",
        MarkdownOptions {
            content: content.to_owned(),
            streaming,
            ..MarkdownOptions::default()
        },
    )
}

#[test]
fn three_blocks_in_source_order_with_raw_text_and_kind() -> TestResult {
    let markdown = renderable(DOC, false);
    let states = markdown.block_states();
    check(states.len() == 3, &format!("block count: {}", states.len()))?;
    let raws: Vec<&str> = states.iter().map(BlockState::raw).collect();
    check(
        raws == [
            "# Title\n",
            "First paragraph.\n",
            "```rust\nfn main() {}\n```",
        ],
        &format!("raw text: {raws:?}"),
    )?;
    let kinds: Vec<MarkdownTokenKind> = states.iter().map(|state| state.token().kind).collect();
    check(
        kinds
            == [
                MarkdownTokenKind::Heading,
                MarkdownTokenKind::Paragraph,
                MarkdownTokenKind::Code,
            ],
        &format!("kinds: {kinds:?}"),
    )?;
    check(
        states.iter().all(|state| state.raw() == state.token().raw),
        "raw() is the token's raw text",
    )
}

#[test]
fn margins_follow_the_upstream_top_level_rule() -> TestResult {
    let markdown = renderable(DOC, false);
    let margins: Vec<u32> = markdown
        .block_states()
        .iter()
        .map(BlockState::margin_top)
        .collect();
    check(
        margins == [0, 1, 1],
        &format!("heading doc margins: {margins:?}"),
    )?;

    let paragraphs = renderable("One.\n\nTwo.\n", false);
    let margins: Vec<u32> = paragraphs
        .block_states()
        .iter()
        .map(BlockState::margin_top)
        .collect();
    check(
        margins == [0, 1],
        &format!("paragraph margins: {margins:?}"),
    )?;

    let html = renderable("One.\n<div>x</div>\n", false);
    let margins: Vec<u32> = html
        .block_states()
        .iter()
        .map(BlockState::margin_top)
        .collect();
    check(
        margins == [0, 0],
        &format!("paragraph then html margins: {margins:?}"),
    )
}

#[test]
fn blocks_drawn_by_the_widget_track_margins_and_update_in_place() -> TestResult {
    let markdown = renderable(DOC, false);
    let states = markdown.block_states();
    check(states.len() == 3, &format!("block count: {}", states.len()))?;
    check(
        states.iter().all(|state| state.hosted().is_none()),
        "no hook, so no hosted child",
    )?;
    check(
        states
            .iter()
            .all(|state| state.tracks_inter_block_margin() && state.can_update_in_place()),
        "a block the widget draws tracks margins and updates in place",
    )
}

#[test]
fn streaming_holds_back_the_last_two_blocks() -> TestResult {
    let streaming = renderable(DOC, true);
    check(
        streaming.stable_block_count() == 1,
        &format!("streaming: {}", streaming.stable_block_count()),
    )?;
    let finished = renderable(DOC, false);
    check(
        finished.stable_block_count() == 3,
        &format!("finished: {}", finished.stable_block_count()),
    )?;
    let one_block = renderable("# Title\n", true);
    check(
        one_block.stable_block_count() == 0,
        &format!("one streaming block: {}", one_block.stable_block_count()),
    )
}

#[test]
fn stable_count_follows_set_streaming() -> TestResult {
    let mut markdown = renderable(DOC, true);
    check(
        markdown.stable_block_count() == 1,
        &format!("streaming: {}", markdown.stable_block_count()),
    )?;
    markdown.set_streaming(false);
    check(
        markdown.stable_block_count() == 3,
        &format!("after streaming ends: {}", markdown.stable_block_count()),
    )
}

#[test]
fn appended_block_keeps_earlier_raw_text() -> TestResult {
    let mut markdown = renderable(DOC, false);
    markdown.set_content(format!("{DOC}{APPENDED}"));
    let states = markdown.block_states();
    check(states.len() == 4, &format!("block count: {}", states.len()))?;
    let raws: Vec<&str> = states.iter().map(BlockState::raw).collect();
    check(
        raws == [
            "# Title\n",
            "First paragraph.\n",
            "```rust\nfn main() {}\n```",
            "Last paragraph.\n",
        ],
        &format!("raw text after append: {raws:?}"),
    )?;
    check(
        markdown.stable_block_count() == 4,
        &format!("finished count: {}", markdown.stable_block_count()),
    )
}

#[test]
fn empty_document_has_no_blocks() -> TestResult {
    let markdown = renderable("", true);
    check(markdown.block_states().is_empty(), "no block states")?;
    check(
        markdown.stable_block_count() == 0,
        &format!("stable count: {}", markdown.stable_block_count()),
    )
}

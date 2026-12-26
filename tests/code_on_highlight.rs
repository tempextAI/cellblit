//! Behaviour tests for the `onHighlight` callback on `CodeRenderable`.
//!
//! Upstream `CodeRenderable` (`renderables/Code.ts`, `startHighlight`) runs
//! `onHighlight` once per highlight pass with the highlights and a context of
//! `{content, filetype, syntaxStyle}`. A returned list replaces the
//! highlights; `undefined` keeps them. The pass runs only when a filetype is
//! set and the content is not empty, and the callback runs even when the
//! highlight list is empty. These tests check the same rules through the
//! public Rust API, where `None` stands for `undefined`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::highlight::languages::rust::RustTokenizer;
use cellblit::highlight::{LineState, Token, Tokenizer};
use cellblit::retained::{
    CodeRenderable, OnHighlightCallback, Renderable, RenderableOptions, SimpleHighlight,
    line_start_offsets, tokens_to_highlights,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const RUST_SOURCE: &str = "fn main() {\n    let x = 1;\n}\n";

/// Fail with `message` unless `condition` holds.
fn check(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn code(content: &str, filetype: Option<&str>) -> CodeRenderable {
    CodeRenderable::from_content("code", content, filetype, RenderableOptions::default())
}

/// A callback that counts its calls and returns `result` each time.
fn counting(calls: &Arc<AtomicUsize>, result: Option<Vec<SimpleHighlight>>) -> OnHighlightCallback {
    let calls = Arc::clone(calls);
    Box::new(move |_highlights, _context| {
        calls.fetch_add(1, Ordering::SeqCst);
        result.clone()
    })
}

/// Rust highlights for `content` built straight from the Rust tokenizer, one
/// `tokenize_line` call per line, without going through `CodeRenderable`.
fn rust_highlights_by_hand(content: &str) -> Vec<SimpleHighlight> {
    let tokenizer = RustTokenizer;
    let mut state = LineState::default();
    let tokens: Vec<Vec<Token>> = content
        .lines()
        .map(|line| {
            let (tokens, next) = tokenizer.tokenize_line(line, state);
            state = next;
            tokens
        })
        .collect();
    tokens_to_highlights(&tokens, &line_start_offsets(content))
}

#[test]
fn the_callback_runs_once_per_pass_with_the_content_and_filetype() -> TestResult {
    let seen: Arc<Mutex<Vec<(String, String, usize)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut code = code(RUST_SOURCE, Some("rust"));
    code.set_on_highlight(Some(Box::new(move |highlights, context| {
        if let Ok(mut log) = sink.lock() {
            log.push((
                context.content.to_owned(),
                context.filetype.to_owned(),
                highlights.len(),
            ));
        }
        None
    })));
    check(code.has_on_highlight(), "a callback was set")?;

    code.set_content("let y = 2;\n");
    let log = seen.lock().map_err(|_| "callback log lock poisoned")?;
    check(
        log.len() == 2,
        "one call when the callback is set and one for the new content",
    )?;
    check(
        log[0].0 == RUST_SOURCE && log[0].1 == "rust",
        "the first call sees the first content and the filetype",
    )?;
    check(
        log[1].0 == "let y = 2;\n" && log[1].1 == "rust",
        "the second call sees the new content and the filetype",
    )?;
    check(
        log[0].2 > 0,
        "the callback receives the tokenizer's highlights",
    )
}

#[test]
fn a_returned_list_replaces_the_highlights() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let replacement = vec![SimpleHighlight::new(3, 7, "function")];
    let mut code = code(RUST_SOURCE, Some("rust"));
    code.set_on_highlight(Some(counting(&calls, Some(replacement))));
    check(calls.load(Ordering::SeqCst) == 1, "the callback ran once")?;
    check(
        code.highlights() == [SimpleHighlight::new(3, 7, "function")],
        "the returned list is now the highlights",
    )
}

#[test]
fn none_keeps_the_tokenizer_highlights() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut code = code(RUST_SOURCE, Some("rust"));
    code.set_on_highlight(Some(counting(&calls, None)));
    check(calls.load(Ordering::SeqCst) == 1, "the callback ran once")?;
    let keyword = code
        .highlights()
        .iter()
        .find(|h| RUST_SOURCE.get(h.start..h.end) == Some("fn"));
    check(
        keyword.is_some_and(|h| h.group == "keyword"),
        "`fn` keeps its keyword highlight",
    )?;
    check(
        code.highlights() == rust_highlights_by_hand(RUST_SOURCE).as_slice(),
        "the highlights are the tokenizer's",
    )
}

#[test]
fn the_callback_does_not_run_without_a_filetype() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut code = code(RUST_SOURCE, None);
    code.set_on_highlight(Some(counting(&calls, Some(Vec::new()))));
    code.set_content("let y = 2;\n");
    check(
        calls.load(Ordering::SeqCst) == 0,
        "no filetype means no highlight pass",
    )?;
    check(code.highlights().is_empty(), "plain text has no highlights")
}

#[test]
fn the_callback_does_not_run_on_empty_content() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut code = code("", Some("rust"));
    code.set_on_highlight(Some(counting(&calls, None)));
    check(
        calls.load(Ordering::SeqCst) == 0,
        "empty content means no highlight pass",
    )?;
    check(
        code.highlights().is_empty(),
        "empty content has no highlights",
    )
}

#[test]
fn the_callback_runs_when_the_highlight_list_is_empty() -> TestResult {
    let received: Arc<Mutex<Option<usize>>> = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&received);
    // No tokenizer knows this filetype, so the pass yields no highlights.
    let mut code = code("just words", Some("no-such-language"));
    code.set_on_highlight(Some(Box::new(move |highlights, _context| {
        if let Ok(mut slot) = sink.lock() {
            *slot = Some(highlights.len());
        }
        Some(vec![SimpleHighlight::new(0, 4, "keyword")])
    })));
    let got = *received.lock().map_err(|_| "callback slot lock poisoned")?;
    check(got == Some(0), "the callback ran with an empty list")?;
    check(
        code.highlights() == [SimpleHighlight::new(0, 4, "keyword")],
        "its result became the highlights",
    )
}

#[test]
fn without_a_callback_the_highlights_are_the_tokenizer_highlights() -> TestResult {
    let code = code(RUST_SOURCE, Some("rust"));
    check(!code.has_on_highlight(), "no callback is set by default")?;
    check(
        code.highlights() == rust_highlights_by_hand(RUST_SOURCE).as_slice(),
        "the highlights match a hand-built tokenizer pass",
    )
}

#[test]
fn a_callback_does_not_change_what_is_drawn() -> TestResult {
    let plain = code(RUST_SOURCE, Some("rust"));
    let mut rewritten = code(RUST_SOURCE, Some("rust"));
    rewritten.set_on_highlight(Some(Box::new(|_highlights, _context| Some(Vec::new()))));
    check(
        rewritten.highlights().is_empty(),
        "the callback cleared them",
    )?;

    let mut plain_buffer = OptimizedBuffer::new(30, 4);
    let mut rewritten_buffer = OptimizedBuffer::new(30, 4);
    plain.render(&mut plain_buffer, 0.0);
    rewritten.render(&mut rewritten_buffer, 0.0);
    for y in 0..4 {
        for x in 0..30 {
            check(
                plain_buffer.get(x, y) == rewritten_buffer.get(x, y),
                "drawing still comes from the tokens in this change",
            )?;
        }
    }
    Ok(())
}

#[test]
fn removing_the_callback_restores_the_tokenizer_highlights() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut code = code(RUST_SOURCE, Some("rust"));
    code.set_on_highlight(Some(counting(&calls, Some(Vec::new()))));
    check(code.highlights().is_empty(), "the callback cleared them")?;
    code.set_on_highlight(None);
    check(!code.has_on_highlight(), "the callback was removed")?;
    check(
        code.highlights() == rust_highlights_by_hand(RUST_SOURCE).as_slice(),
        "the tokenizer highlights are back",
    )
}

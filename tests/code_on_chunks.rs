//! Behaviour tests for the `onChunks` callback and drawing from chunks on
//! `CodeRenderable`.
//!
//! Upstream `CodeRenderable` (`renderables/Code.ts`, `startHighlight`) builds
//! styled chunks when there are highlights, an `onChunks` callback or a
//! `baseHighlight`. Source ranges exist only when `onChunks` is set. The
//! callback runs with the chunks and a context of `{content, filetype,
//! syntaxStyle, highlights, sourceRanges}`; a returned list replaces the
//! chunks and `undefined` keeps them. The chunks are what is drawn. A group
//! resolves by its full name, then by its first dot-separated part
//! (`tree-sitter-styled-text.ts`), so a bare `comment` finds the comment
//! style. In this crate drawing comes from chunks only when a chunk callback
//! or a base highlight is set; otherwise the token path draws as before.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::highlight::{Theme, TokenKind};
use cellblit::retained::{
    CodeOptions, CodeRenderable, Renderable, RenderableOptions, SimpleHighlight,
    highlights_to_text_chunks,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::TextChunk;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const DEFAULT_FG: Rgba = Rgba::from_rgb_u8(200, 200, 200);
const KEYWORD_FG: Rgba = Rgba::from_rgb_u8(255, 0, 0);
const NUMBER_FG: Rgba = Rgba::from_rgb_u8(0, 255, 0);
const STRING_FG: Rgba = Rgba::from_rgb_u8(0, 0, 255);
const COMMENT_FG: Rgba = Rgba::from_rgb_u8(90, 90, 90);
const REPLACED_FG: Rgba = Rgba::from_rgb_u8(10, 20, 30);

/// Fail with `message` unless `condition` holds.
fn check(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

/// A theme with fixed foregrounds. `variable` has no style of its own.
fn test_theme() -> Theme {
    Theme::new("on-chunks-test")
        .with_default_style(Style::fg(DEFAULT_FG))
        .with_style(TokenKind::Keyword, Style::fg(KEYWORD_FG))
        .with_style(TokenKind::Number, Style::fg(NUMBER_FG))
        .with_style(TokenKind::String, Style::fg(STRING_FG))
        .with_style(TokenKind::Comment, Style::fg(COMMENT_FG))
}

/// A Rust code renderable with no gutter, 20 by 3 cells at the origin.
fn rust_code(content: &str) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            filetype: Some("rust".to_owned()),
            theme: test_theme(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(20),
                height: Some(3),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

fn draw(code: &CodeRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(20, 3);
    code.render(&mut buffer, 0.0);
    buffer
}

/// The character and foreground drawn at `(x, y)`.
fn cell_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<(char, Rgba), String> {
    let cell = buffer
        .get(x, y)
        .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
    match cell.content {
        CellContent::Char(ch) => Ok((ch, cell.fg)),
        _ => Err(format!("cell at ({x}, {y}) holds no single character")),
    }
}

/// Whether `(x, y)` shows nothing: a space or an empty cell.
fn is_blank(buffer: &OptimizedBuffer, x: u32, y: u32) -> bool {
    buffer.get(x, y).is_some_and(|cell| {
        matches!(cell.content, CellContent::Char(' ')) || cell.content.is_empty()
    })
}

fn replacement(text: &str) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: Some(REPLACED_FG),
        bg: None,
        attributes: Some(TextAttributes::empty()),
        link: None,
    }
}

#[test]
fn a_bare_parent_group_finds_the_parent_style() -> TestResult {
    let theme = test_theme();
    let content = "// hi";
    let bare = [SimpleHighlight::new(0, 5, "comment")];
    let chunks = highlights_to_text_chunks(content, &bare, &theme, None, None);
    assert_eq!(chunks.len(), 1, "one highlight over all the text");
    assert_eq!(chunks[0].fg, Some(COMMENT_FG), "bare `comment`");

    let unknown_child = [SimpleHighlight::new(0, 5, "comment.unknown")];
    let chunks = highlights_to_text_chunks(content, &unknown_child, &theme, None, None);
    assert_eq!(chunks.len(), 1, "one highlight over all the text");
    assert_eq!(chunks[0].fg, Some(COMMENT_FG), "`comment.unknown`");

    let chunks = highlights_to_text_chunks(content, &[], &theme, Some("comment"), None);
    assert_eq!(chunks[0].fg, Some(COMMENT_FG), "bare `comment` as the base");
    Ok(())
}

#[test]
fn the_callback_runs_once_per_pass_with_the_context() -> TestResult {
    let source = "let x = 1;\n// hi\n";
    let calls = Arc::new(AtomicUsize::new(0));
    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let (counter, sink) = (Arc::clone(&calls), Arc::clone(&seen));
    let mut code = rust_code(source);
    check(!code.has_on_chunks(), "no chunk callback at first")?;
    code.set_on_chunks(Some(Box::new(move |chunks, context| {
        counter.fetch_add(1, Ordering::SeqCst);
        let mut log = Vec::new();
        log.push(format!("content={:?}", context.content));
        log.push(format!("filetype={}", context.filetype));
        if let Some(first) = context.highlights.first() {
            log.push(format!(
                "first={}..{} {}",
                first.start, first.end, first.group
            ));
        }
        let ranges = context.source_ranges.unwrap_or(&[]);
        log.push(format!("ranges={} chunks={}", ranges.len(), chunks.len()));
        for (range, chunk) in ranges.iter().zip(chunks) {
            let behind = context.content.get(range.clone()).unwrap_or("<bad>");
            log.push(format!("{}", behind == chunk.text));
        }
        if let Ok(mut out) = sink.lock() {
            *out = log;
        }
        None
    })));
    check(code.has_on_chunks(), "a chunk callback was set")?;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "setting it runs one pass");

    let log = seen.lock().map_err(|_| "log lock poisoned")?.clone();
    assert_eq!(log[0], "content=\"let x = 1;\\n// hi\\n\"");
    assert_eq!(log[1], "filetype=rust");
    assert_eq!(log[2], "first=0..3 keyword");
    assert!(log[3].starts_with("ranges="), "ranges line: {}", log[3]);
    let (ranges, chunks) = log[3]
        .strip_prefix("ranges=")
        .and_then(|rest| rest.split_once(" chunks="))
        .ok_or("ranges line has no counts")?;
    assert_eq!(ranges, chunks, "one source range per chunk");
    assert!(ranges.parse::<usize>()? >= 4, "several chunks: {ranges}");
    assert!(
        log[4..].iter().all(|ok| ok == "true"),
        "every range slices the content to its chunk's text: {log:?}"
    );

    code.set_content("let y = 2;\n");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "a new pass runs it again");
    Ok(())
}

#[test]
fn a_returned_list_replaces_what_is_drawn() -> TestResult {
    let mut code = rust_code("let x = 1;");
    code.set_on_chunks(Some(Box::new(|_chunks, _context| {
        Some(vec![replacement("ABC")])
    })));
    let buffer = draw(&code);
    assert_eq!(cell_at(&buffer, 0, 0)?, ('A', REPLACED_FG));
    assert_eq!(cell_at(&buffer, 1, 0)?, ('B', REPLACED_FG));
    assert_eq!(cell_at(&buffer, 2, 0)?, ('C', REPLACED_FG));
    assert!(is_blank(&buffer, 4, 0), "the old `x` is not drawn");
    Ok(())
}

#[test]
fn none_keeps_the_chunks_built_from_the_highlights() -> TestResult {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let mut code = rust_code("let x = 1;");
    code.set_on_chunks(Some(Box::new(move |_chunks, _context| {
        counter.fetch_add(1, Ordering::SeqCst);
        None
    })));
    let buffer = draw(&code);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "one pass");
    assert_eq!(cell_at(&buffer, 0, 0)?, ('l', KEYWORD_FG));
    assert_eq!(cell_at(&buffer, 4, 0)?, ('x', DEFAULT_FG));
    assert_eq!(cell_at(&buffer, 8, 0)?, ('1', NUMBER_FG));
    Ok(())
}

#[test]
fn a_chunk_with_a_newline_draws_on_two_rows() -> TestResult {
    let mut code = rust_code("aa\nbb");
    code.set_on_chunks(Some(Box::new(|_chunks, _context| {
        Some(vec![replacement("ab\ncd")])
    })));
    let buffer = draw(&code);
    assert_eq!(cell_at(&buffer, 0, 0)?, ('a', REPLACED_FG));
    assert_eq!(cell_at(&buffer, 1, 0)?, ('b', REPLACED_FG));
    assert_eq!(cell_at(&buffer, 0, 1)?, ('c', REPLACED_FG));
    assert_eq!(cell_at(&buffer, 1, 1)?, ('d', REPLACED_FG));
    assert!(is_blank(&buffer, 2, 0), "the newline is not drawn");
    Ok(())
}

#[test]
fn without_a_callback_or_base_the_token_path_draws_fixed_cells() -> TestResult {
    let code = rust_code("let x = 1;");
    check(!code.has_on_chunks(), "no chunk callback")?;
    let buffer = draw(&code);
    assert_eq!(cell_at(&buffer, 0, 0)?, ('l', KEYWORD_FG));
    assert_eq!(cell_at(&buffer, 2, 0)?, ('t', KEYWORD_FG));
    assert_eq!(cell_at(&buffer, 4, 0)?, ('x', DEFAULT_FG));
    assert_eq!(cell_at(&buffer, 8, 0)?, ('1', NUMBER_FG));
    assert_eq!(cell_at(&buffer, 9, 0)?, (';', DEFAULT_FG));
    assert!(is_blank(&buffer, 0, 1), "one line only");
    Ok(())
}

#[test]
fn a_base_highlight_without_a_callback_draws_plain_text_in_its_style() -> TestResult {
    let mut code = rust_code("let x = 1;");
    code.set_base_highlight(Some("string".to_owned()));
    check(!code.has_on_chunks(), "no chunk callback")?;
    let buffer = draw(&code);
    assert_eq!(cell_at(&buffer, 0, 0)?, ('l', KEYWORD_FG), "keyword wins");
    assert_eq!(cell_at(&buffer, 4, 0)?, ('x', STRING_FG), "unstyled group");
    assert_eq!(cell_at(&buffer, 3, 0)?, (' ', STRING_FG), "uncovered text");

    code.set_base_highlight(None);
    let buffer = draw(&code);
    assert_eq!(cell_at(&buffer, 4, 0)?, ('x', DEFAULT_FG), "base cleared");
    Ok(())
}

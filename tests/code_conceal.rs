//! Behaviour tests for conceal in the highlight-to-chunk builder.
//!
//! Upstream `treeSitterToTextChunks` (`lib/tree-sitter-styled-text.ts`,
//! lines 89-123 and 231-264, `anomalyco/opentui`) replaces a segment under a
//! concealing highlight: `meta.conceal` gives the replacement text, group
//! `conceal.with.space` gives one space, and any other `conceal` group gives
//! nothing. At the end of such a highlight it skips one following newline
//! (`concealLines`) or one following space (a `" "` replacement, or an empty
//! replacement on the plain `conceal` group outside an injection). These
//! tests check those rules through the public Rust API, against fixed
//! expected chunks and byte ranges.

use std::ops::Range;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::highlight::{Theme, TokenKind};
use cellblit::retained::{
    CodeRenderable, HighlightMeta, Renderable, RenderableOptions, SimpleHighlight,
    highlights_to_text_chunks, highlights_to_text_chunks_with_conceal,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::TextChunk;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const DEFAULT_FG: Rgba = Rgba::from_rgb_u8(200, 200, 200);
const KEYWORD_FG: Rgba = Rgba::from_rgb_u8(255, 0, 0);

fn test_theme() -> Theme {
    Theme::new("conceal-test")
        .with_default_style(Style::fg(DEFAULT_FG))
        .with_style(
            TokenKind::Keyword,
            Style {
                fg: Some(KEYWORD_FG),
                bg: None,
                attributes: TextAttributes::BOLD,
            },
        )
}

const fn default_style() -> Style {
    Style {
        fg: Some(DEFAULT_FG),
        bg: None,
        attributes: TextAttributes::empty(),
    }
}

const fn keyword_style() -> Style {
    Style {
        fg: Some(KEYWORD_FG),
        bg: None,
        attributes: TextAttributes::BOLD,
    }
}

fn chunk(text: &str, style: Style) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: style.fg,
        bg: style.bg,
        attributes: Some(style.attributes),
        link: None,
    }
}

fn highlight(start: usize, end: usize, group: &str, meta: HighlightMeta) -> SimpleHighlight {
    SimpleHighlight {
        start,
        end,
        group: group.to_owned(),
        meta: Some(meta),
    }
}

fn conceal_meta(text: &str) -> HighlightMeta {
    HighlightMeta {
        conceal: Some(text.to_owned()),
        ..HighlightMeta::default()
    }
}

/// Build chunks with conceal on or off, and the source range of each.
fn build(
    content: &str,
    highlights: &[SimpleHighlight],
    base: Option<&str>,
    conceal: bool,
) -> Result<(Vec<TextChunk>, Vec<Range<usize>>), String> {
    let mut ranges = Vec::new();
    let chunks = highlights_to_text_chunks_with_conceal(
        content,
        highlights,
        &test_theme(),
        base,
        conceal,
        Some(&mut ranges),
    );
    if chunks.len() == ranges.len() {
        Ok((chunks, ranges))
    } else {
        Err(format!(
            "{} chunks but {} ranges",
            chunks.len(),
            ranges.len()
        ))
    }
}

#[test]
fn meta_conceal_text_replaces_the_segment_in_the_default_style() -> TestResult {
    let highlights = [highlight(1, 3, "operator", conceal_meta("=>"))];
    let (chunks, ranges) = build("x->y", &highlights, Some("keyword"), true)?;
    assert_eq!(
        chunks,
        vec![
            chunk("x", keyword_style()),
            chunk("=>", default_style()),
            chunk("y", keyword_style()),
        ]
    );
    assert_eq!(ranges, vec![0..1, 1..3, 3..4]);
    Ok(())
}

#[test]
fn group_conceal_without_meta_drops_the_text() -> TestResult {
    let highlights = [SimpleHighlight::new(0, 2, "conceal")];
    let (chunks, ranges) = build("## Title", &highlights, None, true)?;
    assert_eq!(chunks, vec![chunk(" Title", default_style())]);
    assert_eq!(ranges, vec![2..8]);
    // With conceal off the marker text stays.
    let (shown, _) = build("## Title", &highlights, None, false)?;
    let text: String = shown.iter().map(|piece| piece.text.as_str()).collect();
    assert_eq!(text, "## Title");
    Ok(())
}

#[test]
fn group_conceal_with_space_gives_one_space() -> TestResult {
    let highlights = [SimpleHighlight::new(1, 3, "conceal.with.space")];
    let (chunks, ranges) = build("a**b", &highlights, None, true)?;
    assert_eq!(
        chunks,
        vec![
            chunk("a", default_style()),
            chunk(" ", default_style()),
            chunk("b", default_style()),
        ]
    );
    assert_eq!(ranges, vec![0..1, 1..3, 3..4]);
    // With conceal off the marker text stays.
    let (shown, _) = build("a**b", &highlights, None, false)?;
    let text: String = shown.iter().map(|piece| piece.text.as_str()).collect();
    assert_eq!(text, "a**b");
    Ok(())
}

#[test]
fn conceal_lines_skips_the_newline_after_the_highlight() -> TestResult {
    let meta = HighlightMeta {
        conceal_lines: Some(String::new()),
        ..HighlightMeta::default()
    };
    let highlights = [highlight(0, 3, "conceal", meta)];
    let (chunks, ranges) = build("```\ncode\n", &highlights, None, true)?;
    assert_eq!(chunks, vec![chunk("code\n", default_style())]);
    assert_eq!(ranges, vec![4..9]);
    Ok(())
}

#[test]
fn a_space_replacement_skips_the_next_space() -> TestResult {
    let highlights = [highlight(0, 3, "markup.link", conceal_meta(" "))];
    let (chunks, ranges) = build("[a] (b)", &highlights, None, true)?;
    assert_eq!(
        chunks,
        vec![chunk(" ", default_style()), chunk("(b)", default_style())]
    );
    assert_eq!(ranges, vec![0..3, 4..7]);
    Ok(())
}

#[test]
fn an_empty_conceal_skips_the_next_space_only_outside_an_injection() -> TestResult {
    let plain = [highlight(0, 1, "conceal", conceal_meta(""))];
    let (chunks, ranges) = build("# Title", &plain, None, true)?;
    assert_eq!(chunks, vec![chunk("Title", default_style())]);
    assert_eq!(ranges, vec![2..7]);

    let injected = [highlight(
        0,
        1,
        "conceal",
        HighlightMeta {
            conceal: Some(String::new()),
            is_injection: true,
            ..HighlightMeta::default()
        },
    )];
    let (chunks, ranges) = build("# Title", &injected, None, true)?;
    assert_eq!(chunks, vec![chunk(" Title", default_style())]);
    assert_eq!(ranges, vec![1..7]);
    Ok(())
}

#[test]
fn conceal_off_keeps_the_text_and_matches_the_old_builder() -> TestResult {
    let highlights = [
        highlight(1, 3, "operator", conceal_meta("=>")),
        SimpleHighlight::new(3, 4, "conceal"),
    ];
    let (chunks, ranges) = build("x->y z", &highlights, None, false)?;
    let texts: Vec<&str> = chunks.iter().map(|chunk| chunk.text.as_str()).collect();
    assert_eq!(texts, vec!["x", "->", "y", " z"]);
    assert_eq!(ranges, vec![0..1, 1..3, 3..4, 4..6]);

    let mut old_ranges = Vec::new();
    let old = highlights_to_text_chunks(
        "x->y z",
        &highlights,
        &test_theme(),
        None,
        Some(&mut old_ranges),
    );
    assert_eq!(old, chunks);
    assert_eq!(old_ranges, ranges);
    Ok(())
}

/// The text of row `y`, one character per cell, with trailing blanks cut.
fn row_text(buffer: &OptimizedBuffer, y: u32) -> Result<String, String> {
    let mut row = String::new();
    for x in 0..buffer.width() {
        let cell = buffer
            .get(x, y)
            .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
        match cell.content {
            CellContent::Char(ch) => row.push(ch),
            _ => row.push(' '),
        }
    }
    Ok(row.trim_end().to_owned())
}

fn draw(code: &CodeRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(20, 2);
    code.render(&mut buffer, 0.0);
    buffer
}

#[test]
fn a_conceal_highlight_from_the_callback_changes_the_drawn_cells() -> TestResult {
    let content = "**bold** x";
    let mut code =
        CodeRenderable::from_content("code", content, Some("rust"), RenderableOptions::default());
    assert!(code.conceal(), "conceal is on by default, as upstream");
    let row = row_text(&draw(&code), 0)?;
    assert!(
        row.ends_with(" **bold** x"),
        "tokens drawn as written: {row:?}"
    );

    code.set_on_highlight(Some(Box::new(|_highlights, _context| {
        Some(vec![
            SimpleHighlight::new(0, 2, "conceal"),
            SimpleHighlight::new(6, 8, "conceal"),
        ])
    })));
    let row = row_text(&draw(&code), 0)?;
    assert!(row.ends_with(" bold x"), "markers concealed: {row:?}");
    assert!(!row.contains('*'), "no marker drawn: {row:?}");

    // The flag takes effect at the next pass; setting the chunk callback
    // starts one.
    code.set_conceal(false);
    code.set_on_chunks(None);
    assert!(!code.conceal());
    let row = row_text(&draw(&code), 0)?;
    assert!(row.ends_with(" **bold** x"), "markers shown again: {row:?}");
    Ok(())
}

//! Behaviour tests for the highlight-to-chunk builder and `baseHighlight`.
//!
//! Upstream `treeSitterToTextChunks` (`lib/tree-sitter-styled-text.ts`,
//! lines 40-285) turns content plus highlights into styled chunks. Text that
//! no highlight covers becomes a chunk with the base style, or the default
//! style when no base highlight is set. Where highlights overlap, every
//! active group is merged in order of specificity (dot-separated parts,
//! fewest first, line 23-25), then of list index (earlier first, lines
//! 142-148), and a later group's fields override an earlier one's (lines
//! 151-170). So the most specific group wins, and a tie goes to the
//! highlight listed later. These tests check those rules through the public
//! Rust API, with styles fixed in a test theme.

use std::ops::Range;

use cellblit::color::Rgba;
use cellblit::highlight::{Theme, TokenKind};
use cellblit::retained::{
    CodeOptions, CodeRenderable, SimpleHighlight, highlights_to_text_chunks,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::TextChunk;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const DEFAULT_FG: Rgba = Rgba::from_rgb_u8(200, 200, 200);
const KEYWORD_FG: Rgba = Rgba::from_rgb_u8(255, 0, 0);
const KEYWORD_BG: Rgba = Rgba::from_rgb_u8(40, 0, 0);
const NUMBER_FG: Rgba = Rgba::from_rgb_u8(0, 255, 0);
const STRING_FG: Rgba = Rgba::from_rgb_u8(0, 0, 255);
const COMMENT_FG: Rgba = Rgba::from_rgb_u8(90, 90, 90);

/// A theme with fixed styles. `keyword` has a background and bold; the
/// others set a foreground only. `variable` has no style of its own.
fn test_theme() -> Theme {
    Theme::new("chunk-test")
        .with_default_style(Style::fg(DEFAULT_FG))
        .with_style(
            TokenKind::Keyword,
            Style {
                fg: Some(KEYWORD_FG),
                bg: Some(KEYWORD_BG),
                attributes: TextAttributes::BOLD,
            },
        )
        .with_style(TokenKind::Number, Style::fg(NUMBER_FG))
        .with_style(TokenKind::String, Style::fg(STRING_FG))
        .with_style(
            TokenKind::Comment,
            Style {
                fg: Some(COMMENT_FG),
                bg: None,
                attributes: TextAttributes::ITALIC,
            },
        )
}

/// The chunk upstream builds for `text` drawn with `style`.
fn chunk(text: &str, style: Style) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: style.fg,
        bg: style.bg,
        attributes: Some(style.attributes),
        link: None,
    }
}

const fn keyword_style() -> Style {
    Style {
        fg: Some(KEYWORD_FG),
        bg: Some(KEYWORD_BG),
        attributes: TextAttributes::BOLD,
    }
}

const fn comment_style() -> Style {
    Style {
        fg: Some(COMMENT_FG),
        bg: None,
        attributes: TextAttributes::ITALIC,
    }
}

#[test]
fn no_highlights_give_one_plain_chunk_with_the_default_style() -> TestResult {
    let theme = test_theme();
    let mut ranges: Vec<Range<usize>> = Vec::new();

    let chunks = highlights_to_text_chunks("let x = 1;", &[], &theme, None, Some(&mut ranges));

    let [only] = chunks.as_slice() else {
        return Err(format!("expected one chunk, got {chunks:?}").into());
    };
    assert_eq!(only.text, "let x = 1;");
    assert_eq!(only.fg, Some(DEFAULT_FG));
    assert_eq!(only.bg, None);
    assert_eq!(ranges, vec![0..10]);
    Ok(())
}

#[test]
fn a_base_highlight_styles_the_text_no_highlight_covers() -> TestResult {
    let theme = test_theme();

    // Upstream line 267: plain text takes `baseStyle ?? defaultStyle`.
    let chunks = highlights_to_text_chunks("let x = 1;", &[], &theme, Some("comment.line"), None);

    let [only] = chunks.as_slice() else {
        return Err(format!("expected one chunk, got {chunks:?}").into());
    };
    assert_eq!(only.text, "let x = 1;");
    assert_eq!(only.fg, Some(COMMENT_FG));
    assert_eq!(only.attributes, Some(TextAttributes::ITALIC));
    Ok(())
}

#[test]
fn empty_content_gives_no_chunks_and_no_ranges() -> TestResult {
    let theme = test_theme();
    let mut ranges: Vec<Range<usize>> = Vec::new();

    // Upstream emits no tail chunk when the content is empty (line 265).
    let chunks =
        highlights_to_text_chunks("", &[], &theme, Some("comment.line"), Some(&mut ranges));

    assert!(chunks.is_empty(), "empty content gave chunks: {chunks:?}");
    assert!(ranges.is_empty(), "empty content gave ranges: {ranges:?}");
    Ok(())
}

#[test]
fn adjacent_highlights_give_one_chunk_each_with_their_group_style() -> TestResult {
    let theme = test_theme();
    let highlights = [
        SimpleHighlight::new(0, 2, "keyword"),
        SimpleHighlight::new(2, 3, "constant.numeric"),
    ];

    let chunks = highlights_to_text_chunks("fn1", &highlights, &theme, None, None);

    // Ends sort before starts at one offset (upstream lines 65-70), so no
    // empty chunk sits between the two.
    assert_eq!(chunks.len(), 2, "chunks: {chunks:?}");
    assert_eq!(
        chunks,
        vec![
            chunk("fn", keyword_style()),
            chunk("1", Style::fg(NUMBER_FG))
        ]
    );
    Ok(())
}

#[test]
fn a_gap_between_highlights_becomes_a_plain_chunk() -> TestResult {
    let theme = test_theme();
    let highlights = [
        SimpleHighlight::new(0, 3, "keyword"),
        SimpleHighlight::new(8, 9, "constant.numeric"),
    ];
    let content = "let x = 1;";

    let chunks = highlights_to_text_chunks(content, &highlights, &theme, None, None);
    assert_eq!(
        chunks,
        vec![
            chunk("let", keyword_style()),
            chunk(" x = ", Style::fg(DEFAULT_FG)),
            chunk("1", Style::fg(NUMBER_FG)),
            chunk(";", Style::fg(DEFAULT_FG)),
        ]
    );

    // With a base highlight the gaps take the base style instead.
    let based = highlights_to_text_chunks(content, &highlights, &theme, Some("comment.line"), None);
    assert_eq!(based.get(1), Some(&chunk(" x = ", comment_style())));
    assert_eq!(based.get(3), Some(&chunk(";", comment_style())));
    Ok(())
}

#[test]
fn the_more_specific_group_wins_where_highlights_nest() -> TestResult {
    let theme = test_theme();
    // The specific group comes first in the list, so only specificity can
    // make it win (upstream lines 142-148 sort by specificity, then index).
    let highlights = [
        SimpleHighlight::new(4, 5, "constant.numeric"),
        SimpleHighlight::new(0, 9, "keyword"),
    ];

    let chunks = highlights_to_text_chunks("let 1 = y", &highlights, &theme, None, None);

    // `constant.numeric` sets only a foreground, so the keyword's
    // background and bold stay under it (field-by-field merge, lines
    // 162-169).
    let merged = Style {
        fg: Some(NUMBER_FG),
        bg: Some(KEYWORD_BG),
        attributes: TextAttributes::BOLD,
    };
    assert_eq!(
        chunks,
        vec![
            chunk("let ", keyword_style()),
            chunk("1", merged),
            chunk(" = y", keyword_style()),
        ]
    );
    Ok(())
}

#[test]
fn a_specificity_tie_goes_to_the_highlight_listed_later() -> TestResult {
    let theme = test_theme();
    let string_then_keyword = [
        SimpleHighlight::new(0, 3, "string"),
        SimpleHighlight::new(0, 3, "keyword"),
    ];
    let keyword_then_string = [
        SimpleHighlight::new(0, 3, "keyword"),
        SimpleHighlight::new(0, 3, "string"),
    ];

    let first = highlights_to_text_chunks("abc", &string_then_keyword, &theme, None, None);
    let second = highlights_to_text_chunks("abc", &keyword_then_string, &theme, None, None);

    assert_eq!(first, vec![chunk("abc", keyword_style())]);
    let string_over_keyword = Style {
        fg: Some(STRING_FG),
        bg: Some(KEYWORD_BG),
        attributes: TextAttributes::BOLD,
    };
    assert_eq!(second, vec![chunk("abc", string_over_keyword)]);
    Ok(())
}

#[test]
fn a_group_without_a_theme_style_leaves_the_outer_style_alone() -> TestResult {
    let theme = test_theme();
    // `variable` has no style in the test theme; upstream's `getStyle`
    // returns undefined for it and it adds nothing to the merge.
    let highlights = [
        SimpleHighlight::new(0, 5, "keyword"),
        SimpleHighlight::new(4, 5, "variable"),
        SimpleHighlight::new(6, 7, "no.such.group"),
    ];

    let chunks = highlights_to_text_chunks("let x y", &highlights, &theme, None, None);
    assert_eq!(
        chunks,
        vec![
            chunk("let ", keyword_style()),
            chunk("x", keyword_style()),
            chunk(" ", Style::fg(DEFAULT_FG)),
            // Nothing merged, so the default style is used (line 174).
            chunk("y", Style::fg(DEFAULT_FG)),
        ]
    );
    Ok(())
}

#[test]
fn source_ranges_map_each_chunk_back_to_its_bytes() -> TestResult {
    let theme = test_theme();
    let content = "let x = 1;";
    let highlights = [
        SimpleHighlight::new(0, 3, "keyword"),
        SimpleHighlight::new(8, 9, "constant.numeric"),
    ];
    let mut ranges: Vec<Range<usize>> = Vec::new();

    let chunks = highlights_to_text_chunks(content, &highlights, &theme, None, Some(&mut ranges));

    assert_eq!(ranges, vec![0..3, 3..8, 8..9, 9..10]);
    assert_eq!(ranges.len(), chunks.len());
    for (range, chunk) in ranges.iter().zip(&chunks) {
        assert_eq!(content.get(range.clone()), Some(chunk.text.as_str()));
    }
    Ok(())
}

#[test]
fn multi_byte_text_is_split_on_byte_offsets() -> TestResult {
    let theme = test_theme();
    // "λ" is 2 bytes, "→" is 3 bytes, "ω" is 2 bytes.
    let content = "λ → ω";
    let highlights = [
        SimpleHighlight::new(0, 2, "keyword"),
        SimpleHighlight::new(7, 9, "string"),
    ];
    let mut ranges: Vec<Range<usize>> = Vec::new();

    let chunks = highlights_to_text_chunks(content, &highlights, &theme, None, Some(&mut ranges));

    assert_eq!(
        chunks,
        vec![
            chunk("λ", keyword_style()),
            chunk(" → ", Style::fg(DEFAULT_FG)),
            chunk("ω", Style::fg(STRING_FG)),
        ]
    );
    assert_eq!(ranges, vec![0..2, 2..7, 7..9]);
    Ok(())
}

#[test]
fn base_highlight_is_stored_on_the_code_renderable() -> TestResult {
    let mut code = CodeRenderable::new("code", CodeOptions::default());
    assert_eq!(code.base_highlight(), None);

    code.set_base_highlight(Some("comment.line".to_owned()));
    assert_eq!(code.base_highlight(), Some("comment.line"));

    code.set_base_highlight(None);
    assert_eq!(code.base_highlight(), None);
    Ok(())
}

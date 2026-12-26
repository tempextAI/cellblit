//! Behaviour tests for `initial_styled_text` and `update_streaming_preview`
//! on `CodeRenderable`.
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`) carries an `initialStyledText` option and an
//! `updateStreamingPreview(content, initialStyledText)` method. The method
//! sets the content, keeps the styled text and shows it at once; the next
//! highlight pass replaces it with the highlighted content. This crate
//! highlights synchronously, so the option alone never changes what is drawn.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::highlight::{Theme, TokenKind};
use cellblit::retained::{CodeOptions, CodeRenderable, Renderable, RenderableOptions};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::{StyledText, TextChunk};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const DEFAULT_FG: Rgba = Rgba::from_rgb_u8(200, 200, 200);
const KEYWORD_FG: Rgba = Rgba::from_rgb_u8(255, 0, 0);
const PREVIEW_FG: Rgba = Rgba::from_rgb_u8(10, 20, 30);

fn test_theme() -> Theme {
    Theme::new("streaming-preview-test")
        .with_default_style(Style::fg(DEFAULT_FG))
        .with_style(TokenKind::Keyword, Style::fg(KEYWORD_FG))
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

/// The three drawn rows, trailing blanks removed.
fn rows(buffer: &OptimizedBuffer) -> Vec<String> {
    (0..3)
        .map(|y| {
            let row: String = (0..20)
                .map(|x| match buffer.get(x, y).map(|cell| &cell.content) {
                    Some(CellContent::Char(ch)) => *ch,
                    _ => ' ',
                })
                .collect();
            row.trim_end().to_owned()
        })
        .collect()
}

/// The foreground drawn at `(x, y)`.
fn fg_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.fg)
        .ok_or_else(|| format!("no cell at ({x}, {y})"))
}

fn preview_chunk(text: &str) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: Some(PREVIEW_FG),
        bg: None,
        attributes: Some(TextAttributes::empty()),
        link: None,
    }
}

fn preview(text: &str) -> StyledText {
    StyledText::new(vec![preview_chunk(text)])
}

#[test]
fn initial_styled_text_is_carried_and_does_not_change_drawing() -> TestResult {
    let mut code = rust_code("let x = 1;");
    assert_eq!(
        code.initial_styled_text(),
        None,
        "no styled text by default"
    );
    let before = rows(&draw(&code));
    assert_eq!(before, ["let x = 1;", "", ""], "rows before");

    code.set_initial_styled_text(Some(preview("PREVIEW")));
    assert_eq!(
        code.initial_styled_text(),
        Some(&preview("PREVIEW")),
        "the styled text reads back"
    );
    let buffer = draw(&code);
    assert_eq!(rows(&buffer), ["let x = 1;", "", ""], "rows after");
    assert_eq!(fg_at(&buffer, 0, 0)?, KEYWORD_FG, "`let` keeps its colour");

    code.set_initial_styled_text(None);
    assert_eq!(code.initial_styled_text(), None, "cleared");
    Ok(())
}

#[test]
fn a_streaming_preview_draws_the_styled_text() -> TestResult {
    let mut code = rust_code("");
    code.update_streaming_preview("let x = 1;", preview("PREVIEW"));
    assert_eq!(code.content(), "let x = 1;", "the content is set");
    assert_eq!(
        code.initial_styled_text(),
        Some(&preview("PREVIEW")),
        "the styled text is kept"
    );
    let buffer = draw(&code);
    assert_eq!(rows(&buffer), ["PREVIEW", "", ""], "the preview is drawn");
    assert_eq!(fg_at(&buffer, 0, 0)?, PREVIEW_FG, "in the preview colour");
    assert_eq!(fg_at(&buffer, 6, 0)?, PREVIEW_FG, "to its last cell");
    Ok(())
}

#[test]
fn appending_content_replaces_the_preview() -> TestResult {
    let mut code = rust_code("");
    code.update_streaming_preview("let x = 1;", preview("PREVIEW"));
    assert_eq!(rows(&draw(&code)), ["PREVIEW", "", ""], "preview first");

    code.append_content(" // c");
    let buffer = draw(&code);
    assert_eq!(code.content(), "let x = 1; // c", "the content grew");
    assert_eq!(
        rows(&buffer),
        ["let x = 1; // c", "", ""],
        "the highlighted content replaces the preview"
    );
    assert_eq!(fg_at(&buffer, 0, 0)?, KEYWORD_FG, "`let` is highlighted");
    Ok(())
}

#[test]
fn setting_the_same_content_replaces_the_preview() -> TestResult {
    let mut code = rust_code("");
    code.update_streaming_preview("let x = 1;", preview("PREVIEW"));
    assert_eq!(rows(&draw(&code)), ["PREVIEW", "", ""], "preview first");

    code.set_content("let x = 1;");
    let buffer = draw(&code);
    assert_eq!(code.content(), "let x = 1;", "the content is unchanged");
    assert_eq!(
        rows(&buffer),
        ["let x = 1;", "", ""],
        "the highlight pass runs and replaces the preview"
    );
    assert_eq!(fg_at(&buffer, 0, 0)?, KEYWORD_FG, "`let` is highlighted");
    Ok(())
}

#[test]
fn a_two_line_preview_draws_two_rows() -> TestResult {
    let mut code = rust_code("");
    let styled = StyledText::new(vec![preview_chunk("FIRST\n"), preview_chunk("SECOND")]);
    code.update_streaming_preview("let a = 1;\nlet b = 2;", styled);
    let buffer = draw(&code);
    assert_eq!(
        code.content(),
        "let a = 1;\nlet b = 2;",
        "the content is set"
    );
    assert_eq!(rows(&buffer), ["FIRST", "SECOND", ""], "two preview rows");
    assert_eq!(fg_at(&buffer, 0, 0)?, PREVIEW_FG, "first row colour");
    assert_eq!(fg_at(&buffer, 0, 1)?, PREVIEW_FG, "second row colour");
    Ok(())
}

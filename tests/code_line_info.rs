//! Behaviour tests for the line info of `CodeRenderable`.
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`) reports `lineInfo` and `getLineSources` from its
//! text view: one entry per rendered row, with the source line and wrap
//! index of each row (`src/types.ts`, `LineInfo`). The line-number gutter
//! takes columns from the wrap width. Until the conceal map lands, rendered
//! lines are source lines. These tests compare the info with fixed literals.

use cellblit::buffer::OptimizedBuffer;
use cellblit::renderer::Rect;
use cellblit::retained::{CodeOptions, CodeRenderable, Renderable, RenderableOptions};
use cellblit::text::{LineInfoProvider, TextBuffer, TextBufferView, WrapMode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Fifteen cells, then two, then one.
const TEXT: &str = "abcdefghijklmno\nxy\nz";

/// A plain code renderable, `width` by `height` cells at the origin.
fn code(content: &str, line_numbers: bool, width: u32, height: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            show_line_numbers: line_numbers,
            renderable: RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

/// Draw once, so the view takes the box as its viewport.
fn draw(code: &CodeRenderable, width: u32, height: u32) {
    let mut buffer = OptimizedBuffer::new(width, height);
    code.render(&mut buffer, 0.0);
}

#[test]
fn unwrapped_info_has_one_row_per_source_line() -> TestResult {
    let block = code("abcd\nef\nghijk", true, 20, 5);
    draw(&block, 20, 5);
    let info = block.line_info();
    assert_eq!(info.line_sources, vec![0, 1, 2]);
    assert_eq!(info.line_wraps, vec![0, 0, 0]);
    assert_eq!(info.line_width_cols, vec![4, 2, 5]);
    assert_eq!(info.line_start_cols, vec![0, 5, 8]);
    assert_eq!(info.line_width_cols_max, 5);
    Ok(())
}

#[test]
fn char_wrap_rows_keep_the_source_line_of_their_first_row() -> TestResult {
    let mut block = code(TEXT, false, 10, 5);
    block.set_wrap_mode(WrapMode::Char);
    draw(&block, 10, 5);
    let info = block.line_info();
    assert_eq!(info.line_sources, vec![0, 0, 1, 2]);
    assert_eq!(info.line_wraps, vec![0, 1, 0, 0]);
    assert_eq!(info.line_width_cols, vec![10, 5, 2, 1]);
    assert_eq!(info.line_start_cols, vec![0, 10, 16, 19]);
    assert_eq!(info.line_width_cols_max, 15);
    Ok(())
}

#[test]
fn line_sources_returns_the_requested_rows_clamped_to_the_end() -> TestResult {
    let mut block = code(TEXT, false, 10, 5);
    block.set_wrap_mode(WrapMode::Char);
    block.set_viewport(Rect::new(0, 0, 10, 5));
    assert_eq!(block.line_sources(1, 2), vec![0, 1]);
    assert_eq!(block.line_sources(3, 10), vec![2]);
    assert_eq!(block.line_sources(9, 2), Vec::<usize>::new());
    assert_eq!(block.line_sources(0, 0), Vec::<usize>::new());
    Ok(())
}

#[test]
fn the_gutter_takes_columns_from_the_wrap_width() -> TestResult {
    let mut numbered = code(TEXT, true, 10, 5);
    numbered.set_wrap_mode(WrapMode::Char);
    numbered.set_viewport(Rect::new(0, 0, 10, 5));
    let mut plain = code(TEXT, false, 10, 5);
    plain.set_wrap_mode(WrapMode::Char);
    plain.set_viewport(Rect::new(0, 0, 10, 5));
    // Gutter of three columns: rows of seven content cells.
    let numbered_info = numbered.line_info();
    assert_eq!(numbered_info.line_sources, vec![0, 0, 0, 1, 2]);
    assert_eq!(numbered_info.line_wraps, vec![0, 1, 2, 0, 0]);
    assert_eq!(numbered_info.line_width_cols, vec![7, 7, 1, 2, 1]);
    // No gutter: rows of ten content cells.
    let plain_info = plain.line_info();
    assert_eq!(plain_info.line_sources, vec![0, 0, 1, 2]);
    assert_eq!(plain_info.line_wraps, vec![0, 1, 0, 0]);
    Ok(())
}

#[test]
fn the_info_follows_new_content() -> TestResult {
    let mut block = code(TEXT, false, 10, 5);
    block.set_wrap_mode(WrapMode::Char);
    block.set_viewport(Rect::new(0, 0, 10, 5));
    assert_eq!(block.line_info().line_sources, vec![0, 0, 1, 2]);
    block.set_content("abcdefghijklmnopqrstu\nq");
    let info = block.line_info();
    assert_eq!(info.line_sources, vec![0, 0, 0, 1]);
    assert_eq!(info.line_wraps, vec![0, 1, 2, 0]);
    assert_eq!(info.line_width_cols, vec![10, 10, 1, 1]);
    assert_eq!(info.line_width_cols_max, 21);
    Ok(())
}

#[test]
fn the_provider_trait_reports_the_same_layout() -> TestResult {
    let mut block = code(TEXT, false, 10, 5);
    block.set_wrap_mode(WrapMode::Char);
    block.set_viewport(Rect::new(0, 0, 10, 5));
    let provider: &dyn LineInfoProvider = &block;
    assert_eq!(provider.line_column_info().line_sources, vec![0, 0, 1, 2]);
    assert_eq!(provider.line_count(), 3);
    assert_eq!(provider.virtual_line_count(), 4);
    assert_eq!(provider.scroll_y(), 0);
    assert_eq!(provider.line_sources(1, 2), vec![0, 1]);
    Ok(())
}

#[test]
fn a_text_view_with_the_same_width_and_mode_gives_the_same_sources() -> TestResult {
    let mut block = code(TEXT, false, 10, 5);
    block.set_wrap_mode(WrapMode::Char);
    block.set_viewport(Rect::new(0, 0, 10, 5));
    assert_eq!(block.line_info().line_sources, vec![0, 0, 1, 2]);

    let buffer = TextBuffer::with_text(TEXT);
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 5)
        .wrap_mode(WrapMode::Char);
    let text_info = view.line_column_info();
    assert_eq!(text_info.line_sources, vec![0, 0, 1, 2]);
    assert_eq!(text_info.line_wraps, vec![0, 1, 0, 0]);
    Ok(())
}

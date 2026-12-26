//! Behaviour tests for `CodeRenderable` through the `TextBufferRenderable`
//! trait.
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`) extends `TextBufferRenderable`, so code that holds a
//! text-buffer renderable can count lines, scroll, and set the wrap mode
//! without knowing which kind it holds. These tests use the trait through a
//! generic function and through `&mut dyn TextBufferRenderable`, and compare
//! the results against fixed literals. Members that are stored but not drawn
//! yet must read back what was set and must leave the drawn rows unchanged.
//! The default foreground, background and attributes draw: they must change
//! the drawn cells to fixed literal colours, as the upstream text buffer
//! does, while token colours and the gutter keep the theme's colours.

use cellblit::Theme;
use cellblit::buffer::{Align, OptimizedBuffer};
use cellblit::cell::{Cell, CellContent};
use cellblit::color::Rgba;
use cellblit::retained::{
    CodeOptions, CodeRenderable, Renderable, RenderableOptions, TextBufferRenderable,
};
use cellblit::style::TextAttributes;
use cellblit::text::WrapMode;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Three lines, 2, 8 and 1 cells wide.
const THREE: &str = "ab\ncdefghij\nk";

/// A code renderable without line numbers, `width` by `height` cells.
fn code(content: &str, width: u32, height: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

fn rows(code: &CodeRenderable, width: u32, height: u32) -> Result<Vec<String>, String> {
    let mut buffer = OptimizedBuffer::new(width, height);
    code.render(&mut buffer, 0.0);
    let mut rows = Vec::new();
    for y in 0..height {
        let mut text = String::new();
        for x in 0..width {
            let cell = buffer
                .get(x, y)
                .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
            match cell.content {
                CellContent::Char(ch) => text.push(ch),
                _ => text.push(' '),
            }
        }
        rows.push(text);
    }
    Ok(rows)
}

/// Line count, virtual line count, scroll width and scroll height, read
/// through the trait only.
fn counts<T: TextBufferRenderable + ?Sized>(text: &T) -> (usize, usize, u32, u32) {
    (
        text.line_count(),
        text.virtual_line_count(),
        text.scroll_width(),
        text.scroll_height(),
    )
}

#[test]
fn counts_and_text_read_through_the_trait() -> TestResult {
    let block = code(THREE, 4, 2);
    rows(&block, 4, 2)?;
    assert_eq!(counts(&block), (3, 3, 8, 3));
    assert_eq!(TextBufferRenderable::plain_text(&block), "ab\ncdefghij\nk");
    assert_eq!(TextBufferRenderable::text_length(&block), 11);
    assert_eq!(TextBufferRenderable::wrap_mode(&block), WrapMode::None);
    Ok(())
}

#[test]
fn wrapping_set_through_dyn_changes_the_counts_and_measure() -> TestResult {
    let mut block = code(THREE, 4, 2);
    assert_eq!(block.measure(4), 3);
    let text: &mut dyn TextBufferRenderable = &mut block;
    text.set_wrap_mode(WrapMode::Char);
    assert_eq!(text.wrap_mode(), WrapMode::Char);
    assert_eq!(block.wrap_mode(), WrapMode::Char);
    assert_eq!(block.measure(4), 4);
    rows(&block, 4, 2)?;
    // The 8-cell line takes two rows of 4.
    assert_eq!(counts(&block), (3, 4, 8, 4));
    Ok(())
}

#[test]
fn the_trait_setter_matches_the_inherent_setter() -> TestResult {
    let mut by_trait = code(THREE, 4, 2);
    let mut by_inherent = code(THREE, 4, 2);
    TextBufferRenderable::set_wrap_mode(&mut by_trait, WrapMode::Char);
    by_inherent.set_wrap_mode(WrapMode::Char);
    assert_eq!(by_trait.measure(4), 4);
    assert_eq!(by_inherent.measure(4), 4);
    assert_eq!(by_trait.measure(3), 5);
    assert_eq!(rows(&by_trait, 4, 2)?, vec!["ab  ", "cdef"]);
    assert_eq!(rows(&by_inherent, 4, 2)?, vec!["ab  ", "cdef"]);
    Ok(())
}

#[test]
fn vertical_scroll_reads_and_clamps_through_the_trait() -> TestResult {
    let mut block = code("l0\nl1\nl2\nl3\nl4", 4, 2);
    rows(&block, 4, 2)?;
    let text: &mut dyn TextBufferRenderable = &mut block;
    assert_eq!(text.max_scroll_y(), 3);
    assert_eq!(text.scroll_y(), 0);
    text.set_scroll_y(2);
    assert_eq!(text.scroll_y(), 2);
    text.set_scroll_y(9);
    assert_eq!(text.scroll_y(), 3);
    assert_eq!(rows(&block, 4, 2)?, vec!["l3  ", "l4  "]);
    Ok(())
}

#[test]
fn sideways_scroll_shifts_the_text_up_to_the_widest_line() -> TestResult {
    let mut block = code("longer line", 6, 1);
    assert_eq!(rows(&block, 6, 1)?, vec!["longer"]);
    let text: &mut dyn TextBufferRenderable = &mut block;
    assert_eq!(text.max_scroll_x(), 5);
    text.set_scroll_x(5);
    assert_eq!(text.scroll_x(), 5);
    assert_eq!(text.scroll_width(), 11);
    assert_eq!(rows(&block, 6, 1)?, vec!["r line"]);
    Ok(())
}

#[test]
fn carried_members_read_back_what_was_set() -> TestResult {
    let mut block = code(THREE, 4, 2);
    assert_eq!(rows(&block, 4, 2)?, vec!["ab  ", "cdef"]);
    let text: &mut dyn TextBufferRenderable = &mut block;
    assert_eq!(text.tab_indicator(), None);
    assert!(!text.truncate());
    assert_eq!(text.text_align(), Align::Start);
    text.set_tab_indicator(Some('>'));
    text.set_tab_indicator_color(Some(Rgba::RED));
    text.set_truncate(true);
    text.set_text_align(Align::End);
    text.set_selection_bg(Some(Rgba::WHITE));
    text.set_selection_fg(Some(Rgba::RED));
    text.set_selectable(false);
    assert_eq!(text.tab_indicator(), Some('>'));
    assert_eq!(text.tab_indicator_color(), Some(Rgba::RED));
    assert!(text.truncate());
    assert_eq!(text.text_align(), Align::End);
    assert_eq!(text.selection_bg(), Some(Rgba::WHITE));
    assert_eq!(text.selection_fg(), Some(Rgba::RED));
    assert_eq!(text.selection(), None);
    Ok(())
}

#[test]
fn colours_and_attributes_read_back_and_reset() -> TestResult {
    let mut block = code(THREE, 4, 2);
    assert_eq!(rows(&block, 4, 2)?, vec!["ab  ", "cdef"]);
    let text: &mut dyn TextBufferRenderable = &mut block;
    assert_eq!(text.fg(), None);
    assert_eq!(text.bg(), None);
    assert_eq!(text.attributes(), TextAttributes::empty());
    text.set_fg(Rgba::RED);
    text.set_bg(Rgba::WHITE);
    text.set_attributes(TextAttributes::BOLD);
    assert_eq!(text.fg(), Some(Rgba::RED));
    assert_eq!(text.bg(), Some(Rgba::WHITE));
    assert_eq!(text.attributes(), TextAttributes::BOLD);
    text.reset_fg();
    text.reset_bg();
    assert_eq!(text.fg(), None);
    assert_eq!(text.bg(), None);
    Ok(())
}

#[test]
fn carried_members_apply_alignment_and_preserve_selection_options() -> TestResult {
    let mut block = code("ab\nlonger line", 6, 2);
    let before = rows(&block, 6, 2)?;
    assert_eq!(before, vec!["ab    ", "longer"]);
    let text: &mut dyn TextBufferRenderable = &mut block;
    text.set_text_align(Align::Center);
    text.set_selection_bg(Some(Rgba::WHITE));
    text.set_selection_fg(Some(Rgba::RED));
    assert_eq!(rows(&block, 6, 2)?, vec!["  ab  ", "longer"]);
    assert_eq!(TextBufferRenderable::line_count(&block), 2);
    Ok(())
}

/// The dark theme's plain-text colour.
const DARK_FOREGROUND: Rgba = Rgba::from_rgb_hex(0x00f8_f8f2);
/// The dark theme's gutter background.
const DARK_GUTTER: Rgba = Rgba::from_rgb_hex(0x0021_222c);
/// The dark theme's keyword colour.
const DARK_KEYWORD: Rgba = Rgba::from_rgb_hex(0x00ff_79c6);
/// Colours set by the caller; no theme uses them.
const SET_FG: Rgba = Rgba::from_rgb_hex(0x0012_3456);
const SET_BG: Rgba = Rgba::from_rgb_hex(0x0033_4455);

/// Draw `code` into a `width` by `height` buffer and return it.
fn drawn(code: &CodeRenderable, width: u32, height: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
    code.render(&mut buffer, 0.0);
    buffer
}

fn cell_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Cell, String> {
    buffer
        .get(x, y)
        .copied()
        .ok_or_else(|| format!("no cell at ({x}, {y})"))
}

/// Rust code without line numbers: `fn` is a keyword, column 2 is a space
/// between tokens and has no token style.
fn rust(content: &str, width: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            filetype: Some("rust".to_owned()),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(width),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

/// Plain code with line numbers, `width` by `height` cells.
fn numbered(content: &str, width: u32, height: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            renderable: RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

#[test]
fn set_fg_colours_plain_text_and_a_keyword_keeps_its_colour() -> TestResult {
    let mut block = rust("fn main", 10);
    let before = drawn(&block, 10, 1);
    assert_eq!(cell_at(&before, 0, 0)?.fg, DARK_KEYWORD);
    assert_eq!(cell_at(&before, 2, 0)?.fg, DARK_FOREGROUND);
    TextBufferRenderable::set_fg(&mut block, SET_FG);
    let after = drawn(&block, 10, 1);
    assert_eq!(cell_at(&after, 2, 0)?.fg, SET_FG);
    assert_eq!(cell_at(&after, 0, 0)?.fg, DARK_KEYWORD);
    assert_eq!(cell_at(&after, 1, 0)?.fg, DARK_KEYWORD);
    Ok(())
}

#[test]
fn reset_fg_restores_the_theme_foreground() -> TestResult {
    let mut block = code("ab", 4, 1);
    let text: &mut dyn TextBufferRenderable = &mut block;
    text.set_fg(SET_FG);
    text.reset_fg();
    assert_eq!(text.fg(), None);
    let after = drawn(&block, 4, 1);
    assert_eq!(cell_at(&after, 0, 0)?.fg, DARK_FOREGROUND);
    assert_eq!(cell_at(&after, 1, 0)?.fg, DARK_FOREGROUND);
    Ok(())
}

#[test]
fn set_bg_fills_the_code_area_and_the_gutter_keeps_its_colour() -> TestResult {
    let mut block = numbered("ab", 10, 2);
    TextBufferRenderable::set_bg(&mut block, SET_BG);
    let after = drawn(&block, 10, 2);
    let content_x = block.view().gutter_width();
    assert!(content_x > 0, "the gutter is shown");
    // A text cell, an empty cell after the text, and an empty row.
    assert_eq!(cell_at(&after, content_x, 0)?.bg, SET_BG);
    assert_eq!(cell_at(&after, 9, 0)?.bg, SET_BG);
    assert_eq!(cell_at(&after, 9, 1)?.bg, SET_BG);
    assert_eq!(cell_at(&after, 0, 0)?.bg, DARK_GUTTER);
    assert_eq!(cell_at(&after, 0, 1)?.bg, DARK_GUTTER);
    TextBufferRenderable::reset_bg(&mut block);
    let reset = drawn(&block, 10, 2);
    assert_eq!(cell_at(&reset, 9, 1)?.bg, Rgba::TRANSPARENT);
    Ok(())
}

#[test]
fn set_attributes_bold_makes_plain_text_bold() -> TestResult {
    let mut block = code("ab", 4, 1);
    let before = drawn(&block, 4, 1);
    assert!(
        !cell_at(&before, 0, 0)?
            .attributes
            .contains(TextAttributes::BOLD)
    );
    TextBufferRenderable::set_attributes(&mut block, TextAttributes::BOLD);
    let after = drawn(&block, 4, 1);
    let first = cell_at(&after, 0, 0)?;
    assert!(first.attributes.contains(TextAttributes::BOLD));
    assert!(
        cell_at(&after, 1, 0)?
            .attributes
            .contains(TextAttributes::BOLD)
    );
    assert_eq!(first.content, CellContent::Char('a'));
    assert_eq!(first.fg, DARK_FOREGROUND);
    Ok(())
}

#[test]
fn a_later_set_theme_keeps_the_fg_override() -> TestResult {
    let mut block = code("ab", 4, 1);
    TextBufferRenderable::set_fg(&mut block, SET_FG);
    block.set_theme(Theme::light());
    let after = drawn(&block, 4, 1);
    assert_eq!(cell_at(&after, 0, 0)?.fg, SET_FG);
    assert_eq!(cell_at(&after, 3, 0)?.bg, Rgba::TRANSPARENT);
    assert_eq!(TextBufferRenderable::fg(&block), Some(SET_FG));
    Ok(())
}

#[test]
fn with_nothing_set_a_row_draws_the_theme_colours() -> TestResult {
    let block = numbered("ab", 8, 1);
    let buffer = drawn(&block, 8, 1);
    let content_x = block.view().gutter_width();
    assert!(content_x > 0 && content_x < 6, "gutter width {content_x}");
    for x in 0..content_x {
        assert_eq!(cell_at(&buffer, x, 0)?.bg, DARK_GUTTER, "gutter cell {x}");
    }
    for x in content_x..8 {
        assert_eq!(
            cell_at(&buffer, x, 0)?.bg,
            Rgba::TRANSPARENT,
            "code cell {x}"
        );
    }
    for x in content_x..content_x + 2 {
        let cell = cell_at(&buffer, x, 0)?;
        assert_eq!(cell.fg, DARK_FOREGROUND, "text cell {x}");
        assert!(!cell.attributes.contains(TextAttributes::BOLD));
    }
    Ok(())
}

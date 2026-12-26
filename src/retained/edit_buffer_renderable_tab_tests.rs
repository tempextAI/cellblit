//! Behaviour tests for the tab indicator of [`EditBufferRenderable`]:
//! `tab_indicator` and `tab_indicator_color`, after upstream's accessors of
//! the same names in `renderables/EditBufferRenderable.ts`. Each drawing test
//! draws an unfocused editor, so no caret is painted, and reads the row.
//!
//! The text is `"a\tb"`. The buffer's tab stops are 4 columns apart, so the
//! tab covers columns 1 to 3 and `b` is drawn at column 4.

use std::error::Error;

use super::*;
use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellContent};
use crate::color::Rgba;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};

type TestResult = Result<(), Box<dyn Error>>;

const TABBED: &str = "a\tb";
const WIDTH: u32 = 10;
const HEIGHT: u32 = 2;
const PLAIN_ROW: &str = "a   b     ";
const ARROW: char = '\u{2192}';

fn sized(width: u32, height: u32, fg: Option<Rgba>) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        fg,
        ..Default::default()
    }
}

fn input_with(value: &str, fg: Option<Rgba>) -> InputRenderable {
    InputRenderable::new(
        "input",
        sized(WIDTH, 1, fg),
        InputOptions {
            value: value.into(),
            ..Default::default()
        },
    )
}

fn area_with(value: &str, fg: Option<Rgba>) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(WIDTH, HEIGHT, fg),
        TextareaOptions {
            common: InputOptions {
                value: value.into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

/// Draw `editor` into a fresh frame and return row 0.
fn draw_row(editor: &dyn EditBufferRenderable) -> Result<Vec<Cell>, Box<dyn Error>> {
    let mut frame = OptimizedBuffer::new(WIDTH, HEIGHT);
    editor.render(&mut frame, 0.0);
    (0..WIDTH)
        .map(|x| {
            frame
                .get(x, 0)
                .copied()
                .ok_or_else(|| "cell out of range".into())
        })
        .collect()
}

fn cell(row: &[Cell], x: usize) -> Result<Cell, Box<dyn Error>> {
    row.get(x)
        .copied()
        .ok_or_else(|| "column out of range".into())
}

/// The characters of a drawn row; a cell without a character reads as a
/// space.
fn row_text(row: &[Cell]) -> String {
    row.iter()
        .map(|cell| match cell.content {
            CellContent::Char(ch) => ch,
            _ => ' ',
        })
        .collect()
}

/// Run `check` against an input and a text area that hold `value`, drawn
/// with the default foreground `fg`.
fn both(
    value: &str,
    fg: Option<Rgba>,
    check: impl Fn(&mut dyn EditBufferRenderable) -> TestResult,
) -> TestResult {
    let mut input = input_with(value, fg);
    let mut area = area_with(value, fg);
    check(&mut input)?;
    check(&mut area)?;
    Ok(())
}

#[test]
fn the_defaults_draw_no_indicator() -> TestResult {
    both(TABBED, None, |editor| {
        assert_eq!(editor.tab_indicator(), None);
        assert_eq!(editor.tab_indicator_color(), None);
        let row = draw_row(editor)?;
        assert_eq!(row_text(&row), PLAIN_ROW);
        Ok(())
    })
}

#[test]
fn the_indicator_and_its_color_read_back() -> TestResult {
    let red = Rgba::from_rgb_u8(255, 0, 0);
    both(TABBED, None, |editor| {
        editor.set_tab_indicator(Some(ARROW));
        editor.set_tab_indicator_color(Some(red));
        assert_eq!(editor.tab_indicator(), Some(ARROW));
        assert_eq!(editor.tab_indicator_color(), Some(red));
        editor.set_tab_indicator_color(None);
        assert_eq!(editor.tab_indicator_color(), None);
        assert_eq!(editor.tab_indicator(), Some(ARROW));
        Ok(())
    })
}

#[test]
fn a_text_area_draws_the_indicator_in_the_first_cell_of_the_tab() -> TestResult {
    let red = Rgba::from_rgb_u8(255, 0, 0);
    let mut area = area_with(TABBED, None);
    area.set_tab_indicator(Some(ARROW));
    area.set_tab_indicator_color(Some(red));
    let row = draw_row(&area)?;
    assert_eq!(row_text(&row), "a\u{2192}  b     ");
    assert_eq!(cell(&row, 1)?.content, CellContent::Char(ARROW));
    assert_eq!(cell(&row, 1)?.fg, red);
    assert_eq!(cell(&row, 2)?.content, CellContent::Char(' '));
    assert_eq!(cell(&row, 3)?.content, CellContent::Char(' '));
    assert_eq!(cell(&row, 4)?.content, CellContent::Char('b'));
    Ok(())
}

#[test]
fn an_input_draws_the_indicator_in_the_first_cell_of_the_tab() -> TestResult {
    let green = Rgba::from_rgb_u8(0, 200, 0);
    let mut input = input_with(TABBED, None);
    input.set_tab_indicator(Some(ARROW));
    input.set_tab_indicator_color(Some(green));
    let row = draw_row(&input)?;
    assert_eq!(row_text(&row), "a\u{2192}  b     ");
    assert_eq!(cell(&row, 1)?.content, CellContent::Char(ARROW));
    assert_eq!(cell(&row, 1)?.fg, green);
    assert_eq!(cell(&row, 4)?.content, CellContent::Char('b'));
    Ok(())
}

#[test]
fn without_a_color_the_indicator_takes_the_default_foreground() -> TestResult {
    let teal = Rgba::from_rgb_u8(0, 128, 128);
    both(TABBED, Some(teal), |editor| {
        editor.set_tab_indicator(Some(ARROW));
        let row = draw_row(editor)?;
        assert_eq!(cell(&row, 1)?.content, CellContent::Char(ARROW));
        assert_eq!(cell(&row, 1)?.fg, teal);
        assert_eq!(cell(&row, 4)?.content, CellContent::Char('b'));
        Ok(())
    })
}

#[test]
fn without_a_color_or_a_default_foreground_the_indicator_is_white() -> TestResult {
    both(TABBED, None, |editor| {
        editor.set_tab_indicator(Some(ARROW));
        let row = draw_row(editor)?;
        assert_eq!(cell(&row, 1)?.content, CellContent::Char(ARROW));
        assert_eq!(cell(&row, 1)?.fg, Rgba::WHITE);
        assert_eq!(cell(&row, 2)?.content, CellContent::Char(' '));
        Ok(())
    })
}

#[test]
fn clearing_the_indicator_draws_the_tab_blank_again() -> TestResult {
    let red = Rgba::from_rgb_u8(255, 0, 0);
    both(TABBED, None, |editor| {
        editor.set_tab_indicator(Some(ARROW));
        editor.set_tab_indicator_color(Some(red));
        let shown = draw_row(editor)?;
        assert_eq!(cell(&shown, 1)?.content, CellContent::Char(ARROW));
        editor.set_tab_indicator(None);
        let cleared = draw_row(editor)?;
        assert_eq!(editor.tab_indicator(), None);
        assert_eq!(cell(&cleared, 1)?.content, CellContent::Char(' '));
        assert_eq!(row_text(&cleared), PLAIN_ROW);
        Ok(())
    })
}

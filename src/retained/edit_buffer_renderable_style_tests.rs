//! Behaviour tests for the style getters and setters of
//! [`EditBufferRenderable`]. Each one sets a value, draws the editor and reads
//! the drawn cells, as upstream's `textColor`, `backgroundColor`,
//! `attributes`, `selectionFg` and `wrapMode` setters in
//! `renderables/EditBufferRenderable.ts` change what the editor draws.
//!
//! Both editors hold "hello world" on row 0, so cell 0 is `h` and the cells
//! from column 11 on are past the text.

use std::error::Error;

use super::*;
use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};
use crate::style::TextAttributes;
use crate::text::WrapMode;

type TestResult = Result<(), Box<dyn Error>>;

const HELLO: &str = "hello world";
const WIDTH: u32 = 20;
const HEIGHT: u32 = 3;

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn input() -> InputRenderable {
    InputRenderable::new(
        "input",
        sized(WIDTH, 1),
        InputOptions {
            value: HELLO.into(),
            ..Default::default()
        },
    )
}

fn area() -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(WIDTH, HEIGHT),
        TextareaOptions {
            common: InputOptions {
                value: HELLO.into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

/// Draw `editor` into a fresh frame and return the cells of row 0.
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

/// Run `check` against a fresh input and a fresh text area.
fn both(check: impl Fn(&mut dyn EditBufferRenderable) -> TestResult) -> TestResult {
    check(&mut input())?;
    check(&mut area())
}

#[test]
fn the_defaults_draw_as_before() -> TestResult {
    both(|editor| {
        let before = draw_row(editor)?;
        // The getter reports the foreground that the text cells draw with.
        assert_eq!(editor.text_color(), Some(cell(&before, 0)?.fg));
        assert_eq!(editor.background_color(), None);
        assert_eq!(editor.selection_fg(), None);
        assert_eq!(editor.attributes(), TextAttributes::empty());
        editor.set_text_color(None);
        editor.set_background_color(None);
        editor.set_selection_fg(None);
        editor.set_attributes(TextAttributes::empty());
        assert_eq!(draw_row(editor)?, before);
        Ok(())
    })
}

#[test]
fn text_color_draws_the_text_cells() -> TestResult {
    let red = Rgba::from_rgb_u8(200, 10, 10);
    both(|editor| {
        let before = draw_row(editor)?;
        editor.set_text_color(Some(red));
        assert_eq!(editor.text_color(), Some(red));
        let row = draw_row(editor)?;
        assert_eq!(cell(&row, 0)?.fg, red);
        assert_eq!(cell(&row, 10)?.fg, red);
        // Upstream `textColor = undefined` goes back to the default.
        editor.set_text_color(None);
        assert_eq!(editor.text_color(), Some(cell(&before, 0)?.fg));
        assert_eq!(draw_row(editor)?, before);
        Ok(())
    })
}

#[test]
fn text_color_survives_set_text() -> TestResult {
    let red = Rgba::from_rgb_u8(200, 10, 10);
    both(|editor| {
        editor.set_text_color(Some(red));
        editor.set_text("other");
        assert_eq!(editor.text_color(), Some(red));
        assert_eq!(cell(&draw_row(editor)?, 0)?.fg, red);
        Ok(())
    })
}

#[test]
fn attributes_draw_on_the_text_cells() -> TestResult {
    let attributes = TextAttributes::BOLD | TextAttributes::UNDERLINE;
    both(|editor| {
        editor.set_attributes(attributes);
        assert_eq!(editor.attributes(), attributes);
        let row = draw_row(editor)?;
        assert!(cell(&row, 0)?.attributes.contains(attributes));
        assert!(cell(&row, 10)?.attributes.contains(attributes));
        Ok(())
    })
}

#[test]
fn background_color_fills_the_cells_past_the_text() -> TestResult {
    let blue = Rgba::from_rgb_u8(10, 10, 200);
    both(|editor| {
        assert_ne!(cell(&draw_row(editor)?, 15)?.bg, blue);
        editor.set_background_color(Some(blue));
        assert_eq!(editor.background_color(), Some(blue));
        assert_eq!(cell(&draw_row(editor)?, 15)?.bg, blue);
        Ok(())
    })
}

#[test]
fn selection_fg_draws_on_selected_cells_only() -> TestResult {
    let green = Rgba::from_rgb_u8(10, 200, 10);
    both(|editor| {
        editor.set_selection(0, 5);
        assert_ne!(cell(&draw_row(editor)?, 1)?.fg, green);
        editor.clear_selection();
        editor.set_selection_fg(Some(green));
        assert_eq!(editor.selection_fg(), Some(green));
        // The style reaches the editor when it draws, and a selection made
        // after that uses it.
        draw_row(editor)?;
        editor.set_selection(0, 5);
        let row = draw_row(editor)?;
        assert_eq!(cell(&row, 1)?.fg, green);
        assert_ne!(cell(&row, 7)?.fg, green);
        Ok(())
    })
}

#[test]
fn set_wrap_mode_rewraps_the_text_area() -> TestResult {
    let mut editor = TextareaRenderable::new(
        "area",
        sized(5, 4),
        TextareaOptions {
            common: InputOptions {
                value: "abcdefghij".into(),
                ..Default::default()
            },
            wrap_mode: WrapMode::None,
            ..Default::default()
        },
    );
    let editor: &mut dyn EditBufferRenderable = &mut editor;
    assert_eq!(editor.wrap_mode(), WrapMode::None);
    assert_eq!(editor.virtual_line_count(), 1);
    editor.set_wrap_mode(WrapMode::Char);
    assert_eq!(editor.wrap_mode(), WrapMode::Char);
    assert_eq!(editor.virtual_line_count(), 2);
    Ok(())
}

#[test]
fn a_single_line_input_stays_unwrapped() -> TestResult {
    // "hello world" is 11 columns in a 5-column input: word wrap would give it
    // more than one visual line.
    let mut editor = InputRenderable::new(
        "narrow",
        sized(5, 1),
        InputOptions {
            value: HELLO.into(),
            ..Default::default()
        },
    );
    let editor: &mut dyn EditBufferRenderable = &mut editor;
    editor.set_wrap_mode(WrapMode::Word);
    assert_eq!(editor.wrap_mode(), WrapMode::None);
    assert_eq!(editor.virtual_line_count(), 1);
    Ok(())
}

//! Behaviour tests for the cursor and scroll settings of
//! [`EditBufferRenderable`]: `show_cursor`, `cursor_style`, `scroll_margin`
//! and `scroll_speed`, after upstream's accessors of the same names in
//! `renderables/EditBufferRenderable.ts`. Each drawing test focuses the
//! editor, draws it, and reads the drawn cells or the scroll offset.
//!
//! The caret drawn by default is a cell with a white background
//! (`Rgba::WHITE`, the fallback cursor color).

use std::error::Error;

use super::*;
use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellContent};
use crate::color::Rgba;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};
use crate::style::TextAttributes;
use crate::terminal::CursorStyle;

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

fn input_with(width: u32, value: &str, placeholder: &str) -> InputRenderable {
    InputRenderable::new(
        "input",
        sized(width, 1),
        InputOptions {
            value: value.into(),
            placeholder: placeholder.into(),
            ..Default::default()
        },
    )
}

fn area_with(width: u32, height: u32, value: &str, placeholder: &str) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(width, height),
        TextareaOptions {
            common: InputOptions {
                value: value.into(),
                placeholder: placeholder.into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

/// Draw `editor` into a fresh `width` by `height` frame and return row `y`.
fn draw_row_of(
    editor: &dyn EditBufferRenderable,
    width: u32,
    height: u32,
    y: u32,
) -> Result<Vec<Cell>, Box<dyn Error>> {
    let mut frame = OptimizedBuffer::new(width, height);
    editor.render(&mut frame, 0.0);
    (0..width)
        .map(|x| {
            frame
                .get(x, y)
                .copied()
                .ok_or_else(|| "cell out of range".into())
        })
        .collect()
}

fn draw_row(editor: &dyn EditBufferRenderable) -> Result<Vec<Cell>, Box<dyn Error>> {
    draw_row_of(editor, WIDTH, HEIGHT, 0)
}

fn cell(row: &[Cell], x: usize) -> Result<Cell, Box<dyn Error>> {
    row.get(x)
        .copied()
        .ok_or_else(|| "column out of range".into())
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-6
}

/// Run `check` against a focused input and a focused text area that hold
/// `value`, each with the cursor at offset 0.
fn both_focused(
    value: &str,
    placeholder: &str,
    check: impl Fn(&mut dyn EditBufferRenderable) -> TestResult,
) -> TestResult {
    let mut input = input_with(WIDTH, value, placeholder);
    let mut area = area_with(WIDTH, HEIGHT, value, placeholder);
    for editor in [
        &mut input as &mut dyn EditBufferRenderable,
        &mut area as &mut dyn EditBufferRenderable,
    ] {
        editor.focus();
        editor.set_cursor_offset(0);
        check(editor)?;
    }
    Ok(())
}

#[test]
fn the_defaults_keep_the_block_caret() -> TestResult {
    both_focused(HELLO, "", |editor| {
        assert!(editor.show_cursor());
        assert_eq!(editor.cursor_style(), CursorStyle::Block);
        assert!(close(editor.scroll_margin(), 0.1));
        assert!(close(editor.scroll_speed(), 16.0));
        let row = draw_row(editor)?;
        let caret = cell(&row, 0)?;
        assert_eq!(caret.content, CellContent::Char('h'));
        assert_eq!(caret.bg, Rgba::WHITE);
        assert_ne!(cell(&row, 1)?.bg, Rgba::WHITE);
        Ok(())
    })
}

#[test]
fn show_cursor_false_stops_the_caret_being_drawn() -> TestResult {
    both_focused(HELLO, "", |editor| {
        editor.set_show_cursor(false);
        assert!(!editor.show_cursor());
        let row = draw_row(editor)?;
        let hidden = cell(&row, 0)?;
        assert_eq!(hidden.content, CellContent::Char('h'));
        assert_ne!(hidden.bg, Rgba::WHITE);
        assert_eq!(hidden.bg, cell(&row, 1)?.bg);

        editor.set_show_cursor(true);
        assert_eq!(cell(&draw_row(editor)?, 0)?.bg, Rgba::WHITE);
        Ok(())
    })
}

#[test]
fn show_cursor_false_leaves_the_placeholder_as_drawn() -> TestResult {
    both_focused("", "type", |editor| {
        editor.set_show_cursor(false);
        let first = cell(&draw_row(editor)?, 0)?;
        assert_eq!(first.content, CellContent::Char('t'));
        assert_ne!(first.bg, Rgba::WHITE);
        assert!(first.attributes.contains(TextAttributes::DIM));

        editor.set_show_cursor(true);
        assert_eq!(cell(&draw_row(editor)?, 0)?.bg, Rgba::WHITE);
        Ok(())
    })
}

#[test]
fn underline_cursor_style_underlines_the_caret_cell() -> TestResult {
    let red = Rgba::from_rgb_u8(255, 0, 0);
    both_focused(HELLO, "", |editor| {
        editor.set_cursor_style(CursorStyle::Underline);
        editor.set_cursor_color(Some(red));
        assert_eq!(editor.cursor_style(), CursorStyle::Underline);
        let row = draw_row(editor)?;
        let caret = cell(&row, 0)?;
        assert_eq!(caret.content, CellContent::Char('h'));
        assert!(caret.attributes.contains(TextAttributes::UNDERLINE));
        assert_eq!(caret.fg, red);
        assert_ne!(caret.bg, red);
        assert!(
            !cell(&row, 1)?
                .attributes
                .contains(TextAttributes::UNDERLINE)
        );
        Ok(())
    })
}

#[test]
fn bar_cursor_style_draws_the_block_caret() -> TestResult {
    both_focused(HELLO, "", |editor| {
        editor.set_cursor_style(CursorStyle::Bar);
        assert_eq!(editor.cursor_style(), CursorStyle::Bar);
        let caret = cell(&draw_row(editor)?, 0)?;
        assert_eq!(caret.bg, Rgba::WHITE);
        assert!(!caret.attributes.contains(TextAttributes::UNDERLINE));
        Ok(())
    })
}

/// Twenty lines `l0` to `l19` in an area eight rows high, with the cursor
/// put on line 7 (the last visible row before scrolling).
fn scrolled_area(margin: Option<f32>) -> Result<(u32, Vec<Cell>), Box<dyn Error>> {
    let text = (0..20)
        .map(|n| format!("l{n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut area = area_with(10, 8, &text, "");
    if let Some(margin) = margin {
        area.set_scroll_margin(margin);
    }
    EditBufferRenderable::goto_line(&mut area, 7);
    let row = draw_row_of(&area, 10, 8, 0)?;
    Ok((EditBufferRenderable::scroll_y(&area), row))
}

#[test]
fn scroll_margin_keeps_rows_below_the_cursor_in_the_area() -> TestResult {
    // Default 0.1 of 8 rows rounds up to 1 row: line 7 scrolls the view by 1.
    let (scroll_y, row) = scrolled_area(None)?;
    assert_eq!(scroll_y, 1);
    assert_eq!(cell(&row, 1)?.content, CellContent::Char('1'));

    // 0.25 of 8 rows is 2 rows: line 7 scrolls the view by 2.
    let (scroll_y, row) = scrolled_area(Some(0.25))?;
    assert_eq!(scroll_y, 2);
    assert_eq!(cell(&row, 0)?.content, CellContent::Char('l'));
    assert_eq!(cell(&row, 1)?.content, CellContent::Char('2'));
    Ok(())
}

/// A 10-cell input holding `a` to `t` with the cursor at the end, returning
/// the first drawn cell.
fn scrolled_input(margin: Option<f32>) -> Result<Cell, Box<dyn Error>> {
    let mut input = input_with(10, "abcdefghijklmnopqrst", "");
    if let Some(margin) = margin {
        input.set_scroll_margin(margin);
    }
    input.set_cursor_offset(20);
    cell(&draw_row_of(&input, 10, 1, 0)?, 0)
}

#[test]
fn scroll_margin_keeps_columns_before_the_cursor_in_the_input() -> TestResult {
    // Default 0.1 of 10 cells is 1 cell: the view starts at `m` (column 12).
    assert_eq!(scrolled_input(None)?.content, CellContent::Char('m'));
    // 0.5 of 10 cells is 5 cells: the view starts at `q` (column 16).
    assert_eq!(scrolled_input(Some(0.5))?.content, CellContent::Char('q'));
    Ok(())
}

#[test]
fn scroll_margin_is_held_between_zero_and_half() -> TestResult {
    both_focused(HELLO, "", |editor| {
        editor.set_scroll_margin(0.9);
        assert!(close(editor.scroll_margin(), 0.5));
        editor.set_scroll_margin(-1.0);
        assert!(close(editor.scroll_margin(), 0.0));
        Ok(())
    })
}

#[test]
fn scroll_speed_is_kept_and_never_negative() -> TestResult {
    both_focused(HELLO, "", |editor| {
        editor.set_scroll_speed(4.0);
        assert!(close(editor.scroll_speed(), 4.0));
        editor.set_scroll_speed(-3.0);
        assert!(close(editor.scroll_speed(), 0.0));
        Ok(())
    })
}

// Focused colors of the text area, after upstream `updateColors`, `focus`
// and `blur` in `renderables/Textarea.ts`. Each draw starts from a 10 by 2
// frame cleared to black. Cell (5, 1) is past the text "ab", so only the
// fill reaches it.

const FOCUS_WIDTH: u32 = 10;
const FOCUS_HEIGHT: u32 = 2;

fn focus_area() -> TextareaRenderable {
    area_with(FOCUS_WIDTH, FOCUS_HEIGHT, "ab", "")
}

/// Draw `area` into a 10 by 2 frame cleared to black and return cell
/// `(x, y)`.
fn focus_cell(area: &TextareaRenderable, x: u32, y: u32) -> Result<Cell, Box<dyn Error>> {
    let mut frame = OptimizedBuffer::new(FOCUS_WIDTH, FOCUS_HEIGHT);
    frame.clear(Rgba::BLACK);
    crate::retained::Renderable::render(area, &mut frame, 0.0);
    frame
        .get(x, y)
        .copied()
        .ok_or_else(|| "cell out of range".into())
}

/// The background drawn at (5, 1), which only the fill reaches.
fn fill_of(area: &TextareaRenderable) -> Result<Rgba, Box<dyn Error>> {
    Ok(focus_cell(area, 5, 1)?.bg)
}

#[test]
fn focused_background_color_is_drawn_only_while_focused() -> TestResult {
    let unfocused = Rgba::from_rgb_u8(10, 20, 30);
    let focused = Rgba::from_rgb_u8(40, 50, 60);
    let mut area = focus_area();
    EditBufferRenderable::set_background_color(&mut area, Some(unfocused));
    area.set_focused_background_color(Some(focused));
    assert_eq!(area.focused_background_color(), Some(focused));
    assert_eq!(fill_of(&area)?, unfocused);
    area.focus();
    assert_eq!(fill_of(&area)?, focused);
    area.blur();
    assert_eq!(fill_of(&area)?, unfocused);
    Ok(())
}

#[test]
fn focused_background_falls_back_to_the_background_color() -> TestResult {
    let unfocused = Rgba::from_rgb_u8(10, 20, 30);
    let mut area = focus_area();
    EditBufferRenderable::set_background_color(&mut area, Some(unfocused));
    assert_eq!(area.focused_background_color(), None);
    assert_eq!(fill_of(&area)?, unfocused);
    area.focus();
    assert_eq!(fill_of(&area)?, unfocused);
    area.blur();
    assert_eq!(fill_of(&area)?, unfocused);
    Ok(())
}

#[test]
fn focused_text_color_is_drawn_only_while_focused() -> TestResult {
    let red = Rgba::from_rgb_u8(200, 0, 0);
    let green = Rgba::from_rgb_u8(0, 200, 0);
    let mut area = focus_area();
    EditBufferRenderable::set_cursor_offset(&mut area, 0);
    EditBufferRenderable::set_text_color(&mut area, Some(red));
    area.set_focused_text_color(Some(green));
    assert_eq!(area.focused_text_color(), Some(green));
    let unfocused = focus_cell(&area, 1, 0)?;
    assert_eq!(unfocused.content, CellContent::Char('b'));
    assert_eq!(unfocused.fg, red);

    // The caret is at (0, 0), so (1, 0) has no caret styling.
    area.focus();
    let focused = focus_cell(&area, 1, 0)?;
    assert_eq!(focused.content, CellContent::Char('b'));
    assert_eq!(focused.fg, green);
    assert_eq!(EditBufferRenderable::text_color(&area), Some(red));

    area.blur();
    assert_eq!(focus_cell(&area, 1, 0)?.fg, red);
    Ok(())
}

#[test]
fn background_set_while_focused_is_drawn_after_blur() -> TestResult {
    let unfocused = Rgba::from_rgb_u8(10, 20, 30);
    let focused = Rgba::from_rgb_u8(40, 50, 60);
    let later = Rgba::from_rgb_u8(1, 2, 3);
    let mut area = focus_area();
    EditBufferRenderable::set_background_color(&mut area, Some(unfocused));
    area.set_focused_background_color(Some(focused));
    area.focus();
    assert_eq!(
        EditBufferRenderable::background_color(&area),
        Some(unfocused)
    );
    EditBufferRenderable::set_background_color(&mut area, Some(later));
    assert_eq!(fill_of(&area)?, focused);
    area.blur();
    assert_eq!(fill_of(&area)?, later);
    Ok(())
}

#[test]
fn no_colors_set_draws_no_fill_focused_or_not() -> TestResult {
    let mut area = focus_area();
    assert_eq!(area.focused_background_color(), None);
    assert_eq!(area.focused_text_color(), None);
    assert_eq!(fill_of(&area)?, Rgba::BLACK);
    area.focus();
    assert_eq!(fill_of(&area)?, Rgba::BLACK);
    area.blur();
    assert_eq!(fill_of(&area)?, Rgba::BLACK);
    Ok(())
}

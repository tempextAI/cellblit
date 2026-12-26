//! Behaviour tests for the highlight methods of [`EditBufferRenderable`].
//! Each one adds or removes highlights, draws the editor and reads the drawn
//! cells, as upstream's `addHighlight`, `removeHighlightsByRef` and related
//! methods in `src/renderables/EditBufferRenderable.ts` of `anomalyco/opentui`
//! change what the editor draws.
//!
//! The text area holds "ab" on row 0 and "cd" on row 1.

use std::error::Error;
use std::sync::Arc;

use super::*;
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::highlight::SyntaxStyleRegistry;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};
use crate::style::Style;
use crate::text::Highlight;

type TestResult = Result<(), Box<dyn Error>>;

const WIDTH: u32 = 10;
const HEIGHT: u32 = 3;
const BASE: Rgba = Rgba::from_rgb_u8(1, 2, 3);
const RED: Rgba = Rgba::from_rgb_u8(200, 10, 10);
const GREEN: Rgba = Rgba::from_rgb_u8(10, 200, 10);

fn sized(height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(WIDTH),
        height: Some(height),
        ..Default::default()
    }
}

/// A registry with red as style 1 and green as style 2.
fn registry() -> (Arc<SyntaxStyleRegistry>, u32, u32) {
    let mut registry = SyntaxStyleRegistry::new();
    let red = registry.register("red", Style::fg(RED));
    let green = registry.register("green", Style::fg(GREEN));
    (Arc::new(registry), red, green)
}

/// A text area with "ab" and "cd", the base colour and the registry set.
fn area() -> (TextareaRenderable, u32, u32) {
    let mut area = TextareaRenderable::new(
        "area",
        sized(HEIGHT),
        TextareaOptions {
            common: InputOptions {
                value: "ab\ncd".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let (styles, red, green) = registry();
    area.set_text_color(Some(BASE));
    area.set_syntax_style(styles);
    (area, red, green)
}

/// Draw `editor` into a fresh frame and return the foreground at `(x, y)`
/// for each listed cell.
fn fgs(
    editor: &dyn EditBufferRenderable,
    cells: &[(u32, u32)],
) -> Result<Vec<Rgba>, Box<dyn Error>> {
    let mut frame = OptimizedBuffer::new(WIDTH, HEIGHT);
    editor.render(&mut frame, 0.0);
    cells
        .iter()
        .map(|&(x, y)| {
            frame
                .get(x, y)
                .map(|cell| cell.fg)
                .ok_or_else(|| "cell out of range".into())
        })
        .collect()
}

#[test]
fn line_highlight_draws_its_foreground() -> TestResult {
    let (mut area, red, _) = area();
    area.add_highlight(0, Highlight::new(0, 1, red).with_ref(5));
    let drawn = fgs(&area, &[(0, 0), (1, 0), (0, 1)])?;
    assert_eq!(drawn.first(), Some(&RED));
    assert_eq!(drawn.get(1), Some(&BASE));
    assert_eq!(drawn.get(2), Some(&BASE));
    Ok(())
}

#[test]
fn remove_highlights_by_ref_keeps_other_refs() -> TestResult {
    let (mut area, red, green) = area();
    area.add_highlight(0, Highlight::new(0, 1, red).with_ref(5));
    area.add_highlight(1, Highlight::new(0, 1, green).with_ref(6));
    assert_eq!(fgs(&area, &[(0, 0)])?, vec![RED]);
    area.remove_highlights_by_ref(5);
    let drawn = fgs(&area, &[(0, 0), (0, 1), (1, 1)])?;
    assert_eq!(drawn.first(), Some(&BASE));
    assert_eq!(drawn.get(1), Some(&GREEN));
    assert_eq!(drawn.get(2), Some(&BASE));
    Ok(())
}

#[test]
fn clear_line_highlights_clears_one_line() -> TestResult {
    let (mut area, red, green) = area();
    area.add_highlight(0, Highlight::new(0, 2, red).with_ref(5));
    area.add_highlight(1, Highlight::new(0, 2, green).with_ref(5));
    area.clear_line_highlights(0);
    let drawn = fgs(&area, &[(0, 0), (1, 0), (0, 1), (1, 1)])?;
    assert_eq!(drawn.get(..2), Some(&[BASE, BASE][..]));
    assert_eq!(drawn.get(2..), Some(&[GREEN, GREEN][..]));
    assert!(
        area.line_highlights(0).is_empty(),
        "expected empty, got {:?}",
        area.line_highlights(0)
    );
    assert_eq!(area.line_highlights(1).len(), 1);
    Ok(())
}

#[test]
fn line_highlights_reads_back_the_values() -> TestResult {
    let (mut area, _, green) = area();
    area.add_highlight(1, Highlight::new(0, 2, green).with_priority(3).with_ref(7));
    let read = area.line_highlights(1);
    let first = read.first().ok_or("no highlight on line 1")?;
    assert_eq!(read.len(), 1);
    assert_eq!((first.start, first.end), (0, 2));
    assert_eq!(first.style_id, green);
    assert_eq!(first.hl_ref, Some(7));
    assert_eq!(first.priority, Some(3));
    Ok(())
}

#[test]
fn char_range_highlight_crosses_a_line_break() -> TestResult {
    let (mut area, red, _) = area();
    // Characters 1..4 are "b", the line break and "c".
    area.add_highlight_by_char_range(Highlight::new(1, 4, red).with_ref(5));
    let drawn = fgs(&area, &[(0, 0), (1, 0), (0, 1), (1, 1)])?;
    assert_eq!(drawn.first(), Some(&BASE));
    assert_eq!(drawn.get(1), Some(&RED));
    assert_eq!(drawn.get(2), Some(&RED));
    assert_eq!(drawn.get(3), Some(&BASE));
    Ok(())
}

#[test]
fn syntax_style_round_trips() -> TestResult {
    let (mut area, _, _) = area();
    let (first, _, _) = registry();
    let (second, _, _) = registry();
    area.set_syntax_style(Arc::clone(&first));
    let read = area.syntax_style().ok_or("no syntax style after set")?;
    assert!(Arc::ptr_eq(&read, &first));
    area.set_syntax_style(Arc::clone(&second));
    let read = area.syntax_style().ok_or("no syntax style after reset")?;
    assert!(Arc::ptr_eq(&read, &second));
    assert!(!Arc::ptr_eq(&read, &first));
    Ok(())
}

#[test]
fn input_line_highlight_draws_its_foreground() -> TestResult {
    let mut input = InputRenderable::new(
        "input",
        sized(1),
        InputOptions {
            value: "hello".into(),
            ..Default::default()
        },
    );
    let (styles, red, _) = registry();
    input.set_text_color(Some(BASE));
    input.set_syntax_style(styles);
    input.add_highlight(0, Highlight::new(1, 3, red).with_ref(5));
    let drawn = fgs(&input, &[(0, 0), (1, 0), (2, 0), (3, 0)])?;
    assert_eq!(drawn.first(), Some(&BASE));
    assert_eq!(drawn.get(1..3), Some(&[RED, RED][..]));
    assert_eq!(drawn.get(3), Some(&BASE));
    Ok(())
}

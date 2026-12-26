//! Behaviour of the retained arrow node, upstream `ArrowRenderable`
//! (`ScrollBar.ts:307-423`, @opentui/core 0.5.14). Approved for
//!  piece 1 by the operator on 2026-10-21.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    ArrowChars, ArrowDirection, ArrowOptions, ArrowRenderable, Renderable, RenderableOptions,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn at(left: i32, top: i32) -> RenderableOptions {
    RenderableOptions {
        left,
        top,
        ..RenderableOptions::default()
    }
}

fn glyph_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<CellContent, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.content)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn draw(arrow: &ArrowRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(10, 5);
    arrow.render(&mut buffer, 0.0);
    buffer
}

#[test]
fn up_arrow_draws_one_white_cell_and_nothing_else() -> TestResult {
    let arrow =
        ArrowRenderable::new(ArrowOptions::new(ArrowDirection::Up).with_renderable(at(2, 3)));
    let buffer = draw(&arrow);
    let fresh = OptimizedBuffer::new(10, 5);
    let cell = buffer.get(2, 3).ok_or("arrow cell out of range")?;
    let before = fresh.get(2, 3).ok_or("fresh cell out of range")?;
    assert_eq!(cell.content, CellContent::Char('▲'));
    assert_eq!(cell.fg, Rgba::new(1.0, 1.0, 1.0, 1.0));
    assert_eq!(cell.bg, before.bg, "transparent background shows through");
    let mut changed = Vec::new();
    for y in 0..5 {
        for x in 0..10 {
            if (x, y) == (2, 3) {
                continue;
            }
            if buffer.get(x, y) != fresh.get(x, y) {
                changed.push((x, y));
            }
        }
    }
    assert!(changed.is_empty(), "other cells changed: {changed:?}");
    Ok(())
}

#[test]
fn each_direction_draws_its_default_glyph() -> TestResult {
    let cases = [
        (ArrowDirection::Down, '▼'),
        (ArrowDirection::Left, '◀'),
        (ArrowDirection::Right, '▶'),
    ];
    for (direction, glyph) in cases {
        let arrow = ArrowRenderable::new(ArrowOptions::new(direction).with_renderable(at(0, 0)));
        assert_eq!(arrow.direction(), direction);
        let buffer = draw(&arrow);
        assert_eq!(glyph_at(&buffer, 0, 0)?, CellContent::Char(glyph));
        assert_ne!(glyph_at(&buffer, 1, 0)?, CellContent::Char(glyph));
    }
    Ok(())
}

#[test]
fn arrow_chars_merge_into_the_current_set() -> TestResult {
    let mut arrow = ArrowRenderable::new(
        ArrowOptions::new(ArrowDirection::Up)
            .with_renderable(at(1, 1))
            .with_arrow_chars(ArrowChars {
                up: Some("^".to_owned()),
                ..ArrowChars::default()
            }),
    );
    arrow.set_arrow_chars(ArrowChars {
        down: Some("v".to_owned()),
        ..ArrowChars::default()
    });
    assert_eq!(glyph_at(&draw(&arrow), 1, 1)?, CellContent::Char('^'));
    arrow.set_direction(ArrowDirection::Down);
    assert_eq!(arrow.direction(), ArrowDirection::Down);
    assert_eq!(glyph_at(&draw(&arrow), 1, 1)?, CellContent::Char('v'));
    arrow.set_direction(ArrowDirection::Left);
    assert_eq!(glyph_at(&draw(&arrow), 1, 1)?, CellContent::Char('◀'));
    Ok(())
}

#[test]
fn width_defaults_to_the_glyph_width_unless_given() -> TestResult {
    let default = ArrowRenderable::new(ArrowOptions::new(ArrowDirection::Right));
    assert_eq!(default.state.width, Some(1));
    let given = ArrowRenderable::new(ArrowOptions::new(ArrowDirection::Right).with_renderable(
        RenderableOptions {
            width: Some(3),
            ..RenderableOptions::default()
        },
    ));
    assert_eq!(given.state.width, Some(3));
    // Upstream tests `!options.width`, so a width of 0 counts as unset.
    let zero = ArrowRenderable::new(ArrowOptions::new(ArrowDirection::Right).with_renderable(
        RenderableOptions {
            width: Some(0),
            ..RenderableOptions::default()
        },
    ));
    assert_eq!(zero.state.width, Some(1));
    assert_eq!(default.state.height, None);
    Ok(())
}

#[test]
fn foreground_color_setter_marks_dirty_and_draws_the_new_color() -> TestResult {
    let mut arrow =
        ArrowRenderable::new(ArrowOptions::new(ArrowDirection::Up).with_renderable(at(4, 2)));
    arrow.state.dirty = false;
    let red = Rgba::from_rgb_hex(0xff0000);
    arrow.set_foreground_color(red);
    assert!(arrow.is_dirty(), "the setter marks the node dirty");
    assert_eq!(arrow.foreground_color(), red);
    let buffer = draw(&arrow);
    let cell = buffer.get(4, 2).ok_or("arrow cell out of range")?;
    assert_eq!(cell.fg, red);
    assert_eq!(cell.content, CellContent::Char('▲'));
    Ok(())
}

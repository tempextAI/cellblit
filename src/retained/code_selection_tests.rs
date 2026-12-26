//! Selection on [`CodeRenderable`], driven through the renderer hooks.

use std::error::Error;

use super::super::CodeRenderable;
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::{Renderable, RenderableOptions};
use crate::retained::selection::LocalSelectionBounds;
use crate::retained::text_buffer::TextBufferRenderable;
use crate::style::TextAttributes;
use crate::text::{SelectionBehavior, WrapMode};

type TestResult = Result<(), Box<dyn Error>>;

const SOURCE: &str = "let a = 1;\nlet b = 2;";

fn block() -> CodeRenderable {
    CodeRenderable::from_content("code", SOURCE, None, RenderableOptions::default())
}

fn drawn(block: &CodeRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(20, 4);
    block.render(&mut buffer, 0.0);
    buffer
}

fn bounds(anchor: (i32, i32), focus: (i32, i32), is_start: bool) -> LocalSelectionBounds {
    LocalSelectionBounds {
        anchor_x: anchor.0,
        anchor_y: anchor.1,
        focus_x: focus.0,
        focus_y: focus.1,
        is_start,
        is_dragging: true,
        behavior: SelectionBehavior::Cell,
    }
}

fn attributes_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<TextAttributes, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.attributes)
        .ok_or_else(|| format!("no cell at ({x}, {y})"))
}

/// Select from (7, 0) to (8, 1): the 'a' on the first line to the space
/// after 'b' on the second, with a three-cell gutter.
fn select_sample(block: &mut CodeRenderable) -> bool {
    let start = bounds((7, 0), (7, 0), true);
    block.on_selection_changed(Some(&start));
    let drag = bounds((7, 0), (8, 1), false);
    block.on_selection_changed(Some(&drag))
}

#[test]
fn code_is_not_selectable_by_default() -> TestResult {
    let block = block();
    let buffer = drawn(&block);
    assert!(!block.selectable());
    assert!(!block.should_start_selection(7, 0));
    assert_eq!(TextBufferRenderable::selection(&block), None);
    assert_eq!(attributes_at(&buffer, 7, 0)?, TextAttributes::empty());
    Ok(())
}

#[test]
fn a_drag_selects_chars_across_lines() -> TestResult {
    let mut block = block();
    TextBufferRenderable::set_selectable(&mut block, true);
    let _ = drawn(&block);
    assert!(block.selectable());
    assert!(block.should_start_selection(7, 0));
    assert!(
        !block.should_start_selection(1, 0),
        "the gutter starts nothing"
    );
    assert!(select_sample(&mut block));
    assert!(block.has_selection());
    assert_eq!(TextBufferRenderable::selection(&block), Some((4, 16)));
    let text = block.selection_text().ok_or("no selection text")?;
    assert_eq!(text, "a = 1;\nlet b");
    Ok(())
}

#[test]
fn selected_code_cells_draw_inverse_and_the_gutter_does_not() -> TestResult {
    let mut block = block();
    TextBufferRenderable::set_selectable(&mut block, true);
    let _ = drawn(&block);
    assert!(select_sample(&mut block));
    let buffer = drawn(&block);
    assert!(attributes_at(&buffer, 7, 0)?.contains(TextAttributes::INVERSE));
    assert!(attributes_at(&buffer, 12, 0)?.contains(TextAttributes::INVERSE));
    assert!(attributes_at(&buffer, 3, 1)?.contains(TextAttributes::INVERSE));
    assert!(attributes_at(&buffer, 7, 1)?.contains(TextAttributes::INVERSE));
    assert_eq!(attributes_at(&buffer, 6, 0)?, TextAttributes::empty());
    assert_eq!(attributes_at(&buffer, 8, 1)?, TextAttributes::empty());
    assert_eq!(attributes_at(&buffer, 0, 1)?, TextAttributes::empty());
    assert_eq!(attributes_at(&buffer, 1, 1)?, TextAttributes::empty());
    assert_eq!(attributes_at(&buffer, 2, 1)?, TextAttributes::empty());
    Ok(())
}

#[test]
fn a_set_selection_background_replaces_inverse() -> TestResult {
    let mut block = block();
    let red = Rgba::rgb(1.0, 0.0, 0.0);
    TextBufferRenderable::set_selectable(&mut block, true);
    TextBufferRenderable::set_selection_bg(&mut block, Some(red));
    let _ = drawn(&block);
    assert!(select_sample(&mut block));
    let buffer = drawn(&block);
    let cell = buffer.get(7, 0).ok_or("no cell at (7, 0)")?;
    assert_eq!(cell.bg, red);
    assert!(!cell.attributes.contains(TextAttributes::INVERSE));
    let gutter = buffer.get(1, 1).ok_or("no cell at (1, 1)")?;
    assert_ne!(gutter.bg, red);
    Ok(())
}

#[test]
fn clearing_the_selection_restores_plain_cells() -> TestResult {
    let mut block = block();
    TextBufferRenderable::set_selectable(&mut block, true);
    let _ = drawn(&block);
    assert!(select_sample(&mut block));
    block.clear_selection();
    let buffer = drawn(&block);
    assert!(!block.has_selection());
    assert_eq!(block.selection_text(), None);
    assert_eq!(TextBufferRenderable::selection(&block), None);
    assert_eq!(attributes_at(&buffer, 7, 0)?, TextAttributes::empty());
    assert_eq!(attributes_at(&buffer, 7, 1)?, TextAttributes::empty());
    Ok(())
}

#[test]
fn a_wrap_mode_turns_selection_off() -> TestResult {
    let mut block = block();
    TextBufferRenderable::set_selectable(&mut block, true);
    block.set_wrap_mode(WrapMode::Word);
    let buffer = drawn(&block);
    assert!(block.selectable());
    assert!(!block.should_start_selection(7, 0));
    assert!(!select_sample(&mut block));
    assert_eq!(TextBufferRenderable::selection(&block), None);
    assert_eq!(attributes_at(&buffer, 7, 0)?, TextAttributes::empty());
    Ok(())
}

#[test]
fn selection_follows_sideways_scroll() -> TestResult {
    let mut block = CodeRenderable::from_content(
        "code",
        "0123456789abcdefghijklmn",
        None,
        RenderableOptions::default(),
    );
    TextBufferRenderable::set_selectable(&mut block, true);
    // The first draw sets the viewport that sideways scroll is measured in.
    let _ = drawn(&block);
    TextBufferRenderable::set_scroll_x(&mut block, 4);
    assert_eq!(TextBufferRenderable::scroll_x(&block), 4);

    // The first code cell (x = 3) now shows '4'; select it and the next two.
    block.on_selection_changed(Some(&bounds((3, 0), (3, 0), true)));
    assert!(block.on_selection_changed(Some(&bounds((3, 0), (6, 0), false))));
    assert_eq!(TextBufferRenderable::selection(&block), Some((4, 7)));
    assert_eq!(block.selection_text().as_deref(), Some("456"));

    let buffer = drawn(&block);
    assert_eq!(attributes_at(&buffer, 3, 0)?, TextAttributes::INVERSE);
    assert_eq!(attributes_at(&buffer, 5, 0)?, TextAttributes::INVERSE);
    assert_eq!(attributes_at(&buffer, 6, 0)?, TextAttributes::empty());
    assert_eq!(attributes_at(&buffer, 2, 0)?, TextAttributes::empty());
    Ok(())
}

#[test]
fn selection_replaces_only_explicit_colour_planes() -> TestResult {
    use crate::cell::{Ansi16Color, Cell, CellColorIntent};
    use crate::style::Style;

    let selection_bg = Rgba::from_rgb_u8(20, 30, 40);
    for (bg, fg) in [
        (None, None),
        (None, Some(Rgba::WHITE)),
        (Some(selection_bg), None),
        (Some(selection_bg), Some(Rgba::WHITE)),
    ] {
        let mut block = block();
        TextBufferRenderable::set_selectable(&mut block, true);
        TextBufferRenderable::set_selection_bg(&mut block, bg);
        TextBufferRenderable::set_selection_fg(&mut block, fg);
        let mut buffer = drawn(&block);
        assert!(select_sample(&mut block));
        let mut original = Cell::new('a', Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK));
        original.fg_intent = CellColorIntent::Named(Ansi16Color::White);
        original.bg_intent = CellColorIntent::Default;
        buffer.set(7, 0, original);
        buffer.set(6, 0, original);
        block.draw_selection(&block.view.borrow(), &mut buffer);
        let selected = buffer.get(7, 0).ok_or("missing selected cell")?;
        let expected_fg_intent = if bg.is_some() && fg.is_some() {
            CellColorIntent::Rgba
        } else {
            original.fg_intent
        };
        let expected_bg = bg.map_or((Rgba::BLACK, original.bg_intent), |color| {
            (color, CellColorIntent::Rgba)
        });
        assert_eq!(
            (selected.fg, selected.fg_intent),
            (Rgba::WHITE, expected_fg_intent)
        );
        assert_eq!((selected.bg, selected.bg_intent), expected_bg);
        assert_eq!(
            selected.attributes.contains(TextAttributes::INVERSE),
            bg.is_none()
        );
        assert_eq!(buffer.get(6, 0), Some(&original), "outside the selection");
    }
    Ok(())
}

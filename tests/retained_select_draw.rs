//! Behaviour tests for `SelectRenderable` drawing.
//! Every expected cell is traced by hand from upstream `Select.ts:171-248`
//! (`@opentui/core` 0.5.14). Approved by the operator on 2026-10-21.
//!
//! Setup: a 20x6 node at (0, 0), entries A to E with descriptions a to e,
//! unfocused. With descriptions each entry takes 2 rows, so 3 entries are
//! visible. The buffer is cleared to `PRIOR` first, so a cell the node does
//! not fill keeps that background. Glyph positions assume the default width
//! method, one cell for each glyph (lead ruling 12).

use std::error::Error;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    Renderable, RenderableOptions, SelectOption, SelectRenderable, SelectRenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// The background the buffer holds before the node draws.
const PRIOR: Rgba = Rgba::from_rgb_u8(9, 9, 9);
/// Upstream `selectedBackgroundColor` default, `#334455`.
const SELECTED_BG: Rgba = Rgba::from_rgb_u8(51, 68, 85);
/// Upstream `selectedTextColor` default, `#FFFF00`.
const SELECTED_TEXT: Rgba = Rgba::from_rgb_u8(255, 255, 0);
/// Upstream `textColor` default, `#FFFFFF`.
const TEXT: Rgba = Rgba::from_rgb_u8(255, 255, 255);
/// Upstream `descriptionColor` default, `#888888`.
const DESCRIPTION: Rgba = Rgba::from_rgb_u8(136, 136, 136);
/// Upstream `selectedDescriptionColor` default, `#CCCCCC`.
const SELECTED_DESCRIPTION: Rgba = Rgba::from_rgb_u8(204, 204, 204);
/// Upstream scroll indicator color, `#666666`.
const INDICATOR: Rgba = Rgba::from_rgb_u8(102, 102, 102);

/// A 20x6 list at (0, 0) with entries A to E and descriptions a to e.
fn select(index: usize) -> SelectRenderable {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(20),
        height: Some(6),
        ..RenderableOptions::default()
    };
    let entries = ["A", "B", "C", "D", "E"]
        .iter()
        .map(|name| SelectOption::new(*name, name.to_lowercase()))
        .collect();
    SelectRenderable::new(
        SelectRenderableOptions::new()
            .with_renderable(renderable)
            .with_options(entries)
            .with_selected_index(index),
    )
}

/// Draw `node` into a 20x6 buffer cleared to `PRIOR`.
fn draw(node: &SelectRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(20, 6);
    buffer.clear(PRIOR);
    node.render(&mut buffer, 0.0);
    buffer
}

fn glyph(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<CellContent, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.content)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn fg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.fg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn bg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.bg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

/// The selected entry draws `▶ A` from x 1 in the selected text color over
/// a row fill of `width x (lines_per_item - item_spacing)` (:193-219), and
/// its description at `x = 1 + 2` one row lower (:222-225).
#[test]
fn selected_entry_draws_indicator_name_fill_and_description() -> TestResult {
    let buffer = draw(&select(0));
    assert_eq!(glyph(&buffer, 1, 0)?, CellContent::Char('▶'));
    assert_eq!(glyph(&buffer, 2, 0)?, CellContent::Char(' '));
    assert_eq!(glyph(&buffer, 3, 0)?, CellContent::Char('A'));
    assert_eq!(fg(&buffer, 3, 0)?, SELECTED_TEXT);
    for y in 0..2 {
        for x in 0..20 {
            assert_eq!(bg(&buffer, x, y)?, SELECTED_BG, "fill at ({x}, {y})");
        }
    }
    assert_eq!(glyph(&buffer, 3, 1)?, CellContent::Char('a'));
    assert_eq!(fg(&buffer, 3, 1)?, SELECTED_DESCRIPTION);
    Ok(())
}

/// An entry that is not selected draws `  B` in the text color and its
/// description in the description color; the transparent default background
/// is not filled, so the cells keep the prior background.
#[test]
fn unselected_entry_uses_base_colors_and_keeps_prior_background() -> TestResult {
    let buffer = draw(&select(0));
    assert_eq!(glyph(&buffer, 3, 2)?, CellContent::Char('B'));
    assert_eq!(fg(&buffer, 3, 2)?, TEXT);
    assert_eq!(glyph(&buffer, 1, 2)?, CellContent::Char(' '));
    assert_eq!(glyph(&buffer, 3, 3)?, CellContent::Char('b'));
    assert_eq!(fg(&buffer, 3, 3)?, DESCRIPTION);
    assert_eq!(bg(&buffer, 0, 2)?, PRIOR);
    assert_eq!(bg(&buffer, 5, 2)?, PRIOR);
    Ok(())
}

/// With the indicator off the name starts at x 1 and the description at
/// `x = 1 + 0` (:198-203).
#[test]
fn hidden_selection_indicator_moves_text_to_column_one() -> TestResult {
    let mut node = select(0);
    node.set_show_selection_indicator(false);
    assert!(!node.show_selection_indicator());
    let buffer = draw(&node);
    assert_eq!(glyph(&buffer, 1, 0)?, CellContent::Char('A'));
    assert_eq!(fg(&buffer, 1, 0)?, SELECTED_TEXT);
    assert_eq!(glyph(&buffer, 1, 1)?, CellContent::Char('a'));
    assert_ne!(glyph(&buffer, 3, 0)?, CellContent::Char('A'));
    assert_eq!(bg(&buffer, 2, 0)?, SELECTED_BG);
    Ok(())
}

/// Scroll indicator at `x = width - 1`, `y = 1 + floor(offset / (5 - 3) *
/// max(1, 6 - 2))` (:228-247): offset 0 gives y 1, offset 1 gives y 3,
/// offset 2 gives y 5.
#[test]
fn scroll_indicator_tracks_scroll_offset() -> TestResult {
    let mut node = select(0);
    node.set_show_scroll_indicator(true);
    assert!(node.show_scroll_indicator());
    let buffer = draw(&node);
    assert_eq!(glyph(&buffer, 19, 1)?, CellContent::Char('█'));
    assert_eq!(fg(&buffer, 19, 1)?, INDICATOR);

    node.set_selected_index(2);
    assert_eq!(node.scroll_offset(), 1);
    let buffer = draw(&node);
    assert_eq!(glyph(&buffer, 19, 3)?, CellContent::Char('█'));
    assert_ne!(glyph(&buffer, 19, 1)?, CellContent::Char('█'));

    node.set_selected_index(4);
    assert_eq!(node.scroll_offset(), 2);
    let buffer = draw(&node);
    assert_eq!(glyph(&buffer, 19, 5)?, CellContent::Char('█'));
    assert_eq!(fg(&buffer, 19, 5)?, INDICATOR);
    Ok(())
}

/// Without descriptions each entry takes 1 row, so height 6 shows 6
/// entries (:133-142, :377-393); 5 entries fit, so no scroll indicator is
/// drawn (:228) and A to E sit at x 3 on rows 0 to 4.
#[test]
fn hidden_descriptions_show_every_entry_without_indicator() -> TestResult {
    let mut node = select(0);
    node.set_show_scroll_indicator(true);
    node.set_show_description(false);
    assert!(!node.show_description());
    let buffer = draw(&node);
    for (y, name) in (0_u32..).zip(['A', 'B', 'C', 'D', 'E']) {
        assert_eq!(glyph(&buffer, 3, y)?, CellContent::Char(name), "row {y}");
    }
    for y in 0..6 {
        assert_ne!(glyph(&buffer, 19, y)?, CellContent::Char('█'), "row {y}");
    }
    assert_eq!(bg(&buffer, 0, 1)?, PRIOR);
    Ok(())
}

use super::*;
use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;
use crate::retained::base::RenderableOptions;

const PRIOR_BG: Rgba = Rgba::from_rgb_u8(9, 9, 9);
const UNFOCUSED_BG: Rgba = Rgba::from_rgb_u8(20, 24, 30);
const FOCUSED_BG: Rgba = Rgba::from_rgb_u8(36, 40, 48);
const SELECTED_BG: Rgba = Rgba::from_rgb_u8(51, 68, 85);
const UNFOCUSED_FG: Rgba = Rgba::from_rgb_u8(200, 210, 220);
const FOCUSED_FG: Rgba = Rgba::from_rgb_u8(120, 220, 140);
const SELECTED_FG: Rgba = Rgba::from_rgb_u8(255, 255, 0);

fn sized_options(width: u32, height: u32, names: &[(&str, &str)]) -> SelectRenderableOptions {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(width),
        height: Some(height),
        ..RenderableOptions::default()
    };
    let entries = names
        .iter()
        .map(|&(name, desc)| SelectOption::new(name, desc))
        .collect();
    SelectRenderableOptions::new()
        .with_renderable(renderable)
        .with_options(entries)
        .with_background_color(UNFOCUSED_BG)
        .with_focused_background_color(FOCUSED_BG)
        .with_selected_background_color(SELECTED_BG)
        .with_text_color(UNFOCUSED_FG)
        .with_focused_text_color(FOCUSED_FG)
        .with_selected_text_color(SELECTED_FG)
}

fn render_node(node: &SelectRenderable, buf_w: u32, buf_h: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(buf_w, buf_h);
    buffer.clear(PRIOR_BG);
    node.render(&mut buffer, 0.0);
    buffer
}

fn cell_content(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<CellContent> {
    buffer.get(x, y).map(|cell| cell.content)
}

fn cell_fg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<Rgba> {
    buffer.get(x, y).map(|cell| cell.fg)
}

fn cell_bg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<Rgba> {
    buffer.get(x, y).map(|cell| cell.bg)
}

fn non_blank_glyph_cells_in_row(
    buffer: &OptimizedBuffer,
    y: u32,
    x_start: u32,
    x_end: u32,
    expected_fg: Rgba,
    expected_bg: Rgba,
) -> usize {
    let mut count = 0;
    for x in x_start..x_end {
        if let Some(cell) = buffer.get(x, y)
            && !matches!(cell.content, CellContent::Empty | CellContent::Char(' '))
        {
            assert_eq!(cell.fg, expected_fg, "unexpected glyph fg at ({x}, {y})");
            assert_eq!(cell.bg, expected_bg, "unexpected glyph bg at ({x}, {y})");
            count += 1;
        }
    }
    count
}

#[test]
fn default_font_is_none_and_renders_plain_single_row() {
    let select = SelectRenderable::new(sized_options(24, 12, &[("A", "alpha"), ("B", "beta")]));
    assert_eq!(select.font(), None);

    let buffer = render_node(&select, 24, 12);
    // Plain-text entry 0 sits on row 0 with description on row 1.
    assert_eq!(
        cell_content(&buffer, 1, 0),
        Some(CellContent::Char('\u{25b6}'))
    );
    assert_eq!(cell_content(&buffer, 3, 0), Some(CellContent::Char('A')));
    assert_eq!(cell_content(&buffer, 3, 1), Some(CellContent::Char('a')));
    assert_eq!(cell_bg(&buffer, 3, 0), Some(SELECTED_BG));
    assert_eq!(cell_bg(&buffer, 3, 1), Some(SELECTED_BG));

    // Entry 1 starts immediately on row 2 (not pushed down by a multi-row font).
    assert_eq!(cell_content(&buffer, 3, 2), Some(CellContent::Char('B')));
    assert_eq!(cell_content(&buffer, 3, 3), Some(CellContent::Char('b')));
    assert_eq!(cell_bg(&buffer, 3, 2), Some(UNFOCUSED_BG));

    // Negative control: row 4 has no multi-row glyph or description spill.
    assert_eq!(cell_content(&buffer, 3, 4), Some(CellContent::Empty));
}

#[test]
fn with_font_tiny_renders_multi_row_glyphs_description_selection_bg_and_clips() {
    let select = SelectRenderable::new(sized_options(24, 12, &[("A", "alpha"), ("B", "beta")]))
        .with_font(AsciiFontName::Tiny);
    assert_eq!(select.font(), Some(AsciiFontName::Tiny));

    let font_height = AsciiFontName::Tiny.definition().lines();
    assert_eq!(font_height, 4);

    let buffer = render_node(&select, 24, 12);
    // Indicator sits on the first row of the selected entry.
    assert_eq!(
        cell_content(&buffer, 1, 0),
        Some(CellContent::Char('\u{25b6}'))
    );
    assert_eq!(cell_fg(&buffer, 1, 0), Some(SELECTED_FG));
    assert_eq!(cell_bg(&buffer, 1, 0), Some(SELECTED_BG));

    // Every glyph row of selected entry 0 renders non-blank glyphs while
    // preserving the selected row background fill.
    for row in 0..font_height {
        let drawn = non_blank_glyph_cells_in_row(&buffer, row, 3, 6, SELECTED_FG, SELECTED_BG);
        assert!(drawn > 0, "expected Tiny glyph cells on row {row}");
    }

    // Negative control: plain description is NOT on row 1; it starts at row 4.
    assert_ne!(cell_content(&buffer, 3, 1), Some(CellContent::Char('a')));
    assert_eq!(cell_content(&buffer, 3, 4), Some(CellContent::Char('a')));
    assert_eq!(cell_content(&buffer, 4, 4), Some(CellContent::Char('l')));
    assert_eq!(cell_bg(&buffer, 3, 4), Some(SELECTED_BG));

    // Entry 1 begins below entry 0's 4 glyph rows + 1 description row (row 5).
    assert_eq!(cell_bg(&buffer, 3, 5), Some(UNFOCUSED_BG));
    for row in 5..(5 + font_height) {
        let drawn = non_blank_glyph_cells_in_row(&buffer, row, 3, 6, UNFOCUSED_FG, UNFOCUSED_BG);
        assert!(
            drawn > 0,
            "expected Tiny glyph cells for entry 1 on row {row}"
        );
    }
    assert_eq!(cell_content(&buffer, 3, 9), Some(CellContent::Char('b')));

    // Narrow node width clips ASCII glyphs cleanly at the renderable edge.
    let narrow = SelectRenderable::new(
        sized_options(5, 10, &[("AB", "clipped")]).with_show_selection_indicator(false),
    )
    .with_font(AsciiFontName::Tiny);
    let clipped_buf = render_node(&narrow, 16, 10);
    let inside = non_blank_glyph_cells_in_row(&clipped_buf, 0, 1, 5, SELECTED_FG, SELECTED_BG);
    assert!(inside > 0, "expected clipped glyph cells inside width 5");
    for x in 5..12 {
        assert_eq!(cell_content(&clipped_buf, x, 0), Some(CellContent::Empty));
        assert_eq!(cell_bg(&clipped_buf, x, 0), Some(PRIOR_BG));
    }
}

#[test]
fn set_font_block_scrolls_and_clearing_font_restores_plain_text() {
    let mut select = SelectRenderable::new(
        sized_options(24, 16, &[("A", "a"), ("B", "b"), ("C", "c"), ("D", "d")])
            .with_show_scroll_indicator(true),
    );

    // Negative control in plain mode: 4 entries * 2 rows = 8 <= 16, so no scroll.
    select.move_down(3);
    assert_eq!(select.selected_index(), 3);
    assert_eq!(select.scroll_offset(), 0);
    let plain_buf = render_node(&select, 24, 16);
    assert_eq!(cell_content(&plain_buf, 23, 15), Some(CellContent::Empty));

    // Switching to Block (7 glyph rows + 1 description = 8 rows/item) reduces
    // visible items to 2, scrolling offset to 2 (entries C and D visible).
    select.set_font(Some(AsciiFontName::Block));
    assert_eq!(select.font(), Some(AsciiFontName::Block));
    assert_eq!(select.scroll_offset(), 2);

    let block_height = AsciiFontName::Block.definition().lines();
    assert_eq!(block_height, 7);

    let scrolled_buf = render_node(&select, 24, 16);
    for row in 0..block_height {
        let drawn =
            non_blank_glyph_cells_in_row(&scrolled_buf, row, 3, 8, UNFOCUSED_FG, UNFOCUSED_BG);
        assert!(
            drawn > 0,
            "expected Block glyph cells for entry C on row {row}"
        );
    }
    assert_eq!(
        cell_content(&scrolled_buf, 3, 7),
        Some(CellContent::Char('c'))
    );

    for row in 8..(8 + block_height) {
        let drawn =
            non_blank_glyph_cells_in_row(&scrolled_buf, row, 3, 8, SELECTED_FG, SELECTED_BG);
        assert!(
            drawn > 0,
            "expected Block glyph cells for entry D on row {row}"
        );
    }
    assert_eq!(
        cell_content(&scrolled_buf, 3, 15),
        Some(CellContent::Char('d'))
    );
    assert_eq!(
        cell_content(&scrolled_buf, 23, 15),
        Some(CellContent::Char('\u{2588}'))
    );

    // Moving back to entry 0 updates scroll offset to 0.
    select.move_up(3);
    assert_eq!(select.selected_index(), 0);
    assert_eq!(select.scroll_offset(), 0);
    let top_buf = render_node(&select, 24, 16);
    assert_eq!(cell_content(&top_buf, 3, 7), Some(CellContent::Char('a')));
    assert_eq!(cell_content(&top_buf, 3, 15), Some(CellContent::Char('b')));
    assert_eq!(
        cell_content(&top_buf, 23, 1),
        Some(CellContent::Char('\u{2588}'))
    );

    // Clearing the font restores single-row plain rendering and drops scroll.
    select.set_font(None);
    assert_eq!(select.font(), None);
    assert_eq!(select.scroll_offset(), 0);
    let restored_buf = render_node(&select, 24, 16);
    assert_eq!(
        cell_content(&restored_buf, 3, 0),
        Some(CellContent::Char('A'))
    );
    assert_eq!(
        cell_content(&restored_buf, 3, 1),
        Some(CellContent::Char('a'))
    );
    assert_eq!(
        cell_content(&restored_buf, 3, 2),
        Some(CellContent::Char('B'))
    );
    assert_eq!(cell_content(&restored_buf, 3, 8), Some(CellContent::Empty));
    assert_eq!(cell_content(&restored_buf, 23, 1), Some(CellContent::Empty));
}

#[test]
fn font_respects_item_spacing_and_focused_colors() {
    let mut select = SelectRenderable::new(
        sized_options(20, 10, &[("A", "alpha"), ("B", "beta")])
            .with_show_description(false)
            .with_item_spacing(1),
    )
    .with_font(AsciiFontName::Tiny);

    // Unfocused negative control: entry 1 glyphs use unfocused fg and bg,
    // and the spacing row (row 4) is NOT filled with selected background.
    let unfocused_buf = render_node(&select, 20, 10);
    assert_eq!(cell_bg(&unfocused_buf, 3, 3), Some(SELECTED_BG));
    assert_eq!(cell_bg(&unfocused_buf, 3, 4), Some(UNFOCUSED_BG));
    let drawn_unfocused =
        non_blank_glyph_cells_in_row(&unfocused_buf, 5, 3, 6, UNFOCUSED_FG, UNFOCUSED_BG);
    assert!(drawn_unfocused > 0);

    // Focused: spacing row and entry 1 switch to focused colors while
    // entry 0 keeps its selected colors.
    select.focus();
    let focused_buf = render_node(&select, 20, 10);
    assert_eq!(cell_bg(&focused_buf, 3, 4), Some(FOCUSED_BG));
    let drawn_selected =
        non_blank_glyph_cells_in_row(&focused_buf, 0, 3, 6, SELECTED_FG, SELECTED_BG);
    assert!(drawn_selected > 0);
    let drawn_focused = non_blank_glyph_cells_in_row(&focused_buf, 5, 3, 6, FOCUSED_FG, FOCUSED_BG);
    assert!(drawn_focused > 0);
}

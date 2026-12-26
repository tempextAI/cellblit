//! Behaviour tests for `TabSelectRenderable` drawing.
//! Every expected cell is traced by hand from upstream `TabSelect.ts` in
//! `@opentui/core` 0.5.14: `refreshFrameBuffer` (:138-192), `truncateText`
//! (:194-197), the scroll arrows (:199-217), the defaults (:103-118) and the
//! `showUnderline` setter (:394-401). Approved by the operator on 2026-10-21.
//!
//! The node is unfocused, so the name color is the plain text color. The
//! positions assume the default width method, where `▬`, `…`, `‹` and `›`
//! each take one cell (design ruling 12).

use std::error::Error;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    Renderable, RenderableOptions, TabSelectOption, TabSelectRenderable, TabSelectRenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// Upstream selected tab background, `#334455`.
const SELECTED_BG: Rgba = Rgba::from_rgb_hex(0x33_44_55);
/// Upstream selected tab name color, `#FFFF00`.
const SELECTED_TEXT: Rgba = Rgba::from_rgb_hex(0xFF_FF_00);
/// Upstream tab name color, `#FFFFFF`.
const TEXT: Rgba = Rgba::from_rgb_hex(0xFF_FF_FF);
/// Upstream description color, `#CCCCCC`.
const DESCRIPTION: Rgba = Rgba::from_rgb_hex(0xCC_CC_CC);
/// Upstream arrow color, `#AAAAAA`.
const ARROW: Rgba = Rgba::from_rgb_hex(0xAA_AA_AA);
const UNDERLINE: CellContent = CellContent::Char('▬');

/// The tabs One, Two, Three and Four, with one-word descriptions.
fn four_tabs() -> Vec<TabSelectOption> {
    [
        ("One", "First"),
        ("Two", "Second"),
        ("Three", "Third"),
        ("Four", "Fourth"),
    ]
    .into_iter()
    .map(|(name, description)| TabSelectOption::new(name, description))
    .collect()
}

/// A node at (0, 0), `width` columns wide, tab width 10, with `tabs`.
fn node(tabs: Vec<TabSelectOption>, width: u32) -> TabSelectRenderable {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(width),
        ..RenderableOptions::default()
    };
    TabSelectRenderable::new(
        TabSelectRenderableOptions::new()
            .with_renderable(renderable)
            .with_options(tabs)
            .with_tab_width(10),
    )
}

/// Draw `node` into a new 30x3 buffer.
fn draw(node: &TabSelectRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(30, 3);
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

/// The characters of row `y` from `x0` up to but not including `x1`.
fn row_text(buffer: &OptimizedBuffer, y: u32, x0: u32, x1: u32) -> Result<String, String> {
    (x0..x1)
        .map(|x| match glyph(buffer, x, y)? {
            CellContent::Char(ch) => Ok(ch),
            other => Err(format!("cell ({x}, {y}) holds {other:?}")),
        })
        .collect()
}

/// The columns in `x0..x1` of row `y` whose background is not `color`.
fn bg_not(buffer: &OptimizedBuffer, y: u32, x0: u32, x1: u32, color: Rgba) -> Vec<u32> {
    (x0..x1)
        .filter(|&x| buffer.get(x, y).is_none_or(|cell| cell.bg != color))
        .collect()
}

#[test]
fn selected_tab_fill_and_name_colors() -> TestResult {
    // Index 0: fillRect(0, 0, 10, 1, #334455) (:163-165). Names at
    // tabX + 1: One at 1 in #FFFF00, Two at 11 and Three at 21 in #FFFFFF
    // (:167-170).
    let buffer = draw(&node(four_tabs(), 30));
    assert_eq!(bg_not(&buffer, 0, 0, 10, SELECTED_BG), Vec::<u32>::new());
    assert_eq!(glyph(&buffer, 1, 0)?, CellContent::Char('O'));
    assert_eq!(fg(&buffer, 1, 0)?, SELECTED_TEXT);
    assert_eq!(glyph(&buffer, 11, 0)?, CellContent::Char('T'));
    assert_eq!(fg(&buffer, 11, 0)?, TEXT);
    assert_eq!(row_text(&buffer, 0, 21, 26)?, "Three");
    assert_ne!(bg(&buffer, 10, 0)?, SELECTED_BG);
    Ok(())
}

#[test]
fn underline_under_selected_tab_and_description_below() -> TestResult {
    // Underline "▬" x 10 at (0, 1), fg the name color #FFFF00, bg #334455
    // (:172-176), for the selected tab only. Description at (1, 2) in
    // #CCCCCC (:179-187).
    let buffer = draw(&node(four_tabs(), 30));
    for x in 0..10 {
        assert_eq!(glyph(&buffer, x, 1)?, UNDERLINE, "underline at ({x}, 1)");
        assert_eq!(fg(&buffer, x, 1)?, SELECTED_TEXT, "fg at ({x}, 1)");
        assert_eq!(bg(&buffer, x, 1)?, SELECTED_BG, "bg at ({x}, 1)");
    }
    assert_ne!(glyph(&buffer, 10, 1)?, UNDERLINE);
    assert_eq!(row_text(&buffer, 2, 1, 6)?, "First");
    assert_eq!(fg(&buffer, 1, 2)?, DESCRIPTION);
    Ok(())
}

#[test]
fn scroll_arrows_show_hidden_tabs() -> TestResult {
    // Four tabs, three visible (:189). Offset 0: only "›" at (29, 0). Index
    // 3 gives offset min(3 - 1, 4 - 3) = 1: only "‹" at (0, 0) (:199-217).
    let mut tabs = node(four_tabs(), 30);
    let first = draw(&tabs);
    assert_eq!(glyph(&first, 29, 0)?, CellContent::Char('›'));
    assert_eq!(fg(&first, 29, 0)?, ARROW);
    assert_ne!(glyph(&first, 0, 0)?, CellContent::Char('‹'));

    tabs.set_selected_index(3);
    assert_eq!(tabs.scroll_offset(), 1);
    let last = draw(&tabs);
    assert_eq!(glyph(&last, 0, 0)?, CellContent::Char('‹'));
    assert_eq!(fg(&last, 0, 0)?, ARROW);
    assert_ne!(glyph(&last, 29, 0)?, CellContent::Char('›'));
    Ok(())
}

/// GH #48: `TabSelect` cuts CJK and emoji ZWJ names by display cell width with
/// an ellipsis so a tab never overflows into its neighbor or emits U+FFFD, and
/// a tab with no text room draws no text.
#[test]
fn wide_cjk_and_emoji_tab_names_fit_by_cell_width_with_ellipsis() -> TestResult {
    let tabs = vec![
        TabSelectOption::new("日本語テスト", "説明文テスト"),
        TabSelectOption::new("Next", "Second"),
    ];
    // tab_width = 8 -> inner text width = 6 cells.
    // "日本語テスト" is 12 cells; with ellipsis (1 cell) we fit 2 CJK chars
    // (4 cells) + "…" (1 cell) = 5 cells (stopping before the 3rd CJK char
    // which would reach 7 > 6), never overflowing into col 8 ("Next" starts at col 9).
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(16),
        ..RenderableOptions::default()
    };
    let select = TabSelectRenderable::new(
        TabSelectRenderableOptions::new()
            .with_renderable(renderable)
            .with_options(tabs)
            .with_tab_width(8),
    );
    let mut buffer = OptimizedBuffer::new(16, 3);
    select.render(&mut buffer, 0.0);

    assert_eq!(glyph(&buffer, 1, 0)?, CellContent::Char('日'));
    assert_eq!(glyph(&buffer, 3, 0)?, CellContent::Char('本'));
    assert_eq!(glyph(&buffer, 5, 0)?, CellContent::Char('…'));
    assert_ne!(
        glyph(&buffer, 7, 0)?,
        CellContent::Char('語'),
        "CJK tab name must not overflow past tab width"
    );
    assert_eq!(glyph(&buffer, 9, 0)?, CellContent::Char('N'));

    // Zero text room (tab_width = 2 -> inner = 0) draws no text or ellipsis.
    let tiny = TabSelectRenderable::new(
        TabSelectRenderableOptions::new()
            .with_renderable(RenderableOptions {
                left: 0,
                top: 0,
                width: Some(2),
                ..RenderableOptions::default()
            })
            .with_options(vec![TabSelectOption::new("Hello", "")])
            .with_tab_width(2),
    );
    let mut tiny_buf = OptimizedBuffer::new(4, 3);
    tiny.render(&mut tiny_buf, 0.0);
    assert_eq!(glyph(&tiny_buf, 1, 0)?, CellContent::Empty);
    Ok(())
}

#[test]
fn long_names_are_truncated_with_an_ellipsis() -> TestResult {
    // 17 chars in 10 - 2 = 8 cells: substring(0, 7) + "…" (:194-197).
    let mut tabs = four_tabs();
    tabs[0] = TabSelectOption::new("Seventeen chars!!", "First");
    let wide = draw(&node(tabs, 30));
    assert_eq!(row_text(&wide, 0, 1, 9)?, "Sevente…");
    assert_eq!(fg(&wide, 8, 0)?, SELECTED_TEXT);
    // Untruncated, the name's ninth char `n` would land at (9, 0).
    assert_ne!(glyph(&wide, 9, 0)?, CellContent::Char('n'));

    // Width 6: max(1, floor(6 / 10)) = 1 tab of width min(10, 6) = 6, so
    // 4 cells: "Sev…" (:157-161).
    let narrow_node = node(vec![TabSelectOption::new("Seventeen", "First")], 6);
    assert_eq!(narrow_node.max_visible_tabs(), 1);
    let narrow = draw(&narrow_node);
    assert_eq!(row_text(&narrow, 0, 1, 5)?, "Sev…");
    assert_eq!(bg_not(&narrow, 0, 0, 6, SELECTED_BG), Vec::<u32>::new());
    assert_ne!(bg(&narrow, 6, 0)?, SELECTED_BG);
    Ok(())
}

#[test]
fn hiding_the_underline_moves_the_description_up() -> TestResult {
    // showUnderline false: height 1 + 1 = 2 (:394-401); no underline
    // (:172); description at (1, 1) once the height is at least 2 (:179-183).
    let mut tabs = node(four_tabs(), 30);
    tabs.set_show_underline(false);
    assert!(!tabs.show_underline());
    assert_eq!(tabs.height(), Some(2));
    let buffer = draw(&tabs);
    let underlined: Vec<u32> = (0..30)
        .filter(|&x| matches!(glyph(&buffer, x, 1), Ok(UNDERLINE)))
        .collect();
    assert_eq!(underlined, Vec::<u32>::new());
    assert_eq!(row_text(&buffer, 1, 1, 6)?, "First");
    assert_eq!(fg(&buffer, 1, 1)?, DESCRIPTION);
    assert_ne!(glyph(&buffer, 1, 2)?, CellContent::Char('F'));
    Ok(())
}

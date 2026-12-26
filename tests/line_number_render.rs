//! A line-number renderable draws its gutter rows and line content colors
//! with the target.
//!
//! Each test builds a `LineNumberRenderable` around a `CodeRenderable` with
//! its own line numbers off, draws it, and reads the cells of the gutter and
//! of the content area.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    CodeOptions, CodeRenderable, LifecyclePass, LineColor, LineColorConfig, LineNumberOptions,
    LineNumberRenderable, Renderable, TextBufferRenderable,
};
use cellblit::text::WrapMode;
use std::collections::BTreeMap;

const PASS: LifecyclePass = LifecyclePass {
    frame_id: 1,
    delta_time: 0.0,
};

const TINT: Rgba = Rgba::from_rgba_u8(0x40, 0x10, 0x10, 255);
const GUTTER_BG: Rgba = Rgba::from_rgba_u8(0x10, 0x20, 0x40, 255);

/// A code target that draws no line numbers of its own.
fn code(content: &str) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_string(),
            show_line_numbers: false,
            ..CodeOptions::default()
        },
    )
}

/// The text of row `y` between columns `from` and `to`, trailing blanks cut.
fn row_text(buffer: &OptimizedBuffer, y: u32, from: u32, to: u32) -> String {
    (from..to)
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Draw `node` into a fresh buffer of the given size.
fn draw(node: &LineNumberRenderable<CodeRenderable>, width: u32, height: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
    node.render(&mut buffer, 0.0);
    buffer
}

/// Numbered source lines `l1` to `l{count}`.
fn numbered_lines(count: usize) -> String {
    (1..=count)
        .map(|line| format!("l{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Options with a content color, and no gutter color, on source line `line`.
fn content_tint_on(line: usize) -> LineNumberOptions {
    let mut line_colors = BTreeMap::new();
    line_colors.insert(
        line,
        LineColor::Config(LineColorConfig {
            gutter: None,
            content: Some(TINT),
        }),
    );
    LineNumberOptions {
        line_colors,
        ..LineNumberOptions::default()
    }
}

/// A code target whose area has a transparent background, so a content
/// color painted below it shows. With the theme background the target fills
/// its whole box, past the end of the text too, and covers the color.
fn clear_code(content: &str) -> CodeRenderable {
    let mut target = code(content);
    target.set_bg(Rgba::TRANSPARENT);
    target
}

/// The background of cell (x, y).
fn bg_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, Box<dyn std::error::Error>> {
    Ok(buffer.get(x, y).ok_or("cell inside the buffer")?.bg)
}

#[test]
fn three_lines_show_right_aligned_numbers_before_the_text() -> Result<(), Box<dyn std::error::Error>>
{
    let node = LineNumberRenderable::with_target(
        "ln",
        code("alpha\nbeta\ngamma"),
        LineNumberOptions::default(),
    );
    let buffer = draw(&node, 20, 4);

    assert_eq!(row_text(&buffer, 0, 0, 20), " 1 alpha");
    assert_eq!(row_text(&buffer, 1, 0, 20), " 2 beta");
    assert_eq!(row_text(&buffer, 2, 0, 20), " 3 gamma");
    assert_eq!(
        row_text(&buffer, 3, 0, 20),
        "",
        "no number below the last line"
    );
    let one = buffer.get(1, 0).ok_or("cell inside the buffer")?;
    assert_eq!(one.content, CellContent::Char('1'));
    Ok(())
}

#[test]
fn a_wrapped_line_shows_its_number_on_its_first_row_only() -> Result<(), Box<dyn std::error::Error>>
{
    let mut node = LineNumberRenderable::with_target(
        "ln",
        code("abcdefghij\nxy"),
        LineNumberOptions::default(),
    );
    node.target_mut()
        .ok_or("the node keeps its target")?
        .set_wrap_mode(WrapMode::Char);
    node.state_mut().width = Some(8);
    node.on_lifecycle_pass(PASS);
    let _first = draw(&node, 20, 5);
    node.on_lifecycle_pass(PASS);
    let buffer = draw(&node, 20, 5);

    assert_eq!(
        row_text(&buffer, 0, 3, 8),
        "abcde",
        "the line wraps at 5 cells"
    );
    assert_eq!(row_text(&buffer, 1, 3, 8), "fghij");
    assert_eq!(row_text(&buffer, 0, 0, 3), " 1");
    assert_eq!(row_text(&buffer, 1, 0, 3), "", "no number on a wrapped row");
    assert_eq!(row_text(&buffer, 2, 0, 20), " 2 xy");
    Ok(())
}

#[test]
fn a_scrolled_target_numbers_its_top_row_with_its_line() -> Result<(), Box<dyn std::error::Error>> {
    let mut node = LineNumberRenderable::with_target(
        "ln",
        code(&numbered_lines(9)),
        LineNumberOptions::default(),
    );
    node.state_mut().height = Some(4);
    node.on_lifecycle_pass(PASS);
    let _first = draw(&node, 20, 6);
    node.target_mut()
        .ok_or("the node keeps its target")?
        .set_scroll_offset(2);
    node.on_lifecycle_pass(PASS);
    let buffer = draw(&node, 20, 6);

    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(target.scroll_offset(), 2, "the top row is line 3");
    assert_eq!(row_text(&buffer, 0, 0, 20), " 3 l3");
    assert_eq!(row_text(&buffer, 1, 0, 20), " 4 l4");
    assert_eq!(row_text(&buffer, 3, 0, 20), " 6 l6");
    assert_eq!(row_text(&buffer, 4, 0, 20), "", "nothing below the node");
    Ok(())
}

#[test]
fn a_content_color_fills_its_row_from_the_gutter_edge_to_the_node_edge()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node =
        LineNumberRenderable::with_target("ln", clear_code("ab\ncd\nef"), content_tint_on(1));
    node.state_mut().width = Some(12);
    node.on_lifecycle_pass(PASS);
    let buffer = draw(&node, 20, 4);

    for x in 5..12 {
        assert_eq!(bg_at(&buffer, x, 1)?, TINT, "cell ({x}, 1) past the text");
    }
    for x in 0..3 {
        assert_ne!(bg_at(&buffer, x, 1)?, TINT, "gutter cell ({x}, 1)");
    }
    for x in 12..20 {
        assert_ne!(
            bg_at(&buffer, x, 1)?,
            TINT,
            "cell ({x}, 1) right of the node"
        );
    }
    for y in [0, 2, 3] {
        for x in 0..20 {
            assert_ne!(
                bg_at(&buffer, x, y)?,
                TINT,
                "cell ({x}, {y}) on another row"
            );
        }
    }
    assert_eq!(
        row_text(&buffer, 1, 0, 20),
        " 2 cd",
        "the tinted row keeps its text"
    );
    Ok(())
}

#[test]
fn with_the_gutter_hidden_a_content_color_starts_at_column_zero()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node = LineNumberRenderable::with_target("ln", clear_code("\nab"), content_tint_on(0));
    node.set_show_line_numbers(false);
    node.state_mut().width = Some(10);
    node.on_lifecycle_pass(PASS);
    let buffer = draw(&node, 16, 3);

    assert!(!node.show_line_numbers());
    for x in 0..10 {
        assert_eq!(bg_at(&buffer, x, 0)?, TINT, "cell ({x}, 0) inside the node");
    }
    assert_ne!(bg_at(&buffer, 10, 0)?, TINT, "right of the node");
    assert_ne!(bg_at(&buffer, 5, 1)?, TINT, "the next row has no color");
    assert_eq!(
        row_text(&buffer, 1, 0, 16),
        "ab",
        "the text starts at column 0"
    );
    Ok(())
}

#[test]
fn a_gutter_background_fills_the_gutter_cells_only() -> Result<(), Box<dyn std::error::Error>> {
    let options = LineNumberOptions {
        bg: GUTTER_BG,
        ..LineNumberOptions::default()
    };
    let node = LineNumberRenderable::with_target("ln", code("ab\ncd"), options);
    let buffer = draw(&node, 20, 3);

    for y in 0..2 {
        for x in 0..3 {
            assert_eq!(bg_at(&buffer, x, y)?, GUTTER_BG, "gutter cell ({x}, {y})");
        }
    }
    assert_ne!(bg_at(&buffer, 3, 0)?, GUTTER_BG, "the first text cell");
    assert_ne!(
        bg_at(&buffer, 10, 1)?,
        GUTTER_BG,
        "a content cell past the text"
    );
    assert_eq!(row_text(&buffer, 0, 0, 20), " 1 ab");
    Ok(())
}

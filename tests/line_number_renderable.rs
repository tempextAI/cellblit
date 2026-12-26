//! A line-number renderable places its target beside the gutter
//!.
//!
//! Each test builds a `LineNumberRenderable` around a `CodeRenderable` with
//! its own line numbers off, draws it, and reads where the target's text
//! lands. The gutter cells left of the target are not read: a later change
//! paints them.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{
    CodeOptions, CodeRenderable, LifecyclePass, LineNumberOptions, LineNumberRenderable, Renderable,
};

const PASS: LifecyclePass = LifecyclePass {
    frame_id: 1,
    delta_time: 0.0,
};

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

#[test]
fn the_target_text_starts_at_the_gutter_width() -> Result<(), Box<dyn std::error::Error>> {
    let node =
        LineNumberRenderable::with_target("ln", code("alpha\nbeta"), LineNumberOptions::default());
    let buffer = draw(&node, 20, 4);

    assert!(
        node.show_line_numbers(),
        "a node with a target shows numbers"
    );
    assert_eq!(row_text(&buffer, 0, 3, 20), "alpha");
    assert_eq!(row_text(&buffer, 1, 3, 20), "beta");
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(
        target.state().left,
        3,
        "the target sits after a 3-cell gutter"
    );
    Ok(())
}

#[test]
fn hiding_the_numbers_puts_the_target_at_column_zero() -> Result<(), Box<dyn std::error::Error>> {
    let mut node =
        LineNumberRenderable::with_target("ln", code("alpha\nbeta"), LineNumberOptions::default());
    node.set_show_line_numbers(false);
    let hidden = draw(&node, 20, 4);

    assert!(!node.show_line_numbers());
    assert_eq!(row_text(&hidden, 0, 0, 20), "alpha");
    assert_eq!(row_text(&hidden, 1, 0, 20), "beta");

    node.set_show_line_numbers(true);
    let shown = draw(&node, 20, 4);
    assert!(node.show_line_numbers());
    assert_eq!(row_text(&shown, 0, 3, 20), "alpha");
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(target.state().left, 3);
    Ok(())
}

#[test]
fn a_node_without_a_target_shows_no_numbers_and_draws_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node: LineNumberRenderable<CodeRenderable> =
        LineNumberRenderable::new("ln", LineNumberOptions::default());
    node.set_show_line_numbers(true);
    let buffer = draw(&node, 12, 3);

    assert!(!node.show_line_numbers(), "no target means no numbers");
    assert!(node.target().is_none());
    for y in 0..3 {
        for x in 0..12 {
            let cell = buffer.get(x, y).ok_or("cell inside the buffer")?;
            assert!(
                !matches!(cell.content, CellContent::Char(ch) if ch != ' '),
                "cell ({x}, {y}) was drawn: {:?}",
                cell.content
            );
        }
    }
    Ok(())
}

#[test]
fn set_target_returns_the_old_target_and_clear_target_the_current_one()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node =
        LineNumberRenderable::with_target("ln", code("first"), LineNumberOptions::default());

    let old = node
        .set_target(code("second"))
        .ok_or("set_target returns the old target")?;
    assert_eq!(old.content(), "first");
    let buffer = draw(&node, 20, 2);
    assert_eq!(row_text(&buffer, 0, 3, 20), "second");

    let cleared = node
        .clear_target()
        .ok_or("clear_target returns the target")?;
    assert_eq!(cleared.content(), "second");
    assert!(node.target().is_none());
    assert!(
        node.clear_target().is_none(),
        "a second clear has nothing left"
    );
    assert!(!node.show_line_numbers());
    Ok(())
}

#[test]
fn a_lifecycle_pass_moves_the_text_when_the_line_count_gains_a_digit()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node = LineNumberRenderable::with_target(
        "ln",
        code(&numbered_lines(9)),
        LineNumberOptions::default(),
    );
    let nine = draw(&node, 20, 12);
    assert_eq!(row_text(&nine, 0, 3, 20), "l1");
    assert_eq!(row_text(&nine, 8, 3, 20), "l9");

    node.target_mut()
        .ok_or("the node keeps its target")?
        .set_content(numbered_lines(10));
    node.on_lifecycle_pass(PASS);
    let ten = draw(&node, 20, 12);

    assert_eq!(row_text(&ten, 0, 4, 20), "l1");
    assert_eq!(row_text(&ten, 9, 4, 20), "l10");
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(target.state().left, 4, "two digits widen the gutter to 4");
    Ok(())
}

#[test]
fn set_position_moves_the_target_with_the_node() -> Result<(), Box<dyn std::error::Error>> {
    let mut node =
        LineNumberRenderable::with_target("ln", code("alpha\nbeta"), LineNumberOptions::default());
    node.set_position(5, 2);
    let buffer = draw(&node, 30, 8);

    assert_eq!(row_text(&buffer, 1, 0, 30), "", "nothing above the node");
    assert_eq!(row_text(&buffer, 2, 8, 30), "alpha");
    assert_eq!(row_text(&buffer, 3, 8, 30), "beta");
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!((target.state().left, target.state().top), (8, 2));
    Ok(())
}

#[test]
fn an_explicit_node_width_keeps_the_text_inside_the_right_edge()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node =
        LineNumberRenderable::with_target("ln", code("abcdefghijkl"), LineNumberOptions::default());
    node.state_mut().width = Some(8);
    node.on_lifecycle_pass(PASS);
    let buffer = draw(&node, 20, 3);

    assert_eq!(
        row_text(&buffer, 0, 3, 20),
        "abcde",
        "5 cells after the gutter"
    );
    assert_eq!(row_text(&buffer, 0, 8, 20), "", "nothing right of the node");
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(target.state().width, Some(5));
    Ok(())
}

//! The line color, sign and number accessors of a line-number renderable
//!.
//!
//! Each test builds a `LineNumberRenderable` around a `CodeRenderable` with
//! its own line numbers off. The width tests draw the node and read the
//! column where the target's text starts; no lifecycle pass runs between a
//! setter and the draw. The default gutter is `max(3, digits + 1 + 1)` cells
//! wide, plus the widest before and after signs.

use std::collections::{BTreeMap, BTreeSet};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    CodeOptions, CodeRenderable, LineColor, LineNumberOptions, LineNumberRenderable, LineSign,
    Renderable,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const EPSILON: f32 = 1e-6;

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

/// A node around a two-line target with the default options.
fn node() -> LineNumberRenderable<CodeRenderable> {
    LineNumberRenderable::with_target("ln", code("alpha\nbeta"), LineNumberOptions::default())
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

/// Draw `node` into a fresh 30 by 4 buffer.
fn draw(node: &LineNumberRenderable<CodeRenderable>) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(30, 4);
    node.render(&mut buffer, 0.0);
    buffer
}

/// The column where `text` starts on row `y`, if it is there.
fn text_column(buffer: &OptimizedBuffer, y: u32, text: &str) -> Option<u32> {
    (0..buffer.width()).find(|&x| row_text(buffer, y, x, buffer.width()) == text)
}

/// A sign with only a before marker.
fn before(text: &str) -> LineSign {
    LineSign {
        before: Some(text.to_string()),
        ..LineSign::default()
    }
}

fn close(a: Rgba, b: Rgba) -> bool {
    (a.r - b.r).abs() < EPSILON
        && (a.g - b.g).abs() < EPSILON
        && (a.b - b.b).abs() < EPSILON
        && (a.a - b.a).abs() < EPSILON
}

#[test]
fn a_before_sign_moves_the_text_right_and_clearing_it_moves_it_back() -> TestResult {
    let mut node = node();
    let plain = draw(&node);
    assert_eq!(text_column(&plain, 0, "alpha"), Some(3), "3-cell gutter");

    node.set_line_sign(1, before("+>"));
    let signed = draw(&node);
    assert_eq!(text_column(&signed, 0, "alpha"), Some(5), "3 + 2 cells");
    assert_eq!(text_column(&signed, 1, "beta"), Some(5));
    let sign = node.line_signs().get(&1).ok_or("the sign is stored")?;
    assert_eq!(sign.before.as_deref(), Some("+>"));

    node.clear_all_line_signs();
    let cleared = draw(&node);
    assert_eq!(text_column(&cleared, 0, "alpha"), Some(3));
    assert!(node.line_signs().is_empty());
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(target.state().left, 3);
    Ok(())
}

#[test]
fn clear_line_sign_removes_one_sign_and_keeps_the_widest_left() -> TestResult {
    let mut node = node();
    node.set_line_sign(0, before("+"));
    node.set_line_sign(1, before("+++"));
    assert_eq!(
        text_column(&draw(&node), 0, "alpha"),
        Some(6),
        "3 + 3 cells"
    );

    node.clear_line_sign(1);
    let buffer = draw(&node);
    assert_eq!(text_column(&buffer, 0, "alpha"), Some(4), "3 + 1 cell");
    assert!(node.line_signs().get(&1).is_none());
    let kept = node.line_signs().get(&0).ok_or("line 0 keeps its sign")?;
    assert_eq!(kept.before.as_deref(), Some("+"));
    Ok(())
}

#[test]
fn the_offset_widens_the_gutter() -> TestResult {
    let mut node = node();
    assert_eq!(node.line_number_offset(), 0);

    // Two lines plus 99 make 101: 3 digits, so 3 + 1 + 1 = 5 cells.
    node.set_line_number_offset(99);
    let buffer = draw(&node);
    assert_eq!(node.line_number_offset(), 99);
    assert_eq!(text_column(&buffer, 0, "alpha"), Some(5));
    let target = node.target().ok_or("the node keeps its target")?;
    assert_eq!(target.state().left, 5);
    Ok(())
}

#[test]
fn a_large_custom_number_widens_the_gutter() -> TestResult {
    let mut node = node();
    assert!(node.line_numbers().is_empty());

    // 1000 has 4 digits, so 4 + 1 + 1 = 6 cells.
    node.set_line_numbers(BTreeMap::from([(0, 1000)]));
    let buffer = draw(&node);
    let number = node.line_numbers().get(&0).ok_or("the number is stored")?;
    assert_eq!(*number, 1000);
    assert_eq!(text_column(&buffer, 0, "alpha"), Some(6));
    assert_eq!(text_column(&buffer, 1, "beta"), Some(6));
    Ok(())
}

#[test]
fn highlight_lines_includes_the_end_line_and_clear_highlight_lines_too() -> TestResult {
    let mut node = node();
    let color = Rgba::new(0.5, 0.25, 1.0, 1.0);
    let dark = Rgba::new(0.4, 0.2, 0.8, 1.0);

    node.highlight_lines(1, 3, color);
    let (gutter, content) = node.line_colors();
    assert_eq!(gutter.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(content.keys().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    for line in 1..=3 {
        let side = gutter.get(&line).ok_or("each line has a gutter color")?;
        assert!(close(*side, color), "line {line} gutter: {side:?}");
        let side = content.get(&line).ok_or("each line has a content color")?;
        assert!(close(*side, dark), "line {line} content: {side:?}");
    }

    node.clear_highlight_lines(2, 3);
    let (gutter, content) = node.line_colors();
    assert_eq!(gutter.keys().copied().collect::<Vec<_>>(), vec![1]);
    assert_eq!(content.keys().copied().collect::<Vec<_>>(), vec![1]);
    let kept = gutter.get(&1).ok_or("line 1 keeps its color")?;
    assert!(close(*kept, color));
    Ok(())
}

#[test]
fn set_line_color_and_clear_line_color_change_one_line() -> TestResult {
    let mut node = node();
    let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
    let blue = Rgba::new(0.0, 0.0, 1.0, 1.0);
    node.set_line_color(0, red);
    node.set_line_color(1, blue);

    node.clear_line_color(0);
    let (gutter, content) = node.line_colors();
    assert!(gutter.get(&0).is_none());
    assert!(content.get(&0).is_none());
    let kept = gutter.get(&1).ok_or("line 1 keeps its color")?;
    assert!(close(*kept, blue));

    node.clear_all_line_colors();
    let (gutter, content) = node.line_colors();
    assert!(gutter.is_empty());
    assert!(content.is_empty());
    Ok(())
}

#[test]
fn set_line_colors_replaces_every_earlier_color() -> TestResult {
    let mut node = node();
    let red = Rgba::new(1.0, 0.0, 0.0, 1.0);
    let green = Rgba::new(0.0, 1.0, 0.0, 1.0);
    node.set_line_color(0, red);
    node.set_line_color(5, red);

    node.set_line_colors(BTreeMap::from([(2, LineColor::Plain(green))]));
    let (gutter, content) = node.line_colors();
    assert_eq!(gutter.keys().copied().collect::<Vec<_>>(), vec![2]);
    assert_eq!(content.keys().copied().collect::<Vec<_>>(), vec![2]);
    let side = gutter.get(&2).ok_or("line 2 has the new color")?;
    assert!(close(*side, green));
    let side = content.get(&2).ok_or("line 2 has a content color")?;
    assert!(close(*side, Rgba::new(0.0, 0.8, 0.0, 1.0)));
    Ok(())
}

#[test]
fn set_line_signs_replaces_every_earlier_sign_and_the_width() -> TestResult {
    let mut node = node();
    node.set_line_sign(0, before("+++"));
    node.set_line_sign(1, before("++"));
    assert_eq!(text_column(&draw(&node), 0, "alpha"), Some(6));

    node.set_line_signs(BTreeMap::from([(1, before("*"))]));
    let buffer = draw(&node);
    assert_eq!(
        node.line_signs().keys().copied().collect::<Vec<_>>(),
        vec![1]
    );
    let sign = node.line_signs().get(&1).ok_or("line 1 has the new sign")?;
    assert_eq!(sign.before.as_deref(), Some("*"));
    assert_eq!(text_column(&buffer, 0, "alpha"), Some(4), "3 + 1 cell");
    Ok(())
}

#[test]
fn hidden_line_numbers_round_trip() -> TestResult {
    let mut node = node();
    assert!(node.hide_line_numbers().is_empty());

    node.set_hide_line_numbers(BTreeSet::from([0, 4]));
    let hidden = node.hide_line_numbers();
    assert_eq!(hidden.iter().copied().collect::<Vec<_>>(), vec![0, 4]);
    let first = hidden.first().ok_or("a hidden line is stored")?;
    assert_eq!(*first, 0);

    node.set_hide_line_numbers(BTreeSet::new());
    assert!(node.hide_line_numbers().is_empty());
    Ok(())
}

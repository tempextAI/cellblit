//! Behaviour test verifying display math without a math hook keeps its TeX
//! text form.

#![cfg(feature = "markdown")]

use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::MarkdownOptions as LayoutOptions;
use cellblit::retained::{
    CliRenderer, MarkdownOptions, MarkdownRenderNode, MarkdownRenderable, Renderable,
};

const WIDTH: u32 = 20;
const HEIGHT: u32 = 6;

fn frame_cells(content: &str, render_node: Option<MarkdownRenderNode>) -> Vec<Vec<String>> {
    let md = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: content.to_string(),
            render_node,
            layout: LayoutOptions {
                math: true,
                ..LayoutOptions::default()
            },
            ..MarkdownOptions::default()
        },
    );
    let mut renderer = CliRenderer::new(WIDTH, HEIGHT);
    renderer.root().add(Box::new(md));
    renderer.render_frame_headless();
    let buffer = renderer.render_frame_headless();
    (0..HEIGHT)
        .map(|y| (0..WIDTH).map(|x| cell_text(buffer, x, y)).collect())
        .collect()
}

fn cell_text(buffer: &OptimizedBuffer, x: u32, y: u32) -> String {
    buffer
        .cell_text(x, y, None)
        .map_or_else(String::new, std::borrow::Cow::into_owned)
}

fn some_row_holds(cells: &[Vec<String>], text: &str) -> bool {
    cells.iter().any(|row| row.concat().contains(text))
}

fn some_cell_is(cells: &[Vec<String>], text: &str) -> bool {
    cells.iter().flatten().any(|cell| cell == text)
}

/// G1: with no hook, display math keeps its text form.
#[test]
fn display_math_without_the_hook_keeps_its_text_form() {
    let cells = frame_cells(r"$$\frac{a+b}{c}$$", None);
    assert!(
        some_row_holds(&cells, r"\frac{a+b}{c}"),
        "the block keeps its TeX text"
    );
    assert!(
        !some_cell_is(&cells, "\u{1D44E}"),
        "no cell holds the italic letter a"
    );
}

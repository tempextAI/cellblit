//! Behaviour tests for `conceal_code` on a `MarkdownRenderable` and for the
//! two values a render-node hook reads from `RenderNodeContext`:
//! `conceal_code()` and `table_options()`.
//!
//! Each expected value comes from the meaning of the option: upstream's
//! default of false, and the flag is carried, not drawn.

#![cfg(feature = "markdown")]

use std::cell::Cell;
use std::rc::Rc;

use cellblit::MarkdownStyle;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{
    CliRenderer, MarkdownOptions, MarkdownRenderNode, MarkdownRenderable, MarkdownTableOptions,
    Renderable,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;
/// The `borders` and `outer_border` a hook saw, or `None` if it never ran.
type SeenTableBorders = Option<(Option<bool>, Option<bool>)>;

const BUFFER_WIDTH: u32 = 30;
const BUFFER_HEIGHT: u32 = 12;

fn markdown(content: &str) -> MarkdownRenderable {
    MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: content.to_string(),
            style: MarkdownStyle {
                margin: 0,
                ..MarkdownStyle::default()
            },
            ..MarkdownOptions::default()
        },
    )
}

/// The rows `md` draws to, trailing spaces and blank rows left out.
fn rows(md: &MarkdownRenderable) -> Vec<String> {
    let mut buffer = OptimizedBuffer::new(BUFFER_WIDTH, BUFFER_HEIGHT);
    md.render(&mut buffer, 0.0);
    let mut out = Vec::new();
    for y in 0..BUFFER_HEIGHT {
        let mut row = String::new();
        for x in 0..BUFFER_WIDTH {
            let ch = match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            };
            row.push(ch);
        }
        let row = row.trim_end().to_string();
        if !row.is_empty() {
            out.push(row);
        }
    }
    out
}

/// Runs one headless frame with a hook that records `ctx.conceal_code()`.
/// `set` is applied with `set_conceal_code` before the frame; `None` leaves
/// the default.
fn conceal_code_seen_by_hook(
    set: Option<bool>,
) -> Result<Option<bool>, Box<dyn std::error::Error>> {
    let seen = Rc::new(Cell::new(None));
    let recorder = Rc::clone(&seen);
    let mut md = markdown("Hello world\n");
    md.set_render_node(Some(MarkdownRenderNode::new(move |_token, ctx| {
        recorder.set(Some(ctx.conceal_code()));
        None
    })));
    if let Some(value) = set {
        md.set_conceal_code(value);
    }
    let mut renderer = CliRenderer::new(BUFFER_WIDTH, BUFFER_HEIGHT);
    renderer.root().add(Box::new(md));
    renderer.render_frame_headless();
    Ok(seen.get())
}

/// Runs one headless frame with a hook that records `borders` and
/// `outer_border` from `ctx.table_options()`.
fn table_options_seen_by_hook(
    set: Option<MarkdownTableOptions>,
) -> Result<SeenTableBorders, Box<dyn std::error::Error>> {
    let seen = Rc::new(Cell::new(None));
    let recorder = Rc::clone(&seen);
    let mut md = markdown("| Name | Value |\n|---|---|\n| a | 1 |\n");
    md.set_render_node(Some(MarkdownRenderNode::new(move |_token, ctx| {
        let options = ctx.table_options();
        recorder.set(Some((options.borders, options.outer_border)));
        None
    })));
    if let Some(options) = set {
        md.set_table_options(options);
    }
    let mut renderer = CliRenderer::new(BUFFER_WIDTH, BUFFER_HEIGHT);
    renderer.root().add(Box::new(md));
    renderer.render_frame_headless();
    Ok(seen.get())
}

#[test]
fn conceal_code_defaults_to_false_and_reads_back_the_setter() -> TestResult {
    let mut md = markdown("Hello world\n");
    assert!(!md.conceal_code(), "default must be false, as upstream");
    md.set_conceal_code(true);
    assert!(
        md.conceal_code(),
        "set_conceal_code(true) must read back true"
    );
    md.set_conceal_code(false);
    assert!(
        !md.conceal_code(),
        "set_conceal_code(false) must read back false"
    );
    Ok(())
}

#[test]
fn conceal_code_does_not_change_the_drawn_rows() -> TestResult {
    let mut md = markdown("Hello world\n");
    assert_eq!(rows(&md), ["Hello world"], "rows before set_conceal_code");
    md.set_conceal_code(true);
    assert_eq!(
        rows(&md),
        ["Hello world"],
        "rows after set_conceal_code(true)"
    );
    Ok(())
}

#[test]
fn hook_sees_conceal_code_follow_the_setter() -> TestResult {
    assert_eq!(conceal_code_seen_by_hook(None)?, Some(false));
    assert_eq!(conceal_code_seen_by_hook(Some(true))?, Some(true));
    assert_eq!(conceal_code_seen_by_hook(Some(false))?, Some(false));
    Ok(())
}

#[test]
fn hook_sees_the_table_options_set_on_the_renderable() -> TestResult {
    assert_eq!(table_options_seen_by_hook(None)?, Some((None, None)));
    let options = MarkdownTableOptions {
        borders: Some(false),
        outer_border: Some(true),
        ..MarkdownTableOptions::default()
    };
    assert_eq!(
        table_options_seen_by_hook(Some(options))?,
        Some((Some(false), Some(true)))
    );
    Ok(())
}

//! Behaviour tests for the rows a hosted Markdown block reserves
//!.
//!
//! A render-node hook can host a block in its own child renderable. The flat
//! draw must leave that child's rows free, so the next block is drawn below
//! it. A child with an explicit height reserves that height; a child with an
//! automatic height reserves the rows it draws, and a child that cannot say
//! reserves the rows the block takes when drawn flat.
//!
//! The renderable is driven through `CliRenderer`. A small host renderable
//! owns it, forwards each lifecycle pass and draw to it, and reports
//! `MarkdownRenderable::measure` after each pass.

#![cfg(feature = "markdown")]

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::MarkdownStyle;
use cellblit::Style;
use cellblit::buffer::OptimizedBuffer;
use cellblit::retained::{
    CliRenderer, CodeOptions, CodeRenderable, LifecyclePass, MarkdownCodeBlockRenderer,
    MarkdownOptions, MarkdownRenderable, RenderContext, Renderable, RenderableOptions,
    RenderableState, TextRenderable, create_markdown_code_block_renderer,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const WIDTH: u32 = 30;
const HEIGHT: u32 = 12;

/// The guide's sample: a paragraph, a fence hosted as one line, a paragraph.
const DIAGRAM_DOC: &str = "Flow:\n\n```mermaid\ngraph LR\nA --> B\n```\n\nEnd.\n";
/// A three-line fence between two paragraphs.
const CODE_DOC: &str = "Code:\n\n```rust\nlet a = 1;\nlet b = 2;\nlet c = 3;\n```\n\nEnd.\n";
/// A two-line fence for a node that reports no height.
const NOTE_DOC: &str = "Note:\n\n```note\none\ntwo\n```\n\nEnd.\n";

const DIAGRAM_LABEL: &str = "[diagram: 2 lines]";

#[derive(Debug)]
struct Host {
    state: RenderableState,
    markdown: MarkdownRenderable,
    measures: Sender<u32>,
}

impl Renderable for Host {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        // The test holds the receiver for the whole run.
        let _ = self.measures.send(self.markdown.measure(WIDTH));
        self.state.dirty = true;
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render_recursive(buffer, delta_time);
    }
}

/// A node that draws `x` on one row per line of its fence, from its own top,
/// and keeps the trait's defaults for everything else, including its size.
#[derive(Debug)]
struct Marks {
    state: RenderableState,
    rows: u32,
}

impl Renderable for Marks {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let x = u32::try_from(self.state.left).unwrap_or(0);
        let top = u32::try_from(self.state.top).unwrap_or(0);
        for row in 0..self.rows {
            buffer.draw_text(x, top + row, "xxx", Style::default());
        }
    }
}

struct Harness {
    renderer: CliRenderer,
    measures: Receiver<u32>,
}

impl Harness {
    fn new(content: &str, language: &'static str, hook: MarkdownCodeBlockRenderer) -> Self {
        let markdown = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: content.to_owned(),
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                render_node: Some(create_markdown_code_block_renderer([(language, hook)])),
                renderable: RenderableOptions {
                    width: Some(WIDTH),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        let (measure_tx, measures) = channel();
        let mut renderer = CliRenderer::new(WIDTH, HEIGHT);
        renderer.root().add(Box::new(Host {
            state: RenderableState::default(),
            markdown,
            measures: measure_tx,
        }));
        Self { renderer, measures }
    }

    /// Render two headless frames (the first one hosts the blocks) and return
    /// the rows of the second, trailing spaces removed and blank rows kept,
    /// with the last `measure` report.
    fn settle(&mut self) -> Result<(Vec<String>, u32), Box<dyn std::error::Error>> {
        self.renderer.render_frame_headless();
        let rows = rows(self.renderer.render_frame_headless());
        let measure = self
            .measures
            .try_iter()
            .last()
            .ok_or("no lifecycle pass ran")?;
        Ok((rows, measure))
    }
}

/// The rows in `buffer`, trailing spaces removed, blank rows kept.
fn rows(buffer: &OptimizedBuffer) -> Vec<String> {
    (0..buffer.height())
        .map(|y| {
            let row: String = (0..buffer.width())
                .map(|x| {
                    buffer
                        .cell_text(x, y, None)
                        .map_or_else(|| " ".to_owned(), Cow::into_owned)
                })
                .collect();
            row.trim_end().to_owned()
        })
        .collect()
}

/// The index of the first row that contains `needle`.
fn row_of(rows: &[String], needle: &str) -> Result<usize, String> {
    rows.iter()
        .position(|row| row.contains(needle))
        .ok_or_else(|| format!("no row contains {needle:?}; rows: {rows:#?}"))
}

/// A hook that hosts each fence as one `TextRenderable` with these options.
fn diagram_hook(options: RenderableOptions) -> MarkdownCodeBlockRenderer {
    Rc::new(move |token, context| {
        let label = format!("[diagram: {} lines]", token.text.lines().count());
        let node = TextRenderable::new(context.block_id(), label, options.clone());
        Some(Box::new(node) as Box<dyn Renderable>)
    })
}

#[test]
fn hosted_text_node_without_height_keeps_the_next_paragraph() -> TestResult {
    let mut harness = Harness::new(
        DIAGRAM_DOC,
        "mermaid",
        diagram_hook(RenderableOptions::default()),
    );
    let (rows, _) = harness.settle()?;

    let hosted = row_of(&rows, DIAGRAM_LABEL)?;
    let end = row_of(&rows, "End.")?;
    assert!(
        end > hosted,
        "End. on row {end}, hosted line on row {hosted}"
    );
    assert_eq!(
        rows[hosted].trim(),
        DIAGRAM_LABEL,
        "the hosted line is intact"
    );
    Ok(())
}

#[test]
fn hosted_code_node_without_height_reserves_its_lines() -> TestResult {
    let hook: MarkdownCodeBlockRenderer = Rc::new(|token, context| {
        let node = CodeRenderable::new(
            context.block_id(),
            CodeOptions {
                content: token.text.clone(),
                ..CodeOptions::default()
            },
        );
        Some(Box::new(node) as Box<dyn Renderable>)
    });
    let mut harness = Harness::new(CODE_DOC, "rust", hook);
    let (rows, _) = harness.settle()?;

    let first = row_of(&rows, "let a = 1;")?;
    let second = row_of(&rows, "let b = 2;")?;
    let last = row_of(&rows, "let c = 3;")?;
    assert!(
        first < second && second < last,
        "code lines out of order: {rows:#?}"
    );
    let end = row_of(&rows, "End.")?;
    assert!(
        end > last,
        "End. on row {end}, last code line on row {last}"
    );
    Ok(())
}

#[test]
fn hosted_custom_node_without_measure_reserves_the_flat_height() -> TestResult {
    let hook: MarkdownCodeBlockRenderer = Rc::new(|token, context| {
        let state = RenderableState {
            id: context.block_id().to_owned(),
            ..RenderableState::default()
        };
        let rows = u32::try_from(token.text.lines().count()).unwrap_or(0);
        Some(Box::new(Marks { state, rows }) as Box<dyn Renderable>)
    });
    let mut harness = Harness::new(NOTE_DOC, "note", hook);
    let (rows, _) = harness.settle()?;

    let first = row_of(&rows, "xxx")?;
    let last = rows
        .iter()
        .rposition(|row| row.contains("xxx"))
        .ok_or("no xxx row")?;
    assert_eq!(last - first, 1, "the node draws two rows: {rows:#?}");
    let end = row_of(&rows, "End.")?;
    assert!(end > last, "End. on row {end}, last xxx row {last}");
    Ok(())
}

#[test]
fn explicit_hosted_height_still_wins() -> TestResult {
    let mut harness = Harness::new(
        DIAGRAM_DOC,
        "mermaid",
        diagram_hook(RenderableOptions {
            height: Some(4),
            ..RenderableOptions::default()
        }),
    );
    let (rows, _) = harness.settle()?;

    let hosted = row_of(&rows, DIAGRAM_LABEL)?;
    let end = row_of(&rows, "End.")?;
    assert!(
        end >= hosted + 4,
        "End. on row {end} is inside the hosted node's 4 rows from row {hosted}"
    );
    assert_eq!(
        rows[hosted].trim(),
        DIAGRAM_LABEL,
        "the hosted line is intact"
    );
    Ok(())
}

#[test]
fn measure_counts_hosted_rows() -> TestResult {
    let mut automatic = Harness::new(
        DIAGRAM_DOC,
        "mermaid",
        diagram_hook(RenderableOptions::default()),
    );
    let (automatic_rows, automatic_measure) = automatic.settle()?;

    let mut explicit = Harness::new(
        DIAGRAM_DOC,
        "mermaid",
        diagram_hook(RenderableOptions {
            height: Some(1),
            ..RenderableOptions::default()
        }),
    );
    let (_, explicit_measure) = explicit.settle()?;

    assert_eq!(
        automatic_measure, explicit_measure,
        "a one-line hosted node of automatic height measures as one of height 1"
    );
    let end = row_of(&automatic_rows, "End.")?;
    assert_eq!(
        usize::try_from(automatic_measure)?,
        end + 1,
        "measure counts the rows the document draws, through End."
    );
    Ok(())
}

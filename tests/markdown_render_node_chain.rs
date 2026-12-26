//! Behaviour tests for one render node that chains several hooks.
//!
//! `MarkdownRenderNode::chain` joins a math hook and a code-block hook into
//! one node for the single `render_node` slot. Each member is offered the
//! blocks its own scope accepts, in chain order, and the first that returns a
//! node wins. A chain of scoped members still keeps adjacent prose in one
//! block.
//!
//! The renderable is driven through `CliRenderer`. A small host renderable
//! owns it and forwards each lifecycle pass and draw to it.

#![cfg(feature = "markdown")]

use std::borrow::Cow;
use std::rc::Rc;

use cellblit::MarkdownStyle;
use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::MarkdownOptions as LayoutOptions;
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownCodeBlockRenderer, MarkdownMathRenderer, MarkdownOptions,
    MarkdownRenderNode, MarkdownRenderable, MarkdownTokenKind, RenderContext, Renderable,
    RenderableOptions, RenderableState, TextRenderable, create_markdown_code_block_renderer,
    create_markdown_math_renderer,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const WIDTH: u32 = 30;
const HEIGHT: u32 = 12;

/// A paragraph, a display-math block, a mermaid fence, a paragraph.
const MATH_AND_DIAGRAM_DOC: &str =
    "Before\n\n$$\nx^2\n$$\n\n```mermaid\ngraph LR\nA --> B\n```\n\nAfter\n";
/// A mermaid fence and a rust fence between two paragraphs.
const TWO_FENCES_DOC: &str =
    "Start\n\n```mermaid\ngraph LR\n```\n\n```rust\nlet a = 1;\n```\n\nEnd\n";
/// Two paragraphs, display math, a mermaid fence, a paragraph.
const PROSE_MATH_DIAGRAM_DOC: &str =
    "One.\n\nTwo.\n\n$$\nx^2\n$$\n\n```mermaid\ngraph LR\n```\n\nThree.\n";
/// Two paragraphs, display math, a paragraph.
const PROSE_MATH_DOC: &str = "One.\n\nTwo.\n\n$$\nx^2\n$$\n\nThree.\n";

const MATH_LABEL: &str = "[math: x^2]";

#[derive(Debug)]
struct Host {
    state: RenderableState,
    markdown: MarkdownRenderable,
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
        self.state.dirty = true;
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render_recursive(buffer, delta_time);
    }
}

struct Harness {
    renderer: CliRenderer,
}

impl Harness {
    fn new(markdown: MarkdownRenderable) -> Self {
        let mut renderer = CliRenderer::new(WIDTH, HEIGHT);
        renderer.root().add(Box::new(Host {
            state: RenderableState::default(),
            markdown,
        }));
        Self { renderer }
    }

    /// Render two headless frames (the first one hosts the blocks) and return
    /// the rows of the second, trailing spaces removed and blank rows kept.
    fn settle(&mut self) -> Vec<String> {
        self.renderer.render_frame_headless();
        rows(self.renderer.render_frame_headless())
    }
}

/// A widget for `content` with display math on, no margin, 30 columns wide.
fn markdown(content: &str, hook: MarkdownRenderNode) -> MarkdownRenderable {
    MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: content.to_owned(),
            style: MarkdownStyle {
                margin: 0,
                ..MarkdownStyle::default()
            },
            render_node: Some(hook),
            layout: LayoutOptions {
                math: true,
                ..LayoutOptions::default()
            },
            renderable: RenderableOptions {
                width: Some(WIDTH),
                ..RenderableOptions::default()
            },
            ..MarkdownOptions::default()
        },
    )
}

/// The token kinds of `markdown`'s top-level blocks.
fn kinds(markdown: &MarkdownRenderable) -> Vec<MarkdownTokenKind> {
    (markdown.block_states().iter())
        .map(|state| state.token().kind)
        .collect()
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

/// A math hook that hosts each display-math block as `[math: <source>]`.
fn math_hook() -> MarkdownMathRenderer {
    Rc::new(|math, context| {
        let label = format!("[math: {}]", math.source.trim());
        let node = TextRenderable::new(context.block_id(), label, RenderableOptions::default());
        Some(Box::new(node) as Box<dyn Renderable>)
    })
}

/// A code-block hook that hosts each fence as one fixed label.
fn label_hook(label: &'static str) -> MarkdownCodeBlockRenderer {
    Rc::new(move |_token, context| {
        let node = TextRenderable::new(context.block_id(), label, RenderableOptions::default());
        Some(Box::new(node) as Box<dyn Renderable>)
    })
}

/// The C1 chain: the math hook, then a mermaid hook labelled `[diagram]`.
fn math_then_diagram() -> MarkdownRenderNode {
    create_markdown_math_renderer(math_hook()).chain(create_markdown_code_block_renderer([(
        "mermaid",
        label_hook("[diagram]"),
    )]))
}

/// Row C1.
#[test]
fn chained_math_and_code_hooks_replace_both_blocks() -> TestResult {
    let rows = Harness::new(markdown(MATH_AND_DIAGRAM_DOC, math_then_diagram())).settle();

    let math = row_of(&rows, MATH_LABEL)?;
    let diagram = row_of(&rows, "[diagram]")?;
    let before = row_of(&rows, "Before")?;
    let after = row_of(&rows, "After")?;
    assert_eq!(rows[math].trim(), MATH_LABEL, "the math row is the hook's");
    assert_eq!(
        rows[diagram].trim(),
        "[diagram]",
        "the fence row is the hook's"
    );
    assert!(
        before < math && math < diagram && diagram < after,
        "rows out of document order: {rows:#?}"
    );
    Ok(())
}

/// Row C2.
#[test]
fn chain_calls_hooks_in_order_and_passes_on_a_declined_block() -> TestResult {
    let first = create_markdown_code_block_renderer([("mermaid", label_hook("[first]"))]);
    let second = create_markdown_code_block_renderer([
        ("mermaid", label_hook("[second]")),
        ("rust", label_hook("[rust]")),
    ]);
    let rows = Harness::new(markdown(TWO_FENCES_DOC, first.chain(second))).settle();

    let first_row = row_of(&rows, "[first]")?;
    let rust_row = row_of(&rows, "[rust]")?;
    assert_eq!(rows[first_row].trim(), "[first]", "the first member wins");
    assert_eq!(
        rows[rust_row].trim(),
        "[rust]",
        "the second member takes rust"
    );
    assert!(
        !rows.iter().any(|row| row.contains("[second]")),
        "the second member was called for the mermaid fence: {rows:#?}"
    );
    Ok(())
}

/// Row C3.
#[test]
fn chained_scoped_hooks_keep_prose_coalesced() {
    let states = markdown(PROSE_MATH_DIAGRAM_DOC, math_then_diagram()).block_states();

    assert_eq!(states.len(), 4, "block count");
    let kinds: Vec<_> = states.iter().map(|state| state.token().kind).collect();
    assert_eq!(
        kinds,
        [
            MarkdownTokenKind::Paragraph,
            MarkdownTokenKind::Math,
            MarkdownTokenKind::Code,
            MarkdownTokenKind::Paragraph,
        ]
    );
    assert!(states[0].raw().contains("One."), "{:?}", states[0].raw());
    assert!(states[0].raw().contains("Two."), "{:?}", states[0].raw());
}

/// Row G1, a guard: a lone math hook behaves as it does today.
#[test]
fn math_hook_alone_keeps_prose_coalesced_and_replaces_display_math() -> TestResult {
    let widget = markdown(PROSE_MATH_DOC, create_markdown_math_renderer(math_hook()));
    let kinds = kinds(&widget);
    let rows = Harness::new(widget).settle();

    assert_eq!(
        kinds,
        [
            MarkdownTokenKind::Paragraph,
            MarkdownTokenKind::Math,
            MarkdownTokenKind::Paragraph,
        ]
    );
    let math = row_of(&rows, MATH_LABEL)?;
    assert_eq!(rows[math].trim(), MATH_LABEL, "the math row is the hook's");
    let three = row_of(&rows, "Three.")?;
    assert!(three > math, "Three. on row {three}, math on row {math}");
    Ok(())
}

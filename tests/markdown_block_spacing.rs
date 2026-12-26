//! Behaviour tests for the rows of hosted Markdown blocks.
//!
//! A child that `MarkdownRenderable::set_block_children` builds takes the rows
//! that the flat draw gives its block, in both layouts, as upstream
//! `MarkdownRenderable` (`src/renderables/Markdown.ts` of `anomalyco/opentui`)
//! does in top-level mode. A child that a render-node hook returns gets no
//! blank row after it, as in upstream's coalesced mode.
//!
//! The renderable is driven through `CliRenderer`. A small host renderable
//! owns it and reports, after each lifecycle pass, whether each block tracks
//! the inter-block margin.
#![cfg(feature = "markdown")]

use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::MarkdownStyle;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{
    BlockState, CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderNode,
    MarkdownRenderable, RenderContext, Renderable, RenderableOptions, RenderableState,
    TextRenderable,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;
/// Non-blank drawn rows with their row index.
type Rows = Vec<(u32, String)>;

const WIDTH: u32 = 30;
const HEIGHT: u32 = 12;

/// A paragraph, a two-column table and a paragraph.
const TABLE_DOC: &str = "Intro.\n\n| A | B |\n|---|---|\n| x | yy |\n\nOutro.\n";
/// A heading, a paragraph and a code block.
const HEADING_DOC: &str = "# Title\n\nFirst paragraph.\n\n```rust\nfn main() {}\n```\n";

#[derive(Debug)]
struct Host {
    state: RenderableState,
    markdown: MarkdownRenderable,
    tracks: Sender<Vec<bool>>,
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
        let tracks = self
            .markdown
            .block_states()
            .iter()
            .map(BlockState::tracks_inter_block_margin)
            .collect();
        // The test holds the receiver for the whole run.
        let _ = self.tracks.send(tracks);
        self.state.dirty = true;
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render_recursive(buffer, delta_time);
    }
}

/// How the widget is set up for one frame.
struct Setup {
    content: &'static str,
    block_children: bool,
    upstream_layout: bool,
    hook: Option<MarkdownRenderNode>,
}

/// One headless frame of `setup`: the drawn rows and, after the lifecycle
/// pass, whether each block tracks the inter-block margin.
fn frame(setup: Setup) -> Result<(Rows, Vec<bool>), Box<dyn std::error::Error>> {
    let mut markdown = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: setup.content.to_owned(),
            style: MarkdownStyle {
                margin: 0,
                ..MarkdownStyle::default()
            },
            ..MarkdownOptions::default()
        },
    );
    markdown.set_block_children(setup.block_children);
    if setup.upstream_layout {
        let mut layout = markdown.layout();
        layout.upstream_block_layout = true;
        markdown.set_layout(layout);
    }
    if let Some(hook) = setup.hook {
        markdown.set_render_node(Some(hook));
    }
    let (tracks_tx, tracks) = channel();
    let mut renderer = CliRenderer::new(WIDTH, HEIGHT);
    renderer.root().add(Box::new(Host {
        state: RenderableState::default(),
        markdown,
        tracks: tracks_tx,
    }));
    let rows = rows(renderer.render_frame_headless());
    let tracks = last(&tracks).ok_or("no lifecycle pass ran")?;
    Ok((rows, tracks))
}

fn last(tracks: &Receiver<Vec<bool>>) -> Option<Vec<bool>> {
    tracks.try_iter().last()
}

/// The non-blank rows in `buffer` with their row index, trailing spaces
/// removed.
fn rows(buffer: &OptimizedBuffer) -> Rows {
    let mut out = Vec::new();
    for y in 0..buffer.height() {
        let row: String = (0..buffer.width())
            .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            })
            .collect();
        let row = row.trim_end().to_owned();
        if !row.is_empty() {
            out.push((y, row));
        }
    }
    out
}

/// Pair each literal row with its row index.
fn at(rows: &[(u32, &str)]) -> Rows {
    rows.iter()
        .map(|(y, row)| (*y, (*row).to_owned()))
        .collect()
}

/// A hook that draws each table as a one-row `TABLE`.
fn table_hook() -> MarkdownRenderNode {
    MarkdownRenderNode::new(|token, _ctx| {
        token.raw.starts_with('|').then(|| {
            let mut custom = TextRenderable::new("custom", "TABLE", RenderableOptions::default());
            custom.state_mut().height = Some(1);
            Box::new(custom) as Box<dyn Renderable>
        })
    })
}

/// M1: in the compact layout, a hosted table keeps the blank row after it,
/// as the flat draw and upstream's top-level mode do (`Outro.` at row 5).
#[test]
fn a_hosted_table_keeps_the_blank_row_after_it() -> TestResult {
    let (rows, tracks) = frame(Setup {
        content: TABLE_DOC,
        block_children: true,
        upstream_layout: false,
        hook: None,
    })?;
    let expected = at(&[(0, "Intro."), (2, "A  B"), (3, "x  yy"), (5, "Outro.")]);
    assert_eq!(rows.len(), expected.len(), "drawn rows: {rows:?}");
    for (got, want) in rows.iter().zip(&expected) {
        assert_eq!(got, want);
    }
    assert_eq!(
        tracks,
        [true, true, true],
        "default children track the margin"
    );
    Ok(())
}

/// M2: with the upstream layout, hosted blocks take the flat draw's rows,
/// which are upstream's: 0, 2 and 4.
#[test]
fn upstream_layout_spaces_hosted_blocks_like_the_flat_draw() -> TestResult {
    let (hosted, _) = frame(Setup {
        content: HEADING_DOC,
        block_children: true,
        upstream_layout: true,
        hook: None,
    })?;
    let (flat, _) = frame(Setup {
        content: HEADING_DOC,
        block_children: false,
        upstream_layout: true,
        hook: None,
    })?;
    let expected = at(&[(0, "Title"), (2, "First paragraph."), (4, "fn main() {}")]);
    assert_eq!(hosted.len(), expected.len(), "drawn rows: {hosted:?}");
    for (got, want) in hosted.iter().zip(&expected) {
        assert_eq!(got, want);
    }
    assert_eq!(hosted, flat, "the same rows as the flat draw");
    Ok(())
}

/// M3: a hook's child gets the blank row before it but none after it, as
/// in upstream's coalesced mode (`Outro.` at row 3).
#[test]
fn a_hook_child_gets_no_blank_row_after_it() -> TestResult {
    let (rows, tracks) = frame(Setup {
        content: TABLE_DOC,
        block_children: false,
        upstream_layout: true,
        hook: Some(table_hook()),
    })?;
    let expected = at(&[(0, "Intro."), (2, "TABLE"), (3, "Outro.")]);
    assert_eq!(rows.len(), expected.len(), "drawn rows: {rows:?}");
    for (got, want) in rows.iter().zip(&expected) {
        assert_eq!(got, want);
    }
    assert_eq!(
        tracks,
        [true, false, true],
        "the hook's child does not track the margin"
    );
    Ok(())
}

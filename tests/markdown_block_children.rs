//! Behaviour tests for `MarkdownRenderable::set_block_children`.
//!
//! With the option on and no render-node hook, the renderable hosts one child
//! per top-level block, as upstream `MarkdownRenderable` does in its
//! top-level mode (`src/renderables/Markdown.ts` of `anomalyco/opentui`): a
//! nested markdown renderable for a text block and a `CodeRenderable` for a
//! fenced code block. The drawn rows stay those of the flat draw.
//!
//! An edited block keeps its child's handle and position while its kind is
//! unchanged, and gets a new child at its position when its kind changes, as
//! upstream does.
//!
//! The renderable is driven through `CliRenderer`. A small host renderable
//! owns it, applies the commands the test sends before each lifecycle pass,
//! and reports the hosted children's handles after it.

#![cfg(feature = "markdown")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    BlockState, CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderNode,
    MarkdownRenderable, RenderContext, Renderable, RenderableHandle, RenderableOptions,
    RenderableState, TextRenderable,
};
use cellblit::{MarkdownStyle, Style};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const WIDTH: u32 = 30;
const HEIGHT: u32 = 12;

/// A heading, a paragraph and a code block, separated by blank lines.
const DOC: &str = "# Title\n\nFirst paragraph.\n\n```rust\nfn main() {}\n```\n";
/// `DOC` with only the paragraph changed.
const EDITED: &str = "# Title\n\nSecond paragraph.\n\n```rust\nfn main() {}\n```\n";
/// `DOC` with the paragraph turned into a heading.
const KIND_EDITED: &str = "# Title\n\n## Second\n\n```rust\nfn main() {}\n```\n";

/// The rows the flat draw gives for `DOC` at `WIDTH`, blank rows left out.
const DOC_ROWS: [&str; 3] = ["Title", "First paragraph.", "fn main() {}"];

#[derive(Debug)]
enum Command {
    Content(&'static str),
    Style(Box<MarkdownStyle>),
    BlockChildren(bool),
    Hook(MarkdownRenderNode),
}

/// What the host saw after a lifecycle pass.
#[derive(Clone, Debug)]
struct Report {
    block_children: bool,
    handles: Vec<RenderableHandle>,
    ids: Vec<String>,
    hosted_states: usize,
    /// `BlockState::can_update_in_place` of each block, in block order.
    in_place: Vec<bool>,
}

#[derive(Debug)]
struct Host {
    state: RenderableState,
    markdown: MarkdownRenderable,
    commands: Receiver<Command>,
    reports: Sender<Report>,
}

impl Renderable for Host {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        for command in self.commands.try_iter() {
            match command {
                Command::Content(content) => self.markdown.set_content(content),
                Command::Style(style) => self.markdown.set_style(*style),
                Command::BlockChildren(on) => self.markdown.set_block_children(on),
                Command::Hook(hook) => self.markdown.set_render_node(Some(hook)),
            }
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        let children = self.markdown.children();
        // The test holds the receiver for the whole run.
        let _ = self.reports.send(Report {
            block_children: self.markdown.block_children(),
            handles: children.iter().map(|child| child.handle()).collect(),
            ids: children.iter().map(|child| child.id().to_owned()).collect(),
            hosted_states: self
                .markdown
                .block_states()
                .iter()
                .filter(|block| block.hosted().is_some())
                .count(),
            in_place: self
                .markdown
                .block_states()
                .iter()
                .map(BlockState::can_update_in_place)
                .collect(),
        });
        self.state.dirty = true;
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render_recursive(buffer, delta_time);
    }
}

struct Harness {
    renderer: CliRenderer,
    commands: Sender<Command>,
    reports: Receiver<Report>,
}

impl Harness {
    fn new(content: &str, block_children: bool) -> Self {
        let mut markdown = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: content.to_owned(),
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                ..MarkdownOptions::default()
            },
        );
        markdown.set_block_children(block_children);
        let (commands, command_rx) = channel();
        let (report_tx, reports) = channel();
        let mut renderer = CliRenderer::new(WIDTH, HEIGHT);
        renderer.root().add(Box::new(Host {
            state: RenderableState::default(),
            markdown,
            commands: command_rx,
            reports: report_tx,
        }));
        Self {
            renderer,
            commands,
            reports,
        }
    }

    fn send(&self, command: Command) -> TestResult {
        self.commands.send(command)?;
        Ok(())
    }

    /// Render one headless frame; return the drawn rows and the last report.
    fn frame(&mut self) -> Result<(Vec<String>, Report), Box<dyn std::error::Error>> {
        let rows = rows(self.renderer.render_frame_headless());
        let report = self
            .reports
            .try_iter()
            .last()
            .ok_or("no lifecycle pass ran")?;
        Ok((rows, report))
    }
}

/// The rows in `buffer`, trailing spaces and blank rows left out.
fn rows(buffer: &OptimizedBuffer) -> Vec<String> {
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
            out.push(row);
        }
    }
    out
}

#[test]
fn default_is_off_and_hosts_no_children() -> TestResult {
    let mut harness = Harness::new(DOC, false);
    let (rows, report) = harness.frame()?;
    assert!(!report.block_children, "block_children defaults to false");
    assert_eq!(report.handles.len(), 0);
    assert_eq!(rows, DOC_ROWS);
    Ok(())
}

#[test]
fn on_hosts_one_child_per_block_and_draws_the_flat_rows() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (rows, report) = harness.frame()?;
    assert!(report.block_children, "block_children reads back true");
    assert_eq!(report.handles.len(), 3);
    assert_eq!(report.ids, ["md-block-0", "md-block-1", "md-block-2"]);
    assert_eq!(report.hosted_states, 3);
    assert_eq!(rows, DOC_ROWS);
    Ok(())
}

#[test]
fn editing_the_paragraph_keeps_the_other_children() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, before) = harness.frame()?;
    assert_eq!(before.handles.len(), 3);
    harness.send(Command::Content(EDITED))?;
    let (rows, after) = harness.frame()?;
    assert_eq!(after.handles.len(), 3);
    // The paragraph keeps its kind, so every child keeps its handle and
    // position.
    assert_eq!(after.handles, before.handles);
    assert_eq!(after.ids, ["md-block-0", "md-block-1", "md-block-2"]);
    assert_eq!(rows, ["Title", "Second paragraph.", "fn main() {}"]);
    Ok(())
}

#[test]
fn a_block_that_changes_kind_gets_a_new_child_in_its_place() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, before) = harness.frame()?;
    let [heading, paragraph, code] = before.handles[..] else {
        return Err("three handles before the edit".into());
    };
    harness.send(Command::Content(KIND_EDITED))?;
    let (rows, after) = harness.frame()?;
    assert_eq!(after.ids, ["md-block-0", "md-block-1", "md-block-2"]);
    let [new_heading, new_block, new_code] = after.handles[..] else {
        return Err("three handles after the edit".into());
    };
    assert_eq!(new_heading, heading, "the heading keeps its child");
    assert_eq!(new_code, code, "the code block keeps its child");
    assert_ne!(
        new_block, paragraph,
        "the block that changed kind gets a new child"
    );
    assert_eq!(rows, ["Title", "Second", "fn main() {}"]);
    Ok(())
}

#[test]
fn built_children_can_update_in_place() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, built) = harness.frame()?;
    assert_eq!(built.hosted_states, 3);
    assert_eq!(built.in_place, [true, true, true]);
    harness.send(Command::Hook(MarkdownRenderNode::new(|token, _ctx| {
        token.raw.starts_with("```").then(|| {
            let mut custom = TextRenderable::new("custom", "CUSTOM", RenderableOptions::default());
            custom.state_mut().height = Some(1);
            Box::new(custom) as Box<dyn Renderable>
        })
    })))?;
    let (rows, hooked) = harness.frame()?;
    assert_eq!(hooked.ids, ["custom"]);
    // Only the hook's child is replaced rather than updated.
    assert_eq!(hooked.in_place, [true, true, false]);
    assert_eq!(rows, ["Title", "First paragraph.", "CUSTOM"]);
    Ok(())
}

/// Upstream `b9028c3e`: a style change reruns every custom render-node
/// callback before the next layout. The unchanged-content frame is the
/// negative control: it must keep the old custom child and must not rerun it.
#[test]
fn a_style_change_rebuilds_custom_render_nodes_but_an_unchanged_document_does_not() -> TestResult {
    let mut harness = Harness::new("# Title\n", false);
    let calls = Rc::new(Cell::new(0));
    let label = Rc::new(RefCell::new(String::from("before")));
    harness.send(Command::Hook(MarkdownRenderNode::new({
        let calls = Rc::clone(&calls);
        let label = Rc::clone(&label);
        move |_token, _context| {
            calls.set(calls.get() + 1);
            let mut custom = TextRenderable::new(
                "custom",
                label.borrow().clone(),
                RenderableOptions::default(),
            );
            custom.state_mut().height = Some(1);
            Some(Box::new(custom))
        }
    })))?;

    let (rows, before) = harness.frame()?;
    assert_eq!(rows, ["before"]);
    assert_eq!(calls.get(), 1);
    let original = before.handles[0];

    harness.send(Command::Content("# Title\n"))?;
    let (rows, unchanged) = harness.frame()?;
    assert_eq!(
        rows,
        ["before"],
        "unchanged content does not rebuild the node"
    );
    assert_eq!(calls.get(), 1, "unchanged content does not invoke the hook");
    assert_eq!(unchanged.handles, [original]);

    *label.borrow_mut() = String::from("after");
    let mut updated_style = MarkdownStyle {
        margin: 0,
        ..MarkdownStyle::default()
    };
    updated_style.body = Style::fg(Rgba::from_rgb_u8(50, 100, 150));
    harness.send(Command::Style(Box::new(updated_style)))?;
    let (rows, restyled) = harness.frame()?;
    assert_eq!(rows, ["after"]);
    assert_eq!(calls.get(), 2, "the restyle invokes the custom render node");
    assert_ne!(
        restyled.handles,
        [original],
        "the restyle replaces the child"
    );
    Ok(())
}

#[test]
fn turning_it_off_removes_every_child() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, on) = harness.frame()?;
    assert_eq!(on.handles.len(), 3);
    harness.send(Command::BlockChildren(false))?;
    let (rows, off) = harness.frame()?;
    assert!(!off.block_children, "block_children reads back false");
    assert_eq!(off.handles.len(), 0);
    assert_eq!(off.hosted_states, 0);
    assert_eq!(rows, DOC_ROWS);
    Ok(())
}

#[test]
fn a_render_node_hook_takes_over() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    harness.send(Command::Hook(MarkdownRenderNode::new(|token, _ctx| {
        (token.raw == "First paragraph.\n").then(|| {
            let mut custom = TextRenderable::new("custom", "CUSTOM", RenderableOptions::default());
            custom.state_mut().height = Some(1);
            Box::new(custom) as Box<dyn Renderable>
        })
    })))?;
    let (rows, report) = harness.frame()?;
    assert!(report.block_children, "block_children stays on");
    assert_eq!(report.ids, ["custom"]);
    assert_eq!(rows, ["Title", "CUSTOM", "fn main() {}"]);
    Ok(())
}

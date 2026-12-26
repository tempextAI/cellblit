//! Behaviour tests for hosted Markdown tables in block-children mode.
//!
//! With `MarkdownRenderable::set_block_children` on and no render-node hook,
//! upstream `MarkdownRenderable` (`src/renderables/Markdown.ts` of
//! `anomalyco/opentui`) hosts each table block as a `TextTableRenderable`
//! built from the table's cells and the Markdown table options. In upstream's
//! top-level mode an unset table style means borderless columns two cells
//! apart, sized to their content.
//!
//! The renderable is driven through `CliRenderer`. A small host renderable
//! owns it, applies the commands the test sends before each lifecycle pass,
//! and reports the hosted children after it.

#![cfg(feature = "markdown")]

use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::MarkdownStyle;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderNode, MarkdownRenderable,
    MarkdownTableOptions, RenderContext, Renderable, RenderableHandle, RenderableOptions,
    RenderableState, TextRenderable,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;
/// Non-blank drawn rows with their row index.
type Rows = Vec<(u32, String)>;

const WIDTH: u32 = 30;
const HEIGHT: u32 = 12;

/// A paragraph and a two-column table.
const DOC: &str = "Intro.\n\n| A | B |\n|---|---|\n| x | yy |\n";
/// `DOC` with only the paragraph changed.
const EDITED: &str = "Changed.\n\n| A | B |\n|---|---|\n| x | yy |\n";
/// `DOC` with only one table cell changed.
const CELL_EDITED: &str = "Intro.\n\n| A | B |\n|---|---|\n| x | zz |\n";
/// `DOC` with a paragraph after the table.
const DOC_WITH_OUTRO: &str = "Intro.\n\n| A | B |\n|---|---|\n| x | yy |\n\nOutro.\n";

#[derive(Debug)]
enum Command {
    Content(&'static str),
    TableOptions(MarkdownTableOptions),
    Hook(MarkdownRenderNode),
}

/// What the host saw after a lifecycle pass.
#[derive(Clone, Debug)]
struct Report {
    handles: Vec<RenderableHandle>,
    ids: Vec<String>,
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
                Command::TableOptions(options) => self.markdown.set_table_options(options),
                Command::Hook(hook) => self.markdown.set_render_node(Some(hook)),
            }
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        let children = self.markdown.children();
        // The test holds the receiver for the whole run.
        let _ = self.reports.send(Report {
            handles: children.iter().map(|child| child.handle()).collect(),
            ids: children.iter().map(|child| child.id().to_owned()).collect(),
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
    fn frame(&mut self) -> Result<(Rows, Report), Box<dyn std::error::Error>> {
        let rows = rows(self.renderer.render_frame_headless());
        let report = self
            .reports
            .try_iter()
            .last()
            .ok_or("no lifecycle pass ran")?;
        Ok((rows, report))
    }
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

#[test]
fn a_table_block_is_hosted_as_borderless_columns() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (rows, report) = harness.frame()?;
    assert_eq!(report.handles.len(), 2);
    assert_eq!(report.ids, ["md-block-0", "md-block-1"]);
    assert_eq!(rows, at(&[(0, "Intro."), (2, "A  B"), (3, "x  yy")]));
    Ok(())
}

#[test]
fn bordered_table_options_give_a_boxed_table_of_its_own_height() -> TestResult {
    let mut harness = Harness::new(DOC_WITH_OUTRO, true);
    harness.send(Command::TableOptions(MarkdownTableOptions {
        borders: Some(true),
        ..MarkdownTableOptions::default()
    }))?;
    let (rows, report) = harness.frame()?;
    assert_eq!(report.ids, ["md-block-0", "md-block-1", "md-block-2"]);
    assert_eq!(
        rows,
        at(&[
            (0, "Intro."),
            (2, "┌─┬──┐"),
            (3, "│A│B │"),
            (4, "├─┼──┤"),
            (5, "│x│yy│"),
            (6, "└─┴──┘"),
            // A blank row follows the table, as in the flat draw and
            // upstream's top-level mode.
            (8, "Outro."),
        ])
    );
    assert_eq!(report.handles.len(), 3);
    Ok(())
}

#[test]
fn editing_the_paragraph_keeps_the_table_child() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, before) = harness.frame()?;
    assert_eq!(before.handles.len(), 2);
    harness.send(Command::Content(EDITED))?;
    let (rows, after) = harness.frame()?;
    // The paragraph keeps its kind, so both children keep their handles and
    // positions.
    assert_eq!(after.handles, before.handles);
    assert_eq!(rows, at(&[(0, "Changed."), (2, "A  B"), (3, "x  yy")]));
    Ok(())
}

#[test]
fn editing_a_table_cell_keeps_the_table_child() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, before) = harness.frame()?;
    assert_eq!(before.handles.len(), 2);
    harness.send(Command::Content(CELL_EDITED))?;
    let (rows, after) = harness.frame()?;
    assert_eq!(after.handles, before.handles);
    assert_eq!(after.ids, ["md-block-0", "md-block-1"]);
    assert_eq!(rows, at(&[(0, "Intro."), (2, "A  B"), (3, "x  zz")]));
    Ok(())
}

#[test]
fn with_block_children_off_the_flat_draw_keeps_the_table() -> TestResult {
    let mut harness = Harness::new(DOC, false);
    harness.send(Command::TableOptions(MarkdownTableOptions::default()))?;
    let (rows, report) = harness.frame()?;
    assert_eq!(report.handles.len(), 0);
    assert!(report.ids.is_empty(), "no child is hosted");
    assert_eq!(rows, at(&[(0, "Intro."), (2, "A│B │"), (3, "x│yy│")]));
    Ok(())
}

#[test]
fn a_hook_claimed_table_draws_no_cells_below_its_child() -> TestResult {
    // A hook claims the table: the flat draw must skip the table's last row
    // too, not only the rows before it.
    let mut harness = Harness::new(DOC_WITH_OUTRO, false);
    harness.send(Command::Hook(MarkdownRenderNode::new(|token, _ctx| {
        token.raw.starts_with('|').then(|| {
            let mut custom = TextRenderable::new("custom", "TABLE", RenderableOptions::default());
            custom.state_mut().height = Some(1);
            Box::new(custom) as Box<dyn Renderable>
        })
    })))?;
    let (rows, report) = harness.frame()?;
    assert_eq!(report.ids, ["custom"]);
    assert_eq!(rows, at(&[(0, "Intro."), (2, "TABLE"), (3, "Outro.")]));
    assert!(
        rows.iter().all(|(_, row)| !row.contains('x')),
        "no table cell is drawn outside the hosted child"
    );
    Ok(())
}

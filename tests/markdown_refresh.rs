//! Behaviour tests for `clear_cache`, `refresh_styles` and live table
//! options on the retained Markdown renderable.
//!
//! Upstream `MarkdownRenderable` (`src/renderables/Markdown.ts` of
//! `anomalyco/opentui`) has `clearCache`, which drops the parsed blocks and
//! rebuilds them, `refreshStyles`, which re-renders the blocks with the
//! current style, and a `tableOptions` setter that applies the new options to
//! every hosted table. With `MarkdownRenderable::set_block_children` on, the
//! hosted children copy the style and table options when they are built, so
//! these calls rebuild them.
//!
//! The renderable is driven through `CliRenderer`. A small host renderable
//! owns it, applies the commands the test sends before each lifecycle pass,
//! and reports the hosted children after it.

#![cfg(feature = "markdown")]

use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderable, MarkdownTableOptions,
    RenderContext, Renderable, RenderableHandle, RenderableState,
};
use cellblit::{MarkdownStyle, Style};

type TestResult = Result<(), Box<dyn std::error::Error>>;
/// Non-blank drawn rows with their row index.
type Rows = Vec<(u32, String)>;
/// A foreground colour as red, green and blue bytes.
type Rgb = (u8, u8, u8);
/// The drawn rows, the colour of the first `T` on row 0, and the report.
type FgFrame = (Rows, Option<Rgb>, Report);

const WIDTH: u32 = 30;
const HEIGHT: u32 = 12;

/// A paragraph and a two-column table.
const DOC: &str = "Intro.\n\n| A | B |\n|---|---|\n| x | yy |\n";
/// A heading and a paragraph.
const HEADED: &str = "# Title\n\nBody.\n";

#[derive(Debug)]
enum Command {
    TableOptions(MarkdownTableOptions),
    Style(Box<MarkdownStyle>),
    ClearCache,
    RefreshStyles,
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
                Command::TableOptions(options) => self.markdown.set_table_options(options),
                Command::Style(style) => self.markdown.set_style(*style),
                Command::ClearCache => self.markdown.clear_cache(),
                Command::RefreshStyles => self.markdown.refresh_styles(),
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
        let (rows, _, report) = self.frame_with_fg()?;
        Ok((rows, report))
    }

    /// As [`frame`](Self::frame), with the foreground of the first `T` on
    /// row 0, if there is one.
    fn frame_with_fg(&mut self) -> Result<FgFrame, Box<dyn std::error::Error>> {
        let buffer = self.renderer.render_frame_headless();
        let fg = (0..buffer.width())
            .filter_map(|x| buffer.get(x, 0))
            .find(|cell| cell.content == CellContent::Char('T'))
            .map(|cell| cell.fg.to_rgb_u8());
        let rows = rows(buffer);
        let report = self
            .reports
            .try_iter()
            .last()
            .ok_or("no lifecycle pass ran")?;
        Ok((rows, fg, report))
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
fn clear_cache_rebuilds_every_hosted_child() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (_, before) = harness.frame()?;
    assert_eq!(before.handles.len(), 2);
    harness.send(Command::ClearCache)?;
    let (rows, after) = harness.frame()?;
    assert_eq!(after.handles.len(), 2);
    assert!(
        before
            .handles
            .iter()
            .all(|handle| !after.handles.contains(handle)),
        "no old child remains"
    );
    assert_eq!(after.ids, ["md-block-0", "md-block-1"]);
    assert_eq!(rows, at(&[(0, "Intro."), (2, "A  B"), (3, "x  yy")]));
    Ok(())
}

#[test]
fn bordered_table_options_after_the_first_pass_rebuild_only_the_table() -> TestResult {
    let mut harness = Harness::new(DOC, true);
    let (first, before) = harness.frame()?;
    assert_eq!(first, at(&[(0, "Intro."), (2, "A  B"), (3, "x  yy")]));
    let [paragraph, table] = before.handles[..] else {
        return Err("two handles before the change".into());
    };
    harness.send(Command::TableOptions(MarkdownTableOptions {
        borders: Some(true),
        ..MarkdownTableOptions::default()
    }))?;
    let (rows, after) = harness.frame()?;
    assert_eq!(
        rows,
        at(&[
            (0, "Intro."),
            (2, "┌─┬──┐"),
            (3, "│A│B │"),
            (4, "├─┼──┤"),
            (5, "│x│yy│"),
            (6, "└─┴──┘"),
        ])
    );
    assert_eq!(after.handles.len(), 2);
    assert!(
        after.handles.contains(&paragraph),
        "the paragraph keeps its child"
    );
    assert!(
        !after.handles.contains(&table),
        "the table gets a new child"
    );
    Ok(())
}

#[test]
fn a_style_change_rebuilds_every_hosted_child_with_the_new_colour() -> TestResult {
    let mut harness = Harness::new(HEADED, true);
    let (_, first, before) = harness.frame_with_fg()?;
    assert_eq!(first, Some((255, 107, 107)));
    harness.send(Command::Style(Box::new(MarkdownStyle {
        margin: 0,
        h1: Style::fg(Rgba::from_rgb_u8(10, 200, 30)).with_bold(),
        ..MarkdownStyle::default()
    })))?;
    let (rows, styled, after_style) = harness.frame_with_fg()?;
    assert_eq!(styled, Some((10, 200, 30)));
    assert_eq!(after_style.handles.len(), 2);
    assert!(
        before
            .handles
            .iter()
            .all(|handle| !after_style.handles.contains(handle)),
        "the style change rebuilds every hosted child"
    );
    assert_eq!(rows.len(), 2);

    harness.send(Command::RefreshStyles)?;
    let (_, refreshed, after_refresh) = harness.frame_with_fg()?;
    assert_eq!(refreshed, Some((10, 200, 30)));
    assert!(
        after_style
            .handles
            .iter()
            .all(|handle| !after_refresh.handles.contains(handle)),
        "an explicit refresh rebuilds every hosted child again"
    );
    Ok(())
}

#[test]
fn in_flat_mode_clear_cache_keeps_the_rows_and_hosts_nothing() -> TestResult {
    let mut harness = Harness::new(DOC, false);
    let (first, _) = harness.frame()?;
    assert_eq!(first, at(&[(0, "Intro."), (2, "A│B │"), (3, "x│yy│")]));
    harness.send(Command::ClearCache)?;
    let (rows, report) = harness.frame()?;
    assert_eq!(report.handles.len(), 0);
    assert!(report.ids.is_empty(), "no child is hosted");
    assert_eq!(rows, at(&[(0, "Intro."), (2, "A│B │"), (3, "x│yy│")]));
    Ok(())
}

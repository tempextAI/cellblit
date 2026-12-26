//! Behaviour tests for a `MarkdownRenderable` that keeps its parse state
//! across appends.
//!
//! The widget answers its block questions from a parse it keeps up to date
//! with each `append_content` and `set_content`, instead of parsing its whole
//! text again for each. That must not change anything a client sees, so each
//! test compares a widget that was fed its text in steps with a new widget
//! given the same text: the block states, the stable block count and every
//! cell of the frame. These tests pass before the change too; their controls
//! show that they catch a kept parse that has gone stale.

#![cfg(feature = "markdown")]

use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::Cell;
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderable, MarkdownToken, RenderContext,
    Renderable, RenderableState,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const WIDTH: u32 = 40;
const HEIGHT: u32 = 60;

/// C1 of `tests/markdown_streaming_entries.rs`: headings and paragraphs that
/// wrap at width 40.
const C1: &str = concat!(
    "# Streaming replies\n",
    "\n",
    "A paragraph long enough to wrap at forty columns, so that its second row starts under the first.\n",
    "\n",
    "## A second heading\n",
    "\n",
    "Another paragraph that also runs past the right edge of a forty column buffer.\n",
);

/// C2: a fenced code block with a language, then a paragraph.
const C2: &str = concat!(
    "Intro line before the code.\n",
    "\n",
    "```rust\n",
    "fn main() {\n",
    "    println!(\"a line long enough to pass forty columns of width\");\n",
    "}\n",
    "```\n",
    "\n",
    "A paragraph after the code block.\n",
);

/// C3: a bullet list, an ordered list and a task list.
const C3: &str = concat!(
    "- first bullet\n",
    "- a second bullet that is long enough to wrap at forty columns\n",
    "\n",
    "1. first step\n",
    "2. second step\n",
    "\n",
    "Between the lists.\n",
    "\n",
    "- [ ] an open task\n",
    "- [x] a finished task\n",
);

/// C4: a block quote, a thematic break, then a paragraph.
const C4: &str = concat!(
    "> A quoted line that is long enough to wrap at forty columns.\n",
    "\n",
    "---\n",
    "\n",
    "A paragraph after the rule.\n",
);

/// C5: a GFM table between two paragraphs.
const C5: &str = concat!(
    "Before the table.\n",
    "\n",
    "| Name | Value |\n",
    "|------|------:|\n",
    "| alpha | 1 |\n",
    "| beta | 22 |\n",
    "\n",
    "After the table.\n",
);

/// C6: a link reference defined at the start and used later.
const C6: &str = concat!(
    "[docs]: https://example.com/docs\n",
    "\n",
    "See the [guide](https://example.com/guide) first.\n",
    "\n",
    "Then read [the docs][docs] and <https://example.com/auto>.\n",
);

const CORPUS: [(&str, &str); 6] = [
    ("C1", C1),
    ("C2", C2),
    ("C3", C3),
    ("C4", C4),
    ("C5", C5),
    ("C6", C6),
];

#[derive(Debug)]
enum Command {
    Append(String),
    SetContent(String),
}

/// What a client can read from the widget after a lifecycle pass.
#[derive(Clone, Debug, PartialEq)]
struct Report {
    /// For each block state: its token, and whether it is hosted, its top
    /// margin, and its two flags.
    blocks: Vec<(MarkdownToken, bool, u32, bool, bool)>,
    stable_block_count: usize,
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
                Command::Append(chunk) => self.markdown.append_content(&chunk),
                Command::SetContent(content) => self.markdown.set_content(content),
            }
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        let blocks = self
            .markdown
            .block_states()
            .iter()
            .map(|block| {
                (
                    block.token().clone(),
                    block.hosted().is_some(),
                    block.margin_top(),
                    block.tracks_inter_block_margin(),
                    block.can_update_in_place(),
                )
            })
            .collect();
        // The test holds the receiver for the whole run.
        let _ = self.reports.send(Report {
            blocks,
            stable_block_count: self.markdown.stable_block_count(),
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
    /// A streaming widget with `content`, hosting block children when
    /// `block_children` is set.
    fn new(content: &str, block_children: bool) -> Self {
        let mut markdown = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: content.to_owned(),
                streaming: true,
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

    /// Render one headless frame; return its cells and the last report.
    fn frame(&mut self) -> Result<(Vec<Cell>, Report), Box<dyn std::error::Error>> {
        let cells = self.renderer.render_frame_headless().cells().to_vec();
        let report = self
            .reports
            .try_iter()
            .last()
            .ok_or("no lifecycle pass ran")?;
        Ok((cells, report))
    }
}

/// The frame and report of a new widget given `content`.
fn fresh(
    content: &str,
    block_children: bool,
) -> Result<(Vec<Cell>, Report), Box<dyn std::error::Error>> {
    Harness::new(content, block_children).frame()
}

/// The pieces of `doc` that end at each line end.
fn by_lines(doc: &str) -> Vec<&str> {
    doc.split_inclusive('\n').collect()
}

/// `doc` in pieces of at most `size` bytes, cut at character boundaries.
fn by_chunks(doc: &str, size: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0;
    while start < doc.len() {
        let mut end = (start + size).min(doc.len());
        while !doc.is_char_boundary(end) {
            end += 1;
        }
        pieces.push(&doc[start..end]);
        start = end;
    }
    pieces
}

/// Feeds `pieces` to one widget with `append_content` and checks, after each
/// piece, that its frame and report equal those of a new widget given the
/// text so far. Returns how many steps were compared.
fn assert_appends_match_fresh(
    pieces: &[&str],
    block_children: bool,
    context: &str,
) -> Result<usize, Box<dyn std::error::Error>> {
    let mut streamed = Harness::new("", block_children);
    streamed.frame()?;
    let mut text = String::new();
    for (step, piece) in pieces.iter().enumerate() {
        text.push_str(piece);
        streamed.send(Command::Append((*piece).to_owned()))?;
        let (cells, report) = streamed.frame()?;
        let (fresh_cells, fresh_report) = fresh(&text, block_children)?;
        assert_eq!(report, fresh_report, "report, {context} step {step}");
        assert!(cells == fresh_cells, "cells, {context} step {step}");
    }
    Ok(pieces.len())
}

/// For each corpus document, fed to a streaming widget line by line and
/// again in 7-byte pieces, with block children off and on: after each
/// append, the block states, the stable block count and every cell equal
/// those of a new widget given the same text.
#[test]
fn appending_matches_a_fresh_widget() -> TestResult {
    let mut steps = 0;
    for block_children in [false, true] {
        for (name, doc) in CORPUS {
            let context = format!("{name} by lines, block children {block_children}");
            steps += assert_appends_match_fresh(&by_lines(doc), block_children, &context)?;
            let context = format!("{name} by 7 bytes, block children {block_children}");
            steps += assert_appends_match_fresh(&by_chunks(doc, 7), block_children, &context)?;
        }
    }
    assert!(steps > 0, "no append was compared");
    Ok(())
}

/// A setext underline appended after a paragraph turns that paragraph into
/// a heading: the widget then has one heading block and draws what a new
/// widget given the whole text draws.
#[test]
fn a_setext_underline_after_an_append_matches_a_fresh_widget() -> TestResult {
    for block_children in [false, true] {
        let context = format!("block children {block_children}");
        let mut widget = Harness::new("", block_children);
        widget.frame()?;
        widget.send(Command::Append("Para\n".to_owned()))?;
        widget.frame()?;
        widget.send(Command::Append("===\n".to_owned()))?;
        let (cells, report) = widget.frame()?;
        let (fresh_cells, fresh_report) = fresh("Para\n===\n", block_children)?;
        assert_eq!(report.blocks.len(), 1, "one block, {context}");
        assert_eq!(report, fresh_report, "report, {context}");
        assert!(cells == fresh_cells, "cells, {context}");
    }
    Ok(())
}

/// `set_content` with a change in the first block of a five-block text, and
/// an append after it: the block states, the stable block count and every
/// cell equal those of a new widget given the same text.
#[test]
fn set_content_with_an_earlier_edit_matches_a_fresh_widget() -> TestResult {
    let before = "# One\n\nTwo.\n\nThree.\n\nFour.\n\nFive.\n";
    let edited = "# Uno\n\nTwo.\n\nThree.\n\nFour.\n\nFive.\n";
    let appended = "\nSix.\n";
    for block_children in [false, true] {
        let context = format!("block children {block_children}");
        let mut widget = Harness::new(before, block_children);
        widget.frame()?;
        widget.send(Command::SetContent(edited.to_owned()))?;
        let (cells, report) = widget.frame()?;
        let (fresh_cells, fresh_report) = fresh(edited, block_children)?;
        assert_eq!(report, fresh_report, "report after the edit, {context}");
        assert!(cells == fresh_cells, "cells after the edit, {context}");

        widget.send(Command::Append(appended.to_owned()))?;
        let (cells, report) = widget.frame()?;
        let (fresh_cells, fresh_report) = fresh(&format!("{edited}{appended}"), block_children)?;
        assert_eq!(report, fresh_report, "report after the append, {context}");
        assert!(cells == fresh_cells, "cells after the append, {context}");
    }
    Ok(())
}

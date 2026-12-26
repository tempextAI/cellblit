//! Behaviour tests for drawing an open code fence plain while streaming.
//!
//! While a reply streams in, its last block can be a fenced code block whose
//! closing fence has not arrived. With `MarkdownRenderer::with_plain_open_fence`
//! (and `MarkdownRenderable::set_plain_open_fence`) such a fence is drawn in
//! the code-block style without token colours, exactly as a fence with no
//! language is drawn, and highlighted once it closes. The option is off by
//! default.

#![cfg(feature = "markdown")]

use std::sync::mpsc::{Receiver, Sender, channel};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::Cell;
use cellblit::markdown::{
    MarkdownOptions as LayoutOptions, MarkdownRenderer, MarkdownStyle,
};
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderable, RenderContext, Renderable,
    RenderableState,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const WIDTH: u32 = 40;
const HEIGHT: u32 = 12;

/// A paragraph, then a Rust fence whose closing fence has not arrived.
const OPEN: &str = concat!(
    "Intro\n",
    "\n",
    "```rust\n",
    "fn main() {\n",
    "    let x = 1;\n",
    "}\n",
);

/// `OPEN` with no language on its fence: drawn without a tokenizer.
const OPEN_NO_LANGUAGE: &str = concat!(
    "Intro\n",
    "\n",
    "```\n",
    "fn main() {\n",
    "    let x = 1;\n",
    "}\n",
);

/// `OPEN` with its closing fence.
const CLOSED: &str = concat!(
    "Intro\n",
    "\n",
    "```rust\n",
    "fn main() {\n",
    "    let x = 1;\n",
    "}\n",
    "```\n",
);

/// O1 (defaults) and O2 (transcript-style options without footnotes), as in
/// `tests/markdown_streaming_entries.rs`.
fn option_sets() -> [(&'static str, LayoutOptions); 2] {
    let o2 = LayoutOptions {
        table_header_rule: true,
        table_cell_padding: true,
        show_link_destinations: true,
        upstream_block_layout: true,
        html_subset: true,
        table_outer_border: true,
        wrap_code_blocks: true,
        quote_bar: true,
        task_list_glyphs: true,
        ..LayoutOptions::default()
    };
    [("O1", LayoutOptions::default()), ("O2", o2)]
}

/// Draws `markdown` with `options` and the plain-open-fence setting `plain`;
/// returns the buffer and the row `render_to` returns.
fn draw(options: LayoutOptions, plain: bool, markdown: &str) -> (OptimizedBuffer, u32) {
    let mut buffer = OptimizedBuffer::new(WIDTH, HEIGHT);
    let rows = MarkdownRenderer::with_options(MarkdownStyle::default(), options)
        .with_plain_open_fence(plain)
        .render_to(&mut buffer, 0, 0, markdown);
    (buffer, rows)
}

fn cells(buffer: &OptimizedBuffer) -> Vec<Cell> {
    buffer.cells().to_vec()
}

/// With the option, an open fence is drawn as the same fence with no
/// language: the code-block style and no token colours, the same text and
/// the same rows as without the option. Without the option it is drawn
/// with token colours, so the option changes the cells.
#[test]
fn an_open_fence_draws_plain_with_the_option() {
    for (name, options) in option_sets() {
        let (plain, plain_rows) = draw(options, true, OPEN);
        let (no_language, no_language_rows) = draw(options, false, OPEN_NO_LANGUAGE);
        let (highlighted, highlighted_rows) = draw(options, false, OPEN);
        assert_eq!(plain_rows, highlighted_rows, "rows, {name}");
        assert_eq!(
            plain_rows, no_language_rows,
            "rows against no language, {name}"
        );
        assert!(
            cells(&plain) == cells(&no_language),
            "cells equal the fence with no language, {name}"
        );
        assert!(
            cells(&plain) != cells(&highlighted),
            "the option removes the token colours, {name}"
        );
    }
}

/// A fence whose closing fence has arrived is drawn the same with the
/// option as without it, cell for cell.
#[test]
fn a_closed_fence_is_unchanged_by_the_option() {
    for (name, options) in option_sets() {
        let (with_option, with_rows) = draw(options, true, CLOSED);
        let (without, without_rows) = draw(options, false, CLOSED);
        assert_eq!(with_rows, without_rows, "rows, {name}");
        assert!(cells(&with_option) == cells(&without), "cells, {name}");
    }
}

/// By default an open fence is highlighted: its cells equal those of the
/// same fence with its closing fence.
#[test]
fn without_the_option_an_open_fence_stays_highlighted() {
    for (name, options) in option_sets() {
        let mut open = OptimizedBuffer::new(WIDTH, HEIGHT);
        let open_rows = MarkdownRenderer::with_options(MarkdownStyle::default(), options)
            .render_to(&mut open, 0, 0, OPEN);
        let mut closed = OptimizedBuffer::new(WIDTH, HEIGHT);
        let closed_rows = MarkdownRenderer::with_options(MarkdownStyle::default(), options)
            .render_to(&mut closed, 0, 0, CLOSED);
        assert_eq!(open_rows, closed_rows, "rows, {name}");
        assert!(cells(&open) == cells(&closed), "cells, {name}");
    }
}

#[derive(Debug)]
struct Host {
    state: RenderableState,
    markdown: MarkdownRenderable,
    appends: Receiver<String>,
}

impl Renderable for Host {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        for chunk in self.appends.try_iter() {
            self.markdown.append_content(&chunk);
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        self.state.dirty = true;
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render_recursive(buffer, delta_time);
    }
}

struct Harness {
    renderer: CliRenderer,
    appends: Sender<String>,
}

impl Harness {
    /// A streaming widget with `content`, the plain-open-fence setting
    /// `plain`, and block children when `block_children` is set.
    fn new(content: &str, plain: bool, block_children: bool) -> Self {
        let mut markdown = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: content.to_owned(),
                streaming: true,
                ..MarkdownOptions::default()
            },
        );
        markdown.set_plain_open_fence(plain);
        markdown.set_block_children(block_children);
        let (appends, append_rx) = channel();
        let mut renderer = CliRenderer::new(WIDTH, HEIGHT);
        renderer.root().add(Box::new(Host {
            state: RenderableState::default(),
            markdown,
            appends: append_rx,
        }));
        Self { renderer, appends }
    }

    fn append(&self, chunk: &str) -> TestResult {
        self.appends.send(chunk.to_owned())?;
        Ok(())
    }

    fn frame(&mut self) -> Vec<Cell> {
        self.renderer.render_frame_headless().cells().to_vec()
    }
}

/// A streaming widget with the setting on, with block children off and on,
/// gets `OPEN` line by line. After each line, its frame equals that of a
/// widget without the setting given the same text with no language on the
/// fence. Once the closing fence is appended, its frame equals that of a
/// widget without the setting given the closed text.
#[test]
fn a_streamed_fence_in_the_widget_is_plain_until_it_closes() -> TestResult {
    for block_children in [false, true] {
        let mut widget = Harness::new("", true, block_children);
        widget.frame();
        let mut text = String::new();
        let mut differs_from_highlighted = false;
        for line in OPEN.split_inclusive('\n') {
            text.push_str(line);
            widget.append(line)?;
            let frame = widget.frame();
            let reference = text.replace("```rust\n", "```\n");
            let expected = Harness::new(&reference, false, block_children).frame();
            assert!(
                frame == expected,
                "open fence plain after {text:?}, block children {block_children}"
            );
            let highlighted = Harness::new(&text, false, block_children).frame();
            differs_from_highlighted |= frame != highlighted;
        }
        assert!(
            differs_from_highlighted,
            "the open fence was drawn highlighted without the setting, block children {block_children}"
        );

        widget.append("```\n")?;
        let frame = widget.frame();
        let expected = Harness::new(CLOSED, false, block_children).frame();
        assert!(
            frame == expected,
            "closed fence highlighted, block children {block_children}"
        );
    }
    Ok(())
}

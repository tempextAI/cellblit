//! Demo 84: Markdown Diagram — a fenced block drawn by the caller
//!
//! A markdown document holds a `mermaid` fence. A render-node hook, built with
//! [`create_markdown_code_block_renderer`], replaces that fence with a caller
//! renderable: a styled, unwrapped text block wider than the view, which the
//! reader drags sideways with the mouse. `DiagramRenderable` below mirrors
//! upstream `StaticDiagramRenderable`.
//!
//! The demo prints frames rather than animating, so what it shows can be read
//! and compared:
//!
//! 1. the document with the diagram in place of the fence
//! 2. a left-button drag that scrolls the diagram, and a sideways wheel
//! 3. the fence growing as a stream appends to it: the block keeps its ID, and
//!    the old diagram is destroyed before the hook builds the new one
//! 4. a second document with `layout.math` on, holding two `$$` display
//!    blocks and an inline `$e^{i\pi}$`: a hook built with
//!    [`create_markdown_math_renderer`] replaces the first display block with
//!    a framed text block and returns `None` for the second, which keeps its
//!    text form; the inline math stays in its paragraph as text
//!
//! Run with: cargo run --example `84_markdown_diagram`

use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use cellblit as opentui;
use opentui::buffer::OptimizedBuffer;
use opentui::cell::CellContent;
use opentui::renderer::Rect;
use opentui::retained::{
    CliRenderer, LifecyclePass, MarkdownCodeBlockRenderer, MarkdownMathRenderer, MarkdownOptions,
    MarkdownRenderable, RenderContext, Renderable, RenderableEvent, RenderableMouseEvent,
    RenderableMouseEventType, RenderableOptions, RenderableState, ScrollDirection, TextOptions,
    TextRenderable, create_markdown_code_block_renderer, create_markdown_math_renderer,
};
use opentui::terminal::{MouseButton, MouseEvent, MouseEventKind};
use opentui::text::WrapMode;
use opentui::{Rgba, StyledText, TextChunk};

const HELP_TEXT: &str = "84_markdown_diagram - caller-drawn markdown block demo

USAGE:
    84_markdown_diagram [OPTIONS]

OPTIONS:
    -h, --help    Print this help message and exit

The demo is deterministic and non-interactive: it renders frames headlessly,
drives the mouse through the retained dispatcher, and prints the frames.
Stage 4 renders a second document with math recognition on: the first
display-math block is replaced by a framed text block drawn by a math hook,
the second keeps its text form, and inline math stays in its paragraph.
";

const VIEW_WIDTH: u32 = 40;
const VIEW_HEIGHT: u32 = 14;

/// The document as the stream has delivered it so far: the fence is still
/// open, so its body grows as stages arrive.
const STREAM_START: &str = "# Build pipeline\n\nThe stages run left to right; drag the diagram sideways.\n\n```mermaid\nflowchart LR\nFetch\nBuild\nTest\nPackage\n";

/// The stage 4 document: two display-math blocks and a paragraph with inline
/// math. Parsed with `layout.math` on.
const MATH_DOC: &str = "# Formulas\n\n$$\na^2 + b^2 = c^2\n$$\n\n$$\n\\sum_{k=1}^{n} k\n$$\n\nEuler: $e^{i\\pi}$ + 1 = 0.\n";

/// The display-math source the stage 4 hook replaces.
const REPLACED_MATH: &str = "a^2 + b^2 = c^2";

/// A framed, unwrapped text block that stands in for a display-math block.
fn math_block(source: &str) -> TextRenderable {
    let label = format!("math: {source}");
    let bar = "─".repeat(label.chars().count() + 2);
    let content = format!("┌{bar}┐\n│ {label} │\n└{bar}┘");
    TextRenderable::with_options(
        "math-block",
        TextOptions {
            content: StyledText::from(content),
            wrap_mode: WrapMode::None,
            selectable: false,
            renderable: RenderableOptions {
                height: Some(3),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    )
}

/// A wide diagram drawn as styled text: box labels in one colour, the
/// arrows between them in another.
fn diagram_text(stages: &[&str]) -> StyledText {
    let label = Rgba::from_rgb_u8(0x7f, 0xd9, 0xff);
    let arrow = Rgba::from_rgb_u8(0xa0, 0xa0, 0xa0);
    let mut top = Vec::new();
    let mut middle = Vec::new();
    let mut bottom = Vec::new();
    for (index, stage) in stages.iter().enumerate() {
        let bar = "─".repeat(stage.chars().count() + 2);
        top.push(format!("┌{bar}┐"));
        middle.push(format!("│ {stage} │"));
        bottom.push(format!("└{bar}┘"));
        if index + 1 < stages.len() {
            top.push("     ".to_owned());
            middle.push(" ──▶ ".to_owned());
            bottom.push("     ".to_owned());
        }
    }
    let mut chunks = Vec::new();
    for (row, parts) in [top, middle, bottom].into_iter().enumerate() {
        for (index, part) in parts.into_iter().enumerate() {
            let fg = if index % 2 == 0 { label } else { arrow };
            chunks.push(TextChunk {
                text: part,
                fg: Some(fg),
                bg: None,
                attributes: None,
                link: None,
            });
        }
        if row < 2 {
            chunks.push(TextChunk {
                text: "\n".to_owned(),
                fg: None,
                bg: None,
                attributes: None,
                link: None,
            });
        }
    }
    StyledText::new(chunks)
}

/// The diagram block: an unwrapped, unselectable text renderable that scrolls
/// sideways under a left-button drag, as upstream's `StaticDiagramRenderable`.
#[derive(Debug)]
struct DiagramRenderable {
    text: TextRenderable,
    drag_x: Option<u32>,
}

impl DiagramRenderable {
    fn new(content: StyledText) -> Self {
        let lines = u32::try_from(content.plain_text().lines().count()).unwrap_or(u32::MAX);
        let mut text = TextRenderable::with_options(
            "diagram",
            TextOptions {
                content,
                wrap_mode: WrapMode::None,
                selectable: false,
                renderable: RenderableOptions {
                    height: Some(lines),
                    ..RenderableOptions::default()
                },
                ..TextOptions::default()
            },
        );
        text.state_mut().margin_top = 1;
        Self { text, drag_x: None }
    }
}

impl Renderable for DiagramRenderable {
    fn state(&self) -> &RenderableState {
        self.text.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.text.state_mut()
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.text.render(buffer, delta_time);
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.text.hit_rect(frame_width, frame_height)
    }

    fn on_mouse_event(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        match event.kind {
            RenderableMouseEventType::Down if event.button == MouseButton::Left => {
                ctx.clear_selection();
                self.drag_x = Some(event.x);
                event.prevent_default();
                event.stop_propagation();
            }
            RenderableMouseEventType::Drag => {
                event.prevent_default();
                event.stop_propagation();
                if let Some(previous) = self.drag_x.replace(event.x) {
                    let scroll = self.text.scroll_x();
                    let moved = if event.x >= previous {
                        scroll.saturating_sub(event.x - previous)
                    } else {
                        scroll.saturating_add(previous - event.x)
                    };
                    self.text.set_scroll_x(moved);
                }
            }
            RenderableMouseEventType::DragEnd | RenderableMouseEventType::Up => {
                self.drag_x = None;
                event.prevent_default();
                event.stop_propagation();
            }
            RenderableMouseEventType::Scroll => {
                let sideways = event.scroll.is_some_and(|scroll| {
                    matches!(
                        scroll.direction,
                        ScrollDirection::Left | ScrollDirection::Right
                    )
                });
                if sideways {
                    // The text's own wheel handling still scrolls it; this only
                    // keeps the page around the diagram from scrolling too.
                    event.prevent_default();
                    event.stop_propagation();
                }
            }
            _ => {}
        }
    }

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        self.text.on_mouse_default(event, ctx);
    }
}

/// The document, with a queue a stream writes into. Each render pass moves
/// queued text into the markdown renderable before it reconciles, the way an
/// application appends a model's reply as it arrives.
#[derive(Debug)]
struct StreamingDocument {
    markdown: MarkdownRenderable,
    queue: Rc<RefCell<Vec<String>>>,
}

impl Renderable for StreamingDocument {
    fn state(&self) -> &RenderableState {
        self.markdown.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.markdown.state_mut()
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        for chunk in self.queue.borrow_mut().drain(..) {
            self.markdown.append_content(&chunk);
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.markdown.hit_rect(frame_width, frame_height)
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render(buffer, delta_time);
    }
}

fn main() -> io::Result<()> {
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "-h" || arg == "--help")
    {
        print!("{HELP_TEXT}");
        return Ok(());
    }

    let events = Rc::new(RefCell::new(Vec::<String>::new()));
    let hook_events = Rc::clone(&events);
    let diagram: MarkdownCodeBlockRenderer = Rc::new(move |token, context| {
        let stages: Vec<&str> = token.text.lines().skip(1).collect();
        let stages = if stages.is_empty() {
            vec!["Fetch", "Build", "Test", "Package", "Publish"]
        } else {
            stages
        };
        let width = context.render_context().width();
        hook_events.borrow_mut().push(format!(
            "hook: block {} at width {width}, {} stages",
            context.block_id(),
            stages.len()
        ));
        let mut block = DiagramRenderable::new(diagram_text(&stages));
        let destroyed = Rc::clone(&hook_events);
        let id = context.block_id().to_owned();
        block.once(
            RenderableEvent::Destroyed,
            Box::new(move || {
                destroyed
                    .borrow_mut()
                    .push(format!("destroyed: block {id}"));
            }),
        );
        Some(Box::new(block))
    });

    let queue = Rc::new(RefCell::new(Vec::new()));
    let mut renderer = CliRenderer::new(VIEW_WIDTH, VIEW_HEIGHT);
    renderer.root().add(Box::new(StreamingDocument {
        markdown: MarkdownRenderable::new(
            "doc",
            MarkdownOptions {
                content: STREAM_START.to_owned(),
                streaming: true,
                render_node: Some(create_markdown_code_block_renderer([("mermaid", diagram)])),
                renderable: RenderableOptions {
                    width: Some(VIEW_WIDTH),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        ),
        queue: Rc::clone(&queue),
    }));

    println!("== the mermaid fence drawn by the caller ==");
    renderer.render_frame_headless();
    print_frame(renderer.render_frame_headless());
    print_events(&events);

    let row = diagram_row(renderer.render_frame_headless());
    println!("\n== dragging the diagram 12 cells to the left (row {row}) ==");
    renderer.dispatch_mouse(&MouseEvent::press(30, row, MouseButton::Left));
    renderer.dispatch_mouse(&MouseEvent::new(
        24,
        row,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    renderer.dispatch_mouse(&MouseEvent::new(
        18,
        row,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    renderer.dispatch_mouse(&MouseEvent::release(18, row, MouseButton::Left));
    print_frame(renderer.render_frame_headless());

    println!("\n== one sideways wheel step to the left ==");
    renderer.dispatch_mouse(&MouseEvent::new(
        10,
        row,
        MouseButton::None,
        MouseEventKind::ScrollLeft,
    ));
    print_frame(renderer.render_frame_headless());

    println!("\n== the fence grows as a stream appends two stages ==");
    for stage in ["Sign\n", "Ship\n"] {
        queue.borrow_mut().push(stage.to_owned());
        renderer.render_frame_headless();
    }
    print_frame(renderer.render_frame_headless());
    print_events(&events);

    math_stage();
    Ok(())
}

/// Stage 4: a separate document with math recognition on, so stages 1-3 and
/// their output stay unchanged.
fn math_stage() {
    let events = Rc::new(RefCell::new(Vec::<String>::new()));
    let hook_events = Rc::clone(&events);
    let math: MarkdownMathRenderer = Rc::new(move |math, context| {
        let replace = math.source == REPLACED_MATH;
        hook_events.borrow_mut().push(format!(
            "math hook: block {} source `{}` -> {}",
            context.block_id(),
            math.source,
            if replace { "replaced" } else { "kept as text" }
        ));
        if replace {
            Some(Box::new(math_block(&math.source)) as Box<dyn Renderable>)
        } else {
            None
        }
    });

    let mut renderer = CliRenderer::new(VIEW_WIDTH, VIEW_HEIGHT);
    renderer.root().add(Box::new(MarkdownRenderable::new(
        "math",
        MarkdownOptions {
            content: MATH_DOC.to_owned(),
            render_node: Some(create_markdown_math_renderer(math)),
            layout: opentui::markdown::MarkdownOptions {
                math: true,
                ..opentui::markdown::MarkdownOptions::default()
            },
            renderable: RenderableOptions {
                width: Some(VIEW_WIDTH),
                ..RenderableOptions::default()
            },
            ..MarkdownOptions::default()
        },
    )));

    println!("\n== stage 4: display math drawn by a math hook ==");
    renderer.render_frame_headless();
    print_frame(renderer.render_frame_headless());
    print_events(&events);
}

/// The first row that holds a box corner of the diagram.
fn diagram_row(buffer: &OptimizedBuffer) -> u32 {
    (0..buffer.height())
        .find(|&y| row_text(buffer, y).contains('│'))
        .unwrap_or(0)
}

fn print_frame(buffer: &OptimizedBuffer) {
    for y in 0..buffer.height() {
        println!("|{}|", row_text(buffer, y));
    }
}

fn print_events(events: &Rc<RefCell<Vec<String>>>) {
    for event in events.borrow_mut().drain(..) {
        println!("  {event}");
    }
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect()
}

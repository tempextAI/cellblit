//! Sideways wheel steps on unwrapped text (upstream fd99363d,
//! #1745). Truncated text has nothing to the side, so a sideways wheel step
//! leaves it where it is; turning truncate on or leaving wrap None scrolls
//! back to column 0.
//!
//! Expected values come from upstream `Text.test.ts`, "sideways wheel steps
//! over unwrapped %s with truncate %j". The node holds two 26-letter lines,
//! does not wrap, and sits at (0, 0), 10 cells by 1 row. Rows are checked by
//! their first cells only: this crate draws `…` in the last column where
//! upstream prints `abc...wxyz`.
//!
//! The text runs inside a [`CliRenderer`] and receives wheel events through
//! `dispatch_mouse`, as in an application. A small probe node holds the text,
//! hands it the dispatcher's event and context, and records its scroll
//! offsets after each event.

use std::cell::Cell;
use std::rc::Rc;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::renderer::Rect;
use cellblit::retained::{
    CliRenderer, CodeOptions, CodeRenderable, RenderContext, Renderable, RenderableMouseEvent,
    RenderableOptions, RenderableState, TextBufferRenderable, TextOptions, TextRenderable,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::text::{StyledText, WrapMode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const CONTENT: &str = "abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// `(scroll_y, scroll_x)` of the text after its handler.
type Offsets = Rc<Cell<(u32, u32)>>;

/// Holds the text and records its scroll offsets after each mouse event.
#[derive(Debug)]
struct Probe {
    text: TextRenderable,
    offsets: Offsets,
}

impl Renderable for Probe {
    fn state(&self) -> &RenderableState {
        self.text.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.text.state_mut()
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.text.hit_rect(frame_width, frame_height)
    }

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        self.text.on_mouse_default(event, ctx);
        self.offsets
            .set((self.text.scroll_y(), self.text.scroll_x()));
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.text.render(buffer, delta_time);
    }
}

fn sized() -> RenderableOptions {
    RenderableOptions {
        width: Some(10),
        height: Some(1),
        ..RenderableOptions::default()
    }
}

/// The unwrapped text node at (0, 0), 10 by 1.
fn text_node() -> TextRenderable {
    TextRenderable::with_options(
        "text",
        TextOptions {
            content: StyledText::from(CONTENT),
            wrap_mode: WrapMode::None,
            renderable: sized(),
            ..TextOptions::default()
        },
    )
}

/// The same content as a code node; its view starts unwrapped.
fn code_node() -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: CONTENT.to_owned(),
            renderable: sized(),
            ..CodeOptions::default()
        },
    )
}

/// Put `text` in a drawn headless renderer, so hit testing knows it.
fn mount(text: TextRenderable) -> (CliRenderer, Offsets) {
    let offsets = Rc::new(Cell::new((text.scroll_y(), text.scroll_x())));
    let mut renderer = CliRenderer::new(10, 1);
    renderer.root().add(Box::new(Probe {
        text,
        offsets: Rc::clone(&offsets),
    }));
    renderer.render_frame_headless();
    (renderer, offsets)
}

/// Send one wheel step of `kind` at (1, 0).
fn wheel(renderer: &mut CliRenderer, kind: MouseEventKind) {
    renderer.dispatch_mouse(&MouseEvent::new(1, 0, MouseButton::None, kind));
}

/// Upstream's steps after the first: down, right four times, left.
fn steps(renderer: &mut CliRenderer) {
    wheel(renderer, MouseEventKind::ScrollDown);
    for _ in 0..4 {
        wheel(renderer, MouseEventKind::ScrollRight);
    }
    wheel(renderer, MouseEventKind::ScrollLeft);
}

/// The first `count` cells of row 0 after a fresh frame.
fn row_start(renderer: &mut CliRenderer, count: u32) -> String {
    let buffer = renderer.render_frame_headless();
    (0..count)
        .map(|x| match buffer.get(x, 0).map(|cell| cell.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect()
}

/// Upstream row "Text, true": a wheel right, then the steps, leave
/// truncated text at column 0.
#[test]
fn wheel_sideways_leaves_truncated_text_at_column_zero() -> TestResult {
    let mut text = text_node();
    text.set_truncate(true);
    let (mut renderer, offsets) = mount(text);
    wheel(&mut renderer, MouseEventKind::ScrollRight);
    steps(&mut renderer);
    assert_eq!(
        (offsets.get(), row_start(&mut renderer, 3)),
        ((1, 0), "ABC".to_owned()),
        "(scroll_y, scroll_x) and the start of row 0"
    );
    Ok(())
}

/// Upstream row "Text, true": `scrollX = 2`, then a wheel left, leaves it
/// at 2.
#[test]
fn wheel_left_leaves_truncated_text_where_set_scroll_x_put_it() -> TestResult {
    let mut text = text_node();
    text.set_truncate(true);
    text.set_scroll_x(2);
    let (mut renderer, offsets) = mount(text);
    wheel(&mut renderer, MouseEventKind::ScrollLeft);
    assert_eq!(offsets.get().1, 2, "scroll_x");
    Ok(())
}

/// Upstream row "Text, false": without truncate the same steps scroll the
/// text sideways.
#[test]
fn wheel_sideways_scrolls_unwrapped_text_without_truncate() -> TestResult {
    let (mut renderer, offsets) = mount(text_node());
    wheel(&mut renderer, MouseEventKind::ScrollRight);
    steps(&mut renderer);
    assert_eq!(
        (offsets.get(), row_start(&mut renderer, 10)),
        ((1, 4), "EFGHIJKLMN".to_owned()),
        "(scroll_y, scroll_x) and row 0"
    );
    Ok(())
}

/// `set_scroll_x(1)`, then truncate on, and the sideways offset.
fn scroll_x_after_truncate(node: &mut dyn TextBufferRenderable) -> u32 {
    node.set_scroll_x(1);
    node.set_truncate(true);
    node.scroll_x()
}

/// Upstream rows "Text, true" and "Code, true": turning truncate on
/// scrolls back to column 0.
#[test]
fn set_truncate_true_returns_scrolled_text_to_column_zero() -> TestResult {
    let mut text = text_node();
    let mut code = code_node();
    let offsets = [
        scroll_x_after_truncate(&mut text),
        scroll_x_after_truncate(&mut code),
    ];
    let mut buffer = OptimizedBuffer::new(10, 1);
    text.render(&mut buffer, 0.0);
    let first = buffer.get(0, 0).map(|cell| cell.content);
    assert_eq!(
        (offsets, first),
        ([0, 0], Some(CellContent::Char('a'))),
        "scroll_x of [Text, Code] and Text cell (0, 0)"
    );
    Ok(())
}

/// `set_scroll_x(1)`, then word wrap, and the sideways offset.
fn scroll_x_after_wrap(node: &mut dyn TextBufferRenderable) -> u32 {
    node.set_scroll_x(1);
    node.set_wrap_mode(WrapMode::Word);
    node.scroll_x()
}

/// Upstream's last step, `wrapMode = "word"`: leaving wrap None scrolls
/// back to column 0.
#[test]
fn leaving_wrap_none_returns_scrolled_text_to_column_zero() -> TestResult {
    let offsets = [
        scroll_x_after_wrap(&mut text_node()),
        scroll_x_after_wrap(&mut code_node()),
    ];
    assert_eq!(offsets, [0, 0], "scroll_x of [Text, Code]");
    Ok(())
}

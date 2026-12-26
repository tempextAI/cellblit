//! Drag capture (upstream b9bad68e, #1716): a left drag goes
//! to the renderable that got the left press, and a release over that
//! renderable or inside it sends no drop.
//!
//! The rows mirror upstream's "pointer path" table in
//! `renderer.mouse.test.ts`, with its geometry: A at x 1-6, B at x 12-17 and
//! selectable S at x 20-25, all at y 1-4; B's child C at x 16-17, y 1-2.
//! Hit rectangles here are in frame cells, so C is placed at x 16 directly.
//! Each node logs `id:kind`, then `@target` when the event bubbled and
//! `(source)` when it names a drag source. Over and out events are not
//! logged; upstream's hover rule is outside this change.
//!
//! Steps use upstream's form `move|down|drag|up|scroll:x,y[:right]`, `frame`
//! (draw once) or `clear` (clear the selection). A drag report carries the
//! first button still held, as upstream's mock mouse does.

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;

use cellblit::buffer::OptimizedBuffer;
use cellblit::retained::{
    CliRenderer, RenderContext, Renderable, RenderableHandle, RenderableMouseEvent,
    RenderableMouseEventType, RenderableState,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};

/// The log entries of every node, in dispatch order.
type Log = Rc<RefCell<Vec<String>>>;

/// The name of each node, by handle.
type Names = Rc<RefCell<Vec<(RenderableHandle, &'static str)>>>;

/// A node that logs the mouse events it receives.
#[derive(Debug)]
struct Node {
    state: RenderableState,
    name: &'static str,
    selectable: bool,
    log: Log,
    names: Names,
}

impl Node {
    fn name_of(&self, handle: RenderableHandle) -> &'static str {
        self.names
            .borrow()
            .iter()
            .find(|(known, _)| *known == handle)
            .map_or("?", |(_, name)| name)
    }
}

impl Renderable for Node {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn selectable(&self) -> bool {
        self.selectable
    }

    fn should_start_selection(&self, _local_x: i32, _local_y: i32) -> bool {
        self.selectable
    }

    fn on_mouse_event(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
        let kind = match event.kind {
            RenderableMouseEventType::Down => "down",
            RenderableMouseEventType::Up => "up",
            RenderableMouseEventType::Move => "move",
            RenderableMouseEventType::Drag => "drag",
            RenderableMouseEventType::DragEnd => "drag-end",
            RenderableMouseEventType::Drop => "drop",
            RenderableMouseEventType::Scroll => "scroll",
            RenderableMouseEventType::Over | RenderableMouseEventType::Out => return,
        };
        let target = event
            .target
            .filter(|target| *target != self.handle())
            .map_or_else(String::new, |target| format!("@{}", self.name_of(target)));
        let source = event
            .source
            .map_or_else(String::new, |source| format!("({})", self.name_of(source)));
        let entry = format!("{}:{kind}{target}{source}", self.name);
        self.log.borrow_mut().push(entry);
    }

    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
}

/// Build the four nodes in a drawn 40 by 20 renderer, run `steps`, and
/// return the log entries.
fn run(steps: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let log = Log::default();
    let names = Names::default();
    let node = |name: &'static str, left: i32, top: i32, width: u32, height: u32| {
        let node = Node {
            state: RenderableState {
                id: name.to_owned(),
                left,
                top,
                width: Some(width),
                height: Some(height),
                ..RenderableState::default()
            },
            name,
            selectable: name == "S",
            log: Rc::clone(&log),
            names: Rc::clone(&names),
        };
        names.borrow_mut().push((node.handle(), name));
        node
    };
    let a = node("A", 1, 1, 6, 4);
    let mut b = node("B", 12, 1, 6, 4);
    let s = node("S", 20, 1, 6, 4);
    b.add(Box::new(node("C", 16, 1, 2, 2)));

    let mut renderer = CliRenderer::new(40, 20);
    renderer.root().add(Box::new(a));
    renderer.root().add(Box::new(b));
    renderer.root().add(Box::new(s));
    renderer.render_frame_headless();

    let mut held: Vec<MouseButton> = Vec::new();
    for step in steps.split(' ') {
        let mut parts = step.split(':');
        let kind = parts.next().unwrap_or_default();
        let at = parts.next().unwrap_or("0,0");
        let (x, y) = at.split_once(',').ok_or("a step position needs x,y")?;
        let (x, y) = (x.parse::<u32>()?, y.parse::<u32>()?);
        let button = if parts.next() == Some("right") {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        let event = match kind {
            "frame" => {
                renderer.render_frame_headless();
                continue;
            }
            "clear" => {
                renderer.clear_selection();
                continue;
            }
            "scroll" => MouseEvent::scroll_up(x, y),
            "move" | "drag" => {
                let first = held.first().copied().unwrap_or(MouseButton::None);
                MouseEvent::new(x, y, first, MouseEventKind::Move)
            }
            "down" => {
                if !held.contains(&button) {
                    held.push(button);
                }
                MouseEvent::press(x, y, button)
            }
            "up" => {
                held.retain(|pressed| *pressed != button);
                MouseEvent::release(x, y, button)
            }
            other => return Err(format!("unknown step {other}").into()),
        };
        renderer.dispatch_mouse(&event);
    }
    let entries = log.borrow().clone();
    Ok(entries)
}

/// Upstream row "first drag report off the pressed node".
#[test]
fn left_drag_off_the_press_goes_to_the_pressed_node() -> Result<(), Box<dyn Error>> {
    let log = run("down:2,2 scroll:13,2 drag:13,2 frame drag:14,2 up:14,2")?;
    assert_eq!(log[..2], ["A:down", "B:scroll"], "the press and the scroll");
    assert_eq!(log[2..4], ["A:drag", "A:drag"], "the drag reports");
    assert_eq!(
        log[4..],
        ["A:drag-end", "A:up", "B:drop(A)", "B:up"],
        "the release"
    );
    Ok(())
}

/// Upstream row "release over the source before a frame".
#[test]
fn release_over_the_source_sends_no_drop() -> Result<(), Box<dyn Error>> {
    let log = run("down:2,2 drag:3,2 up:3,2")?;
    assert_eq!(log[..1], ["A:down"], "the press");
    assert_eq!(log[1..2], ["A:drag"], "the drag report");
    assert_eq!(log[2..], ["A:drag-end", "A:up"], "the release");
    Ok(())
}

/// Upstream row "release over a child of the source".
#[test]
fn release_over_a_child_of_the_source_sends_no_drop() -> Result<(), Box<dyn Error>> {
    let log = run("down:13,2 drag:14,2 frame drag:16,1 up:16,1")?;
    assert_eq!(log[..1], ["B:down"], "the press");
    assert_eq!(log[1..3], ["B:drag", "B:drag"], "the drag reports");
    assert_eq!(log[3..], ["B:drag-end", "B:up"], "the release");
    Ok(())
}

/// Upstream row "left drag after a right release".
#[test]
fn left_drag_after_a_right_release_goes_to_the_left_press() -> Result<(), Box<dyn Error>> {
    let log = run("down:2,2 up:2,2:right drag:13,2 up:13,2")?;
    assert_eq!(
        log[..2],
        ["A:down", "A:up"],
        "the left press and the right release"
    );
    assert_eq!(log[2..3], ["A:drag"], "the drag report");
    assert_eq!(
        log[3..],
        ["A:drag-end", "A:up", "B:drop(A)", "B:up"],
        "the left release"
    );
    Ok(())
}

/// Upstream row "right press during a left press".
#[test]
fn right_press_keeps_the_left_press_record() -> Result<(), Box<dyn Error>> {
    let log = run("down:2,2 down:13,2:right drag:14,2 up:14,2 up:14,2:right")?;
    assert_eq!(log[..2], ["A:down", "B:down"], "the presses");
    assert_eq!(log[2..3], ["A:drag"], "the drag report");
    assert_eq!(
        log[3..],
        ["A:drag-end", "A:up", "B:drop(A)", "B:up", "B:up"],
        "the releases"
    );
    Ok(())
}

/// Upstream row "press that starts a selection".
#[test]
fn selection_press_ends_the_earlier_press_record() -> Result<(), Box<dyn Error>> {
    let log = run("down:2,2 down:21,2 clear drag:13,2 up:13,2")?;
    assert_eq!(log[..2], ["A:down", "S:down"], "the presses");
    assert_eq!(log[2..3], ["B:drag"], "the drag report");
    assert_eq!(log[3..], ["B:drag-end", "B:up"], "the release");
    Ok(())
}

/// Upstream row "right drag routes by hit test" (guard).
#[test]
fn right_drag_goes_to_the_hit() -> Result<(), Box<dyn Error>> {
    let log = run("move:2,2 down:2,2:right drag:13,2 drag:3,2 up:3,2:right")?;
    assert_eq!(log[..2], ["A:move", "A:down"], "the move and the press");
    assert_eq!(log[2..4], ["B:drag", "A:drag"], "the drag reports");
    assert_eq!(log[4..], ["A:up"], "the release");
    Ok(())
}

/// Upstream row "left drag captures the source until release" (guard).
#[test]
fn left_drag_keeps_the_source_until_release() -> Result<(), Box<dyn Error>> {
    let log = run("move:2,2 down:2,2 drag:3,2 drag:13,2 drag:14,2 up:14,2")?;
    assert_eq!(log[..2], ["A:move", "A:down"], "the move and the press");
    assert_eq!(
        log[2..5],
        ["A:drag", "A:drag", "A:drag"],
        "the drag reports"
    );
    assert_eq!(
        log[5..],
        ["A:drag-end", "A:up", "B:drop(A)", "B:up"],
        "the release"
    );
    Ok(())
}

/// Upstream row "release off the pressed node without a drag report" (guard).
#[test]
fn release_off_the_press_without_drag_goes_to_hit() -> Result<(), Box<dyn Error>> {
    let log = run("down:2,2 up:13,2")?;
    assert_eq!(log[0], "A:down", "the press");
    assert_eq!(log[1], "B:up", "the release goes to the hit");
    assert_eq!(log.len(), 2, "no drag end and no drop");
    Ok(())
}

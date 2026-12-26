use std::cell::RefCell;
use std::rc::Rc;

use super::super::{
    ChildRenderBuffer, ChildRenderRegion, PositionMode, Renderable, RenderableOptions,
    RenderableState, RootRenderable, SidebandPass,
};
use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::retained::TextRenderable;
use crate::terminal::Capabilities;

#[test]
fn options_preserve_layout_constraints_in_state() {
    let root = RootRenderable::with_options(RenderableOptions {
        position: PositionMode::Relative,
        left: 3,
        top: 4,
        right: Some(5),
        bottom: Some(6),
        ..Default::default()
    });

    assert_eq!(root.position_mode(), PositionMode::Relative);
    assert_eq!(root.left(), 3);
    assert_eq!(root.top(), 4);
    assert_eq!(root.right(), Some(5));
    assert_eq!(root.bottom(), Some(6));
}

#[test]
fn child_render_buffer_offsets_and_clips_one_shared_child_tree() {
    let children: Vec<Box<dyn Renderable>> = vec![Box::new(TextRenderable::new(
        "child",
        "ABCD",
        RenderableOptions {
            left: 2,
            top: 1,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    ))];
    let content = ChildRenderBuffer::new(8, 3);
    let mut frame = OptimizedBuffer::new(6, 2);

    content.render_region(
        &children,
        &mut frame,
        0.0,
        Rgba::TRANSPARENT,
        ChildRenderRegion {
            destination_left: 1,
            destination_top: 0,
            source_left: 3,
            source_top: 1,
            width: 2,
            height: 1,
            alpha_blend: true,
        },
    );

    assert_eq!(
        frame.get(1, 0).map(|cell| cell.content),
        Some(CellContent::Char('B'))
    );
    assert_eq!(
        frame.get(2, 0).map(|cell| cell.content),
        Some(CellContent::Char('C'))
    );
    assert_eq!(
        frame.get(3, 0).map(|cell| cell.content),
        Some(CellContent::Empty),
        "content outside the requested region must not escape"
    );
}

#[test]
fn child_render_buffer_repairs_a_wide_head_cut_by_the_region() {
    let children: Vec<Box<dyn Renderable>> = vec![Box::new(TextRenderable::new(
        "wide",
        "世",
        RenderableOptions {
            left: 1,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    ))];
    let content = ChildRenderBuffer::new(4, 1);
    let mut frame = OptimizedBuffer::new(2, 1);

    content.render_region(
        &children,
        &mut frame,
        0.0,
        Rgba::TRANSPARENT,
        ChildRenderRegion::new(0, 0, 2, 1),
    );

    assert_ne!(
        frame.get(1, 0).map(|cell| cell.content),
        Some(CellContent::Char('世')),
        "a two-cell grapheme cut at the right edge must be blanked"
    );
}

// =========================================================================
// Z-order stability (upstream #332 / PR #333)
// =========================================================================
//
// Upstream's z-index sort was not stable, so siblings without explicit
// z-index flipped stacking order between renders depending on registration
// internals. Locking tests: with equal z-index the last-added sibling
// paints on top, for every registration permutation; with distinct
// z-index the highest z paints on top regardless of registration order.

fn text_child(id: &str, ch: &str, z_index: i32) -> Box<dyn Renderable> {
    Box::new(TextRenderable::new(
        id,
        ch,
        RenderableOptions {
            z_index,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    ))
}

fn top_cell_after_render(children: Vec<Box<dyn Renderable>>) -> Option<CellContent> {
    let mut root = RootRenderable::new("root");
    for child in children {
        root.add(child);
    }
    let mut buffer = OptimizedBuffer::new(4, 2);
    root.render_recursive(&mut buffer, 0.0);
    buffer.get(0, 0).map(|cell| cell.content)
}

#[test]
fn equal_z_index_paints_last_added_on_top_for_all_permutations() {
    let labels = ['A', 'B', 'C'];
    let permutations: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for order in permutations {
        let children: Vec<Box<dyn Renderable>> = order
            .iter()
            .map(|&i| text_child(&format!("c{i}"), &labels[i].to_string(), 0))
            .collect();
        let expected = labels[order[2]];
        assert_eq!(
            top_cell_after_render(children),
            Some(CellContent::Char(expected)),
            "registration order {order:?} must paint the last-added child on top"
        );
    }
}

#[test]
fn distinct_z_index_paints_highest_on_top_for_all_permutations() {
    // (label, z): 'H' must always win, regardless of registration order.
    let entries = [('L', 1), ('M', 5), ('H', 9)];
    let permutations: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for order in permutations {
        let children: Vec<Box<dyn Renderable>> = order
            .iter()
            .map(|&i| {
                let (label, z) = entries[i];
                text_child(&format!("c{i}"), &label.to_string(), z)
            })
            .collect();
        assert_eq!(
            top_cell_after_render(children),
            Some(CellContent::Char('H')),
            "registration order {order:?} must not change z-index stacking"
        );
    }
}

#[test]
fn mixed_z_index_ties_keep_insertion_order_within_tie() {
    // Two siblings tie at z=5 under a lower z=1 sibling; the later-added
    // of the tied pair must paint on top in both registration orders.
    for flip in [false, true] {
        let mut children: Vec<Box<dyn Renderable>> = vec![text_child("low", "L", 1)];
        if flip {
            children.push(text_child("t2", "Y", 5));
            children.push(text_child("t1", "X", 5));
        } else {
            children.push(text_child("t1", "X", 5));
            children.push(text_child("t2", "Y", 5));
        }
        let expected = if flip { 'X' } else { 'Y' };
        assert_eq!(
            top_cell_after_render(children),
            Some(CellContent::Char(expected))
        );
    }
}

#[test]
fn recursive_render_uses_stable_z_index_order() {
    let mut root = RootRenderable::new("root");
    root.add(Box::new(TextRenderable::new(
        "top",
        "T",
        RenderableOptions {
            z_index: 10,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));
    root.add(Box::new(TextRenderable::new(
        "bottom",
        "B",
        RenderableOptions {
            z_index: 0,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    let mut buffer = OptimizedBuffer::new(8, 4);
    root.render_recursive(&mut buffer, 0.0);

    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('T'))
    );
}

/// Upstream PR #1165: a cached traversal kept serving the old order after a
/// child changed its layout, so the update never reached the screen.
///
/// `render_recursive` builds the draw order from live state on every frame,
/// so there is no cache to invalidate. This locks that: raising the lower
/// sibling's z-index between two frames flips which one is on top.
#[test]
fn draw_order_is_rebuilt_from_live_state_every_frame() -> Result<(), &'static str> {
    let mut root = RootRenderable::new("root");
    root.add(text_child("top", "T", 10));
    root.add(text_child("bottom", "B", 0));

    let mut buffer = OptimizedBuffer::new(8, 4);
    root.render_recursive(&mut buffer, 0.0);
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('T'))
    );

    root.get_renderable_mut("bottom")
        .ok_or("the sibling is a direct child")?
        .state_mut()
        .z_index = 20;

    let mut buffer = OptimizedBuffer::new(8, 4);
    root.render_recursive(&mut buffer, 0.0);
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('B')),
        "the new z-index must take effect on the next frame"
    );
    Ok(())
}

/// The frame a fallible `Renderable::render` was declined to protect: a
/// child that draws nothing, or draws entirely outside the buffer, cannot
/// abort the frame or blank its siblings. Buffer writes clip instead of
/// failing, so every other renderable still reaches the frame.
#[test]
fn a_child_that_draws_nothing_leaves_its_siblings_on_the_frame() {
    #[derive(Debug)]
    struct OutOfBounds {
        state: RenderableState,
    }

    impl Renderable for OutOfBounds {
        fn state(&self) -> &RenderableState {
            &self.state
        }

        fn state_mut(&mut self) -> &mut RenderableState {
            &mut self.state
        }

        fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
            // Far outside the buffer: clipped, not fatal.
            buffer.fill_rect(9_000, 9_000, 10, 10, Rgba::RED);
        }
    }

    let mut root = RootRenderable::new("root");
    root.add(Box::new(TextRenderable::new(
        "before",
        "A",
        RenderableOptions {
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));
    root.add(Box::new(OutOfBounds {
        state: RenderableState {
            id: "misbehaving".into(),
            ..Default::default()
        },
    }));
    root.add(Box::new(TextRenderable::new(
        "after",
        "Z",
        RenderableOptions {
            top: 1,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    let mut buffer = OptimizedBuffer::new(8, 4);
    root.render_recursive(&mut buffer, 0.0);

    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('A'))
    );
    assert_eq!(
        buffer.get(0, 1).map(|cell| cell.content),
        Some(CellContent::Char('Z')),
        "a later sibling must still reach the frame"
    );
}

/// U1: `within` adds offsets and intersects clips given in screen cells;
/// a `None` clip keeps the clip already set.
#[test]
fn within_adds_offsets_and_intersects_clips() {
    let caps = Capabilities::default();
    let nested = SidebandPass::new(1, &caps)
        .within(2, 3, Some(Rect::new(0, 0, 10, 10)))
        .within(-1, -5, Some(Rect::new(5, 5, 10, 10)));
    let unclipped = nested.within(0, 0, None);

    assert_eq!(nested.origin, (1, -2));
    assert_eq!(nested.clip, Some(Rect::new(5, 5, 5, 5)));
    assert_eq!(
        unclipped.clip,
        Some(Rect::new(5, 5, 5, 5)),
        "a `None` clip keeps the clip already set"
    );
}

#[test]
fn closure_draw_hooks_run_before_and_after_built_in_render_and_can_be_cleared() {
    use crate::cell::Cell;
    use crate::style::Style;

    let trace: Rc<RefCell<Vec<(&'static str, i64)>>> = Rc::new(RefCell::new(Vec::new()));
    let mut text = TextRenderable::new(
        "hooked",
        "X",
        RenderableOptions {
            left: 1,
            top: 0,
            width: Some(1),
            height: Some(1),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    );
    assert!(!text.is_dirty(), "fresh node starts clean");

    let trace_before = Rc::clone(&trace);
    text.on_render_before(move |buffer, dt| {
        trace_before
            .borrow_mut()
            .push(("before", (dt * 1000.0) as i64));
        buffer.set(0, 0, Cell::new('[', Style::default()));
        // Write a marker at (1, 0) that TextRenderable::render must overwrite.
        buffer.set(1, 0, Cell::new('?', Style::default()));
    });
    assert!(
        text.is_dirty(),
        "installing a render_before hook must mark the renderable dirty"
    );
    assert!(
        text.state().listeners.has_render_before(),
        "render_before hook must be reported as installed"
    );

    text.mark_clean();
    let trace_after = Rc::clone(&trace);
    text.on_render_after(move |buffer, dt| {
        trace_after
            .borrow_mut()
            .push(("after", (dt * 1000.0) as i64));
        buffer.set(2, 0, Cell::new(']', Style::default()));
    });
    assert!(
        text.is_dirty(),
        "installing a render_after hook must mark the renderable dirty"
    );
    assert!(
        text.state().listeners.has_render_after(),
        "render_after hook must be reported as installed"
    );

    let mut buffer = OptimizedBuffer::new(4, 1);
    text.render_recursive(&mut buffer, 0.25);
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('[')),
        "render_before hook must draw before render()"
    );
    assert_eq!(
        buffer.get(1, 0).map(|cell| cell.content),
        Some(CellContent::Char('X')),
        "built-in render() must overwrite cells drawn by render_before"
    );
    assert_eq!(
        buffer.get(2, 0).map(|cell| cell.content),
        Some(CellContent::Char(']')),
        "render_after hook must draw after render()"
    );
    assert_eq!(
        &*trace.borrow(),
        &[("before", 250), ("after", 250)],
        "hooks must run in before-then-after order with delta_time"
    );

    // Negative control: hidden nodes must not invoke draw hooks.
    trace.borrow_mut().clear();
    text.set_visible(false);
    let mut hidden_buf = OptimizedBuffer::new(4, 1);
    text.render_recursive(&mut hidden_buf, 0.5);
    assert!(
        trace.borrow().is_empty(),
        "negative control: hidden renderable must not invoke draw hooks"
    );

    // Clearing hooks via trait-object-compatible setters stops invocation.
    text.set_visible(true);
    text.set_render_before(None);
    text.set_render_after(None);
    assert!(
        !text.state().listeners.has_render_before(),
        "clearing render_before must remove the hook"
    );
    assert!(
        !text.state().listeners.has_render_after(),
        "clearing render_after must remove the hook"
    );
    let mut cleared_buf = OptimizedBuffer::new(4, 1);
    text.render_recursive(&mut cleared_buf, 0.5);
    assert!(
        trace.borrow().is_empty(),
        "cleared hooks must not run on later renders"
    );
    assert_eq!(
        cleared_buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty),
        "cleared render_before must no longer paint"
    );
    assert_eq!(
        cleared_buf.get(1, 0).map(|cell| cell.content),
        Some(CellContent::Char('X')),
        "built-in render() still paints after hooks are cleared"
    );

    // Destroying a node releases any installed hooks.
    text.state_mut().on_render_before(|_, _| {});
    text.state_mut().on_render_after(|_, _| {});
    text.destroy();
    assert!(
        !text.state().listeners.has_render_before() && !text.state().listeners.has_render_after(),
        "destroy() must release installed closure draw hooks"
    );
}

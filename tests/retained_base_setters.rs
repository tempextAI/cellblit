//! Behaviour tests for the retained `Renderable` setters for opacity,
//! z-index, width, height and id, and for the resize notice that
//! `set_width` and `set_height` raise.
//!
//! Upstream reference: `Renderable.ts` of `anomalyco/opentui`
//! (`set opacity`, `set zIndex`, `set width`, `set height`, `set id`,
//! `onResize`).

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cellblit::Style;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::Cell;
use cellblit::retained::{Renderable, RenderableEvent, RenderableState, RootRenderable};

type TestResult = Result<(), Box<dyn Error>>;

/// A node that draws one glyph at its position and records each size that
/// `on_resize` receives.
#[derive(Debug)]
struct Probe {
    state: RenderableState,
    glyph: char,
    resizes: Vec<(Option<u32>, Option<u32>)>,
}

impl Probe {
    fn new(id: &str, glyph: char) -> Self {
        Self {
            state: RenderableState {
                id: id.to_owned(),
                ..RenderableState::default()
            },
            glyph,
            resizes: Vec::new(),
        }
    }
}

impl Renderable for Probe {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_resize(&mut self, width: Option<u32>, height: Option<u32>) {
        self.resizes.push((width, height));
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let x = u32::try_from(self.left()).unwrap_or(0);
        let y = u32::try_from(self.top()).unwrap_or(0);
        buffer.set(x, y, Cell::new(self.glyph, Style::default()));
    }
}

fn count_resizes(node: &mut dyn Renderable) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    node.on(
        RenderableEvent::Resized,
        Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }),
    );
    count
}

fn glyph_at_origin(root: &RootRenderable) -> Result<Option<char>, Box<dyn Error>> {
    let mut buffer = OptimizedBuffer::new(4, 1);
    root.render_recursive(&mut buffer, 0.0);
    Ok(buffer
        .get(0, 0)
        .ok_or("no cell at the origin")?
        .content
        .as_char())
}

#[test]
fn set_opacity_clamps_and_marks_dirty_only_on_a_change() -> TestResult {
    let mut node = RootRenderable::new("node");
    node.mark_clean();

    node.set_opacity(0.4);
    assert_eq!(node.state().opacity.to_bits(), 0.4_f32.to_bits());
    assert!(node.is_dirty(), "a new opacity marks the node dirty");

    node.mark_clean();
    node.set_opacity(0.4);
    assert!(!node.is_dirty(), "the same opacity leaves the node clean");

    node.set_opacity(1.5);
    assert_eq!(node.state().opacity.to_bits(), 1.0_f32.to_bits());
    assert!(node.is_dirty(), "a clamped change marks the node dirty");

    node.set_opacity(-0.2);
    assert_eq!(node.state().opacity.to_bits(), 0.0_f32.to_bits());

    node.mark_clean();
    node.set_opacity(-3.0);
    assert!(
        !node.is_dirty(),
        "a value that clamps to the stored opacity leaves the node clean"
    );
    Ok(())
}

#[test]
fn set_opacity_ignores_nan() -> TestResult {
    let mut node = RootRenderable::new("node");
    node.set_opacity(0.4);
    assert_eq!(node.state().opacity.to_bits(), 0.4_f32.to_bits());
    node.mark_clean();

    node.set_opacity(f32::NAN);
    assert_eq!(node.state().opacity.to_bits(), 0.4_f32.to_bits());
    assert!(!node.state().opacity.is_nan());
    assert!(!node.is_dirty(), "a NaN opacity leaves the node clean");
    Ok(())
}

#[test]
fn set_z_index_changes_which_overlapping_child_shows() -> TestResult {
    let mut root = RootRenderable::new("root");
    root.add(Box::new(Probe::new("a", 'A')));
    root.add(Box::new(Probe::new("b", 'B')));
    assert_eq!(glyph_at_origin(&root)?, Some('B'));

    let a = root.find_descendant_mut("a").ok_or("child a missing")?;
    a.mark_clean();
    a.set_z_index(1);
    assert_eq!(a.z_index(), 1);
    assert!(a.is_dirty(), "a new z-index marks the node dirty");

    a.mark_clean();
    a.set_z_index(1);
    assert!(!a.is_dirty(), "the same z-index leaves the node clean");

    assert_eq!(glyph_at_origin(&root)?, Some('A'));
    Ok(())
}

#[test]
fn set_width_and_height_raise_the_resize_notice_on_a_visible_node() -> TestResult {
    let mut node = Probe::new("node", 'x');
    let count = count_resizes(&mut node);
    node.mark_clean();

    node.set_width(Some(10));
    assert_eq!(node.width(), Some(10));
    assert!(node.is_dirty(), "a new width marks the node dirty");
    assert_eq!(node.resizes, vec![(Some(10), None)]);
    assert_eq!(count.load(Ordering::SeqCst), 1);

    node.set_height(Some(3));
    assert_eq!(node.height(), Some(3));
    assert_eq!(node.resizes, vec![(Some(10), None), (Some(10), Some(3))]);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    Ok(())
}

#[test]
fn unchanged_or_hidden_resizes_raise_nothing() -> TestResult {
    let mut node = Probe::new("node", 'x');
    let count = count_resizes(&mut node);
    node.set_width(Some(10));
    assert_eq!(node.resizes, vec![(Some(10), None)]);
    assert_eq!(count.load(Ordering::SeqCst), 1);

    node.mark_clean();
    node.set_width(Some(10));
    assert!(!node.is_dirty(), "the same width leaves the node clean");
    assert_eq!(node.resizes, vec![(Some(10), None)], "no second hook call");
    assert_eq!(count.load(Ordering::SeqCst), 1, "no second listener call");

    node.set_visible(false);
    node.mark_clean();
    node.set_height(Some(4));
    assert_eq!(node.height(), Some(4));
    assert!(node.is_dirty(), "a hidden size change still marks dirty");
    assert_eq!(
        node.resizes,
        vec![(Some(10), None)],
        "a hidden node is not told"
    );
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "a hidden node emits nothing"
    );
    Ok(())
}

#[test]
fn set_id_renames_without_marking_dirty() -> TestResult {
    let mut root = RootRenderable::new("root");
    let handle = root.add_with_handle(Box::new(Probe::new("old", 'x')));

    let child = root.find_descendant_mut("old").ok_or("child old missing")?;
    child.mark_clean();
    child.set_id("new");
    assert_eq!(child.id(), "new");
    assert!(!child.is_dirty(), "a new id leaves the node clean");

    let found = root.find_descendant("new").ok_or("child new missing")?;
    assert_eq!(found.handle(), handle);
    assert!(root.find_descendant("old").is_none());
    Ok(())
}

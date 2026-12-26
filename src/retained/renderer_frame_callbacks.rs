//! Removal of single frame callbacks and layout-changed callbacks for
//! [`CliRenderer`].
//!
//! Upstream `removeFrameCallback` (`renderer.ts:4314-4320`) removes one
//! callback. Here the id that [`CliRenderer::set_frame_callback`] returns
//! names the callback.
//!
//! Upstream `on_layout_changed` (`anomalyco/opentui` `#2228`) notifies
//! listeners with the root's `(width, height)` in each frame whose layout
//! changed, after layout and before anything draws, and stays silent for
//! unchanged or scroll-only frames.

use super::{CliRenderer, Renderable, RenderableHandle, RootRenderable};

/// A frame callback; its argument is the frame delta in seconds.
pub(super) type FrameCallback = Box<dyn FnMut(f64)>;

/// A layout-changed callback; its arguments are the root `(width, height)`.
pub(super) type LayoutChangedCallback = Box<dyn FnMut(u32, u32)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NodeLayoutEntry {
    handle: RenderableHandle,
    left: i32,
    top: i32,
    width: Option<u32>,
    height: Option<u32>,
    visible: bool,
}

/// Structural and geometric fingerprint of the retained tree used to detect
/// layout changes without firing on scroll-only or style-only repaints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LayoutSnapshot {
    render_size: (u32, u32),
    nodes: Vec<NodeLayoutEntry>,
}

fn collect_node_layout(node: &dyn Renderable, nodes: &mut Vec<NodeLayoutEntry>) {
    nodes.push(NodeLayoutEntry {
        handle: node.handle(),
        left: node.left(),
        top: node.top(),
        width: node.width(),
        height: node.height(),
        visible: node.visible(),
    });
    for child in node.children() {
        collect_node_layout(child.as_ref(), nodes);
    }
}

pub(super) fn snapshot_tree_layout(
    root: &RootRenderable,
    render_size: (u32, u32),
) -> LayoutSnapshot {
    let mut nodes = Vec::new();
    collect_node_layout(root, &mut nodes);
    LayoutSnapshot { render_size, nodes }
}

impl CliRenderer {
    /// Remove the frame callback that
    /// [`set_frame_callback`](Self::set_frame_callback) registered with `id`,
    /// and drop it.
    ///
    /// Returns `true` when a callback was removed, and `false` when no
    /// registered callback has that id: it was removed already, or
    /// [`clear_frame_callbacks`](Self::clear_frame_callbacks) or
    /// [`destroy`](Self::destroy) dropped it. The other callbacks keep their
    /// ids and their order.
    pub fn remove_frame_callback(&mut self, id: usize) -> bool {
        let Some(index) = self
            .frame_callbacks
            .iter()
            .position(|(callback_id, _)| *callback_id == id)
        else {
            return false;
        };
        drop(self.frame_callbacks.remove(index));
        true
    }

    /// Register a callback invoked with the root's `(width, height)` in each
    /// frame whose layout changed, after lifecycle/frame callbacks and before
    /// anything draws (`anomalyco/opentui` `#2228`).
    ///
    /// Fires when widgets are added, removed, moved, resized, or toggled
    /// visible, or when the renderer resizes; stays silent for frames whose
    /// layout stayed identical or changed only scroll offsets or visual styling.
    /// Returns a unique callback id for
    /// [`remove_layout_changed_callback`](Self::remove_layout_changed_callback).
    pub fn on_layout_changed(&mut self, callback: impl FnMut(u32, u32) + 'static) -> usize {
        if self.frame_id > 0 && self.last_layout_snapshot.is_none() {
            let render_size = self.render_size();
            self.last_layout_snapshot = Some(snapshot_tree_layout(&self.root, render_size));
        }
        let id = self.next_layout_changed_callback_id;
        self.next_layout_changed_callback_id += 1;
        self.layout_changed_callbacks.push((id, Box::new(callback)));
        id
    }

    /// Remove the layout-changed callback registered with `id`.
    ///
    /// Returns `true` when a callback was removed and `false` otherwise.
    pub fn remove_layout_changed_callback(&mut self, id: usize) -> bool {
        let Some(index) = self
            .layout_changed_callbacks
            .iter()
            .position(|(callback_id, _)| *callback_id == id)
        else {
            return false;
        };
        drop(self.layout_changed_callbacks.remove(index));
        if self.layout_changed_callbacks.is_empty() {
            self.last_layout_snapshot = None;
        }
        true
    }

    /// Clear all registered layout-changed callbacks.
    pub fn clear_layout_changed_callbacks(&mut self) {
        self.layout_changed_callbacks.clear();
        self.last_layout_snapshot = None;
    }

    pub(super) fn run_layout_changed_callbacks(&mut self, render_size: (u32, u32)) {
        if self.layout_changed_callbacks.is_empty() {
            return;
        }
        let snapshot = snapshot_tree_layout(&self.root, render_size);
        if self.last_layout_snapshot.as_ref() == Some(&snapshot) {
            return;
        }
        self.last_layout_snapshot = Some(snapshot);
        self.clean_frame_state = None;
        for (_, callback) in &mut self.layout_changed_callbacks {
            callback(render_size.0, render_size.1);
        }
    }
}

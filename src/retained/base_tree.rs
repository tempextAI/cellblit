//! Bodies of the [`Renderable`](super::Renderable) tree insertions that
//! follow upstream `add(obj, index)` and `insertBefore(obj, anchor)`.

use super::{Renderable, RenderableHandle};

/// Body of [`Renderable::add_at`], upstream `add(obj, index)`.
pub(super) fn add_at<R: Renderable + ?Sized>(
    node: &mut R,
    child: Box<dyn Renderable>,
    index: usize,
) -> Result<usize, Box<dyn Renderable>> {
    if child.is_destroyed() {
        return Err(child);
    }
    if let Some(anchor) = node.children().get(index).map(|existing| existing.handle()) {
        return node.insert_before_handle(child, anchor);
    }
    let position = node.children_count();
    adopt_at(node, child, position);
    Ok(position)
}

/// Body of [`Renderable::insert_before_handle`], upstream
/// `insertBefore(obj, anchor)`.
///
/// The anchor is a handle, so its destroyed state is readable only once it is
/// found among the direct children: the destroyed-anchor and missing-anchor
/// refusals come from one lookup. Both hand the child back the same way, so
/// the order between them cannot be observed.
pub(super) fn insert_before_handle<R: Renderable + ?Sized>(
    node: &mut R,
    child: Box<dyn Renderable>,
    anchor: RenderableHandle,
) -> Result<usize, Box<dyn Renderable>> {
    if child.is_destroyed() {
        return Err(child);
    }
    let found = node
        .children()
        .iter()
        .position(|existing| existing.handle() == anchor);
    let Some(position) = found else {
        return Err(child);
    };
    if node.children()[position].is_destroyed() {
        return Err(child);
    }
    if child.handle() == anchor {
        return Err(child);
    }
    adopt_at(node, child, position);
    Ok(position)
}

/// Make `node` the parent of `child`, place it at `position`, and mark
/// `node` dirty. `position` is at most the child count.
fn adopt_at<R: Renderable + ?Sized>(node: &mut R, mut child: Box<dyn Renderable>, position: usize) {
    child.set_parent_handle(Some(node.handle()));
    node.state_mut().children.insert(position, child);
    node.mark_dirty();
}

/// Find the direct child with unique `handle` by scanning inward from both
/// ends so detaching the last child (reverse unmount) or first child runs in
/// O(1) steps (GH #67 / upstream PR #1943).
pub(super) fn find_handle_from_ends(
    children: &[Box<dyn Renderable>],
    handle: RenderableHandle,
) -> Option<usize> {
    let mut lo = 0usize;
    let mut hi = children.len();
    while lo < hi {
        hi -= 1;
        if children[hi].handle() == handle {
            return Some(hi);
        }
        if lo < hi && children[lo].handle() == handle {
            return Some(lo);
        }
        lo += 1;
    }
    None
}

/// Detach and return the direct child at `position`, using O(1) `Vec::pop`
/// when detaching from the end.
pub(super) fn detach_child_at<R: Renderable + ?Sized>(
    node: &mut R,
    position: usize,
) -> Box<dyn Renderable> {
    let children = &mut node.state_mut().children;
    let mut child = if position.checked_add(1) == Some(children.len()) {
        children.pop().unwrap_or_else(|| children.remove(position))
    } else {
        children.remove(position)
    };
    child.set_parent_handle(None);
    child.on_remove();
    node.mark_dirty();
    child
}

/// Detach every direct child in one O(n) pass. All children are detached from
/// `node.state_mut().children` before `on_remove` runs in insertion order, so
/// hooks observe an empty parent list (matching upstream `ot_scene_clear_children`).
pub(super) fn clear_children<R: Renderable + ?Sized>(node: &mut R) -> usize {
    let children = std::mem::take(&mut node.state_mut().children);
    let count = children.len();
    if count == 0 {
        return 0;
    }
    for mut child in children {
        child.set_parent_handle(None);
        child.on_remove();
    }
    node.mark_dirty();
    count
}

use std::collections::HashMap;

use crate::buffer::{BoxStyle, ClipRect, OptimizedBuffer};
use crate::color::Rgba;
use crate::framework::RenderCommand;
use crate::grapheme_pool::GraphemePool;
use crate::renderer::HitGrid;
use crate::retained::{HitRegistration, Renderable, RenderableHandle, RootRenderable};
use crate::style::Style;
use crate::unicode::WidthProfile;

use super::compile::{apply_props_in_place, apply_text_in_place, compile_node};
use super::types::{
    HARD_MAX_DEPTH, HostEvent, HostEventKind, HostPatch, IncrementalCommit, IncrementalHostError,
    IncrementalHostLimits, IncrementalNodeSpec, NodeId, NodeKindTag,
};
use super::validation::{BatchValidator, validate_limits};

#[derive(Clone, Debug)]
pub(super) struct NodeMeta {
    pub(super) handle: RenderableHandle,
    pub(super) parent: Option<NodeId>,
    pub(super) child_index: usize,
    pub(super) children: Vec<NodeId>,
    pub(super) kind: NodeKindTag,
    pub(super) text_bytes: usize,
}

/// Incremental V2 retained document host keyed by [`NodeId`].
///
/// Validates patch batches transactionally before mutating the retained tree,
/// executes in-place node updates in `O(depth)` time, renders through the
/// retained draw-command pipeline (supporting opacity stacks and buffered
/// subtrees), and maintains a frame hit grid for [`NodeId`] event routing.
#[derive(Debug)]
pub struct IncrementalHost {
    limits: IncrementalHostLimits,
    root: RootRenderable,
    nodes: HashMap<NodeId, NodeMeta>,
    roots: Vec<NodeId>,
    handle_to_id: HashMap<RenderableHandle, NodeId>,
    hit_grid: HitGrid,
    hit_handles: Vec<RenderableHandle>,
    background: Rgba,
    revision: u64,
    width_profile: WidthProfile,
    total_text_bytes: usize,
    last_dirty_count: usize,
}

impl IncrementalHost {
    /// Create an empty incremental host with default limits and black background.
    #[must_use]
    pub fn new() -> Self {
        Self::empty(IncrementalHostLimits::default())
    }

    /// Create an empty incremental host after validating every configured limit.
    pub fn try_with_limits(limits: IncrementalHostLimits) -> Result<Self, IncrementalHostError> {
        validate_limits(limits)?;
        Ok(Self::empty(limits))
    }

    fn empty(limits: IncrementalHostLimits) -> Self {
        Self {
            limits,
            root: RootRenderable::new("incremental-host-root"),
            nodes: HashMap::new(),
            roots: Vec::new(),
            handle_to_id: HashMap::new(),
            hit_grid: HitGrid::new(0, 0),
            hit_handles: Vec::new(),
            background: Rgba::BLACK,
            revision: 0,
            width_profile: WidthProfile::new(crate::unicode::width_method()),
            total_text_bytes: 0,
            last_dirty_count: 0,
        }
    }

    /// Atomically validate and apply an ordered batch of [`HostPatch`] mutations.
    pub fn apply_patches(
        &mut self,
        patches: &[HostPatch],
    ) -> Result<IncrementalCommit, IncrementalHostError> {
        let profile = WidthProfile::current()?;
        self.apply_patches_with_profile(patches, profile)
    }

    /// Atomically validate and apply a batch of [`HostPatch`] mutations under `width_profile`.
    pub fn apply_patches_with_profile(
        &mut self,
        patches: &[HostPatch],
        width_profile: WidthProfile,
    ) -> Result<IncrementalCommit, IncrementalHostError> {
        let dirty_node_count = crate::unicode::with_width_profile(&width_profile, || {
            let validator =
                BatchValidator::new(self.limits, &self.nodes, &self.roots, self.total_text_bytes);
            validator.validate_batch(patches)
        })?;
        let next_revision = self
            .revision
            .checked_add(1)
            .ok_or(IncrementalHostError::RevisionOverflow)?;

        crate::unicode::with_width_profile(&width_profile, || {
            for patch in patches {
                self.execute_patch(patch);
            }
        });

        self.revision = next_revision;
        self.width_profile = width_profile;
        self.last_dirty_count = dirty_node_count;

        Ok(IncrementalCommit {
            revision: self.revision,
            node_count: self.nodes.len(),
            applied_patches: patches.len(),
            dirty_node_count,
        })
    }

    /// Atomically reset the host to an empty tree and black background.
    pub fn clear(&mut self) -> Result<IncrementalCommit, IncrementalHostError> {
        let next_revision = self
            .revision
            .checked_add(1)
            .ok_or(IncrementalHostError::RevisionOverflow)?;
        let width_profile = WidthProfile::current()?;
        let removed = self.nodes.len();

        self.root = RootRenderable::new("incremental-host-root");
        self.nodes.clear();
        self.roots.clear();
        self.handle_to_id.clear();
        self.hit_grid.clear();
        self.hit_handles.clear();
        self.background = Rgba::BLACK;
        self.revision = next_revision;
        self.width_profile = width_profile;
        self.total_text_bytes = 0;
        self.last_dirty_count = removed;

        Ok(IncrementalCommit {
            revision: self.revision,
            node_count: 0,
            applied_patches: 1,
            dirty_node_count: removed,
        })
    }

    /// Clear `buffer`, draw the retained tree via render commands, and update hit-testing.
    pub fn render_to_buffer(
        &mut self,
        buffer: &mut OptimizedBuffer,
        pool: &mut GraphemePool,
        delta_time: f64,
    ) {
        self.render_with_commands(buffer, pool, delta_time, &[]);
    }

    /// Clear `buffer`, draw the retained tree via render commands, and rebuild hit-testing.
    ///
    /// Executes the retained draw list (applying opacity stacks and buffered subtrees)
    /// followed by optional `overlay_commands`, then updates the node hit grid.
    pub fn render_with_commands(
        &mut self,
        buffer: &mut OptimizedBuffer,
        pool: &mut GraphemePool,
        delta_time: f64,
        overlay_commands: &[RenderCommand],
    ) {
        let (width, height) = buffer.size();
        let background = self.background;
        let root = &self.root;
        let hit_grid = &mut self.hit_grid;
        let hit_handles = &mut self.hit_handles;
        crate::unicode::with_width_profile(&self.width_profile, || {
            buffer.clear_with_pool(pool, background);
            root.render_with_commands(buffer, delta_time);
            execute_overlay_commands(buffer, overlay_commands);
            rebuild_hit_grid(root, hit_grid, hit_handles, width, height);
            buffer.drain_orphaned_graphemes(pool);
        });
        mark_subtree_clean(&mut self.root);
    }

    /// Return the topmost live [`NodeId`] at `(x, y)` from the last rendered frame.
    #[must_use]
    pub fn hit_test(&self, x: u32, y: u32) -> Option<NodeId> {
        let index = self.hit_grid.test(x, y)?;
        let handle = *self.hit_handles.get(index as usize)?;
        self.handle_to_id.get(&handle).copied()
    }

    /// Return the hit-tested target [`NodeId`] followed by its ancestors up to the root child.
    #[must_use]
    pub fn hit_test_ancestors(&self, x: u32, y: u32) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut cursor = self.hit_test(x, y);
        while let Some(id) = cursor {
            chain.push(id);
            cursor = self.nodes.get(&id).and_then(|meta| meta.parent);
        }
        chain
    }

    /// Route a pointer or wheel event against the last rendered hit grid.
    #[must_use]
    pub fn route_event(&self, event: HostEventKind) -> Option<HostEvent> {
        let (x, y) = event.position();
        self.hit_test(x, y)
            .map(|target_id| HostEvent { target_id, event })
    }

    /// Return the monotonically increasing committed revision.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Return the number of live nodes in the tree.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Return whether the host currently contains no live nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Return the active committed [`WidthProfile`].
    #[must_use]
    pub const fn width_profile(&self) -> &WidthProfile {
        &self.width_profile
    }

    /// Return the committed canvas background color.
    #[must_use]
    pub const fn background(&self) -> Rgba {
        self.background
    }

    /// Return the number of nodes mutated in the last committed batch.
    #[must_use]
    pub const fn last_dirty_count(&self) -> usize {
        self.last_dirty_count
    }

    /// Return whether `id` is currently live in the tree.
    #[must_use]
    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// Return the ordered child IDs of `parent` (`None` for root children).
    #[must_use]
    pub fn children_of(&self, parent: Option<NodeId>) -> Option<&[NodeId]> {
        parent.map_or(Some(&self.roots), |parent_id| {
            self.nodes
                .get(&parent_id)
                .map(|meta| meta.children.as_slice())
        })
    }

    fn execute_patch(&mut self, patch: &HostPatch) {
        match patch {
            HostPatch::Insert {
                id,
                parent,
                index,
                node,
            } => self.execute_insert(*id, *parent, *index, node),
            HostPatch::UpdateProps { id, node } => self.execute_update_props(*id, node),
            HostPatch::UpdateText { id, text } => self.execute_update_text(*id, text),
            HostPatch::Remove { id } => self.execute_remove(*id),
            HostPatch::Move {
                id,
                new_parent,
                new_index,
            } => self.execute_move(*id, *new_parent, *new_index),
            HostPatch::SetBackground { color } => {
                self.background = *color;
            }
        }
    }

    fn index_path(&self, id: NodeId) -> Option<([usize; HARD_MAX_DEPTH], usize)> {
        let mut reversed = [0_usize; HARD_MAX_DEPTH];
        let mut len = 0_usize;
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let meta = self.nodes.get(&current)?;
            let slot = reversed.get_mut(len)?;
            *slot = meta.child_index;
            len += 1;
            cursor = meta.parent;
        }
        Some((reversed, len))
    }

    fn parent_renderable_mut(&mut self, parent: Option<NodeId>) -> Option<&mut dyn Renderable> {
        match parent {
            None => Some(&mut self.root),
            Some(parent_id) => self.renderable_mut(parent_id),
        }
    }

    fn renderable_mut(&mut self, id: NodeId) -> Option<&mut dyn Renderable> {
        let (path, len) = self.index_path(id)?;
        let mut current: &mut dyn Renderable = &mut self.root;
        for step in (0..len).rev() {
            let child_idx = *path.get(step)?;
            current = current.state_mut().children.get_mut(child_idx)?.as_mut();
        }
        Some(current)
    }

    fn reindex_children(&mut self, parent: Option<NodeId>, from: usize) {
        let sibling_ids: Vec<NodeId> = match parent {
            None => self.roots.get(from..).unwrap_or_default().to_vec(),
            Some(parent_id) => self
                .nodes
                .get(&parent_id)
                .and_then(|meta| meta.children.get(from..))
                .unwrap_or_default()
                .to_vec(),
        };
        for (offset, sibling_id) in sibling_ids.into_iter().enumerate() {
            if let Some(meta) = self.nodes.get_mut(&sibling_id) {
                meta.child_index = from.saturating_add(offset);
            }
        }
    }

    fn invalidate_buffered_ancestors(&mut self, start: Option<NodeId>) {
        let mut cursor = start;
        while let Some(ancestor) = cursor {
            let next_parent = self.nodes.get(&ancestor).and_then(|meta| meta.parent);
            if let Some(renderable) = self.renderable_mut(ancestor)
                && renderable.is_buffered()
            {
                renderable.invalidate_buffered_cache();
            }
            cursor = next_parent;
        }
    }

    fn execute_insert(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        index: Option<usize>,
        spec: &IncrementalNodeSpec,
    ) {
        let Some(renderable) = compile_node(id, spec) else {
            return;
        };
        let handle = renderable.handle();
        let insert_at = match parent {
            None => index.unwrap_or(self.roots.len()),
            Some(parent_id) => {
                let len = self
                    .nodes
                    .get(&parent_id)
                    .map_or(0, |meta| meta.children.len());
                index.unwrap_or(len)
            }
        };

        let Some(parent_node) = self.parent_renderable_mut(parent) else {
            return;
        };
        if parent_node.add_at(renderable, insert_at).is_err() {
            return;
        }

        match parent {
            None => self.roots.insert(insert_at, id),
            Some(parent_id) => {
                if let Some(parent_meta) = self.nodes.get_mut(&parent_id) {
                    parent_meta.children.insert(insert_at, id);
                }
            }
        }
        let added_text = spec.text_byte_len();
        self.total_text_bytes = self.total_text_bytes.saturating_add(added_text);
        self.nodes.insert(
            id,
            NodeMeta {
                handle,
                parent,
                child_index: insert_at,
                children: Vec::new(),
                kind: spec.kind_tag(),
                text_bytes: added_text,
            },
        );
        self.handle_to_id.insert(handle, id);
        self.reindex_children(parent, insert_at.saturating_add(1));
        self.invalidate_buffered_ancestors(parent);
    }

    fn execute_update_props(&mut self, id: NodeId, spec: &IncrementalNodeSpec) {
        let new_text = spec.text_byte_len();
        let parent = if let Some(meta) = self.nodes.get_mut(&id) {
            self.total_text_bytes = self
                .total_text_bytes
                .saturating_sub(meta.text_bytes)
                .saturating_add(new_text);
            meta.text_bytes = new_text;
            meta.parent
        } else {
            return;
        };
        if let Some(renderable) = self.renderable_mut(id) {
            apply_props_in_place(renderable, spec);
        }
        self.invalidate_buffered_ancestors(parent);
    }

    fn execute_update_text(&mut self, id: NodeId, text: &str) {
        let (kind, parent) = if let Some(meta) = self.nodes.get_mut(&id) {
            self.total_text_bytes = self
                .total_text_bytes
                .saturating_sub(meta.text_bytes)
                .saturating_add(text.len());
            meta.text_bytes = text.len();
            (meta.kind, meta.parent)
        } else {
            return;
        };
        if let Some(renderable) = self.renderable_mut(id) {
            apply_text_in_place(renderable, kind, text);
        }
        self.invalidate_buffered_ancestors(parent);
    }

    fn execute_remove(&mut self, id: NodeId) {
        let Some((parent, handle, child_index)) = self
            .nodes
            .get(&id)
            .map(|meta| (meta.parent, meta.handle, meta.child_index))
        else {
            return;
        };

        if let Some(parent_node) = self.parent_renderable_mut(parent) {
            let _removed = parent_node.remove_handle(handle);
        }

        match parent {
            None => {
                if child_index < self.roots.len() {
                    self.roots.remove(child_index);
                }
            }
            Some(parent_id) => {
                if let Some(parent_meta) = self.nodes.get_mut(&parent_id)
                    && child_index < parent_meta.children.len()
                {
                    parent_meta.children.remove(child_index);
                }
            }
        }
        self.reindex_children(parent, child_index);

        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if let Some(meta) = self.nodes.remove(&current) {
                self.handle_to_id.remove(&meta.handle);
                self.total_text_bytes = self.total_text_bytes.saturating_sub(meta.text_bytes);
                stack.extend(meta.children);
            }
        }
        self.invalidate_buffered_ancestors(parent);
    }

    fn execute_move(&mut self, id: NodeId, new_parent: Option<NodeId>, new_index: Option<usize>) {
        let Some((old_parent, handle, old_index)) = self
            .nodes
            .get(&id)
            .map(|meta| (meta.parent, meta.handle, meta.child_index))
        else {
            return;
        };

        let detached = self
            .parent_renderable_mut(old_parent)
            .and_then(|parent_node| parent_node.detach_handle(handle));
        let Some(detached_node) = detached else {
            return;
        };

        match old_parent {
            None => {
                if old_index < self.roots.len() {
                    self.roots.remove(old_index);
                }
            }
            Some(parent_id) => {
                if let Some(parent_meta) = self.nodes.get_mut(&parent_id)
                    && old_index < parent_meta.children.len()
                {
                    parent_meta.children.remove(old_index);
                }
            }
        }
        self.reindex_children(old_parent, old_index);

        let insert_at = match new_parent {
            None => new_index.unwrap_or(self.roots.len()),
            Some(parent_id) => {
                let len = self
                    .nodes
                    .get(&parent_id)
                    .map_or(0, |meta| meta.children.len());
                new_index.unwrap_or(len)
            }
        };

        let Some(target_parent) = self.parent_renderable_mut(new_parent) else {
            return;
        };
        if target_parent.add_at(detached_node, insert_at).is_err() {
            return;
        }

        match new_parent {
            None => self.roots.insert(insert_at, id),
            Some(parent_id) => {
                if let Some(parent_meta) = self.nodes.get_mut(&parent_id) {
                    parent_meta.children.insert(insert_at, id);
                }
            }
        }
        if let Some(meta) = self.nodes.get_mut(&id) {
            meta.parent = new_parent;
            meta.child_index = insert_at;
        }
        self.reindex_children(new_parent, insert_at.saturating_add(1));
        self.invalidate_buffered_ancestors(old_parent);
        self.invalidate_buffered_ancestors(new_parent);
    }
}

impl Default for IncrementalHost {
    fn default() -> Self {
        Self::new()
    }
}

fn rebuild_hit_grid(
    root: &RootRenderable,
    hit_grid: &mut HitGrid,
    hit_handles: &mut Vec<RenderableHandle>,
    width: u32,
    height: u32,
) {
    if hit_grid.size() == (width, height) {
        hit_grid.clear();
    } else {
        hit_grid.resize(width, height);
    }
    hit_handles.clear();
    let mut rects = HashMap::new();
    let mut registration =
        HitRegistration::new(hit_grid, hit_handles, &mut rects, width, height, None);
    root.register_hits(&mut registration, width, height);
}

fn mark_subtree_clean(node: &mut dyn Renderable) {
    node.mark_clean();
    for child in &mut node.state_mut().children {
        mark_subtree_clean(child.as_mut());
    }
}

fn execute_overlay_commands(buffer: &mut OptimizedBuffer, commands: &[RenderCommand]) {
    let mut open_scissors = 0_usize;
    for command in commands {
        match command {
            RenderCommand::Text { x, y, text, fg, bg } => {
                buffer.draw_text(*x, *y, text, Style::fg(*fg).with_bg(*bg));
            }
            RenderCommand::Rect {
                x,
                y,
                width,
                height,
                bg,
            } => {
                buffer.fill_rect(*x, *y, *width, *height, *bg);
            }
            RenderCommand::Box {
                x,
                y,
                width,
                height,
                fg,
            } => {
                buffer.draw_box(*x, *y, *width, *height, BoxStyle::single(Style::fg(*fg)));
            }
            RenderCommand::PushScissor {
                x,
                y,
                width,
                height,
            } => {
                buffer.push_scissor(ClipRect::new(*x as i32, *y as i32, *width, *height));
                open_scissors = open_scissors.saturating_add(1);
            }
            RenderCommand::PopScissor => {
                if let Some(remaining) = open_scissors.checked_sub(1) {
                    buffer.pop_scissor();
                    open_scissors = remaining;
                }
            }
        }
    }
    for _ in 0..open_scissors {
        buffer.pop_scissor();
    }
}

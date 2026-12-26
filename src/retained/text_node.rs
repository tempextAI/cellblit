//! Retained text nodes: a styled tree of strings and nested nodes that a
//! text renderable gathers into chunks. Mirrors upstream OpenTUI's
//! `TextNodeRenderable` (`renderables/TextNode.ts`).
//!
//! A node is not a [`Renderable`](crate::retained::Renderable): it never
//! draws, and its children list holds plain strings as well as nodes. The
//! tree is owned: a parent owns its child nodes, so a node has at most one
//! parent and the tree has no cycles.

use std::collections::VecDeque;

use crate::color::Rgba;
use crate::retained::base::{RenderableHandle, default_id};
use crate::style::TextAttributes;
use crate::text::{StyledText, TextChunk, TextChunkLink};

#[path = "text_node_root.rs"]
mod root;

pub use root::RootTextNodeRenderable;

/// Options for creating a [`TextNodeRenderable`]. Mirrors upstream
/// `TextNodeOptions`.
///
/// `#[non_exhaustive]`: start from [`TextNodeOptions::default`] and set the
/// rest with the `with_*` methods, so a later field addition is not a
/// breaking change.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextNodeOptions {
    /// The node ID. `None` gives upstream's default `renderable-<num>`, with
    /// the node handle as the number.
    pub id: Option<String>,
    /// The foreground color. `None` inherits the parent's color.
    pub fg: Option<Rgba>,
    /// The background color. `None` inherits the parent's color.
    pub bg: Option<Rgba>,
    /// The attribute bits. A parent's bits are added to these when the tree
    /// is gathered.
    pub attributes: TextAttributes,
    /// The link. `None` inherits the parent's link.
    pub link: Option<TextChunkLink>,
}

impl TextNodeOptions {
    /// Set the node ID.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Set the foreground color.
    #[must_use]
    pub fn with_fg(mut self, fg: Rgba) -> Self {
        self.fg = Some(fg);
        self
    }

    /// Set the background color.
    #[must_use]
    pub fn with_bg(mut self, bg: Rgba) -> Self {
        self.bg = Some(bg);
        self
    }

    /// Set the attribute bits.
    #[must_use]
    pub fn with_attributes(mut self, attributes: TextAttributes) -> Self {
        self.attributes = attributes;
        self
    }

    /// Set the link.
    #[must_use]
    pub fn with_link(mut self, link: TextChunkLink) -> Self {
        self.link = Some(link);
        self
    }
}

/// One entry in a [`TextNodeRenderable`] children list: a plain string or a
/// nested node. Mirrors upstream's `string | TextNodeRenderable` union.
#[derive(Debug)]
pub enum TextNodeChild {
    /// A plain string. It takes the style of the node that holds it.
    Text(String),
    /// A nested node, owned by its parent.
    Node(Box<TextNodeRenderable>),
}

/// A styled node in a retained text tree. Mirrors upstream
/// `TextNodeRenderable`.
///
/// Identity follows the retained renderables: each node has a unique
/// [`RenderableHandle`] and an ID that defaults to `renderable-<handle>`.
/// A new node is clean. Every style setter marks the node dirty, also when
/// the value does not change, as upstream's setters call `requestRender`.
#[derive(Debug)]
pub struct TextNodeRenderable {
    handle: RenderableHandle,
    id: String,
    fg: Option<Rgba>,
    bg: Option<Rgba>,
    attributes: TextAttributes,
    link: Option<TextChunkLink>,
    visible: bool,
    dirty: bool,
    parent_handle: Option<RenderableHandle>,
    children: Vec<TextNodeChild>,
}

impl TextNodeRenderable {
    /// Create a clean node with no children and no parent.
    #[must_use]
    pub fn new(options: TextNodeOptions) -> Self {
        let handle = RenderableHandle::next();
        let id = options.id.unwrap_or_else(|| default_id(handle));
        Self {
            handle,
            id,
            fg: options.fg,
            bg: options.bg,
            attributes: options.attributes,
            link: options.link,
            visible: true,
            dirty: false,
            parent_handle: None,
            children: Vec::new(),
        }
    }

    /// The unique identity of this node.
    #[must_use]
    pub fn handle(&self) -> RenderableHandle {
        self.handle
    }

    /// The node ID.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Replace the node ID. As upstream, this does not mark the node dirty.
    pub fn set_id(&mut self, id: &str) {
        id.clone_into(&mut self.id);
    }

    /// The handle of the parent node, or `None` for a node with no parent.
    #[must_use]
    pub fn parent_handle(&self) -> Option<RenderableHandle> {
        self.parent_handle
    }

    /// Whether the node is visible. Nodes start visible. As upstream, the
    /// flag is stored only: an invisible node is still gathered.
    #[must_use]
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Set the visible flag. As upstream, this does not mark the node dirty.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Whether this node or any node below it changed since it was last
    /// gathered. Upstream marks each ancestor dirty when a node changes; in
    /// an owned tree a nested node is reached only through its ancestors,
    /// so walking down from this node gives the same answer.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        if self.dirty {
            return true;
        }
        let mut queue: VecDeque<&TextNodeRenderable> = self.child_nodes().collect();
        while let Some(node) = queue.pop_front() {
            if node.dirty {
                return true;
            }
            queue.extend(node.child_nodes());
        }
        false
    }

    /// The foreground color, or `None` to inherit the parent's color.
    #[must_use]
    pub fn fg(&self) -> Option<Rgba> {
        self.fg
    }

    /// Set the foreground color and mark the node dirty. `None` clears it.
    pub fn set_fg(&mut self, fg: Option<Rgba>) {
        self.fg = fg;
        self.request_render();
    }

    /// The background color, or `None` to inherit the parent's color.
    #[must_use]
    pub fn bg(&self) -> Option<Rgba> {
        self.bg
    }

    /// Set the background color and mark the node dirty. `None` clears it.
    pub fn set_bg(&mut self, bg: Option<Rgba>) {
        self.bg = bg;
        self.request_render();
    }

    /// The attribute bits of this node, without the parent's bits.
    #[must_use]
    pub fn attributes(&self) -> TextAttributes {
        self.attributes
    }

    /// Set the attribute bits and mark the node dirty.
    pub fn set_attributes(&mut self, attributes: TextAttributes) {
        self.attributes = attributes;
        self.request_render();
    }

    /// The link, or `None` to inherit the parent's link.
    #[must_use]
    pub fn link(&self) -> Option<&TextChunkLink> {
        self.link.as_ref()
    }

    /// Set the link and mark the node dirty. `None` clears it.
    pub fn set_link(&mut self, link: Option<TextChunkLink>) {
        self.link = link;
        self.request_render();
    }

    /// Append a string child and mark the node dirty. Returns its position,
    /// the old children count. Mirrors upstream `add(string)`.
    pub fn add_text(&mut self, text: impl Into<String>) -> usize {
        let position = self.children.len();
        self.insert_child(TextNodeChild::Text(text.into()), position)
    }

    /// Insert a string child at `index` and mark the node dirty. An index
    /// past the end appends. Returns the real position; upstream returns the
    /// given index even when it clamps.
    pub fn add_text_at(&mut self, text: impl Into<String>, index: usize) -> usize {
        self.insert_child(TextNodeChild::Text(text.into()), index)
    }

    /// Append a child node, set its parent to this node and mark this node
    /// dirty. Returns its position. Mirrors upstream `add(node)`.
    pub fn add_node(&mut self, node: TextNodeRenderable) -> usize {
        let position = self.children.len();
        self.add_node_at(node, position)
    }

    /// Insert a child node at `index`, set its parent to this node and mark
    /// this node dirty. An index past the end appends. Returns the real
    /// position, as upstream does for a node.
    pub fn add_node_at(&mut self, node: TextNodeRenderable, index: usize) -> usize {
        let mut node = Box::new(node);
        node.parent_handle = Some(self.handle);
        self.insert_child(TextNodeChild::Node(node), index)
    }

    /// Append a [`TextNodeChild`] (plain string or nested node), set the parent
    /// handle when adding a node, and mark this node dirty. Returns its
    /// position in the children list.
    pub fn add_child(&mut self, mut child: TextNodeChild) -> usize {
        if let TextNodeChild::Node(node) = &mut child {
            node.parent_handle = Some(self.handle);
        }
        let position = self.children.len();
        self.insert_child(child, position)
    }

    /// The children list, strings and nodes in order.
    #[must_use]
    pub fn children(&self) -> &[TextNodeChild] {
        &self.children
    }

    /// The direct child nodes in order, without the strings. Mirrors
    /// upstream `getChildren`.
    #[must_use]
    pub fn node_children(&self) -> Vec<&TextNodeRenderable> {
        self.child_nodes().collect()
    }

    /// The number of children, strings included. Mirrors upstream
    /// `getChildrenCount`.
    #[must_use]
    pub fn children_count(&self) -> usize {
        self.children.len()
    }

    /// The direct child node with this ID. As upstream `getRenderable`,
    /// nested nodes are not searched; use
    /// [`TextNodeRenderable::descendant`] for them.
    #[must_use]
    pub fn get_renderable(&self, id: &str) -> Option<&TextNodeRenderable> {
        self.child_nodes().find(|node| node.id == id)
    }

    /// The position in the children list of the direct child node with this
    /// ID. Strings count toward the position. Mirrors upstream
    /// `getRenderableIndex`, with `None` for upstream's `-1`.
    #[must_use]
    pub fn get_renderable_index(&self, id: &str) -> Option<usize> {
        self.children
            .iter()
            .position(|child| matches!(child, TextNodeChild::Node(node) if node.id == id))
    }

    /// Remove and drop the direct child node with this handle. Returns
    /// `false`, and leaves the node clean, when no direct child has the
    /// handle, as upstream `remove` does.
    pub fn remove_handle(&mut self, handle: RenderableHandle) -> bool {
        self.detach_handle(handle).is_some()
    }

    /// Remove and drop the first direct child node with this ID. Returns
    /// `false`, and leaves the node clean, when no direct child has the ID.
    pub fn remove_by_id(&mut self, id: &str) -> bool {
        let Some(position) = self
            .children
            .iter()
            .position(|child| matches!(child, TextNodeChild::Node(node) if node.id == id))
        else {
            return false;
        };
        let removed = self.children.remove(position);
        drop(removed);
        self.request_render();
        true
    }

    /// Remove the direct child node with this handle and return it with no
    /// parent. Marks this node dirty. Returns `None`, with no change, when
    /// no direct child has the handle.
    pub fn detach_handle(&mut self, handle: RenderableHandle) -> Option<Box<TextNodeRenderable>> {
        let position = self.children.iter().position(
            |child| matches!(child, TextNodeChild::Node(node) if node.handle == handle),
        )?;
        match self.children.remove(position) {
            TextNodeChild::Node(mut node) => {
                node.parent_handle = None;
                self.request_render();
                Some(node)
            }
            TextNodeChild::Text(text) => {
                // Not reached: the position above matched a node.
                self.children.insert(position, TextNodeChild::Text(text));
                None
            }
        }
    }

    /// Drop every child and mark the node dirty. Mirrors upstream `clear`.
    pub fn clear(&mut self) {
        self.children.clear();
        self.request_render();
    }

    /// Replace the children list, set the parent of each new child node to
    /// this node and mark the node dirty. The old children are dropped.
    /// Mirrors upstream's `children` setter.
    pub fn set_children(&mut self, children: Vec<TextNodeChild>) {
        let mut children = children;
        for child in &mut children {
            if let TextNodeChild::Node(node) = child {
                node.parent_handle = Some(self.handle);
            }
        }
        self.children = children;
        self.request_render();
    }

    /// The node with this handle anywhere below this node, or `None`. This
    /// node itself is not a descendant. Rust only: upstream callers hold
    /// node references instead.
    #[must_use]
    pub fn descendant(&self, handle: RenderableHandle) -> Option<&TextNodeRenderable> {
        let mut queue: VecDeque<&TextNodeRenderable> = self.child_nodes().collect();
        while let Some(node) = queue.pop_front() {
            if node.handle == handle {
                return Some(node);
            }
            queue.extend(node.child_nodes());
        }
        None
    }

    /// Mutable access to the node with this handle anywhere below this
    /// node, or `None`. A style change through it makes this node report
    /// [`TextNodeRenderable::is_dirty`]. Rust only.
    pub fn descendant_mut(&mut self, handle: RenderableHandle) -> Option<&mut TextNodeRenderable> {
        let mut queue: VecDeque<&mut TextNodeRenderable> = self.child_nodes_mut().collect();
        while let Some(node) = queue.pop_front() {
            if node.handle == handle {
                return Some(node);
            }
            queue.extend(node.child_nodes_mut());
        }
        None
    }

    /// Insert `child` before the direct child node whose handle is `anchor`,
    /// set the parent of a node child to this node and mark this node dirty.
    /// Mirrors upstream `insertBefore` for a string or a node.
    ///
    /// `Ok` carries the child's position, the anchor's old position. `Err`
    /// gives the child back, with no change, when no direct child node has
    /// the handle; upstream throws "Anchor node not found in children".
    /// Nested nodes are not searched. A node passed by value is never
    /// already in the list, so upstream's `child === anchor` case does not
    /// arise. For styled text, use
    /// [`TextNodeRenderable::add_styled_text_at`] at the anchor's position.
    pub fn insert_before_handle(
        &mut self,
        child: TextNodeChild,
        anchor: RenderableHandle,
    ) -> Result<usize, TextNodeChild> {
        let Some(position) = self
            .children
            .iter()
            .position(|entry| matches!(entry, TextNodeChild::Node(node) if node.handle == anchor))
        else {
            return Err(child);
        };
        let mut child = child;
        if let TextNodeChild::Node(node) = &mut child {
            node.parent_handle = Some(self.handle);
        }
        Ok(self.insert_child(child, position))
    }

    /// Insert `child` before the first direct child node whose ID is
    /// `anchor_id`, set the parent of a node child to this node, and mark this
    /// node dirty.
    ///
    /// # Errors
    ///
    /// Returns `Err(child)` without modifying children or marking the node
    /// dirty when no direct child node has `anchor_id`.
    pub fn insert_before_id(
        &mut self,
        mut child: TextNodeChild,
        anchor_id: &str,
    ) -> Result<usize, TextNodeChild> {
        let Some(position) = self
            .children
            .iter()
            .position(|entry| matches!(entry, TextNodeChild::Node(node) if node.id == anchor_id))
        else {
            return Err(child);
        };
        if let TextNodeChild::Node(node) = &mut child {
            node.parent_handle = Some(self.handle);
        }
        Ok(self.insert_child(child, position))
    }

    /// Put `child` at `index` in place of the child there, set the parent of
    /// a node child to this node and mark this node dirty. Mirrors upstream
    /// `replace`.
    ///
    /// `Ok` carries the old child; an old node has no parent. `Err` gives
    /// the child back, with no change, when `index` is at or past the end;
    /// upstream writes past the end and leaves holes in the list.
    pub fn replace(
        &mut self,
        child: TextNodeChild,
        index: usize,
    ) -> Result<TextNodeChild, TextNodeChild> {
        let Some(slot) = self.children.get_mut(index) else {
            return Err(child);
        };
        let mut child = child;
        if let TextNodeChild::Node(node) = &mut child {
            node.parent_handle = Some(self.handle);
        }
        let mut old = std::mem::replace(slot, child);
        if let TextNodeChild::Node(node) = &mut old {
            node.parent_handle = None;
        }
        self.request_render();
        Ok(old)
    }

    /// Append one child node per chunk of `text` and mark this node dirty.
    /// Each node takes the chunk's colors, attributes and link, and holds
    /// the chunk text as its one string child. Returns the position of the
    /// first new node, the old children count. Mirrors upstream
    /// `add(StyledText)`.
    pub fn add_styled_text(&mut self, text: StyledText) -> usize {
        let position = self.children.len();
        self.add_styled_text_at(text, position)
    }

    /// Insert one child node per chunk of `text` at `index` and mark this
    /// node dirty, as [`TextNodeRenderable::add_styled_text`] does. An index
    /// past the end appends. Returns the real position; upstream returns the
    /// given index even when it clamps.
    pub fn add_styled_text_at(&mut self, text: StyledText, index: usize) -> usize {
        let position = index.min(self.children.len());
        let nodes: Vec<TextNodeChild> = text
            .chunks
            .into_iter()
            .map(|chunk| {
                let mut node = Self::new(TextNodeOptions {
                    id: None,
                    fg: chunk.fg,
                    bg: chunk.bg,
                    attributes: chunk.attributes.unwrap_or_else(TextAttributes::empty),
                    link: chunk.link,
                });
                node.add_text(chunk.text);
                node.parent_handle = Some(self.handle);
                TextNodeChild::Node(Box::new(node))
            })
            .collect();
        self.children.splice(position..position, nodes);
        self.request_render();
        position
    }

    /// Create a node with `options` that holds `text` as its one string
    /// child. The node is dirty, as upstream `fromString` adds the string.
    #[must_use]
    pub fn from_string(text: impl Into<String>, options: TextNodeOptions) -> Self {
        let mut node = Self::new(options);
        node.add_text(text);
        node
    }

    /// Create a node with `options` that holds `nodes` as its children, in
    /// order. The node is dirty, as upstream `fromNodes` adds each node.
    #[must_use]
    pub fn from_nodes(nodes: Vec<TextNodeRenderable>, options: TextNodeOptions) -> Self {
        let mut parent = Self::new(options);
        for node in nodes {
            parent.add_node(node);
        }
        parent
    }

    /// Insert `child` at `index`, clamped to the children count, and mark
    /// the node dirty. Returns the real position.
    fn insert_child(&mut self, child: TextNodeChild, index: usize) -> usize {
        let position = index.min(self.children.len());
        self.children.insert(position, child);
        self.request_render();
        position
    }

    /// The direct child nodes, in order, without the strings, for change.
    fn child_nodes_mut(&mut self) -> impl Iterator<Item = &mut TextNodeRenderable> {
        self.children.iter_mut().filter_map(|child| match child {
            TextNodeChild::Node(node) => Some(node.as_mut()),
            TextNodeChild::Text(_) => None,
        })
    }

    /// Mark this node dirty. Upstream also marks each ancestor; see
    /// [`TextNodeRenderable::is_dirty`] for why the owned tree does not.
    fn request_render(&mut self) {
        self.dirty = true;
    }

    /// The direct child nodes, in order, without the strings.
    fn child_nodes(&self) -> impl Iterator<Item = &TextNodeRenderable> {
        self.children.iter().filter_map(|child| match child {
            TextNodeChild::Node(node) => Some(node.as_ref()),
            TextNodeChild::Text(_) => None,
        })
    }
}

/// The style a [`TextNodeRenderable`] passes down to its children.
///
/// It is used when the tree is gathered into chunks. Mirrors upstream's
/// parent-style object `{ fg, bg, attributes, link }`. The default has no
/// colors, no attribute bits and no link, as upstream's default parent
/// style.
///
/// `#[non_exhaustive]`: start from [`TextNodeStyle::default`] and set the
/// rest with the `with_*` methods, so a later field addition is not a
/// breaking change.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextNodeStyle {
    /// The foreground color, or `None` for no color.
    pub fg: Option<Rgba>,
    /// The background color, or `None` for no color.
    pub bg: Option<Rgba>,
    /// The attribute bits.
    pub attributes: TextAttributes,
    /// The link, or `None` for no link.
    pub link: Option<TextChunkLink>,
}

impl TextNodeStyle {
    /// Set the foreground color.
    #[must_use]
    pub fn with_fg(mut self, fg: Rgba) -> Self {
        self.fg = Some(fg);
        self
    }

    /// Set the background color.
    #[must_use]
    pub fn with_bg(mut self, bg: Rgba) -> Self {
        self.bg = Some(bg);
        self
    }

    /// Set the attribute bits.
    #[must_use]
    pub fn with_attributes(mut self, attributes: TextAttributes) -> Self {
        self.attributes = attributes;
        self
    }

    /// Set the link.
    #[must_use]
    pub fn with_link(mut self, link: TextChunkLink) -> Self {
        self.link = Some(link);
        self
    }
}

impl TextNodeRenderable {
    /// This node's style over `parent`: the node's `fg`, `bg` and `link`
    /// when set, else the parent's; the attribute bits of both added
    /// together, so a node cannot clear a parent bit. Mirrors upstream
    /// `mergeStyles`.
    #[must_use]
    pub fn merge_styles(&self, parent: &TextNodeStyle) -> TextNodeStyle {
        TextNodeStyle {
            fg: self.fg.or(parent.fg),
            bg: self.bg.or(parent.bg),
            attributes: self.attributes | parent.attributes,
            link: self.link.clone().or_else(|| parent.link.clone()),
        }
    }

    /// Gather this node and every node below it into chunks, in order, and
    /// mark them all clean. Each string child gives one chunk with the
    /// merged style of its node; a node with no children gives none. The
    /// chunk attributes are always `Some`, also when no bit is set. The
    /// visible flag is not read: an invisible node still gives chunks.
    /// Mirrors upstream `gatherWithInheritedStyle`.
    pub fn gather_with_inherited_style(&mut self, parent: &TextNodeStyle) -> Vec<TextChunk> {
        let chunks = self.gather_chunks(parent);
        self.mark_tree_clean();
        chunks
    }

    /// Gather this node and every node below it into chunks with the
    /// default parent style, and mark them all clean. Upstream `toChunks`
    /// also takes an optional parent style; for that, call
    /// [`TextNodeRenderable::gather_with_inherited_style`].
    pub fn to_chunks(&mut self) -> Vec<TextChunk> {
        self.gather_with_inherited_style(&TextNodeStyle::default())
    }

    /// Mark this node and every descendant clean.
    pub fn mark_clean(&mut self) {
        self.mark_tree_clean();
    }

    /// Gather chunks without mutating dirty flags, used for read-only render
    /// fallback when a caller draws before a lifecycle pass.
    pub(crate) fn gather_chunks_readonly(&self, parent: &TextNodeStyle) -> Vec<TextChunk> {
        self.gather_chunks(parent)
    }

    /// The chunks of this node and every node below it, in order. Walks
    /// the tree depth first with a path of cursors: each entry is a node,
    /// its merged style and the position of its next child. The last entry
    /// is the node being read; it is dropped when its children run out.
    fn gather_chunks(&self, parent: &TextNodeStyle) -> Vec<TextChunk> {
        let mut chunks = Vec::new();
        let mut path: Vec<(&TextNodeRenderable, TextNodeStyle, usize)> =
            vec![(self, self.merge_styles(parent), 0)];
        while let Some((node, style, position)) = path.last_mut() {
            let node: &TextNodeRenderable = node;
            let Some(child) = node.children.get(*position) else {
                path.truncate(path.len().saturating_sub(1));
                continue;
            };
            *position += 1;
            match child {
                TextNodeChild::Text(text) => chunks.push(TextChunk {
                    text: text.clone(),
                    fg: style.fg,
                    bg: style.bg,
                    attributes: Some(style.attributes),
                    link: style.link.clone(),
                }),
                TextNodeChild::Node(child_node) => {
                    let child_style = child_node.merge_styles(style);
                    path.push((child_node.as_ref(), child_style, 0));
                }
            }
        }
        chunks
    }

    /// Mark this node and every node below it clean. Upstream marks each
    /// node clean after its children are gathered (`markClean`).
    fn mark_tree_clean(&mut self) {
        self.dirty = false;
        let mut queue: VecDeque<&mut TextNodeRenderable> = self.child_nodes_mut().collect();
        while let Some(node) = queue.pop_front() {
            node.dirty = false;
            queue.extend(node.child_nodes_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const fn red() -> Rgba {
        Rgba::from_rgb_u8(255, 0, 0)
    }

    const fn blue() -> Rgba {
        Rgba::from_rgb_u8(0, 0, 255)
    }

    const fn green() -> Rgba {
        Rgba::from_rgb_u8(0, 255, 0)
    }

    #[test]
    fn root_text_node_mutation_style_inheritance_and_clean_state() -> TestResult {
        let mut root = RootTextNodeRenderable::for_text_id(
            "title",
            Some(red()),
            Some(blue()),
            TextAttributes::BOLD,
        );
        assert_eq!(root.id(), "title-root");
        assert_eq!(root.fg(), Some(red()));
        assert_eq!(root.bg(), Some(blue()));
        assert_eq!(root.attributes(), TextAttributes::BOLD);
        assert!(!root.is_dirty(), "new root text node must start clean");

        let mut accent = TextNodeRenderable::new(
            TextNodeOptions::default()
                .with_id("accent")
                .with_fg(green())
                .with_attributes(TextAttributes::ITALIC),
        );
        accent.add_text("world");

        assert_eq!(root.add(TextNodeChild::Text("hello ".to_owned())), 0);
        assert_eq!(root.add(TextNodeChild::Node(Box::new(accent))), 1);
        assert!(root.is_dirty(), "adding children must mark root dirty");
        assert_eq!(root.children().len(), 2);

        let mut prefix = TextNodeRenderable::new(TextNodeOptions::default().with_id("prefix"));
        prefix.add_text("bold ");
        assert!(
            root.insert_before(TextNodeChild::Node(Box::new(prefix)), "accent"),
            "insert_before must succeed for an existing direct child ID"
        );
        assert_eq!(root.children().len(), 3);

        let chunks = root.to_chunks();
        assert!(!root.is_dirty(), "to_chunks must mark root and tree clean");
        assert_eq!(chunks.len(), 3);
        let first = chunks.first().ok_or("missing first chunk")?;
        let second = chunks.get(1).ok_or("missing second chunk")?;
        let third = chunks.get(2).ok_or("missing third chunk")?;
        assert_eq!(first.text, "hello ");
        assert_eq!(first.fg, Some(red()));
        assert_eq!(first.bg, Some(blue()));
        assert_eq!(first.attributes, Some(TextAttributes::BOLD));

        assert_eq!(second.text, "bold ");
        assert_eq!(second.fg, Some(red()));
        assert_eq!(second.bg, Some(blue()));
        assert_eq!(second.attributes, Some(TextAttributes::BOLD));

        assert_eq!(third.text, "world");
        assert_eq!(third.fg, Some(green()));
        assert_eq!(third.bg, Some(blue()));
        assert_eq!(
            third.attributes,
            Some(TextAttributes::BOLD | TextAttributes::ITALIC)
        );

        root.set_fg(Some(green()));
        root.set_bg(None);
        root.set_attributes(TextAttributes::UNDERLINE);
        assert!(root.is_dirty(), "style setters must mark root dirty");
        root.mark_clean();
        assert!(!root.is_dirty(), "mark_clean must clear dirty state");

        assert!(
            root.remove("prefix"),
            "remove must return true for an existing direct child ID"
        );
        assert!(root.is_dirty(), "removing a child must mark root dirty");
        assert_eq!(root.children().len(), 2);

        root.clear();
        assert!(
            root.children().is_empty(),
            "clear must drop all children from root"
        );
        assert!(root.is_dirty(), "clear must mark root dirty");
        Ok(())
    }

    #[test]
    fn root_text_node_unknown_id_negative_controls() -> TestResult {
        let mut root =
            RootTextNodeRenderable::for_text_id("neg", None, None, TextAttributes::empty());
        let mut child = TextNodeRenderable::new(TextNodeOptions::default().with_id("keep"));
        child.add_text("stay");
        root.add(TextNodeChild::Node(Box::new(child)));
        root.mark_clean();
        assert!(!root.is_dirty(), "root should be clean after mark_clean");

        assert!(
            !root.insert_before(TextNodeChild::Text("nope".to_owned()), "missing"),
            "insert_before with an unknown anchor ID must return false"
        );
        assert!(
            !root.remove("missing"),
            "remove with an unknown child ID must return false"
        );
        assert!(
            !root.is_dirty(),
            "failed insert_before and remove must leave a clean root clean"
        );
        assert_eq!(root.children().len(), 1);

        // Negative control on TextNodeRenderable::insert_before_id Err path.
        let mut node = TextNodeRenderable::new(TextNodeOptions::default().with_id("p"));
        let anchor = TextNodeRenderable::new(TextNodeOptions::default().with_id("a"));
        node.add_node(anchor);
        node.mark_clean();
        match node.insert_before_id(TextNodeChild::Text("rejected".to_owned()), "ghost") {
            Err(TextNodeChild::Text(returned)) => assert_eq!(returned, "rejected"),
            other => return Err(format!("expected Err(Text(\"rejected\")), got {other:?}").into()),
        }
        assert!(
            !node.is_dirty(),
            "insert_before_id Err path must not dirty a clean node"
        );
        assert_eq!(node.children_count(), 1);

        let inserted = node.insert_before_id(TextNodeChild::Text("before".to_owned()), "a");
        assert!(
            matches!(inserted, Ok(0)),
            "insert_before_id Ok path must insert at anchor index: {inserted:?}"
        );
        assert_eq!(node.children_count(), 2);
        Ok(())
    }
}

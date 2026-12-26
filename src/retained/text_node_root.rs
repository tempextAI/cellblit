//! Root text node owned by [`TextRenderable`](crate::retained::TextRenderable).
//!
//! Mirrors upstream OpenTUI's `RootTextNodeRenderable` (`renderables/TextNode.ts`),
//! wrapping a [`TextNodeRenderable`] to own the child text-node tree and inherit
//! base foreground, background, and attribute styles from its owning text
//! renderable.

use std::ops::{Deref, DerefMut};

use super::{TextNodeChild, TextNodeOptions, TextNodeRenderable, TextNodeStyle};
use crate::color::Rgba;
use crate::style::TextAttributes;
use crate::text::TextChunk;

/// The root text node owned by a [`TextRenderable`](crate::retained::TextRenderable).
///
/// Wraps [`TextNodeRenderable`] and exposes the root-level mutation, style,
/// dirty-tracking, and chunk-gathering methods used by `TextRenderable`.
///
/// Written difference from upstream: Rust omits the cyclic `textParent`
/// back-reference because ownership flows strictly from `TextRenderable` down
/// into its root node and children.
#[derive(Debug)]
pub struct RootTextNodeRenderable {
    inner: TextNodeRenderable,
}

impl RootTextNodeRenderable {
    /// Create a clean root text node with the given options.
    #[must_use]
    pub fn new(options: TextNodeOptions) -> Self {
        Self {
            inner: TextNodeRenderable::new(options),
        }
    }

    /// Create a clean root text node for a text renderable ID and base style.
    ///
    /// Its ID is `<text_id>-root`, matching upstream `TextRenderable`.
    #[must_use]
    pub fn for_text_id(
        text_id: &str,
        fg: Option<Rgba>,
        bg: Option<Rgba>,
        attributes: TextAttributes,
    ) -> Self {
        let mut options = TextNodeOptions::default()
            .with_id(format!("{text_id}-root"))
            .with_attributes(attributes);
        if let Some(fg) = fg {
            options = options.with_fg(fg);
        }
        if let Some(bg) = bg {
            options = options.with_bg(bg);
        }
        Self::new(options)
    }

    /// Borrow the wrapped [`TextNodeRenderable`].
    #[must_use]
    pub fn as_node(&self) -> &TextNodeRenderable {
        &self.inner
    }

    /// Mutably borrow the wrapped [`TextNodeRenderable`].
    pub fn as_node_mut(&mut self) -> &mut TextNodeRenderable {
        &mut self.inner
    }

    /// Unwrap this root node into its inner [`TextNodeRenderable`].
    #[must_use]
    pub fn into_inner(self) -> TextNodeRenderable {
        self.inner
    }

    /// Append a child (plain text or nested node) to the root and mark the
    /// root dirty. Returns the child's index in [`children`](Self::children).
    pub fn add(&mut self, child: TextNodeChild) -> usize {
        self.inner.add_child(child)
    }

    /// Remove and drop the first direct child node with the given ID.
    ///
    /// Returns `true` and marks the root dirty when a direct child matched.
    /// Returns `false` without modifying children or marking the root dirty
    /// when no direct child has `id`.
    pub fn remove(&mut self, id: &str) -> bool {
        self.inner.remove_by_id(id)
    }

    /// Insert `child` before the first direct child node whose ID is
    /// `anchor_id`.
    ///
    /// Returns `true` and marks the root dirty when `anchor_id` matched a
    /// direct child node. Returns `false` without modifying existing children
    /// or marking the root dirty when no direct child has `anchor_id`.
    pub fn insert_before(&mut self, child: TextNodeChild, anchor_id: &str) -> bool {
        self.inner.insert_before_id(child, anchor_id).is_ok()
    }

    /// Drop every child of the root and mark the root dirty.
    pub fn clear(&mut self) {
        self.inner.clear();
    }

    /// The direct children of this root, strings and nodes in order.
    #[must_use]
    pub fn children(&self) -> &[TextNodeChild] {
        self.inner.children()
    }

    /// The root's foreground color, or `None` when unset.
    #[must_use]
    pub fn fg(&self) -> Option<Rgba> {
        self.inner.fg()
    }

    /// Set the root's foreground color and mark the root dirty.
    pub fn set_fg(&mut self, fg: Option<Rgba>) {
        self.inner.set_fg(fg);
    }

    /// The root's background color, or `None` when unset.
    #[must_use]
    pub fn bg(&self) -> Option<Rgba> {
        self.inner.bg()
    }

    /// Set the root's background color and mark the root dirty.
    pub fn set_bg(&mut self, bg: Option<Rgba>) {
        self.inner.set_bg(bg);
    }

    /// The root's attribute bits.
    #[must_use]
    pub fn attributes(&self) -> TextAttributes {
        self.inner.attributes()
    }

    /// Set the root's attribute bits and mark the root dirty.
    pub fn set_attributes(&mut self, attributes: TextAttributes) {
        self.inner.set_attributes(attributes);
    }

    /// Gather this root and every descendant into styled chunks using the
    /// default parent style, and mark the tree clean.
    pub fn to_chunks(&mut self) -> Vec<TextChunk> {
        self.inner.to_chunks()
    }

    /// Gather this root and every descendant into styled chunks using `parent`
    /// as the inherited base style, and mark the tree clean.
    pub fn gather_with_inherited_style(&mut self, parent: &TextNodeStyle) -> Vec<TextChunk> {
        self.inner.gather_with_inherited_style(parent)
    }

    /// Whether this root or any descendant changed since it was last gathered
    /// or marked clean.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.inner.is_dirty()
    }

    /// Mark this root and every descendant clean.
    pub fn mark_clean(&mut self) {
        self.inner.mark_clean();
    }

    /// Gather chunks without mutating dirty flags, used for read-only render
    /// fallback when a caller draws before a lifecycle pass.
    pub(crate) fn gather_chunks_readonly(&self, parent: &TextNodeStyle) -> Vec<TextChunk> {
        self.inner.gather_chunks_readonly(parent)
    }
}

impl Default for RootTextNodeRenderable {
    fn default() -> Self {
        Self::new(TextNodeOptions::default())
    }
}

impl From<TextNodeRenderable> for RootTextNodeRenderable {
    fn from(inner: TextNodeRenderable) -> Self {
        Self { inner }
    }
}

impl Deref for RootTextNodeRenderable {
    type Target = TextNodeRenderable;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for RootTextNodeRenderable {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

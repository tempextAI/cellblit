//! Opt-in per-block children on the retained markdown renderable.
//!
//! Upstream `MarkdownRenderable` (`src/renderables/Markdown.ts` of
//! `anomalyco/opentui`) hosts every top-level block as its own child: a
//! nested markdown renderable for a text block and a `CodeRenderable` for a
//! fenced code block. This crate draws the document flat unless a render-node
//! hook claims a block. With [`MarkdownRenderable::set_block_children`] on and
//! no hook set, every top-level block is hosted as upstream's top-level mode
//! does, through the same default renderables a hook gets from
//! `RenderNodeContext::default_renderable`.
//!
//! A hosted code block is a `CodeRenderable` with its line numbers off, so it
//! draws the rows the flat draw gives it. Known differences from the flat
//! draw: a nested markdown child takes the parent's style, so a non-zero
//! [`MarkdownStyle::margin`] is applied again inside the child; and a hosted
//! child keeps the width it was built at until its block changes. A table is
//! hosted as a `TextTableRenderable`; see `markdown_table_block`.
//!
//! [`MarkdownStyle::margin`]: crate::markdown::MarkdownStyle

use super::{
    DefaultChildFlags, HostedBlock, MarkdownBlockState, MarkdownRenderable, MarkdownToken,
    default_renderable, markdown_blocks, table_block,
};
use crate::retained::{Renderable, RenderableHandle};

impl MarkdownRenderable {
    /// Whether every top-level block is hosted as its own child when no
    /// render-node hook is set. Default false.
    #[must_use]
    pub const fn block_children(&self) -> bool {
        self.block_children
    }

    /// Host every top-level block as its own child, as upstream
    /// `MarkdownRenderable` does in its top-level mode.
    ///
    /// A text block (heading, paragraph, list, quote) becomes a nested
    /// markdown renderable, a fenced code block a `CodeRenderable` and a table
    /// a `TextTableRenderable` built from its cells and the
    /// [`table_options`](Self::table_options). The children draw at the rows
    /// the flat draw gives their blocks, so the drawn rows of text and code
    /// stay the same; a hosted table draws its own rows and the flat draw
    /// reserves its height. A render-node hook, when set, takes over:
    /// it decides which blocks are hosted and this option has no effect until
    /// the hook is removed.
    ///
    /// Across an edit the children stay in block order. A block whose kind
    /// is unchanged keeps its child's handle and position. That child is
    /// rebuilt from the new text, so state set on the old child, such as a
    /// selection, does not carry over. A block whose kind changes gets a new
    /// child at its position.
    ///
    /// The children are built on the next lifecycle pass, so the option takes
    /// effect only when a [`CliRenderer`](crate::retained::CliRenderer)
    /// renders this widget. Marks the renderable dirty only when the value
    /// changes; a change makes the next pass rebuild the hosted blocks.
    pub fn set_block_children(&mut self, on: bool) {
        if self.block_children != on {
            self.block_children = on;
            self.invalidate_look();
            if self.render_node.is_none() {
                self.clear_hosted_blocks();
            }
            self.mark_dirty();
        }
    }

    /// Host every top-level block through the default renderables, paired
    /// with the previous blocks by index as upstream's top-level mode does.
    ///
    /// A block whose kind and raw text are unchanged keeps its child, as the
    /// hook path does. A block whose kind is unchanged but whose text changed
    /// keeps its child's handle and position: upstream updates that child in
    /// place, and a boxed child has no setters here, so a child built from
    /// the new text takes the old child's handle and place. The old child is
    /// dropped without a remove or destroy event. A block whose kind changed
    /// gets a new child at its position, and the old child is destroyed. The
    /// children follow the blocks' order.
    pub(super) fn reconcile_block_children(&mut self, available_width: u32) {
        let hook_changed = match (&self.reconciled_inline_hook, &self.inline_hook) {
            (Some(a), Some(b)) => !a.same_callback(b),
            (None, None) => false,
            _ => true,
        } || self.reconciled_inline_hook_filter != self.inline_hook_filter;
        let key = self.current_reconcile_key(available_width);
        let idle = self.reconcile_is_idle(key);
        if idle
            && self.reconciled_render_node.is_none()
            && self.reconciled_conceal == self.conceal
            && self.reconciled_task_markers == self.task_markers
            && !hook_changed
        {
            return;
        }
        if self.reconciled_render_node.take().is_some()
            || self.reconciled_conceal != self.conceal
            || self.reconciled_task_markers != self.task_markers
            || hook_changed
        {
            // The previous pass hosted the hook's children or older conceal/task-marker/inline-hook flags.
            self.clear_hosted_blocks();
        }
        self.reconciled_conceal = self.conceal;
        self.reconciled_task_markers = self.task_markers.clone();
        self.reconciled_inline_hook = self.inline_hook.clone();
        self.reconciled_inline_hook_filter = self.inline_hook_filter.clone();
        let width = self.content_width(available_width);
        let tokens = markdown_blocks(&self.content, self.top_level(), false);
        let mut previous = std::mem::take(&mut self.blocks).into_iter();
        let mut next = Vec::with_capacity(tokens.len());
        // The position in `children` after the last block's child.
        let mut cursor = 0;

        for (index, token) in tokens.into_iter().enumerate() {
            let old = previous.next();
            let placed = old.as_ref().and_then(|block| {
                let hosted = block.hosted.clone()?;
                let position = self.child_position_from(hosted.handle, cursor)?;
                Some((block, hosted, position))
            });
            let Some((block, hosted, position)) = placed else {
                // No child to pair with: a new block, or one whose child was
                // dropped, as a table option change does.
                let (child, table_cells) = self.build_block_child(index, &token, width);
                let hosted = self.insert_block_child(child, cursor);
                cursor += 1;
                next.push(MarkdownBlockState {
                    token,
                    hosted: Some(hosted),
                    table_cells,
                });
                continue;
            };
            cursor = position + 1;
            if block.token.kind != token.kind {
                self.inline_hook_cache.borrow_mut().clear_scope(index + 1);
                self.destroy_hosted(hosted.handle);
                let (child, table_cells) = self.build_block_child(index, &token, width);
                let hosted = self.insert_block_child(child, position);
                next.push(MarkdownBlockState {
                    token,
                    hosted: Some(hosted),
                    table_cells,
                });
            } else if block.token.raw == token.raw {
                next.push(MarkdownBlockState {
                    token,
                    hosted: Some(hosted),
                    table_cells: block.table_cells.clone(),
                });
            } else {
                self.inline_hook_cache.borrow_mut().clear_scope(index + 1);
                let (mut child, table_cells) = self.build_block_child(index, &token, width);
                child.state_mut().handle = hosted.handle;
                let hosted = HostedBlock {
                    handle: hosted.handle,
                    initially_visible: child.visible(),
                    auto_height: false,
                };
                self.replace_child_at(position, child);
                next.push(MarkdownBlockState {
                    token,
                    hosted: Some(hosted),
                    table_cells,
                });
            }
        }

        for old in previous {
            if let Some(hosted) = old.hosted {
                self.destroy_hosted(hosted.handle);
            }
        }

        self.blocks = next;
        self.layout_hosted_blocks(available_width);
        self.reconciled_key = Some(key);
    }

    /// The default child of the block at `index`, and the cells it was built
    /// from when the block is a table.
    fn build_block_child(
        &self,
        index: usize,
        token: &MarkdownToken,
        width: u32,
    ) -> (Box<dyn Renderable>, Option<table_block::TableData>) {
        let id = format!("{}-block-{index}", self.id());
        let table_cells = table_block::table_cells(token);
        let child = table_cells.as_ref().map_or_else(
            || {
                default_renderable(
                    &id,
                    token,
                    &self.style,
                    DefaultChildFlags {
                        streaming: self.streaming,
                        conceal: self.conceal,
                        math: self.layout.math,
                        line_numbers: false,
                        plain_open_fence: self.plain_at_tail(token),
                        task_markers: self.task_markers.clone(),
                        inline_hook: self.inline_hook.clone(),
                        inline_hook_filter: self.inline_hook_filter.clone(),
                        inline_hook_cache: Some((
                            std::rc::Rc::clone(&self.inline_hook_cache),
                            index + 1,
                        )),
                    },
                    width,
                )
            },
            |table| {
                table_block::table_renderable(
                    &id,
                    table,
                    &self.table_options,
                    width,
                    self.inline_hook.as_ref(),
                    self.inline_hook_filter.as_deref(),
                    &self.style,
                    self.conceal,
                )
            },
        );
        (child, table_cells)
    }

    /// Insert `child` at `position` in the children, or append it when
    /// `position` is past the end.
    fn insert_block_child(&mut self, child: Box<dyn Renderable>, position: usize) -> HostedBlock {
        let hosted = HostedBlock {
            handle: child.handle(),
            initially_visible: child.visible(),
            auto_height: false,
        };
        // A child the widget just built is never destroyed, so `add_at`
        // refuses none; append any it hands back.
        if let Err(child) = self.add_at(child, position) {
            self.add(child);
        }
        hosted
    }

    /// Put `child` in place of the child at `position` and drop the old one
    /// without a remove or destroy event. A child the widget builds has no
    /// children of its own, so only its parent handle needs setting.
    fn replace_child_at(&mut self, position: usize, mut child: Box<dyn Renderable>) {
        child.set_parent_handle(Some(self.handle()));
        if let Some(slot) = self.state_mut().children.get_mut(position) {
            drop(std::mem::replace(slot, child));
        }
        self.mark_dirty();
    }

    /// The position of the direct child whose handle is `handle`, probing
    /// from `hint` first so ordered block-child walks run in O(1) per block.
    fn child_position_from(&self, handle: RenderableHandle, hint: usize) -> Option<usize> {
        let children = self.children();
        if children
            .get(hint)
            .is_some_and(|child| child.handle() == handle)
        {
            return Some(hint);
        }
        children.iter().position(|child| child.handle() == handle)
    }
}

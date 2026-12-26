use super::{
    BlockState, ClaimedBlock, DefaultChildFlags, HostedBlock, MarkdownBlockState,
    MarkdownRenderNode, MarkdownRenderable, MarkdownToken, OptimizedBuffer, ReconcileKey,
    RenderContext, RenderNodeContext, Renderable, RenderableHandle, block_state,
    default_renderable, i32_from_u32, markdown_blocks, nonnegative_margin, stable_boundary,
};

impl MarkdownRenderable {
    /// The rows each hosted block reserves in the flat draw at `width`.
    ///
    /// A hosted node's explicit height wins. A node of automatic height
    /// reserves the rows it reports through
    /// [`Renderable::measured_height`] at the width left after the body
    /// margin; a node that reports nothing reserves the rows its block takes
    /// when drawn flat, so the next block is never drawn under it. A hook's
    /// node that came with no height counts as automatic on every pass,
    /// although [`layout_hosted_blocks`](Self::layout_hosted_blocks) sets its
    /// height to the rows reserved.
    pub(super) fn claimed_blocks(&self, width: u32) -> Vec<ClaimedBlock> {
        let child_width = width.saturating_sub(self.style.margin);
        self.blocks
            .iter()
            .filter_map(|block| {
                let hosted = block.hosted.as_ref()?;
                let child = self.get_renderable_by_handle(hosted.handle)?;
                let explicit = if hosted.auto_height {
                    None
                } else {
                    child.height()
                };
                let height = explicit
                    .or_else(|| child.measured_height(child_width))
                    .unwrap_or_else(|| self.flat_block_height(&block.token.source, width));
                Some(ClaimedBlock {
                    source: block.token.source.clone(),
                    margin_top: nonnegative_margin(child.state().margin_top),
                    height,
                    margin_bottom: nonnegative_margin(child.state().margin_bottom),
                    // With a hook set, every hosted child is the hook's.
                    tracks_margin: self.render_node.is_none(),
                })
            })
            .collect()
    }

    /// The rows the source in `range` takes when drawn flat at `width`.
    pub(super) fn flat_block_height(&self, range: &std::ops::Range<usize>, width: u32) -> u32 {
        let Some(source) = self.content.get(range.clone()) else {
            return 0;
        };
        if width == 0 || source.is_empty() {
            return 0;
        }
        let mut probe = OptimizedBuffer::new(width, 1);
        self.flat_renderer().render_to(&mut probe, 0, 0, source)
    }

    pub(super) fn clear_hosted_blocks(&mut self) {
        let handles: Vec<_> = self
            .blocks
            .iter()
            .filter_map(|block| block.hosted.as_ref().map(|hosted| hosted.handle))
            .collect();
        for handle in handles {
            self.destroy_hosted(handle);
        }
        self.blocks.clear();
        self.reconciled_key = None;
    }

    pub(super) fn destroy_hosted(&mut self, handle: RenderableHandle) {
        if let Some(mut child) = self.detach_handle(handle) {
            child.destroy_recursive();
        }
    }

    pub(super) fn current_reconcile_key(&self, available_width: u32) -> ReconcileKey {
        ReconcileKey {
            content_gen: self.content_gen,
            look_gen: self.look_gen,
            width: self.content_width(available_width),
            height_limit: self.state.height,
            origin_left: self.state.left,
            origin_top: self.state.top,
            width_method: self.effective_width_method(),
        }
    }

    pub(super) fn reconcile_is_idle(&self, key: ReconcileKey) -> bool {
        self.reconciled_key == Some(key)
            && !self.state.dirty
            && self.children().iter().all(|child| !child.state().dirty)
    }

    pub(super) fn reconcile(&mut self, context: &mut RenderContext) {
        let Some(render_node) = self.render_node.clone() else {
            if self.block_children {
                self.reconcile_block_children(context.width());
                return;
            }
            if !self.blocks.is_empty() || self.reconciled_render_node.is_some() {
                self.clear_hosted_blocks();
                self.reconciled_render_node = None;
            }
            return;
        };

        let key = self.current_reconcile_key(context.width());
        if self.reconcile_is_idle(key)
            && self.reconciled_conceal == self.conceal
            && self.reconciled_task_markers == self.task_markers
            && self
                .reconciled_render_node
                .as_ref()
                .is_some_and(|current| current.same_callback(&render_node))
        {
            return;
        }

        let flags_changed = self.reconciled_conceal != self.conceal
            || self.reconciled_task_markers != self.task_markers;
        let hook_changed = flags_changed
            || self
                .reconciled_render_node
                .as_ref()
                .is_none_or(|current| !current.same_callback(&render_node));
        if hook_changed {
            self.clear_hosted_blocks();
        }

        let tokens = markdown_blocks(&self.content, self.top_level(), render_node.is_scoped());
        let mut previous = std::mem::take(&mut self.blocks).into_iter();
        let mut next = Vec::with_capacity(tokens.len());

        for (index, token) in tokens.into_iter().enumerate() {
            let old = previous.next();
            if !hook_changed
                && let Some(old) = old.as_ref()
                && old.token.kind == token.kind
                && old.token.raw == token.raw
            {
                next.push(MarkdownBlockState {
                    token,
                    hosted: old.hosted.clone(),
                    table_cells: None,
                });
                continue;
            }

            if let Some(handle) = old.and_then(|block| block.hosted.map(|hosted| hosted.handle)) {
                self.destroy_hosted(handle);
            }

            let hosted = if render_node.accepts(&token) {
                self.invoke_render_node(&render_node, &token, index, context)
            } else {
                None
            };
            next.push(MarkdownBlockState {
                token,
                hosted,
                table_cells: None,
            });
        }

        for old in previous {
            if let Some(hosted) = old.hosted {
                self.destroy_hosted(hosted.handle);
            }
        }

        self.blocks = next;
        self.reconciled_render_node = Some(render_node);
        self.reconciled_conceal = self.conceal;
        self.reconciled_task_markers = self.task_markers.clone();
        self.layout_hosted_blocks(context.width());
        self.reconciled_key = Some(key);
    }

    pub(super) fn invoke_render_node(
        &mut self,
        render_node: &MarkdownRenderNode,
        token: &MarkdownToken,
        index: usize,
        context: &mut RenderContext,
    ) -> Option<HostedBlock> {
        let block_id = format!("{}-block-{index}", self.id());
        let default_id = block_id.clone();
        let default_token = token.clone();
        let style = self.style.clone();
        let streaming = self.streaming;
        let conceal = self.conceal;
        let math = self.layout.math;
        let plain_open_fence = self.plain_at_tail(token);
        let task_markers = self.task_markers.clone();
        let width = self.content_width(context.width());
        let mut node_context = RenderNodeContext::new(conceal, context, block_id, move || {
            default_renderable(
                &default_id,
                &default_token,
                &style,
                DefaultChildFlags {
                    streaming,
                    conceal,
                    math,
                    line_numbers: true,
                    plain_open_fence,
                    task_markers: task_markers.clone(),
                    inline_hook: None,
                    inline_hook_filter: None,
                    inline_hook_cache: None,
                },
                width,
            )
        })
        .with_renderable_values(self.conceal_code, self.table_options.clone());
        let mut custom = render_node.call(token, &mut node_context)?;
        if node_context.default_handle() == Some(custom.handle()) {
            custom.destroy_recursive();
            return None;
        }
        if custom.state().width.is_none() {
            // The block starts at the body margin and runs to the right edge,
            // as the text around it does.
            let horizontal_margin = nonnegative_margin(custom.state().margin_left)
                .saturating_add(nonnegative_margin(custom.state().margin_right))
                .saturating_add(self.style.margin);
            custom.state_mut().width = Some(width.saturating_sub(horizontal_margin));
        }
        let hosted = HostedBlock {
            handle: custom.handle(),
            initially_visible: custom.visible(),
            auto_height: custom.state().height.is_none(),
        };
        self.add(custom);
        Some(hosted)
    }

    pub(super) fn layout_hosted_blocks(&mut self, available_width: u32) {
        let width = self.content_width(available_width);
        if width == 0 || self.content.is_empty() {
            return;
        }
        let claims = self.claimed_blocks(width);
        if claims.is_empty() {
            return;
        }
        self.ensure_layout(width);
        let rows = self.stream_rows.borrow().claimed_rows.clone();
        let height_limit = self.state.height;
        let origin_left = self.state.left;
        let origin_top = self.state.top;
        let mut block_cursor = 0usize;
        let mut claim_cursor = 0usize;
        for row in rows {
            let hosted_match = self.blocks[block_cursor..]
                .iter()
                .position(|block| block.token.source == row.source)
                .map(|rel| {
                    let idx = block_cursor + rel;
                    block_cursor = idx + 1;
                    &self.blocks[idx]
                })
                .or_else(|| {
                    self.blocks
                        .iter()
                        .find(|block| block.token.source == row.source)
                });
            let Some((handle, initially_visible, auto_height)) = hosted_match.and_then(|block| {
                block
                    .hosted
                    .as_ref()
                    .map(|hosted| (hosted.handle, hosted.initially_visible, hosted.auto_height))
            }) else {
                continue;
            };
            let reserved = claims[claim_cursor..]
                .iter()
                .position(|claim| claim.source == row.source)
                .map(|rel| {
                    let idx = claim_cursor + rel;
                    claim_cursor = idx + 1;
                    claims[idx].height
                })
                .or_else(|| {
                    claims
                        .iter()
                        .find(|claim| claim.source == row.source)
                        .map(|claim| claim.height)
                });
            let Some(child) = self.get_renderable_by_handle_mut(handle) else {
                continue;
            };
            if auto_height && let Some(reserved) = reserved {
                // A node of automatic height may draw to the frame edge; the
                // rows reserved for it are its height.
                child.set_height(Some(reserved));
            }
            let margin_left = child.state().margin_left;
            let new_left = origin_left
                .saturating_add(i32_from_u32(row.column))
                .saturating_add(margin_left);
            let new_top = origin_top.saturating_add(i32_from_u32(row.row));
            let new_visible = initially_visible && height_limit.is_none_or(|limit| row.row < limit);
            child.set_position(new_left, new_top);
            child.set_visible(new_visible);
        }
    }

    /// The byte offset into [`content`](Self::content) up to which no legal
    /// CommonMark continuation can change the parse.
    ///
    /// A streamed document is re-parsed whole on every render (see the
    /// module's "Streaming" section), which is fine for a live tail but
    /// wrong for scrollback: once a block has been copied into an immutable
    /// [`ScrollbackSnapshot`](crate::retained::ScrollbackSnapshot), later
    /// input must not be able to change how it rendered. CommonMark is not
    /// prefix-stable — a setext underline can turn a finished-looking
    /// paragraph into a heading, an unclosed fence swallows everything that
    /// follows, and a lazy continuation line can extend a paragraph — so
    /// "the block looks finished" is not a safe commit test.
    ///
    /// The boundary this method returns is the end of the last block that:
    /// - is closed by a blank line already present in the content, or
    /// - is a fenced code block whose closing fence is already present
    ///   (a fence needs no blank line to close; the closing line settles it
    ///   outright).
    ///
    /// A caller commits a block by rendering `content[..boundary]` through
    /// [`measure`](Self::measure) into a snapshot and keeping the rest live.
    ///
    /// # Link reference definitions
    ///
    /// A `[label]` reference resolves only against definitions that appear
    /// before the boundary. A definition that arrives later does not
    /// retroactively change how an earlier reference rendered — this is the
    /// documented streaming-renderer deviation from a batch CommonMark
    /// parser, not blocking on it, and the boundary is never held back
    /// waiting for a definition that might never show up.
    ///
    /// # Scope
    ///
    /// Plain content inside a blockquote or list, closed by a blank line, is
    /// covered normally — the same blanket blank-line rule that covers
    /// everything else. A fence whose lines all still carry the container's
    /// own marker (every line prefixed with `>`, say) is invisible to this
    /// scanner in a different sense: it never matches as a fence at all, so
    /// it is just more container content, governed by the same blank-line
    /// rule as the rest of the quote.
    ///
    /// A *bare* fence marker line seen while a container is open — one that
    /// has dropped the container's own prefix, the shape a lazy continuation
    /// takes — is the one case genuinely out of scope: nesting a fence in a
    /// container needs container tracking this scanner does not do. The
    /// boundary stops at the last position already proven closed rather than
    /// guess, and stays there for the rest of that call: because the scan
    /// always restarts from byte 0, a later call over longer content hits
    /// the same line first and stops at the same place again, even once a
    /// closing fence and a trailing blank line make everything after it
    /// look obviously safe. This is a deliberate trade of latency for
    /// simplicity — recovering past it correctly would need real container
    /// tracking — not an oversight.
    ///
    /// # Known limits
    ///
    /// The blank-line rule is a blanket approximation, applied the same way
    /// to every block type, and it is not exact for every one. Four cases
    /// where it can under- or over-commit relative to full CommonMark:
    ///
    /// - **Indented code blocks.** A blank line inside one does not
    ///   necessarily end it — more indented content afterward can still
    ///   belong to the same block. This scanner has no notion of "indented
    ///   code block" separate from an ordinary content line, so it can
    ///   commit rows before a real parser would consider them settled.
    /// - **HTML blocks (CommonMark types 1-5).** These end at a specific
    ///   closing pattern (a matching tag, for instance), not simply at a
    ///   blank line; a blank line inside one does not end it either. This
    ///   scanner does not recognize HTML blocks at all, so it applies the
    ///   ordinary blank-line rule to their content the same as any
    ///   paragraph, which can commit them too early.
    /// - **List items with indented continuation lines.** A blank line
    ///   followed by content indented to the item's content column can
    ///   still belong to that item rather than start a new top-level block,
    ///   which changes the continuation's rendered column from what this
    ///   scanner assumes.
    /// - **Lists continued across a blank line (loose lists).** For example,
    ///   `"- a\n- b\n\n"` settles at byte 9; if `"- c\n"` arrives later,
    ///   CommonMark keeps all three items in one loose list, so
    ///   [`MarkdownRenderer::render_from`](crate::markdown::MarkdownRenderer::render_from)
    ///   rounds byte 9 back to the list's start and redraws the earlier items
    ///   unless the caller checks block ends via
    ///   [`parse_markdown_incremental`](crate::retained::parse_markdown_incremental).
    ///
    /// These are accepted, not fixed, to keep the scanner a single
    /// unconditional line scan rather than a second parser. They are named
    /// here, alongside the reference-definition deviation, so a caller knows
    /// exactly where "conservative" stops being a guarantee.
    ///
    /// # Behavior on edge content
    ///
    /// Empty content returns `0`. Content that is entirely blank lines
    /// returns the full length — a blank line is already fully resolved and
    /// nothing appended after it can turn it into something else.
    ///
    /// Conservative by construction: when a rule does not clearly apply,
    /// this returns the smaller offset. Under-commitment costs latency;
    /// over-commitment freezes a wrong parse into immutable scrollback.
    #[must_use]
    pub fn stable_block_boundary(&self) -> usize {
        stable_boundary(&self.content)
    }

    /// The top-level blocks of the current content: upstream `BlockState`.
    #[must_use]
    pub fn block_states(&self) -> Vec<BlockState> {
        let same_hook = matches!((&self.render_node, &self.reconciled_render_node),
            (Some(hook), Some(done)) if hook.same_callback(done));
        let tracking = same_hook || (self.render_node.is_none() && self.block_children);
        let tracked: Vec<_> = (self.blocks.iter().filter(|_| tracking))
            .map(|block| {
                (
                    &block.token,
                    block.hosted.as_ref().map(|hosted| hosted.handle),
                )
            })
            .collect();
        // With a hook set, every hosted child is the hook's.
        let custom = self.render_node.is_some();
        block_state::block_states(&self.content, self.offered_blocks(), &tracked, custom)
    }
}

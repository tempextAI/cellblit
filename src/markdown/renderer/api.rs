use super::{
    ClaimedBlock, ClaimedBlockRow, DEFAULT_MAX_LINK_DESTINATION_BYTES, Event, HashMap, LinkPool,
    MarkdownOptions, MarkdownRenderer, MarkdownStyle, MarkdownTableOptions, OptimizedBuffer,
    Parser, Rgba, Style, TaskMarkers,
};

impl MarkdownRenderer {
    /// Create a renderer with `style` and the default [`MarkdownOptions`].
    #[must_use]
    pub fn new(style: MarkdownStyle) -> Self {
        Self::with_options(style, MarkdownOptions::default())
    }

    /// Create a renderer with `style` and `options`.
    ///
    /// Link destinations are limited to [`DEFAULT_MAX_LINK_DESTINATION_BYTES`],
    /// the code block panel is off, and table options are the defaults.
    #[must_use]
    pub fn with_options(style: MarkdownStyle, options: MarkdownOptions) -> Self {
        let indent = style.margin;
        Self {
            style,
            options,
            link_depth: 0,
            current_style: Style::NONE,
            inline_styles: Vec::new(),
            current_x: 0,
            current_y: 0,
            origin_x: 0,
            right_edge: 80,
            indent,
            list_stack: Vec::new(),
            line_used: false,
            pending_space: false,
            pending_space_style: Style::NONE,
            link_destinations: Vec::new(),
            table: None,
            code: None,
            max_link_destination_bytes: DEFAULT_MAX_LINK_DESTINATION_BYTES,
            code_block_panel: false,
            plain_open_fence: false,
            universal_code_fallback: false,
            table_options: MarkdownTableOptions::default(),
            task_markers: None,
            active_link_urls: Vec::new(),
            prose_capture: None,
            gap_pending: false,
            source_gap_rows: 0,
            source_block_seen: false,
            source_list_depth: 0,
            source_cursor: 0,
            source_gap_fixed: false,
            quote_bars: Vec::new(),
            quote_bar_row: None,
            footnote_numbers: HashMap::new(),
            footnotes: Vec::new(),
            html_block: None,
            html_comment: false,
            html_breaks: 0,
            html_row_ended: false,
            kbd_depth: 0,
            summary: None,
            grow: None,
            block_start_y: None,
            drew_plain_open_fence: false,
            tail_isolated_mode: false,
        }
    }

    /// Set the longest link destination, in bytes, that
    /// [`render_to_with_links`](Self::render_to_with_links) registers.
    ///
    /// The default is [`DEFAULT_MAX_LINK_DESTINATION_BYTES`]. A link whose
    /// destination is longer keeps its link style but gets no link ID.
    #[must_use]
    pub fn with_max_link_destination_bytes(mut self, max_bytes: usize) -> Self {
        self.max_link_destination_bytes = max_bytes;
        self
    }

    /// Draw each code block on a panel of its own background.
    ///
    /// The default is `false`. When on, every row of a code block is filled
    /// from the block's left edge to the right edge with the background of
    /// [`MarkdownStyle::code_block`], blank lines included, and the first
    /// word of a fenced block's info string is drawn dimmed at the right end
    /// of the block's first row when it fits there. The fill does nothing
    /// when that style has no background. Row counts never change.
    #[must_use]
    pub fn with_code_block_panel(mut self, on: bool) -> Self {
        self.code_block_panel = on;
        self
    }

    /// Draw a fenced code block whose closing fence has not arrived without
    /// token colours.
    ///
    /// The default is `false`. When on, a fenced block with no closing fence,
    /// which therefore runs to the end of the text, is drawn as a fence with
    /// no language is drawn: in [`MarkdownStyle::code_block`], with its
    /// tokenizer not run. Its rows and text do not change, and it is
    /// highlighted as usual once its closing fence is in the text. This
    /// suits a reply that streams in, where the open fence at its end would
    /// otherwise be highlighted again on each delta. A fence that its
    /// container closes, such as one in a block quote that ends, is not open.
    #[must_use]
    pub fn with_plain_open_fence(mut self, on: bool) -> Self {
        self.plain_open_fence = on;
        self
    }

    /// Enable or disable universal lexical syntax highlighting (`auto`) for
    /// fenced code blocks whose language tag has no dedicated tokenizer and
    /// is not excluded by [`is_plain_fence_tag`](crate::highlight::is_plain_fence_tag).
    ///
    /// Default: `false` (unrecognized fences draw plainly).
    #[must_use]
    pub fn with_universal_code_fallback(mut self, on: bool) -> Self {
        self.universal_code_fallback = on;
        self
    }

    /// Whether universal lexical fallback highlighting is enabled for fenced
    /// code blocks.
    #[must_use]
    pub const fn universal_code_fallback(&self) -> bool {
        self.universal_code_fallback
    }

    /// Apply Markdown table options to every table drawn.
    ///
    /// Four options change the output: `style`, `borders`, `outer_border` and
    /// `cell_padding_x`. The others are not applied yet. With the defaults
    /// (every field `None`) the output stays as it is without this call.
    ///
    /// Upstream's rule is followed: `borders` defaults to true for the
    /// `Grid` style and false for `Columns`, and `outer_border` defaults to
    /// `borders`. Once any of `style`, `borders` or `outer_border` is set,
    /// `borders` turns the `│` separators and the rules (above and below the
    /// rows, and under the header) on or off together, and `outer_border`
    /// sets [`MarkdownOptions::table_outer_border`]. Without borders the
    /// separator column is blank. `cell_padding_x` replaces
    /// [`MarkdownOptions::table_cell_padding`] with a count of blank columns.
    #[must_use]
    pub fn with_table_options(mut self, options: &MarkdownTableOptions) -> Self {
        self.table_options = options.clone();
        self
    }

    /// Set the task-list box markers drawn as part of concealed task-list item
    /// markers, advancing wrapped continuation lines to align under the item's
    /// first word (upstream OpenTUI PR #2173).
    #[must_use]
    pub fn with_task_markers(mut self, markers: TaskMarkers) -> Self {
        self.task_markers = Some(markers);
        self
    }

    /// Convenience builder that builds a [`TaskMarkers`] and forwards it to
    /// [`with_task_markers`](Self::with_task_markers).
    #[must_use]
    pub fn task_markers(self, unchecked: impl Into<String>, checked: impl Into<String>) -> Self {
        self.with_task_markers(TaskMarkers::new(unchecked, checked))
    }

    /// Draw `markdown` into `buffer` from `origin` (`(x, y)`) while passing
    /// prose and table-cell inline spans through `hook` (upstream PR #2023 /
    /// GH #75). Code blocks are never passed to `hook`.
    pub fn render_to_with_inline_hook(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        hook: &crate::markdown::MarkdownInlineHook,
        filter: Option<&[String]>,
        conceal: bool,
    ) -> u32 {
        let mut rows = Vec::new();
        self.render_to_inner_with_claimed_blocks(
            buffer,
            origin,
            markdown,
            None,
            &[],
            &mut rows,
            Some(super::InlineHookConfig {
                hook,
                filter,
                conceal,
                cache: None,
                scope_id: 0,
            }),
        )
    }

    /// Like [`render_to_with_inline_hook`](Self::render_to_with_inline_hook),
    /// also registering explicit and hook-assigned link destinations in `links`.
    pub fn render_to_with_links_and_inline_hook(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        links: &mut LinkPool,
        hook: &crate::markdown::MarkdownInlineHook,
        filter: Option<&[String]>,
    ) -> u32 {
        let mut rows = Vec::new();
        self.render_to_inner_with_claimed_blocks(
            buffer,
            origin,
            markdown,
            Some(links),
            &[],
            &mut rows,
            Some(super::InlineHookConfig {
                hook,
                filter,
                conceal: false,
                cache: None,
                scope_id: 0,
            }),
        )
    }

    /// Draw `markdown` into `buffer` from row `y`, with
    /// [`MarkdownStyle::margin`] measured from column `x`.
    ///
    /// Text wraps at the right edge of `buffer`; a code block line is cut off
    /// there unless [`MarkdownOptions::wrap_code_blocks`] is set. Nothing is
    /// drawn below the last row of `buffer`, and cells the document does not
    /// draw keep their contents. Returns the buffer row below the last row
    /// the document takes, which can be past the bottom of `buffer`.
    pub fn render_to(
        &mut self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        markdown: &str,
    ) -> u32 {
        self.render_to_inner(buffer, x, y, markdown, None)
    }

    /// Render while reserving rows for retained children that replace source
    /// blocks. Unclaimed events follow the ordinary flat path unchanged.
    pub(crate) fn render_to_with_claimed_blocks(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        claimed: &[ClaimedBlock],
        rows: &mut Vec<ClaimedBlockRow>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) -> u32 {
        self.render_to_inner_with_claimed_blocks(
            buffer,
            origin,
            markdown,
            None,
            claimed,
            rows,
            inline_hook,
        )
    }

    /// [`render_to`](Self::render_to), registering each link's destination in
    /// `links`.
    ///
    /// Every cell painted from a link's label carries the link ID of its
    /// destination: labels that wrap across rows, labels inside GFM table
    /// cells, and inline code inside a label. Explicit links, `<...>`
    /// autolinks, and (with [`MarkdownOptions::gfm_autolinks`]) bare URLs,
    /// `www.` links, and email addresses are registered; an email address is
    /// registered as `mailto:` plus the address and a `www.` link as `http://`
    /// plus the text. Nothing else changes: the cells equal those
    /// [`render_to`](Self::render_to) paints apart from the link ID.
    ///
    /// The pool is filled through its lookup-or-allocate path, so a
    /// destination that is already in the pool keeps its ID and a document
    /// without links allocates nothing. An empty destination, one longer than
    /// the limit set by
    /// [`with_max_link_destination_bytes`](Self::with_max_link_destination_bytes),
    /// a destination rejected by the pool's [`LinkPolicy`](crate::LinkPolicy),
    /// or one that exceeds pool or cell ID capacity gets no link ID. The pool
    /// also applies its current policy when looking up registered links.
    pub fn render_to_with_links(
        &mut self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        markdown: &str,
        links: &mut LinkPool,
    ) -> u32 {
        self.render_to_inner(buffer, x, y, markdown, Some(links))
    }

    /// Draw, from row `y`, the rows that the whole render of `markdown`
    /// draws after the rows of the text before `from_byte`, with
    /// [`MarkdownStyle::margin`] measured from column `x`.
    ///
    /// `from_byte` is first rounded down to the end of the last top-level
    /// block of `markdown` that ends at or before it, or to 0 when no block
    /// does; call that offset `b`. A value from
    /// [`markdown_stable_boundary`](crate::retained::markdown_stable_boundary),
    /// or a [`ParsedToken::end`](crate::retained::ParsedToken::end) from
    /// [`parse_markdown_incremental`](crate::retained::parse_markdown_incremental),
    /// can be passed as is. This draws the gap before the next block and
    /// every later block, and returns the buffer row below its last row.
    ///
    /// So a streaming client can keep the rows it drew: when
    /// [`render_to`](Self::render_to) of `markdown[..b]` from row 0
    /// returns `r`, this call from row `r` draws the rest, and the two draws
    /// together equal `render_to` of `markdown` from row 0, cell for cell,
    /// with the same returned row. Link reference definitions before `b`
    /// resolve in the rows after it, as in the whole render.
    ///
    /// The text before `b` is parsed but not laid out, except the last block
    /// before `b`, which is laid out without drawing so that the gap after
    /// it is right. Drawing follows the rules of [`render_to`](Self::render_to):
    /// cells the rows do not draw keep their contents.
    ///
    /// # Limits
    ///
    /// The rows can differ from the whole render where something after `b`
    /// changes the text before it:
    /// - a link reference or footnote defined at or after `b` and used
    ///   before it, the limit that
    ///   [`MarkdownRenderable::stable_block_boundary`](crate::retained::MarkdownRenderable::stable_block_boundary)
    ///   also states.
    ///
    /// With [`MarkdownOptions::footnotes`], labels appearing before `b` are
    /// numbered and prior definitions are marked before the tail draws, so
    /// tail footnote numbers and duplicate-definition rules match the whole
    /// render. With [`MarkdownOptions::html_subset`], a contiguous run of HTML
    /// blocks immediately before `b` is laid out without drawing so an open
    /// `<summary>` wait and spacing carry into the tail.
    pub fn render_from(
        &mut self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        markdown: &str,
        from_byte: usize,
    ) -> u32 {
        self.render_from_inner(buffer, (x, y), markdown, from_byte, None)
    }

    /// Return the end byte offset of the last top-level block of `markdown`
    /// that ends at or before `offset` under this renderer's
    /// [`MarkdownOptions`], or `0` when no top-level block does.
    ///
    /// This is the exact boundary [`render_from`](Self::render_from) and
    /// [`render_fitted`](Self::render_fitted) round `offset` down to, so a
    /// streaming client can check whether its kept offset is still a
    /// top-level block end before appending tail rows.
    #[must_use]
    pub fn block_end_at_or_before(&self, markdown: &str, offset: usize) -> usize {
        if offset == 0 || markdown.is_empty() {
            return 0;
        }
        let mut depth = 0usize;
        let mut rounded = 0usize;
        for (event, source) in Parser::new_ext(markdown, self.parser_options()).into_offset_iter() {
            if depth == 0 {
                if source.end <= offset {
                    rounded = source.end;
                } else {
                    break;
                }
            }
            match event {
                Event::Start(_) => depth = depth.saturating_add(1),
                Event::End(_) => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        rounded
    }

    /// [`render_from`](Self::render_from), registering each drawn link's
    /// destination in `links` as [`render_to_with_links`](Self::render_to_with_links)
    /// does.
    ///
    /// Only the rows this call draws register destinations. With the pool
    /// that drew the text before the offset, every link ID equals the one
    /// the whole render gives into a fresh pool, and the pool holds the same
    /// destinations in the same order.
    pub fn render_from_with_links(
        &mut self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        markdown: &str,
        from_byte: usize,
        links: &mut LinkPool,
    ) -> u32 {
        self.render_from_inner(buffer, (x, y), markdown, from_byte, Some(links))
    }

    /// Draw the rows of [`render_from`](Self::render_from) from row 0 into
    /// a new buffer `width` columns wide and exactly as tall as those rows.
    ///
    /// The buffer is cleared to `background` before drawing. With
    /// `from_byte` 0 it holds the whole document, and its cells equal the
    /// two-pass method: measure with a one-row buffer, create a buffer of
    /// that height, clear it to `background` and draw with
    /// [`render_to`](Self::render_to). The document is laid out once; the
    /// buffer gains rows as the layout passes its bottom.
    ///
    /// Returns `None` when there are no rows: for empty text, at width 0, or
    /// when nothing follows the offset. The width and height are bounded as
    /// in [`OptimizedBuffer::new`]; rows past the bound are not drawn.
    #[must_use]
    pub fn render_fitted(
        &mut self,
        width: u32,
        background: Rgba,
        markdown: &str,
        from_byte: usize,
    ) -> Option<OptimizedBuffer> {
        self.render_fitted_inner(width, background, markdown, from_byte, u32::MAX, None)
            .0
    }

    /// [`render_fitted`](Self::render_fitted), registering each drawn
    /// link's destination in `links` as
    /// [`render_from_with_links`](Self::render_from_with_links) does.
    #[must_use]
    pub fn render_fitted_with_links(
        &mut self,
        width: u32,
        background: Rgba,
        markdown: &str,
        from_byte: usize,
        links: &mut LinkPool,
    ) -> Option<OptimizedBuffer> {
        self.render_fitted_inner(
            width,
            background,
            markdown,
            from_byte,
            u32::MAX,
            Some(links),
        )
        .0
    }

    /// Draw the rows of [`render_from`](Self::render_from) from row 0 into
    /// a new buffer `width` columns wide, capping buffer growth at `max_rows`,
    /// and return `(buffer, full_rows)`.
    ///
    /// The document is laid out once: the returned buffer holds
    /// `full_rows.min(max_rows)` rows (matching the top rows of
    /// [`render_fitted`](Self::render_fitted)) while `full_rows` reports the
    /// complete laid-out height even when it exceeds `max_rows`. Returns
    /// `(None, full_rows)` when `max_rows` is 0, and `(None, 0)` when there
    /// are no rows (empty text, width 0, or nothing after `from_byte`).
    #[must_use]
    pub fn render_fitted_bounded(
        &mut self,
        width: u32,
        background: Rgba,
        markdown: &str,
        from_byte: usize,
        max_rows: u32,
    ) -> (Option<OptimizedBuffer>, u32) {
        self.render_fitted_inner(width, background, markdown, from_byte, max_rows, None)
    }

    /// [`render_fitted_bounded`](Self::render_fitted_bounded), registering each
    /// link destination in `links` as
    /// [`render_from_with_links`](Self::render_from_with_links) does.
    #[must_use]
    pub fn render_fitted_with_links_bounded(
        &mut self,
        width: u32,
        background: Rgba,
        markdown: &str,
        from_byte: usize,
        max_rows: u32,
        links: &mut LinkPool,
    ) -> (Option<OptimizedBuffer>, u32) {
        self.render_fitted_inner(
            width,
            background,
            markdown,
            from_byte,
            max_rows,
            Some(links),
        )
    }
}

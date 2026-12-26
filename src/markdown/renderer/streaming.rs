use super::{
    ClaimedBlock, ClaimedBlockRow, CodeBlockKind, Event, FootnoteLabel, Grow, LinkPool,
    MarkdownRenderer, OptimizedBuffer, Options, Parser, Range, Rgba, StreamBoundaryState,
    StreamTailReport, Style, Summary, Tag, UniCase, blank_line_after, ends_summary_wait,
    is_inline_tag, is_inline_tag_end,
};

impl MarkdownRenderer {
    /// Draw `markdown` from row 0 into `buffer` at `width` columns, with
    /// rows added as they are drawn up to `max_rows`, and return the row
    /// below the last row, as [`render_to_with_claimed_blocks`](Self::render_to_with_claimed_blocks)
    /// returns it.
    ///
    /// `buffer` keeps its storage: it is cleared to `background` and only
    /// reallocated when its width differs. Its height afterwards is not the
    /// row count: rows are added only where something is drawn, and rows
    /// past the document stay in it, cleared.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_grown_with_claimed_blocks(
        &mut self,
        buffer: &mut OptimizedBuffer,
        width: u32,
        background: Rgba,
        markdown: &str,
        claimed: &[ClaimedBlock],
        max_rows: u32,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) -> u32 {
        let mut claimed_rows = Vec::new();
        let mut block_rows = Vec::new();
        self.render_grown_with_claimed_blocks_and_rows(
            buffer,
            width,
            background,
            markdown,
            claimed,
            max_rows,
            None,
            inline_hook,
            &mut claimed_rows,
            &mut block_rows,
        )
    }

    /// Like [`render_grown_with_claimed_blocks`](Self::render_grown_with_claimed_blocks),
    /// also returning claimed-block row assignments and per-top-level-block row ranges.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_grown_with_claimed_blocks_and_rows(
        &mut self,
        buffer: &mut OptimizedBuffer,
        width: u32,
        background: Rgba,
        markdown: &str,
        claimed: &[ClaimedBlock],
        max_rows: u32,
        links: Option<&mut LinkPool>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
        claimed_rows: &mut Vec<ClaimedBlockRow>,
        block_rows: &mut Vec<Range<u32>>,
    ) -> u32 {
        if buffer.width() != width {
            buffer.resize(width, 1);
        }
        buffer.truncate_rows(1);
        buffer.clear(background);
        self.grow = Some(Grow {
            background,
            max_rows,
        });
        let end = self.render_to_inner_with_claimed_blocks_and_rows(
            buffer,
            (0, 0),
            markdown,
            links,
            claimed,
            claimed_rows,
            Some(block_rows),
            inline_hook,
        );
        self.grow = None;
        end
    }

    /// Draw the tail of `markdown` from `from_byte` starting at `start_row` into
    /// `buffer` (preserving rows `0..start_row`), growing up to `max_rows`.
    ///
    /// When `prev_state` indicates an isolated boundary and neither prefix nor
    /// tail introduces reference or footnote definitions, parses only
    /// `&markdown[from_byte..]` in O(tail) time instead of reparsing from byte 0.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_stream_tail_with_state(
        &mut self,
        buffer: &mut OptimizedBuffer,
        width: u32,
        background: Rgba,
        markdown: &str,
        from_byte: usize,
        start_row: u32,
        scanner_boundary: usize,
        max_rows: u32,
        prev_state: Option<StreamBoundaryState>,
        mut links: Option<&mut LinkPool>,
    ) -> StreamTailReport {
        if buffer.width() != width {
            buffer.resize(width, 1);
        }
        if start_row == 0 {
            buffer.truncate_rows(1);
            buffer.clear(background);
        } else {
            let keep = start_row.min(max_rows);
            if keep > 0 {
                buffer.grow_rows(keep, background);
                buffer.truncate_rows(keep);
            } else {
                buffer.truncate_rows(1);
                buffer.clear(background);
            }
        }
        self.grow = Some(Grow {
            background,
            max_rows,
        });
        let report = if let Some(state) = prev_state
            && let Some(fast) = self.try_render_stream_tail_isolated(
                buffer,
                (0, start_row),
                markdown,
                from_byte,
                scanner_boundary,
                state,
                links.as_deref_mut(),
            ) {
            fast
        } else {
            self.render_stream_tail_inner(
                buffer,
                (0, start_row),
                markdown,
                from_byte,
                scanner_boundary,
                links,
                true,
            )
        };
        self.grow = None;
        report
    }

    #[allow(clippy::too_many_arguments)]
    fn try_render_stream_tail_isolated(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        from_byte: usize,
        scanner_boundary: usize,
        prev_state: StreamBoundaryState,
        mut links: Option<&mut LinkPool>,
    ) -> Option<StreamTailReport> {
        if from_byte == 0
            || !prev_state.tail_isolated
            || self.options.html_subset
            || self.options.footnotes
            || !markdown.is_char_boundary(from_byte)
            || markdown
                .as_bytes()
                .get(from_byte - 1)
                .is_none_or(|&b| b != b'\n')
        {
            return None;
        }
        let tail = &markdown[from_byte..];
        if tail.contains("]:") {
            return None;
        }
        let parser = Parser::new_ext(tail, self.parser_options());
        if parser.reference_definitions().iter().next().is_some() {
            return None;
        }

        self.begin(buffer, origin);
        self.gap_pending = prev_state.gap_pending;
        self.source_gap_rows = prev_state.source_gap_rows;
        self.source_block_seen = prev_state.source_block_seen;
        self.source_cursor = 0;
        self.source_gap_fixed = prev_state.source_gap_fixed;
        self.quote_bar_row = prev_state.quote_bar_row;
        self.tail_isolated_mode = true;

        let tail_scanner = scanner_boundary.saturating_sub(from_byte);
        let mut depth = 0usize;
        let mut settled = from_byte;
        let mut settled_row = origin.1;
        let mut settled_block_count = 0usize;
        let mut settled_state = Some(prev_state);
        let mut top_block_range = 0..0;
        let mut top_block_isolation = TopBlockIsolation::None;
        let mut block_rows = Vec::new();

        for (event, source) in parser.into_offset_iter() {
            let was_top = depth == 0;
            if was_top {
                self.block_start_y = None;
                self.drew_plain_open_fence = false;
                top_block_range = source.clone();
                top_block_isolation = classify_top_block(&event);
            }
            let is_top_leaf = was_top && matches!(event, Event::Rule | Event::Html(_));
            match event {
                Event::Start(_) => depth = depth.saturating_add(1),
                Event::End(_) => depth = depth.saturating_sub(1),
                _ => {}
            }
            self.before_event(&event);
            self.dispatch(buffer, tail, event, &source, links.as_deref_mut(), None);
            let closes_top = (was_top && is_top_leaf) || (!was_top && depth == 0);
            if closes_top {
                let end_y = self.current_y;
                let start_y = self.block_start_y.take().unwrap_or(end_y);
                block_rows.push(start_y..end_y.max(start_y));
                if top_block_range.end <= tail_scanner && !self.drew_plain_open_fence {
                    settled = from_byte + top_block_range.end;
                    settled_row = self.current_y;
                    settled_block_count = block_rows.len();
                    settled_state = Some(self.capture_boundary_state(
                        tail,
                        &top_block_range,
                        top_block_isolation,
                        from_byte,
                    ));
                }
            }
        }
        self.tail_isolated_mode = false;
        Some(StreamTailReport {
            start: from_byte,
            settled,
            settled_row,
            settled_block_count,
            settled_state,
            rows: self.current_y,
            last_def_end: 0,
            defs_fingerprint: EMPTY_DEFS_FINGERPRINT,
            block_rows,
        })
    }

    fn capture_boundary_state(
        &self,
        source_text: &str,
        block_range: &Range<usize>,
        isolation: TopBlockIsolation,
        base_offset: usize,
    ) -> StreamBoundaryState {
        let block_isolated = match isolation {
            TopBlockIsolation::None => false,
            TopBlockIsolation::SelfTerminating => source_text
                .get(..block_range.end)
                .is_some_and(|prefix| prefix.ends_with('\n')),
            TopBlockIsolation::BlankLineTerminated => {
                source_text
                    .get(..block_range.end)
                    .is_some_and(|prefix| prefix.ends_with('\n'))
                    && blank_line_after(source_text, block_range)
            }
        };
        let cursor_aligned =
            !self.options.upstream_block_layout || self.source_cursor == block_range.end;
        let tail_isolated = block_isolated
            && cursor_aligned
            && !self.options.html_subset
            && !self.options.footnotes;
        StreamBoundaryState {
            gap_pending: self.gap_pending,
            source_gap_rows: self.source_gap_rows,
            source_block_seen: self.source_block_seen,
            source_cursor: base_offset.saturating_add(self.source_cursor),
            source_gap_fixed: self.source_gap_fixed,
            quote_bar_row: self.quote_bar_row,
            tail_isolated,
        }
    }

    pub(super) fn render_fitted_inner(
        &mut self,
        width: u32,
        background: Rgba,
        markdown: &str,
        from_byte: usize,
        max_rows: u32,
        links: Option<&mut LinkPool>,
    ) -> (Option<OptimizedBuffer>, u32) {
        if width == 0 {
            return (None, 0);
        }
        let mut buffer = OptimizedBuffer::new(width, 1);
        buffer.clear(background);
        self.grow = Some(Grow {
            background,
            max_rows,
        });
        let rows = self.render_from_inner(&mut buffer, (0, 0), markdown, from_byte, links);
        self.grow = None;
        if rows == 0 {
            return (None, 0);
        }
        let target_rows = rows.min(max_rows);
        if target_rows == 0 {
            return (None, rows);
        }
        // Rows are added only where something is drawn, so blank rows at the
        // end, such as the one after a table, are added here up to `max_rows`.
        buffer.grow_rows(target_rows, background);
        buffer.truncate_rows(target_rows);
        buffer.shrink_to_fit();
        (Some(buffer), rows)
    }

    pub(super) fn render_from_inner(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        from_byte: usize,
        links: Option<&mut LinkPool>,
    ) -> u32 {
        self.render_stream_tail_inner(buffer, origin, markdown, from_byte, 0, links, false)
            .rows
    }

    /// Record footnote labels and definitions from an event in a skipped prefix
    /// block (D3) so tail footnote numbers and duplicate-definition checks match
    /// the whole render.
    fn record_hidden_footnote(&mut self, event: &Event<'_>) {
        if !self.options.footnotes {
            return;
        }
        match event {
            Event::FootnoteReference(label) => {
                self.footnote_number(label);
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let next = self.footnote_numbers.len().saturating_add(1);
                let entry = self
                    .footnote_numbers
                    .entry(UniCase::new(label.to_string()))
                    .or_insert(FootnoteLabel {
                        number: next,
                        defined: false,
                    });
                entry.defined = true;
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stream_tail_inner(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        from_byte: usize,
        scanner_boundary: usize,
        mut links: Option<&mut LinkPool>,
        record_blocks: bool,
    ) -> StreamTailReport {
        self.begin(buffer, origin);
        let parser = Parser::new_ext(markdown, self.parser_options());
        let (mut last_def_end, mut defs_fingerprint) =
            fingerprint_ref_defs(parser.reference_definitions());
        // The events of the latest top-level block (plus any contiguous trailing
        // HTML blocks or summary-carrying blocks when `html_subset` is on, D4)
        // that end at or before `from_byte`, held until the next block draws.
        let mut held: Vec<(Event<'_>, Range<usize>)> = Vec::new();
        let mut held_has_summary_candidate = false;
        let mut depth = 0usize;
        let mut drawing = false;
        let mut start = 0usize;
        let mut settled = 0usize;
        let mut settled_row = origin.1;
        let mut settled_block_count = 0usize;
        let mut settled_state = None;
        let mut top_block_range = 0..0;
        let mut top_block_isolation = TopBlockIsolation::None;
        let mut block_rows = Vec::new();

        for (event, source) in parser.into_offset_iter() {
            if let Event::Start(Tag::FootnoteDefinition(label)) = &event {
                last_def_end = last_def_end.max(source.end);
                defs_fingerprint = fnv_fold_footnote_def(defs_fingerprint, label, &source);
            }
            if !drawing {
                // The first event of a top-level block spans the whole block.
                if depth == 0 {
                    if source.end <= from_byte {
                        start = source.end;
                        if source.end <= scanner_boundary {
                            settled = source.end;
                        }
                        let keep_in_held = self.options.html_subset
                            && (matches!(event, Event::Start(Tag::HtmlBlock))
                                || (held_has_summary_candidate && !ends_summary_wait(&event)));
                        if !keep_in_held {
                            for (ev, _) in &held {
                                self.record_hidden_footnote(ev);
                            }
                            held.clear();
                            held_has_summary_candidate = false;
                        }
                    } else {
                        self.lay_out_hidden(
                            buffer.width(),
                            markdown,
                            std::mem::take(&mut held),
                            origin.1,
                        );
                        drawing = true;
                    }
                }
                if !drawing {
                    if self.options.html_subset {
                        if matches!(&event, Event::Text(t) if t.chars().any(|c| !c.is_whitespace()))
                            || matches!(
                                &event,
                                Event::Code(_)
                                    | Event::InlineMath(_)
                                    | Event::DisplayMath(_)
                                    | Event::FootnoteReference(_)
                            )
                        {
                            held_has_summary_candidate = false;
                        } else if matches!(
                            &event,
                            Event::Html(s) | Event::InlineHtml(s) if contains_summary_word(s)
                        ) {
                            held_has_summary_candidate = true;
                        }
                    }
                    match event {
                        Event::Start(_) => depth = depth.saturating_add(1),
                        Event::End(_) => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    held.push((event, source));
                    continue;
                }
            }
            let was_top = depth == 0;
            if was_top {
                self.block_start_y = None;
                self.drew_plain_open_fence = false;
                top_block_range = source.clone();
                top_block_isolation = classify_top_block(&event);
            }
            let is_top_leaf = was_top && matches!(event, Event::Rule | Event::Html(_));
            match event {
                Event::Start(_) => depth = depth.saturating_add(1),
                Event::End(_) => depth = depth.saturating_sub(1),
                _ => {}
            }
            self.before_event(&event);
            self.dispatch(buffer, markdown, event, &source, links.as_deref_mut(), None);
            let closes_top = (was_top && is_top_leaf) || (!was_top && depth == 0);
            if closes_top {
                if record_blocks {
                    let end_y = self.current_y;
                    let start_y = self.block_start_y.take().unwrap_or(end_y);
                    block_rows.push(start_y..end_y.max(start_y));
                }
                if top_block_range.end <= scanner_boundary && !self.drew_plain_open_fence {
                    settled = top_block_range.end;
                    settled_row = self.current_y;
                    settled_block_count = block_rows.len();
                    settled_state = Some(self.capture_boundary_state(
                        markdown,
                        &top_block_range,
                        top_block_isolation,
                        0,
                    ));
                }
            }
        }
        StreamTailReport {
            start,
            settled,
            settled_row,
            settled_block_count,
            settled_state,
            rows: self.current_y,
            last_def_end,
            defs_fingerprint,
            block_rows,
        }
    }

    /// Lay out `events`, one top-level block, without drawing it, then move
    /// the layout so that the row after the block is row `y`.
    ///
    /// The block is laid out as the first block of a render, against a
    /// one-row buffer of the same width: layout depends on the width alone.
    /// What the block leaves for the next one (the gap before it, the source
    /// position) is what the whole render has after the same block.
    pub(super) fn lay_out_hidden(
        &mut self,
        width: u32,
        markdown: &str,
        events: Vec<(Event<'_>, Range<usize>)>,
        y: u32,
    ) {
        if events.is_empty() {
            return;
        }
        let grow = self.grow.take();
        let mut hidden = OptimizedBuffer::new(width, 1);
        self.current_y = 0;
        for (event, source) in events {
            self.before_event(&event);
            self.dispatch(&mut hidden, markdown, event, &source, None, None);
        }
        self.grow = grow;
        let rows = self.current_y;
        // A row the block drew quote bars on keeps its distance above `y`.
        self.quote_bar_row = self
            .quote_bar_row
            .and_then(|row| y.checked_sub(rows.saturating_sub(row)));
        self.current_y = y;
    }

    pub(super) fn render_to_inner(
        &mut self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        markdown: &str,
        links: Option<&mut LinkPool>,
    ) -> u32 {
        let mut rows = Vec::new();
        self.render_to_inner_with_claimed_blocks(
            buffer,
            (x, y),
            markdown,
            links,
            &[],
            &mut rows,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_to_inner_with_claimed_blocks(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        links: Option<&mut LinkPool>,
        claimed: &[ClaimedBlock],
        rows: &mut Vec<ClaimedBlockRow>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) -> u32 {
        self.render_to_inner_with_claimed_blocks_and_rows(
            buffer,
            origin,
            markdown,
            links,
            claimed,
            rows,
            None,
            inline_hook,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_to_inner_with_claimed_blocks_and_rows(
        &mut self,
        buffer: &mut OptimizedBuffer,
        origin: (u32, u32),
        markdown: &str,
        mut links: Option<&mut LinkPool>,
        claimed: &[ClaimedBlock],
        rows: &mut Vec<ClaimedBlockRow>,
        mut block_rows: Option<&mut Vec<Range<u32>>>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) -> u32 {
        self.begin(buffer, origin);
        let parser = Parser::new_ext(markdown, self.parser_options()).into_offset_iter();
        let mut claimed_index = 0usize;
        let mut skipping: Option<Range<usize>> = None;
        let mut depth = 0usize;
        rows.clear();
        if let Some(br) = block_rows.as_mut() {
            br.clear();
        }

        for (event, source) in parser {
            // Skip every event that starts inside the claimed block. The last
            // row of a table ends where the table ends, so a test on the end
            // offset would stop the skip before that row's cells.
            if let Some(range) = skipping.as_ref() {
                if source.start < range.end {
                    continue;
                }
                skipping = None;
            }

            self.before_event(&event);

            while claimed
                .get(claimed_index)
                .is_some_and(|block| block.source.end <= source.start)
            {
                claimed_index = claimed_index.saturating_add(1);
            }

            if let Some(block) = claimed.get(claimed_index)
                && source.start >= block.source.start
                && source.start < block.source.end
            {
                // The flat path records the source blank rows before a block
                // as it opens it; a claimed block needs the same rows.
                if let Event::Start(tag) = &event {
                    self.record_source_gap(markdown, source.start, tag);
                }
                self.open_claimed_block(buffer, &event);
                self.current_y = self.current_y.saturating_add(block.margin_top);
                let block_start = self.current_y;
                rows.push(ClaimedBlockRow {
                    source: block.source.clone(),
                    row: block_start,
                    column: self.left().saturating_sub(self.origin_x),
                });
                self.current_y = self
                    .current_y
                    .saturating_add(block.height)
                    .saturating_add(block.margin_bottom);
                self.current_x = self.indent;
                self.line_used = false;
                self.close_claimed_block(markdown, block, &event);
                if let Some(br) = block_rows.as_mut() {
                    let block_end = self.current_y.max(block_start);
                    br.push(block_start..block_end);
                }
                skipping = Some(block.source.clone());
                claimed_index = claimed_index.saturating_add(1);
                continue;
            }

            let was_top = depth == 0;
            if was_top {
                self.block_start_y = None;
            }
            let is_top_leaf = was_top && matches!(event, Event::Rule | Event::Html(_));
            match event {
                Event::Start(_) => depth = depth.saturating_add(1),
                Event::End(_) => depth = depth.saturating_sub(1),
                _ => {}
            }

            self.dispatch(
                buffer,
                markdown,
                event,
                &source,
                links.as_deref_mut(),
                inline_hook,
            );

            if let Some(br) = block_rows.as_mut()
                && ((was_top && is_top_leaf) || (!was_top && depth == 0))
            {
                let end_y = self.current_y;
                let start_y = self.block_start_y.take().unwrap_or(end_y);
                br.push(start_y..end_y.max(start_y));
            }
        }

        self.current_y
    }

    /// Reset the layout state that a previous render left, and start at
    /// `origin` with the right edge at the edge of `buffer`.
    pub(super) fn begin(&mut self, buffer: &OptimizedBuffer, origin: (u32, u32)) {
        let (x, y) = origin;
        self.origin_x = x;
        self.current_y = y;
        self.right_edge = buffer.width();
        // A renderer may be reused across renders (a document that grows as it
        // streams in); leftover state would corrupt the next render.
        self.table = None;
        self.code = None;
        self.list_stack.clear();
        self.inline_styles.clear();
        self.pending_space = false;
        self.pending_space_style = Style::NONE;
        self.link_destinations.clear();
        self.active_link_urls.clear();
        self.prose_capture = None;
        self.indent = self.left();
        self.current_x = self.indent;
        self.line_used = false;
        self.current_style = Style::NONE;
        self.link_depth = 0;
        self.gap_pending = false;
        self.source_gap_rows = 0;
        self.source_block_seen = false;
        self.source_list_depth = 0;
        self.source_cursor = 0;
        self.source_gap_fixed = false;
        self.quote_bars.clear();
        self.quote_bar_row = None;
        self.footnote_numbers.clear();
        self.footnotes.clear();
        self.html_block = None;
        self.html_comment = false;
        self.html_breaks = 0;
        self.html_row_ended = false;
        self.kbd_depth = 0;
        self.summary = None;
        self.block_start_y = None;
        self.drew_plain_open_fence = false;
        self.tail_isolated_mode = false;
    }

    /// The parser options for this renderer's [`MarkdownOptions`].
    pub(super) fn parser_options(&self) -> Options {
        // The GFM base set is always on, matching upstream `marked` with
        // `gfm: true`; the rest are opt-in extensions.
        let mut options = Options::empty();
        options.insert(Options::ENABLE_STRIKETHROUGH);
        options.insert(Options::ENABLE_TABLES);
        options.insert(Options::ENABLE_TASKLISTS);
        if self.options.smart_punctuation {
            options.insert(Options::ENABLE_SMART_PUNCTUATION);
        }
        if self.options.alerts {
            options.insert(Options::ENABLE_GFM);
        }
        if self.options.math {
            options.insert(Options::ENABLE_MATH);
        }
        if self.options.heading_attributes {
            options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
        }
        if self.options.superscript {
            options.insert(Options::ENABLE_SUPERSCRIPT);
        }
        if self.options.subscript {
            options.insert(Options::ENABLE_SUBSCRIPT);
        }
        if self.options.wikilinks {
            options.insert(Options::ENABLE_WIKILINKS);
        }
        if self.options.footnotes {
            options.insert(Options::ENABLE_FOOTNOTES);
        }
        options
    }

    /// State changes that every event makes before it is drawn.
    pub(super) fn before_event(&mut self, event: &Event<'_>) {
        // A block boundary ends the inline HTML state of the block before
        // it, so an unclosed `<kbd>` or a `<br>` at the end of a block
        // does not reach the next one.
        if self.options.html_subset
            && match event {
                Event::Start(tag) => !is_inline_tag(tag),
                Event::End(tag_end) => !is_inline_tag_end(*tag_end),
                _ => false,
            }
        {
            self.close_inline_html();
        }
        if self.summary == Some(Summary::Waiting) && ends_summary_wait(event) {
            self.summary = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TopBlockIsolation {
    None,
    SelfTerminating,
    BlankLineTerminated,
}

fn classify_top_block(event: &Event<'_>) -> TopBlockIsolation {
    match event {
        Event::Start(Tag::Heading { .. } | Tag::CodeBlock(CodeBlockKind::Fenced(_)))
        | Event::Rule => TopBlockIsolation::SelfTerminating,
        Event::Start(Tag::Paragraph | Tag::BlockQuote(_) | Tag::Table(_)) => {
            TopBlockIsolation::BlankLineTerminated
        }
        _ => TopBlockIsolation::None,
    }
}

pub const EMPTY_DEFS_FINGERPRINT: u64 = FNV_OFFSET_BASIS;
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

fn fnv_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn fnv_usize(hash: u64, value: usize) -> u64 {
    fnv_bytes(hash, &(value as u64).to_le_bytes())
}

fn fingerprint_ref_defs(defs: &pulldown_cmark::RefDefs<'_>) -> (usize, u64) {
    let mut entries: Vec<(&str, &str, Option<&str>, usize, usize)> = defs
        .iter()
        .map(|(label, def)| {
            (
                label,
                def.dest.as_ref(),
                def.title.as_deref(),
                def.span.start,
                def.span.end,
            )
        })
        .collect();
    if entries.is_empty() {
        return (0, FNV_OFFSET_BASIS);
    }
    entries.sort_unstable();
    let mut last_end = 0usize;
    let mut hash = FNV_OFFSET_BASIS;
    for (label, dest, title, start, end) in entries {
        last_end = last_end.max(end);
        hash = fnv_bytes(hash, b"R");
        hash = fnv_bytes(hash, label.as_bytes());
        hash = fnv_bytes(hash, b"\0");
        hash = fnv_bytes(hash, dest.as_bytes());
        hash = fnv_bytes(hash, b"\0");
        if let Some(title) = title {
            hash = fnv_bytes(hash, title.as_bytes());
        }
        hash = fnv_usize(hash, start);
        hash = fnv_usize(hash, end);
    }
    (last_end, hash)
}

fn fnv_fold_footnote_def(mut hash: u64, label: &str, source: &Range<usize>) -> u64 {
    hash = fnv_bytes(hash, b"F");
    hash = fnv_bytes(hash, label.as_bytes());
    hash = fnv_bytes(hash, b"\0");
    hash = fnv_usize(hash, source.start);
    hash = fnv_usize(hash, source.end);
    hash
}

fn contains_summary_word(text: &str) -> bool {
    text.as_bytes()
        .windows(7)
        .any(|window| window.eq_ignore_ascii_case(b"summary"))
}

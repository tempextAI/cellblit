use super::{
    Alignment, BULLET, BlockQuoteKind, ClaimedBlock, CodeBlockCapture, CodeBlockKind, Event,
    FootnoteFrame, FootnoteLabel, HeadingLevel, LinkPool, LinkType, MarkdownRenderer,
    OptimizedBuffer, QUOTE_BAR, QUOTE_BAR_WIDTH, QuoteBar, Range, Style, TASK_CHECKED,
    TASK_UNCHECKED, TableCapture, Tag, UniCase, display_width, link_with_destination,
    source_gap_rows, source_trailing_blank_rows, text_width,
};

use pulldown_cmark::CowStr;

impl MarkdownRenderer {
    /// Lay out and draw one parser event.
    pub(super) fn dispatch(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        event: Event<'_>,
        source: &Range<usize>,
        links: Option<&mut LinkPool>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        match event {
            Event::Start(tag) => {
                self.dispatch_start(buffer, markdown, tag, source, links, inline_hook);
            }
            Event::End(tag_end) => {
                self.end_tag(buffer, tag_end, markdown, source, links, inline_hook);
            }
            Event::Text(text) => {
                self.dispatch_text(buffer, &text, source, links, inline_hook);
            }
            Event::Code(text) | Event::InlineMath(text) => {
                self.dispatch_code(buffer, &text, source, inline_hook);
            }
            Event::Html(html) => self.dispatch_html(buffer, &html, links),
            Event::InlineHtml(html) => {
                self.dispatch_inline_html(buffer, &html, source, inline_hook);
            }
            Event::SoftBreak => self.dispatch_soft_break(buffer, markdown, source),
            Event::HardBreak => self.dispatch_hard_break(buffer),
            Event::Rule => {
                self.flush_prose_capture(buffer, markdown, links, inline_hook);
                self.write_rule(buffer, markdown, source);
            }
            Event::FootnoteReference(label) => {
                self.dispatch_footnote_reference(buffer, &label, source, inline_hook);
            }
            Event::DisplayMath(text) => self.write_display_math(buffer, &text),
            Event::TaskListMarker(checked) => self.dispatch_task_list_marker(buffer, checked),
        }
    }

    fn dispatch_start(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        tag: Tag<'_>,
        source: &Range<usize>,
        mut links: Option<&mut LinkPool>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        // Flush any open tight-list prose capture before starting a nested block.
        if self.prose_capture.is_some() && !super::is_inline_tag(&tag) {
            self.flush_prose_capture(buffer, markdown, links.as_deref_mut(), inline_hook);
        }
        self.record_source_gap(markdown, source.start, &tag);
        self.start_tag(buffer, markdown, tag, source, links, inline_hook);
    }

    fn dispatch_text(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &CowStr<'_>,
        source: &Range<usize>,
        links: Option<&mut LinkPool>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        if self.options.html_subset {
            if !self.capture_hook_html_text(text, source, inline_hook) {
                self.write_html_text(buffer, text, links);
            }
        } else if !self.capture_hook_text(text, source, inline_hook) {
            self.write_text(buffer, text, links);
        }
    }

    fn dispatch_code(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &CowStr<'_>,
        source: &Range<usize>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        if !self.capture_hook_code(text, source, inline_hook) {
            self.write_code(buffer, text);
        }
    }

    fn dispatch_html(
        &mut self,
        buffer: &mut OptimizedBuffer,
        html: &str,
        links: Option<&mut LinkPool>,
    ) {
        if self.options.html_subset {
            self.write_html_block_text(buffer, html, links);
        } else {
            self.write_raw(buffer, html);
        }
    }

    fn dispatch_inline_html(
        &mut self,
        buffer: &mut OptimizedBuffer,
        html: &str,
        source: &Range<usize>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        if self.options.html_subset {
            self.write_inline_html_subset(buffer, html);
            return;
        }
        let style = self.current_style;
        if !self.capture_hook_inline_span(html.to_string(), style, source, inline_hook) {
            self.write_inline_html(buffer, html, style);
        }
    }

    fn dispatch_soft_break(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        source: &Range<usize>,
    ) {
        // A line break in the source after a `<br>`, or after a
        // `<details>` or `<summary>` tag that ended the row, adds
        // nothing: the tag already moves the next text to a new row.
        if self.options.html_subset && (self.html_breaks > 0 || self.html_row_ended) {
            self.html_row_ended = false;
            return;
        }
        if self.capture_hook_break(false) {
            return;
        }
        if self.options.soft_break_as_space && self.table.is_none() {
            // The next word takes a leading space, or wraps.
            self.pending_space = true;
            self.pending_space_style = self.current_style;
            return;
        }
        if self.options.upstream_block_layout
            && self.source_list_depth > 0
            && markdown
                .get(source.end..)
                .is_some_and(|rest| rest.starts_with(|ch: char| !ch.is_whitespace()))
        {
            self.indent = self.left();
        }
        self.newline(buffer);
    }

    fn dispatch_hard_break(&mut self, buffer: &mut OptimizedBuffer) {
        if !self.capture_hook_break(true) {
            self.hard_break(buffer);
        }
    }

    fn dispatch_footnote_reference(
        &mut self,
        buffer: &mut OptimizedBuffer,
        label: &str,
        source: &Range<usize>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        let capture_in_list = inline_hook.is_some()
            && self.table.is_none()
            && self.code.is_none()
            && !self.list_stack.is_empty();
        if self.prose_capture.is_some() || capture_in_list {
            let marker = format!("[{}]", self.footnote_number(label));
            let style = self.current_style.merge(self.style.link);
            self.capture_hook_inline_span(marker, style, source, inline_hook);
        } else {
            self.write_footnote_reference(buffer, label);
        }
    }

    fn dispatch_task_list_marker(&mut self, buffer: &mut OptimizedBuffer, checked: bool) {
        if self.table.is_some() {
            let marker = if checked { "[x] " } else { "[ ] " };
            self.write_raw(buffer, marker);
            return;
        }
        if let Some(markers) = self.task_markers.clone() {
            let text = if checked {
                &markers.checked
            } else {
                &markers.unchecked
            };
            if !text.is_empty() {
                let marker = format!("{text} ");
                self.draw_run(buffer, &marker, self.list_marker_style());
                self.indent = self.current_x;
                self.pending_space = false;
            }
        } else if self.options.task_list_glyphs {
            self.write_task_glyph(buffer, checked);
        } else {
            let marker = if checked { "[x] " } else { "[ ] " };
            self.write_raw(buffer, marker);
        }
    }

    /// Apply the same opening rows as the flat path before replacing a block.
    pub(super) fn open_claimed_block(&mut self, buffer: &mut OptimizedBuffer, event: &Event<'_>) {
        match event {
            Event::Start(Tag::Table(_)) => {
                if self.options.upstream_block_layout {
                    self.open_separated_block(buffer);
                } else if self.options.block_spacing {
                    self.open_block(buffer);
                } else {
                    self.current_y = self.current_y.saturating_add(1);
                }
            }
            Event::Rule => {
                self.end_line();
                if self.options.upstream_block_layout {
                    self.open_separated_block(buffer);
                } else if self.options.block_spacing {
                    self.open_block(buffer);
                } else {
                    self.current_y = self.current_y.saturating_add(1);
                }
            }
            Event::Start(Tag::List(_)) => {
                self.end_line();
                self.open_block(buffer);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                self.open_separated_block(buffer);
                self.end_line();
            }
            Event::Start(Tag::BlockQuote(_)) => self.open_separated_block(buffer),
            Event::Start(_) => self.open_block(buffer),
            _ => {}
        }
    }

    /// Record the spacing after a retained child that replaced one block.
    ///
    /// A child the widget built takes the rows the flat draw gives its block.
    /// A render-node hook's child gets none after it, as upstream's coalesced
    /// mode gives a custom child no inter-block margin (`Markdown.ts:1216-1219`).
    pub(super) fn close_claimed_block(
        &mut self,
        markdown: &str,
        block: &ClaimedBlock,
        event: &Event<'_>,
    ) {
        if !block.tracks_margin {
            self.gap_pending = false;
            if self.options.upstream_block_layout {
                self.source_gap_rows = 0;
                self.source_gap_fixed = true;
                self.source_block_seen = true;
                self.source_cursor = self.source_cursor.max(block.source.end);
            }
            return;
        }
        if self.options.upstream_block_layout {
            let separated = matches!(
                event,
                Event::Start(Tag::CodeBlock(_) | Tag::Table(_) | Tag::BlockQuote(_)) | Event::Rule
            );
            self.close_source_block(markdown, &block.source, u32::from(separated));
            return;
        }
        match event {
            // A flat table adds a blank row below itself (`TagEnd::Table`).
            Event::Start(Tag::Table(_)) if !self.options.block_spacing => {
                self.current_y = self.current_y.saturating_add(1);
            }
            // A flat rule adds no row after itself.
            Event::Rule => self.gap_pending = false,
            _ => self.close_block(markdown, &block.source),
        }
    }

    /// Record the first painted row of the currently open top-level block.
    pub(super) const fn mark_block_row(&mut self, y: u32) {
        if self.block_start_y.is_none() {
            self.block_start_y = Some(y);
        }
    }

    /// Left edge of the document body: the render origin plus the margin.
    ///
    /// Every left edge is derived from this, so the margin is relative to the
    /// origin the caller asked for instead of the buffer's column 0.
    pub(super) const fn left(&self) -> u32 {
        self.origin_x.saturating_add(self.style.margin)
    }

    /// During a fitted render, add rows to `buffer` so that row `row` is in
    /// it. Rows are added in doublings, up to the render's bound; outside a
    /// fitted render this does nothing.
    pub(super) fn reserve(&self, buffer: &mut OptimizedBuffer, row: u32) {
        let Some(grow) = self.grow else {
            return;
        };
        if row < buffer.height() || row >= grow.max_rows {
            return;
        }
        let height = row
            .saturating_add(1)
            .max(buffer.height().saturating_mul(2))
            .min(grow.max_rows);
        buffer.grow_rows(height, grow.background);
    }

    /// Column where the innermost open list draws its item markers.
    ///
    /// Each open quote bar moves the markers right by the bar's width. Inside
    /// a footnote definition, the lists and quote bars the definition opened
    /// are measured from its body column, after its marker.
    pub(super) fn marker_column(&self) -> u32 {
        if self.options.upstream_block_layout
            && let Some(level) = self.list_stack.last()
        {
            return level.base_column;
        }
        let (base, lists, bars) = self.footnotes.last().map_or_else(
            || (self.left(), 0, 0),
            |frame| (frame.body_column, frame.lists, frame.bars),
        );
        let depth = self
            .list_stack
            .len()
            .saturating_sub(lists)
            .saturating_sub(1);
        let depth = u32::try_from(depth).unwrap_or(u32::MAX);
        let bars = u32::try_from(self.quote_bars.len().saturating_sub(bars)).unwrap_or(u32::MAX);
        base.saturating_add(bars.saturating_mul(QUOTE_BAR_WIDTH))
            .saturating_add(depth.saturating_mul(2))
    }

    /// True while the cursor stands just after the marker of the innermost
    /// footnote definition with nothing drawn after it, so that the
    /// definition's first block starts on the marker's row.
    pub(super) fn at_footnote_body_start(&self) -> bool {
        self.footnotes
            .last()
            .and_then(|frame| frame.body_start)
            .is_some_and(|start| start == (self.current_y, self.current_x))
    }

    /// Left edge of the innermost open block quote's content: the column after
    /// its bar, or the document's left edge when no quote bar is open.
    pub(super) fn quote_content_column(&self) -> u32 {
        self.quote_bars.last().map_or_else(
            || self.left(),
            |bar| bar.column.saturating_add(QUOTE_BAR_WIDTH),
        )
    }

    /// Style for list markers (bullets, numbers, task glyphs): takes the base
    /// body background when the list marker style leaves `bg` unset, while
    /// keeping the list style's attributes alone — never inheriting quote or
    /// `default` scope italic/bold attributes (upstream PR #2210).
    pub(super) fn list_marker_style(&self) -> Style {
        Style {
            fg: self.style.list_bullet.fg,
            bg: self.style.list_bullet.bg.or(self.style.body.bg),
            attributes: self.style.list_bullet.attributes,
        }
    }

    /// Draw the bar of every open block quote on row `y`, once per row.
    ///
    /// Bars are drawn when a row first gets content, so a quote leaves no bar
    /// on a row it never reaches.
    pub(super) fn draw_quote_bars(&mut self, buffer: &mut OptimizedBuffer, y: u32) {
        if self.quote_bars.is_empty() || self.quote_bar_row == Some(y) {
            return;
        }
        self.quote_bar_row = Some(y);
        self.reserve(buffer, y);
        if y >= buffer.height() {
            return;
        }
        for bar in &self.quote_bars {
            if bar.column < buffer.width() {
                buffer.draw_text(bar.column, y, QUOTE_BAR, self.style.quote_bar);
            }
        }
    }

    /// Open a block quote's bar at the current left edge and move the
    /// quote's content right past it.
    pub(super) fn open_quote_bar(&mut self) {
        // A quote that opens after text on the same row (a tight list item
        // with a quote under its text) starts on a row of its own.
        if self.current_x > self.indent {
            self.end_line();
        }
        let body_start = self.at_footnote_body_start();
        self.quote_bars.push(QuoteBar {
            column: self.indent,
            start_y: self.current_y,
        });
        // A newly opened bar on the current row (for example inside a tight
        // list item `- >`) must still be painted even if an outer quote bar
        // already painted this row.
        self.quote_bar_row = None;
        self.indent = self.indent.saturating_add(QUOTE_BAR_WIDTH);
        self.current_x = self.indent;
        // A quote that opens a footnote definition hands the marker's row on
        // to its own first block, such as a list.
        if body_start && let Some(frame) = self.footnotes.last_mut() {
            frame.body_start = Some((self.current_y, self.current_x));
        }
    }

    /// Close the innermost quote bar and return to the column it stood at.
    ///
    /// An empty blockquote (`>`, `> >`, or `- >`) still draws its bar so it
    /// is at least one row tall (upstream PR #2210).
    pub(super) fn close_quote_bar(&mut self, buffer: &mut OptimizedBuffer) {
        if let Some(bar) = self.quote_bars.last().copied()
            && self.current_y == bar.start_y
            && self.current_x == bar.column.saturating_add(QUOTE_BAR_WIDTH)
        {
            self.mark_block_row(self.current_y);
            self.draw_quote_bars(buffer, self.current_y);
            self.line_used = true;
        }
        self.end_line();
        if let Some(bar) = self.quote_bars.pop() {
            self.indent = bar.column;
            self.current_x = bar.column;
        }
    }

    /// Leave the rows requested by the active block-spacing mode.
    ///
    /// Inside a block quote the blank row keeps the quote's bars.
    pub(super) fn open_block(&mut self, buffer: &mut OptimizedBuffer) {
        if self.options.upstream_block_layout {
            self.open_source_block(buffer, 0);
            return;
        }
        if !self.gap_pending || self.table.is_some() {
            return;
        }
        self.gap_pending = false;
        self.end_line();
        self.draw_quote_bars(buffer, self.current_y);
        self.current_y = self.current_y.saturating_add(1);
        self.current_x = self.indent;
        self.line_used = false;
    }

    /// Open a block that upstream separates even without a source blank line.
    ///
    /// The first block of a footnote definition is not separated from the
    /// definition's marker: only blank source lines move it off the marker's
    /// row.
    pub(super) fn open_separated_block(&mut self, buffer: &mut OptimizedBuffer) {
        if self.at_footnote_body_start() {
            self.open_block(buffer);
            return;
        }
        if self.options.upstream_block_layout {
            if self.source_block_seen {
                self.source_gap_rows = 1;
            }
            self.source_gap_fixed = true;
            self.open_source_block(buffer, 1);
        } else {
            self.open_block(buffer);
        }
    }

    /// Apply source-derived rows, raised to `minimum` after earlier content.
    pub(super) fn open_source_block(&mut self, buffer: &mut OptimizedBuffer, minimum: u32) {
        if self.table.is_some() {
            return;
        }
        let rows = self
            .source_gap_rows
            .max(minimum.saturating_mul(u32::from(self.source_block_seen)));
        self.source_gap_rows = 0;
        self.source_gap_fixed = false;
        if rows == 0 {
            return;
        }
        self.end_line();
        for _ in 0..rows {
            self.draw_quote_bars(buffer, self.current_y);
            self.current_y = self.current_y.saturating_add(1);
        }
        self.current_x = self.indent;
        self.line_used = false;
    }

    /// Record that a block ended, so the next block opens after a blank row
    /// when [`MarkdownOptions::block_spacing`] is set.
    pub(super) fn close_block(&mut self, markdown: &str, source: &Range<usize>) {
        if self.options.upstream_block_layout {
            self.close_source_block(markdown, source, 0);
        } else if self.options.block_spacing && self.table.is_none() {
            self.gap_pending = true;
        }
    }

    /// Record source blank rows after a block, with a block-specific minimum.
    pub(super) fn close_source_block(
        &mut self,
        markdown: &str,
        source: &Range<usize>,
        minimum: u32,
    ) {
        if self.table.is_some() {
            return;
        }
        let rows = markdown
            .get(source.clone())
            .map_or(0, source_trailing_blank_rows)
            .max(minimum);
        self.source_gap_rows = rows;
        self.source_block_seen = true;
        self.source_cursor = self.source_cursor.max(source.end);
        self.source_gap_fixed = minimum > 0;
    }

    /// Add blank rows between the last closed range and this block start.
    pub(super) fn record_source_gap(&mut self, markdown: &str, start: usize, tag: &Tag<'_>) {
        if !self.options.upstream_block_layout || !self.source_block_seen {
            return;
        }
        let top_level = self.source_list_depth == 0;
        let relevant = match tag {
            Tag::Item => true,
            Tag::List(_) => top_level,
            Tag::Paragraph
            | Tag::Heading { .. }
            | Tag::BlockQuote(_)
            | Tag::CodeBlock(_)
            | Tag::Table(_)
            | Tag::FootnoteDefinition(_) => top_level,
            Tag::HtmlBlock => top_level && self.options.html_subset,
            _ => false,
        };
        if !relevant || start < self.source_cursor {
            return;
        }
        if !self.source_gap_fixed {
            // A nested list item, or a later paragraph of a footnote
            // definition, is indented. That indentation starts the block's
            // own line and is not a blank source line, so the gap ends
            // before it.
            let fallback = if self.tail_isolated_mode { 0 } else { start };
            let end = markdown
                .get(..start)
                .and_then(|before| before.rfind('\n'))
                .map_or(fallback, |newline| newline.saturating_add(1));
            let rows = markdown
                .get(self.source_cursor..end)
                .map_or(0, source_gap_rows);
            self.source_gap_rows = self.source_gap_rows.max(rows);
        }
        self.source_cursor = start;
    }

    /// Draw the glyph for a task-list item.
    ///
    /// In a bullet list the glyph replaces the bullet the item opened with,
    /// so the item's text keeps its column; elsewhere it is written at the
    /// cursor, followed by a space, as the `[x] ` form is.
    pub(super) fn write_task_glyph(&mut self, buffer: &mut OptimizedBuffer, checked: bool) {
        let glyph = if checked {
            TASK_CHECKED
        } else {
            TASK_UNCHECKED
        };
        let bullet_list = matches!(
            self.list_stack.last(),
            Some(super::types::ListLevel {
                next_number: None,
                ..
            })
        );
        let marker_style = self.list_marker_style();
        if bullet_list && self.current_x == self.indent {
            let column = self.marker_column();
            self.mark_block_row(self.current_y);
            self.reserve(buffer, self.current_y);
            if column < buffer.width() && self.current_y < buffer.height() {
                buffer.draw_text(column, self.current_y, glyph, marker_style);
            }
            // A glyph drawn two columns wide covers the space after it; move
            // the item's text right so the two stay apart.
            let after = column.saturating_add(text_width(glyph)).saturating_add(1);
            if after > self.indent {
                self.indent = after;
                self.current_x = after;
            }
            return;
        }
        let marker = format!("{glyph} ");
        self.draw_run(buffer, &marker, marker_style);
        self.pending_space = false;
    }

    /// Marker text for the next item of the innermost open list, advancing the
    /// ordered-list counter.
    pub(super) fn next_marker(&mut self) -> String {
        match self.list_stack.last_mut() {
            Some(super::types::ListLevel {
                next_number: Some(number),
                number_width,
                ..
            }) => {
                let width = *number_width;
                let marker = if width > 0 {
                    format!("{number:>width$}. ")
                } else {
                    format!("{number}. ")
                };
                *number = number.saturating_add(1);
                marker
            }
            _ if self.options.upstream_block_layout => "- ".to_owned(),
            _ => format!("{BULLET} "),
        }
    }

    pub(super) fn start_tag(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        tag: Tag,
        source: &Range<usize>,
        links: Option<&mut LinkPool>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        match tag {
            Tag::Paragraph => self.start_prose_block(buffer, None, source, inline_hook),
            Tag::Heading { level, .. } => {
                self.start_prose_block(buffer, Some(level), source, inline_hook);
            }
            Tag::BlockQuote(kind) => self.start_blockquote(buffer, kind),
            Tag::CodeBlock(kind) => self.start_code_block(buffer, kind),
            Tag::List(first) => self.start_list(buffer, markdown, first, source),
            Tag::Item => self.start_list_item(buffer),
            Tag::Emphasis => self.push_inline_style(self.style.italic),
            Tag::Strong => self.push_inline_style(self.style.bold),
            Tag::Strikethrough => self.push_inline_style(Style::strikethrough()),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => self.start_link(link_type, &dest_url, links),
            Tag::Table(alignments) => self.start_table(buffer, alignments),
            Tag::FootnoteDefinition(label) => self.start_footnote_definition(buffer, &label),
            Tag::HtmlBlock => self.start_html_block(),
            Tag::TableHead | Tag::TableRow => self.start_table_row(),
            Tag::TableCell => self.start_table_cell(source, inline_hook),
            _ => {}
        }
    }

    fn push_inline_style(&mut self, style: Style) {
        self.inline_styles.push(self.current_style);
        self.current_style = self.current_style.merge(style);
    }

    fn start_prose_block(
        &mut self,
        buffer: &mut OptimizedBuffer,
        heading: Option<HeadingLevel>,
        source: &Range<usize>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        self.open_block(buffer);
        self.current_style = match heading {
            None => self.style.body,
            Some(HeadingLevel::H1) => self.style.h1,
            Some(HeadingLevel::H2) => self.style.h2,
            Some(_) => self.style.h3,
        };
        if self.table.is_none() {
            self.begin_prose_capture(
                source.clone(),
                heading.is_some(),
                false,
                self.current_style,
                inline_hook,
            );
        }
    }

    fn start_blockquote(&mut self, buffer: &mut OptimizedBuffer, kind: Option<BlockQuoteKind>) {
        self.open_separated_block(buffer);
        self.current_style = self.style.blockquote;
        if self.options.quote_bar && self.table.is_none() {
            self.open_quote_bar();
        }
        if let Some(kind) = kind {
            self.write_alert_label(buffer, kind);
        }
    }

    fn start_code_block(&mut self, buffer: &mut OptimizedBuffer, kind: CodeBlockKind<'_>) {
        self.current_style = self.style.code_block;
        if self.table.is_some() {
            return;
        }
        self.open_separated_block(buffer);
        // A code block that opens a footnote definition starts
        // on the marker's row.
        if !self.at_footnote_body_start() {
            self.end_line();
        }
        self.code = Some(CodeBlockCapture {
            info: match kind {
                CodeBlockKind::Fenced(info) => info.to_string(),
                CodeBlockKind::Indented => String::new(),
            },
            text: String::new(),
        });
    }

    fn start_list(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        first: Option<u64>,
        source: &Range<usize>,
    ) {
        self.current_style = self.style.body;
        // A nested list opens while its parent item's line is still
        // being written; it has to start on a row of its own. A list
        // that opens a footnote definition stays on the marker's row.
        if !self.at_footnote_body_start() {
            self.end_line();
        }
        if !self.options.upstream_block_layout || self.list_stack.is_empty() {
            self.open_block(buffer);
        }
        let base_column = if self.options.upstream_block_layout && !self.list_stack.is_empty() {
            self.indent
        } else {
            let (base, lists, bars) = self.footnotes.last().map_or_else(
                || (self.left(), 0, 0),
                |frame| (frame.body_column, frame.lists, frame.bars),
            );
            let depth =
                u32::try_from(self.list_stack.len().saturating_sub(lists)).unwrap_or(u32::MAX);
            let bars =
                u32::try_from(self.quote_bars.len().saturating_sub(bars)).unwrap_or(u32::MAX);
            base.saturating_add(bars.saturating_mul(QUOTE_BAR_WIDTH))
                .saturating_add(depth.saturating_mul(2))
        };
        let number_width = if self.options.upstream_block_layout {
            first.map_or(0, |start| {
                ordered_list_number_width(markdown, source, start)
            })
        } else {
            0
        };
        self.list_stack.push(super::types::ListLevel {
            next_number: first,
            number_width,
            base_column,
        });
        if self.options.upstream_block_layout {
            self.source_list_depth = self.source_list_depth.saturating_add(1);
        }
        self.indent = self.marker_column();
        self.current_x = self.indent;
    }

    fn start_list_item(&mut self, buffer: &mut OptimizedBuffer) {
        // The marker is the only thing that makes a list read as a
        // list; pulldown-cmark emits no text for it, so draw it here.
        let marker = self.next_marker();
        let column = self.marker_column();
        let marker_width = u32::try_from(display_width(&marker)).unwrap_or(u32::MAX);
        if self.table.is_none() {
            self.open_block(buffer);
            self.mark_block_row(self.current_y);
            self.draw_quote_bars(buffer, self.current_y);
            self.line_used = true;
            self.reserve(buffer, self.current_y);
            if column < buffer.width() && self.current_y < buffer.height() {
                buffer.draw_text(column, self.current_y, &marker, self.list_marker_style());
            }
        }
        // Continuation lines hang under the item's text, not under the
        // marker, so a wrapped item still reads as one item.
        self.indent = column.saturating_add(marker_width);
        self.current_x = self.indent;
    }

    fn start_link(&mut self, link_type: LinkType, dest_url: &str, links: Option<&mut LinkPool>) {
        self.inline_styles.push(self.current_style);
        self.link_depth = self.link_depth.saturating_add(1);
        let url = if link_type == LinkType::Email {
            format!("mailto:{dest_url}")
        } else {
            dest_url.to_string()
        };
        let shown = self.options.show_link_destinations
            && !matches!(link_type, LinkType::Autolink | LinkType::Email);
        self.link_destinations
            .push(shown.then(|| dest_url.to_string()));
        // The parser reports an email autolink's address without
        // the scheme that makes it a destination; `url` already has it.
        let link_style = links.map_or(self.style.link, |pool| {
            link_with_destination(self.style.link, pool, &url, self.max_link_destination_bytes)
        });
        self.active_link_urls.push(url);
        self.current_style = self.current_style.merge(link_style);
    }

    fn start_table(&mut self, buffer: &mut OptimizedBuffer, alignments: Vec<Alignment>) {
        // Table text takes the body/text color even inside a blockquote
        // (upstream PR #2210).
        self.current_style = self.style.body;
        // With block spacing the gap before the table replaces the
        // blank row a table otherwise adds above itself.
        if self.options.upstream_block_layout {
            self.open_separated_block(buffer);
        } else if self.options.block_spacing {
            self.open_block(buffer);
        } else {
            self.current_y = self.current_y.saturating_add(1);
        }
        self.table = Some(TableCapture {
            alignments,
            ..TableCapture::default()
        });
    }

    fn start_footnote_definition(&mut self, buffer: &mut OptimizedBuffer, label: &str) {
        let return_indent = self.indent;
        let next = self.footnote_numbers.len().saturating_add(1);
        let entry = self
            .footnote_numbers
            .entry(UniCase::new(label.to_string()))
            .or_insert(FootnoteLabel {
                number: next,
                defined: false,
            });
        // Every reference to the label means its first definition.
        let first = !entry.defined;
        entry.defined = true;
        let number = entry.number;
        let body_start = if self.table.is_none() {
            self.open_block(buffer);
            // A definition that opens a list item stays on the
            // item's row, after its marker.
            if self.current_x > self.indent {
                self.end_line();
            }
            let (marker, style) = if first {
                (format!("[{number}] "), self.style.list_bullet)
            } else {
                (format!("[^{label}]: "), self.style.body)
            };
            self.draw_run(buffer, &marker, style);
            // Wrapped rows and later blocks of the definition line up
            // after the marker, as a list item's do.
            self.indent = self.current_x;
            self.pending_space = false;
            Some((self.current_y, self.current_x))
        } else {
            None
        };
        // Pushed whether or not anything is drawn, so the end tag
        // always has an entry to pop.
        self.footnotes.push(FootnoteFrame {
            return_indent,
            body_column: self.indent,
            body_start,
            lists: self.list_stack.len(),
            bars: self.quote_bars.len(),
        });
    }

    fn start_html_block(&mut self) {
        if !self.options.html_subset {
            return;
        }
        // Nothing is drawn, and no rows are taken, until the block
        // has something to show.
        self.html_block = Some(false);
        self.html_comment = false;
        self.current_style = self.style.body;
    }

    fn start_table_row(&mut self) {
        if let Some(table) = self.table.as_mut() {
            table.rows.push(Vec::new());
        }
    }

    fn start_table_cell(
        &mut self,
        source: &Range<usize>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        if let Some(table) = self.table.as_mut() {
            table.join_next = false;
            if let Some(row) = table.rows.last_mut() {
                row.push(Vec::new());
            }
        }
        self.begin_prose_capture(source.clone(), false, true, self.current_style, inline_hook);
    }
}

/// Count direct list items in an ordered list slice and return the decimal
/// width of its highest item number so markers right-align (` 9.` with `10.`).
fn ordered_list_number_width(markdown: &str, source: &Range<usize>, start: u64) -> usize {
    let Some(slice) = markdown.get(source.clone()) else {
        return 0;
    };
    let mut depth = 0usize;
    let mut items = 0u64;
    for event in pulldown_cmark::Parser::new(slice) {
        match event {
            Event::Start(Tag::List(_)) => depth = depth.saturating_add(1),
            Event::End(pulldown_cmark::TagEnd::List(_)) => depth = depth.saturating_sub(1),
            Event::Start(Tag::Item) if depth == 1 => items = items.saturating_add(1),
            _ => {}
        }
    }
    let last = start.saturating_add(items.saturating_sub(1));
    let mut width = 1usize;
    let mut n = last;
    while n >= 10 {
        n /= 10;
        width += 1;
    }
    width
}

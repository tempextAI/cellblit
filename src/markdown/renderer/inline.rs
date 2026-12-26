use super::{
    AutolinkKind, Cell, CowStr, FootnoteLabel, HtmlTag, LinkPool, MarkdownRenderer,
    OptimizedBuffer, Range, SUMMARY_MARKER, Style, Summary, TagEnd, UniCase,
    allows_wrap_break_between, autolink_destination, autolink_match, blank_line_after,
    display_width, fence_runs_open, find_wrap_breaks, grapheme_indices, html_comment_length,
    html_subset_tag, link_with_destination,
};

impl MarkdownRenderer {
    pub(super) fn end_tag(
        &mut self,
        buffer: &mut OptimizedBuffer,
        tag_end: TagEnd,
        markdown: &str,
        source: &Range<usize>,
        links: Option<&mut LinkPool>,
        inline_hook: Option<super::InlineHookConfig<'_>>,
    ) {
        match tag_end {
            TagEnd::Paragraph | TagEnd::Heading(_) => {
                self.flush_prose_capture(buffer, markdown, links, inline_hook);
                self.end_line();
                self.current_style = self.style.body;
                if self.source_list_depth == 0 {
                    self.close_block(markdown, source);
                }
            }
            TagEnd::BlockQuote(_) => {
                if !self.quote_bars.is_empty() {
                    self.close_quote_bar(buffer);
                }
                self.current_style = self.style.body;
                if self.options.upstream_block_layout {
                    self.close_source_block(markdown, source, 1);
                } else {
                    self.close_block(markdown, source);
                }
            }
            TagEnd::CodeBlock => {
                if let Some(block) = self.code.take() {
                    let plain = self.plain_open_fence && fence_runs_open(markdown, source);
                    if plain {
                        self.drew_plain_open_fence = true;
                    }
                    self.draw_code_block(buffer, &block, plain);
                    if self.options.upstream_block_layout {
                        self.close_source_block(markdown, source, 1);
                    } else {
                        self.close_block(markdown, source);
                    }
                }
                self.current_style = self.style.body;
            }
            TagEnd::List(_) => {
                let was_top_level = self.source_list_depth == 1;
                self.list_stack.pop();
                if self.options.upstream_block_layout {
                    self.source_list_depth = self.source_list_depth.saturating_sub(1);
                }
                // Inside a quote that sits in a list item, the quote's own
                // left edge is further right than the outer list's markers.
                self.indent = self.marker_column().max(self.quote_content_column());
                self.current_x = self.indent;
                self.current_style = self.style.body;
                // A nested list is part of its parent item, not a block
                // between two others.
                if self.list_stack.is_empty()
                    && (!self.options.upstream_block_layout || was_top_level)
                {
                    self.close_block(markdown, source);
                }
            }
            // A tight list item holds bare text with no paragraph to close the
            // line, so the item must close it or the next item overwrites it.
            TagEnd::Item => {
                self.flush_prose_capture(buffer, markdown, links, inline_hook);
                self.end_line();
                if self.options.upstream_block_layout {
                    self.close_source_block(markdown, source, 0);
                }
                self.indent = self.marker_column();
                self.current_x = self.indent;
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.current_style = self.inline_styles.pop().unwrap_or(self.style.body);
            }
            TagEnd::Link => {
                if let Some(Some(destination)) = self.link_destinations.pop() {
                    // Upstream draws ` (`, the destination and `)` as chunks of
                    // the link itself, so the space and brackets carry it too.
                    if !self.capture_hook_link_suffix(&destination) {
                        self.pending_space = false;
                        let shown = CowStr::from(format!(" ({destination})"));
                        self.write_text(buffer, &shown, None);
                    }
                }
                self.active_link_urls.pop();
                self.current_style = self.inline_styles.pop().unwrap_or(self.style.body);
                self.link_depth = self.link_depth.saturating_sub(1);
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.draw_table(buffer, &table);
                }
                // With block spacing the gap after the table replaces the
                // blank row a table otherwise adds below itself.
                if self.options.upstream_block_layout {
                    self.close_source_block(markdown, source, 1);
                } else if self.options.block_spacing {
                    self.close_block(markdown, source);
                } else {
                    self.current_y = self.current_y.saturating_add(1);
                }
                self.current_x = self.indent;
                self.line_used = false;
                self.current_style = self.style.body;
            }
            TagEnd::FootnoteDefinition => {
                self.end_line();
                if let Some(frame) = self.footnotes.pop() {
                    self.indent = frame.return_indent;
                }
                self.current_x = self.indent;
                self.current_style = self.style.body;
                if self.source_list_depth == 0 {
                    self.close_block(markdown, source);
                }
            }
            TagEnd::HtmlBlock => {
                let Some(drawn) = self.html_block.take() else {
                    return;
                };
                self.html_comment = false;
                self.current_style = self.style.body;
                if drawn {
                    self.end_line();
                    // Inside a list, a block gets a gap only where the
                    // source puts a blank line after it, as in a loose list;
                    // in a tight list the next item follows on the next row.
                    let in_list = self.source_list_depth > 0 || !self.list_stack.is_empty();
                    if !in_list
                        || (self.source_list_depth == 0 && blank_line_after(markdown, source))
                    {
                        self.close_block(markdown, source);
                    }
                } else if self.options.upstream_block_layout && self.source_list_depth == 0 {
                    // A block that showed nothing takes no rows: the blank
                    // source lines before and after it make one gap, as many
                    // rows as the larger side.
                    self.source_cursor = self.source_cursor.max(source.end);
                }
            }
            TagEnd::TableCell => {
                self.flush_prose_capture(buffer, markdown, links, inline_hook);
            }
            TagEnd::TableHead | TagEnd::TableRow => {}
            _ => {}
        }
    }

    /// Paint one run of text at the cursor and advance by its display width.
    ///
    /// Every visible-text path goes through here so that measuring and drawing
    /// agree: a CJK character or an emoji occupies two columns in both.
    pub(super) fn draw_run(&mut self, buffer: &mut OptimizedBuffer, text: &str, style: Style) {
        let width = u32::try_from(display_width(text)).unwrap_or(u32::MAX);
        self.draw_run_with_width(buffer, text, width, style);
    }

    /// Like [`draw_run`](Self::draw_run), reusing an already-computed display
    /// width so callers do not measure the same word twice.
    pub(super) fn draw_run_with_width(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &str,
        width: u32,
        style: Style,
    ) {
        self.mark_block_row(self.current_y);
        self.draw_quote_bars(buffer, self.current_y);
        self.reserve(buffer, self.current_y);
        if self.current_x < buffer.width() && self.current_y < buffer.height() {
            buffer.draw_text(self.current_x, self.current_y, text, style);
        }
        self.current_x = self.current_x.saturating_add(width);
        self.line_used = true;
    }

    /// Paint a word, splitting an overlong run only at grapheme boundaries.
    pub(super) fn draw_wrapped_word(
        &mut self,
        buffer: &mut OptimizedBuffer,
        word: &str,
        style: Style,
    ) {
        let graphemes: Vec<_> = grapheme_indices(word).collect();
        let explicit_breaks = find_wrap_breaks(word).positions;
        let mut start = 0;

        while start < graphemes.len() {
            let available = self.right_edge.saturating_sub(self.current_x);
            let mut width: u32 = 0;
            let mut end = start;
            let mut last_break = None;

            while end < graphemes.len() {
                let grapheme = graphemes[end].1;
                let grapheme_width = u32::try_from(display_width(grapheme)).unwrap_or(u32::MAX);
                if width.saturating_add(grapheme_width) > available && end > start {
                    break;
                }

                width = width.saturating_add(grapheme_width);
                end += 1;

                if end < graphemes.len() {
                    let byte_end = graphemes[end].0;
                    let next_grapheme = graphemes[end].1;
                    let next_is_closing = next_grapheme
                        .chars()
                        .next()
                        .is_some_and(crate::unicode::is_line_closing_punctuation);
                    if !next_is_closing
                        && (explicit_breaks.binary_search(&byte_end).is_ok()
                            || allows_wrap_break_between(grapheme, next_grapheme))
                    {
                        last_break = Some(end);
                    }
                }

                if width >= available {
                    break;
                }
            }

            if end == graphemes.len() {
                self.draw_run_with_width(buffer, &word[graphemes[start].0..], width, style);
                break;
            }

            let split = last_break.unwrap_or_else(|| end.max(start + 1));
            let byte_start = graphemes[start].0;
            let byte_end = graphemes[split].0;
            self.draw_run(buffer, &word[byte_start..byte_end], style);
            self.newline(buffer);
            start = split;
        }
    }

    pub(super) fn write_text(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &CowStr,
        links: Option<&mut LinkPool>,
    ) {
        self.write_text_direct(buffer, text, links);
    }

    pub(super) fn write_text_direct(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &CowStr,
        mut links: Option<&mut LinkPool>,
    ) {
        if let Some(block) = self.code.as_mut() {
            // A code block's newlines are content: keep the text whole and let
            // the block be drawn line by line when it ends.
            block.text.push_str(text);
            return;
        }
        if self.table.is_some() {
            self.capture_cell_text(text, self.current_style, true, links);
            return;
        }
        // A leading space is wanted only where the source had whitespace: before
        // the first word when this run begins with whitespace or a previous run
        // left one pending; between words within the run, always (they were
        // whitespace-separated). The `current_x > indent` guard still suppresses
        // it at a line or block start.
        let starts_ws = text.starts_with(|c: char| c.is_ascii_whitespace());
        let mut want_space = self.pending_space || starts_ws;
        // A space carried over from the previous run keeps that run's style;
        // whitespace inside this run takes this run's style.
        let mut lead_style = if self.pending_space && !starts_ws {
            self.pending_space_style
        } else {
            self.current_style
        };
        let mut had_word = false;
        for word in text
            .split(|c: char| c.is_ascii_whitespace())
            .filter(|word| !word.is_empty())
        {
            if !had_word {
                had_word = true;
                if self.options.html_subset {
                    self.before_inline_content(buffer);
                }
            }
            let word_width = u32::try_from(display_width(word)).unwrap_or(u32::MAX);
            // The separating space has to be counted before the fit test, or
            // the last character of the word falls off the right edge.
            let lead = u32::from(self.current_x > self.indent && want_space);
            if self
                .current_x
                .saturating_add(lead)
                .saturating_add(word_width)
                > self.right_edge
            {
                self.newline(buffer);
            } else if lead == 1 {
                self.reserve(buffer, self.current_y);
                buffer.set_blended(self.current_x, self.current_y, Cell::new(' ', lead_style));
                self.current_x = self.current_x.saturating_add(1);
            }
            lead_style = self.current_style;
            let style = self.current_style;
            let end_x = self.current_x.saturating_add(word_width);
            let fits_line =
                end_x < self.right_edge || (end_x == self.right_edge && word.is_ascii());
            match self.autolink_split(word) {
                Some((link, rest, kind)) => {
                    let link_style = match links.as_deref_mut() {
                        Some(pool) => link_with_destination(
                            self.style.link,
                            pool,
                            &autolink_destination(link, kind),
                            self.max_link_destination_bytes,
                        ),
                        None => self.style.link,
                    };
                    if fits_line {
                        self.draw_run(buffer, link, style.merge(link_style));
                        if !rest.is_empty() {
                            self.draw_run(buffer, rest, style);
                        }
                    } else {
                        self.draw_wrapped_word(buffer, link, style.merge(link_style));
                        if !rest.is_empty() {
                            self.draw_wrapped_word(buffer, rest, style);
                        }
                    }
                }
                None => {
                    if fits_line {
                        self.draw_run_with_width(buffer, word, word_width, style);
                    } else {
                        self.draw_wrapped_word(buffer, word, style);
                    }
                }
            }
            want_space = true;
        }
        // Carry whether this run ended on whitespace to the next run. A run that
        // was only whitespace (or empty) still leaves a pending space if it held
        // any whitespace at all.
        let was_pending = self.pending_space;
        self.pending_space = if had_word {
            text.ends_with(|c: char| c.is_ascii_whitespace())
        } else {
            self.pending_space || !text.is_empty()
        };
        // A whitespace-only run that follows a pending space keeps the older
        // style; any other run that leaves a space pending owns it.
        if (had_word || !was_pending) && self.pending_space {
            self.pending_space_style = self.current_style;
        }
    }

    /// Split a word into a leading GFM autolink and whatever punctuation
    /// follows it, with the autolink's form, or `None` when the word is not
    /// an autolink.
    ///
    /// Skips words already inside an explicit link, and is disabled entirely
    /// unless [`MarkdownOptions::gfm_autolinks`] is set.
    pub(super) fn autolink_split<'w>(
        &self,
        word: &'w str,
    ) -> Option<(&'w str, &'w str, AutolinkKind)> {
        if !self.options.gfm_autolinks || self.link_depth > 0 {
            return None;
        }
        let (end, kind) = autolink_match(word)?;
        let (link, rest) = word.split_at(end);
        Some((link, rest, kind))
    }

    /// Style of inline code at the cursor.
    ///
    /// Inline code keeps its own style; inside a link label it also takes the
    /// label's link ID so the whole label stays one click target.
    pub(super) fn code_style(&self) -> Style {
        self.current_style
            .attributes
            .link_id()
            .map_or(self.style.code, |id| self.style.code.with_link(id))
    }

    pub(super) fn write_code(&mut self, buffer: &mut OptimizedBuffer, text: &CowStr) {
        let style = self.code_style();
        if self.table.is_some() {
            // A code span is one unit: it must not be split by column wrapping.
            self.capture_cell_text(text, style, false, None);
            return;
        }
        self.write_inline_unit(buffer, text, style);
    }

    /// Draw an inline HTML tag, such as `<kbd>`, as written, in `style`.
    ///
    /// The parser reports each tag as one event that holds no whitespace
    /// around it, so the tag is placed as a code span is: after the space the
    /// source had before it, if any, and joined to text that follows with no
    /// space between. A tag that spans source lines (`<span\nclass="x">`)
    /// breaks where a soft break in text would: at a space with
    /// [`MarkdownOptions::soft_break_as_space`], on a new row without it.
    pub(super) fn write_inline_html(
        &mut self,
        buffer: &mut OptimizedBuffer,
        html: &str,
        style: Style,
    ) {
        if self.table.is_some() {
            self.capture_cell_text(html, style, true, None);
            return;
        }
        for (index, line) in html.split('\n').enumerate() {
            if index > 0 {
                if self.options.soft_break_as_space {
                    self.pending_space = true;
                    self.pending_space_style = style;
                } else {
                    self.newline(buffer);
                }
            }
            // Indentation and the `\r` of a CRLF line ending are not part of
            // the tag's text.
            let piece = line.trim();
            if !piece.is_empty() {
                self.write_inline_unit(buffer, piece, style);
            }
        }
    }

    /// Finish the current row and move to the next, as a hard line break
    /// does, leaving a blank row when
    /// [`MarkdownOptions::hard_break_blank_row`] is set.
    pub(super) fn hard_break(&mut self, buffer: &mut OptimizedBuffer) {
        self.newline(buffer);
        if self.options.hard_break_blank_row {
            self.newline(buffer);
        }
    }

    /// Draw one inline HTML event under [`MarkdownOptions::html_subset`].
    ///
    /// The parser reports each comment and each tag as an event of its own.
    /// A comment draws nothing, a tag of the subset does what the option
    /// describes, and anything else draws as written.
    pub(super) fn write_inline_html_subset(&mut self, buffer: &mut OptimizedBuffer, html: &str) {
        if html.starts_with("<!--") {
            return;
        }
        if let Some((length, tag)) = html_subset_tag(html)
            && length == html.len()
        {
            self.apply_html_tag(buffer, tag);
            return;
        }
        let style = self.html_text_style();
        self.write_inline_html(buffer, html, style);
    }

    /// Draw the text of an HTML block under
    /// [`MarkdownOptions::html_subset`]: drop its comments, act on the tags
    /// of the subset, and draw the rest as text.
    ///
    /// At the end of each source line, a row that holds text ends. A line
    /// that draws nothing, such as a comment, takes no row: when the row
    /// holds only a list item's or a footnote's marker, the content that
    /// follows the line still draws after that marker. While a `<br>` waits
    /// for more of the block the row stays open, since the break itself
    /// moves the next text to a new row.
    pub(super) fn write_html_block_text(
        &mut self,
        buffer: &mut OptimizedBuffer,
        html: &str,
        mut links: Option<&mut LinkPool>,
    ) {
        for line in html.split_inclusive('\n') {
            let content = line.trim_end_matches(['\n', '\r']);
            // A comment from an earlier line runs up to its `-->`.
            let mut text_start = if self.html_comment {
                let Some(end) = content.find("-->") else {
                    continue;
                };
                self.html_comment = false;
                end.saturating_add(3)
            } else {
                0
            };
            let mut search = text_start;
            // Every pass moves `search` past the `<` it found, so the loop
            // ends.
            while let Some(offset) = content.get(search..).and_then(|rest| rest.find('<')) {
                let open = search.saturating_add(offset);
                let tail = content.get(open..).unwrap_or_default();
                let (length, tag) = if tail.starts_with("<!--") {
                    // A comment that does not end on this line runs to the
                    // end of the line and on into the next one.
                    let length = html_comment_length(tail).unwrap_or_else(|| {
                        self.html_comment = true;
                        tail.len()
                    });
                    (length, None)
                } else if let Some((length, tag)) = html_subset_tag(tail) {
                    (length, Some(tag))
                } else {
                    search = open.saturating_add(1);
                    continue;
                };
                if let Some(text) = content.get(text_start..open) {
                    self.write_html_text(buffer, &CowStr::Borrowed(text), links.as_deref_mut());
                }
                if let Some(tag) = tag {
                    self.apply_html_tag(buffer, tag);
                }
                text_start = open.saturating_add(length);
                search = text_start;
            }
            if let Some(text) = content.get(text_start..) {
                self.write_html_text(buffer, &CowStr::Borrowed(text), links.as_deref_mut());
            }
            if line.ends_with('\n') && self.html_breaks == 0 {
                // A cursor still at the start of the content column means
                // the row holds no text: at most a marker, which keeps the
                // row for what follows.
                if self.current_x > self.indent {
                    self.end_line();
                }
                self.pending_space = false;
            }
        }
    }

    /// [`write_text`](Self::write_text) under
    /// [`MarkdownOptions::html_subset`], in the style an open `<kbd>` or
    /// `<summary>` gives the text.
    pub(super) fn write_html_text(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &CowStr,
        links: Option<&mut LinkPool>,
    ) {
        if text.is_empty() {
            return;
        }
        let style = self.html_text_style();
        let saved = std::mem::replace(&mut self.current_style, style);
        self.write_text(buffer, text, links);
        self.current_style = saved;
    }

    /// Style of text at the cursor under [`MarkdownOptions::html_subset`]:
    /// inline code inside `<kbd>`, bold in the title of a `<summary>`. A
    /// table never holds a title, so an open `<summary>` leaves a table's
    /// text as it is.
    pub(super) fn html_text_style(&self) -> Style {
        if self.kbd_depth > 0 {
            self.code_style()
        } else if self.summary.is_some() && self.table.is_none() {
            self.current_style.merge(self.style.bold)
        } else {
            self.current_style
        }
    }

    /// Act on one tag of the subset under [`MarkdownOptions::html_subset`].
    pub(super) fn apply_html_tag(&mut self, buffer: &mut OptimizedBuffer, tag: HtmlTag) {
        match tag {
            HtmlTag::Break => {
                if self.table.is_some() {
                    // A cell has no rows to give: the break only separates
                    // the words on either side of it.
                    self.newline(buffer);
                } else {
                    self.html_breaks = self.html_breaks.saturating_add(1);
                }
            }
            HtmlTag::Kbd { closing: false } => self.kbd_depth = self.kbd_depth.saturating_add(1),
            HtmlTag::Kbd { closing: true } => self.kbd_depth = self.kbd_depth.saturating_sub(1),
            HtmlTag::Details => {
                self.close_summary();
                self.end_html_row();
                self.html_row_ended = self.table.is_none();
            }
            HtmlTag::Summary { closing: false } => {
                // A second `<summary>` while one is open, and one inside a
                // table, where a cell has no rows to give, are dropped.
                if self.summary.is_none() && self.table.is_none() {
                    self.end_html_row();
                    self.summary = Some(Summary::Waiting);
                    self.html_row_ended = true;
                }
            }
            HtmlTag::Summary { closing: true } => {
                if matches!(self.summary, Some(Summary::Title { .. })) {
                    self.html_row_ended = true;
                }
                self.close_summary();
            }
            HtmlTag::Empty => {}
        }
    }

    /// End the current row for a block-level HTML tag, outside a table. The
    /// new row takes the place of any `<br>` still waiting.
    pub(super) fn end_html_row(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.html_breaks = 0;
        if self.current_x > self.indent {
            self.end_line();
        }
    }

    /// Prepare to draw visible inline content under
    /// [`MarkdownOptions::html_subset`]: leave the rows before an HTML block
    /// that has drawn nothing yet, take the `<br>` breaks that wait for this
    /// content, and draw the title marker of an open `<summary>` whose title
    /// starts here. Does nothing with the option off or inside a table.
    pub(super) fn before_inline_content(&mut self, buffer: &mut OptimizedBuffer) {
        if !self.options.html_subset || self.table.is_some() {
            return;
        }
        self.html_row_ended = false;
        // A block that draws nothing never gets here, so it takes no rows.
        if self.html_block == Some(false) {
            self.html_block = Some(true);
            self.open_block(buffer);
        }
        for _ in 0..std::mem::take(&mut self.html_breaks) {
            self.hard_break(buffer);
        }
        if self.summary == Some(Summary::Waiting) {
            self.summary = Some(Summary::Title {
                indent: self.indent,
            });
            self.draw_run(buffer, SUMMARY_MARKER, self.style.list_bullet);
            // The title's wrapped rows line up after the marker.
            self.indent = self.current_x;
            self.pending_space = false;
        }
    }

    /// Close the open `<summary>`, if any. A title that was drawn keeps the
    /// row it ends on to itself.
    pub(super) fn close_summary(&mut self) {
        if let Some(Summary::Title { indent }) = self.summary.take() {
            self.indent = indent;
            self.end_line();
        }
    }

    /// Close the inline HTML state of a block at its boundary, under
    /// [`MarkdownOptions::html_subset`], so that a `<br>` or `<kbd>` left
    /// open in one block does not reach the next.
    ///
    /// A `<summary>` whose title has been drawn closes too. One that has
    /// drawn nothing stays open, since its title can be the next block: a
    /// `<summary>` on a line of its own, then a paragraph. The event loop
    /// drops it at a block that cannot hold its title, as
    /// [`ends_summary_wait`] decides.
    pub(super) fn close_inline_html(&mut self) {
        self.html_breaks = 0;
        self.html_row_ended = false;
        self.kbd_depth = 0;
        if matches!(self.summary, Some(Summary::Title { .. })) {
            self.close_summary();
        }
    }

    /// Number of the footnote `label`: the number it already has, or the
    /// next one when the label is new to this render. Labels are compared
    /// with Unicode case folding, as the parser matches them.
    pub(super) fn footnote_number(&mut self, label: &str) -> usize {
        let next = self.footnote_numbers.len().saturating_add(1);
        self.footnote_numbers
            .entry(UniCase::new(label.to_owned()))
            .or_insert(FootnoteLabel {
                number: next,
                defined: false,
            })
            .number
    }

    /// Draw a footnote reference as `[n]` in the link style, joined to the
    /// text before it unless the source had whitespace there.
    pub(super) fn write_footnote_reference(&mut self, buffer: &mut OptimizedBuffer, label: &str) {
        let marker = format!("[{}]", self.footnote_number(label));
        let style = self.current_style.merge(self.style.link);
        if self.table.is_some() {
            self.capture_cell_text(&marker, style, true, None);
            return;
        }
        self.write_inline_unit(buffer, &marker, style);
    }

    /// Draw `text` as one inline unit at the cursor.
    ///
    /// The unit takes the space left pending by the text before it, or moves
    /// to the next row when it does not fit after that space. Whatever
    /// follows with no whitespace in the source joins it.
    pub(super) fn write_inline_unit(
        &mut self,
        buffer: &mut OptimizedBuffer,
        text: &str,
        style: Style,
    ) {
        self.before_inline_content(buffer);
        let lead = u32::from(self.pending_space && self.current_x > self.indent);
        let text_width = u64::try_from(display_width(text)).unwrap_or(u64::MAX);
        if self.current_x > self.indent
            && u64::from(self.current_x)
                .saturating_add(u64::from(lead))
                .saturating_add(text_width)
                > u64::from(self.right_edge)
        {
            self.newline(buffer);
        } else if lead != 0 {
            self.draw_run(buffer, " ", self.pending_space_style);
        }
        self.pending_space = false;
        self.draw_wrapped_word(buffer, text, style);
    }
}

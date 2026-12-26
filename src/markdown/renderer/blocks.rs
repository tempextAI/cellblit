use super::{
    Alignment, Cell, CellWord, CodeBlockCapture, Cow, LineState, LinkPool, MarkdownRenderer,
    MarkdownTableStyle, OptimizedBuffer, Range, Style, TableCapture, TableLook, TableRule,
    TextAttributes, autolink_destination, autolink_match, break_wide_words, display_width,
    grapheme_indices, graphemes, link_with_destination, text_width, tokenizers,
};
impl MarkdownRenderer {
    /// Draw a captured code block: one buffer row per source line.
    ///
    /// When the fence names a language we have a tokenizer for, each line is
    /// tokenized and painted in the theme's colors; anything else is painted
    /// plainly. Lines are never reflowed — indentation and blank lines carry
    /// meaning in code. A line wider than the view is cut off at the right
    /// edge, or continued on the next row with
    /// [`MarkdownOptions::wrap_code_blocks`].
    /// Draw a captured code block; with `plain`, without its tokenizer.
    pub(super) fn draw_code_block(
        &mut self,
        buffer: &mut OptimizedBuffer,
        block: &CodeBlockCapture,
        plain: bool,
    ) {
        let tokenizer = if plain {
            None
        } else if self.universal_code_fallback {
            tokenizers().for_fence_info_or_auto(&block.info)
        } else {
            tokenizers().for_fence_info(&block.info)
        };
        let base = self.style.code_block;
        let left = self.indent;
        let mut state = LineState::Normal;
        let mut drawn = false;

        let label = self.code_block_label(&block.info);
        let mut first_row = None;

        for line in block.text.lines() {
            drawn = true;
            self.mark_block_row(self.current_y);
            self.draw_quote_bars(buffer, self.current_y);
            self.fill_code_row(buffer, self.current_y);
            let row = self.current_y;
            let mut x = left;
            let mut cursor = 0usize;
            if let Some(tokenizer) = tokenizer {
                let (tokens, next) = tokenizer.tokenize_line(line, state);
                state = next;
                for token in tokens {
                    let start = token.start.max(cursor);
                    let (Some(gap), Some(body)) =
                        (line.get(cursor..start), line.get(start..token.end))
                    else {
                        // A tokenizer that reports a range we cannot slice is
                        // not a reason to lose the line; draw the rest plainly.
                        break;
                    };
                    x = self.draw_code_span(buffer, x, gap, base);
                    x = self.draw_code_span(
                        buffer,
                        x,
                        body,
                        base.merge(
                            *self
                                .style
                                .code_theme
                                .style_for_language(tokenizer.name(), token.kind),
                        ),
                    );
                    cursor = token.end;
                }
            }
            if let Some(rest) = line.get(cursor..) {
                x = self.draw_code_span(buffer, x, rest, base);
            }
            if first_row.is_none() {
                first_row = Some(row);
                if let Some(label) = label {
                    self.draw_code_label(buffer, row, x, label);
                }
            }
            self.current_y = self.current_y.saturating_add(1);
        }

        self.current_x = self.indent;
        // An empty block that opens a footnote definition leaves the
        // marker's row in use, so the next block does not draw over it.
        if drawn {
            self.line_used = false;
        }
    }

    /// The language label for a code block with the given fence info: the
    /// first word, split as the highlighter splits it and also at `}`, in the
    /// case written, with one leading `.` removed, so a Pandoc-style
    /// `{.rust}` fence shows `rust`. `None` when the panel is off or no word
    /// is left, as for indented blocks, display math, and a bare `.`.
    pub(super) fn code_block_label<'a>(&self, info: &'a str) -> Option<&'a str> {
        if !self.code_block_panel {
            return None;
        }
        let word = info
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '{' | '}'))
            .find(|part| !part.is_empty())?;
        let word = word.strip_prefix('.').unwrap_or(word);
        (!word.is_empty()).then_some(word)
    }

    /// Draw a code block's language label right-aligned on its first row.
    ///
    /// `row` is the first row and `end` the column after the first source
    /// line. The label is drawn whole only when that line stayed on its row
    /// and one blank column separates it from the label; otherwise nothing
    /// is drawn.
    pub(super) fn draw_code_label(
        &self,
        buffer: &mut OptimizedBuffer,
        row: u32,
        end: u32,
        label: &str,
    ) {
        if self.current_y != row {
            return;
        }
        self.reserve(buffer, row);
        if row >= buffer.height() {
            return;
        }
        let width = u32::try_from(display_width(label)).unwrap_or(u32::MAX);
        if end.saturating_add(1).saturating_add(width) > self.right_edge {
            return;
        }
        let x = self.right_edge.saturating_sub(width);
        buffer.draw_text(
            x,
            row,
            label,
            self.style.code_block.with_attributes(TextAttributes::DIM),
        );
    }

    /// Fill row `y` of a code block from its left edge to the right edge
    /// with the code block background, when the panel is on and that style
    /// has a background. Columns left of the block, such as quote bars and
    /// the margin, keep their own colours.
    pub(super) fn fill_code_row(&self, buffer: &mut OptimizedBuffer, y: u32) {
        if !self.code_block_panel {
            return;
        }
        let Some(bg) = self.style.code_block.bg else {
            return;
        };
        let width = self.right_edge.saturating_sub(self.indent);
        self.reserve(buffer, y);
        buffer.fill_rect(self.indent, y, width, 1, bg);
    }

    /// Paint one styled span of a code line, clipped at the right edge, or
    /// continued on the next rows with [`MarkdownOptions::wrap_code_blocks`].
    /// Returns the column after the span.
    pub(super) fn draw_code_span(
        &mut self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        text: &str,
        style: Style,
    ) -> u32 {
        if self.options.wrap_code_blocks {
            return self.draw_code_span_wrapped(buffer, x, text, style);
        }
        if text.is_empty() || x >= self.right_edge {
            return x;
        }
        let width = u32::try_from(display_width(text)).unwrap_or(u32::MAX);
        self.reserve(buffer, self.current_y);
        if x < buffer.width() && self.current_y < buffer.height() {
            buffer.draw_text(x, self.current_y, text, style);
        }
        x.saturating_add(width)
    }

    /// Paint one styled span of a code line, moving to the next row, back at
    /// the block's left edge, whenever the next grapheme would pass the right
    /// edge. Returns the column after the span on the row it ends on.
    ///
    /// Each pass either draws at least one grapheme or moves to a fresh row,
    /// and a fresh row always takes at least one grapheme, so the loop ends
    /// after at most two passes per grapheme.
    pub(super) fn draw_code_span_wrapped(
        &mut self,
        buffer: &mut OptimizedBuffer,
        mut x: u32,
        text: &str,
        style: Style,
    ) -> u32 {
        let left = self.indent;
        let mut rest = text;
        while !rest.is_empty() {
            let room = self.right_edge.saturating_sub(x);
            let mut end = 0usize;
            let mut used = 0u32;
            for (index, grapheme) in grapheme_indices(rest) {
                let width = text_width(grapheme);
                if used.saturating_add(width) > room {
                    break;
                }
                used = used.saturating_add(width);
                end = index.saturating_add(grapheme.len());
            }
            if end == 0 {
                if x > left {
                    // Nothing more fits on this row.
                    self.current_y = self.current_y.saturating_add(1);
                    self.draw_quote_bars(buffer, self.current_y);
                    self.fill_code_row(buffer, self.current_y);
                    x = left;
                    continue;
                }
                // A grapheme wider than the whole row: draw it alone and let
                // the buffer clip it.
                let Some(first) = graphemes(rest).next() else {
                    break;
                };
                end = first.len();
                used = text_width(first);
            }
            let (piece, tail) = rest.split_at(end);
            self.reserve(buffer, self.current_y);
            if x < buffer.width() && self.current_y < buffer.height() {
                buffer.draw_text(x, self.current_y, piece, style);
            }
            x = x.saturating_add(used);
            rest = tail;
        }
        x
    }

    pub(super) fn write_rule(
        &mut self,
        buffer: &mut OptimizedBuffer,
        markdown: &str,
        source: &Range<usize>,
    ) {
        self.end_line();
        // With block spacing the gap before the rule replaces the blank row a
        // rule otherwise adds above itself.
        if self.options.upstream_block_layout {
            self.open_separated_block(buffer);
        } else if self.options.block_spacing {
            self.open_block(buffer);
        } else {
            self.current_y = self.current_y.saturating_add(1);
        }
        self.mark_block_row(self.current_y);
        self.draw_quote_bars(buffer, self.current_y);
        self.reserve(buffer, self.current_y);
        if self.current_y < buffer.height() {
            let end = self
                .right_edge
                .saturating_sub(self.style.margin)
                .min(buffer.width());
            for col in self.quote_content_column().max(self.left())..end {
                buffer.set_blended(
                    col,
                    self.current_y,
                    Cell::new(self.style.rule_char, self.style.rule_style),
                );
            }
        }
        self.current_y = self.current_y.saturating_add(1);
        if self.options.upstream_block_layout {
            self.close_source_block(markdown, source, 1);
        }
    }

    pub(super) fn newline(&mut self, _buffer: &mut OptimizedBuffer) {
        if let Some(table) = self.table.as_mut() {
            // Inside a cell a soft break is just a word separator; the cursor
            // must not move while the table is still being captured.
            table.join_next = false;
            return;
        }
        self.current_y = self.current_y.saturating_add(1);
        self.current_x = self.indent;
        self.line_used = false;
    }

    /// Finish the current row if anything was painted on it.
    ///
    /// Blocks that produced no output must not leave a blank row behind, and a
    /// block that did must not be overwritten by the next one.
    pub(super) fn end_line(&mut self) {
        if self.line_used {
            self.current_y = self.current_y.saturating_add(1);
            self.line_used = false;
        }
        self.current_x = self.indent;
    }

    /// Append text to the cell currently being captured.
    ///
    /// `split` breaks the text into wrappable words; code spans pass `false`
    /// so they stay a single unbreakable unit.
    pub(super) fn capture_cell_text(
        &mut self,
        text: &str,
        style: Style,
        split: bool,
        mut links: Option<&mut LinkPool>,
    ) {
        // Resolve autolink styling before borrowing the table, since the table
        // borrow and `self.options`/`self.style` cannot be held at once.
        let autolink = self.options.gfm_autolinks && self.link_depth == 0;
        let link = self.style.link;
        let max_link_bytes = self.max_link_destination_bytes;
        let Some(table) = self.table.as_mut() else {
            return;
        };
        let Some(cell) = table.rows.last_mut().and_then(|row| row.last_mut()) else {
            return;
        };

        let leading_space = text.starts_with(|c: char| c.is_ascii_whitespace());
        let trailing_space = text.ends_with(|c: char| c.is_ascii_whitespace());
        let pieces: Vec<&str> = if split {
            text.split(|c: char| c.is_ascii_whitespace())
                .filter(|word| !word.is_empty())
                .collect()
        } else if text.is_empty() {
            Vec::new()
        } else {
            vec![text]
        };

        if pieces.is_empty() {
            if leading_space {
                table.join_next = false;
            }
            return;
        }

        for (index, piece) in pieces.iter().enumerate() {
            let joins_previous = index == 0 && table.join_next && !leading_space;
            // The whole piece takes the link style, as it always has; only the
            // autolink itself, without trailing punctuation, is the destination.
            let piece_style = match autolink.then(|| autolink_match(piece)).flatten() {
                Some((end, kind)) => {
                    let link_style = match (links.as_deref_mut(), piece.get(..end)) {
                        (Some(pool), Some(target)) => link_with_destination(
                            link,
                            pool,
                            &autolink_destination(target, kind),
                            max_link_bytes,
                        ),
                        _ => link,
                    };
                    style.merge(link_style)
                }
                None => style,
            };
            match cell.last_mut() {
                Some(last) if joins_previous => last.join(piece, piece_style),
                _ => cell.push(CellWord {
                    text: (*piece).to_string(),
                    style: piece_style,
                    width: u32::try_from(display_width(piece)).unwrap_or(u32::MAX),
                    link_runs: Vec::new(),
                }),
            }
        }
        table.join_next = !trailing_space;
    }

    /// What a table draws, from the layout flags and then the table options.
    pub(super) fn table_look(&self) -> TableLook {
        let options = &self.table_options;
        let mut look = TableLook {
            outer: self.options.table_outer_border,
            vertical: true,
            header_rule: self.options.table_header_rule || self.options.upstream_block_layout,
            frame_rules: self.options.upstream_block_layout,
            row_rules: self.options.table_row_rules,
            padding: u32::from(self.options.table_cell_padding),
            width_mode: options.width_mode,
            column_fitter: options.column_fitter,
            chars: TableLook::chars_of(options.border_style.unwrap_or_default()),
            border_color: options.border_color,
        };
        if options.style.is_some() || options.borders.is_some() || options.outer_border.is_some() {
            let grid =
                options.style.unwrap_or(MarkdownTableStyle::Grid) == MarkdownTableStyle::Grid;
            let borders = options.borders.unwrap_or(grid);
            look.vertical = borders;
            look.header_rule = borders;
            look.frame_rules = borders;
            look.row_rules = borders && self.options.table_row_rules;
            look.outer = options.outer_border.unwrap_or(borders);
        }
        if let Some(padding) = options.cell_padding_x {
            look.padding = padding;
        }
        look
    }

    /// Draw a captured table: size the columns, wrap each cell, then paint.
    ///
    /// Every cell is followed by a `│` separator. With
    /// [`MarkdownOptions::table_cell_padding`] a blank column stands before
    /// every separator and after every one but the last.
    pub(super) fn draw_table(&mut self, buffer: &mut OptimizedBuffer, table: &TableCapture) {
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        let left = self.indent;
        let available = self.right_edge.saturating_sub(left);
        if columns == 0 || available == 0 {
            return;
        }
        let look = self.table_look();
        let padding = look.padding;
        let outer = look.outer;
        let column_count = u32::try_from(columns).unwrap_or(u32::MAX);
        // One separator per column, plus the blank columns around them; a
        // closed left edge adds its bar and the padding after it.
        let left_edge = if outer { padding.saturating_add(1) } else { 0 };
        let separators = column_count
            .saturating_add(
                padding.saturating_mul(column_count.saturating_mul(2).saturating_sub(1)),
            )
            .saturating_add(left_edge);
        let widths = Self::column_widths(table, columns, available, separators, look);
        let break_words = self.options.break_long_words_in_tables;

        let mut y = self.current_y;
        self.mark_block_row(y);
        if look.frame_rules {
            self.draw_quote_bars(buffer, y);
            self.draw_header_rule(buffer, left, y, &widths, look, TableRule::Top);
            y = y.saturating_add(1);
        }
        for (row_index, row) in table.rows.iter().enumerate() {
            let cells: Vec<Cow<'_, [CellWord]>> = (0..columns)
                .map(|col| {
                    let words = row.get(col).map_or(&[][..], Vec::as_slice);
                    if break_words {
                        break_wide_words(words, widths[col])
                    } else {
                        Cow::Borrowed(words)
                    }
                })
                .collect();
            let wrapped: Vec<Vec<(usize, usize)>> = (0..columns)
                .map(|col| Self::wrap_cell(&cells[col], widths[col]))
                .collect();
            let height = wrapped.iter().map(Vec::len).max().unwrap_or(1).max(1);

            for line in 0..height {
                self.reserve(buffer, y);
                self.draw_quote_bars(buffer, y);
                if outer {
                    buffer.set(
                        left,
                        y,
                        look.border_cell(TableLook::VERTICAL, self.style.body),
                    );
                }
                let mut x = left.saturating_add(left_edge);
                for col in 0..columns {
                    if x >= buffer.width() {
                        break;
                    }
                    if let Some(&(start, end)) = wrapped[col].get(line) {
                        let align = table
                            .alignments
                            .get(col)
                            .copied()
                            .unwrap_or(Alignment::None);
                        let words = cells[col].get(start..end).unwrap_or_default();
                        Self::draw_cell_line(buffer, x, y, widths[col], words, align);
                    }
                    x = x.saturating_add(widths[col]).saturating_add(padding);
                    if look.vertical {
                        buffer.set(x, y, look.border_cell(TableLook::VERTICAL, self.style.body));
                    }
                    x = x.saturating_add(1);
                    if col.saturating_add(1) < columns {
                        x = x.saturating_add(padding);
                    }
                }
                y = y.saturating_add(1);
            }

            if row_index == 0 && look.header_rule && (table.rows.len() > 1 || !look.frame_rules) {
                self.draw_quote_bars(buffer, y);
                let rule = if table.rows.len() > 1 {
                    TableRule::Middle
                } else {
                    TableRule::Bottom
                };
                self.draw_header_rule(buffer, left, y, &widths, look, rule);
                y = y.saturating_add(1);
            } else if row_index > 0
                && look.row_rules
                && row_index.saturating_add(1) < table.rows.len()
            {
                self.draw_quote_bars(buffer, y);
                self.draw_header_rule(buffer, left, y, &widths, look, TableRule::Middle);
                y = y.saturating_add(1);
            }
        }
        if look.frame_rules {
            self.draw_quote_bars(buffer, y);
            self.draw_header_rule(buffer, left, y, &widths, look, TableRule::Bottom);
            y = y.saturating_add(1);
        }
        self.current_y = y;
    }

    /// Draw the rule under a table's header row at row `y`: `─` across each
    /// column and its padding, and a junction under each separator that joins
    /// the separator above to the one below, or closes it when no body row
    /// follows.
    pub(super) fn draw_header_rule(
        &self,
        buffer: &mut OptimizedBuffer,
        left: u32,
        y: u32,
        widths: &[u32],
        look: TableLook,
        rule: TableRule,
    ) {
        self.reserve(buffer, y);
        let style = self.style.body;
        let padding = look.padding;
        let mut x = left;
        if look.outer {
            let corner = match rule {
                TableRule::Top => TableLook::TOP_LEFT,
                TableRule::Middle => TableLook::LEFT_T,
                TableRule::Bottom => TableLook::BOTTOM_LEFT,
            };
            buffer.set(x, y, look.border_cell(corner, style));
            x = x.saturating_add(1);
            for column in x..x.saturating_add(padding).min(buffer.width()) {
                buffer.set(column, y, look.border_cell(TableLook::HORIZONTAL, style));
            }
            x = x.saturating_add(padding);
        }
        for (col, &width) in widths.iter().enumerate() {
            if x >= buffer.width() {
                break;
            }
            let last = col.saturating_add(1) == widths.len();
            let run = width.saturating_add(padding);
            for column in x..x.saturating_add(run).min(buffer.width()) {
                buffer.set(column, y, look.border_cell(TableLook::HORIZONTAL, style));
            }
            x = x.saturating_add(run);
            let junction = match (rule, last) {
                (TableRule::Top, false) => TableLook::TOP_T,
                (TableRule::Top, true) => TableLook::TOP_RIGHT,
                (TableRule::Middle, false) => TableLook::CROSS,
                (TableRule::Middle, true) => TableLook::RIGHT_T,
                (TableRule::Bottom, false) => TableLook::BOTTOM_T,
                (TableRule::Bottom, true) => TableLook::BOTTOM_RIGHT,
            };
            buffer.set(x, y, look.border_cell(junction, style));
            x = x.saturating_add(1);
            if !last {
                for column in x..x.saturating_add(padding).min(buffer.width()) {
                    buffer.set(column, y, look.border_cell(TableLook::HORIZONTAL, style));
                }
                x = x.saturating_add(padding);
            }
        }
    }
}

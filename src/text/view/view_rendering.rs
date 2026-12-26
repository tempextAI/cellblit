use super::{
    Cell, CellContent, GraphemeId, LocalSelection, OptimizedBuffer, Rgba, Selection, Style,
    TextBufferView, TextMeasure, VirtualLine, WidthMethod, WrapMode,
    display_width_char_with_method, display_width_with_method, notation_control,
};

#[derive(Clone, Copy)]
struct VirtualLineContext {
    dest_x: i32,
    dest_y: u32,
    align_pad: i64,
    view_row: u32,
    max_col: u32,
    visible_start: i64,
    visible_end: i64,
    method: WidthMethod,
    selection: Option<Selection>,
    local_sel: Option<LocalSelection>,
}

struct LineCursor {
    col: u32,
    global_char_offset: usize,
    global_byte_offset: usize,
    cached_style: Option<(Style, usize)>,
}

#[derive(Clone, Copy)]
struct TabSpan {
    base_style: Style,
    indicator: Option<(char, u32)>,
    spaces_to_next: u32,
    covered_until: u32,
}

struct PreparedGrapheme<'a> {
    text: &'a str,
    notation: Option<char>,
    main_cell: Cell,
    width: usize,
    columns: u32,
    needs_intern: bool,
}

#[derive(Clone, Copy)]
struct GraphemeSpan {
    main_cell: Cell,
    notation: Option<char>,
    span_start: i64,
    span_fits: bool,
    skip_uninterned_head: bool,
}

impl TextBufferView<'_> {
    /// Measure line count and max width for a given viewport size.
    #[must_use]
    pub fn measure_for_dimensions(&self, width: u32, _height: u32) -> TextMeasure {
        let wrap_width = self.effective_wrap_width_for(Some(width.max(1)));
        if wrap_width == self.effective_wrap_width() {
            let cache = self.line_cache();
            return TextMeasure {
                line_count: cache.virtual_lines.len(),
                max_width: cache.info.max_width,
            };
        }
        let virtual_lines = self.build_virtual_lines_for(wrap_width);
        let max_width = virtual_lines
            .iter()
            .map(VirtualLine::painted_width)
            .max()
            .unwrap_or(0);
        TextMeasure {
            line_count: virtual_lines.len(),
            max_width,
        }
    }

    /// Render the view to an output buffer.
    ///
    /// # Grapheme Handling
    ///
    /// Multi-codepoint graphemes (emoji, ZWJ sequences, characters with combining marks)
    /// are interned into the process-wide default grapheme pool, as `draw_text` does
    /// without a pool. [`OptimizedBuffer::cell_text`] with no pool returns their text.
    ///
    /// Use [`render_to_with_pool`] instead to intern into a [`GraphemePool`] you own.
    ///
    /// [`GraphemePool`]: crate::grapheme_pool::GraphemePool
    /// [`render_to_with_pool`]: Self::render_to_with_pool
    pub fn render_to(&self, output: &mut OptimizedBuffer, dest_x: i32, dest_y: i32) {
        self.render_impl(output, dest_x, dest_y, None);
    }

    /// Render the view to an output buffer, interning complex graphemes in the pool.
    ///
    /// # When to Use This Method
    ///
    /// Use this method instead of [`render_to`] when your text contains:
    /// - Emoji (e.g., 👨‍👩‍👧, 🎉)
    /// - Characters with combining marks (e.g., é composed as e + ́)
    /// - ZWJ (Zero-Width Joiner) sequences
    /// - Any multi-codepoint grapheme clusters
    ///
    /// The provided [`GraphemePool`] interns these complex graphemes, allowing them
    /// to be recovered later when generating ANSI output for terminal display.
    ///
    /// # Example
    ///
    /// ```ignore
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    /// let mut output = OptimizedBuffer::new(80, 24);
    /// view.render_to_with_pool(&mut output, &mut pool, 0, 0);
    /// // Graphemes in output cells can now be resolved via pool.get(id)
    /// ```
    ///
    /// [`render_to`]: Self::render_to
    /// [`GraphemePool`]: crate::grapheme_pool::GraphemePool
    pub fn render_to_with_pool(
        &self,
        output: &mut OptimizedBuffer,
        pool: &mut crate::grapheme_pool::GraphemePool,
        dest_x: i32,
        dest_y: i32,
    ) {
        self.render_impl(output, dest_x, dest_y, Some(pool));
    }

    pub(super) fn render_impl(
        &self,
        output: &mut OptimizedBuffer,
        dest_x: i32,
        dest_y: i32,
        mut pool: Option<&mut crate::grapheme_pool::GraphemePool>,
    ) {
        let cache = self.line_cache();
        let virtual_lines = &cache.virtual_lines;
        let start_line = self.scroll_y as usize;
        let end_line = (start_line + self.viewport.height as usize).min(virtual_lines.len());

        for (row_offset, vline_idx) in (start_line..end_line).enumerate() {
            let vline = &virtual_lines[vline_idx];
            // Rows past `i32::MAX` cannot be addressed, so drawing stops there.
            let Some(dest_row) = i32::try_from(row_offset)
                .ok()
                .and_then(|offset| dest_y.checked_add(offset))
            else {
                break;
            };
            if dest_row < 0 {
                continue;
            }
            // We need to re-borrow pool for each iteration if it exists
            // Since Option<&mut T> is not Copy, we need a way to pass it.
            // But we can't easily clone mutable ref.
            // However, render_virtual_line works on one line.
            // We can pass `as_deref_mut`? No, that consumes the option if we are not careful.
            // Actually, we can just pass `pool.as_deref_mut()` to re-borrow.
            self.render_virtual_line(
                output,
                dest_x,
                dest_row as u32,
                vline,
                vline_idx,
                pool.as_deref_mut(),
            );
        }
    }

    pub(super) fn render_virtual_line(
        &self,
        output: &mut OptimizedBuffer,
        dest_x: i32,
        dest_y: u32,
        vline: &VirtualLine,
        virtual_line: usize,
        mut pool: Option<&mut crate::grapheme_pool::GraphemePool>,
    ) {
        let rope = self.buffer.rope();
        let char_start = rope.byte_to_char(vline.byte_start);
        let char_end = rope.byte_to_char(vline.byte_end);
        let slice = rope.slice(char_start..char_end);
        let mut stack_buf = [0u8; 512];
        let line_owned: String;
        let line: &str =
            if let Some(s) = crate::text::rope::borrow_or_copy_rope_slice(slice, &mut stack_buf) {
                s
            } else {
                line_owned = slice.to_string();
                &line_owned
            };

        let ctx = self.virtual_line_context(output, dest_x, dest_y, virtual_line, vline.pad_cols);
        self.render_continuation_indent_pad(output, ctx, vline.pad_cols);
        let mut cursor = LineCursor {
            col: 0,
            global_char_offset: char_start,
            global_byte_offset: vline.byte_start,
            cached_style: None,
        };

        for grapheme in crate::unicode::graphemes_with_method(line, ctx.method) {
            // Optimization: Stop if we've gone past the viewport
            if cursor.col >= ctx.max_col {
                break;
            }
            if grapheme == "\t" {
                self.render_tab_grapheme(output, ctx, &mut cursor);
            } else {
                self.render_text_grapheme(output, ctx, &mut cursor, grapheme, pool.as_deref_mut());
            }
        }

        self.render_truncation_ellipsis(output, dest_x, dest_y, vline.painted_width());
    }

    fn render_continuation_indent_pad(
        &self,
        output: &mut OptimizedBuffer,
        ctx: VirtualLineContext,
        pad_cols: usize,
    ) {
        if pad_cols == 0 {
            return;
        }
        let default_style = self.buffer.default_style();
        let Some(bg) = default_style.bg.filter(|color| color.a > 0.0) else {
            return;
        };
        let fg = default_style.fg.unwrap_or(Rgba::WHITE);
        let pad_cell = Cell {
            content: CellContent::Char(' '),
            fg,
            bg,
            attributes: crate::style::TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        };
        let pad_start = i64::from(ctx.dest_x) + ctx.align_pad
            - i64::from(self.scroll_x)
            - i64::try_from(pad_cols).unwrap_or(i64::MAX);
        let pad_end = pad_start.saturating_add(i64::try_from(pad_cols).unwrap_or(i64::MAX));
        let draw_start = u32::try_from(pad_start.max(ctx.visible_start)).unwrap_or(u32::MAX);
        let draw_end = u32::try_from(pad_end.min(ctx.visible_end)).unwrap_or(0);
        for x in draw_start..draw_end {
            output.set_blended(x, ctx.dest_y, pad_cell);
        }
    }

    #[inline]
    fn virtual_line_context(
        &self,
        output: &OptimizedBuffer,
        dest_x: i32,
        dest_y: u32,
        virtual_line: usize,
        pad_cols: usize,
    ) -> VirtualLineContext {
        let indent_pad = u32::try_from(pad_cols).unwrap_or(u32::MAX);
        // `scroll_x` can sit near `u32::MAX` after a width override pushes the
        // cursor that far, so the right edge saturates; no column lies past
        // `u32::MAX`.
        let max_col = self
            .scroll_x
            .saturating_add(self.viewport.width)
            .saturating_sub(indent_pad);
        // Every write stays inside the viewport rectangle and the output
        // buffer: the screen columns [visible_start, visible_end). Tab cells
        // and grapheme spans obey the same bounds.
        let visible_start = i64::from(dest_x.max(0));
        let visible_end =
            (i64::from(dest_x) + i64::from(self.viewport.width)).min(i64::from(output.width()));

        VirtualLineContext {
            dest_x,
            dest_y,
            align_pad: i64::from(self.alignment_pad_for_line(virtual_line))
                .saturating_add(i64::from(indent_pad)),
            view_row: virtual_line.saturating_sub(self.scroll_y as usize) as u32,
            max_col,
            visible_start,
            visible_end,
            method: self.buffer.width_method(),
            selection: self.effective_selection(),
            local_sel: self.local_selection,
        }
    }

    #[inline]
    fn cached_style_at(&self, cursor: &mut LineCursor) -> Style {
        if let Some((style, end)) = cursor.cached_style
            && cursor.global_byte_offset < end
        {
            return style;
        }
        let run = self.buffer.style_run_at(cursor.global_byte_offset);
        cursor.cached_style = Some(run);
        run.0
    }

    #[inline]
    fn styled_continuation(main: Cell) -> Cell {
        let mut cell = Cell::continuation(main.bg);
        cell.fg = main.fg;
        cell.fg_intent = main.fg_intent;
        cell.bg_intent = main.bg_intent;
        cell.attributes = main.attributes;
        cell
    }

    #[inline]
    fn styled_blank(main: Cell) -> Cell {
        // Upstream PR #1838: half-clipped wide glyphs draw as styled spaces in
        // every visible cell while keeping later columns aligned.
        let mut blank = Cell::clear(main.bg);
        blank.content = CellContent::Char(' ');
        blank.fg = main.fg;
        blank.fg_intent = main.fg_intent;
        blank.bg_intent = main.bg_intent;
        blank.attributes = main.attributes;
        blank
    }

    #[inline]
    fn apply_local_selection(cell: &mut Cell, ctx: VirtualLineContext, screen_col: i64) {
        let Some(local) = ctx.local_sel else {
            return;
        };
        let (min_x, min_y, max_x, max_y) = local.normalized();
        let view_col = u32::try_from(screen_col - i64::from(ctx.dest_x)).unwrap_or(u32::MAX);
        if view_col >= min_x && view_col <= max_x && ctx.view_row >= min_y && ctx.view_row <= max_y
        {
            cell.apply_style(local.style);
        }
    }

    fn render_tab_grapheme(
        &self,
        output: &mut OptimizedBuffer,
        ctx: VirtualLineContext,
        cursor: &mut LineCursor,
    ) {
        let tab_width = self.buffer.tab_width().max(1) as u32;
        let spaces_to_next = tab_width - (cursor.col % tab_width);
        // Get the actual style at this position (preserves syntax highlighting)
        let base_style = self.cached_style_at(cursor);
        // The indicator's display width decides how it is drawn, as
        // upstream `drawTextBuffer` does (c1bb64ba): one column draws
        // in the tab's first cell, a wide indicator draws whole only
        // where the tab and the viewport both hold it, and anything
        // else leaves the tab blank.
        let indicator = self.tab_indicator.map(|ch| {
            let width = display_width_char_with_method(ch, ctx.method);
            (ch, u32::try_from(width).unwrap_or(u32::MAX))
        });
        let mut tab = TabSpan {
            base_style,
            indicator,
            spaces_to_next,
            covered_until: 0,
        };

        for space_idx in 0..spaces_to_next {
            // Optimization: Skip if before scroll position
            if i64::from(cursor.col) + ctx.align_pad < i64::from(self.scroll_x) {
                cursor.col = cursor.col.saturating_add(1);
                continue;
            }
            // Stop if we hit the edge (tab might straddle the edge)
            if cursor.col >= ctx.max_col {
                break;
            }

            // Computed in i64 like the grapheme span below: an
            // override can push `col` and `scroll_x` past `i32::MAX`.
            // A column outside the viewport or the output buffer is
            // not drawn.
            let screen_col = i64::from(cursor.col) - i64::from(self.scroll_x)
                + i64::from(ctx.dest_x)
                + ctx.align_pad;
            if (ctx.visible_start..ctx.visible_end).contains(&screen_col)
                && let Ok(x) = u32::try_from(screen_col)
            {
                self.write_tab_cell(output, ctx, &mut tab, space_idx, screen_col, x);
                Self::apply_tab_selection(output, ctx, x, screen_col, cursor.global_char_offset);
            }
            cursor.col = cursor.col.saturating_add(1);
        }
        cursor.global_char_offset += 1;
        cursor.global_byte_offset += 1;
    }

    #[inline]
    fn write_tab_cell(
        &self,
        output: &mut OptimizedBuffer,
        ctx: VirtualLineContext,
        tab: &mut TabSpan,
        space_idx: u32,
        screen_col: i64,
        x: u32,
    ) {
        if space_idx < tab.covered_until {
            return;
        }
        // Tab indicator gets special foreground but preserves background
        let indicator_style = tab.base_style.with_fg(self.tab_indicator_color);
        match tab.indicator {
            Some((ch, 1)) if space_idx == 0 => {
                output.set(x, ctx.dest_y, Cell::new(ch, indicator_style));
            }
            Some((ch, width))
                if space_idx == 0
                    && width > 1
                    && width <= tab.spaces_to_next
                    && screen_col + i64::from(width) <= ctx.visible_end =>
            {
                let main = Cell::new(ch, indicator_style);
                output.set(x, ctx.dest_y, main);
                for offset in 1..width {
                    output.set(x + offset, ctx.dest_y, Self::styled_continuation(main));
                }
                tab.covered_until = width;
            }
            _ => output.set(x, ctx.dest_y, Cell::new(' ', tab.base_style)),
        }
    }

    #[inline]
    fn apply_tab_selection(
        output: &mut OptimizedBuffer,
        ctx: VirtualLineContext,
        x: u32,
        screen_col: i64,
        global_char_offset: usize,
    ) {
        if let Some(sel) = ctx.selection
            && sel.contains(global_char_offset)
            && let Some(cell) = output.get_mut(x, ctx.dest_y)
        {
            cell.apply_style(sel.style);
        }
        if ctx.local_sel.is_some()
            && let Some(cell) = output.get_mut(x, ctx.dest_y)
        {
            // The padded column is visible at this scroll offset.
            Self::apply_local_selection(cell, ctx, screen_col);
        }
    }

    #[inline]
    fn classify_grapheme(
        &self,
        grapheme: &str,
        method: WidthMethod,
    ) -> (Option<char>, CellContent, usize, bool) {
        // An editor shows a control as one printable notation glyph per
        // cell (upstream `drawTextBuffer`, 542275a3).
        let notation = notation_control(grapheme, self.buffer.control_notation());
        let (content, width, needs_intern) = if let Some(ch) = notation {
            (
                CellContent::Char(crate::unicode::control_notation_glyph(ch, 0)),
                crate::unicode::control_notation_width(ch),
                false,
            )
        } else if let Some(ch) = crate::unicode::sole_char(grapheme) {
            let w = display_width_char_with_method(ch, method);
            (CellContent::Char(ch), w, false)
        } else {
            let w = display_width_with_method(grapheme, method);
            // Defer interning (into either caller pool or process default pool)
            // until the head cell is known to be visible and unclipped so
            // clipped or blanked clusters never leak pool references (#1838).
            let cached = u8::try_from(w).unwrap_or(u8::MAX);
            (
                CellContent::Grapheme(GraphemeId::placeholder(cached)),
                w,
                true,
            )
        };
        (notation, content, width, needs_intern)
    }

    fn render_text_grapheme(
        &self,
        output: &mut OptimizedBuffer,
        ctx: VirtualLineContext,
        cursor: &mut LineCursor,
        grapheme: &str,
        pool: Option<&mut crate::grapheme_pool::GraphemePool>,
    ) {
        let style = self.cached_style_at(cursor);
        let (notation, content, width, needs_intern) = self.classify_grapheme(grapheme, ctx.method);
        // Columns this grapheme occupies, saturated to the `u32`
        // coordinate range. A character-width override can make `width`
        // any `usize`.
        let columns = crate::buffer::cluster_columns(width);

        // Optimization: Skip if completely before scroll position
        if i64::from(cursor.col.saturating_add(columns)) + ctx.align_pad <= i64::from(self.scroll_x)
        {
            cursor.col = cursor.col.saturating_add(columns);
            cursor.global_char_offset += grapheme.chars().count();
            cursor.global_byte_offset += grapheme.len();
            return;
        }

        let mut main_cell = Cell {
            content,
            fg: style.fg.unwrap_or(Rgba::WHITE),
            bg: style.bg.unwrap_or(Rgba::TRANSPARENT),
            attributes: style.attributes,
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        };
        // Apply global selection style once
        if let Some(sel) = ctx.selection
            && sel.contains(cursor.global_char_offset)
        {
            main_cell.apply_style(sel.style);
        }

        let prepared = PreparedGrapheme {
            text: grapheme,
            notation,
            main_cell,
            width,
            columns,
            needs_intern,
        };
        self.draw_grapheme_span(output, ctx, cursor.col, prepared, pool);

        cursor.col = cursor.col.saturating_add(columns);
        cursor.global_char_offset += grapheme.chars().count();
        cursor.global_byte_offset += grapheme.len();
    }

    #[inline]
    fn try_intern_grapheme(
        grapheme: &str,
        width: usize,
        pool: Option<&mut crate::grapheme_pool::GraphemePool>,
    ) -> Option<GraphemeId> {
        if let Some(pool) = pool {
            pool.try_intern_with_width(grapheme, width)
        } else {
            crate::grapheme_pool::try_intern_default_with_width(grapheme, width)
        }
    }

    #[inline]
    fn grapheme_span_cell(span: GraphemeSpan, screen_col: i64) -> Option<Cell> {
        if !span.span_fits {
            return Some(Self::styled_blank(span.main_cell));
        }
        if screen_col == span.span_start {
            if span.skip_uninterned_head {
                // The head holds an uninterned placeholder, and `set`
                // would not store it anyway.
                return None;
            }
            return Some(span.main_cell);
        }
        if let Some(ch) = span.notation {
            let index = usize::try_from(screen_col - span.span_start).unwrap_or(usize::MAX);
            let mut c = span.main_cell;
            c.content = CellContent::Char(crate::unicode::control_notation_glyph(ch, index));
            return Some(c);
        }
        // Continuation cell - ensure it carries background/style
        Some(Self::styled_continuation(span.main_cell))
    }

    fn draw_grapheme_span(
        &self,
        output: &mut OptimizedBuffer,
        ctx: VirtualLineContext,
        col: u32,
        mut prepared: PreparedGrapheme<'_>,
        pool: Option<&mut crate::grapheme_pool::GraphemePool>,
    ) {
        // Draw parts (main + continuations). The span is computed in i64
        // so a start off the left edge or an end far past the right edge
        // is exact; the span is [span_start, span_end).
        let span_start =
            i64::from(col) - i64::from(self.scroll_x) + i64::from(ctx.dest_x) + ctx.align_pad;
        let span_end = span_start + i64::from(prepared.columns);

        // A wide cluster that cannot fit all of its cells inside
        // [visible_start, visible_end) is blanked instead of leaving a
        // torn head at the edge, the same rule `draw_text` applies
        // (upstream PR #1006; ). The writable
        // columns form one interval, so the fit test is two comparisons
        // and the loop visits only the writable part of the span: its
        // work is bounded by the viewport width, not by `width`.
        let draw_start = u32::try_from(span_start.max(ctx.visible_start)).unwrap_or(u32::MAX);
        let draw_end = u32::try_from(span_end.min(ctx.visible_end)).unwrap_or(0);
        let all_visible = prepared.columns <= 1
            || (draw_start..draw_end).all(|cx| output.is_visible(cx, ctx.dest_y));
        let mut span_fits =
            span_start >= ctx.visible_start && span_end <= ctx.visible_end && all_visible;

        // Intern only when the head cell will be written, so skipped,
        // blanked and clipped clusters take no reference in either a caller
        // pool or the process default pool. If the pool is full, blank the
        // span instead.
        let head_visible = output.is_visible(draw_start, ctx.dest_y);
        if prepared.needs_intern && span_fits && draw_start < draw_end && head_visible {
            match Self::try_intern_grapheme(prepared.text, prepared.width, pool) {
                Some(id) => prepared.main_cell.content = CellContent::Grapheme(id),
                None => span_fits = false,
            }
        }

        let span = GraphemeSpan {
            main_cell: prepared.main_cell,
            notation: prepared.notation,
            span_start,
            span_fits,
            skip_uninterned_head: prepared.needs_intern && !head_visible,
        };
        for x in draw_start..draw_end {
            let screen_col = i64::from(x);
            let Some(mut cell) = Self::grapheme_span_cell(span, screen_col) else {
                continue;
            };
            // Apply local selection per-column. `x >= dest_x` here, so
            // the view column is never negative.
            Self::apply_local_selection(&mut cell, ctx, screen_col);
            output.set(x, ctx.dest_y, cell);
        }
    }

    fn render_truncation_ellipsis(
        &self,
        output: &mut OptimizedBuffer,
        dest_x: i32,
        dest_y: u32,
        line_width: usize,
    ) {
        if !self.truncate || self.wrap_mode != WrapMode::None {
            return;
        }
        // Computed in i64 like the spans above. A width override can make
        // the line width any `usize`; a plain `as i32` would read
        // `usize::MAX` as -1 and drop the ellipsis, and `dest_x` near
        // `i32::MAX` must not overflow.
        let max_cols = i64::from(self.viewport.width);
        if i64::try_from(line_width).unwrap_or(i64::MAX) > max_cols && max_cols > 0 {
            let ellipsis_col = i64::from(dest_x) + (max_cols - 1);
            if let Ok(x) = u32::try_from(ellipsis_col) {
                output.set(x, dest_y, Cell::new('…', self.buffer.default_style()));
            }
        }
    }
}

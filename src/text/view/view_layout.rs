use super::{
    Align, LineCache, LineCacheKey, LineInfo, LocalSelection, RefCell, Rgba, Selection,
    SelectionBehavior, SelectionOccupancy, Style, TextBuffer, TextBufferView, ViewLineCache,
    Viewport, VirtualLine, WidthMethod, WrapIndent, WrapMode, ascii_printable_width,
    cell_selection_end, cluster_width, unwrapped_line_width_for,
};

#[derive(Clone, Copy)]
struct WrapLineParams {
    wrap_mode: WrapMode,
    wrap_indent: WrapIndent,
    first_line_indent: i32,
    preserve_wrap_whitespace: bool,
    wrap_width: usize,
    method: WidthMethod,
    tab_width: usize,
    control_notation: bool,
}

fn compute_first_line_pad(first_line_indent: i32, wrap_width: Option<usize>) -> usize {
    if first_line_indent <= 0 {
        return 0;
    }
    let indent = usize::try_from(first_line_indent).unwrap_or(0);
    if wrap_width.is_some_and(|w| indent >= w) {
        0
    } else {
        indent
    }
}

fn compute_continuation_pad(graphemes: &[(usize, &str)], params: WrapLineParams) -> usize {
    let same_pad = if params.wrap_indent == WrapIndent::Same {
        let mut indent_cols = 0usize;
        let mut has_non_ws = false;
        for &(_, g) in graphemes {
            if g == " " || g == "\t" {
                indent_cols =
                    indent_cols.saturating_add(grapheme_wrap_width(g, indent_cols, params));
            } else {
                has_non_ws = true;
                break;
            }
        }
        if !has_non_ws || indent_cols >= params.wrap_width {
            0
        } else {
            indent_cols
        }
    } else {
        0
    };
    let hanging_pad = if params.first_line_indent < 0 {
        let raw = usize::try_from(params.first_line_indent.unsigned_abs()).unwrap_or(0);
        if raw >= params.wrap_width { 0 } else { raw }
    } else {
        0
    };
    if same_pad > 0 && hanging_pad > 0 {
        let combined = same_pad.saturating_add(hanging_pad);
        if combined < params.wrap_width {
            combined
        } else {
            same_pad.max(hanging_pad)
        }
    } else {
        same_pad.max(hanging_pad)
    }
}

#[inline]
fn grapheme_wrap_width(grapheme: &str, current_width: usize, params: WrapLineParams) -> usize {
    if grapheme == "\t" {
        params.tab_width - (current_width % params.tab_width)
    } else {
        cluster_width(grapheme, params.method, params.control_notation)
    }
}

#[inline]
fn skip_wrap_whitespace(
    graphemes: &[(usize, &str)],
    mut i: usize,
    mut start_byte: usize,
) -> (usize, usize) {
    while i < graphemes.len() {
        let (b, g) = graphemes[i];
        if b < start_byte {
            i += 1;
            continue;
        }
        if g.chars().all(char::is_whitespace) {
            start_byte = b + g.len();
            i += 1;
        } else {
            break;
        }
    }
    (i, start_byte)
}

fn push_wrapped_virtual_lines(
    lines: &mut Vec<VirtualLine>,
    line_idx: usize,
    line_start_byte: usize,
    line: &str,
    params: WrapLineParams,
) {
    let graphemes: Vec<(usize, &str)> =
        crate::unicode::grapheme_indices_with_method(line, params.method).collect();
    let first_line_pad = compute_first_line_pad(params.first_line_indent, Some(params.wrap_width));
    let continuation_pad = compute_continuation_pad(&graphemes, params);
    let mut start_byte = 0usize;
    let mut current_width = 0usize;
    let mut last_break: Option<(usize, usize, usize)> = None; // (break_byte, width, index)
    let mut has_non_ws = false;
    let mut line_pad = first_line_pad;
    let mut active_wrap_width = params.wrap_width.saturating_sub(first_line_pad).max(1);
    let mut i = 0usize;

    while i < graphemes.len() {
        let (byte_idx, grapheme) = graphemes[i];
        if byte_idx < start_byte {
            i += 1;
            continue;
        }

        let g_width = grapheme_wrap_width(grapheme, current_width, params);
        // A width override can make `g_width` any `usize`, so the
        // running width saturates instead of overflowing.
        let next_width = current_width.saturating_add(g_width);
        let has_ws = grapheme.chars().any(char::is_whitespace);
        let is_ws = has_ws && grapheme.chars().all(char::is_whitespace);

        if next_width > active_wrap_width && current_width > 0 {
            // In word-wrap mode, whitespace that overflows the wrap width
            // ends the current visual line before the whitespace and is
            // dropped on the continuation, matching upstream
            // `packages/native/src/text-buffer-view.zig:2442-2451`.
            // Leading indentation on a source line is preserved.
            let (break_byte, break_width, break_index) =
                if params.wrap_mode == WrapMode::Word && !is_ws {
                    last_break.unwrap_or((byte_idx, current_width, i))
                } else {
                    (byte_idx, current_width, i)
                };

            lines.push(VirtualLine {
                source_line: line_idx,
                byte_start: line_start_byte + start_byte,
                byte_end: line_start_byte + break_byte,
                width: break_width,
                is_wrap: start_byte > 0,
                pad_cols: line_pad,
            });

            start_byte = break_byte;
            current_width = 0;
            last_break = None;
            line_pad = continuation_pad;
            active_wrap_width = params.wrap_width.saturating_sub(continuation_pad).max(1);
            i = break_index;
            // Upstream PR #2316 (`fb91cd32`): read-only word-wrap elides
            // overflowing whitespace after non-whitespace content, while
            // editable views (`preserve_wrap_whitespace == true`) keep it on
            // the continuation row so typed spaces and cursor placement stay
            // visible.
            if params.wrap_mode == WrapMode::Word && has_non_ws && !params.preserve_wrap_whitespace
            {
                (i, start_byte) = skip_wrap_whitespace(&graphemes, i, start_byte);
            }
            continue;
        }

        current_width = next_width;
        i += 1;
        if !is_ws {
            has_non_ws = true;
        }

        // Word-wrap break opportunities are recorded only once the
        // grapheme fits within `active_wrap_width`, matching upstream
        // `packages/native/src/text-buffer-view.zig:2414-2460`
        // (whitespace) and PR #1143/PR #1226 (CJK soft-wrap breaks).
        if params.wrap_mode == WrapMode::Word
            && (has_ws
                || graphemes.get(i).is_some_and(|&(_, next)| {
                    crate::unicode::allows_wrap_break_between(grapheme, next)
                }))
        {
            last_break = Some((byte_idx + grapheme.len(), current_width, i));
        }
    }

    // Omit an empty continuation line when trailing whitespace at the
    // end of a source line was dropped after a wrap break (upstream
    // `packages/native/src/text-buffer-view.zig:2724-2739`).
    if start_byte < line.len() {
        lines.push(VirtualLine {
            source_line: line_idx,
            byte_start: line_start_byte + start_byte,
            byte_end: line_start_byte + line.len(),
            width: current_width,
            is_wrap: start_byte > 0,
            pad_cols: line_pad,
        });
    }
}

impl<'a> TextBufferView<'a> {
    /// Create a new view of a text buffer.
    #[must_use]
    pub fn new(buffer: &'a TextBuffer) -> Self {
        Self {
            buffer,
            viewport: Viewport::default(),
            wrap_mode: WrapMode::None,
            wrap_indent: WrapIndent::None,
            first_line_indent: 0,
            preserve_wrap_whitespace: false,
            wrap_width: None,
            scroll_x: 0,
            scroll_y: 0,
            text_align: Align::Start,
            selection_occupancy: SelectionOccupancy::Boundary,
            selection: None,
            local_selection: None,
            tab_indicator: None,
            tab_indicator_color: Rgba::WHITE,
            truncate: false,
            line_cache: RefCell::new(LineCache::cold()),
        }
    }

    /// Start this view with a layout cache carried over from an earlier view
    /// of the same buffer.
    ///
    /// A view is cheap to build but its layout cache is not: every virtual
    /// line of the document is laid out the first time it is needed. A
    /// caller that builds a fresh view every frame — an editor rendering
    /// `40` rows of a `4000`-line file — can hand the cache across frames
    /// with [`take_line_cache`](Self::take_line_cache) and this method. The
    /// cache is keyed by buffer revision, wrap settings, viewport width,
    /// tab width, and width method, so a stale cache is rebuilt, never
    /// reused wrongly.
    #[must_use]
    pub fn with_line_cache(self, cache: ViewLineCache) -> Self {
        *self.line_cache.borrow_mut() = cache.0.unwrap_or_else(LineCache::cold);
        self
    }

    /// Take the layout cache out of this view so the next frame's view can
    /// start warm; see [`with_line_cache`](Self::with_line_cache).
    #[must_use]
    pub fn take_line_cache(self) -> ViewLineCache {
        let cache = self.line_cache.into_inner();
        ViewLineCache(cache.key.is_some().then_some(cache))
    }

    /// Set the viewport.
    #[must_use]
    pub fn viewport(mut self, x: u32, y: u32, width: u32, height: u32) -> Self {
        self.viewport = Viewport::new(x, y, width, height);
        self.clear_line_cache();
        self
    }

    /// Set the wrap mode.
    #[must_use]
    pub fn wrap_mode(mut self, mode: WrapMode) -> Self {
        self.wrap_mode = mode;
        self.clear_line_cache();
        self
    }

    /// Set hanging indentation for soft-wrapped continuation lines
    /// (`anomalyco/opentui` PR #1346).
    #[must_use]
    pub fn wrap_indent(mut self, indent: WrapIndent) -> Self {
        self.wrap_indent = indent;
        self.clear_line_cache();
        self
    }

    /// Set hanging indentation for soft-wrapped continuation lines.
    pub fn set_wrap_indent(&mut self, indent: WrapIndent) {
        if self.wrap_indent != indent {
            self.wrap_indent = indent;
            self.clear_line_cache();
        }
    }

    /// Current hanging indentation mode for soft-wrapped continuation lines.
    #[must_use]
    pub const fn get_wrap_indent(&self) -> WrapIndent {
        self.wrap_indent
    }

    /// Set whether word wrapping keeps trailing spaces that cross the wrap
    /// edge on continuation rows (upstream issue #1789).
    #[must_use]
    pub fn preserve_wrap_whitespace(mut self, preserve: bool) -> Self {
        self.preserve_wrap_whitespace = preserve;
        self.clear_line_cache();
        self
    }

    /// Update whether word wrapping keeps trailing spaces across wrap edges.
    pub fn set_preserve_wrap_whitespace(&mut self, preserve: bool) {
        if self.preserve_wrap_whitespace != preserve {
            self.preserve_wrap_whitespace = preserve;
            self.clear_line_cache();
        }
    }

    /// Whether word wrapping keeps trailing spaces across wrap edges.
    #[must_use]
    pub const fn preserves_wrap_whitespace(&self) -> bool {
        self.preserve_wrap_whitespace
    }

    /// Set first-line indent in cells (positive indents row 0 of each logical
    /// line; negative applies a hanging indent to soft-wrap continuations;
    /// upstream issue #2077).
    #[must_use]
    pub fn first_line_indent(mut self, indent: i32) -> Self {
        self.first_line_indent = indent;
        self.clear_line_cache();
        self
    }

    /// Update the first-line or hanging indent in cells.
    pub fn set_first_line_indent(&mut self, indent: i32) {
        if self.first_line_indent != indent {
            self.first_line_indent = indent;
            self.clear_line_cache();
        }
    }

    /// Current first-line or hanging indent in cells.
    #[must_use]
    pub const fn get_first_line_indent(&self) -> i32 {
        self.first_line_indent
    }

    /// Set explicit wrap width (overrides viewport width when wrapping).
    #[must_use]
    pub fn wrap_width(mut self, width: u32) -> Self {
        self.wrap_width = Some(width);
        self.clear_line_cache();
        self
    }

    /// Set scroll position.
    #[must_use]
    pub fn scroll(mut self, x: u32, y: u32) -> Self {
        self.scroll_x = x;
        self.scroll_y = y;
        self
    }

    /// Set horizontal alignment for each rendered line.
    #[must_use]
    pub fn text_align(mut self, align: Align) -> Self {
        self.text_align = align;
        self
    }

    /// Set how selections occupy their maximum endpoint.
    #[must_use]
    pub fn selection_occupancy(mut self, occupancy: SelectionOccupancy) -> Self {
        self.selection_occupancy = occupancy;
        self
    }

    /// Return the horizontal alignment used for rendered lines.
    #[must_use]
    pub const fn alignment(&self) -> Align {
        self.text_align
    }

    /// Return the selection occupancy policy.
    #[must_use]
    pub const fn occupancy(&self) -> SelectionOccupancy {
        self.selection_occupancy
    }

    /// Return the alignment padding for a virtual line.
    #[must_use]
    pub fn alignment_pad_for_line(&self, virtual_line: usize) -> u32 {
        self.line_cache()
            .virtual_lines
            .get(virtual_line)
            .map_or(0, |line| self.line_alignment_pad(line.painted_width()))
    }

    /// Set tab indicator character and color.
    #[must_use]
    pub fn tab_indicator(mut self, ch: char, color: Rgba) -> Self {
        self.tab_indicator = Some(ch);
        self.tab_indicator_color = color;
        self
    }

    /// Enable or disable truncation.
    #[must_use]
    pub fn truncate(mut self, enabled: bool) -> Self {
        self.truncate = enabled;
        self
    }

    /// Update the viewport position and size in place, matching upstream
    /// `TextBufferView.setViewport`.
    pub fn set_viewport(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.viewport = Viewport::new(x, y, width, height);
        self.clear_line_cache();
    }

    /// Update the viewport width and height while preserving its `(x, y)`
    /// offsets, matching upstream `TextBufferView.setViewportSize`.
    pub fn set_viewport_size(&mut self, width: u32, height: u32) {
        self.viewport.width = width;
        self.viewport.height = height;
        self.clear_line_cache();
    }

    /// Return the current viewport rectangle.
    #[must_use]
    pub const fn viewport_bounds(&self) -> Viewport {
        self.viewport
    }

    /// Update the wrap mode in place, matching upstream `TextBufferView.setWrapMode`.
    pub fn set_wrap_mode(&mut self, mode: WrapMode) {
        self.wrap_mode = mode;
        self.clear_line_cache();
    }

    /// Set or clear an explicit wrap width override in place, matching upstream
    /// `TextBufferView.setWrapWidth(width | null)`.
    pub fn set_wrap_width(&mut self, width: Option<u32>) {
        self.wrap_width = width;
        self.clear_line_cache();
    }

    /// Enable or disable truncation in place, matching upstream
    /// `TextBufferView.setTruncate`.
    pub const fn set_truncate(&mut self, enabled: bool) {
        self.truncate = enabled;
    }

    /// Whether single-line truncation with `'…'` is enabled.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncate
    }

    /// Set or clear the tab indicator character in place, matching upstream
    /// `TextBufferView.setTabIndicator`.
    pub const fn set_tab_indicator(&mut self, indicator: Option<char>) {
        self.tab_indicator = indicator;
    }

    /// Set the tab indicator foreground color in place, matching upstream
    /// `TextBufferView.setTabIndicatorColor`.
    pub const fn set_tab_indicator_color(&mut self, color: Rgba) {
        self.tab_indicator_color = color;
    }

    /// Return the underlying buffer's plain text, matching upstream
    /// `TextBufferView.getPlainText`.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.buffer.to_string()
    }

    /// Set selection.
    pub fn set_selection(&mut self, start: usize, end: usize, style: Style) {
        self.selection = Some(Selection::new(start, end, style));
    }

    /// Return the style of the active character-offset selection, if any.
    #[must_use]
    pub fn selection_style(&self) -> Option<Style> {
        self.selection.map(|selection| selection.style)
    }

    /// Recolor an active selection without moving its endpoints (GH #83 / upstream #2149).
    pub fn set_selection_colors(&mut self, fg: Option<Rgba>, bg: Option<Rgba>) {
        if let Some(selection) = self.selection.as_mut() {
            selection.style.fg = fg;
            selection.style.bg = bg;
        }
        if let Some(local) = self.local_selection.as_mut() {
            local.style.fg = fg;
            local.style.bg = bg;
        }
    }

    /// Clear selection.
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    /// Set a local (viewport) selection.
    pub fn set_local_selection(
        &mut self,
        anchor_x: u32,
        anchor_y: u32,
        focus_x: u32,
        focus_y: u32,
        style: Style,
    ) {
        self.local_selection = Some(LocalSelection::new(
            anchor_x, anchor_y, focus_x, focus_y, style,
        ));
    }

    /// Clear local selection.
    pub fn clear_local_selection(&mut self) {
        self.local_selection = None;
    }

    /// Map a cell relative to the drawn text to a character offset.
    #[must_use]
    pub fn local_selection_offset(&self, x: i32, y: i32) -> Option<usize> {
        let cache = self.line_cache();
        if cache.virtual_lines.is_empty() {
            return Some(0);
        }
        // Upstream compares the unscrolled row with the line count, then
        // clamps the scrolled row to the last line (`coordsToCharOffset`).
        let last_row = i32::try_from(cache.virtual_lines.len().saturating_sub(1)).ok()?;
        if y > last_row {
            return Some(self.buffer.len_chars());
        }
        if y < 0 || x < 0 {
            return Some(0);
        }

        let absolute_y = y.saturating_add(i32::try_from(self.scroll_y).unwrap_or(i32::MAX));
        let row = usize::try_from(absolute_y.clamp(0, last_row)).ok()?;
        let vline = cache.virtual_lines.get(row)?;
        let scroll_x = if self.wrap_mode == WrapMode::None {
            self.scroll_x
        } else {
            0
        };
        // A width override can push `scroll_x` past `i32::MAX`, so the
        // column is computed in `u32` and saturates as in
        // `EditorView::offset_at_cell`. Clamping `scroll_x` to `i32::MAX`
        // would map every cell of the row to one column. `x >= 0` here.
        let absolute_x = u32::try_from(x).ok()?.saturating_add(scroll_x);
        let align_pad = self.line_alignment_pad(vline.painted_width());
        let indent_pad = u32::try_from(vline.pad_cols).unwrap_or(u32::MAX);
        let target_col = usize::try_from(
            absolute_x
                .saturating_sub(align_pad)
                .saturating_sub(indent_pad),
        )
        .unwrap_or(usize::MAX);
        let next_is_same_source = cache
            .virtual_lines
            .get(row + 1)
            .is_some_and(|next| next.source_line == vline.source_line);
        let max_col = if self.selection_occupancy == SelectionOccupancy::Cell
            && next_is_same_source
            && vline.width > 0
        {
            vline.width - 1
        } else {
            vline.width
        };
        let target_col = target_col.min(max_col);
        Some(self.offset_at_cell_in_virtual_line(vline, target_col))
    }

    /// Resolve unexpanded local selection endpoints.
    #[must_use]
    pub fn local_selection_endpoints(
        &self,
        anchor: (i32, i32),
        focus: (i32, i32),
    ) -> Option<(usize, usize)> {
        let line_count = self.line_cache().virtual_lines.len();
        let last_row = i64::try_from(line_count).ok()?.saturating_sub(1);
        if (anchor.1 < 0 && focus.1 < 0)
            || (i64::from(anchor.1) > last_row && i64::from(focus.1) > last_row)
        {
            return None;
        }
        Some((
            self.local_selection_offset(anchor.0, anchor.1)?,
            self.local_selection_offset(focus.0, focus.1)?,
        ))
    }

    /// Expand character endpoints using cell, word, or logical-line behavior.
    #[must_use]
    pub fn selection_range_for(
        &self,
        anchor: usize,
        focus: usize,
        behavior: SelectionBehavior,
    ) -> Option<(usize, usize)> {
        crate::text::selection::selection_range_for(
            self.buffer,
            anchor,
            focus,
            behavior,
            self.selection_occupancy,
        )
    }

    pub(super) fn clear_line_cache(&self) {
        self.line_cache.replace(LineCache::cold());
    }

    pub(super) fn offset_at_cell_in_virtual_line(
        &self,
        vline: &VirtualLine,
        target_col: usize,
    ) -> usize {
        let rope = self.buffer.rope();
        let char_start = rope.byte_to_char(vline.byte_start);
        let char_end = rope.byte_to_char(vline.byte_end);
        let slice = rope.slice(char_start..char_end);
        let mut stack_buf = [0u8; 512];
        let text_owned: String;
        let text: &str =
            if let Some(s) = crate::text::rope::borrow_or_copy_rope_slice(slice, &mut stack_buf) {
                s
            } else {
                text_owned = slice.to_string();
                &text_owned
            };
        let tab_width = self.buffer.tab_width().max(1) as usize;
        let mut column = 0;
        let mut char_offset = char_start;

        for grapheme in crate::unicode::graphemes_with_method(text, self.buffer.width_method()) {
            let width = if grapheme == "\t" {
                tab_width - column % tab_width
            } else {
                cluster_width(
                    grapheme,
                    self.buffer.width_method(),
                    self.buffer.control_notation(),
                )
            };
            // A width override can make `width` any `usize`.
            let next_column = column.saturating_add(width);
            if target_col < next_column {
                return char_offset;
            }
            column = next_column;
            char_offset += grapheme.chars().count();
        }

        char_offset.min(char_end)
    }

    /// Get selected text if any.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.effective_selection()?;
        if sel.is_empty() {
            return None;
        }

        let max = self.buffer.len_chars();
        let start = sel.start.min(max);
        let end = sel.end.min(max);
        if start >= end {
            return None;
        }
        Some(self.buffer.rope().slice(start..end).to_string())
    }

    pub(super) fn effective_selection(&self) -> Option<Selection> {
        let mut selection = self.selection?.normalized();
        if selection.is_empty() || self.selection_occupancy == SelectionOccupancy::Boundary {
            return Some(selection);
        }

        selection.end = cell_selection_end(self.buffer, selection.end);
        Some(selection)
    }

    pub(super) fn line_alignment_pad(&self, line_width: usize) -> u32 {
        let line_width = u32::try_from(line_width).unwrap_or(u32::MAX);
        let spare = self.viewport.width.saturating_sub(line_width);
        match self.text_align {
            Align::Start => 0,
            Align::Center => spare / 2,
            Align::End => spare,
        }
    }

    pub(super) fn effective_wrap_width(&self) -> Option<usize> {
        if self.wrap_mode == WrapMode::None || self.viewport.width == 0 {
            return None;
        }
        let width = self.wrap_width.unwrap_or(self.viewport.width).max(1);
        Some(width as usize)
    }

    pub(super) fn effective_wrap_width_for(&self, width: Option<u32>) -> Option<usize> {
        if self.wrap_mode == WrapMode::None {
            return None;
        }
        let base_width = width.unwrap_or(self.viewport.width);
        if base_width == 0 {
            return None;
        }
        let width = self.wrap_width.unwrap_or(base_width).max(1);
        Some(width as usize)
    }

    pub(super) fn line_cache_key(&self) -> LineCacheKey {
        LineCacheKey {
            wrap_mode: self.wrap_mode,
            wrap_indent: self.wrap_indent,
            first_line_indent: self.first_line_indent,
            preserve_wrap_whitespace: self.preserve_wrap_whitespace,
            wrap_width_override: self.wrap_width,
            viewport_width: self.viewport.width,
            tab_width: self.buffer.tab_width(),
            width_method: self.buffer.width_method(),
            buffer_revision: self.buffer.text_revision(),
        }
    }

    pub(super) fn line_cache(&self) -> std::cell::Ref<'_, LineCache> {
        let key = self.line_cache_key();
        let needs_refresh = self
            .line_cache
            .borrow()
            .key
            .is_none_or(|cache_key| cache_key != key);

        if needs_refresh {
            let virtual_lines = self.build_virtual_lines_for(self.effective_wrap_width());
            let info = Self::line_info_from_virtual_lines(&virtual_lines);
            *self.line_cache.borrow_mut() = LineCache {
                key: Some(key),
                virtual_lines,
                info,
            };
        }

        self.line_cache.borrow()
    }

    pub(super) fn line_info_from_virtual_lines(virtual_lines: &[VirtualLine]) -> LineInfo {
        let len = virtual_lines.len();
        let mut info = LineInfo::default();
        info.starts.reserve_exact(len);
        info.ends.reserve_exact(len);
        info.widths.reserve_exact(len);
        info.sources.reserve_exact(len);
        info.wraps.reserve_exact(len);
        for line in virtual_lines {
            let painted_width = line.painted_width();
            info.starts.push(line.byte_start);
            info.ends.push(line.byte_end);
            info.widths.push(painted_width);
            info.sources.push(line.source_line);
            info.wraps.push(line.is_wrap);
            info.max_width = info.max_width.max(painted_width);
        }
        info
    }

    pub(super) fn build_virtual_lines_for(&self, wrap_width: Option<usize>) -> Vec<VirtualLine> {
        let rope = self.buffer.rope();
        let line_count = rope.len_lines();
        let mut lines = Vec::with_capacity(line_count);
        let method = self.buffer.width_method();
        let tab_width = self.buffer.tab_width().max(1) as usize;
        let mut stack_buf = [0u8; 512];
        let mut running_byte = 0usize;

        for line_idx in 0..line_count {
            let Some(slice) = rope.line(line_idx) else {
                continue;
            };
            let line_start_byte = running_byte;
            running_byte += slice.len_bytes();

            let line_owned: String;
            let raw_line: &str = if let Some(s) =
                crate::text::rope::borrow_or_copy_rope_slice(slice, &mut stack_buf)
            {
                s
            } else {
                line_owned = slice.to_string();
                &line_owned
            };
            let line = raw_line.trim_end_matches('\n').trim_end_matches('\r');

            let first_pad = compute_first_line_pad(self.first_line_indent, wrap_width);
            if line.is_empty() {
                lines.push(VirtualLine {
                    source_line: line_idx,
                    byte_start: line_start_byte,
                    byte_end: line_start_byte,
                    width: 0,
                    is_wrap: false,
                    pad_cols: first_pad,
                });
                continue;
            }

            let Some(wrap_width) = wrap_width else {
                let width = ascii_printable_width(line).unwrap_or_else(|| {
                    unwrapped_line_width_for(
                        line,
                        method,
                        tab_width,
                        self.buffer.control_notation(),
                    )
                });
                lines.push(VirtualLine {
                    source_line: line_idx,
                    byte_start: line_start_byte,
                    byte_end: line_start_byte + line.len(),
                    width,
                    is_wrap: false,
                    pad_cols: first_pad,
                });
                continue;
            };

            if let Some(width) = ascii_printable_width(line) {
                if width.saturating_add(first_pad) <= wrap_width {
                    lines.push(VirtualLine {
                        source_line: line_idx,
                        byte_start: line_start_byte,
                        byte_end: line_start_byte + line.len(),
                        width,
                        is_wrap: false,
                        pad_cols: first_pad,
                    });
                    continue;
                }
            }

            let params = WrapLineParams {
                wrap_mode: self.wrap_mode,
                wrap_indent: self.wrap_indent,
                first_line_indent: self.first_line_indent,
                preserve_wrap_whitespace: self.preserve_wrap_whitespace,
                wrap_width,
                method,
                tab_width,
                control_notation: self.buffer.control_notation(),
            };
            push_wrapped_virtual_lines(&mut lines, line_idx, line_start_byte, line, params);
        }

        lines
    }

    /// Compute visual (wrapped) position for a character offset.
    #[must_use]
    pub fn visual_position_for_offset(&self, char_offset: usize) -> (u32, u32) {
        let rope = self.buffer.rope();
        let byte_offset = rope.char_to_byte(char_offset);
        let cache = self.line_cache();
        let vlines = &cache.virtual_lines;
        if vlines.is_empty() {
            return (0, 0);
        }
        let method = self.buffer.width_method();
        let tab_width = self.buffer.tab_width().max(1) as usize;

        // Binary search for the first virtual line that does not precede
        // `byte_offset`. Matches the row selected by scanning from row 0: a
        // non-last row is skipped iff `byte_offset > vline.byte_end` or
        // `byte_offset == vline.byte_end` while the next row continues the
        // same source line.
        let last = vlines.len() - 1;
        let mut lo = 0usize;
        let mut hi = last;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let vline = &vlines[mid];
            let skip = byte_offset > vline.byte_end
                || (byte_offset == vline.byte_end
                    && vlines[mid + 1].source_line == vline.source_line);
            if skip {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }

        let row = lo;
        let vline = &vlines[row];
        let align_pad = self.line_alignment_pad(vline.painted_width());
        let indent_pad = u32::try_from(vline.pad_cols).unwrap_or(u32::MAX);
        if byte_offset < vline.byte_start {
            return (row as u32, indent_pad.saturating_add(align_pad));
        }

        let char_start = rope.byte_to_char(vline.byte_start);
        let char_end = rope.byte_to_char(byte_offset.min(vline.byte_end));
        let slice = rope.slice(char_start..char_end);
        let mut stack_buf = [0u8; 512];
        let text_owned: String;
        let text: &str =
            if let Some(s) = crate::text::rope::borrow_or_copy_rope_slice(slice, &mut stack_buf) {
                s
            } else {
                text_owned = slice.to_string();
                &text_owned
            };

        let mut width = 0usize;
        for grapheme in crate::unicode::graphemes_with_method(text, method) {
            // A width override can make a grapheme any `usize` wide.
            let grapheme_width = if grapheme == "\t" {
                tab_width - width % tab_width
            } else {
                cluster_width(grapheme, method, self.buffer.control_notation())
            };
            width = width.saturating_add(grapheme_width);
        }

        (
            row as u32,
            u32::try_from(width)
                .unwrap_or(u32::MAX)
                .saturating_add(indent_pad)
                .saturating_add(align_pad),
        )
    }

    /// Calculate the number of virtual lines (accounting for wrapping).
    #[must_use]
    pub fn virtual_line_count(&self) -> usize {
        self.line_cache().virtual_lines.len()
    }

    /// Get line layout information for the current view.
    #[must_use]
    pub fn line_info(&self) -> LineInfo {
        self.line_cache().info.clone()
    }

    /// The buffer this view shows.
    pub(crate) const fn text_buffer(&self) -> &'a TextBuffer {
        self.buffer
    }

    /// Vertical scroll offset in visual lines.
    pub(crate) const fn scroll_row(&self) -> u32 {
        self.scroll_y
    }

    /// Run `read` on this view's cached virtual lines without cloning them.
    pub(crate) fn with_virtual_lines<R>(&self, read: impl FnOnce(&[VirtualLine]) -> R) -> R {
        let cache = self.line_cache();
        read(&cache.virtual_lines)
    }

    /// Run `read` on this view's layout without cloning it.
    ///
    /// A `carried` cache whose key matches this view is read in place, so a
    /// caller that holds the last frame's cache behind `&self` needs no copy.
    /// Otherwise the view's own cache is used, and built if it is cold.
    pub(crate) fn read_layout<R>(
        &self,
        carried: Option<&ViewLineCache>,
        read: impl FnOnce(&LineInfo) -> R,
    ) -> R {
        let key = self.line_cache_key();
        if let Some(cache) = carried
            .and_then(|carried| carried.0.as_ref())
            .filter(|cache| cache.key == Some(key))
        {
            return read(&cache.info);
        }
        read(&self.line_cache().info)
    }
}

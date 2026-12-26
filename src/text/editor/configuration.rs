use super::{
    Align, Cell, CursorShape, EditBuffer, EditorView, LocalSelection, RefCell, Rgba, Selection,
    SelectionBehavior, SelectionOccupancy, Style, TextBufferView, Theme, TokenizerRegistry,
    ViewLineCache, Viewport, WrapIndent, WrapMode,
};

impl EditorView {
    /// Create a new editor view.
    #[must_use]
    pub fn new(edit_buffer: EditBuffer) -> Self {
        Self {
            edit_buffer,
            cursor_style: Style::builder().inverse().build(),
            cursor_shape: CursorShape::Block,
            selection_style: Style::builder().bg(Rgba::from_rgb_u8(60, 60, 120)).build(),
            wrap_mode: WrapMode::None,
            wrap_indent: WrapIndent::None,
            first_line_indent: 0,
            text_align: Align::Start,
            selection_occupancy: SelectionOccupancy::Boundary,
            scroll_x: Cell::new(0),
            scroll_y: Cell::new(0),
            follow_pending: Cell::new(false),
            line_numbers: false,
            line_number_style: Style::dim(),
            viewport: None,
            scroll_margin: 0.1,
            selection_follow_cursor: false,
            selection: None,
            local_selection: None,
            local_selection_endpoints: None,
            local_selection_behavior: SelectionBehavior::Cell,
            line_cache: RefCell::new(ViewLineCache::default()),
            tab_indicator: None,
        }
    }

    /// Create an empty editor view.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(EditBuffer::new())
    }

    /// Get the edit buffer.
    #[must_use]
    pub fn edit_buffer(&self) -> &EditBuffer {
        &self.edit_buffer
    }

    /// Get mutable access to the edit buffer.
    pub fn edit_buffer_mut(&mut self) -> &mut EditBuffer {
        // The caller may change the cursor or text through this reference.
        // Marking a scroll due lets a burst settle only once.
        self.follow_pending.set(true);
        &mut self.edit_buffer
    }

    /// Set cursor style.
    pub fn set_cursor_style(&mut self, style: Style) {
        self.cursor_style = style;
    }

    /// Set cursor shape.
    pub fn set_cursor_shape(&mut self, shape: CursorShape) {
        self.cursor_shape = shape;
    }

    /// Set selection style, restyling any active selection to match.
    pub fn set_selection_style(&mut self, style: Style) {
        self.selection_style = style;
        if let Some(selection) = self.selection.as_mut() {
            selection.style = style;
        }
    }

    /// Set wrap mode.
    pub fn set_wrap_mode(&mut self, mode: WrapMode) {
        self.settle_stored_viewport();
        self.wrap_mode = mode;
        self.follow_pending.set(true);
    }

    /// Set hanging indentation for soft-wrapped continuation lines
    /// (`anomalyco/opentui` PR #1346).
    pub fn set_wrap_indent(&mut self, indent: WrapIndent) {
        if self.wrap_indent != indent {
            self.settle_stored_viewport();
            self.wrap_indent = indent;
            self.follow_pending.set(true);
        }
    }

    /// Tab stop width in cells (upstream issue #2077).
    #[must_use]
    pub fn tab_width(&self) -> u8 {
        self.edit_buffer.buffer().tab_width()
    }

    /// Set tab stop width in cells (upstream issue #2077).
    pub fn set_tab_width(&mut self, width: u8) {
        let clamped = width.max(1);
        if self.edit_buffer.buffer().tab_width() != clamped {
            self.settle_stored_viewport();
            self.edit_buffer.buffer_mut().set_tab_width(clamped);
            self.follow_pending.set(true);
        }
    }

    /// First-line indent in cells (negative for hanging indent; upstream issue #2077).
    #[must_use]
    pub const fn first_line_indent(&self) -> i32 {
        self.first_line_indent
    }

    /// Set first-line indent in cells (negative for hanging indent; upstream issue #2077).
    pub fn set_first_line_indent(&mut self, indent: i32) {
        if self.first_line_indent != indent {
            self.settle_stored_viewport();
            self.first_line_indent = indent;
            self.follow_pending.set(true);
        }
    }

    /// Current hanging indentation mode for soft-wrapped continuation lines.
    #[must_use]
    pub const fn wrap_indent(&self) -> WrapIndent {
        self.wrap_indent
    }

    /// Set horizontal alignment for each rendered line.
    pub fn set_text_align(&mut self, align: Align) {
        self.text_align = align;
    }

    /// Return the horizontal alignment used for rendered lines.
    #[must_use]
    pub const fn text_align(&self) -> Align {
        self.text_align
    }

    /// Draw `indicator`'s character in its color in the first cell of each
    /// tab, or draw tabs blank with `None`.
    pub(crate) const fn set_tab_indicator(&mut self, indicator: Option<(char, Rgba)>) {
        self.tab_indicator = indicator;
    }

    /// Set how a selection occupies its maximum endpoint.
    pub fn set_selection_occupancy(&mut self, occupancy: SelectionOccupancy) {
        self.selection_occupancy = occupancy;
    }

    /// Return the current selection occupancy policy.
    #[must_use]
    pub const fn selection_occupancy(&self) -> SelectionOccupancy {
        self.selection_occupancy
    }

    /// Set the viewport.
    pub fn set_viewport(&mut self, x: u32, y: u32, width: u32, height: u32) {
        self.settle_stored_viewport();
        self.viewport = Some(Viewport::new(x, y, width, height));
        self.follow_pending.set(true);
    }

    /// Set scroll margin (0.0-0.5 of viewport).
    pub fn set_scroll_margin(&mut self, margin: f32) {
        self.settle_stored_viewport();
        self.scroll_margin = margin.clamp(0.0, 0.5);
        self.follow_pending.set(true);
    }

    /// Return the scroll margin (0.0-0.5 of viewport).
    #[must_use]
    pub(crate) const fn scroll_margin(&self) -> f32 {
        self.scroll_margin
    }

    /// Enable or disable selection following the cursor.
    pub fn set_selection_follow_cursor(&mut self, enabled: bool) {
        self.settle_stored_viewport();
        self.selection_follow_cursor = enabled;
        if enabled {
            self.follow_pending.set(true);
        }
    }

    /// Enable or disable line numbers.
    pub fn set_line_numbers(&mut self, enabled: bool) {
        self.line_numbers = enabled;
    }

    /// Set line number style.
    pub fn set_line_number_style(&mut self, style: Style) {
        self.line_number_style = style;
    }

    /// Enable syntax highlighting using a tokenizer registry and file extension.
    pub fn enable_highlighting_for_extension(
        &mut self,
        registry: &TokenizerRegistry,
        extension: &str,
    ) -> bool {
        if let Some(tokenizer) = registry.for_extension_shared(extension) {
            self.edit_buffer
                .highlighted_buffer_mut()
                .set_tokenizer(Some(tokenizer));
            true
        } else {
            false
        }
    }

    /// Disable syntax highlighting.
    pub fn disable_highlighting(&mut self) {
        self.edit_buffer
            .highlighted_buffer_mut()
            .set_tokenizer(None);
    }

    /// Set the highlighting theme.
    pub fn set_highlighting_theme(&mut self, theme: Theme) {
        self.line_number_style = Style::fg(theme.line_number());
        self.edit_buffer.highlighted_buffer_mut().set_theme(theme);
    }

    /// Set selection range by character offsets.
    pub fn set_selection(&mut self, start: usize, end: usize) {
        self.settle_stored_viewport();
        self.local_selection_endpoints = None;
        self.selection = Some(Selection::new(start, end, self.selection_style));
    }

    /// Clear selection range.
    pub fn clear_selection(&mut self) {
        self.settle_stored_viewport();
        self.selection = None;
        self.local_selection_endpoints = None;
    }

    /// Delete selected text (offset-based selection).
    pub fn delete_selected_text(&mut self) {
        if let Some(sel) = self.selection.take() {
            let sel = self.effective_selection(sel);
            self.local_selection_endpoints = None;
            self.edit_buffer
                .delete_range_offsets(sel.start.min(sel.end), sel.start.max(sel.end));
            self.follow_pending.set(true);
        }
    }

    /// Set a local (viewport) selection.
    pub fn set_local_selection(
        &mut self,
        anchor_x: u32,
        anchor_y: u32,
        focus_x: u32,
        focus_y: u32,
    ) {
        self.local_selection = Some(LocalSelection::new(
            anchor_x,
            anchor_y,
            focus_x,
            focus_y,
            self.selection_style,
        ));
    }

    /// Clear local selection.
    pub fn clear_local_selection(&mut self) {
        self.local_selection = None;
    }

    // Painting, selection and line queries must agree on every wrap boundary.
    pub(super) fn text_view(&self, width: u32, height: u32) -> TextBufferView<'_> {
        TextBufferView::new(self.edit_buffer.buffer())
            .viewport(0, 0, width, height)
            .wrap_mode(self.wrap_mode)
            .wrap_indent(self.wrap_indent)
            .first_line_indent(self.first_line_indent)
            .preserve_wrap_whitespace(true)
            .text_align(self.text_align)
            .selection_occupancy(self.selection_occupancy)
    }

    /// Map a cell relative to the drawn text to a character offset.
    #[must_use]
    pub fn local_selection_offset(
        &self,
        x: i32,
        y: i32,
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<usize> {
        let text_width = viewport_width.saturating_sub(self.gutter_width());
        self.text_view(text_width, viewport_height)
            .scroll(self.scroll_x.get(), self.scroll_y.get())
            .local_selection_offset(x, y)
    }

    /// Resolve unexpanded local selection endpoints.
    #[must_use]
    pub fn local_selection_endpoints(
        &self,
        anchor: (i32, i32),
        focus: (i32, i32),
        viewport_width: u32,
        viewport_height: u32,
    ) -> Option<(usize, usize)> {
        let text_width = viewport_width.saturating_sub(self.gutter_width());
        self.text_view(text_width, viewport_height)
            .scroll(self.scroll_x.get(), self.scroll_y.get())
            .local_selection_endpoints(anchor, focus)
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
            self.edit_buffer.buffer(),
            anchor,
            focus,
            behavior,
            self.selection_occupancy,
        )
    }
}

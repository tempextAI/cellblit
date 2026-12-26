use super::{EditorCore, TextareaOptions, draw_placeholder, text_style};

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::{
    EditorKind, Renderable, RenderableOptions, RenderableState, draw_at_signed_origin,
    options_to_state,
};
use crate::retained::selection::LocalSelectionBounds;
use crate::text::{
    EditCursorFlags, EditorView, ExtmarksController, SelectionOccupancy, WrapIndent, WrapMode,
};

/// A multi-line editable text area with wrapping and a scrolling viewport.
///
/// See the [module documentation](super) for the focus contract.
pub struct TextareaRenderable {
    /// Shared renderable state. `width` and `height` are the viewport.
    pub state: RenderableState,
    pub(in crate::retained) core: EditorCore,
    /// The unfocused text color, kept while the focused text color is in the
    /// text buffer's default style.
    pub(super) unfocused_text_color: Option<Rgba>,
    /// The fill drawn while focused; `None` draws the background color.
    pub(super) focused_background_color: Option<Rgba>,
    /// The text color drawn while focused; `None` draws the text color.
    pub(super) focused_text_color: Option<Rgba>,
    pub(super) wrap_mode: WrapMode,
    /// Whether the one-time initial value has been used: by a non-empty
    /// value in `new` or by the first `set_initial_value`.
    pub(super) initial_value_set: bool,
    /// Shared syntax theme handle when set via [`set_shared_theme`](Self::set_shared_theme).
    shared_theme: Option<std::sync::Arc<crate::highlight::Theme>>,
}

impl fmt::Debug for TextareaRenderable {
    /// Hand-written because [`EditorView`](crate::text::EditorView) is not `Debug`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextareaRenderable")
            .field("id", &self.state.id)
            .field("left", &self.state.left)
            .field("top", &self.state.top)
            .field("width", &self.state.width)
            .field("height", &self.state.height)
            .field("wrap_mode", &self.wrap_mode)
            .field("initial_value_set", &self.initial_value_set)
            .field("focused", &self.core.focused)
            .field("focused_background_color", &self.focused_background_color)
            .field("focused_text_color", &self.focused_text_color)
            .field("unfocused_text_color", &self.unfocused_text_color)
            .field("destroyed", &self.state.destroyed)
            .field("chars", &self.core.char_count())
            .field("shared_theme", &self.shared_theme.is_some())
            .finish()
    }
}

impl TextareaRenderable {
    /// Create a multi-line text area.
    #[must_use]
    pub fn new(id: impl Into<String>, options: RenderableOptions, opts: TextareaOptions) -> Self {
        let mut state = options_to_state(options);
        state.id = id.into();
        let mut core = EditorCore::new(&opts.common);
        {
            let editor = core.editor.get_mut();
            editor.set_wrap_mode(opts.wrap_mode);
            editor.set_line_numbers(opts.line_numbers);
        }
        core.apply_selection_style(&state);
        Self {
            state,
            core,
            unfocused_text_color: None,
            focused_background_color: opts.common.focused_background_color,
            focused_text_color: opts.common.focused_text_color,
            wrap_mode: opts.wrap_mode,
            initial_value_set: !opts.common.value.is_empty(),
            shared_theme: None,
        }
    }

    /// The value, without styling.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.core.text()
    }

    /// Replace the value. Resets the cursor and the undo history.
    pub fn set_text(&mut self, text: &str) {
        self.core.editor.get_mut().edit_buffer_mut().set_text(text);
        self.core.report_edit();
        self.mark_dirty();
    }

    /// Active uncommitted IME composition (preedit) state, if any.
    #[must_use]
    pub fn ime_preedit(&self) -> Option<&super::ImePreedit> {
        self.core.ime_preedit.as_ref()
    }

    /// Update the active IME composition (preedit) overlay without mutating the
    /// committed value or undo history. An empty `preedit.text` cancels any
    /// active composition.
    pub fn set_ime_preedit(&mut self, preedit: super::ImePreedit) {
        if preedit.is_empty() {
            if self.core.ime_preedit.take().is_some() {
                self.mark_dirty();
            }
            return;
        }
        if self.core.ime_preedit.as_ref() != Some(&preedit) {
            self.core.ime_preedit = Some(preedit);
            self.mark_dirty();
        }
    }

    /// Cancel any active IME composition overlay, returning whether one was
    /// active. Leaves the committed value and undo history untouched.
    pub fn cancel_ime_preedit(&mut self) -> bool {
        if self.core.ime_preedit.take().is_some() {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Clear any active IME composition and commit `text` at the cursor as a
    /// single edit (preserving newlines), returning how many characters were
    /// accepted.
    pub fn commit_ime_text(&mut self, text: &str) -> usize {
        let had_preedit = self.core.ime_preedit.take().is_some();
        let inserted = self.insert(text);
        if had_preedit && inserted == 0 {
            self.mark_dirty();
        }
        inserted
    }

    /// Read-only access to the edit-aware [`ExtmarksController`] backed by this
    /// text area's editor view.
    ///
    /// Returns a shared borrow guard that dereferences to [`ExtmarksController`],
    /// so read queries (`get`, `get_all`, `get_virtual`, `get_at_offset`,
    /// `get_all_for_type_id`, `metadata_for`, `type_id`, `type_name`, `view`)
    /// can be called directly.
    #[must_use]
    pub fn extmarks(&self) -> std::cell::Ref<'_, ExtmarksController> {
        self.core.editor.extmarks()
    }

    /// Mutable access to the edit-aware [`ExtmarksController`] backed by this
    /// text area's editor view.
    ///
    /// Marks the text area dirty so styled extmark highlights repaint on the
    /// next frame.
    pub fn extmarks_mut(&mut self) -> &mut ExtmarksController {
        self.mark_dirty();
        self.core.editor.extmarks_mut()
    }

    /// Whether [`Renderable::destroy`] has been called on this text area.
    #[must_use]
    pub const fn is_destroyed(&self) -> bool {
        self.state.destroyed
    }

    /// Direct input at this text area: draw the caret, and the focused text
    /// color if one is set.
    pub fn focus(&mut self) {
        if !self.core.focused {
            self.set_focused_state(true);
            self.mark_dirty();
        }
    }

    /// Stop drawing the caret, and draw the text color again.
    pub fn blur(&mut self) {
        if self.core.focused {
            self.set_focused_state(false);
            self.mark_dirty();
        }
    }

    /// Whether this text area is currently drawing a caret.
    #[must_use]
    pub const fn is_focused(&self) -> bool {
        self.core.focused
    }

    /// Move the cursor to the end of the visual line, and report whether it
    /// moved.
    ///
    /// Visual, not logical: on a wrapped line the end of what the reader sees
    /// is not the end of the paragraph, and a caret that jumped past the fold
    /// would land somewhere the reader did not point at. A view with no
    /// width or height keeps the cursor, and the cursor is still reported.
    /// Upstream has no visual row then, so it moves the cursor to the end of
    /// the logical line (`zig/editor-view.zig:712-716` at `da5507e1`).
    pub fn goto_line_end(&mut self) -> bool {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            self.core.report_cursor();
            return false;
        }
        let before = self.core.cursor_offset();
        self.core.editor.get_mut().move_to_visual_eol(width, height);
        self.core.report_cursor();
        let moved = self.core.cursor_offset() != before;
        if moved {
            self.mark_dirty();
        }
        moved
    }

    /// Move the cursor to the start of the visual line. Returns whether it
    /// moved. A view with no width or height keeps the cursor, and the cursor
    /// is still reported. Upstream has no visual row then, so it moves the
    /// cursor to the start of the logical line (`zig/editor-view.zig:675-685`
    /// at `da5507e1`).
    pub fn goto_line_start(&mut self) -> bool {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            self.core.report_cursor();
            return false;
        }
        let before = self.core.cursor_offset();
        self.core.editor.get_mut().move_to_visual_sol(width, height);
        self.core.report_cursor();
        let moved = self.core.cursor_offset() != before;
        if moved {
            self.mark_dirty();
        }
        moved
    }

    /// Insert text at the cursor, returning how many characters were accepted.
    ///
    /// Newlines are kept; this is the multi-line editor.
    pub fn insert(&mut self, text: &str) -> usize {
        let inserted = self.core.insert(text);
        if inserted > 0 {
            self.mark_dirty();
        }
        inserted
    }

    /// Delete the character before the cursor.
    pub fn delete_backward(&mut self) {
        if self.core.delete_selection() {
            self.mark_dirty();
            return;
        }
        let revision = self.core.revision();
        self.core
            .editor
            .get_mut()
            .edit_buffer_mut()
            .delete_backward();
        self.core.report_edit_since(revision);
        self.mark_dirty();
    }

    /// Delete the character after the cursor.
    pub fn delete_forward(&mut self) {
        if self.core.delete_selection() {
            self.mark_dirty();
            return;
        }
        let revision = self.core.revision();
        self.core
            .editor
            .get_mut()
            .edit_buffer_mut()
            .delete_forward();
        self.core.report_edit_since(revision);
        self.mark_dirty();
    }

    /// Move the cursor one character left.
    pub fn move_left(&mut self) {
        if self.core.collapse_selection(true) {
            self.mark_dirty();
            return;
        }
        self.core.editor.get_mut().edit_buffer_mut().move_left();
        self.core.report_cursor();
        self.mark_dirty();
    }

    /// Move the cursor one character right.
    pub fn move_right(&mut self) {
        if self.core.collapse_selection(false) {
            self.mark_dirty();
            return;
        }
        self.core.editor.get_mut().edit_buffer_mut().move_right();
        self.core.report_cursor();
        self.mark_dirty();
    }

    /// Move the cursor one visual row up, following the wrap layout.
    pub fn move_up(&mut self) {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            return;
        }
        // An unshifted vertical move drops the selection, as upstream does.
        self.core.editor.get_mut().clear_selection();
        self.core.editor.get_mut().move_up_visual(width, height);
        self.mark_dirty();
    }

    /// Move the cursor one visual row down, following the wrap layout.
    pub fn move_down(&mut self) {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            return;
        }
        self.core.editor.get_mut().clear_selection();
        self.core.editor.get_mut().move_down_visual(width, height);
        self.mark_dirty();
    }

    /// The cursor position, as a character offset.
    #[must_use]
    pub fn cursor_offset(&self) -> usize {
        self.core.cursor_offset()
    }

    /// Move the cursor to a character offset, clamped to the value's length.
    pub fn set_cursor_offset(&mut self, offset: usize) {
        let editor = self.core.editor.get_mut();
        let flags = if editor.selected_range().is_some() {
            EditCursorFlags::empty()
        } else {
            EditCursorFlags::CURSOR_OFFSET_ATOMIC
        };
        editor
            .edit_buffer_mut()
            .set_cursor_by_offset_with_flags(offset, flags);
        self.core.report_cursor();
        self.mark_dirty();
    }

    /// Select the characters in `start..end`, as character offsets.
    pub fn set_selection(&mut self, start: usize, end: usize) {
        self.core.editor.get_mut().set_selection(start, end);
        self.mark_dirty();
    }

    /// Drop the selection.
    pub fn clear_selection(&mut self) {
        self.core.editor.get_mut().clear_selection();
        self.mark_dirty();
    }

    /// The selected text, if any.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.core.editor.borrow().selected_text()
    }

    /// The scroll offset, as `(x, y)` in cells.
    #[must_use]
    pub fn scroll(&self) -> (u32, u32) {
        self.core.editor.borrow().scroll()
    }

    /// Set the scroll offset directly.
    pub fn set_scroll(&mut self, x: u32, y: u32) {
        self.core.editor.get_mut().set_scroll(x, y);
        self.mark_dirty();
    }

    /// How lines longer than the viewport are broken.
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }

    /// Set how lines longer than the viewport are broken.
    pub fn set_wrap_mode(&mut self, mode: WrapMode) {
        self.wrap_mode = mode;
        self.core.editor.get_mut().set_wrap_mode(mode);
        self.mark_dirty();
    }

    /// Hanging indentation mode for soft-wrapped continuation lines
    /// (`anomalyco/opentui` PR #1346).
    #[must_use]
    pub fn wrap_indent(&self) -> WrapIndent {
        self.core.editor.borrow().wrap_indent()
    }

    /// Set hanging indentation for soft-wrapped continuation lines.
    pub fn set_wrap_indent(&mut self, indent: WrapIndent) {
        if self.wrap_indent() == indent {
            return;
        }
        self.core.editor.get_mut().set_wrap_indent(indent);
        self.mark_dirty();
    }

    /// Tab stop width in cells (upstream issue #2077).
    #[must_use]
    pub fn tab_width(&self) -> u8 {
        self.core.editor.borrow().tab_width()
    }

    /// Set tab stop width in cells (upstream issue #2077).
    pub fn set_tab_width(&mut self, width: u8) {
        let clamped = width.max(1);
        if self.tab_width() == clamped {
            return;
        }
        self.core.editor.get_mut().set_tab_width(clamped);
        self.mark_dirty();
    }

    /// First-line indent in cells (negative for hanging indent; upstream issue #2077).
    #[must_use]
    pub fn first_line_indent(&self) -> i32 {
        self.core.editor.borrow().first_line_indent()
    }

    /// Set first-line indent in cells (negative for hanging indent; upstream issue #2077).
    pub fn set_first_line_indent(&mut self, indent: i32) {
        if self.first_line_indent() == indent {
            return;
        }
        self.core.editor.get_mut().set_first_line_indent(indent);
        self.mark_dirty();
    }

    /// The text shown while the value is empty.
    #[must_use]
    pub fn placeholder(&self) -> &str {
        &self.core.placeholder
    }

    /// Set the text shown while the value is empty.
    pub fn set_placeholder(&mut self, placeholder: impl Into<String>) {
        self.core.placeholder = placeholder.into();
        self.mark_dirty();
    }

    /// Share a syntax highlighting [`Theme`](crate::highlight::Theme) without duplicating its palette
    /// storage (upstream PR #2190).
    pub fn set_shared_theme(&mut self, theme: impl Into<std::sync::Arc<crate::highlight::Theme>>) {
        let arc = theme.into();
        self.core
            .editor
            .get_mut()
            .edit_buffer_mut()
            .highlighted_buffer_mut()
            .set_theme((*arc).clone());
        self.shared_theme = Some(arc);
        self.mark_dirty();
    }

    /// Return a shared handle to this textarea's active highlighting [`Theme`](crate::highlight::Theme).
    #[must_use]
    pub fn shared_theme(&self) -> std::sync::Arc<crate::highlight::Theme> {
        let editor = self.core.editor.borrow();
        let active = editor.edit_buffer().highlighted_buffer().theme();
        if let Some(ref arc) = self.shared_theme
            && arc.shares_palette(active)
        {
            return std::sync::Arc::clone(arc);
        }
        std::sync::Arc::new(active.clone())
    }

    /// Set the placeholder color.
    pub fn set_placeholder_color(&mut self, color: Option<Rgba>) {
        self.core.placeholder_color = color;
        self.mark_dirty();
    }

    /// Set the caret color.
    pub fn set_cursor_color(&mut self, color: Option<Rgba>) {
        self.core.cursor_color = color;
        self.mark_dirty();
    }

    /// Set the background color of selected text, restyling any active
    /// selection immediately.
    pub fn set_selection_color(&mut self, color: Option<Rgba>) {
        self.core.selection_color = color;
        self.core.apply_selection_style(&self.state);
        self.mark_dirty();
    }

    /// Return the foreground color of selected text.
    #[must_use]
    pub const fn selection_fg(&self) -> Option<Rgba> {
        self.core.selection_fg()
    }

    /// Set the foreground color of selected text, restyling any active
    /// selection immediately.
    pub fn set_selection_fg(&mut self, color: Option<Rgba>) {
        self.core.set_selection_fg(color);
        self.core.apply_selection_style(&self.state);
        self.mark_dirty();
    }

    /// Return how selection endpoints occupy text.
    #[must_use]
    pub fn selection_occupancy(&self) -> SelectionOccupancy {
        self.core.editor.borrow().selection_occupancy()
    }

    /// Set how selection endpoints occupy text.
    pub fn set_selection_occupancy(&mut self, occupancy: SelectionOccupancy) {
        self.core
            .editor
            .get_mut()
            .set_selection_occupancy(occupancy);
        self.mark_dirty();
    }

    /// Draw line numbers in a gutter.
    pub fn set_line_numbers(&mut self, enabled: bool) {
        self.core.editor.get_mut().set_line_numbers(enabled);
        self.mark_dirty();
    }

    pub(in crate::retained) fn viewport(&self) -> (u32, u32) {
        (
            self.state.width.unwrap_or(0),
            self.state.height.unwrap_or(0),
        )
    }
}

impl Renderable for TextareaRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn editor_kind(&self) -> Option<EditorKind> {
        Some(EditorKind::Textarea)
    }

    fn selectable(&self) -> bool {
        self.core.selectable
    }

    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        if !self.core.selectable {
            return false;
        }
        let (width, height) = self.viewport();
        local_x >= 0 && local_y >= 0 && local_x < width as i32 && local_y < height as i32
    }

    fn on_selection_changed(&mut self, selection: Option<&LocalSelectionBounds>) -> bool {
        let (width, height) = self.viewport();
        let changed = match selection {
            Some(selection) if selection.is_start => self
                .core
                .editor
                .get_mut()
                .set_local_selection_with_behavior(
                    (selection.anchor_x, selection.anchor_y),
                    (selection.focus_x, selection.focus_y),
                    selection.behavior,
                    width,
                    height,
                ),
            Some(selection) => self.core.editor.get_mut().update_local_selection_focus(
                (selection.focus_x, selection.focus_y),
                selection.behavior,
                width,
                height,
            ),
            None => {
                let had = self.core.editor.borrow().selected_text().is_some();
                self.core.editor.get_mut().clear_selection();
                had
            }
        };
        if changed {
            self.mark_dirty();
        }
        self.selected_text().is_some()
    }

    fn selection_text(&self) -> Option<String> {
        self.selected_text()
    }

    fn has_selection(&self) -> bool {
        self.selected_text().is_some()
    }

    fn clear_selection(&mut self) {
        TextareaRenderable::clear_selection(self);
    }

    fn on_width_method_changed(&mut self, method: crate::unicode::WidthMethod) {
        if self.core.sync_width_method(method) {
            self.mark_dirty();
        }
    }

    fn on_lifecycle_pass_with_context(
        &mut self,
        _pass: crate::retained::base::LifecyclePass,
        ctx: &mut crate::retained::context::RenderContext,
    ) {
        if self
            .core
            .sync_inherited_selection_colors(ctx.selection_bg(), ctx.selection_fg())
        {
            self.core.apply_selection_style(&self.state);
            if self.has_selection() {
                self.mark_dirty();
            }
        }
    }

    fn destroy(&mut self) {
        let Some(mut listeners) = self.state.begin_destroy() else {
            return;
        };
        // Upstream clears the editor traits first, which reports the change.
        self.core.events.clear_traits();
        listeners.emit(crate::retained::RenderableEvent::Destroyed);
        for child in &mut self.state.children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state.children.clear();
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            return;
        }
        draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            width,
            height,
            |buffer, x, y| self.draw_area(buffer, x, y, width, height),
        );
    }

    fn measured_height(&self, width: u32) -> Option<u32> {
        let wrap_width = self.state.width.unwrap_or(width);
        let measure = self
            .core
            .editor
            .borrow()
            .measure_for_dimensions(wrap_width, 1);
        Some(u32::try_from(measure.line_count).unwrap_or(u32::MAX))
    }
}

impl TextareaRenderable {
    /// Draw the text area with its top-left cell at `(x, y)`.
    fn draw_area(&self, buffer: &mut OptimizedBuffer, x: u32, y: u32, width: u32, height: u32) {
        let text = text_style(&self.state);
        if let Some(background) = self.drawn_background_color() {
            buffer.fill_rect(x, y, width, height, background);
        }

        if self.core.is_empty() && self.core.ime_preedit.is_none() {
            let caret = self
                .core
                .caret_visible()
                .then(|| self.core.caret_style(text));
            crate::unicode::with_width_method(self.core.width_method(), || {
                draw_placeholder(
                    buffer,
                    x,
                    y,
                    width,
                    &self.core.placeholder,
                    self.core.placeholder_style(text),
                    caret,
                );
            });
            return;
        }

        let mut editor = self.core.editor.borrow_mut();
        ensure_extmark_highlights(&mut editor);
        EditorCore::sync_styles(
            &mut editor,
            self.core.caret_style(text),
            self.core.selection_style(text),
        );
        editor.set_tab_indicator(self.core.tab_indicator_for(text));
        editor.scroll_to_cursor(width, height);
        editor.render_to(buffer, x, y, width, height);
        super::ime::draw_ime_preedit_for_core(
            &self.core,
            &editor,
            buffer,
            (x, y),
            (width, height),
            text,
        );
    }
}

/// Ensure styled extmark highlights are present on the text buffer when a
/// syntax style registry is attached.
///
/// `EditBuffer` synchronizes mark highlights automatically whenever marks or
/// text change, so this helper returns immediately in the common case
/// (including plain text areas with no marks). It catches the case where a
/// styled extmark was created before `set_syntax_style` attached the registry.
fn ensure_extmark_highlights(editor: &mut EditorView) {
    if !editor.edit_buffer().has_marks() {
        return;
    }
    let styled = editor.edit_buffer().get_highlights();
    if styled.is_empty() {
        return;
    }
    let already_synced = {
        let buffer = editor.edit_buffer().buffer();
        let Some(registry) = buffer.syntax_styles() else {
            return;
        };
        let rope = buffer.rope();
        let total = rope.len_chars();
        let mut any_registered = false;
        let mut any_applied = false;
        for hl in &styled {
            if registry.style(hl.style_id).is_none() {
                continue;
            }
            any_registered = true;
            let line = rope.char_to_line(hl.start.min(total));
            if buffer
                .line_highlights(line)
                .iter()
                .any(|existing| existing.hl_ref == Some(u16::MAX))
            {
                any_applied = true;
                break;
            }
        }
        !any_registered || any_applied
    };
    if already_synced {
        return;
    }
    let text_buffer = editor.edit_buffer_mut().buffer_mut();
    text_buffer.remove_highlights_by_ref(u16::MAX);
    for hl in styled {
        text_buffer.add_highlight_by_char_range_with_style_id(
            hl.start,
            hl.end,
            hl.style_id,
            hl.priority.unwrap_or(0),
            Some(u16::MAX),
        );
    }
}

/// Whether `renderable` is an [`InputRenderable`](super::InputRenderable).
///
/// The port's keymap needs this test by name; it is the Rust answer to an
/// `instanceof` check, and it costs one trait call rather than a downcast.
#[must_use]
pub fn is_input_renderable(renderable: &dyn Renderable) -> bool {
    renderable.editor_kind() == Some(EditorKind::Input)
}

/// Whether `renderable` is a [`TextareaRenderable`].
#[must_use]
pub fn is_textarea_renderable(renderable: &dyn Renderable) -> bool {
    renderable.editor_kind() == Some(EditorKind::Textarea)
}

use super::{EditorCore, InputOptions, cut_to_utf16, draw_placeholder, single_line, text_style};

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::{
    EditorKind, Renderable, RenderableOptions, RenderableState, draw_at_signed_origin,
    options_to_state,
};
use crate::retained::selection::LocalSelectionBounds;
use crate::style::Style;
use crate::text::{SelectionOccupancy, WrapMode};

/// A single-line editable text field.
///
/// See the [module documentation](super) for the focus contract.
pub struct InputRenderable {
    /// Shared renderable state. `height` is ignored; an input is one row.
    pub state: RenderableState,
    pub(in crate::retained) core: EditorCore,
    /// The unfocused text color, kept while the focused text color is drawn.
    unfocused_text_color: Option<Rgba>,
    /// The fill drawn while focused; `None` draws the background color.
    focused_background_color: Option<Rgba>,
    /// The text color drawn while focused; `None` draws the text color.
    focused_text_color: Option<Rgba>,
    /// Whether this field masks secret input and blocks copy/selection leaks.
    secure: bool,
    /// Mask glyph drawn for each character when masked (`'•'` by default).
    mask_char: char,
    /// Whether secure text is temporarily revealed on screen.
    revealed: bool,
}

impl fmt::Debug for InputRenderable {
    /// Hand-written because [`EditorView`](crate::text::EditorView) is not `Debug`, and the rope behind
    /// it would not be useful in a tree dump anyway.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InputRenderable")
            .field("id", &self.state.id)
            .field("left", &self.state.left)
            .field("top", &self.state.top)
            .field("width", &self.state.width)
            .field("focused", &self.core.focused)
            .field("focused_background_color", &self.focused_background_color)
            .field("focused_text_color", &self.focused_text_color)
            .field("unfocused_text_color", &self.unfocused_text_color)
            .field("destroyed", &self.state.destroyed)
            .field("secure", &self.secure)
            .field("mask_char", &self.mask_char)
            .field("revealed", &self.revealed)
            .field("chars", &self.core.char_count())
            .finish()
    }
}

impl InputRenderable {
    /// Default mask character (`'•'`, U+2022) used by secure inputs.
    pub const DEFAULT_MASK_CHAR: char = '\u{2022}';

    /// Create a single-line input.
    ///
    /// Newlines are removed from `opts.value`, the result is cut to
    /// [`InputOptions::max_length`] characters, and the cursor is placed at the
    /// end of the initial value (upstream `Input` constructor parity).
    #[must_use]
    pub fn new(id: impl Into<String>, options: RenderableOptions, opts: InputOptions) -> Self {
        let mut state = options_to_state(options);
        state.id = id.into();
        let value = cut_to_utf16(&single_line(&opts.value), opts.max_length);
        let end = value.chars().count();
        let focused_background_color = opts.focused_background_color;
        let focused_text_color = opts.focused_text_color;
        let min_length = opts
            .max_length
            .map_or(opts.min_length, |max| opts.min_length.min(max));
        let opts = InputOptions { value, ..opts };
        let mut core = EditorCore::new(&opts);
        core.max_length_utf16 = true;
        // A single-line field never wraps; long values scroll horizontally.
        core.editor.get_mut().set_wrap_mode(WrapMode::None);
        core.editor
            .get_mut()
            .edit_buffer_mut()
            .set_cursor_by_offset(end);
        core.apply_selection_style(&state);
        let unfocused_text_color = core.text_color();
        let mut input = Self {
            state,
            core,
            unfocused_text_color,
            focused_background_color,
            focused_text_color,
            secure: false,
            mask_char: Self::DEFAULT_MASK_CHAR,
            revealed: false,
        };
        if input.set_min_length(min_length).is_ok() {
            input.state.dirty = false;
        }
        input.record_initial_value();
        input
    }

    /// Create a single-line secure (password/secret) input masked with
    /// [`Self::DEFAULT_MASK_CHAR`] and protected against selection/copy leaks.
    #[must_use]
    pub fn new_secure(
        id: impl Into<String>,
        options: RenderableOptions,
        opts: InputOptions,
    ) -> Self {
        Self::new(id, options, opts).with_secure(true)
    }

    /// Configure whether this input is in secure/masked mode (builder).
    #[must_use]
    pub fn with_secure(mut self, secure: bool) -> Self {
        self.set_secure(secure);
        self
    }

    /// Configure the mask character drawn in secure mode (builder).
    #[must_use]
    pub fn with_mask_char(mut self, mask_char: char) -> Self {
        self.set_mask_char(mask_char);
        self
    }

    /// Enable or disable secure/masked mode.
    ///
    /// Enabling secure mode immediately clears any active selection so secret
    /// text cannot remain selectable or copyable.
    pub fn set_secure(&mut self, secure: bool) {
        if self.secure == secure {
            return;
        }
        self.secure = secure;
        if secure {
            self.core.editor.get_mut().clear_selection();
        }
        self.mark_dirty();
    }

    /// Whether this input is in secure/masked mode.
    #[must_use]
    pub const fn is_secure(&self) -> bool {
        self.secure
    }

    /// Set the mask character drawn when this input is masked. Control
    /// characters fall back to [`Self::DEFAULT_MASK_CHAR`].
    pub fn set_mask_char(&mut self, mask_char: char) {
        let sanitized = if mask_char.is_control() {
            Self::DEFAULT_MASK_CHAR
        } else {
            mask_char
        };
        if self.mask_char != sanitized {
            self.mask_char = sanitized;
            if self.secure {
                self.mark_dirty();
            }
        }
    }

    /// Current mask character used when this input is masked.
    #[must_use]
    pub const fn mask_char(&self) -> char {
        self.mask_char
    }

    /// Toggle whether a secure input reveals plaintext on screen while still
    /// blocking selection/copy and honoring redacted frame exports.
    pub fn set_revealed(&mut self, revealed: bool) {
        if self.revealed != revealed {
            self.revealed = revealed;
            if self.secure {
                self.mark_dirty();
            }
        }
    }

    /// Whether a secure input is currently revealed on screen.
    #[must_use]
    pub const fn is_revealed(&self) -> bool {
        self.revealed
    }

    /// Value shown on screen (masked when secure and not revealed).
    #[must_use]
    pub fn display_value(&self) -> String {
        if self.secure && !self.revealed {
            std::iter::repeat_n(self.mask_char, self.core.char_count()).collect()
        } else {
            self.plain_text()
        }
    }

    /// Value shown in redacted exports/snapshots (always masked when secure,
    /// even if [`Self::is_revealed`] is `true`).
    #[must_use]
    pub fn redacted_display_value(&self) -> String {
        if self.secure {
            std::iter::repeat_n(self.mask_char, self.core.char_count()).collect()
        } else {
            self.plain_text()
        }
    }

    /// Render this input into `buffer` with forced redaction whenever
    /// [`Self::is_secure`] is `true`, even if [`Self::is_revealed`] is `true`.
    pub fn render_redacted(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        crate::retained::render_command::with_secure_input_redaction(|| {
            self.render(buffer, delta_time);
        });
    }

    /// The value, without styling.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.core.text()
    }

    /// Replace the value, as upstream `Input`'s `value` setter does
    /// (`Input.ts:132-144`).
    ///
    /// Newlines are removed, and then the value is cut to
    /// [`InputOptions::max_length`] characters. A value equal to the current
    /// one changes nothing. Otherwise the cursor goes to the end, the undo
    /// history is cleared, and the input callback runs once.
    ///
    /// Upstream cuts before it removes newlines, so its value can end short
    /// of the limit; here the newlines go first.
    pub fn set_text(&mut self, text: &str) {
        let value = cut_to_utf16(&single_line(text), self.core.max_length);
        if value == self.core.text() {
            return;
        }
        let end = value.chars().count();
        let buffer = self.core.editor.get_mut().edit_buffer_mut();
        buffer.set_text(&value);
        buffer.set_cursor_by_offset(end);
        self.core.report_edit();
        self.mark_dirty();
    }

    /// Whether [`Renderable::destroy`] has been called on this input.
    #[must_use]
    pub const fn is_destroyed(&self) -> bool {
        self.state.destroyed
    }

    /// Whether this field is currently drawing a caret.
    #[must_use]
    pub const fn is_focused(&self) -> bool {
        self.core.focused
    }

    /// Move the cursor to the end of the line.
    ///
    /// Returns whether it moved, which is what a keymap needs: a key that is
    /// already at the end of the line should fall through to whatever handles
    /// it next rather than being swallowed.
    pub fn goto_line_end(&mut self) -> bool {
        let before = self.core.cursor_offset();
        self.core
            .editor
            .get_mut()
            .edit_buffer_mut()
            .move_to_line_end();
        self.core.report_cursor();
        let moved = self.core.cursor_offset() != before;
        if moved {
            self.mark_dirty();
        }
        moved
    }

    /// Move the cursor to the start of the line. Returns whether it moved.
    pub fn goto_line_start(&mut self) -> bool {
        let before = self.core.cursor_offset();
        self.core
            .editor
            .get_mut()
            .edit_buffer_mut()
            .move_to_line_start();
        self.core.report_cursor();
        let moved = self.core.cursor_offset() != before;
        if moved {
            self.mark_dirty();
        }
        moved
    }

    /// Insert text at the cursor, returning how many characters were accepted.
    ///
    /// Fewer than offered means [`InputOptions::max_length`] clipped it.
    pub fn insert(&mut self, text: &str) -> usize {
        // A single-line field takes no newlines; they would create a second
        // line the field can never show.
        let inserted = self.core.insert(&single_line(text));
        if inserted > 0 {
            self.mark_dirty();
        }
        inserted
    }

    /// Active uncommitted IME composition (preedit) state, if any.
    #[must_use]
    pub fn ime_preedit(&self) -> Option<&super::ImePreedit> {
        self.core.ime_preedit.as_ref()
    }

    /// Update the active IME composition (preedit) overlay without mutating the
    /// committed value or undo history.
    ///
    /// Line breaks are stripped for single-line input; an empty `preedit.text`
    /// cancels any active composition.
    pub fn set_ime_preedit(&mut self, preedit: super::ImePreedit) {
        let normalized = preedit.into_single_line();
        if normalized.is_empty() {
            if self.core.ime_preedit.take().is_some() {
                self.mark_dirty();
            }
            return;
        }
        if self.core.ime_preedit.as_ref() != Some(&normalized) {
            self.core.ime_preedit = Some(normalized);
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
    /// single edit, returning how many characters were accepted after stripping
    /// line breaks and enforcing [`InputOptions::max_length`].
    pub fn commit_ime_text(&mut self, text: &str) -> usize {
        let had_preedit = self.core.ime_preedit.take().is_some();
        let inserted = self.insert(text);
        if had_preedit && inserted == 0 {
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

    /// The cursor position, as a character offset.
    #[must_use]
    pub fn cursor_offset(&self) -> usize {
        self.core.cursor_offset()
    }

    /// Move the cursor to a character offset, clamped to the value's length.
    pub fn set_cursor_offset(&mut self, offset: usize) {
        self.core
            .editor
            .get_mut()
            .edit_buffer_mut()
            .set_cursor_by_offset(offset);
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
    ///
    /// Always returns `None` when [`Self::is_secure`] is `true` (even while
    /// revealed on screen) so secrets cannot be copied out through selection.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        if self.secure {
            return None;
        }
        self.core.editor.borrow().selected_text()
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

    /// The fill drawn behind the field while focused (upstream
    /// `focusedBackgroundColor`). `None` falls back to the background color.
    #[must_use]
    pub const fn focused_background_color(&self) -> Option<Rgba> {
        self.focused_background_color
    }

    /// Set the fill drawn behind the field while focused.
    pub fn set_focused_background_color(&mut self, color: Option<Rgba>) {
        if self.focused_background_color != color {
            self.focused_background_color = color;
            self.mark_dirty();
        }
    }

    /// The text color drawn while focused (upstream `focusedTextColor`).
    /// `None` falls back to the unfocused text color.
    #[must_use]
    pub const fn focused_text_color(&self) -> Option<Rgba> {
        self.focused_text_color
    }

    /// Set the text color drawn while focused.
    pub fn set_focused_text_color(&mut self, color: Option<Rgba>) {
        if self.focused_text_color != color {
            self.focused_text_color = color;
            self.apply_text_color(self.unfocused_text_color);
            self.mark_dirty();
        }
    }

    pub(in crate::retained) const fn unfocused_text_color(&self) -> Option<Rgba> {
        self.unfocused_text_color
    }

    pub(in crate::retained) fn set_unfocused_text_color(&mut self, color: Option<Rgba>) {
        self.core.set_text_color(color);
        let unfocused = self.core.text_color();
        self.apply_text_color(unfocused);
    }

    fn apply_text_color(&mut self, unfocused: Option<Rgba>) {
        self.unfocused_text_color = unfocused;
        let drawn = if self.core.focused && self.focused_text_color.is_some() {
            self.focused_text_color
        } else {
            unfocused
        };
        let buffer = self.core.text_buffer_mut();
        let style = buffer.default_style();
        if style.fg != drawn {
            buffer.set_default_style(Style { fg: drawn, ..style });
        }
    }

    fn drawn_background_color(&self) -> Option<Rgba> {
        let background = self.core.background_color;
        if self.core.focused {
            self.focused_background_color.or(background)
        } else {
            background
        }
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

    /// Set the maximum value length in characters.
    ///
    /// A value longer than the new limit is cut to it, and the cursor goes to
    /// the start, as upstream's `maxLength` setter does (`Input.ts:238-244`).
    /// The cut reports the cursor and the content, but not the input
    /// callback, because upstream sends no `input` event for it.
    pub fn set_max_length(&mut self, max_length: Option<usize>) {
        self.core.max_length = max_length;
        let Some(limit) = max_length else {
            return;
        };
        let current = self.core.text();
        if current.encode_utf16().count() <= limit {
            return;
        }
        let value = cut_to_utf16(&current, Some(limit));
        let editor = self.core.editor.get_mut();
        editor.edit_buffer_mut().set_text(&value);
        self.core.events.content_changed(editor);
        self.mark_dirty();
    }
}

impl Renderable for InputRenderable {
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
        Some(EditorKind::Input)
    }

    fn is_secure_redacted(&self) -> bool {
        self.secure
    }

    fn selectable(&self) -> bool {
        !self.secure && self.core.selectable
    }

    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        !self.secure
            && self.core.selectable
            && local_x >= 0
            && local_y == 0
            && local_x < self.state.width.unwrap_or(0) as i32
    }

    fn on_selection_changed(&mut self, selection: Option<&LocalSelectionBounds>) -> bool {
        if self.secure {
            self.core.editor.get_mut().clear_selection();
            return false;
        }
        let width = self.state.width.unwrap_or(0);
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
                    1,
                ),
            Some(selection) => self.core.editor.get_mut().update_local_selection_focus(
                (selection.focus_x, selection.focus_y),
                selection.behavior,
                width,
                1,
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
        InputRenderable::clear_selection(self);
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
        let width = self.state.width.unwrap_or(0);
        if width == 0 {
            return;
        }
        draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            width,
            1,
            |buffer, x, y| self.draw_field(buffer, x, y, width),
        );
    }
}

impl InputRenderable {
    /// Draw the one-row field with its top-left cell at `(x, y)`.
    fn draw_field(&self, buffer: &mut OptimizedBuffer, x: u32, y: u32, width: u32) {
        let text = text_style(&self.state);
        if let Some(background) = self.drawn_background_color() {
            buffer.fill_rect(x, y, width, 1, background);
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

        let mask_active = self.secure
            && (!self.revealed
                || crate::retained::render_command::is_secure_input_redaction_active());
        if mask_active {
            self.draw_masked_field(buffer, x, y, width, text);
            return;
        }

        let mut editor = self.core.editor.borrow_mut();
        if self.focused_text_color.is_some() {
            let desired_fg = if self.core.focused {
                self.focused_text_color
            } else {
                self.unfocused_text_color
            };
            let default_style = editor.edit_buffer().buffer().default_style();
            if default_style.fg != desired_fg {
                editor
                    .edit_buffer_mut()
                    .buffer_mut()
                    .set_default_style(Style {
                        fg: desired_fg,
                        ..default_style
                    });
            }
        }
        EditorCore::sync_styles(
            &mut editor,
            self.core.caret_style(text),
            self.core.selection_style(text),
        );
        editor.set_tab_indicator(self.core.tab_indicator_for(text));
        // Keep the caret in view before drawing, so a value longer than the
        // field scrolls horizontally under the cursor.
        editor.scroll_to_cursor(width, 1);
        editor.render_to(buffer, x, y, width, 1);
        super::ime::draw_ime_preedit_for_core(
            &self.core,
            &editor,
            buffer,
            (x, y),
            (width, 1),
            text,
        );
    }

    /// Paint a masked view of this field without writing any plaintext bytes
    /// into `buffer` (including active IME preedit composition).
    fn draw_masked_field(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        base_text: Style,
    ) {
        let desired_fg = if self.core.focused {
            self.focused_text_color
                .or(self.unfocused_text_color)
                .or(base_text.fg)
        } else {
            self.unfocused_text_color.or(base_text.fg)
        };
        let draw_style = Style {
            fg: desired_fg,
            bg: self.drawn_background_color().or(base_text.bg),
            attributes: base_text.attributes,
        };
        let char_count = self.core.char_count();
        let cursor_char = self.core.cursor_offset().min(char_count);

        crate::unicode::with_width_method(self.core.width_method(), || {
            let glyph_w = u32::try_from(crate::unicode::display_width_char(self.mask_char))
                .unwrap_or(1)
                .max(1);
            let visible_slots = (width / glyph_w).max(1) as usize;
            let scroll_chars = if cursor_char >= visible_slots {
                cursor_char.saturating_add(1).saturating_sub(visible_slots)
            } else {
                0
            };
            let visible_chars = char_count.saturating_sub(scroll_chars).min(visible_slots);
            let mut mask_buf = [0u8; 4];
            let mask_str = self.mask_char.encode_utf8(&mut mask_buf);
            for slot in 0..visible_chars {
                let col = x.saturating_add((slot as u32).saturating_mul(glyph_w));
                if col.saturating_add(glyph_w) > x.saturating_add(width) {
                    break;
                }
                buffer.draw_text(col, y, mask_str, draw_style);
            }

            let caret_slot = cursor_char.saturating_sub(scroll_chars);
            let caret_col = x.saturating_add((caret_slot as u32).saturating_mul(glyph_w));
            if self.core.caret_visible()
                && caret_col < x.saturating_add(width)
                && let Some(cell) = buffer.get_mut(caret_col, y)
            {
                cell.apply_style(self.core.caret_style(draw_style));
            }
            if let Some(preedit) = self.core.ime_preedit.as_ref()
                && caret_col < x.saturating_add(width)
            {
                super::ime::draw_ime_preedit_masked(
                    buffer,
                    caret_col,
                    y,
                    x.saturating_add(width),
                    preedit,
                    self.mask_char,
                    draw_style,
                );
            }
        });
    }
}

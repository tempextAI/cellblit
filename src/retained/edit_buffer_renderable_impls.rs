//! The [`EditBufferRenderable`] implementations for the two editors.

use super::keys::{KeyDefaults, handle_key_press};
use super::{
    ContentChangeCallback, CursorChangeCallback, EditBufferRenderable, EditorTraits,
    SubmitCallback, TraitsChangeCallback,
};
use crate::ansi::strip_ansi_sequences;
use crate::color::Rgba;
use crate::highlight::SyntaxStyleRegistry;
use crate::input::{KeyEvent, PasteEvent};
use crate::retained::base::Renderable;
use crate::retained::input::{InputRenderable, TextareaRenderable};
use crate::retained::key_binding::KeyBinding;
use crate::retained::key_binding_map::KeyAliasMap;
use crate::style::TextAttributes;
use crate::terminal::CursorStyle;
use crate::text::{CursorPosition, Highlight, SelectionOccupancy, VisualCursor, WrapMode};
use std::sync::Arc;

/// The trait members that both editors forward in the same way.
macro_rules! forward_shared_members {
    ($ty:ident, $defaults:expr) => {
        fn plain_text(&self) -> String {
            $ty::plain_text(self)
        }

        fn set_text(&mut self, text: &str) {
            $ty::set_text(self, text);
        }

        fn insert(&mut self, text: &str) -> usize {
            $ty::insert(self, text)
        }

        fn delete_backward(&mut self) {
            $ty::delete_backward(self);
        }

        fn delete_forward(&mut self) {
            $ty::delete_forward(self);
        }

        fn cursor_offset(&self) -> usize {
            $ty::cursor_offset(self)
        }

        fn set_cursor_offset(&mut self, offset: usize) {
            $ty::set_cursor_offset(self, offset);
        }

        fn move_left(&mut self) {
            $ty::move_left(self);
        }

        fn move_right(&mut self) {
            $ty::move_right(self);
        }

        fn move_left_select(&mut self) -> bool {
            let changed = self
                .core
                .select_step(|editor| editor.edit_buffer_mut().move_left());
            self.core.report_cursor();
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn move_right_select(&mut self) -> bool {
            let changed = self
                .core
                .select_step(|editor| editor.edit_buffer_mut().move_right());
            self.core.report_cursor();
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn move_word_forward(&mut self) -> bool {
            let changed = self.core.move_word(true);
            self.mark_dirty();
            changed
        }

        fn move_word_backward(&mut self) -> bool {
            let changed = self.core.move_word(false);
            self.mark_dirty();
            changed
        }

        fn delete_word_forward(&mut self) -> bool {
            let changed = self.core.delete_word(true);
            self.mark_dirty();
            changed
        }

        fn delete_word_backward(&mut self) -> bool {
            let changed = self.core.delete_word(false);
            self.mark_dirty();
            changed
        }

        fn select_all(&mut self) -> bool {
            let changed = self.core.select_all();
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn goto_line_start(&mut self) -> bool {
            $ty::goto_line_start(self)
        }

        fn goto_line_end(&mut self) -> bool {
            $ty::goto_line_end(self)
        }

        fn set_selection(&mut self, start: usize, end: usize) {
            $ty::set_selection(self, start, end);
        }

        fn selected_text(&self) -> Option<String> {
            $ty::selected_text(self)
        }

        fn focus(&mut self) {
            $ty::focus(self);
        }

        fn blur(&mut self) {
            $ty::blur(self);
        }

        fn is_focused(&self) -> bool {
            $ty::is_focused(self)
        }

        fn line_count(&self) -> usize {
            self.core.line_count()
        }

        fn virtual_line_count(&self) -> usize {
            self.core.virtual_line_count(
                self.state.width.unwrap_or(0),
                self.state.height.unwrap_or(0),
            )
        }

        fn scroll_y(&self) -> u32 {
            self.core.scroll_y()
        }

        fn logical_cursor(&self) -> CursorPosition {
            self.core.logical_cursor()
        }

        fn visual_cursor(&self) -> VisualCursor {
            self.core.visual_cursor(
                self.state.width.unwrap_or(0),
                self.state.height.unwrap_or(0),
            )
        }

        fn cursor_character_offset(&self) -> Option<usize> {
            self.core.cursor_character_offset()
        }

        fn cursor_color(&self) -> Option<Rgba> {
            self.core.cursor_color()
        }

        fn selection_color(&self) -> Option<Rgba> {
            self.core.selection_color()
        }

        fn set_cursor_color(&mut self, color: Option<Rgba>) {
            $ty::set_cursor_color(self, color);
        }

        fn set_selection_color(&mut self, color: Option<Rgba>) {
            $ty::set_selection_color(self, color);
        }

        fn selection_occupancy(&self) -> SelectionOccupancy {
            $ty::selection_occupancy(self)
        }

        fn set_selection_occupancy(&mut self, occupancy: SelectionOccupancy) {
            $ty::set_selection_occupancy(self, occupancy);
        }

        fn background_color(&self) -> Option<Rgba> {
            self.core.background_color()
        }

        fn set_background_color(&mut self, color: Option<Rgba>) {
            self.core.set_background_color(color);
            self.mark_dirty();
        }

        fn selection_fg(&self) -> Option<Rgba> {
            $ty::selection_fg(self)
        }

        fn set_selection_fg(&mut self, color: Option<Rgba>) {
            $ty::set_selection_fg(self, color);
        }

        fn attributes(&self) -> TextAttributes {
            self.core.attributes()
        }

        fn set_attributes(&mut self, attributes: TextAttributes) {
            self.core.set_attributes(attributes);
            self.mark_dirty();
        }

        fn show_cursor(&self) -> bool {
            self.core.show_cursor()
        }

        fn set_show_cursor(&mut self, show: bool) {
            self.core.set_show_cursor(show);
            self.mark_dirty();
        }

        fn cursor_style(&self) -> CursorStyle {
            self.core.cursor_style()
        }

        fn set_cursor_style(&mut self, style: CursorStyle) {
            self.core.set_cursor_style(style);
            self.mark_dirty();
        }

        fn scroll_margin(&self) -> f32 {
            self.core.scroll_margin()
        }

        fn set_scroll_margin(&mut self, margin: f32) {
            self.core.set_scroll_margin(margin);
            self.mark_dirty();
        }

        fn scroll_speed(&self) -> f32 {
            self.core.scroll_speed()
        }

        fn set_scroll_speed(&mut self, speed: f32) {
            self.core.set_scroll_speed(speed);
        }

        fn tab_indicator(&self) -> Option<char> {
            self.core.tab_indicator()
        }

        fn set_tab_indicator(&mut self, indicator: Option<char>) {
            if self.core.set_tab_indicator(indicator) {
                self.mark_dirty();
            }
        }

        fn tab_indicator_color(&self) -> Option<Rgba> {
            self.core.tab_indicator_color()
        }

        fn set_tab_indicator_color(&mut self, color: Option<Rgba>) {
            if self.core.set_tab_indicator_color(color) {
                self.mark_dirty();
            }
        }

        fn traits(&self) -> &EditorTraits {
            &self.core.events.traits
        }

        fn set_traits(&mut self, traits: EditorTraits) {
            self.core.events.set_traits(traits);
        }

        fn add_highlight(&mut self, line: usize, highlight: Highlight) {
            self.core.add_highlight(line, highlight);
            self.mark_dirty();
        }

        fn add_highlight_by_char_range(&mut self, highlight: Highlight) {
            self.core.add_highlight_by_char_range(highlight);
            self.mark_dirty();
        }

        fn remove_highlights_by_ref(&mut self, ref_id: u16) {
            self.core.text_buffer_mut().remove_highlights_by_ref(ref_id);
            self.mark_dirty();
        }

        fn clear_line_highlights(&mut self, line: usize) {
            self.core.text_buffer_mut().clear_line_highlights(line);
            self.mark_dirty();
        }

        fn clear_all_highlights(&mut self) {
            self.core.text_buffer_mut().clear_highlights();
            self.mark_dirty();
        }

        fn line_highlights(&self, line: usize) -> Vec<Highlight> {
            self.core.line_highlights(line)
        }

        fn set_syntax_style(&mut self, registry: Arc<SyntaxStyleRegistry>) {
            self.core.text_buffer_mut().set_syntax_styles(registry);
            self.mark_dirty();
        }

        fn syntax_style(&self) -> Option<Arc<SyntaxStyleRegistry>> {
            self.core.syntax_style()
        }

        fn set_on_cursor_change(&mut self, callback: Option<CursorChangeCallback>) {
            self.core.events.on_cursor_change = callback;
        }

        fn set_on_content_change(&mut self, callback: Option<ContentChangeCallback>) {
            self.core.events.on_content_change = callback;
        }

        fn set_on_traits_change(&mut self, callback: Option<TraitsChangeCallback>) {
            self.core.events.on_traits_change = callback;
        }

        fn set_on_submit(&mut self, callback: Option<SubmitCallback>) {
            self.core.events.on_submit = callback;
        }

        fn set_key_bindings(&mut self, bindings: Vec<KeyBinding>) {
            self.core.keys.set_bindings(bindings);
        }

        fn key_bindings(&self) -> &[KeyBinding] {
            self.core.keys.bindings()
        }

        fn set_key_alias_map(&mut self, aliases: KeyAliasMap) {
            self.core.keys.set_aliases(aliases);
        }

        fn key_alias_map(&self) -> &KeyAliasMap {
            self.core.keys.aliases()
        }

        fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
            let bound = self.core.keys.action($defaults, key);
            handle_key_press(self, bound, key)
        }
    };
}

/// The trait members for lines and the whole text, which both editors forward
/// to the editor core in the same way.
macro_rules! forward_line_members {
    ($ty:ident) => {
        fn goto_buffer_home(&mut self) -> bool {
            let changed = self.core.goto_buffer(true);
            self.mark_dirty();
            changed
        }

        fn goto_buffer_end(&mut self) -> bool {
            let changed = self.core.goto_buffer(false);
            self.mark_dirty();
            changed
        }

        fn goto_logical_line_start(&mut self) -> bool {
            let changed = self.core.goto_logical_line(true, false);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn goto_logical_line_end(&mut self) -> bool {
            let changed = self.core.goto_logical_line(false, false);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn goto_logical_line_start_select(&mut self) -> bool {
            let changed = self.core.goto_logical_line(true, true);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn goto_logical_line_end_select(&mut self) -> bool {
            let changed = self.core.goto_logical_line(false, true);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn goto_buffer_home_select(&mut self) -> bool {
            let changed = self.core.goto_buffer_select(true);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn goto_buffer_end_select(&mut self) -> bool {
            let changed = self.core.goto_buffer_select(false);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn move_word_forward_select(&mut self) -> bool {
            let changed = self.core.move_word_select(true);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn move_word_backward_select(&mut self) -> bool {
            let changed = self.core.move_word_select(false);
            if changed {
                self.mark_dirty();
            }
            changed
        }

        fn delete_to_line_start(&mut self) -> bool {
            let changed = self.core.delete_to_line_start();
            self.mark_dirty();
            changed
        }

        fn delete_to_line_end(&mut self) -> bool {
            let changed = self.core.delete_to_line_end();
            self.mark_dirty();
            changed
        }

        fn delete_line(&mut self) -> bool {
            let changed = self.core.delete_line();
            self.mark_dirty();
            changed
        }

        fn insert_char(&mut self, ch: &str) -> bool {
            let revision = self.core.text_revision();
            $ty::insert(self, ch);
            self.core.text_revision() != revision
        }

        fn delete_selection(&mut self) -> bool {
            let changed = self.core.delete_selection_for_trait();
            if changed {
                self.mark_dirty();
            }
            changed
        }
    };
}

/// The trait members for undo, redo, bulk edits and range reads, which both
/// editors forward to the editor core in the same way.
macro_rules! forward_bulk_members {
    () => {
        fn undo(&mut self) -> bool {
            let handled = self.core.history_step(false);
            self.mark_dirty();
            handled
        }

        fn redo(&mut self) -> bool {
            let handled = self.core.history_step(true);
            self.mark_dirty();
            handled
        }

        fn clear(&mut self) {
            self.core.clear();
            self.mark_dirty();
        }

        fn delete_range(
            &mut self,
            start_line: usize,
            start_col: usize,
            end_line: usize,
            end_col: usize,
        ) {
            self.core
                .delete_range((start_line, start_col), (end_line, end_col));
            self.mark_dirty();
        }

        fn text_range(&self, start: usize, end: usize) -> String {
            self.core.text_range(start, end)
        }

        fn text_range_by_coords(
            &self,
            start_line: usize,
            start_col: usize,
            end_line: usize,
            end_col: usize,
        ) -> String {
            self.core
                .text_range_by_coords((start_line, start_col), (end_line, end_col))
        }
    };
}

impl EditBufferRenderable for InputRenderable {
    forward_line_members!(InputRenderable);

    forward_bulk_members!();

    /// Line breaks are removed, as [`InputRenderable::set_text`] removes them.
    fn replace_text(&mut self, text: &str) {
        self.core.replace_text(text, true);
        self.mark_dirty();
    }

    forward_shared_members!(InputRenderable, KeyDefaults::Input);

    fn text_color(&self) -> Option<Rgba> {
        self.unfocused_text_color()
    }

    fn set_text_color(&mut self, color: Option<Rgba>) {
        self.set_unfocused_text_color(color);
        self.mark_dirty();
    }

    /// Only line 0 exists, so any other line leaves the cursor and the
    /// selection alone.
    fn goto_line(&mut self, line: usize) -> bool {
        if line > 0 {
            return false;
        }
        let changed = self.core.goto_line(0);
        self.mark_dirty();
        changed
    }

    /// A single-line input refuses a line break.
    fn new_line(&mut self) -> bool {
        false
    }

    /// Upstream's input overrides `submit` and never calls the submit
    /// listener, so the submit callback is not called here. The minimum
    /// length and the change and enter callbacks apply instead.
    fn submit(&mut self) -> bool {
        InputRenderable::submit_value(self)
    }

    /// Escape sequences, control characters other than tab, and line breaks are
    /// removed; an empty result inserts nothing.
    fn handle_paste(&mut self, paste: &PasteEvent) {
        let text = sanitize_pasted_text(&paste.content, true);
        if !text.is_empty() {
            InputRenderable::insert(self, &text);
        }
    }

    /// A single-line input has no other row, so the cursor stays. Upstream
    /// `da5507e1` also leaves the cursor on the first visual row.
    fn move_up(&mut self) {}

    /// A single-line input has no other row, so the cursor stays. Upstream
    /// `da5507e1` also leaves the cursor on the last visual row.
    fn move_down(&mut self) {}

    /// An input has one line, so the logical line is the visual line.
    fn goto_line_start_select(&mut self) -> bool {
        self.goto_logical_line_start_select()
    }

    /// An input has one line, so the logical line is the visual line.
    fn goto_line_end_select(&mut self) -> bool {
        self.goto_logical_line_end_select()
    }

    /// A single-line input has no other row, so nothing changes.
    fn move_up_select(&mut self) -> bool {
        false
    }

    /// A single-line input has no other row, so nothing changes.
    fn move_down_select(&mut self) -> bool {
        false
    }

    /// A single-line input never wraps.
    fn wrap_mode(&self) -> WrapMode {
        WrapMode::None
    }

    /// A single-line input keeps [`WrapMode::None`], so nothing changes.
    fn set_wrap_mode(&mut self, _mode: WrapMode) {}
}

/// Remove ANSI/C1 escape sequences and control characters (other than tab, and
/// line breaks when `single_line` is false) from pasted text, normalizing CR
/// and CRLF to LF for multi-line editors. Matches upstream
/// `paste.conformance.json` (GH #87 / PR #2162).
fn sanitize_pasted_text(raw: &str, single_line: bool) -> String {
    let stripped = strip_ansi_sequences(raw);
    let mut out = String::with_capacity(stripped.len());
    let mut chars = stripped.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if !single_line {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    out.push('\n');
                }
            }
            '\n' => {
                if !single_line {
                    out.push('\n');
                }
            }
            '\t' => out.push('\t'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

impl EditBufferRenderable for TextareaRenderable {
    forward_line_members!(TextareaRenderable);
    forward_bulk_members!();

    fn replace_text(&mut self, text: &str) {
        self.core.replace_text(text, false);
        self.mark_dirty();
    }

    forward_shared_members!(TextareaRenderable, KeyDefaults::Textarea);

    /// The unfocused text color, also while the focused text color is drawn.
    fn text_color(&self) -> Option<Rgba> {
        self.unfocused_text_color()
    }

    /// Set the unfocused text color. While focused with a focused text
    /// color, the focused color is still drawn.
    fn set_text_color(&mut self, color: Option<Rgba>) {
        self.set_unfocused_text_color(color);
        self.mark_dirty();
    }

    fn goto_line(&mut self, line: usize) -> bool {
        let changed = self.core.goto_line(line);
        self.mark_dirty();
        changed
    }

    fn new_line(&mut self) -> bool {
        let changed = self.core.new_line();
        self.mark_dirty();
        changed
    }

    fn submit(&mut self) -> bool {
        self.core.events.submitted();
        true
    }

    fn handle_paste(&mut self, paste: &PasteEvent) {
        let text = sanitize_pasted_text(&paste.content, false);
        if !text.is_empty() {
            TextareaRenderable::insert(self, &text);
        }
    }

    fn wrap_mode(&self) -> WrapMode {
        TextareaRenderable::wrap_mode(self)
    }

    fn set_wrap_mode(&mut self, mode: WrapMode) {
        TextareaRenderable::set_wrap_mode(self, mode);
    }

    fn move_up(&mut self) {
        TextareaRenderable::move_up(self);
    }

    fn move_down(&mut self) {
        TextareaRenderable::move_down(self);
    }

    fn goto_line_start_select(&mut self) -> bool {
        self.goto_visual_line_select(true)
    }

    fn goto_line_end_select(&mut self) -> bool {
        self.goto_visual_line_select(false)
    }

    fn move_up_select(&mut self) -> bool {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            return false;
        }
        let changed = self
            .core
            .select_step(|editor| editor.move_up_visual(width, height));
        if changed {
            self.mark_dirty();
        }
        changed
    }

    fn move_down_select(&mut self) -> bool {
        let (width, height) = self.viewport();
        if width == 0 || height == 0 {
            return false;
        }
        let changed = self
            .core
            .select_step(|editor| editor.move_down_visual(width, height));
        if changed {
            self.mark_dirty();
        }
        changed
    }
}

use super::draw;

use std::cell::{Ref, RefCell, RefMut};
use std::sync::Arc;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::highlight::SyntaxStyleRegistry;
use crate::retained::base::RenderableState;
use crate::retained::edit_buffer_renderable::{EditorEvents, EditorKeyBindings};
use crate::retained::key_binding::KeyBinding;
use crate::retained::key_binding_map::KeyAliasMap;
use crate::style::{Style, TextAttributes};
use crate::terminal::CursorStyle;
use crate::text::{
    CursorPosition, EditBuffer, EditorView, ExtmarksController, SelectionOccupancy, VisualCursor,
    WrapMode,
};
use crate::unicode::{display_width, graphemes};

/// Options shared by [`InputRenderable`](super::InputRenderable) and [`TextareaRenderable`](super::TextareaRenderable).
#[derive(Clone, Debug)]
pub struct InputOptions {
    /// Initial text.
    pub value: String,
    /// Text shown while the value is empty.
    pub placeholder: String,
    /// Color of the placeholder text. Defaults to the renderable's dim
    /// foreground when unset.
    pub placeholder_color: Option<Rgba>,
    /// Foreground color of text that has no style of its own (upstream
    /// `textColor`). Defaults to the edit buffer theme foreground when `None`.
    pub text_color: Option<Rgba>,
    /// Color of the caret block. Defaults to white.
    pub cursor_color: Option<Rgba>,
    /// Background color of selected text. Defaults to a mid grey.
    pub selection_color: Option<Rgba>,
    /// Foreground color of selected text (upstream `selectionFg`). `None`
    /// keeps the text foreground.
    pub selection_fg: Option<Rgba>,
    /// How selection endpoints occupy text. Default: boundary.
    pub selection_occupancy: SelectionOccupancy,
    /// Fill drawn behind the editor. `None` leaves whatever is underneath.
    pub background_color: Option<Rgba>,
    /// Fill drawn behind the editor while focused (upstream
    /// `focusedBackgroundColor`). `None` falls back to `background_color`.
    pub focused_background_color: Option<Rgba>,
    /// Text foreground color while focused (upstream `focusedTextColor`).
    /// `None` falls back to `text_color`.
    pub focused_text_color: Option<Rgba>,
    /// Whether mouse drags can select text in this editor (upstream
    /// `selectable`). Default: `true`.
    pub selectable: bool,
    /// Attributes of text that has none of its own (upstream `attributes`).
    /// Default: empty.
    pub attributes: TextAttributes,
    /// Whether the caret is drawn while focused (upstream `showCursor`).
    /// Default: `true`.
    pub show_cursor: bool,
    /// Caret shape (upstream `cursorStyle`). Default: [`CursorStyle::Block`].
    pub cursor_style: CursorStyle,
    /// Fraction of the viewport kept between the cursor and the edge it moves
    /// toward (upstream `scrollMargin`), clamped to `0.0..=0.5`. Default: `0.1`.
    pub scroll_margin: f32,
    /// Drag-scroll speed (upstream `scrollSpeed`), clamped at `0.0`.
    /// Default: `16.0`.
    pub scroll_speed: f32,
    /// Optional syntax style registry for style-ID highlights (upstream
    /// `syntaxStyle`). Default: `None`.
    pub syntax_style: Option<Arc<SyntaxStyleRegistry>>,
    /// Character drawn in the first cell of each tab (upstream
    /// `tabIndicator`). Default: `None`.
    pub tab_indicator: Option<char>,
    /// Color of the tab indicator (upstream `tabIndicatorColor`).
    /// Default: `None`.
    pub tab_indicator_color: Option<Rgba>,
    /// Minimum character count accepted by [`InputRenderable::submit`](crate::retained::EditBufferRenderable::submit)
    /// (upstream `minLength`). Clamped to `max_length` when constructed via
    /// [`InputRenderable::new`](super::InputRenderable::new) if both are set.
    /// Default: `0`.
    pub min_length: usize,
    /// Reject insertions that would take the value past this many characters.
    /// `None` accepts any length.
    pub max_length: Option<usize>,
    /// Custom key bindings merged over the editor defaults (upstream
    /// `keyBindings`). Default: empty.
    pub key_bindings: Vec<KeyBinding>,
    /// Custom key alias map merged over the default aliases (upstream
    /// `keyAliasMap`). Default: empty.
    pub key_alias_map: KeyAliasMap,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self {
            value: String::new(),
            placeholder: String::new(),
            placeholder_color: None,
            text_color: None,
            cursor_color: None,
            selection_color: None,
            selection_fg: None,
            selection_occupancy: SelectionOccupancy::default(),
            background_color: None,
            focused_background_color: None,
            focused_text_color: None,
            selectable: true,
            attributes: TextAttributes::empty(),
            show_cursor: true,
            cursor_style: CursorStyle::Block,
            scroll_margin: 0.1,
            scroll_speed: 16.0,
            syntax_style: None,
            tab_indicator: None,
            tab_indicator_color: None,
            min_length: 0,
            max_length: None,
            key_bindings: Vec::new(),
            key_alias_map: KeyAliasMap::new(),
        }
    }
}

/// Options for [`TextareaRenderable`](super::TextareaRenderable), adding the multi-line settings.
#[derive(Clone, Debug)]
pub struct TextareaOptions {
    /// The options shared with a single-line input.
    pub common: InputOptions,
    /// How lines longer than the viewport are broken.
    pub wrap_mode: WrapMode,
    /// Draw line numbers in a gutter.
    pub line_numbers: bool,
}

impl Default for TextareaOptions {
    fn default() -> Self {
        Self {
            common: InputOptions::default(),
            wrap_mode: WrapMode::Word,
            line_numbers: false,
        }
    }
}

/// Interior-mutable owner of [`EditorCore`]'s [`EditorView`] and its
/// [`ExtmarksController`].
///
/// Exposes the same `borrow`, `borrow_mut`, and `get_mut` methods as
/// `RefCell<EditorView>` so sibling `input_*.rs` modules and
/// [`EditBufferRenderable`] implementations compile unchanged while sharing the
/// single underlying [`EditorView`] with [`ExtmarksController`].
///
/// [`EditBufferRenderable`]: crate::retained::EditBufferRenderable
pub(in crate::retained) struct EditorCell {
    inner: RefCell<ExtmarksController>,
}

impl EditorCell {
    pub(in crate::retained) const fn new(view: EditorView) -> Self {
        Self {
            inner: RefCell::new(ExtmarksController::new(view)),
        }
    }

    pub(in crate::retained) fn borrow(&self) -> Ref<'_, EditorView> {
        Ref::map(self.inner.borrow(), ExtmarksController::view)
    }

    pub(in crate::retained) fn borrow_mut(&self) -> RefMut<'_, EditorView> {
        RefMut::map(self.inner.borrow_mut(), ExtmarksController::view_mut)
    }

    pub(in crate::retained) fn get_mut(&mut self) -> &mut EditorView {
        self.inner.get_mut().view_mut()
    }

    pub(in crate::retained) fn extmarks(&self) -> Ref<'_, ExtmarksController> {
        self.inner.borrow()
    }

    pub(in crate::retained) fn extmarks_mut(&mut self) -> &mut ExtmarksController {
        self.inner.get_mut()
    }
}

/// The editor state both renderables share.
///
/// Not public on purpose: it exists so the two public types cannot drift
/// apart, not as an API of its own. It is visible in `retained` only so that
/// the [`EditBufferRenderable`] implementations can reach the change callbacks.
///
/// [`EditBufferRenderable`]: crate::retained::EditBufferRenderable
pub(in crate::retained) struct EditorCore {
    pub(in crate::retained) editor: EditorCell,
    pub(in crate::retained) focused: bool,
    pub(in crate::retained) selectable: bool,
    pub(in crate::retained) placeholder: String,
    pub(in crate::retained) placeholder_color: Option<Rgba>,
    pub(in crate::retained) cursor_color: Option<Rgba>,
    pub(in crate::retained) selection_color: Option<Rgba>,
    pub(in crate::retained) selection_fg: Option<Rgba>,
    pub(in crate::retained) inherited_selection_bg: Option<Rgba>,
    pub(in crate::retained) inherited_selection_fg: Option<Rgba>,
    /// Cursor and scroll settings of the shared editor trait.
    pub(in crate::retained) draw: draw::DrawSettings,
    pub(in crate::retained) background_color: Option<Rgba>,
    pub(in crate::retained) max_length: Option<usize>,
    /// When true (`InputRenderable`), `max_length` counts UTF-16 code units
    /// matching upstream `input-max-length.conformance.json` (issue #529).
    /// When false (`TextareaRenderable`), it counts Unicode scalar values.
    pub(in crate::retained) max_length_utf16: bool,
    /// The editor traits and the change callbacks.
    pub(in crate::retained) events: EditorEvents,
    pub(in crate::retained) keys: EditorKeyBindings,
    /// Active uncommitted IME composition state, if any.
    pub(in crate::retained) ime_preedit: Option<super::ImePreedit>,
}

impl EditorCore {
    pub(in crate::retained) fn new(opts: &InputOptions) -> Self {
        let mut editor = EditorView::new(EditBuffer::with_text(&opts.value));
        editor.set_selection_occupancy(opts.selection_occupancy);
        let mut core = Self {
            editor: EditorCell::new(editor),
            focused: false,
            selectable: opts.selectable,
            placeholder: opts.placeholder.clone(),
            placeholder_color: opts.placeholder_color,
            cursor_color: opts.cursor_color,
            selection_color: opts.selection_color,
            selection_fg: opts.selection_fg,
            inherited_selection_bg: None,
            inherited_selection_fg: None,
            draw: draw::DrawSettings::default(),
            background_color: opts.background_color,
            max_length: opts.max_length,
            max_length_utf16: false,
            events: EditorEvents::default(),
            keys: EditorKeyBindings::default(),
            ime_preedit: None,
        };
        if let Some(color) = opts.text_color {
            core.set_text_color(Some(color));
        }
        if !opts.attributes.is_empty() {
            core.set_attributes(opts.attributes);
        }
        core.set_show_cursor(opts.show_cursor);
        core.set_cursor_style(opts.cursor_style);
        if (opts.scroll_margin - 0.1).abs() > f32::EPSILON {
            core.set_scroll_margin(opts.scroll_margin);
        }
        core.set_scroll_speed(opts.scroll_speed);
        if let Some(ref registry) = opts.syntax_style {
            core.text_buffer_mut()
                .set_syntax_styles(Arc::clone(registry));
        }
        core.set_tab_indicator(opts.tab_indicator);
        core.set_tab_indicator_color(opts.tab_indicator_color);
        if !opts.key_bindings.is_empty() {
            core.keys.set_bindings(opts.key_bindings.clone());
        }
        if !opts.key_alias_map.is_empty() {
            core.keys.set_aliases(opts.key_alias_map.clone());
        }
        core
    }

    /// Current width calculation method for this editor (GH #83).
    pub(in crate::retained) fn width_method(&self) -> crate::unicode::WidthMethod {
        self.editor.borrow().edit_buffer().buffer().width_method()
    }

    /// Update the editor's width calculation method when the session changes (GH #83).
    pub(in crate::retained) fn sync_width_method(
        &mut self,
        method: crate::unicode::WidthMethod,
    ) -> bool {
        let editor = self.editor.get_mut();
        if editor.edit_buffer().buffer().width_method() == method {
            return false;
        }
        editor.edit_buffer_mut().set_width_method(method);
        true
    }

    /// The text revision. An edit changed the text when it changed this.
    pub(in crate::retained) fn revision(&self) -> u64 {
        self.editor.borrow().edit_buffer().buffer().revision()
    }

    /// Report a cursor operation to the cursor callback.
    pub(in crate::retained) fn report_cursor(&mut self) {
        let editor = self.editor.borrow();
        self.events.cursor_changed(&editor);
    }

    /// Report an edit: commit the active undo group, then emit cursor and content events.
    pub(in crate::retained) fn report_edit(&mut self) {
        let editor = self.editor.get_mut();
        editor.edit_buffer_mut().commit();
        self.events.edited(editor);
    }

    /// Report an edit only if the text changed after `revision`.
    pub(in crate::retained) fn report_edit_since(&mut self, revision: u64) {
        if self.revision() != revision {
            self.report_edit();
        }
    }

    pub(in crate::retained) fn text(&self) -> String {
        self.editor.borrow().edit_buffer().text()
    }

    pub(in crate::retained) fn char_count(&self) -> usize {
        self.editor.borrow().edit_buffer().buffer().len_chars()
    }

    pub(in crate::retained) fn is_empty(&self) -> bool {
        self.editor.borrow().edit_buffer().buffer().is_empty()
    }

    pub(in crate::retained) fn cursor_offset(&self) -> usize {
        self.editor.borrow().edit_buffer().cursor().offset
    }

    /// The cursor as a logical row, column and offset.
    pub(in crate::retained) fn logical_cursor(&self) -> CursorPosition {
        self.editor.borrow().edit_buffer().get_cursor_position()
    }

    /// The number of logical lines.
    pub(in crate::retained) fn line_count(&self) -> usize {
        self.editor.borrow().edit_buffer().buffer().len_lines()
    }

    /// The number of rows after wrapping, for a viewport of `width` by `height`.
    pub(in crate::retained) fn virtual_line_count(&self, width: u32, height: u32) -> usize {
        self.editor.borrow().virtual_line_count(width, height)
    }

    /// The vertical scroll offset.
    pub(in crate::retained) fn scroll_y(&self) -> u32 {
        self.editor.borrow().scroll().1
    }

    /// The cursor in the wrapped view, for a viewport of `width` by `height`.
    pub(in crate::retained) fn visual_cursor(&self, width: u32, height: u32) -> VisualCursor {
        self.editor.borrow().visual_cursor(width, height)
    }

    /// The offset of the character that the cursor draws on, as upstream's
    /// `cursorCharacterOffset` defines it.
    pub(in crate::retained) fn cursor_character_offset(&self) -> Option<usize> {
        let len = self.char_count();
        if len == 0 {
            return None;
        }
        let cursor = self.logical_cursor();
        if cursor.offset >= len {
            return Some(if cursor.col > 0 { len - 1 } else { 0 });
        }
        let on_line_break = self.text().chars().nth(cursor.offset) == Some('\n');
        if on_line_break && cursor.col > 0 {
            return Some(cursor.offset - 1);
        }
        Some(cursor.offset)
    }

    /// The caret color.
    pub(in crate::retained) fn cursor_color(&self) -> Option<Rgba> {
        self.cursor_color
    }

    /// The background color of selected text.
    pub(in crate::retained) fn selection_color(&self) -> Option<Rgba> {
        self.selection_color
    }

    /// Insert `text`, honoring `max_length`.
    ///
    /// Returns the number of characters actually inserted. A limited field
    /// takes the prefix that fits rather than rejecting the whole insertion,
    /// so a paste into a nearly full field behaves like typing into one.
    pub(in crate::retained) fn insert(&mut self, text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }
        let editor = self.editor.get_mut();
        // Typing replaces the selection, as upstream `insertText` does.
        let replaced = editor.selected_range().is_some();
        if replaced {
            editor.delete_selected_text();
        }
        editor.clear_selection();
        let clipped = if self.max_length_utf16 {
            let used = editor.edit_buffer().text().encode_utf16().count();
            self.max_length.map_or(text, |limit| {
                cut_to_utf16_slice(text, Some(limit.saturating_sub(used)))
            })
        } else {
            let used = editor.edit_buffer().buffer().len_chars();
            self.max_length
                .map_or(text, |limit| cut_to(text, Some(limit.saturating_sub(used))))
        };
        let inserted = clipped.chars().count();
        if inserted == 0 {
            if replaced {
                editor.edit_buffer_mut().commit();
                self.events.edited(editor);
            }
            return 0;
        }
        editor.edit_buffer_mut().insert(clipped);
        editor.edit_buffer_mut().commit();
        self.events.edited(editor);
        inserted
    }

    /// Delete the selected text, if any, and report the edit. Returns whether
    /// there was a selection; upstream's delete methods remove a selection
    /// instead of one character.
    pub(in crate::retained) fn delete_selection(&mut self) -> bool {
        let editor = self.editor.get_mut();
        if editor.selected_range().is_none() {
            return false;
        }
        editor.delete_selected_text();
        editor.clear_selection();
        self.report_edit();
        true
    }

    /// Move the cursor to one end of the selection and drop the selection.
    /// Returns whether there was one; upstream's unshifted left and right
    /// moves collapse a selection without taking another step.
    pub(in crate::retained) fn collapse_selection(&mut self, to_start: bool) -> bool {
        let editor = self.editor.get_mut();
        let Some((start, end)) = editor.selected_range() else {
            editor.clear_selection();
            return false;
        };
        editor.edit_buffer_mut().set_cursor_by_offset_with_flags(
            if to_start { start } else { end },
            crate::text::EditCursorFlags::KEEP_OUTSIDE,
        );
        editor.clear_selection();
        self.report_cursor();
        true
    }

    /// The cursor offset and the selected range, to compare around a move.
    pub(in crate::retained) fn cursor_and_selection(&self) -> (usize, Option<(usize, usize)>) {
        let editor = self.editor.borrow();
        (
            editor.edit_buffer().cursor().offset,
            editor.selected_range(),
        )
    }

    /// Run `step` as a selecting move, as upstream's `moveCursor*` with
    /// `select: true`. It starts a selection at the cursor if there is none,
    /// runs the move, and extends the selection to the new cursor. Returns
    /// whether the cursor or the selection changed. It reports nothing; the
    /// caller reports the cursor when upstream's move does.
    pub(in crate::retained) fn select_step(&mut self, step: impl FnOnce(&mut EditorView)) -> bool {
        let before = self.cursor_and_selection();
        let editor = self.editor.get_mut();
        if editor.selected_range().is_none() {
            editor.start_selection();
        }
        step(editor);
        editor.extend_selection_to_cursor();
        self.cursor_and_selection() != before
    }

    /// Move the cursor by one word, as upstream's `moveWordForward` and
    /// `moveWordBackward`. A selection collapses to its end (forward) or its
    /// start (backward) instead. The move reports the cursor, also when the
    /// cursor stays. Returns whether the cursor or the selection changed.
    pub(in crate::retained) fn move_word(&mut self, forward: bool) -> bool {
        if self.collapse_selection(!forward) {
            return true;
        }
        let before = self.cursor_offset();
        let buffer = self.editor.get_mut().edit_buffer_mut();
        if forward {
            buffer.move_word_right();
        } else {
            buffer.move_word_left();
        }
        self.report_cursor();
        self.cursor_offset() != before
    }

    /// Delete one word, as upstream's `deleteWordForward` and
    /// `deleteWordBackward`. A selection is deleted instead. An edit that
    /// changes the text reports the cursor and then the content. Returns
    /// whether the text changed.
    pub(in crate::retained) fn delete_word(&mut self, forward: bool) -> bool {
        if self.delete_selection() {
            return true;
        }
        let revision = self.revision();
        let buffer = self.editor.get_mut().edit_buffer_mut();
        if forward {
            buffer.delete_word_forward();
        } else {
            buffer.delete_word_backward();
        }
        self.report_edit_since(revision);
        self.revision() != revision
    }

    /// Select all the text, as upstream's `selectAll`: clear the selection,
    /// put the cursor at the start, and select to the end. Each of the two
    /// cursor moves reports the cursor. Returns whether the cursor or the
    /// selection changed.
    pub(in crate::retained) fn select_all(&mut self) -> bool {
        let before = self.cursor_and_selection();
        let end = self.char_count();
        let editor = self.editor.get_mut();
        editor.clear_selection();
        editor.edit_buffer_mut().set_cursor_by_offset(0);
        self.report_cursor();
        let editor = self.editor.get_mut();
        editor.start_selection();
        editor.edit_buffer_mut().set_cursor_by_offset(end);
        editor.extend_selection_to_cursor();
        self.report_cursor();
        self.cursor_and_selection() != before
    }

    pub(in crate::retained) fn placeholder_style(&self, text: Style) -> Style {
        Style {
            fg: self.placeholder_color.or(text.fg),
            bg: text.bg,
            attributes: text.attributes | TextAttributes::DIM,
        }
    }

    /// Push the caret and selection styles into the editor before it draws.
    pub(in crate::retained) fn sync_styles(
        editor: &mut EditorView,
        caret: Style,
        selection: Style,
    ) {
        editor.set_cursor_style(caret);
        editor.set_selection_style(selection);
    }

    /// Apply the current selection style immediately to the underlying editor
    /// view, including any active selection.
    pub(in crate::retained) fn apply_selection_style(&mut self, state: &RenderableState) {
        let selection = self.selection_style(text_style(state));
        self.editor.get_mut().set_selection_style(selection);
    }

    pub(in crate::retained) fn sync_inherited_selection_colors(
        &mut self,
        bg: Option<Rgba>,
        fg: Option<Rgba>,
    ) -> bool {
        if self.inherited_selection_bg == bg && self.inherited_selection_fg == fg {
            return false;
        }
        self.inherited_selection_bg = bg;
        self.inherited_selection_fg = fg;
        true
    }

    pub(in crate::retained) fn selection_style(&self, text: Style) -> Style {
        Style {
            fg: self
                .selection_fg
                .or(self.inherited_selection_fg)
                .or(text.fg),
            bg: Some(
                self.selection_color
                    .or(self.inherited_selection_bg)
                    .unwrap_or_else(|| Rgba::from_rgb_u8(64, 64, 96)),
            ),
            attributes: text.attributes,
        }
    }
}

/// Draw the placeholder, with the caret over its first cell when focused.
///
/// The placeholder is clipped by display width rather than by character count,
/// so a wide grapheme that would straddle the right edge is dropped instead of
/// drawn half.
pub(in crate::retained) fn draw_placeholder(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    width: u32,
    placeholder: &str,
    style: Style,
    caret: Option<Style>,
) {
    let mut used = 0usize;
    let mut clipped =
        String::with_capacity(placeholder.len().min((width as usize).saturating_mul(4)));
    for cluster in graphemes(placeholder) {
        let w = display_width(cluster);
        if used + w > width as usize {
            break;
        }
        used += w;
        clipped.push_str(cluster);
    }
    if !clipped.is_empty() {
        buffer.draw_text(x, y, &clipped, style);
    }
    if let Some(caret_style) = caret {
        // The caret sits on the first cell, over the placeholder if there is
        // one and on a blank if there is not.
        let head = graphemes(&clipped).next().unwrap_or(" ");
        buffer.draw_text(x, y, head, caret_style);
    }
}

/// Build the text style from the renderable's own attributes.
pub(in crate::retained) fn text_style(state: &RenderableState) -> Style {
    let mut attributes = TextAttributes::empty();
    if state.bold {
        attributes |= TextAttributes::BOLD;
    }
    if state.italic {
        attributes |= TextAttributes::ITALIC;
    }
    if state.underline {
        attributes |= TextAttributes::UNDERLINE;
    }
    if state.strikethrough {
        attributes |= TextAttributes::STRIKETHROUGH;
    }
    if state.dim {
        attributes |= TextAttributes::DIM;
    }
    if state.blink {
        attributes |= TextAttributes::BLINK;
    }
    Style {
        fg: state.fg,
        bg: state.bg,
        attributes,
    }
}

/// `text` without its newlines, as upstream `Input` stores a value
/// (`Input.ts:65, 112, 131` at `5f6f286c`).
pub(in crate::retained) fn single_line(text: &str) -> String {
    text.replace(['\n', '\r'], "")
}

/// Prefix of `text` cut to at most `limit` characters without bisecting any
/// Unicode grapheme cluster (`anomalyco/opentui` PR #2133); all of `text` with
/// no limit.
pub(in crate::retained) fn cut_to(text: &str, limit: Option<usize>) -> &str {
    let Some(limit) = limit else {
        return text;
    };
    let mut byte_end = 0usize;
    let mut count = 0usize;
    for cluster in crate::unicode::graphemes(text) {
        let cluster_chars = cluster.chars().count();
        if count.saturating_add(cluster_chars) > limit {
            break;
        }
        byte_end += cluster.len();
        count += cluster_chars;
    }
    &text[..byte_end]
}

/// Prefix of `text` cut to at most `limit` UTF-16 code units without bisecting
/// any Unicode grapheme cluster (`anomalyco/opentui` issue #529 /
/// `input-max-length.conformance.json`); all of `text` with no limit.
fn cut_to_utf16_slice(text: &str, limit: Option<usize>) -> &str {
    let Some(limit) = limit else {
        return text;
    };
    let mut byte_end = 0usize;
    let mut count = 0usize;
    for cluster in crate::unicode::graphemes(text) {
        let cluster_units = cluster.encode_utf16().count();
        if count.saturating_add(cluster_units) > limit {
            break;
        }
        byte_end += cluster.len();
        count += cluster_units;
    }
    &text[..byte_end]
}

/// `text` cut to at most `limit` UTF-16 code units without bisecting any
/// Unicode grapheme cluster (`anomalyco/opentui` issue #529 /
/// `input-max-length.conformance.json`); all of it with no limit.
pub(in crate::retained) fn cut_to_utf16(text: &str, limit: Option<usize>) -> String {
    cut_to_utf16_slice(text, limit).to_owned()
}

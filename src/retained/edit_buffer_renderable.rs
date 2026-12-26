//! The contract that the two editable renderables share.
//!
//! Upstream OpenTUI has an abstract `EditBufferRenderable` class. Its
//! `InputRenderable` and `TextareaRenderable` extend that class
//! (`renderables/EditBufferRenderable.ts` at `da5507e1`). This module is the
//! Rust form of that base. It holds the [`EditBufferRenderable`] trait, which
//! [`InputRenderable`] and [`TextareaRenderable`] implement. It also holds the
//! editor traits that an application's keymap reads, and the cursor and content
//! change events.
//!
//! # Editor traits are metadata
//!
//! [`EditorTraits`] tells which keys the editor wants for itself
//! ([`EditorCapture`]), whether its key bindings are suspended, and a status
//! text. [`EditBufferRenderable::handle_key_press`] honors `suspend` and
//! `capture`; application keymaps can also read these traits directly, because
//! the application owns focus and global key routing (see the
//! [`input`](crate::retained::input) module). When new traits differ from the
//! current traits, the traits-change callback gets the new and the previous
//! traits. Equal traits change nothing and call nothing.
//!
//! # When the change callbacks run
//!
//! The callbacks run synchronously, before the editing call returns. Upstream
//! delivers them on a later turn of its event loop, and this crate has no event
//! loop. The editor owns its callbacks, so a callback cannot read the editor.
//! A callback records what it needs, and the application reads the editor
//! after the call returns.
//!
//! The rules follow upstream's edit buffer at `da5507e1`:
//!
//! - A horizontal move, a move to the start or end of a line, and
//!   `set_cursor_offset` report the cursor, also when the cursor stays.
//! - An edit that changes the text reports the cursor and then the content.
//!   An edit that changes nothing reports nothing. Examples are a backward
//!   delete at the start and an insertion that a full input refuses.
//! - `set_text` reports the cursor and then the content, also for equal text.
//! - A move that the view makes, not the edit buffer, reports nothing. These
//!   are the vertical moves of `move_up` and `move_down`, and the cursor that
//!   follows a mouse selection. Upstream's view writes the cursor without the
//!   edit-buffer event (`zig/editor-view.zig:312-370,546-620`).
//! - Selection changes, focus, and blur report nothing.
//!
//! [`InputRenderable`]: crate::retained::InputRenderable
//! [`TextareaRenderable`]: crate::retained::TextareaRenderable
//!
//! # Example
//!
//! ```text
//! use std::cell::RefCell;
//! use std::rc::Rc;
//!
//! use cellblit::retained::{
//!     CursorChangeEvent, EditBufferRenderable, EditorCapture, EditorTraits, InputOptions,
//!     InputRenderable, RenderableOptions,
//! };
//!
//! let mut input = InputRenderable::new(
//!     "name",
//!     RenderableOptions::default(),
//!     InputOptions::default(),
//! );
//! let columns = Rc::new(RefCell::new(Vec::new()));
//! let sink = Rc::clone(&columns);
//! input.set_on_cursor_change(Some(Box::new(move |event: &CursorChangeEvent| {
//!     sink.borrow_mut().push(event.visual_column);
//! })));
//!
//! // Key handling can serve either editor through the trait.
//! let editor: &mut dyn EditBufferRenderable = &mut input;
//! // A wide grapheme is two cells, so the callback records cell 4.
//! editor.insert("日本");
//! // The application's keymap reads the captures back.
//! editor.set_traits(EditorTraits::new().with_capture([EditorCapture::Escape]));
//! let escape_goes_to_editor = editor.traits().captures(EditorCapture::Escape);
//! ```

use crate::color::Rgba;
use crate::highlight::SyntaxStyleRegistry;
use crate::input::{KeyEvent, PasteEvent};
use crate::retained::base::Renderable;
use crate::retained::input::{InputRenderable, TextareaRenderable};
use crate::retained::key_binding::{KeyBinding, TextareaAction};
use crate::retained::key_binding_map::KeyAliasMap;
use crate::style::TextAttributes;
use crate::terminal::CursorStyle;
use crate::text::{CursorPosition, Highlight, SelectionOccupancy, VisualCursor, WrapMode};
use std::sync::Arc;

#[path = "edit_buffer_renderable_types.rs"]
mod types;
pub use types::{EditorCapture, EditorTraits};

#[path = "edit_buffer_renderable_keys.rs"]
mod keys;
pub(super) use keys::EditorKeyBindings;

#[path = "edit_buffer_renderable_events.rs"]
mod events;
pub(super) use events::EditorEvents;
pub use events::{
    ContentChangeCallback, ContentChangeEvent, CursorChangeCallback, CursorChangeEvent,
    SubmitCallback, SubmitEvent, TraitsChangeCallback,
};

mod sealed {
    /// Keeps [`EditBufferRenderable`](super::EditBufferRenderable) closed to
    /// this crate, so that new members stay additive.
    pub trait Sealed {}

    impl Sealed for super::InputRenderable {}
    impl Sealed for super::TextareaRenderable {}
}

/// The editing surface that [`InputRenderable`] and [`TextareaRenderable`]
/// share.
///
/// This is the Rust form of upstream's abstract `EditBufferRenderable` class.
/// Code that handles keys for either editor can take a
/// `&mut dyn EditBufferRenderable`. The concrete types keep their inherent
/// methods, and a trait method with the same name calls the inherent method.
/// The selection queries and `clear_selection` come from [`Renderable`].
///
/// The trait is sealed: only this crate's editors implement it, so new members
/// stay additive. Offsets are character offsets, as everywhere in the Rust
/// text layer. The module documentation tells when the change callbacks run.
///
/// [`InputRenderable`]: crate::retained::InputRenderable
/// [`TextareaRenderable`]: crate::retained::TextareaRenderable
pub trait EditBufferRenderable: Renderable + sealed::Sealed {
    /// The text, without styling (upstream `plainText`).
    fn plain_text(&self) -> String;

    /// Replace the text (upstream `setText`). This resets the cursor and the
    /// undo history, and reports the cursor and then the content.
    fn set_text(&mut self, text: &str);

    /// Insert text at the cursor (upstream `insertText`), and return the
    /// number of characters accepted.
    ///
    /// A maximum length can clip the text. A single-line input removes line
    /// breaks, as upstream's `insertText` does.
    fn insert(&mut self, text: &str) -> usize;

    /// Delete the grapheme before the cursor (upstream `deleteCharBackward`).
    fn delete_backward(&mut self);

    /// Delete the grapheme after the cursor (upstream `deleteChar`).
    fn delete_forward(&mut self);

    /// The cursor position as a character offset (upstream `cursorOffset`).
    fn cursor_offset(&self) -> usize;

    /// Move the cursor to a character offset, clamped to the text length
    /// (the upstream `cursorOffset` setter).
    fn set_cursor_offset(&mut self, offset: usize);

    /// Move the cursor one grapheme left (upstream `moveCursorLeft`, without
    /// the `select` option).
    fn move_left(&mut self);

    /// Move the cursor one grapheme right (upstream `moveCursorRight`, without
    /// the `select` option).
    fn move_right(&mut self);

    /// Move the cursor one visual row up (upstream `moveCursorUp`). This
    /// reports nothing, as in upstream.
    fn move_up(&mut self);

    /// Move the cursor one visual row down (upstream `moveCursorDown`). This
    /// reports nothing, as in upstream.
    fn move_down(&mut self);

    /// Move the cursor one grapheme left and extend the selection to it
    /// (upstream `moveCursorLeft({ select: true })`). Return whether the
    /// cursor or the selection changed. This reports the cursor, also when
    /// the cursor stays.
    fn move_left_select(&mut self) -> bool;

    /// Move the cursor one grapheme right and extend the selection to it
    /// (upstream `moveCursorRight({ select: true })`). Return whether the
    /// cursor or the selection changed. This reports the cursor, also when
    /// the cursor stays.
    fn move_right_select(&mut self) -> bool;

    /// Move the cursor one visual row up and extend the selection to it
    /// (upstream `moveCursorUp({ select: true })`). Return whether the cursor
    /// or the selection changed. This reports nothing, as `move_up` does.
    fn move_up_select(&mut self) -> bool;

    /// Move the cursor one visual row down and extend the selection to it
    /// (upstream `moveCursorDown({ select: true })`). Return whether the
    /// cursor or the selection changed. This reports nothing, as `move_down`
    /// does.
    fn move_down_select(&mut self) -> bool;

    /// Move the cursor to the next word boundary (upstream `moveWordForward`).
    /// With a selection, collapse it to its end instead. Return whether the
    /// cursor or the selection changed. This reports the cursor, also when
    /// the cursor stays.
    fn move_word_forward(&mut self) -> bool;

    /// Move the cursor to the previous word boundary (upstream
    /// `moveWordBackward`). With a selection, collapse it to its start
    /// instead. Return whether the cursor or the selection changed. This
    /// reports the cursor, also when the cursor stays.
    fn move_word_backward(&mut self) -> bool;

    /// Delete from the cursor to the next word boundary (upstream
    /// `deleteWordForward`), or delete the selection. Return whether the text
    /// changed. An edit that changes the text reports the cursor and then the
    /// content; one that changes nothing reports nothing.
    fn delete_word_forward(&mut self) -> bool;

    /// Delete from the previous word boundary to the cursor (upstream
    /// `deleteWordBackward`), or delete the selection. Return whether the text
    /// changed. This reports as `delete_word_forward` does.
    fn delete_word_backward(&mut self) -> bool;

    /// Select all the text and put the cursor at the end (upstream
    /// `selectAll`). Return whether the cursor or the selection changed. The
    /// cursor moves to the start and then to the end, and each move reports
    /// the cursor.
    fn select_all(&mut self) -> bool;

    /// Move the cursor to the start of the line, and return whether it moved.
    ///
    /// An input uses the logical line (upstream `gotoLineHome`). A text area
    /// uses the visual line (upstream `gotoVisualLineHome`).
    fn goto_line_start(&mut self) -> bool;

    /// Move the cursor to the end of the line, and return whether it moved.
    ///
    /// An input uses the logical line (upstream `gotoLineEnd`). A text area
    /// uses the visual line (upstream `gotoVisualLineEnd`).
    fn goto_line_end(&mut self) -> bool;

    /// Select the characters in `start..end` (upstream `setSelection`).
    fn set_selection(&mut self, start: usize, end: usize);

    /// The selected text, if there is a selection (upstream
    /// `getSelectedText`).
    fn selected_text(&self) -> Option<String>;

    /// Draw the caret (upstream `focus`). This does not take focus from
    /// another renderable, because this crate does not track focus.
    fn focus(&mut self);

    /// Stop drawing the caret (upstream `blur`).
    fn blur(&mut self);

    /// Whether the editor draws its caret (upstream `focused`).
    fn is_focused(&self) -> bool;

    /// The number of logical lines (upstream `lineCount`).
    fn line_count(&self) -> usize;

    /// The number of rows after wrapping, for the editor's own size (upstream
    /// `virtualLineCount`).
    fn virtual_line_count(&self) -> usize;

    /// The vertical scroll offset in rows (upstream `scrollY`).
    fn scroll_y(&self) -> u32;

    /// The cursor as a logical row, column and offset (upstream
    /// `logicalCursor`).
    fn logical_cursor(&self) -> CursorPosition;

    /// The cursor in the wrapped view, for the editor's own size (upstream
    /// `visualCursor`).
    fn visual_cursor(&self) -> VisualCursor;

    /// The offset of the character that the caret draws on (upstream
    /// `cursorCharacterOffset`). It is `None` for empty text. At the end of
    /// the text, or on a line break after column 0, the caret sits on the
    /// character before it.
    fn cursor_character_offset(&self) -> Option<usize>;

    /// The caret color (upstream `cursorColor`).
    fn cursor_color(&self) -> Option<Rgba>;

    /// The background color of selected text (upstream `selectionBg`).
    fn selection_color(&self) -> Option<Rgba>;

    /// Set the caret color (upstream `cursorColor`).
    fn set_cursor_color(&mut self, color: Option<Rgba>);

    /// Set the background color of selected text (upstream `selectionBg`).
    fn set_selection_color(&mut self, color: Option<Rgba>);

    /// How selection endpoints occupy text (upstream `selectionOccupancy`,
    /// reviewed head `32d67005` only).
    fn selection_occupancy(&self) -> SelectionOccupancy;

    /// Set how selection endpoints occupy text (upstream
    /// `selectionOccupancy`, reviewed head `32d67005` only).
    fn set_selection_occupancy(&mut self, occupancy: SelectionOccupancy);

    /// The foreground of text that has no color of its own (upstream
    /// `textColor`). A new editor reports the foreground of its theme.
    fn text_color(&self) -> Option<Rgba>;

    /// Set the foreground of text that has no color of its own (upstream
    /// `textColor`, which calls `setDefaultFg`). `None` returns to the theme
    /// foreground, as upstream `textColor = undefined` returns to the default.
    /// A later theme change on the edit buffer replaces it.
    fn set_text_color(&mut self, color: Option<Rgba>);

    /// The fill drawn behind the editor (upstream `backgroundColor`). `None`
    /// leaves whatever is underneath.
    fn background_color(&self) -> Option<Rgba>;

    /// Set the fill drawn behind the editor (upstream `backgroundColor`). It
    /// is the fill that `InputOptions::background_color` sets.
    fn set_background_color(&mut self, color: Option<Rgba>);

    /// The foreground of selected text (upstream `selectionFg`). `None` keeps
    /// the text foreground.
    fn selection_fg(&self) -> Option<Rgba>;

    /// Set the foreground of selected text (upstream `selectionFg`), restyling
    /// any active selection immediately.
    fn set_selection_fg(&mut self, color: Option<Rgba>);

    /// The attributes of text that has none of its own (upstream
    /// `attributes`).
    fn attributes(&self) -> TextAttributes;

    /// Replace the attributes of text that has none of its own (upstream
    /// `attributes`, which calls `setDefaultAttributes`).
    fn set_attributes(&mut self, attributes: TextAttributes);

    /// How lines longer than the viewport are broken (upstream `wrapMode`). A
    /// single-line input is always [`WrapMode::None`].
    fn wrap_mode(&self) -> WrapMode;

    /// Set how lines longer than the viewport are broken (upstream
    /// `wrapMode`). A single-line input keeps [`WrapMode::None`]: upstream
    /// `Input` builds with `wrapMode: "none"` (`Input.ts:79`), and one row has
    /// nowhere to wrap to.
    fn set_wrap_mode(&mut self, mode: WrapMode);

    /// Whether the caret is drawn while the editor has focus (upstream
    /// `showCursor`). A new editor shows it.
    fn show_cursor(&self) -> bool;

    /// Show or hide the caret (upstream `showCursor`). A hidden caret's cell
    /// is drawn like the text around it, as a blurred editor draws it.
    fn set_show_cursor(&mut self, show: bool);

    /// The caret's shape (upstream `cursorStyle.style`). A new editor draws a
    /// block.
    fn cursor_style(&self) -> CursorStyle;

    /// Set the caret's shape (upstream `cursorStyle`). The editor paints the
    /// caret into its cell rather than moving the terminal cursor, so a block
    /// fills the cell with the cursor color, an underline underlines the glyph
    /// in the cursor color, and a bar, which a cell cannot hold beside its
    /// glyph, is drawn as the block. Upstream's `blinking` has no counterpart.
    fn set_cursor_style(&mut self, style: CursorStyle);

    /// The fraction of the viewport kept between the cursor and the edge it
    /// moves toward (upstream `scrollMargin`). A new editor keeps 0.1, rounded
    /// up to whole rows or columns.
    fn scroll_margin(&self) -> f32;

    /// Set the scroll margin (upstream `scrollMargin`). The value is held
    /// between 0 and 0.5. The text area applies it to rows, and both editors
    /// apply it to columns when lines do not wrap.
    fn set_scroll_margin(&mut self, margin: f32);

    /// The step for scrolling while a selection is dragged past an edge
    /// (upstream `scrollSpeed`). A new editor reports 16. Nothing reads it
    /// yet: the editors have no drag scrolling.
    fn scroll_speed(&self) -> f32;

    /// Set the drag-scroll step (upstream `scrollSpeed`). A negative value is
    /// kept as 0.
    fn set_scroll_speed(&mut self, speed: f32);

    /// The character drawn in the first cell of each tab (upstream
    /// `tabIndicator`). A new editor has none.
    fn tab_indicator(&self) -> Option<char>;

    /// Set the character drawn in the first cell of each tab (upstream
    /// `tabIndicator`). The other cells of the tab stay blank, and `None`
    /// draws the whole tab blank again. The renderable is marked dirty only
    /// when the value changes.
    ///
    /// Written differences: upstream takes a string or a number; this crate
    /// takes one `char`, as [`TextBufferRenderable::set_tab_indicator`] does.
    /// Upstream draws a tab two cells wide; here a tab still runs to the
    /// buffer's next tab stop, so the indicator's cell is followed by up to
    /// `tab_width - 1` blank cells. Upstream keeps drawing the last
    /// indicator after `tabIndicator = undefined`; here `None` removes it.
    ///
    /// [`TextBufferRenderable::set_tab_indicator`]: crate::retained::TextBufferRenderable::set_tab_indicator
    fn set_tab_indicator(&mut self, indicator: Option<char>);

    /// The color of the tab indicator (upstream `tabIndicatorColor`). A new
    /// editor has none.
    fn tab_indicator_color(&self) -> Option<Rgba>;

    /// Set the color of the tab indicator (upstream `tabIndicatorColor`).
    /// With no color, the indicator is drawn in the default foreground, or
    /// white when there is none, where upstream uses the foreground of the
    /// cell under the tab. `None` removes the color. The renderable is
    /// marked dirty only when the value changes.
    fn set_tab_indicator_color(&mut self, color: Option<Rgba>);

    /// Add a highlight to `line` by character columns. Ref ID 1 is the syntax highlighter's.
    #[doc(alias = "addHighlight")]
    fn add_highlight(&mut self, line: usize, highlight: Highlight);
    /// Add a highlight by buffer character offsets. It is not tied to a line.
    #[doc(alias = "addHighlightByCharRange")]
    fn add_highlight_by_char_range(&mut self, highlight: Highlight);
    /// Remove every highlight that carries `ref_id`.
    #[doc(alias = "removeHighlightsByRef")]
    fn remove_highlights_by_ref(&mut self, ref_id: u16);
    /// Remove the highlights tied to `line`.
    #[doc(alias = "clearLineHighlights")]
    fn clear_line_highlights(&mut self, line: usize);
    /// Remove all highlights, syntax ones too until the next highlight update.
    #[doc(alias = "clearAllHighlights")]
    fn clear_all_highlights(&mut self);
    /// The style-ID highlights tied to `line`, with display columns.
    #[doc(alias = "getLineHighlights")]
    fn line_highlights(&self, line: usize) -> Vec<Highlight>;
    /// Use `registry` to turn style IDs into styles.
    #[doc(alias = "syntaxStyle")]
    fn set_syntax_style(&mut self, registry: Arc<SyntaxStyleRegistry>);
    /// The registry that turns style IDs into styles, if one is set.
    #[doc(alias = "getSyntaxStyle")]
    fn syntax_style(&self) -> Option<Arc<SyntaxStyleRegistry>>;

    /// Put the cursor at the start of `line` (upstream `gotoLine`). A selection
    /// is cleared and the cursor is reported. A line past the last one puts the
    /// cursor at the end of the text. Returns whether the cursor moved. A
    /// single-line input does not move for any line but 0.
    fn goto_line(&mut self, line: usize) -> bool;

    /// Move to the start of the text (upstream `gotoBufferHome`). A selection
    /// collapses to its start instead. Reports the cursor.
    fn goto_buffer_home(&mut self) -> bool;

    /// Move to the end of the text (upstream `gotoBufferEnd`). A selection
    /// collapses to its end instead. Reports the cursor.
    fn goto_buffer_end(&mut self) -> bool;

    /// Move to the start of the logical line (upstream `gotoLineHome`), on
    /// both editors. At column 0 of a later line, move to the end of the line
    /// before. A selection collapses to its start instead. Return whether the
    /// cursor or the selection changed. This reports the cursor, also when the
    /// cursor stays.
    #[doc(alias = "gotoLineHome")]
    fn goto_logical_line_start(&mut self) -> bool;

    /// Move to the end of the logical line (upstream `gotoLineEnd`), on both
    /// editors. At the end of a line that is not the last, move to the start
    /// of the next line. A selection collapses to its end instead. Return and
    /// report as `goto_logical_line_start` does.
    #[doc(alias = "gotoLineEnd")]
    fn goto_logical_line_end(&mut self) -> bool;

    /// The selecting forms below move as their base move does and extend the
    /// selection to the cursor. With no selection, the selection starts at the
    /// cursor. Each returns whether the cursor or the selection changed, and
    /// reports the cursor, also when the cursor stays.
    ///
    /// This one is `goto_logical_line_start` with upstream's
    /// `gotoLineHome({ select: true })`.
    fn goto_logical_line_start_select(&mut self) -> bool;

    /// `goto_logical_line_end` with upstream `gotoLineEnd({ select: true })`.
    fn goto_logical_line_end_select(&mut self) -> bool;

    /// `goto_line_start` with selection: the visual line on a text area
    /// (upstream `gotoVisualLineHome({ select: true })`), the logical line on
    /// an input.
    fn goto_line_start_select(&mut self) -> bool;

    /// `goto_line_end` with selection: the visual line on a text area
    /// (upstream `gotoVisualLineEnd({ select: true })`), the logical line on
    /// an input.
    fn goto_line_end_select(&mut self) -> bool;

    /// Select to the start of the text (upstream `gotoBufferHome({ select: true })`).
    fn goto_buffer_home_select(&mut self) -> bool;

    /// Select to the end of the text (upstream `gotoBufferEnd({ select: true })`).
    fn goto_buffer_end_select(&mut self) -> bool;

    /// Select to the next word boundary (upstream `moveWordForward({ select: true })`).
    fn move_word_forward_select(&mut self) -> bool;

    /// Select to the previous word boundary (upstream `moveWordBackward({ select: true })`).
    fn move_word_backward_select(&mut self) -> bool;

    /// Delete from the start of the line to the cursor (upstream
    /// `deleteToLineStart`). At column 0 it deletes the line break before the
    /// cursor. Returns whether the text changed.
    fn delete_to_line_start(&mut self) -> bool;

    /// Delete from the cursor to the end of the line (upstream
    /// `deleteToLineEnd`). Returns whether the text changed.
    fn delete_to_line_end(&mut self) -> bool;

    /// Delete the cursor's line with its line break (upstream `deleteLine`).
    /// Returns whether the text changed.
    fn delete_line(&mut self) -> bool;

    /// Insert a line break at the cursor (upstream `newLine`). A single-line
    /// input refuses and returns `false`.
    fn new_line(&mut self) -> bool;

    /// Insert one character at the cursor (upstream `insertChar`). It replaces
    /// a selection. A maximum length can refuse it, and a single-line input
    /// refuses a line break. Returns whether the text changed.
    fn insert_char(&mut self, ch: &str) -> bool;

    /// Delete the selected text (upstream `deleteSelection`). Returns `false`
    /// when nothing is selected.
    fn delete_selection(&mut self) -> bool;

    /// Undo the last edit group (upstream `undo`). It clears the selection.
    /// An undo that changes the text reports the cursor and then the content.
    /// Returns `true`, as upstream does, also when there is nothing to undo.
    fn undo(&mut self) -> bool;

    /// Redo the last undone edit group (upstream `redo`), by the rules of
    /// [`undo`](Self::undo).
    fn redo(&mut self) -> bool;

    /// Delete all the text (upstream `clear`), as one undo step. It clears
    /// the selection and the text highlights and puts the cursor at the start.
    fn clear(&mut self);

    /// Replace all the text as one undo step (upstream `replaceText`). Unlike
    /// `set_text`, it keeps the undo history. It clears the selection, puts
    /// the cursor at the start, and reports the cursor and then the content. A
    /// single-line input removes line breaks, as `set_text` does.
    fn replace_text(&mut self, text: &str);

    /// Delete between two line and column positions (upstream `deleteRange`).
    /// Columns count characters. The cursor goes to the start of the range.
    fn delete_range(
        &mut self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    );

    /// The text between two character offsets (upstream `getTextRange`). It is
    /// empty when `start` is not before `end`; an `end` past the text stops at
    /// the end of the text.
    fn text_range(&self, start: usize, end: usize) -> String;

    /// The text between two line and column positions (upstream
    /// `getTextRangeByCoords`), by the rules of [`text_range`](Self::text_range).
    fn text_range_by_coords(
        &self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> String;

    /// The editor traits (upstream `traits`). They start empty.
    fn traits(&self) -> &EditorTraits;

    /// Replace the editor traits (the upstream `traits` setter).
    ///
    /// When `traits` differs from the current traits, the traits-change
    /// callback runs with the new and the previous traits. This is upstream's
    /// `traits-changed` event. `destroy` clears the traits first, as upstream
    /// does.
    fn set_traits(&mut self, traits: EditorTraits);

    /// Set or remove the cursor-change callback (upstream `onCursorChange`).
    fn set_on_cursor_change(&mut self, callback: Option<CursorChangeCallback>);

    /// Set or remove the content-change callback (upstream
    /// `onContentChange`).
    fn set_on_content_change(&mut self, callback: Option<ContentChangeCallback>);

    /// Set or remove the traits-change callback, which receives upstream's
    /// `traits-changed` event.
    fn set_on_traits_change(&mut self, callback: Option<TraitsChangeCallback>);

    /// Submit the editor (upstream `submit`), and return whether the submit
    /// was accepted.
    ///
    /// A text area calls the submit callback, if there is one, and returns
    /// `true`, as upstream's `TextareaRenderable.submit` does.
    ///
    /// An input does not call the submit callback, because upstream's
    /// `InputRenderable` overrides `submit` and never calls the submit
    /// listener. It returns `false` and calls nothing when the value has
    /// fewer characters than [`InputRenderable::min_length`]. Otherwise it
    /// calls the change callback if the value differs from the last committed
    /// value, then the enter callback, and returns `true`.
    ///
    /// [`InputRenderable::min_length`]: crate::retained::InputRenderable::min_length
    fn submit(&mut self) -> bool;

    /// Set or remove the submit callback (upstream `onSubmit`).
    ///
    /// Only a text area's [`submit`](Self::submit) calls it. An input stores
    /// the callback and its `submit` does not call it, as in upstream.
    fn set_on_submit(&mut self, callback: Option<SubmitCallback>);

    /// Insert pasted text at the cursor (upstream `handlePaste`).
    ///
    /// The text loses its ANSI escape sequences first. An input also removes
    /// every `\n` and `\r`, and inserts nothing when no text is left. The
    /// text goes through [`insert`](Self::insert), so an input's maximum
    /// length clips it and the module rules tell what is reported.
    fn handle_paste(&mut self, paste: &PasteEvent);

    /// Replace the custom key bindings (the upstream `keyBindings` setter).
    ///
    /// The bindings are merged over the defaults with
    /// [`merge_key_bindings`](crate::retained::merge_key_bindings): a custom
    /// binding replaces the default with the same identity, and the other
    /// defaults stay. The defaults are
    /// [`default_textarea_key_bindings`](crate::retained::default_textarea_key_bindings).
    /// An input also binds `return`, `kpenter` and `linefeed` to `submit`
    /// before the custom bindings, as upstream's `InputRenderable`
    /// constructor does, and keeps them after this call.
    fn set_key_bindings(&mut self, bindings: Vec<KeyBinding>);

    /// The custom key bindings, without the defaults. They start empty.
    fn key_bindings(&self) -> &[KeyBinding];

    /// Replace the custom key aliases (the upstream `keyAliasMap` setter).
    /// They are merged over
    /// [`default_key_aliases`](crate::retained::default_key_aliases).
    fn set_key_alias_map(&mut self, aliases: KeyAliasMap);

    /// The custom key aliases, without the defaults. They start empty.
    fn key_alias_map(&self) -> &KeyAliasMap;

    /// Handle one key press, and return whether the editor used it (upstream
    /// `handleKeyPress` in `src/renderables/Textarea.ts`).
    ///
    /// Unless [`traits`](Self::traits) sets `suspend`, a bound key runs its
    /// action through [`apply_action`](Self::apply_action) and returns that
    /// result. When `traits.capture` is `Some`, keys belonging to the four
    /// [`EditorCapture`] groups (`Escape`, `Navigate`, `Submit`, `Tab`) are
    /// handled only when their group is listed in `capture` (and return
    /// `false` otherwise). Otherwise, with no Ctrl, Alt, Meta, Super or Hyper
    /// held, a `KeyCode::Char` of a space or any character from U+0020 up,
    /// except U+007F, is inserted and gives `true`. Any other key gives
    /// `false`. A key release gives `false` and changes nothing; upstream
    /// calls this only for presses.
    ///
    /// This reads no terminal: the application parses keys and calls it.
    fn handle_key_press(&mut self, key: &KeyEvent) -> bool;

    /// Run one key-binding action on this editor, and return whether the
    /// action was handled (upstream `buildActionHandlers` in
    /// `src/renderables/Textarea.ts`).
    ///
    /// Each action calls the method that upstream's table names. The
    /// `line-home` and `line-end` actions move to the logical line edges. The
    /// `visual-line-*` actions use [`goto_line_start`](Self::goto_line_start)
    /// and [`goto_line_end`](Self::goto_line_end), which stop at a wrap on a
    /// text area and are the logical edges on an input. The `select-*`
    /// actions use the selecting forms.
    ///
    /// The cursor moves and the character deletes return `()` here. Upstream's
    /// `moveCursor*`, `deleteCharBackward` and `deleteChar` always return
    /// `true`, so those actions return `true`. An input refuses `newline` and
    /// returns `false`, as upstream's `InputRenderable.newLine` does.
    ///
    /// `submit` calls [`submit`](Self::submit) and returns its result.
    #[doc(alias = "buildActionHandlers")]
    fn apply_action(&mut self, action: TextareaAction) -> bool {
        // No wildcard arm: a new action is a compile error here.
        match action {
            TextareaAction::MoveLeft => {
                self.move_left();
                true
            }
            TextareaAction::MoveRight => {
                self.move_right();
                true
            }
            TextareaAction::MoveUp => {
                self.move_up();
                true
            }
            TextareaAction::MoveDown => {
                self.move_down();
                true
            }
            TextareaAction::SelectLeft => self.move_left_select(),
            TextareaAction::SelectRight => self.move_right_select(),
            TextareaAction::SelectUp => self.move_up_select(),
            TextareaAction::SelectDown => self.move_down_select(),
            TextareaAction::LineHome => self.goto_logical_line_start(),
            TextareaAction::LineEnd => self.goto_logical_line_end(),
            TextareaAction::SelectLineHome => self.goto_logical_line_start_select(),
            TextareaAction::SelectLineEnd => self.goto_logical_line_end_select(),
            TextareaAction::VisualLineHome => self.goto_line_start(),
            TextareaAction::VisualLineEnd => self.goto_line_end(),
            TextareaAction::SelectVisualLineHome => self.goto_line_start_select(),
            TextareaAction::SelectVisualLineEnd => self.goto_line_end_select(),
            TextareaAction::SelectBufferHome => self.goto_buffer_home_select(),
            TextareaAction::SelectBufferEnd => self.goto_buffer_end_select(),
            TextareaAction::BufferHome => self.goto_buffer_home(),
            TextareaAction::BufferEnd => self.goto_buffer_end(),
            TextareaAction::DeleteLine => self.delete_line(),
            TextareaAction::DeleteToLineEnd => self.delete_to_line_end(),
            TextareaAction::DeleteToLineStart => self.delete_to_line_start(),
            TextareaAction::Backspace => {
                self.delete_backward();
                true
            }
            TextareaAction::Delete => {
                self.delete_forward();
                true
            }
            TextareaAction::Newline => self.new_line(),
            TextareaAction::Undo => self.undo(),
            TextareaAction::Redo => self.redo(),
            TextareaAction::WordForward => self.move_word_forward(),
            TextareaAction::WordBackward => self.move_word_backward(),
            TextareaAction::SelectWordForward => self.move_word_forward_select(),
            TextareaAction::SelectWordBackward => self.move_word_backward_select(),
            TextareaAction::DeleteWordForward => self.delete_word_forward(),
            TextareaAction::DeleteWordBackward => self.delete_word_backward(),
            TextareaAction::SelectAll => self.select_all(),
            TextareaAction::Submit => self.submit(),
        }
    }
}

#[path = "edit_buffer_renderable_impls.rs"]
mod impls;

/// Whether [`Renderable::editor_kind`] of `renderable` is `Some` (upstream
/// `isEditBufferRenderable`).
///
/// The two editors that implement [`EditBufferRenderable`] give `true`. An
/// application type that overrides `editor_kind` to return `Some` also gives
/// `true`, although it cannot implement the sealed trait. The check costs one
/// trait call. It cannot turn a `&dyn Renderable` into a
/// `&dyn EditBufferRenderable`. An application keeps the concrete handle of
/// the editor that it gives input to.
#[must_use]
pub fn is_edit_buffer_renderable(renderable: &dyn Renderable) -> bool {
    renderable.editor_kind().is_some()
}

#[cfg(test)]
#[path = "edit_buffer_renderable_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_lines_tests.rs"]
mod line_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_undo_tests.rs"]
mod undo_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_style_tests.rs"]
mod style_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_draw_tests.rs"]
mod draw_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_tab_tests.rs"]
mod tab_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_select_tests.rs"]
mod select_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_action_tests.rs"]
mod action_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_submit_tests.rs"]
mod submit_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_key_tests.rs"]
mod key_tests;

#[cfg(test)]
#[path = "edit_buffer_renderable_highlight_tests.rs"]
mod highlight_tests;

//! `InputRenderable` and `TextareaRenderable` — retained renderables for
//! editable text.
//!
//! # These are views, not editors
//!
//! The crate already has the editor: [`EditBuffer`](crate::text::EditBuffer) holds the rope, the cursor
//! and the undo history, and [`EditorView`](crate::text::EditorView) adds wrapping, selection, scrolling
//! and a cursor that knows its display column. Neither is a renderable, so
//! neither can go in a retained tree. That is the whole gap these two types
//! close. They own an [`EditorView`](crate::text::EditorView) and forward to it; no editing logic is
//! reimplemented here, and a fix in the text layer is a fix here.
//!
//! [`Renderable::render`](crate::retained::Renderable::render) takes `&self` while [`EditorView::render_to`](crate::text::EditorView::render_to) takes
//! `&mut self`, because the editor resolves highlighting before it draws. The
//! editor therefore sits behind a `RefCell`, the same device
//! [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable) uses for its
//! content buffer, and for the same reason: every borrow is confined to one
//! method with no reentrancy, since an editor has no children that could reach
//! back into it while it draws.
//!
//! # Focus is told, never decided
//!
//! [`BoxRenderable`](crate::retained::BoxRenderable) dropped its `focused`
//! state deliberately, and its documentation states the rule: "Focus is an
//! application concept — which element input is directed at — and this is a
//! renderer-first crate: the box draws a border in the color it is given."
//!
//! These two types keep that rule and still answer [`focus`](InputRenderable::focus)
//! and [`blur`](InputRenderable::blur), because the two things are not the same
//! question. A box highlights while focused, and an application can express
//! that by passing a different border color — so the box needs no focus state.
//! A text editor draws a *caret*, and the application cannot pass one in: the
//! caret's position is a fact only the editor knows, derived from the cursor
//! offset, the wrap layout and the display width of every grapheme before it.
//!
//! So focus here is an input, not a decision. `focus()` and `blur()` set one
//! boolean that changes drawing and nothing else: a focused editor draws its
//! caret, a blurred one does not. There is no focus manager, no focus
//! traversal, no notion of which renderable "has" focus, and no way for one
//! editor to take focus from another. The application still owns all of that,
//! and still owns key handling — nothing here reads the keyboard.
//!
//! [`CliRenderer`](crate::retained::CliRenderer) does give keys a place to go:
//! the application hands it keys, pastes or raw input bytes, and the renderer
//! runs its key listeners and reports whether one prevented the default (see
//! `retained/key_input.rs`). That changes none of the above. The renderer still
//! reads no terminal, applies no key to any editor and tracks no focus; the
//! application applies each key the listeners left alone to the editor it
//! focused.
//!
//! For the same reason there is deliberately no `current_focused_editor`
//! accessor on [`CliRenderer`](crate::retained::CliRenderer). Answering it
//! would mean the renderer tracked which editor is focused, which is exactly
//! the focus manager this crate declines to be. An application that needs it
//! holds the handle it focused.
//!
//! # Telling the two apart
//!
//! [`Renderable::editor_kind`](crate::retained::Renderable::editor_kind) reports [`EditorKind`](crate::retained::EditorKind) so callers can branch on
//! which editor they have without downcasting. Key handling differs between a
//! single-line input and a multi-line textarea — Enter submits in one and
//! inserts a newline in the other — so a keymap has to make this distinction,
//! and a trait method makes it total and cheap.
//!
//! # Example
//!
//! ```
//! use cellblit::retained::{
//!     InputOptions, InputRenderable, Renderable, RenderableOptions,
//! };
//! use cellblit::OptimizedBuffer;
//!
//! let mut input = InputRenderable::new(
//!     "name",
//!     RenderableOptions {
//!         width: Some(20),
//!         ..Default::default()
//!     },
//!     InputOptions {
//!         placeholder: "your name".into(),
//!         ..Default::default()
//!     },
//! );
//!
//! input.focus();
//! input.insert("Ada");
//! assert_eq!(input.plain_text(), "Ada");
//!
//! let mut frame = OptimizedBuffer::new(20, 1);
//! input.render_recursive(&mut frame, 0.0);
//! ```

#[path = "input_lines.rs"]
mod lines;

#[path = "input_bulk.rs"]
mod bulk;

#[path = "input_select_moves.rs"]
mod select_moves;

#[path = "input_style.rs"]
mod style;

#[path = "input_highlight.rs"]
mod highlight;

#[path = "input_draw.rs"]
mod draw;

#[path = "input_events.rs"]
mod input_events;

#[path = "input_line_info.rs"]
mod line_info;

#[path = "input_focus_colors.rs"]
mod focus_colors;

#[path = "input_initial_value.rs"]
mod initial_value;

#[path = "input_ime.rs"]
mod ime;

#[cfg(test)]
#[path = "input_value_tests.rs"]
mod value_tests;

mod core;
mod single_line;
mod textarea;

use core::{EditorCore, cut_to_utf16, draw_placeholder, single_line, text_style};
pub use core::{InputOptions, TextareaOptions};
pub use ime::ImePreedit;
pub(in crate::retained) use input_events::InputValueEvents;
pub use input_events::{InputLengthError, InputValueCallback};
pub use single_line::InputRenderable;
pub use textarea::{TextareaRenderable, is_input_renderable, is_textarea_renderable};

#[cfg(test)]
mod tests;

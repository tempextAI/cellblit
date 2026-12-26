//! Text storage and editing with styled segments.
//!
//! This module provides rope-backed text buffers for efficient editing of
//! large documents.
//!
//! # Grapheme Pool Policy
//!
//! This module's public API uses `&str` for text content, keeping grapheme pool
//! details internal. Multi-codepoint grapheme clusters (emoji, ZWJ sequences) are
//! handled transparently during rendering using [`crate::GraphemeId::placeholder`] for
//! width-aware layout without pool allocation. Users needing direct grapheme pool
//! access should use [`crate::GraphemePool`] and [`crate::GraphemeId`] from the crate root.
//!
//! Key types:
//!
//! - [`TextBuffer`]: Styled text storage with syntax highlighting support
//! - [`EditBuffer`]: Editable buffer with cursor movement and undo/redo
//! - [`EditorView`]: Visual rendering with line numbers and selection
//! - [`TextBufferView`]: Viewport configuration with wrapping modes
//! - [`LineInfoProvider`]: Visual-line layout in display columns
//!
//! # Examples
//!
//! ## Basic Text Buffer
//!
//! ```
//! use cellblit::TextBuffer;
//!
//! let buffer = TextBuffer::with_text("Hello, world!");
//! assert_eq!(buffer.len_chars(), 13);
//! assert_eq!(buffer.len_lines(), 1);
//! ```
//!
//! ## Editable Buffer with Undo
//!
//! ```
//! use cellblit::EditBuffer;
//!
//! let mut editor = EditBuffer::new();
//! editor.insert("Hello");
//! editor.commit(); // Create undo checkpoint
//! editor.insert(" World");
//! editor.commit();
//! assert_eq!(editor.text(), "Hello World");
//!
//! // Undo the last insert
//! editor.undo();
//! assert_eq!(editor.text(), "Hello");
//!
//! // Redo brings it back
//! editor.redo();
//! assert_eq!(editor.text(), "Hello World");
//! ```

mod buffer;
mod code_view;
mod edit;
mod editor;
mod extmark;
mod extmark_adjust;
mod extmark_control;
mod line_columns;
pub mod node;
mod rope;
mod segment;
mod selection;
pub mod styled_text;
pub mod styled_text_links;
pub mod table_width;
mod view;

pub use buffer::{CaptureHighlightRun, HighlightLayerId, TextBuffer, WidthMethodError};
pub use code_view::{CodeView, Diagnostic, DiffMark, Severity, split_chunk_lines};
pub use edit::{
    CursorPosition, EditBuffer, EditContentCallback, EditCursorCallback, EditCursorFlags,
    LogicalCursor, measure_edit_text,
};
pub use editor::{EditorView, VisualCursor};
pub use extmark::{Extmark, ExtmarkId, ExtmarkKind, ExtmarkSet};
pub use extmark_control::{
    EditExtmark, ExtmarkOptions, ExtmarksController, create_extmarks_controller,
};
pub use line_columns::{LineColumnInfo, LineInfoProvider};
pub use rope::RopeWrapper;
pub(crate) use rope::borrow_or_copy_rope_slice;
pub use segment::{Highlight, StyledChunk, StyledSegment};
pub use selection::SelectionBehavior;
pub use styled_text::{StyledText, TextChunk, TextChunkLink};
pub use styled_text_links::{StyledLinkLimits, allocate_styled_text_links};
pub use view::{
    LineInfo, LocalSelection, MeasureResult, Selection, SelectionOccupancy, TextBufferView,
    TextMeasure, ViewLineCache, Viewport, WrapIndent, WrapMode,
};

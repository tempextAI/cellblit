//! Offset-based extmarks owned by a controller that wraps an editor view.
//!
//! Counterpart of the upstream `ExtmarksController` and
//! `createExtmarksController` (`lib/extmarks.ts`). The controller owns the
//! [`EditorView`], so every edit passes through it and moves the marks. This
//! file holds the mark store (create, read, list, delete and clear) and the
//! type-name registry; child modules forward inserts and deletes, skip and
//! delete virtual marks, keep bounded undo and redo of the marks, and keep the
//! buffer's highlights in step with styled marks.
//!
//! Written differences from upstream:
//!
//! - Offsets count `char`s, newlines included.
//! - The record is named [`EditExtmark`] because [`crate::Extmark`] already
//!   names the line and column record.
//! - `data` and `metadata` are `Option<String>`.
//! - `virtual` is a Rust keyword, so the field is `is_virtual`.
//! - Type id and metadata live inside each record.
//! - `destroy` consumes the controller and gives the view back, so no call
//!   can follow it.
//!
//! Every list returns marks in `(start, id)` order, matching [`EditBuffer`]'s
//! native mark ordering (GH #80 / upstream PR #2104). Priority is stored on
//! each mark and does not reorder lists.
//!
//! Layout for later additions: methods that need the private fields go in
//! child modules declared at the end of this file with
//! `#[path = "extmark_control_<topic>.rs"] mod <topic>;`. A child module can
//! read the private fields, so no field needs wider visibility.

use std::collections::BTreeMap;

use super::editor::EditorView;
use super::extmark::ExtmarkId;

/// One offset-based mark stored by an [`ExtmarksController`].
///
/// Offsets count `char`s, newlines included. The range is `start..end`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EditExtmark {
    /// Identifier given by the controller; the first mark gets 1.
    pub id: ExtmarkId,
    /// First offset inside the mark.
    pub start: usize,
    /// First offset after the mark.
    pub end: usize,
    /// A virtual mark is a range the cursor skips over as one unit.
    pub is_virtual: bool,
    /// Highlight priority; 0 unless set at creation. It does not reorder
    /// any list.
    pub priority: u8,
    /// Syntax style id of the mark's highlight; `None` unless set at
    /// creation. Only a mark with a style id adds a highlight.
    pub style_id: Option<u32>,
    /// Type id; 0 unless set at creation.
    pub type_id: u32,
    /// Caller data stored with the mark.
    pub data: Option<String>,
    /// Caller metadata, read back with [`ExtmarksController::metadata_for`].
    pub metadata: Option<String>,
}

/// Options for [`ExtmarksController::create`].
///
/// Build with [`ExtmarkOptions::new`] and the chained setters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExtmarkOptions {
    /// First offset inside the mark.
    pub start: usize,
    /// First offset after the mark.
    pub end: usize,
    /// Whether the mark is virtual; default `false`.
    pub is_virtual: bool,
    /// Highlight priority; default 0.
    pub priority: u8,
    /// Syntax style id of the mark's highlight; default `None`, which adds
    /// no highlight.
    pub style_id: Option<u32>,
    /// Type id; default 0.
    pub type_id: u32,
    /// Caller data; default `None`.
    pub data: Option<String>,
    /// Caller metadata; default `None`.
    pub metadata: Option<String>,
}

impl ExtmarkOptions {
    /// Options for a plain mark over `start..end` with every other value at
    /// its default.
    #[must_use]
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            ..Self::default()
        }
    }

    /// Set whether the mark is virtual.
    #[must_use]
    pub const fn virtual_mark(mut self, is_virtual: bool) -> Self {
        self.is_virtual = is_virtual;
        self
    }

    /// Set the highlight priority.
    #[must_use]
    pub const fn priority(mut self, priority: u8) -> Self {
        self.priority = priority;
        self
    }

    /// Set the syntax style id. The controller keeps a highlight with this
    /// style over the mark's text, as [`ExtmarksController`] describes.
    #[must_use]
    pub const fn style_id(mut self, style_id: u32) -> Self {
        self.style_id = Some(style_id);
        self
    }

    /// Set the type id.
    #[must_use]
    pub const fn type_id(mut self, type_id: u32) -> Self {
        self.type_id = type_id;
        self
    }

    /// Set the caller data.
    #[must_use]
    pub fn data(mut self, data: impl Into<String>) -> Self {
        self.data = Some(data.into());
        self
    }

    /// Set the caller metadata.
    #[must_use]
    pub fn metadata(mut self, metadata: impl Into<String>) -> Self {
        self.metadata = Some(metadata.into());
        self
    }
}

/// Offset-based extmarks over an [`EditorView`] the controller owns.
///
/// Build with [`create_extmarks_controller`] or [`ExtmarksController::new`].
/// The controller gives out only a shared reference to the view, so no edit
/// can skip it. [`ExtmarksController::destroy`] gives the view back.
///
/// Highlights: after every change to the marks or the text, the controller
/// removes the highlights it added to the view's text buffer and adds one
/// highlight per line of each mark that has a style id, with the mark's
/// style id and priority. Its highlights carry the reference id `u16::MAX`;
/// highlights with any other reference stay. Upstream removes every
/// highlight in the buffer and uses the mark id as the reference. The
/// buffer needs a syntax style registry, or no highlight is added.
pub struct ExtmarksController {
    view: EditorView,
    type_ids: BTreeMap<String, u32>,
    type_names: BTreeMap<u32, String>,
    next_type_id: u32,
}

impl std::fmt::Debug for ExtmarksController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtmarksController")
            .field("marks", &self.view.edit_buffer().marks())
            .field("type_names", &self.type_names)
            .finish_non_exhaustive()
    }
}

/// Create an [`ExtmarksController`] that owns `view`.
///
/// Counterpart of the upstream `createExtmarksController`.
#[must_use]
pub fn create_extmarks_controller(view: EditorView) -> ExtmarksController {
    ExtmarksController::new(view)
}

impl ExtmarksController {
    /// Create a controller that owns `view`, delegating mark storage to
    /// `view`'s [`EditBuffer`](crate::text::EditBuffer).
    #[must_use]
    pub const fn new(view: EditorView) -> Self {
        Self {
            view,
            type_ids: BTreeMap::new(),
            type_names: BTreeMap::new(),
            next_type_id: 1,
        }
    }

    /// The view the controller owns.
    #[must_use]
    pub const fn view(&self) -> &EditorView {
        &self.view
    }

    /// Mutable access to the view for crate-internal retained wrappers.
    #[must_use]
    pub(crate) const fn view_mut(&mut self) -> &mut EditorView {
        &mut self.view
    }

    /// Give the view back, leaving the marks owned by its
    /// [`EditBuffer`](crate::text::EditBuffer) in place (upstream PR #2104;
    /// call [`clear`](Self::clear) first to drop them).
    #[must_use]
    pub fn destroy(self) -> EditorView {
        self.view
    }

    /// Store a mark on the underlying [`EditBuffer`](crate::text::EditBuffer)
    /// and return its id.
    ///
    /// Malformed ranges (`start > end`) return [`ExtmarkId::new(0)`](ExtmarkId::new). Offsets
    /// past the end of the text clamp to the text length. Valid ids start at 1
    /// and increase monotonically without reuse (upstream PRs #2094, #2104).
    pub fn create(&mut self, options: ExtmarkOptions) -> ExtmarkId {
        self.view.edit_buffer_mut().add_mark(options)
    }

    /// Remove the mark with `id`. Returns `false` when no such mark exists.
    pub fn delete(&mut self, id: ExtmarkId) -> bool {
        self.view.edit_buffer_mut().remove_mark(id)
    }

    /// The mark with `id`, if any.
    #[must_use]
    pub fn get(&self, id: ExtmarkId) -> Option<&EditExtmark> {
        self.view.edit_buffer().mark(id)
    }

    /// Every mark, in `(start, id)` order (upstream PR #2104).
    #[must_use]
    pub fn get_all(&self) -> &[EditExtmark] {
        self.view.edit_buffer().marks()
    }

    /// Every virtual mark, in `(start, id)` order (upstream PR #2104).
    #[must_use]
    pub fn get_virtual(&self) -> Vec<&EditExtmark> {
        self.view.edit_buffer().virtual_marks()
    }

    /// Every mark with `start <= offset < end`, in `(start, id)` order. A mark
    /// with `start == end` is never found.
    #[must_use]
    pub fn get_at_offset(&self, offset: usize) -> Vec<&EditExtmark> {
        self.view.edit_buffer().marks_at_offset(offset)
    }

    /// Every mark with type id `type_id`, in `(start, id)` order.
    #[must_use]
    pub fn get_all_for_type_id(&self, type_id: u32) -> Vec<&EditExtmark> {
        self.view.edit_buffer().marks_for_type_id(type_id)
    }

    /// Remove every mark. Registered types stay, and the next id does not
    /// go back to 1.
    pub fn clear(&mut self) {
        self.view.edit_buffer_mut().clear_marks();
    }

    /// Return the type id for `type_name`, registering it on first use.
    ///
    /// Type ids start at 1; id 0 is the default type and has no name.
    pub fn register_type(&mut self, type_name: &str) -> u32 {
        if let Some(&existing) = self.type_ids.get(type_name) {
            return existing;
        }
        let type_id = self.next_type_id;
        self.next_type_id = self.next_type_id.saturating_add(1);
        self.type_ids.insert(type_name.to_owned(), type_id);
        self.type_names.insert(type_id, type_name.to_owned());
        type_id
    }

    /// The id registered for `type_name`, if any.
    #[must_use]
    pub fn type_id(&self, type_name: &str) -> Option<u32> {
        self.type_ids.get(type_name).copied()
    }

    /// The name registered for `type_id`, if any.
    #[must_use]
    pub fn type_name(&self, type_id: u32) -> Option<&str> {
        self.type_names.get(&type_id).map(String::as_str)
    }

    /// The metadata stored with the mark `id`, if the mark exists and has
    /// metadata.
    #[must_use]
    pub fn metadata_for(&self, id: ExtmarkId) -> Option<&str> {
        self.get(id).and_then(|mark| mark.metadata.as_deref())
    }

    /// Set the selection range on the owned [`EditorView`] by character
    /// offsets.
    ///
    /// Forwarded to [`EditorView::set_selection`]. Offsets may be given in
    /// either order; [`selected_range`](Self::selected_range) and
    /// [`selected_text`](Self::selected_text) normalize the range, and
    /// [`delete_selected_text`](Self::delete_selected_text) deletes it while
    /// updating marks.
    pub fn set_selection(&mut self, start: usize, end: usize) {
        self.view.set_selection(start, end);
    }

    /// Clear the selection on the owned [`EditorView`].
    ///
    /// Forwarded to [`EditorView::clear_selection`]. Afterwards
    /// [`has_selection`](Self::has_selection) returns `false` and
    /// [`delete_selected_text`](Self::delete_selected_text) does nothing.
    pub fn clear_selection(&mut self) {
        self.view.clear_selection();
    }

    /// Whether the owned [`EditorView`] has a non-empty selection.
    ///
    /// Forwarded to [`EditorView::has_selection`].
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.view.has_selection()
    }

    /// The normalized selected character range on the owned [`EditorView`], or
    /// `None` when nothing or an empty range is selected.
    ///
    /// Forwarded to [`EditorView::selected_range`].
    #[must_use]
    pub fn selected_range(&self) -> Option<(usize, usize)> {
        self.view.selected_range()
    }

    /// The currently selected text on the owned [`EditorView`], or `None` when
    /// nothing or an empty range is selected.
    ///
    /// Forwarded to [`EditorView::selected_text`].
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.view.selected_text()
    }
}

#[cfg(test)]
mod tests {
    use super::{ExtmarkOptions, ExtmarksController, create_extmarks_controller};
    use crate::text::{EditBuffer, EditorView, ExtmarkId};
    use std::error::Error;

    fn controller(text: &str) -> ExtmarksController {
        create_extmarks_controller(EditorView::new(EditBuffer::with_text(text)))
    }

    fn ids(marks: &[&super::EditExtmark]) -> Vec<u64> {
        marks.iter().map(|mark| mark.id.raw()).collect()
    }

    fn range(marks: &ExtmarksController, id: ExtmarkId) -> Result<(usize, usize), String> {
        marks
            .get(id)
            .map(|mark| (mark.start, mark.end))
            .ok_or_else(|| {
                let raw = id.raw();
                format!("mark {raw} missing")
            })
    }

    #[test]
    fn create_gives_ids_from_one_and_stores_the_range() -> Result<(), Box<dyn Error>> {
        let mut marks = controller("hello world");
        let first = marks.create(ExtmarkOptions::new(2, 5));
        let second = marks.create(ExtmarkOptions::new(6, 9));
        assert_eq!(first, ExtmarkId::new(1));
        assert_eq!(second, ExtmarkId::new(2));
        let mark = marks.get(ExtmarkId::new(1)).ok_or("mark 1 missing")?;
        assert_eq!((mark.start, mark.end), (2, 5));
        assert!(!mark.is_virtual);
        assert_eq!(mark.type_id, 0);
        assert_eq!(mark.priority, 0);
        Ok(())
    }

    #[test]
    fn get_at_offset_lists_containing_marks_in_creation_order() -> Result<(), Box<dyn Error>> {
        let mut marks = controller("hello world");
        marks.create(ExtmarkOptions::new(2, 5));
        marks.create(ExtmarkOptions::new(4, 8));
        assert_eq!(ids(&marks.get_at_offset(4)), vec![1, 2]);
        assert_eq!(ids(&marks.get_at_offset(5)), vec![2]);
        assert!(
            marks.get_at_offset(8).is_empty(),
            "expected empty, got {:?}",
            marks.get_at_offset(8)
        );
        assert_eq!(ids(&marks.get_at_offset(2)), vec![1]);
        Ok(())
    }

    #[test]
    fn register_type_reuses_known_names_and_counts_from_one() -> Result<(), Box<dyn Error>> {
        let mut marks = controller("abc");
        assert_eq!(marks.register_type("link"), 1);
        assert_eq!(marks.register_type("link"), 1);
        assert_eq!(marks.register_type("diag"), 2);
        assert_eq!(marks.type_name(2), Some("diag"));
        assert_eq!(marks.type_id("link"), Some(1));
        assert_eq!(marks.type_id("x"), None);
        Ok(())
    }

    #[test]
    fn delete_removes_a_typed_mark_once() -> Result<(), Box<dyn Error>> {
        let mut marks = controller("hello world");
        let link = marks.register_type("link");
        let id = marks.create(ExtmarkOptions::new(1, 3).type_id(link));
        marks.create(ExtmarkOptions::new(4, 6));
        assert_eq!(ids(&marks.get_all_for_type_id(1)), vec![id.raw()]);
        assert!(marks.delete(id));
        assert!(!marks.delete(id));
        assert!(
            marks.get_all_for_type_id(1).is_empty(),
            "expected empty, got {:?}",
            marks.get_all_for_type_id(1)
        );
        assert_eq!(marks.get_all().len(), 1);
        Ok(())
    }

    #[test]
    fn style_id_and_priority_options_are_stored_on_the_mark() -> Result<(), Box<dyn Error>> {
        // The builder stores both values; a mark without a style id has none.
        let mut marks = controller("hello");
        let styled = marks.create(ExtmarkOptions::new(1, 4).style_id(7).priority(3));
        let plain = marks.create(ExtmarkOptions::new(0, 2));
        let stored = marks.get(styled).ok_or("styled mark missing")?;
        assert_eq!(stored.style_id, Some(7));
        assert_eq!(stored.priority, 3);
        assert_eq!((stored.start, stored.end), (1, 4));
        assert_eq!(marks.get(plain).ok_or("plain mark missing")?.style_id, None);
        Ok(())
    }

    #[test]
    fn metadata_and_virtual_marks_read_back() -> Result<(), Box<dyn Error>> {
        let mut marks = controller("say @bob hi");
        let plain = marks.create(ExtmarkOptions::new(0, 3).metadata("note"));
        let mention = marks.create(ExtmarkOptions::new(4, 8).virtual_mark(true).data("bob"));
        assert_eq!(marks.metadata_for(plain), Some("note"));
        assert_eq!(ids(&marks.get_virtual()), vec![mention.raw()]);
        let stored = marks.get(mention).ok_or("virtual mark missing")?;
        assert_eq!(stored.data.as_deref(), Some("bob"));
        assert!(marks.delete(plain));
        assert_eq!(marks.metadata_for(plain), None);
        marks.clear();
        assert!(
            marks.get_all().is_empty(),
            "expected empty, got {:?}",
            marks.get_all()
        );
        Ok(())
    }

    #[test]
    fn destroy_returns_the_view_with_text_and_cursor() -> Result<(), Box<dyn Error>> {
        let mut buffer = EditBuffer::with_text("ab\ncdef");
        buffer.set_cursor_by_offset(5);
        let mut marks = create_extmarks_controller(EditorView::new(buffer));
        marks.create(ExtmarkOptions::new(0, 2));
        assert_eq!(marks.view().edit_buffer().text(), "ab\ncdef");
        let view = marks.destroy();
        let cursor = view.edit_buffer().cursor();
        assert_eq!(view.edit_buffer().text(), "ab\ncdef");
        assert_eq!(cursor.offset, 5);
        assert_eq!((cursor.row, cursor.col), (1, 2));
        Ok(())
    }

    #[test]
    fn set_selection_and_delete_selected_text_update_text_marks_and_undo()
    -> Result<(), Box<dyn Error>> {
        let mut marks = controller("abcdefghij");
        let before = marks.create(ExtmarkOptions::new(0, 2));
        let spanning = marks.create(ExtmarkOptions::new(1, 9));
        let inside = marks.create(ExtmarkOptions::new(4, 6));
        let after = marks.create(ExtmarkOptions::new(8, 10));

        // Negative precondition: no selection exists before set_selection.
        assert!(!marks.has_selection());
        assert_eq!(marks.selected_range(), None);
        assert_eq!(marks.selected_text(), None);

        // Forward selection exposes normalized range and selected text.
        marks.set_selection(2, 5);
        assert!(marks.has_selection());
        assert_eq!(marks.selected_range(), Some((2, 5)));
        assert_eq!(marks.selected_text().as_deref(), Some("cde"));

        // Reversed selection normalizes endpoints and drives delete_selected_text.
        marks.set_selection(7, 3);
        assert!(marks.has_selection());
        assert_eq!(marks.selected_range(), Some((3, 7)));
        assert_eq!(marks.selected_text().as_deref(), Some("defg"));

        marks.delete_selected_text();
        assert_eq!(marks.view().edit_buffer().text(), "abchij");
        assert!(!marks.has_selection());
        assert_eq!(marks.selected_range(), None);
        assert_eq!(marks.selected_text(), None);
        assert_eq!(range(&marks, before)?, (0, 2));
        assert_eq!(range(&marks, spanning)?, (1, 5));
        assert!(marks.get(inside).is_none());
        assert_eq!(range(&marks, after)?, (4, 6));

        // The deletion commits one undo step that restores text and marks.
        assert!(marks.can_undo());
        assert!(marks.undo());
        assert_eq!(marks.view().edit_buffer().text(), "abcdefghij");
        assert_eq!(range(&marks, before)?, (0, 2));
        assert_eq!(range(&marks, spanning)?, (1, 9));
        assert_eq!(range(&marks, inside)?, (4, 6));
        assert_eq!(range(&marks, after)?, (8, 10));
        Ok(())
    }

    #[test]
    fn clear_selection_and_empty_selection_make_delete_selected_text_a_noop()
    -> Result<(), Box<dyn Error>> {
        let mut marks = controller("hello world");
        let word = marks.create(ExtmarkOptions::new(6, 11));

        // Active selection first, then cleared as the negative control.
        marks.set_selection(0, 5);
        assert!(marks.has_selection());
        assert_eq!(marks.selected_range(), Some((0, 5)));
        assert_eq!(marks.selected_text().as_deref(), Some("hello"));

        marks.clear_selection();
        assert!(!marks.has_selection());
        assert_eq!(marks.selected_range(), None);
        assert_eq!(marks.selected_text(), None);

        marks.delete_selected_text();
        assert_eq!(marks.view().edit_buffer().text(), "hello world");
        assert_eq!(range(&marks, word)?, (6, 11));
        assert!(!marks.can_undo());

        // Empty selection (start == end) is also a no-op and reports no selection.
        marks.set_selection(4, 4);
        assert!(!marks.has_selection());
        assert_eq!(marks.selected_range(), None);
        assert_eq!(marks.selected_text(), None);

        marks.delete_selected_text();
        assert_eq!(marks.view().edit_buffer().text(), "hello world");
        assert_eq!(range(&marks, word)?, (6, 11));
        assert!(!marks.can_undo());
        Ok(())
    }

    #[test]
    fn selection_controls_virtual_mark_cursor_skipping() -> Result<(), Box<dyn Error>> {
        let mut buffer = EditBuffer::with_text("say @bob hi");
        buffer.set_cursor_by_offset(2);
        let mut marks = create_extmarks_controller(EditorView::new(buffer));
        let mention = marks.create(ExtmarkOptions::new(4, 8).virtual_mark(true));

        // With an active selection, moving into a virtual mark keeps the target offset.
        marks.set_selection(1, 5);
        assert!(marks.has_selection());
        assert_eq!(marks.selected_range(), Some((1, 5)));
        assert_eq!(marks.selected_text().as_deref(), Some("ay @"));
        marks.set_cursor_by_offset(6);
        assert_eq!(marks.view().edit_buffer().cursor().offset, 6);

        // Clearing selection restores virtual-mark skipping on forward moves.
        marks.clear_selection();
        assert!(!marks.has_selection());
        assert_eq!(marks.selected_range(), None);
        assert_eq!(marks.selected_text(), None);
        marks.set_cursor_by_offset(2);
        marks.set_cursor_by_offset(6);
        assert_eq!(marks.view().edit_buffer().cursor().offset, 8);
        assert_eq!(range(&marks, mention)?, (4, 8));
        Ok(())
    }
}

#[path = "extmark_control_insert.rs"]
mod insert;

#[path = "extmark_control_delete.rs"]
mod delete;

#[path = "extmark_control_virtual.rs"]
mod virtual_marks;

#[path = "extmark_control_history.rs"]
mod history;

#[path = "extmark_control_highlight.rs"]
mod highlight;

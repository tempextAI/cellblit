//! Native offset-based extmark ownership, highlight synchronization, and
//! atomic-mark cursor rules on [`EditBuffer`] (GH #80 / upstream PRs #2094,
//! #2104, #2111, #2113).

use super::EditBuffer;
use crate::text::extmark::ExtmarkId;
use crate::text::extmark_adjust;
use crate::text::extmark_control::{EditExtmark, ExtmarkOptions};
use crate::text::segment::Highlight;

/// Reference id of every highlight synchronized from [`EditBuffer`] extmarks.
pub const MARK_HIGHLIGHT_REF: u16 = u16::MAX;

bitflags::bitflags! {
    /// Cursor and deletion rules around atomic (virtual) extmarks
    /// (GH #80 / upstream PR #2113: `OT_EDIT_ATOMIC`, `OT_EDIT_KEEP_OUTSIDE`,
    /// `OT_EDIT_CURSOR_OFFSET_ATOMIC`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct EditCursorFlags: u32 {
        /// Treat atomic (virtual) marks as indivisible units on horizontal
        /// moves and single-character deletes (`OT_EDIT_ATOMIC`).
        const ATOMIC = 1 << 0;
        /// Snap a cursor that lands strictly inside an atomic mark to its
        /// outer boundary (`OT_EDIT_KEEP_OUTSIDE`).
        const KEEP_OUTSIDE = 1 << 1;
        /// Setting the cursor by offset into an atomic mark from outside jumps
        /// to its far side (`OT_EDIT_CURSOR_OFFSET_ATOMIC`).
        const CURSOR_OFFSET_ATOMIC = 1 << 2;
    }
}

/// Id, start and end of a virtual (atomic) mark.
pub type VirtualMarkSpan = (ExtmarkId, usize, usize);

impl EditBuffer {
    /// Add an offset-based extmark owned directly by this edit buffer
    /// (GH #80 / upstream PRs #2094, #2104).
    ///
    /// - Malformed ranges (`options.start > options.end`) return
    ///   [`ExtmarkId::new(0)`](ExtmarkId::new) without storing a mark or advancing the ID
    ///   counter.
    /// - Offsets past the end of the text clamp to the current text length.
    /// - Valid IDs start at 1, increase monotonically, and are never reused
    ///   across `undo`, `redo`, `remove_mark`, or `clear_marks`.
    /// - Styled marks synchronize into the buffer's highlights automatically.
    pub fn add_mark(&mut self, options: ExtmarkOptions) -> ExtmarkId {
        if options.start > options.end {
            return ExtmarkId::new(0);
        }
        let total = self.buffer.len_chars();
        let start = options.start.min(total);
        let end = options.end.min(total);
        let id = ExtmarkId::new(self.next_mark_id);
        self.next_mark_id = self.next_mark_id.saturating_add(1);
        let styled = options.style_id.is_some();
        let mark = EditExtmark {
            id,
            start,
            end,
            is_virtual: options.is_virtual,
            priority: options.priority,
            style_id: options.style_id,
            type_id: options.type_id,
            data: options.data,
            metadata: options.metadata,
        };
        let insert_idx = self
            .marks
            .partition_point(|existing| (existing.start, existing.id.raw()) <= (start, id.raw()));
        self.marks.insert(insert_idx, mark);
        if styled {
            self.sync_mark_highlights();
        }
        id
    }

    /// Remove the extmark with `id`. Returns `false` when no such mark exists.
    pub fn remove_mark(&mut self, id: ExtmarkId) -> bool {
        let Some(pos) = self.marks.iter().position(|mark| mark.id == id) else {
            return false;
        };
        let was_styled = self.marks.remove(pos).style_id.is_some();
        if was_styled {
            self.sync_mark_highlights();
        }
        true
    }

    /// Remove every extmark from this buffer. The next mark ID does not reset.
    pub fn clear_marks(&mut self) {
        if self.marks.is_empty() && !self.owns_mark_highlights {
            return;
        }
        self.marks.clear();
        self.sync_mark_highlights();
    }

    /// Whether this edit buffer currently owns any extmarks.
    #[must_use]
    pub const fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    /// Look up an extmark by ID.
    #[must_use]
    pub fn mark(&self, id: ExtmarkId) -> Option<&EditExtmark> {
        self.marks.iter().find(|mark| mark.id == id)
    }

    /// Every extmark on this buffer, in `(start, id)` order.
    #[must_use]
    pub fn marks(&self) -> &[EditExtmark] {
        &self.marks
    }

    /// Every virtual (atomic) extmark on this buffer, in `(start, id)` order.
    #[must_use]
    pub fn virtual_marks(&self) -> Vec<&EditExtmark> {
        self.marks.iter().filter(|mark| mark.is_virtual).collect()
    }

    /// Every extmark covering `offset` (`start <= offset < end`), in `(start, id)` order.
    #[must_use]
    pub fn marks_at_offset(&self, offset: usize) -> Vec<&EditExtmark> {
        self.marks
            .iter()
            .filter(|mark| mark.start <= offset && offset < mark.end)
            .collect()
    }

    /// Every extmark with `type_id`, in `(start, id)` order.
    #[must_use]
    pub fn marks_for_type_id(&self, type_id: u32) -> Vec<&EditExtmark> {
        self.marks
            .iter()
            .filter(|mark| mark.type_id == type_id)
            .collect()
    }

    /// Range highlights produced by styled extmarks on this buffer, one
    /// [`Highlight`] per styled mark with a non-empty clamped range, in
    /// `(start, id)` order (GH #80 / upstream PR #2094).
    #[must_use]
    pub fn get_highlights(&self) -> Vec<Highlight> {
        if self.marks.is_empty() {
            return Vec::new();
        }
        let total = self.buffer.len_chars();
        let mut highlights = Vec::new();
        for mark in &self.marks {
            let Some(style_id) = mark.style_id else {
                continue;
            };
            let start = mark.start.min(total);
            let end = mark.end.min(total);
            if start < end {
                highlights.push(
                    Highlight::new(start, end, style_id)
                        .with_priority(mark.priority)
                        .with_ref(MARK_HIGHLIGHT_REF),
                );
            }
        }
        highlights
    }

    /// Move or remove marks as if `length` characters were deleted at `offset`
    /// without changing the underlying text.
    pub(crate) fn adjust_marks_after_deletion(&mut self, offset: usize, length: usize) {
        if self.marks.is_empty() || length == 0 {
            return;
        }
        extmark_adjust::adjust_after_deletion(&mut self.marks, offset, length);
        self.sort_marks();
        self.sync_mark_highlights();
    }

    /// Move or drop marks after `length` characters were inserted at `offset`.
    pub(super) fn adjust_marks_after_insert(&mut self, offset: usize, length: usize) {
        if self.marks.is_empty() || length == 0 {
            return;
        }
        extmark_adjust::adjust_after_insert(&mut self.marks, offset, length);
        self.sort_marks();
        self.sync_mark_highlights();
    }

    pub(super) fn sort_marks(&mut self) {
        self.marks.sort_by_key(|mark| (mark.start, mark.id.raw()));
    }

    /// Whether any owned extmark is virtual (atomic).
    pub(crate) fn has_virtual_marks(&self) -> bool {
        self.marks.iter().any(|mark| mark.is_virtual)
    }

    /// Synchronize styled extmarks into the underlying [`TextBuffer`]'s
    /// line highlights using [`MARK_HIGHLIGHT_REF`]. Plain buffers with no
    /// styled marks skip all work so plain edits never bump the buffer
    /// revision (upstream PR #2111).
    pub(super) fn sync_mark_highlights(&mut self) {
        let styled = self.marks.iter().any(|mark| mark.style_id.is_some());
        if !styled && !self.owns_mark_highlights {
            return;
        }
        self.owns_mark_highlights = styled;
        let buffer = self.buffer.buffer_mut();
        buffer.remove_highlights_by_ref(MARK_HIGHLIGHT_REF);
        if !styled {
            return;
        }
        let total = buffer.len_chars();
        for mark in &self.marks {
            let Some(style_id) = mark.style_id else {
                continue;
            };
            let (start, end) = (mark.start.min(total), mark.end.min(total));
            if start >= end {
                continue;
            }
            let first = buffer.rope().char_to_line(start);
            let last = buffer.rope().char_to_line(end - 1);
            for line in first..=last {
                let line_start = buffer.rope().line_to_char(line);
                let content_end = line_start + line_content_len(buffer.line(line));
                let col_start = start.max(line_start) - line_start;
                let col_end = end.min(content_end).saturating_sub(line_start);
                if col_start < col_end {
                    buffer.add_highlight_with_style_id(
                        line,
                        col_start,
                        col_end,
                        style_id,
                        mark.priority,
                        Some(MARK_HIGHLIGHT_REF),
                    );
                }
            }
        }
    }

    /// First virtual (atomic) mark in `(start, id)` order covering `offset`
    /// (`start <= offset < end`).
    pub(crate) fn find_virtual_mark_containing(&self, offset: usize) -> Option<VirtualMarkSpan> {
        self.marks
            .iter()
            .filter(|mark| mark.is_virtual)
            .find(|mark| offset >= mark.start && offset < mark.end)
            .map(|mark| (mark.id, mark.start, mark.end))
    }

    /// First virtual mark ending at `offset` whose preceding character is
    /// inside it.
    pub(crate) fn virtual_mark_ending_at(&self, offset: usize) -> Option<VirtualMarkSpan> {
        self.find_virtual_mark_containing(offset.checked_sub(1)?)
            .filter(|&(_, _, end)| end == offset)
    }

    /// First virtual mark starting at `offset`.
    pub(crate) fn virtual_mark_starting_at(&self, offset: usize) -> Option<VirtualMarkSpan> {
        self.find_virtual_mark_containing(offset)
            .filter(|&(_, start, _)| start == offset)
    }

    /// First offset from `offset` toward `direction` (`> 0` for end, `<= 0`
    /// for start) that no virtual mark strictly contains (`start < offset < end`).
    pub(crate) fn outside_virtual_marks(&self, mut offset: usize, direction: i32) -> usize {
        loop {
            let mut moved = false;
            for mark in self.marks.iter().filter(|mark| mark.is_virtual) {
                if mark.start < offset && offset < mark.end {
                    offset = if direction > 0 { mark.end } else { mark.start };
                    moved = true;
                }
            }
            if !moved {
                return offset;
            }
        }
    }

    /// Snap a cursor that sits strictly inside one or more (possibly
    /// overlapping) virtual extmarks to the outer boundary of those marks
    /// (`OT_EDIT_KEEP_OUTSIDE`, upstream PRs #2064, #2113).
    ///
    /// - `direction > 0`: move to the outer end.
    /// - `direction < 0`: move to the outer start.
    /// - `direction == 0`: move to the nearer outer edge (tie goes to end).
    pub fn keep_cursor_outside(&mut self, direction: i32) {
        let before = self.cursor;
        self.keep_cursor_outside_silent(direction);
        self.cursor_moved_from(before);
    }

    pub(super) fn keep_cursor_outside_silent(&mut self, direction: i32) {
        if !self.has_virtual_marks() {
            return;
        }
        let offset = self.cursor.offset;
        let start = self.outside_virtual_marks(offset, -1);
        if start == offset {
            return;
        }
        let end = self.outside_virtual_marks(offset, 1);
        let to_end = if direction == 0 {
            end.saturating_sub(offset) <= offset.saturating_sub(start)
        } else {
            direction > 0
        };
        let target = if to_end { end } else { start };
        self.set_cursor_by_offset_silent(target);
    }

    /// Step to the character before `start`, skipping any adjacent earlier
    /// virtual mark that the stepped-to offset lands inside (upstream PR #2050).
    pub(super) fn move_before_virtual_mark_silent(&mut self, mut start: usize) {
        loop {
            self.cursor.offset = start.min(self.buffer.len_chars());
            self.update_cursor_position();
            self.move_left_offset_only();
            let landed = self.cursor.offset;
            if let Some((_, mark_start, _)) = self
                .find_virtual_mark_containing(landed)
                .filter(|&(_, mark_start, _)| mark_start < start)
            {
                start = mark_start;
            } else {
                return;
            }
        }
    }

    /// Move a cursor that a vertical move placed inside a virtual mark out to
    /// its nearer edge, never back to or before `from`, without emitting a
    /// cursor-change callback.
    pub(super) fn leave_virtual_mark_silent(&mut self, from: Option<usize>) {
        if !self.has_virtual_marks() {
            return;
        }
        let landed = self.cursor.offset;
        let Some((_, start, end)) = self.find_virtual_mark_containing(landed) else {
            return;
        };
        if landed - start < end - landed {
            self.move_before_virtual_mark_silent(start);
            if from.is_none_or(|origin| self.cursor.offset > origin) {
                return;
            }
        }
        let target = self.outside_virtual_marks(end, 1);
        self.set_cursor_by_offset_silent(target);
    }

    /// Move the cursor to `offset` as a vertical step, leaving any virtual mark
    /// it lands inside via its nearer edge and emitting `on_cursor_change` at
    /// most once.
    pub(crate) fn set_cursor_vertical_offset(&mut self, offset: usize, from: Option<usize>) {
        let before = self.cursor;
        self.set_cursor_by_offset_silent(offset);
        if self.has_virtual_marks() {
            self.leave_virtual_mark_silent(from);
        }
        self.cursor_moved_from(before);
    }

    /// Set the cursor by character offset applying explicit atomic-mark
    /// `flags` (GH #80 / upstream PR #2113).
    pub fn set_cursor_by_offset_with_flags(&mut self, offset: usize, flags: EditCursorFlags) {
        let before = self.cursor;
        let clamped = offset.min(self.buffer.len_chars());
        if flags.is_empty() || !self.has_virtual_marks() {
            self.set_cursor_by_offset_silent(clamped);
            self.cursor_moved_from(before);
            return;
        }
        if flags.contains(EditCursorFlags::CURSOR_OFFSET_ATOMIC) {
            let current = self.cursor.offset;
            if clamped > current {
                if let Some(end) = self
                    .marks
                    .iter()
                    .filter(|mark| mark.is_virtual)
                    .find(|mark| {
                        current <= mark.start && clamped >= mark.start && clamped < mark.end
                    })
                    .map(|mark| mark.end)
                {
                    let target = self.outside_virtual_marks(end, 1);
                    self.set_cursor_by_offset_silent(target);
                    self.cursor_moved_from(before);
                    return;
                }
            } else if clamped < current
                && let Some(start) = self
                    .marks
                    .iter()
                    .filter(|mark| mark.is_virtual)
                    .find(|mark| current >= mark.end && clamped < mark.end && clamped >= mark.start)
                    .map(|mark| mark.start)
            {
                self.move_before_virtual_mark_silent(start);
                self.cursor_moved_from(before);
                return;
            }
        }
        self.set_cursor_by_offset_silent(clamped);
        if flags.contains(EditCursorFlags::KEEP_OUTSIDE) {
            self.keep_cursor_outside_silent(0);
        }
        self.cursor_moved_from(before);
    }

    /// Move the cursor one grapheme left applying explicit atomic-mark `flags`
    /// (GH #80 / upstream PR #2113).
    pub fn move_left_with_flags(&mut self, flags: EditCursorFlags) {
        let before = self.cursor;
        if !flags.contains(EditCursorFlags::ATOMIC)
            || !self.has_virtual_marks()
            || self.cursor.offset == 0
        {
            self.move_left_offset_only();
            if flags.contains(EditCursorFlags::KEEP_OUTSIDE) {
                self.keep_cursor_outside_silent(-1);
            }
            self.cursor_moved_from(before);
            return;
        }
        let current = self.cursor.offset;
        let skip = self
            .find_virtual_mark_containing(current - 1)
            .filter(|&(_, _, end)| current >= end);
        if let Some((_, start, _)) = skip {
            self.move_before_virtual_mark_silent(start);
        } else {
            self.move_left_offset_only();
            if flags.contains(EditCursorFlags::KEEP_OUTSIDE) {
                self.keep_cursor_outside_silent(-1);
            }
        }
        self.cursor_moved_from(before);
    }

    /// Move the cursor one grapheme right applying explicit atomic-mark `flags`
    /// (GH #80 / upstream PR #2113).
    pub fn move_right_with_flags(&mut self, flags: EditCursorFlags) {
        let before = self.cursor;
        let current = self.cursor.offset;
        let total = self.buffer.len_chars();
        if !flags.contains(EditCursorFlags::ATOMIC) || !self.has_virtual_marks() || current >= total
        {
            self.move_right_offset_only();
            if flags.contains(EditCursorFlags::KEEP_OUTSIDE) {
                self.keep_cursor_outside_silent(1);
            }
            self.cursor_moved_from(before);
            return;
        }
        let from = current + self.line_start_prefix_len(current);
        let target = self.grapheme_range_at(from).1;
        // Check a virtual mark starting at `current` before looking at `target` so
        // Right from a 1-cell atomic mark touching the next chip steps over only the
        // first chip (upstream PR #2238).
        let skip = self.virtual_mark_starting_at(current).or_else(|| {
            self.find_virtual_mark_containing(target)
                .filter(|&(_, start, _)| current <= start)
        });
        if let Some((_, _, end)) = skip {
            let outer = self.outside_virtual_marks(end, 1);
            self.set_cursor_by_offset_silent(outer);
        } else {
            self.move_right_offset_only();
            if flags.contains(EditCursorFlags::KEEP_OUTSIDE) {
                self.keep_cursor_outside_silent(1);
            }
        }
        self.cursor_moved_from(before);
    }
}

/// Chars on a line, its line break left out.
fn line_content_len(line: Option<String>) -> usize {
    line.as_deref().map_or(0, |text| {
        text.trim_end_matches('\n')
            .trim_end_matches('\r')
            .chars()
            .count()
    })
}

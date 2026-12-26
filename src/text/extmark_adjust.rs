//! Rules that move offset-based extmarks after an edit.
//!
//! Counterpart of the upstream `adjustExtmarksAfterInsertion`
//! (`lib/extmarks.ts`). The rules are plain functions over a mark list so
//! the controller and its tests share one definition.

use super::extmark_control::EditExtmark;

/// Move or drop every mark in `marks` after `length` chars were inserted at
/// `offset`.
///
/// Upstream rule (PRs #2094, #2104), in this order:
///
/// - A mark that starts at or after `offset` moves right by `length`, so an
///   insert at a mark's start pushes the whole mark.
/// - Else a mark that ends after `offset` has an insert strictly inside it:
///   - A virtual (atomic) mark is dropped because the edit changed part of it.
///   - A non-virtual mark grows by `length` at its end.
/// - Any other mark (including one ending at `offset`) stays.
pub(super) fn adjust_after_insert(marks: &mut Vec<EditExtmark>, offset: usize, length: usize) {
    marks.retain_mut(|mark| {
        if mark.start >= offset {
            mark.start = mark.start.saturating_add(length);
            mark.end = mark.end.saturating_add(length);
        } else if mark.end > offset {
            if mark.is_virtual {
                return false;
            }
            mark.end = mark.end.saturating_add(length);
        }
        true
    });
}

/// Move or remove every mark in `marks` after `length` chars were deleted
/// at `offset`.
///
/// Upstream rule (`adjustExtmarksAfterDeletion` + PR #2104). With
/// `offset + length` as the end of the deleted range, the first rule that
/// matches wins:
///
/// 1. A mark that ends at or before `offset` stays.
/// 2. A mark that starts at or after the range end moves left by `length`.
/// 3. Any virtual (atomic) mark that overlaps the deleted range (partially or
///    completely) is removed.
/// 4. A non-virtual mark inside the range is removed.
/// 5. A non-virtual mark that starts before `offset` and ends after the range
///    end shrinks by `length` at its end.
/// 6. A non-virtual mark that starts before `offset` and ends inside the range
///    now ends at `offset`.
/// 7. A non-virtual mark that starts inside the range and ends after it now
///    starts at `offset`, and its end moves left by `length`.
///
/// Offsets stop at 0.
pub(super) fn adjust_after_deletion(marks: &mut Vec<EditExtmark>, offset: usize, length: usize) {
    let range_end = offset.saturating_add(length);
    marks.retain_mut(|mark| {
        if mark.end <= offset {
            return true;
        }
        if mark.start >= range_end {
            mark.start = mark.start.saturating_sub(length);
            mark.end = mark.end.saturating_sub(length);
        } else if mark.is_virtual || (mark.start >= offset && mark.end <= range_end) {
            return false;
        } else if mark.start < offset && mark.end > range_end {
            mark.end = mark.end.saturating_sub(length);
        } else if mark.start < offset {
            // Rule 1 did not match, so the end is inside the range.
            mark.end = offset;
        } else {
            // Here `offset <= start < range_end < end`.
            mark.start = offset;
            mark.end = mark.end.saturating_sub(length);
        }
        true
    });
}

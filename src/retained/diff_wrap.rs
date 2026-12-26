//! Row alignment for a split diff whose sides wrap.
//!
//! When a line wraps to three rows on the left and one on the right, the right
//! side needs two padding rows after it, or every later pair drifts apart.
//! This module counts the rows each logical line takes on each side and pads
//! the shorter side, following the alignment pass in `src/renderables/Diff.ts`
//! of `anomalyco/opentui`.
//!
//! The counts come from the code view's own wrap layout, the one it draws
//! with, so the padding matches the rows on screen.

use crate::retained::code::CodeRenderable;
use crate::retained::diff::DiffRow;
use crate::text::WrapMode;

/// The two pane widths of a split diff `box_width` cells wide, or `None` when
/// no alignment pass applies: the lines do not wrap, or the width is unknown
/// or zero.
///
/// The split matches the one the diff draws with: the left pane takes the odd
/// column.
pub fn pane_widths(mode: WrapMode, box_width: Option<u32>) -> Option<(u32, u32)> {
    let width = box_width.filter(|width| *width > 0)?;
    if mode == WrapMode::None {
        return None;
    }
    let left = width.div_ceil(2);
    Some((left, width - left))
}

/// How many visual rows each of the first `line_count` logical lines of
/// `side` takes when the side is `pane_width` cells wide, gutter included.
///
/// A line with no visual row, such as a concealed one, counts 0.
pub fn visual_row_counts(side: &CodeRenderable, pane_width: u32, line_count: usize) -> Vec<usize> {
    let info = side.view().line_column_info_at(pane_width);
    let mut counts = vec![0; line_count];
    for source in info.line_sources {
        if let Some(count) = counts.get_mut(source) {
            *count += 1;
        }
    }
    counts
}

/// Pad two split sides so that logical row `i` starts on the same visual row
/// on both sides.
///
/// `left_counts[i]` and `right_counts[i]` are the visual rows logical row `i`
/// takes on each side; a missing index counts 0. Before each pair, the side
/// that is behind gets padding rows until both sides are level, and once all
/// pairs are placed the shorter side is padded to the same height. Each row
/// keeps its own `hunk_start` flag.
pub fn align_wrapped_rows(
    left: &[DiffRow],
    right: &[DiffRow],
    left_counts: &[usize],
    right_counts: &[usize],
) -> (Vec<DiffRow>, Vec<DiffRow>) {
    let rows = left.len().max(right.len());
    let mut aligned_left = Vec::with_capacity(rows);
    let mut aligned_right = Vec::with_capacity(rows);
    let mut left_pos = 0_usize;
    let mut right_pos = 0_usize;

    for index in 0..rows {
        level(&mut aligned_left, &mut left_pos, right_pos);
        level(&mut aligned_right, &mut right_pos, left_pos);
        if let Some(row) = left.get(index) {
            aligned_left.push(row.clone());
        }
        if let Some(row) = right.get(index) {
            aligned_right.push(row.clone());
        }
        left_pos += left_counts.get(index).copied().unwrap_or(0);
        right_pos += right_counts.get(index).copied().unwrap_or(0);
    }
    level(&mut aligned_left, &mut left_pos, right_pos);
    level(&mut aligned_right, &mut right_pos, left_pos);

    (aligned_left, aligned_right)
}

/// The visual row each hunk starts at, given the logical row each starts at
/// and the logical row behind each visual row of the left side.
///
/// Each hunk moves to the first visual row whose source is at least its start
/// line, so a concealed start line moves to the next drawn row. A start past
/// the last source, or any start when `sources` is empty, keeps its logical
/// index. This follows `computeHunkRowOffsets` in `src/renderables/Diff.ts`
/// of `anomalyco/opentui`.
pub fn hunk_visual_offsets(hunk_starts: &[u32], sources: &[usize]) -> Vec<u32> {
    if sources.is_empty() {
        return hunk_starts.to_vec();
    }
    let mut visual_row = 0_usize;
    hunk_starts
        .iter()
        .map(|&start| {
            let start_line = usize::try_from(start).unwrap_or(usize::MAX);
            while sources
                .get(visual_row)
                .is_some_and(|&source| source < start_line)
            {
                visual_row += 1;
            }
            if visual_row < sources.len() {
                u32::try_from(visual_row).unwrap_or(start)
            } else {
                start
            }
        })
        .collect()
}

/// The height both split sides reach once [`align_wrapped_rows`] has padded
/// them: the visual rows of `rows` logical rows whose counts per side are
/// `left_counts` and `right_counts`. A missing index counts 0. No rows are
/// built.
pub fn leveled_row_count(left_counts: &[usize], right_counts: &[usize], rows: usize) -> usize {
    let mut left_pos = 0_usize;
    let mut right_pos = 0_usize;
    for index in 0..rows {
        let level = left_pos.max(right_pos);
        left_pos = level + left_counts.get(index).copied().unwrap_or(0);
        right_pos = level + right_counts.get(index).copied().unwrap_or(0);
    }
    left_pos.max(right_pos)
}

/// Push padding rows onto `rows` until its visual position `pos` reaches
/// `target`. Does nothing when `pos` is already at or past `target`.
fn level(rows: &mut Vec<DiffRow>, pos: &mut usize, target: usize) {
    let pad = target.saturating_sub(*pos);
    rows.extend(std::iter::repeat_with(DiffRow::padding).take(pad));
    *pos += pad;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retained::code::CodeOptions;
    use crate::text::DiffMark;

    fn row(content: &str, number: usize) -> DiffRow {
        DiffRow {
            content: content.to_owned(),
            line_number: Some(number),
            mark: Some(DiffMark::Added),
            hunk_start: number == 1,
        }
    }

    fn contents(rows: &[DiffRow]) -> Vec<&str> {
        rows.iter().map(|row| row.content.as_str()).collect()
    }

    #[test]
    fn a_taller_line_pads_the_other_side_before_the_next_pair()
    -> Result<(), Box<dyn std::error::Error>> {
        let left = [row("L0", 1), row("L1", 2), row("L2", 3)];
        let right = [row("R0", 1), row("R1", 2), row("R2", 3)];

        let (left, right) = align_wrapped_rows(&left, &right, &[3, 1, 1], &[1, 2, 1]);

        assert_eq!(contents(&left), ["L0", "L1", "", "L2"]);
        assert_eq!(contents(&right), ["R0", "", "", "R1", "R2"]);
        let padding: Vec<&DiffRow> = left
            .iter()
            .chain(right.iter())
            .filter(|row| row.content.is_empty())
            .collect();
        assert_eq!(padding.len(), 3);
        assert!(
            padding
                .iter()
                .all(|row| row.line_number.is_none() && row.mark.is_none() && !row.hunk_start)
        );
        let first = left.first().ok_or("left side is empty")?;
        assert!(first.hunk_start);
        Ok(())
    }

    #[test]
    fn equal_counts_add_no_rows() -> Result<(), Box<dyn std::error::Error>> {
        let left = [row("L0", 1), row("L1", 2)];
        let right = [row("R0", 1), row("R1", 2)];

        let (aligned_left, aligned_right) = align_wrapped_rows(&left, &right, &[2, 1], &[2, 1]);

        assert_eq!(aligned_left.as_slice(), &left[..]);
        assert_eq!(aligned_right.as_slice(), &right[..]);
        let last = aligned_left.last().ok_or("aligned left side is empty")?;
        assert_eq!(last.content, "L1");
        Ok(())
    }

    #[test]
    fn a_taller_last_line_pads_the_end_of_the_other_side() -> Result<(), Box<dyn std::error::Error>>
    {
        let left = [row("L0", 1), row("L1", 2)];
        let right = [row("R0", 1), row("R1", 2)];

        let (left, right) = align_wrapped_rows(&left, &right, &[1, 1], &[1, 3]);

        assert_eq!(contents(&left), ["L0", "L1", "", ""]);
        assert_eq!(contents(&right), ["R0", "R1"]);
        let tail = left.get(2..).ok_or("left side has no padding rows")?;
        assert!(
            tail.iter()
                .all(|row| row.line_number.is_none() && row.mark.is_none())
        );
        Ok(())
    }

    #[test]
    fn hunks_move_to_the_first_visual_row_of_their_start_line()
    -> Result<(), Box<dyn std::error::Error>> {
        // Line 0 wraps to three rows; lines 1 to 3 take one row each.
        let sources = [0, 0, 0, 1, 2, 3];

        let offsets = hunk_visual_offsets(&[0, 2], &sources);

        let second = offsets.get(1).copied().ok_or("no second offset")?;
        assert_eq!(second, 4, "{offsets:?}");
        assert_eq!(offsets.len(), 2);
        assert_eq!(hunk_visual_offsets(&[1], &sources), [3]);
        assert_eq!(hunk_visual_offsets(&[], &sources), Vec::<u32>::new());
        Ok(())
    }

    #[test]
    fn a_concealed_start_line_moves_to_the_next_drawn_row() -> Result<(), Box<dyn std::error::Error>>
    {
        // Line 1 is concealed, so no visual row has it as its source.
        let sources = [0, 0, 2, 3];

        let offsets = hunk_visual_offsets(&[1, 3], &sources);

        let first = offsets.first().copied().ok_or("no first offset")?;
        assert_eq!(first, 2, "{offsets:?}");
        assert_ne!(offsets, [1, 3]);
        assert_eq!(offsets, [2, 3]);
        Ok(())
    }

    #[test]
    fn without_sources_or_past_the_end_the_logical_index_is_kept()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(hunk_visual_offsets(&[0, 2], &[]), [0, 2]);
        // Start line 7 is past the last source; line 1 still moves.
        let mixed = hunk_visual_offsets(&[1, 7], &[0, 0, 1]);
        let past_end = mixed.get(1).copied().ok_or("no second offset")?;
        assert_eq!(past_end, 7, "{mixed:?}");
        assert_eq!(mixed.first().copied(), Some(2), "{mixed:?}");
        assert_eq!(hunk_visual_offsets(&[9], &[0, 1]), [9]);
        Ok(())
    }

    #[test]
    fn the_leveled_count_is_the_height_of_the_aligned_sides()
    -> Result<(), Box<dyn std::error::Error>> {
        let left = [row("L0", 1), row("L1", 2), row("L2", 3)];
        let right = [row("R0", 1), row("R1", 2), row("R2", 3)];
        let (left_counts, right_counts) = ([3, 1, 1], [1, 2, 1]);

        let count = leveled_row_count(&left_counts, &right_counts, 3);
        let (aligned_left, _) = align_wrapped_rows(&left, &right, &left_counts, &right_counts);

        // Row 0 ends at 3, row 1 at 5 (the right side's two rows), row 2 at 6.
        assert_eq!(count, 6);
        // The aligned left side has one padding row; L0 takes three visual
        // rows and every other row one.
        let padding = aligned_left.get(2).ok_or("aligned left side is short")?;
        assert!(padding.line_number.is_none());
        assert_eq!(count, aligned_left.len() + 2);
        assert_eq!(leveled_row_count(&[1, 1], &[1, 3], 2), 4);
        assert_eq!(leveled_row_count(&[2], &[1, 1], 2), 3);
        Ok(())
    }

    #[test]
    fn a_missing_count_counts_zero() -> Result<(), Box<dyn std::error::Error>> {
        let left = [row("L0", 1), row("L1", 2)];
        let right = [row("R0", 1), row("R1", 2)];

        let (left, right) = align_wrapped_rows(&left, &right, &[2], &[1, 1]);

        assert_eq!(contents(&left), ["L0", "L1", ""]);
        assert_eq!(contents(&right), ["R0", "", "R1"]);
        let pad = right.get(1).ok_or("right side has no second row")?;
        assert!(pad.line_number.is_none());
        Ok(())
    }

    #[test]
    fn the_left_pane_takes_the_odd_column_and_no_wrap_has_no_panes()
    -> Result<(), Box<dyn std::error::Error>> {
        let (left, right) =
            pane_widths(WrapMode::Word, Some(41)).ok_or("a wrapped 41-cell box has panes")?;

        assert_eq!((left, right), (21, 20));
        assert_eq!(pane_widths(WrapMode::Char, Some(40)), Some((20, 20)));
        assert_eq!(pane_widths(WrapMode::None, Some(40)), None);
        assert_eq!(pane_widths(WrapMode::Word, Some(0)), None);
        assert_eq!(pane_widths(WrapMode::Word, None), None);
        Ok(())
    }

    #[test]
    fn each_line_counts_the_rows_it_wraps_to() -> Result<(), Box<dyn std::error::Error>> {
        let mut side = CodeRenderable::new(
            "side",
            CodeOptions {
                show_line_numbers: false,
                ..CodeOptions::default()
            },
        );
        side.set_wrap_mode(WrapMode::Word);
        side.set_content("aaaaaaaaaa bbbbbbbbbb cccccccccc\nshort");

        // Asked for three lines of a two-line side: the missing third counts 0.
        let narrow = visual_row_counts(&side, 15, 3);
        let wide = visual_row_counts(&side, 200, 3);

        let first = narrow.first().copied().ok_or("no count for line 0")?;
        assert_eq!(first, 3, "{narrow:?}");
        assert_eq!(narrow, [3, 1, 0]);
        assert_eq!(wide, [1, 1, 0]);
        Ok(())
    }
}

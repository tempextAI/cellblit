use super::{
    Alignment, Cell, CellWord, MarkdownRenderer, OptimizedBuffer, TableCapture, TableLook,
    TextTableColumnFitter, TextTableColumnWidthMode, allocate_balanced_column_widths,
    allocate_proportional_column_widths_above_floors, clip_prefix, clip_with_ellipsis,
    expand_column_widths,
};
impl MarkdownRenderer {
    /// Choose a width for each column that fits `available` columns of screen,
    /// of which `separators` are taken by the column separators and the blank
    /// columns beside them.
    ///
    /// Columns start at the width their content wants. A table too wide for
    /// the space shrinks through the table column allocator in
    /// [`crate::text::table_width`], the one
    /// [`TextTableRenderable`](crate::retained::TextTableRenderable) uses: each
    /// column keeps space in proportion to the square root of its width above
    /// its floor. The floor is the longest single word in the column, so that
    /// wrapping never has to split a word (a long URL keeps its own column
    /// width when the terminal is wide enough to grant it). When even the
    /// floors do not fit, the result is that of 0.15.0-rc.1: every column
    /// starts at its floor, and the widest columns are cut first until the
    /// table fits. Upstream's balanced fitter, which `TextTableRenderable`
    /// uses, would also cut narrower columns.
    ///
    /// Two table options change this. A `width_mode` of `Full` grows a table
    /// narrower than its space by upstream's rule: equal shares of the extra
    /// cells, the remainder to the first columns. A `column_fitter` of
    /// `Balanced` shrinks a table that is too wide by upstream's balanced
    /// rule, from the content widths with a floor of one cell, without the
    /// word floors. `Content` and `Proportional` are the rule above, so unset
    /// options and those two values give the same widths.
    pub(super) fn column_widths(
        table: &TableCapture,
        columns: usize,
        available: u32,
        separators: u32,
        look: TableLook,
    ) -> Vec<u32> {
        let mut natural = vec![1u32; columns];
        let mut floors = vec![1u32; columns];
        for row in &table.rows {
            for (col, cell) in row.iter().enumerate() {
                let separators = u32::try_from(cell.len().saturating_sub(1)).unwrap_or(u32::MAX);
                let joined = cell
                    .iter()
                    .fold(0u32, |total, word| total.saturating_add(word.width))
                    .saturating_add(separators);
                natural[col] = natural[col].max(joined);
                let longest = cell.iter().map(|word| word.width).max().unwrap_or(1);
                floors[col] = floors[col].max(longest);
            }
        }

        let columns = u32::try_from(columns).unwrap_or(u32::MAX);
        let budget = available.saturating_sub(separators).max(columns);
        let natural_total = natural
            .iter()
            .fold(0u64, |sum, width| sum.saturating_add(u64::from(*width)));
        if natural_total < u64::from(budget)
            && look.width_mode == Some(TextTableColumnWidthMode::Full)
        {
            return expand_column_widths(&natural, budget);
        }
        if natural_total > u64::from(budget)
            && look.column_fitter == Some(TextTableColumnFitter::Balanced)
        {
            return allocate_balanced_column_widths(&natural, budget, 1);
        }
        let floor_total = floors
            .iter()
            .fold(0u64, |sum, floor| sum.saturating_add(u64::from(*floor)));
        if floor_total <= u64::from(budget) {
            return allocate_proportional_column_widths_above_floors(&natural, budget, &floors);
        }
        // The words cannot all stay whole. Keep the 0.15.0-rc.1 result: shrink
        // to the floors, then squeeze the widest columns further.
        let mut widths = natural;
        Self::shrink_to_budget(&mut widths, |col| floors[col], budget);
        Self::shrink_to_budget(&mut widths, |_| 1, budget);
        widths
    }

    /// Shrink the widest columns until the total fits the budget, never taking
    /// a column below the floor `floors` reports for it.
    ///
    /// Takes the floor as a function rather than a slice so a uniform floor
    /// (see the second call above) needs no per-call `Vec` allocation.
    pub(super) fn shrink_to_budget(widths: &mut [u32], floors: impl Fn(usize) -> u32, budget: u32) {
        let total = widths
            .iter()
            .fold(0u128, |sum, width| sum.saturating_add(u128::from(*width)));
        if total <= u128::from(budget) {
            return;
        }

        let floor_total = widths
            .iter()
            .enumerate()
            .fold(0u128, |sum, (index, width)| {
                sum.saturating_add(u128::from(floors(index).min(*width)))
            });
        let target = u128::from(budget).max(floor_total);
        let mut low = 0u32;
        let mut high = widths.iter().copied().max().unwrap_or(0);
        while low < high {
            let distance = high - low;
            let level = low + distance / 2 + distance % 2;
            let at_level = widths
                .iter()
                .enumerate()
                .fold(0u128, |sum, (index, width)| {
                    let floor = floors(index).min(*width);
                    sum.saturating_add(u128::from((*width).min(level).max(floor)))
                });
            if at_level <= target {
                low = level;
            } else {
                high = level - 1;
            }
        }

        let level = low;
        let mut candidates = Vec::new();
        let mut reduced_total = 0u128;
        for (index, width) in widths.iter_mut().enumerate() {
            let original = *width;
            let floor = floors(index).min(original);
            *width = original.min(level).max(floor);
            reduced_total = reduced_total.saturating_add(u128::from(*width));
            if floor <= level && original > level {
                candidates.push(index);
            }
        }

        // The old loop decremented the last equal-width column first. Starting
        // from the lower water level, restoring columns left to right produces
        // the same final tie ordering.
        let mut remainder = target.saturating_sub(reduced_total);
        for index in candidates {
            if remainder == 0 {
                break;
            }
            widths[index] = widths[index].saturating_add(1);
            remainder -= 1;
        }
    }

    /// Split a cell's words into lines of at most `width` columns.
    ///
    /// Returns half-open ranges into `words`. A word wider than the column
    /// gets a line to itself rather than being split.
    pub(super) fn wrap_cell(words: &[CellWord], width: u32) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        if words.is_empty() {
            return lines;
        }
        let mut start = 0usize;
        let mut used = 0u32;
        for (index, word) in words.iter().enumerate() {
            if index == start {
                used = word.width;
            } else if used.saturating_add(1).saturating_add(word.width) <= width {
                used = used.saturating_add(1).saturating_add(word.width);
            } else {
                lines.push((start, index));
                start = index;
                used = word.width;
            }
        }
        lines.push((start, words.len()));
        lines
    }

    /// Paint one wrapped line of a cell, honouring the column's alignment.
    pub(super) fn draw_cell_line(
        buffer: &mut OptimizedBuffer,
        x0: u32,
        y: u32,
        width: u32,
        words: &[CellWord],
        align: Alignment,
    ) {
        if words.is_empty() || width == 0 {
            return;
        }
        let separators = u32::try_from(words.len().saturating_sub(1)).unwrap_or(u32::MAX);
        let content = words
            .iter()
            .fold(0u32, |total, word| total.saturating_add(word.width))
            .saturating_add(separators);
        let slack = width.saturating_sub(content);
        let pad = match align {
            Alignment::Right => slack,
            Alignment::Center => slack / 2,
            Alignment::None | Alignment::Left => 0,
        };

        let end = x0.saturating_add(width);
        let mut x = x0.saturating_add(pad);
        for (index, word) in words.iter().enumerate() {
            if index > 0 {
                if x >= end {
                    return;
                }
                buffer.set_blended(x, y, Cell::new(' ', word.style));
                x = x.saturating_add(1);
            }
            if x >= end {
                return;
            }
            let room = end.saturating_sub(x);
            if word.width <= room {
                if !word.link_runs.is_empty() {
                    word.draw_runs(buffer, x, y, &word.text);
                } else if x < buffer.width() && y < buffer.height() {
                    buffer.draw_text(x, y, &word.text, word.style);
                }
                x = x.saturating_add(word.width);
            } else {
                // The word cannot fit even on a line of its own. Mark the loss
                // instead of hiding it. Words are split across rows only by
                // `break_long_words_in_tables`, before they reach this point.
                if !word.link_runs.is_empty() {
                    if room > 0 {
                        let kept = clip_prefix(&word.text, room);
                        let after = word.draw_runs(buffer, x, y, kept);
                        if after < buffer.width() && y < buffer.height() {
                            buffer.draw_text(after, y, "\u{2026}", word.style_at(kept.len()));
                        }
                    }
                } else if x < buffer.width() && y < buffer.height() {
                    buffer.draw_text(x, y, &clip_with_ellipsis(&word.text, room), word.style);
                }
                return;
            }
        }
    }
}

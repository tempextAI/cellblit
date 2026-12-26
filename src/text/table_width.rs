//! Table column widths: upstream OpenTUI's width modes, column fitters, and
//! width allocator.
//!
//! Port of upstream `renderables/text-table-width.ts` and the column-width
//! steps of `TextTableRenderable` (`renderables/TextTable.ts`,
//! anomalyco/opentui `da5507e1`; neither changes at `32d67005`). The
//! retained [`TextTableRenderable`](crate::retained::TextTableRenderable)
//! sizes its columns with [`resolve_column_widths`]. The Markdown renderer's
//! tables use the proportional allocator while the longest word of each
//! column fits, and otherwise keep the 0.15.0-rc.1 result. The module is
//! public so that other table drawers can size their columns with the same
//! rules.
//!
//! The steps follow upstream's JavaScript number rules. Whole-number sums use
//! `u64` and `i64`, so they never overflow. Upstream compares column
//! priorities with exact integer products, and so does this port, in `u128`.
//! The square-root weights and the water level are `f64` values, computed in
//! upstream's operation order, so each floor lands where upstream's lands.

use std::cmp::Ordering;

use crate::text::WrapMode;

/// How a table sizes its columns: upstream `TextTableColumnWidthMode`.
///
/// Upstream's string union `"content" | "full"`. The default is
/// [`Full`](Self::Full), upstream `TextTableRenderable`'s default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextTableColumnWidthMode {
    /// Upstream `"content"`: each column is as wide as its widest cell. A
    /// table wider than its space shrinks; a narrower table keeps its width.
    Content,
    /// Upstream `"full"`: like `Content`, and a table narrower than its space
    /// also grows to fill it. The extra cells go to the columns in equal
    /// shares, and the remainder to the first columns.
    #[default]
    Full,
}

/// How a table shrinks columns that do not fit: upstream
/// `TextTableColumnFitter`.
///
/// Upstream's string union `"proportional" | "balanced"`. The default is
/// [`Proportional`](Self::Proportional), upstream's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextTableColumnFitter {
    /// Upstream `"proportional"`: [`allocate_proportional_column_widths`].
    /// Each column keeps space in proportion to the square root of its extra
    /// width, so wide columns give up more cells than narrow ones.
    #[default]
    Proportional,
    /// Upstream `"balanced"`: [`allocate_balanced_column_widths`]. Columns
    /// narrower than an equal share keep their width where the space allows,
    /// and the wider columns share the rest of the shrink.
    Balanced,
}

/// Upstream `comparePriority`: compare `left_growth² / left_capacity` with
/// `right_growth² / right_capacity` by exact cross products.
///
/// Each product is below 2^96, so `u128` holds it exactly, as upstream's
/// `BigInt` fallback does.
fn compare_priority(
    left_growth: u64,
    left_capacity: u64,
    right_growth: u64,
    right_capacity: u64,
) -> Ordering {
    let left = u128::from(left_growth) * u128::from(left_growth) * u128::from(right_capacity);
    let right = u128::from(right_growth) * u128::from(right_growth) * u128::from(left_capacity);
    left.cmp(&right)
}

/// Convert a sum back to a column width. The sums here never exceed the
/// widest input plus the target, so saturation never happens in practice.
fn to_width(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Upstream `allocateProportionalColumnWidths`: shrink `widths` to fit
/// `target_width` cells, with no column narrower than `min_width`.
///
/// Every column first gets `min_width`, and a width below `min_width` is
/// raised to it. The cells left between that and `target_width` are shared
/// by water filling: a column's share grows with the square root of its
/// capacity, its width above `min_width`, and never exceeds that capacity.
/// The fractional cells are then settled one at a time by exact priority,
/// `growth² / capacity`, so the result sums to the space given. Equal
/// capacities share the space evenly, the remainder going to the first
/// columns.
///
/// The result is never wider than the raised `widths`. When the raised
/// widths already fit, they are returned unchanged. When `target_width` is
/// below `min_width` per column, every column gets `min_width`, and the sum
/// is then larger than `target_width`.
#[must_use]
pub fn allocate_proportional_column_widths(
    widths: &[u32],
    target_width: u32,
    min_width: u32,
) -> Vec<u32> {
    proportional_above_floors(widths, target_width, |_| min_width)
}

/// [`allocate_proportional_column_widths`] with a floor for each column in
/// place of one minimum width: `floors[i]` is the narrowest column `i` may
/// be, and a missing floor is 0.
///
/// With equal floors this is exactly upstream's allocator. The Markdown
/// renderer passes each column's longest word, so a word keeps its column
/// width whenever all the floors fit.
#[must_use]
pub(crate) fn allocate_proportional_column_widths_above_floors(
    widths: &[u32],
    target_width: u32,
    floors: &[u32],
) -> Vec<u32> {
    proportional_above_floors(widths, target_width, |index| {
        floors.get(index).copied().unwrap_or(0)
    })
}

/// The allocator behind both public forms; `floor(i)` is column `i`'s
/// floor.
fn proportional_above_floors(
    widths: &[u32],
    target_width: u32,
    floor: impl Fn(usize) -> u32,
) -> Vec<u32> {
    let count = widths.len();
    let floors: Vec<u64> = (0..count).map(|index| u64::from(floor(index))).collect();
    let base: Vec<u64> = widths
        .iter()
        .zip(&floors)
        .map(|(&width, &min)| u64::from(width).max(min))
        .collect();
    let floor_total: u64 = floors.iter().sum();
    let base_total: u64 = base.iter().sum();
    let capacity: Vec<u64> = base
        .iter()
        .zip(&floors)
        .map(|(&width, &min)| width - min)
        .collect();
    let capacity_total: u64 = capacity.iter().sum();
    let available = u64::from(target_width)
        .saturating_sub(floor_total)
        .min(base_total - floor_total);

    if available == 0 {
        return floors.into_iter().map(to_width).collect();
    }
    if available == capacity_total {
        return base.into_iter().map(to_width).collect();
    }

    // Each active column is (index, capacity, weight), sorted by weight.
    // `sort_by` is stable, as JavaScript's `Array.prototype.sort` is, so
    // equal weights keep their column order.
    let mut active: Vec<(usize, u64, f64)> = capacity
        .iter()
        .enumerate()
        .filter(|&(_, &width)| width > 0)
        .map(|(index, &width)| (index, width, (width as f64).sqrt()))
        .collect();
    active.sort_by(|left, right| left.2.total_cmp(&right.2));

    let first = capacity.first().copied().unwrap_or(0);
    if active.len() == count && capacity.iter().all(|&width| width == first) {
        let shared = available / count as u64;
        let remainder = available % count as u64;
        return (0u64..)
            .zip(&floors)
            .map(|(index, &min)| to_width(min + shared + u64::from(index < remainder)))
            .collect();
    }

    let mut growth = vec![0u64; count];
    // Whole numbers below 2^53 are exact in `f64`, as in JavaScript.
    let mut remaining = available as f64;
    let mut total_weight = active.iter().fold(0.0, |sum, column| sum + column.2);

    // Water-fill in bulk, capping the short columns first.
    for &(index, width, weight) in &active {
        if remaining / total_weight <= weight {
            break;
        }
        growth[index] = width;
        remaining -= width as f64;
        total_weight -= weight;
    }

    let level = remaining / total_weight;
    for &(index, width, weight) in &active {
        if growth[index] == width {
            continue;
        }
        // A float-to-integer `as` cast saturates, and NaN becomes 0.
        growth[index] = width.min((level * weight).floor() as u64);
    }

    let mut allocated: u64 = growth.iter().sum();

    // Each pass removes one cell, so the loop runs at most
    // `allocated - available` times.
    while allocated > available {
        let mut worst: Option<usize> = None;
        for index in 0..count {
            if growth[index] == 0 {
                continue;
            }
            let replaces = worst.is_none_or(|current| {
                compare_priority(
                    growth[index],
                    capacity[index],
                    growth[current],
                    capacity[current],
                ) != Ordering::Less
            });
            if replaces {
                worst = Some(index);
            }
        }
        let Some(index) = worst else {
            break;
        };
        growth[index] -= 1;
        allocated -= 1;
    }

    // Flooring leaves fewer than one cell per active column; each pass adds
    // one cell, so the loop runs at most `available - allocated` times.
    while allocated < available {
        let mut best: Option<usize> = None;
        for index in 0..count {
            if growth[index] >= capacity[index] {
                continue;
            }
            let replaces = best.is_none_or(|current| {
                compare_priority(
                    growth[index] + 1,
                    capacity[index],
                    growth[current] + 1,
                    capacity[current],
                ) == Ordering::Less
            });
            if replaces {
                best = Some(index);
            }
        }
        let Some(index) = best else {
            break;
        };
        growth[index] += 1;
        allocated += 1;
    }

    growth
        .into_iter()
        .zip(floors)
        .map(|(grown, min)| to_width(grown + min))
        .collect()
}

/// Upstream `TextTableRenderable.fitColumnWidthsBalanced`: shrink `widths` to
/// fit `target_width` cells, keeping narrow columns whole where possible.
///
/// Widths below 1 are raised to 1. If they fit, they are returned. Otherwise
/// each column's floor is the smaller of its width and an equal share of the
/// target, at least `min_width`. When those floors do not fit either, every
/// floor is `min_width`. The cells above the floors are shrunk in proportion
/// to the square root of each column's shrinkable width. Whole cells are
/// handed out first, and the remainder goes one cell at a time to the
/// largest fractional parts, ties to the column with more to shrink. The
/// sum is `target_width` or the floor total, whichever is larger.
#[must_use]
pub fn allocate_balanced_column_widths(
    widths: &[u32],
    target_width: u32,
    min_width: u32,
) -> Vec<u32> {
    let count = widths.len();
    let target = i64::from(target_width);
    let min = i64::from(min_width);
    let base: Vec<i64> = widths
        .iter()
        .map(|&width| i64::from(width.max(1)))
        .collect();
    let base_total: i64 = base.iter().sum();

    if count == 0 || base_total <= target {
        return base.into_iter().map(to_width_i64).collect();
    }

    let even_share = min.max(target / count as i64);
    let preferred: Vec<i64> = base.iter().map(|&width| width.min(even_share)).collect();
    let preferred_total: i64 = preferred.iter().sum();
    let floors = if preferred_total <= target {
        preferred
    } else {
        vec![min; count]
    };
    let floor_total: i64 = floors.iter().sum();
    let clamped_target = floor_total.max(target);

    if base_total <= clamped_target {
        return base.into_iter().map(to_width_i64).collect();
    }

    // A width below a hard floor gives a negative shrinkable width, as in
    // upstream; such a column takes no shrink and ends at its floor.
    let shrinkable: Vec<i64> = base
        .iter()
        .zip(&floors)
        .map(|(&width, &floor)| width - floor)
        .collect();
    let shrinkable_total: i64 = shrinkable.iter().sum();
    if shrinkable_total <= 0 {
        return floors.into_iter().map(to_width_i64).collect();
    }

    let shrink = allocate_shrink_by_weight(&shrinkable, base_total - clamped_target);
    base.iter()
        .zip(&floors)
        .zip(&shrink)
        .map(|((&width, &floor), &cut)| to_width_i64(floor.max(width - cut)))
        .collect()
}

/// Upstream `allocateShrinkByWeight` in its `"sqrt"` mode, the only mode
/// upstream calls.
fn allocate_shrink_by_weight(shrinkable: &[i64], target_shrink: i64) -> Vec<i64> {
    let mut shrink = vec![0i64; shrinkable.len()];
    if target_shrink <= 0 {
        return shrink;
    }
    let weights: Vec<f64> = shrinkable
        .iter()
        .map(|&value| {
            if value <= 0 {
                0.0
            } else {
                (value as f64).sqrt()
            }
        })
        .collect();
    let total_weight = weights.iter().fold(0.0, |sum, weight| sum + weight);
    if total_weight <= 0.0 {
        return shrink;
    }

    let mut fractions = vec![0.0f64; shrinkable.len()];
    let mut used = 0i64;
    for (index, (&value, &weight)) in shrinkable.iter().zip(&weights).enumerate() {
        if value <= 0 || weight <= 0.0 {
            continue;
        }
        let exact = (weight / total_weight) * target_shrink as f64;
        // `exact` is at most `target_shrink`, which fits in `i64`.
        let whole = value.min(exact.floor() as i64);
        shrink[index] = whole;
        fractions[index] = exact - whole as f64;
        used += whole;
    }

    // Each pass adds one cell, so the loop runs at most `target_shrink`
    // times.
    let mut remaining = target_shrink - used;
    while remaining > 0 {
        let mut best: Option<usize> = None;
        let mut best_fraction = -1.0f64;
        for index in 0..shrinkable.len() {
            if shrinkable[index] - shrink[index] <= 0 {
                continue;
            }
            let replaces = best.is_none_or(|current| {
                fractions[index] > best_fraction
                    || (js_eq(fractions[index], best_fraction)
                        && shrinkable[index] > shrinkable[current])
            });
            if replaces {
                best = Some(index);
                best_fraction = fractions[index];
            }
        }
        let Some(index) = best else {
            break;
        };
        shrink[index] += 1;
        fractions[index] = 0.0;
        remaining -= 1;
    }
    shrink
}

/// JavaScript `a === b` for two numbers: exact IEEE comparison.
fn js_eq(a: f64, b: f64) -> bool {
    a == b
}

/// Convert a signed width back to `u32`, clamping into its range.
fn to_width_i64(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

/// Upstream `TextTableRenderable.expandColumnWidths`: grow `widths` to fill
/// `target_width` cells.
///
/// Widths below 1 are raised to 1. If they already reach `target_width` they
/// are returned. Otherwise the extra cells go to the columns in equal shares,
/// and the remainder one cell each to the first columns.
#[must_use]
pub fn expand_column_widths(widths: &[u32], target_width: u32) -> Vec<u32> {
    let mut expanded: Vec<u64> = widths
        .iter()
        .map(|&width| u64::from(width.max(1)))
        .collect();
    let total: u64 = expanded.iter().sum();
    let target = u64::from(target_width);
    let count = expanded.len() as u64;
    if count == 0 || total >= target {
        return expanded.into_iter().map(to_width).collect();
    }
    let extra = target - total;
    let shared = extra / count;
    let remainder = extra % count;
    for (index, width) in (0u64..).zip(expanded.iter_mut()) {
        *width += shared + u64::from(index < remainder);
    }
    expanded.into_iter().map(to_width).collect()
}

/// The column widths for a table, from its columns' natural widths: the
/// column-width steps of upstream `TextTableRenderable.computeColumnWidths`
/// after it measures the cells.
///
/// - `intrinsic_widths`: each column's natural width, its widest unwrapped
///   cell plus the cell padding.
/// - `max_content_width`: the cells available to the columns, with border
///   and gap cells already taken off. `None` keeps the natural widths.
/// - `width_mode`: [`TextTableColumnWidthMode::Full`] grows narrow tables to
///   `max_content_width` with [`expand_column_widths`].
/// - `fitter`: which allocator shrinks a table wider than its space.
/// - `wrap_mode`: with [`WrapMode::None`] a table never shrinks, because its
///   cells cannot wrap.
/// - `min_width`: the narrowest a shrunk column may be; upstream passes 1
///   plus the cell padding.
///
/// Natural widths that sum to exactly `max_content_width` are returned
/// unchanged.
#[must_use]
pub fn resolve_column_widths(
    intrinsic_widths: &[u32],
    max_content_width: Option<u32>,
    width_mode: TextTableColumnWidthMode,
    fitter: TextTableColumnFitter,
    wrap_mode: WrapMode,
    min_width: u32,
) -> Vec<u32> {
    let Some(target) = max_content_width else {
        return intrinsic_widths.to_vec();
    };
    let current: u64 = intrinsic_widths.iter().map(|&width| u64::from(width)).sum();
    let target_total = u64::from(target);
    match current.cmp(&target_total) {
        Ordering::Equal => intrinsic_widths.to_vec(),
        Ordering::Less => match width_mode {
            TextTableColumnWidthMode::Full => expand_column_widths(intrinsic_widths, target),
            TextTableColumnWidthMode::Content => intrinsic_widths.to_vec(),
        },
        Ordering::Greater if wrap_mode == WrapMode::None => intrinsic_widths.to_vec(),
        Ordering::Greater => match fitter {
            TextTableColumnFitter::Proportional => {
                allocate_proportional_column_widths(intrinsic_widths, target, min_width)
            }
            TextTableColumnFitter::Balanced => {
                allocate_balanced_column_widths(intrinsic_widths, target, min_width)
            }
        },
    }
}

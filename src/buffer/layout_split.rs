//! Immediate-mode multi-band constraint splitter for rectangular regions.

use crate::renderer::Rect;

/// Axis along which [`split_rect`] divides an area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitDirection {
    /// Split left-to-right into columns.
    Horizontal,
    /// Split top-to-bottom into rows.
    Vertical,
}

/// Sizing rule for one band in [`split_rect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitConstraint {
    /// Fixed number of cells.
    Length(u32),
    /// Percentage of total available axis cells (`0..=100`).
    Percentage(u16),
    /// Minimum cells, expanding into remaining space if available.
    Min(u32),
    /// Proportional share of remaining space after fixed and minimum allocations.
    Fill(u16),
}

/// Split `area` along `direction` according to `constraints`.
#[must_use]
pub fn split_rect(
    area: Rect,
    direction: SplitDirection,
    constraints: &[SplitConstraint],
) -> Vec<Rect> {
    if constraints.is_empty() {
        return Vec::new();
    }

    let total = match direction {
        SplitDirection::Horizontal => area.width,
        SplitDirection::Vertical => area.height,
    };

    let mut sizes = vec![0_u32; constraints.len()];
    let mut remaining = total;
    let mut flex_weights: Vec<(usize, u32)> = Vec::new();

    // Pass 1: allocate fixed Length, Percentage, and Min baselines.
    for (idx, constraint) in constraints.iter().enumerate() {
        match *constraint {
            SplitConstraint::Length(n) => {
                let alloc = n.min(remaining);
                sizes[idx] = alloc;
                remaining = remaining.saturating_sub(alloc);
            }
            SplitConstraint::Percentage(pct) => {
                let clamped = u32::from(pct.min(100));
                let target = total.saturating_mul(clamped) / 100;
                let alloc = target.min(remaining);
                sizes[idx] = alloc;
                remaining = remaining.saturating_sub(alloc);
            }
            SplitConstraint::Min(min_size) => {
                let alloc = min_size.min(remaining);
                sizes[idx] = alloc;
                remaining = remaining.saturating_sub(alloc);
                flex_weights.push((idx, 1));
            }
            SplitConstraint::Fill(weight) => {
                flex_weights.push((idx, u32::from(weight.max(1))));
            }
        }
    }

    // Pass 2: distribute remaining cells across Min and Fill bands proportionally.
    if remaining > 0 && !flex_weights.is_empty() {
        let total_weight: u32 = flex_weights
            .iter()
            .fold(0_u32, |acc, &(_, w)| acc.saturating_add(w));
        let mut distributed: u32 = 0;
        let pool = remaining;
        for &(idx, weight) in &flex_weights {
            let share = pool.saturating_mul(weight) / total_weight.max(1);
            sizes[idx] = sizes[idx].saturating_add(share);
            distributed = distributed.saturating_add(share);
        }
        let mut leftover = pool.saturating_sub(distributed);
        for &(idx, _) in &flex_weights {
            if leftover == 0 {
                break;
            }
            sizes[idx] = sizes[idx].saturating_add(1);
            leftover -= 1;
        }
    }

    // Emit positioned rectangles along the requested axis.
    let mut out = Vec::with_capacity(constraints.len());
    let mut offset: u32 = 0;
    for size in sizes {
        let rect = match direction {
            SplitDirection::Horizontal => {
                Rect::new(area.x.saturating_add(offset), area.y, size, area.height)
            }
            SplitDirection::Vertical => {
                Rect::new(area.x, area.y.saturating_add(offset), area.width, size)
            }
        };
        offset = offset.saturating_add(size);
        out.push(rect);
    }
    out
}

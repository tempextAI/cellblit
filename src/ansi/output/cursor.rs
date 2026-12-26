use crate::ansi;
use std::io;

/// Count decimal digits in a number.
pub(super) fn digits(n: u32) -> usize {
    if n == 0 { 1 } else { (n.ilog10() + 1) as usize }
}

/// One way to move the cursor vertically, priced in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VerticalMove {
    /// No vertical change.
    None,
    /// `CUU` / `CUD` by the row delta.
    Relative(i32),
    /// `VPA` to the absolute row.
    Absolute,
}

/// One way to move the cursor horizontally, priced in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HorizontalMove {
    /// No horizontal change.
    None,
    /// `CUF` / `CUB` by the column delta.
    Relative(i32),
    /// `CHA` to the absolute column.
    Absolute,
    /// `\r`: one byte to column 0.
    CarriageReturn,
    /// `\x08` repeated: one byte per column moved left.
    Backspace(u32),
}

/// The cheapest cursor move from one position to another.
///
/// Each candidate's byte cost is computed analytically and only the winner is
/// written. The candidates are the absolute `CUP` and the best vertical part
/// plus the best horizontal part; a strict `<` keeps `CUP` on ties so the
/// historical output is unchanged wherever nothing is cheaper. `\r` and `\x08`
/// are C0 controls every terminal honours in raw mode (`OPOST` is off, so no
/// line discipline rewrites them); `\n` and `\t` are deliberately not
/// candidates because their effect depends on the scroll region and tab stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CursorPlan {
    /// `CUP` to the absolute position.
    Absolute,
    /// Vertical part then horizontal part.
    Parts(VerticalMove, HorizontalMove),
}

impl CursorPlan {
    /// Predicted byte cost of this plan for a move to `to`.
    pub(super) fn cost(self, to: (u32, u32)) -> usize {
        let (row, col) = to;
        match self {
            Self::Absolute => 4 + digits(row + 1) + digits(col + 1),
            Self::Parts(v, h) => {
                let v = match v {
                    VerticalMove::None => 0,
                    VerticalMove::Relative(dy) => 3 + digits(dy.unsigned_abs()),
                    VerticalMove::Absolute => 3 + digits(row + 1),
                };
                let h = match h {
                    HorizontalMove::None => 0,
                    HorizontalMove::Relative(dx) => 3 + digits(dx.unsigned_abs()),
                    HorizontalMove::Absolute => 3 + digits(col + 1),
                    HorizontalMove::CarriageReturn => 1,
                    HorizontalMove::Backspace(n) => n as usize,
                };
                v + h
            }
        }
    }

    /// Write the plan's bytes for a move to `to`.
    pub(super) fn emit(self, out: &mut Vec<u8>, to: (u32, u32)) -> io::Result<()> {
        let (row, col) = to;
        match self {
            Self::Absolute => {
                ansi::write_cursor_position(out, row, col)?;
            }
            Self::Parts(v, h) => {
                match v {
                    VerticalMove::None => {}
                    VerticalMove::Relative(dy) => {
                        ansi::write_cursor_move(out, 0, dy)?;
                    }
                    VerticalMove::Absolute => {
                        ansi::write_cursor_row(out, row)?;
                    }
                }
                match h {
                    HorizontalMove::None => {}
                    HorizontalMove::Relative(dx) => {
                        ansi::write_cursor_move(out, dx, 0)?;
                    }
                    HorizontalMove::Absolute => {
                        ansi::write_cursor_column(out, col)?;
                    }
                    HorizontalMove::CarriageReturn => out.push(b'\r'),
                    HorizontalMove::Backspace(n) => {
                        out.extend(std::iter::repeat_n(b'\x08', n as usize));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Choose the cheapest [`CursorPlan`] from `from` to `to`.
pub(super) fn plan_cursor_move(from: (u32, u32), to: (u32, u32)) -> CursorPlan {
    // The deltas are exact in i64. A character-width override can saturate
    // the tracked column at `u32::MAX`; the delta from there does not fit a
    // relative move, so only the absolute candidates and `\r` remain. A
    // plain `as i32` read that column as -1 and planned a wrong relative
    // move.
    let dy = i64::from(to.0) - i64::from(from.0);
    let dx = i64::from(to.1) - i64::from(from.1);
    let relative_dy = i32::try_from(dy).ok();
    let relative_dx = i32::try_from(dx).ok();

    let verticals = relative_dy
        .map(VerticalMove::Relative)
        .into_iter()
        .chain([VerticalMove::Absolute]);
    let best_v = if dy == 0 {
        VerticalMove::None
    } else {
        // Strict `<` keeps the earlier candidate on ties.
        verticals
            .fold(None, |best: Option<VerticalMove>, cand| match best {
                Some(b)
                    if CursorPlan::Parts(b, HorizontalMove::None).cost(to)
                        <= CursorPlan::Parts(cand, HorizontalMove::None).cost(to) =>
                {
                    Some(b)
                }
                _ => Some(cand),
            })
            .unwrap_or(VerticalMove::None)
    };

    let best_h = if dx == 0 {
        HorizontalMove::None
    } else {
        let candidates = [
            relative_dx.map(HorizontalMove::Relative),
            Some(HorizontalMove::Absolute),
            (to.1 == 0).then_some(HorizontalMove::CarriageReturn),
            relative_dx
                .filter(|delta| *delta < 0)
                .map(|left| HorizontalMove::Backspace(left.unsigned_abs())),
        ];
        candidates
            .into_iter()
            .flatten()
            .fold(None, |best: Option<HorizontalMove>, cand| match best {
                Some(b)
                    if CursorPlan::Parts(VerticalMove::None, b).cost(to)
                        <= CursorPlan::Parts(VerticalMove::None, cand).cost(to) =>
                {
                    Some(b)
                }
                _ => Some(cand),
            })
            .unwrap_or(HorizontalMove::None)
    };

    let parts = CursorPlan::Parts(best_v, best_h);
    if parts.cost(to) < CursorPlan::Absolute.cost(to) {
        parts
    } else {
        CursorPlan::Absolute
    }
}

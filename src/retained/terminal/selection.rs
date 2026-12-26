//! Scrollback-anchored local selection and drag-edge auto-scroll for
//! [`TerminalRenderable`](super::TerminalRenderable) (`anomalyco/opentui` PR #2304).
//!
//! Selection endpoints are stored in scrollback-invariant content rows where
//! `0..visible_rows` identifies the live screen and negative rows
//! `-(available_scrollback as i64)..0` identify scrollback history above it.
//! Scrolling through history therefore keeps the anchor pinned to its exact
//! text line while the focus moves with the dragged edge.

use crate::color::Rgba;
use crate::retained::selection::LocalSelectionBounds;
use crate::text::SelectionBehavior;

/// Default vertical auto-scroll speed (rows per second) when dragging a
/// selection past the top or bottom edge of an embedded terminal viewport.
pub const DEFAULT_TERMINAL_AUTO_SCROLL_SPEED: f64 = 72.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SelectionPoint {
    pub(super) row: i64,
    pub(super) col: u16,
}

#[derive(Clone, Debug)]
pub(super) struct TerminalSelection {
    anchor: Option<SelectionPoint>,
    focus: Option<SelectionPoint>,
    active: bool,
    behavior: SelectionBehavior,
    cached_text: Option<String>,
    selection_bg: Option<Rgba>,
    selection_fg: Option<Rgba>,
    inherited_selection_bg: Option<Rgba>,
    inherited_selection_fg: Option<Rgba>,
    auto_scroll_speed: f64,
    auto_scroll_accum: f64,
}

impl Default for TerminalSelection {
    fn default() -> Self {
        Self {
            anchor: None,
            focus: None,
            active: false,
            behavior: SelectionBehavior::Cell,
            cached_text: None,
            selection_bg: None,
            selection_fg: None,
            inherited_selection_bg: None,
            inherited_selection_fg: None,
            auto_scroll_speed: DEFAULT_TERMINAL_AUTO_SCROLL_SPEED,
            auto_scroll_accum: 0.0,
        }
    }
}

impl TerminalSelection {
    pub(super) const fn has_selection(&self) -> bool {
        self.active && self.anchor.is_some() && self.focus.is_some()
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        self.cached_text.clone()
    }

    pub(super) fn clear(&mut self) -> bool {
        let had = self.has_selection() || self.anchor.is_some();
        self.anchor = None;
        self.focus = None;
        self.active = false;
        self.behavior = SelectionBehavior::Cell;
        self.cached_text = None;
        self.auto_scroll_accum = 0.0;
        had
    }

    pub(super) fn set_colors(&mut self, bg: Option<Rgba>, fg: Option<Rgba>) -> bool {
        let changed = self.selection_bg != bg || self.selection_fg != fg;
        self.selection_bg = bg;
        self.selection_fg = fg;
        changed
    }

    pub(super) fn sync_inherited_colors(&mut self, bg: Option<Rgba>, fg: Option<Rgba>) -> bool {
        let changed = self.inherited_selection_bg != bg || self.inherited_selection_fg != fg;
        self.inherited_selection_bg = bg;
        self.inherited_selection_fg = fg;
        changed
    }

    pub(super) fn effective_colors(&self) -> (Option<Rgba>, Option<Rgba>) {
        (
            self.selection_bg.or(self.inherited_selection_bg),
            self.selection_fg.or(self.inherited_selection_fg),
        )
    }

    pub(super) const fn auto_scroll_speed(&self) -> f64 {
        self.auto_scroll_speed
    }

    pub(super) fn set_auto_scroll_speed(&mut self, rows_per_sec: f64) {
        self.auto_scroll_speed = if rows_per_sec.is_finite() && rows_per_sec >= 0.0 {
            rows_per_sec
        } else {
            0.0
        };
    }

    pub(super) fn reset_auto_scroll(&mut self) {
        self.auto_scroll_accum = 0.0;
    }

    /// Return ordered inclusive `(start, end)` endpoints in content coordinates.
    pub(super) fn normalized_range(&self) -> Option<(SelectionPoint, SelectionPoint)> {
        if !self.active {
            return None;
        }
        let (a, b) = (self.anchor?, self.focus?);
        if a <= b { Some((a, b)) } else { Some((b, a)) }
    }

    /// Whether cell `(col, viewport_row)` is inside the active selection when
    /// the terminal is scrolled back `current_scrollback` rows above live.
    pub(super) fn contains_viewport_cell(
        &self,
        col: u16,
        viewport_row: u16,
        current_scrollback: usize,
    ) -> bool {
        let Some((start, end)) = self.normalized_range() else {
            return false;
        };
        let content_row = i64::from(viewport_row) - (current_scrollback as i64);
        if content_row < start.row || content_row > end.row {
            return false;
        }
        if start.row == end.row {
            col >= start.col && col <= end.col
        } else if content_row == start.row {
            col >= start.col
        } else if content_row == end.row {
            col <= end.col
        } else {
            true
        }
    }

    /// Set a programmatic inclusive selection in viewport-relative coordinates,
    /// where negative rows reach above the current viewport into scrollback.
    pub(super) fn set_programmatic(
        &mut self,
        screen: &mut vt100::Screen,
        available_scrollback: usize,
        start_col: u32,
        start_row: i32,
        end_col: u32,
        end_row: i32,
    ) -> bool {
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        if rows == 0 || cols == 0 {
            self.clear();
            return false;
        }
        let scrollback = if screen.alternate_screen() {
            0
        } else {
            screen.scrollback()
        };
        let min_row = if screen.alternate_screen() {
            0_i64
        } else {
            -(available_scrollback as i64)
        };
        let max_row = i64::from(rows) - 1;

        let anchor = SelectionPoint {
            row: (i64::from(start_row) - (scrollback as i64)).clamp(min_row, max_row),
            col: start_col.min(u32::from(cols.saturating_sub(1))) as u16,
        };
        let focus = SelectionPoint {
            row: (i64::from(end_row) - (scrollback as i64)).clamp(min_row, max_row),
            col: end_col.min(u32::from(cols.saturating_sub(1))) as u16,
        };
        self.anchor = Some(anchor);
        self.focus = Some(focus);
        self.behavior = SelectionBehavior::Cell;
        self.active = true;
        self.refresh_cached_text(screen, available_scrollback);
        self.has_selection()
    }

    /// Apply a renderer-level mouse selection notification, preserving the
    /// scrollback-pinned anchor across scrollback updates.
    pub(super) fn apply_local_bounds(
        &mut self,
        screen: &mut vt100::Screen,
        available_scrollback: usize,
        bounds: &LocalSelectionBounds,
    ) -> bool {
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        if rows == 0 || cols == 0 {
            self.clear();
            return false;
        }
        let scrollback = if screen.alternate_screen() {
            0
        } else {
            screen.scrollback()
        };
        let min_row = if screen.alternate_screen() {
            0_i64
        } else {
            -(available_scrollback as i64)
        };
        let max_row = i64::from(rows) - 1;
        let clamp_col = |x: i32| x.clamp(0, i32::from(cols.saturating_sub(1))) as u16;
        let to_content_row = |y: i32| (i64::from(y) - (scrollback as i64)).clamp(min_row, max_row);

        let focus = SelectionPoint {
            // Match the edge used by step_autoscroll on refresh and release.
            row: to_content_row(bounds.focus_y.clamp(0, i32::from(rows) - 1)),
            col: clamp_col(bounds.focus_x),
        };
        let anchor = if bounds.is_start || self.anchor.is_none() {
            SelectionPoint {
                row: to_content_row(bounds.anchor_y),
                col: clamp_col(bounds.anchor_x),
            }
        } else {
            self.anchor.unwrap_or(focus)
        };

        self.behavior = bounds.behavior;
        match bounds.behavior {
            SelectionBehavior::Line => {
                let (top_row, bot_row) = if anchor.row <= focus.row {
                    (anchor.row, focus.row)
                } else {
                    (focus.row, anchor.row)
                };
                self.anchor = Some(SelectionPoint {
                    row: top_row,
                    col: 0,
                });
                self.focus = Some(SelectionPoint {
                    row: bot_row,
                    col: cols.saturating_sub(1),
                });
                self.active = true;
            }
            SelectionBehavior::Word => {
                let (a, b) = if anchor <= focus {
                    (anchor, focus)
                } else {
                    (focus, anchor)
                };
                let start_col = expand_word_start(screen, available_scrollback, a.row, a.col);
                let end_col = expand_word_end(screen, available_scrollback, b.row, b.col);
                self.anchor = Some(SelectionPoint {
                    row: a.row,
                    col: start_col,
                });
                self.focus = Some(SelectionPoint {
                    row: b.row,
                    col: end_col,
                });
                self.active = true;
            }
            SelectionBehavior::Cell => {
                self.anchor = Some(anchor);
                self.focus = Some(focus);
                self.active = anchor != focus;
            }
        }

        if self.active {
            self.refresh_cached_text(screen, available_scrollback);
        } else {
            self.cached_text = None;
        }
        self.has_selection()
    }

    /// Advance drag-edge auto-scroll when the pointer lies above (`< 0`) or
    /// below (`>= rows`) the terminal viewport, keeping the selection anchor
    /// pinned to its original text line while extending focus into newly
    /// revealed rows.
    ///
    /// Returns the signed scrollback row delta (`> 0` scrolled deeper into
    /// scrollback history, `< 0` scrolled toward the live screen, `0` none).
    pub(super) fn step_autoscroll(
        &mut self,
        screen: &mut vt100::Screen,
        available_scrollback: usize,
        focus_local_x: i32,
        focus_local_y: i32,
        delta_time_secs: f64,
    ) -> i32 {
        if !delta_time_secs.is_finite()
            || delta_time_secs <= 0.0
            || !self.auto_scroll_speed.is_finite()
            || self.auto_scroll_speed <= 0.0
            || self.anchor.is_none()
            || screen.alternate_screen()
            || available_scrollback == 0
        {
            self.auto_scroll_accum = 0.0;
            return 0;
        }

        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        if rows == 0 || cols == 0 {
            self.auto_scroll_accum = 0.0;
            return 0;
        }

        let velocity = if focus_local_y < 0 {
            self.auto_scroll_speed
        } else if focus_local_y >= i32::from(rows) {
            -self.auto_scroll_speed
        } else {
            self.auto_scroll_accum = 0.0;
            return 0;
        };

        let current = screen.scrollback();
        let at_limit =
            (velocity > 0.0 && current >= available_scrollback) || (velocity < 0.0 && current == 0);
        if at_limit {
            self.auto_scroll_accum = 0.0;
            return 0;
        }
        if self.auto_scroll_accum != 0.0 && self.auto_scroll_accum.signum() != velocity.signum() {
            self.auto_scroll_accum = 0.0;
        }

        self.auto_scroll_accum += velocity * delta_time_secs;
        let whole = self.auto_scroll_accum.trunc();
        if whole == 0.0 {
            return 0;
        }
        self.auto_scroll_accum -= whole;
        let step = if whole >= f64::from(i32::MAX) {
            i32::MAX
        } else if whole <= f64::from(i32::MIN) {
            i32::MIN
        } else {
            whole as i32
        };

        let target = if step > 0 {
            current
                .saturating_add(step as usize)
                .min(available_scrollback)
        } else {
            current.saturating_sub(step.unsigned_abs() as usize)
        };
        let applied_i64 = (target as i64) - (current as i64);
        let applied =
            i32::try_from(applied_i64).unwrap_or(if applied_i64 > 0 { i32::MAX } else { i32::MIN });
        if applied == 0 {
            return 0;
        }

        screen.set_scrollback(target);
        let edge_viewport_row = if focus_local_y < 0 {
            0_i64
        } else {
            i64::from(rows.saturating_sub(1))
        };
        let focus_row = (edge_viewport_row - (target as i64))
            .clamp(-(available_scrollback as i64), i64::from(rows) - 1);
        let focus_col = focus_local_x.clamp(0, i32::from(cols.saturating_sub(1))) as u16;
        self.focus = Some(SelectionPoint {
            row: focus_row,
            col: focus_col,
        });
        self.active = true;
        self.refresh_cached_text(screen, available_scrollback);
        applied
    }

    /// Keep selection pinned and clamped after new terminal output or resize.
    pub(super) fn on_screen_updated(
        &mut self,
        screen: &mut vt100::Screen,
        old_available_scrollback: usize,
        new_available_scrollback: usize,
    ) {
        if self.anchor.is_none() {
            return;
        }
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        if rows == 0 || cols == 0 {
            self.clear();
            return;
        }
        let shift =
            if !screen.alternate_screen() && new_available_scrollback > old_available_scrollback {
                (new_available_scrollback - old_available_scrollback) as i64
            } else {
                0
            };
        let min_row = if screen.alternate_screen() {
            0_i64
        } else {
            -(new_available_scrollback as i64)
        };
        let max_row = i64::from(rows) - 1;
        let max_col = cols.saturating_sub(1);
        if let Some(anchor) = &mut self.anchor {
            anchor.row = anchor.row.saturating_sub(shift).clamp(min_row, max_row);
            anchor.col = anchor.col.min(max_col);
        }
        if let Some(focus) = &mut self.focus {
            focus.row = focus.row.saturating_sub(shift).clamp(min_row, max_row);
            focus.col = focus.col.min(max_col);
        }
        if self.active {
            self.refresh_cached_text(screen, new_available_scrollback);
        }
    }

    /// Re-extract plain text across the active content-row span while
    /// preserving the caller's visible scrollback offset.
    pub(super) fn refresh_cached_text(
        &mut self,
        screen: &mut vt100::Screen,
        available_scrollback: usize,
    ) {
        let Some((start, end)) = self.normalized_range() else {
            self.cached_text = None;
            return;
        };
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get(), cols.get());
        if rows == 0 || cols == 0 {
            self.cached_text = None;
            return;
        }
        let orig_scrollback = screen.scrollback();
        let min_row = if screen.alternate_screen() {
            0_i64
        } else {
            -(available_scrollback as i64)
        };
        let max_row = i64::from(rows) - 1;
        let first_row = start.row.clamp(min_row, max_row);
        let last_row = end.row.clamp(min_row, max_row);
        if first_row > last_row {
            self.cached_text = None;
            return;
        }

        let mut lines = Vec::with_capacity((last_row - first_row + 1) as usize);
        let mut cursor_row = first_row;
        while cursor_row <= last_row {
            let target_scrollback = if cursor_row < 0 {
                (-cursor_row) as usize
            } else {
                0
            };
            screen.set_scrollback(target_scrollback);
            let actual_scrollback = screen.scrollback() as i64;
            let window_top = -actual_scrollback;
            let window_end = (window_top + i64::from(rows) - 1).min(last_row);
            let mut row = cursor_row.max(window_top);
            while row <= window_end {
                let viewport_row = (row - window_top) as u16;
                let col_start = if row == first_row { start.col } else { 0 };
                let col_end = if row == last_row {
                    end.col.min(cols.saturating_sub(1))
                } else {
                    cols.saturating_sub(1)
                };
                lines.push(extract_row_slice(screen, viewport_row, col_start, col_end));
                row += 1;
            }
            if window_end < cursor_row {
                break;
            }
            cursor_row = window_end + 1;
        }
        screen.set_scrollback(orig_scrollback);
        self.cached_text = Some(lines.join("\n"));
    }
}

fn extract_row_slice(
    screen: &vt100::Screen,
    viewport_row: u16,
    col_start: u16,
    col_end: u16,
) -> String {
    if col_start > col_end {
        return String::new();
    }
    let mut line = String::new();
    for col in col_start..=col_end {
        let Some(cell) = screen.cell(viewport_row, col) else {
            continue;
        };
        if cell.is_wide_continuation() {
            continue;
        }
        if cell.has_contents() {
            line.push_str(cell.contents());
        } else {
            line.push(' ');
        }
    }
    line.trim_end_matches(' ').to_owned()
}

fn is_word_cell(cell: &vt100::Cell) -> bool {
    if !cell.has_contents() {
        return false;
    }
    cell.contents()
        .chars()
        .any(|ch| ch.is_alphanumeric() || ch == '_' || ch == '-')
}

fn expand_word_start(
    screen: &mut vt100::Screen,
    available_scrollback: usize,
    content_row: i64,
    col: u16,
) -> u16 {
    let orig = screen.scrollback();
    let viewport_row = seek_content_row(screen, available_scrollback, content_row);
    let mut start = col;
    if let Some(vp) = viewport_row
        && screen.cell(vp, col).is_some_and(is_word_cell)
    {
        while start > 0 && screen.cell(vp, start - 1).is_some_and(is_word_cell) {
            start -= 1;
        }
    }
    screen.set_scrollback(orig);
    start
}

fn expand_word_end(
    screen: &mut vt100::Screen,
    available_scrollback: usize,
    content_row: i64,
    col: u16,
) -> u16 {
    let orig = screen.scrollback();
    let cols = screen.size().1.get();
    let viewport_row = seek_content_row(screen, available_scrollback, content_row);
    let mut end = col;
    if let Some(vp) = viewport_row
        && screen.cell(vp, col).is_some_and(is_word_cell)
    {
        while end + 1 < cols && screen.cell(vp, end + 1).is_some_and(is_word_cell) {
            end += 1;
        }
    }
    screen.set_scrollback(orig);
    end
}

fn seek_content_row(
    screen: &mut vt100::Screen,
    available_scrollback: usize,
    content_row: i64,
) -> Option<u16> {
    let rows = screen.size().0.get();
    let min_row = if screen.alternate_screen() {
        0_i64
    } else {
        -(available_scrollback as i64)
    };
    let clamped = content_row.clamp(min_row, i64::from(rows) - 1);
    if clamped < 0 {
        screen.set_scrollback((-clamped) as usize);
        Some(0)
    } else {
        screen.set_scrollback(0);
        u16::try_from(clamped).ok()
    }
}

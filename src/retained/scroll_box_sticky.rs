//! The sticky start of a [`ScrollBoxRenderable`]: upstream `stickyStart`.
//!
//! Upstream keeps the start as an optional string, `"bottom" | "top" |
//! "left" | "right"`, with no initial value (ScrollBox.ts:141). Here it is
//! the [`StickyStart`] enum behind an `Option`, and a new scroll box has no
//! start.
//!
//! With `sticky_scroll` on and a start set, a scroll box tracks whether the
//! reader has scrolled away from the start (upstream `_hasManualScroll`,
//! ScrollBox.ts:224-242). A content resize applies the start while the reader
//! has not scrolled away, and re-applies it once the reader is back within one
//! row or column of the start (ScrollBox.ts:760-774, :502-511).
//!
//! Written differences from upstream:
//!
//! - [`ScrollBoxRenderable::set_sticky_start`] applies the start when
//!   `sticky_scroll` is on. Upstream's setter only recomputes the manual-scroll
//!   state (ScrollBox.ts:159-162) and applies the start in the constructor
//!   (ScrollBox.ts:387-389). Rust has no constructor option for the start, so
//!   the setter stands for that constructor path.
//! - Upstream's four edge flags (ScrollBox.ts:137-140) are not ported. They
//!   feed only the branch for a sticky box with no start (ScrollBox.ts:775-787);
//!   with no start, [`ScrollBoxRenderable::set_content_size`] keeps its own
//!   follow-the-bottom rule.

use super::ScrollBoxRenderable;

/// The edge a sticky scroll box holds to: upstream `stickyStart`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StickyStart {
    /// Hold the first content row in view.
    Top,
    /// Hold the last content row in view.
    Bottom,
    /// Hold the first content column in view.
    Left,
    /// Hold the last content column in view.
    Right,
}

impl ScrollBoxRenderable {
    /// The edge this scroll box holds to, or `None` when no start is set.
    #[must_use]
    pub const fn sticky_start(&self) -> Option<StickyStart> {
        self.sticky_start
    }

    /// Set the edge this scroll box holds to, or `None` for no start.
    ///
    /// With `sticky_scroll` on, a start moves the view to that edge at once.
    pub fn set_sticky_start(&mut self, start: Option<StickyStart>) {
        self.sticky_start = start;
        if self.opts.sticky_scroll
            && let Some(start) = start
        {
            self.apply_sticky_start(start);
        }
        self.sync_manual_scroll_state();
    }

    /// Whether the view is at the sticky start (ScrollBox.ts:475-495).
    pub(super) fn is_at_sticky_position(&self) -> bool {
        if !self.opts.sticky_scroll {
            return false;
        }
        match self.sticky_start {
            None => false,
            Some(StickyStart::Top) => self.scroll_top == 0,
            Some(StickyStart::Bottom) => self.scroll_top >= self.max_scroll_top(),
            Some(StickyStart::Left) => self.scroll_left == 0,
            Some(StickyStart::Right) => self.scroll_left >= self.max_scroll_left(),
        }
    }

    /// Recompute whether the reader has scrolled away from the sticky start
    /// (ScrollBox.ts:224-242). While a start is being applied, the state can
    /// only clear.
    pub(super) fn sync_manual_scroll_state(&mut self) {
        if !self.opts.sticky_scroll {
            self.has_manual_scroll = false;
            self.near_sticky_edge = false;
            return;
        }
        let scrollable = self.max_scroll_top() > 1 || self.max_scroll_left() > 1;
        if self.applying_sticky {
            if self.has_manual_scroll && scrollable && self.is_at_sticky_position() {
                self.has_manual_scroll = false;
            }
            self.near_sticky_edge = self
                .sticky_start
                .is_some_and(|start| self.is_at_sticky_reengage_point(start));
            return;
        }
        self.has_manual_scroll = scrollable && !self.is_at_sticky_position();
        self.near_sticky_edge = self
            .sticky_start
            .is_some_and(|start| self.is_at_sticky_reengage_point(start));
    }

    /// Move the view to the sticky start (ScrollBox.ts:248-268).
    fn apply_sticky_start(&mut self, start: StickyStart) {
        let was_applying = self.applying_sticky;
        self.applying_sticky = true;
        match start {
            StickyStart::Top => self.set_scroll_top(0),
            StickyStart::Bottom => self.set_scroll_top(self.max_scroll_top()),
            StickyStart::Left => self.set_scroll_left(0),
            StickyStart::Right => self.set_scroll_left(self.max_scroll_left()),
        }
        self.applying_sticky = was_applying;
    }

    /// Whether the view is within one row or column of the start, against the
    /// current maximum offsets (ScrollBox.ts:497-511).
    fn is_at_sticky_reengage_point(&self, start: StickyStart) -> bool {
        let max_top = self.max_scroll_top();
        let max_left = self.max_scroll_left();
        match start {
            StickyStart::Top => max_top > 0 && self.scroll_top == 0,
            StickyStart::Bottom => max_top > 0 && self.scroll_top >= max_top - 1,
            StickyStart::Left => max_left > 0 && self.scroll_left == 0,
            StickyStart::Right => max_left > 0 && self.scroll_left >= max_left - 1,
        }
    }

    /// The start rules after a content resize, with the offsets already
    /// clamped to the new range (ScrollBox.ts:751-774). The caller checks that
    /// `sticky_scroll` is on.
    pub(super) fn apply_sticky_start_after_resize(&mut self, start: StickyStart) {
        let was_applying = self.applying_sticky;
        self.applying_sticky = true;
        if !self.has_manual_scroll {
            self.apply_sticky_start(start);
        } else if self.near_sticky_edge && self.is_at_sticky_reengage_point(start) {
            self.has_manual_scroll = false;
            self.apply_sticky_start(start);
        }
        self.applying_sticky = was_applying;
    }
}

#[cfg(test)]
mod tests {
    use super::StickyStart;
    use crate::retained::base::RenderableOptions;
    use crate::retained::scroll_box::{ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// Outer `width`x`height`, content `content_width`x`content_height`, both
    /// bars off so the viewport is the outer size.
    fn scroll_box(
        width: u32,
        height: u32,
        content_width: u32,
        content_height: u32,
        sticky_scroll: bool,
    ) -> ScrollBoxRenderable {
        ScrollBoxRenderable::new(
            "s",
            RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width,
                content_height,
                vertical_scrollbar: ScrollbarVisibility::Never,
                horizontal_scrollbar: ScrollbarVisibility::Never,
                sticky_scroll,
                ..Default::default()
            },
        )
    }

    #[test]
    fn a_new_scroll_box_has_no_sticky_start() -> TestResult {
        let plain = scroll_box(10, 4, 10, 10, false);
        assert_eq!(plain.sticky_start(), None);
        assert_eq!(plain.scroll_top(), 0);

        let sticky = scroll_box(10, 4, 10, 10, true);
        assert_eq!(sticky.sticky_start(), None);
        assert_eq!(sticky.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn the_sticky_start_reads_back_what_was_set() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, false);

        scroll.set_sticky_start(Some(StickyStart::Right));
        assert_eq!(scroll.sticky_start(), Some(StickyStart::Right));

        scroll.set_sticky_start(Some(StickyStart::Top));
        assert_eq!(scroll.sticky_start(), Some(StickyStart::Top));

        scroll.set_sticky_start(None);
        assert_eq!(scroll.sticky_start(), None);
        Ok(())
    }

    #[test]
    fn setting_a_start_without_sticky_scroll_leaves_the_offsets() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20, false);
        scroll.set_scroll_top(3);
        assert_eq!(scroll.scroll_top(), 3);

        scroll.set_sticky_start(Some(StickyStart::Bottom));
        assert_eq!(scroll.sticky_start(), Some(StickyStart::Bottom));
        assert_eq!(scroll.scroll_top(), 3);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    // Piece 3: manual-scroll tracking. Outer 10x4, sticky scroll on.

    #[test]
    fn content_with_one_row_to_scroll_never_counts_as_a_manual_scroll() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 4, true);
        scroll.set_sticky_start(Some(StickyStart::Bottom));
        assert_eq!(scroll.scroll_top(), 0);

        scroll.set_content_size(10, 5);
        assert_eq!(scroll.scroll_top(), 1, "the bottom start applies: 5 - 4");

        scroll.set_scroll_top(0);
        assert_eq!(scroll.scroll_top(), 0);

        scroll.set_content_size(10, 7);
        assert_eq!(
            scroll.scroll_top(),
            3,
            "one scrollable row is not a manual scroll"
        );
        Ok(())
    }

    #[test]
    fn a_scroll_away_from_the_start_counts_as_manual() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 4, true);
        scroll.set_sticky_start(Some(StickyStart::Bottom));

        scroll.set_content_size(10, 6);
        assert_eq!(scroll.scroll_top(), 2, "the bottom start applies: 6 - 4");

        scroll.set_scroll_top(0);
        assert_eq!(scroll.scroll_top(), 0);

        scroll.set_content_size(10, 8);
        assert_eq!(scroll.scroll_top(), 0, "a manual scroll holds the view");
        Ok(())
    }

    #[test]
    fn a_scroll_back_to_the_start_clears_the_manual_scroll() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 4, true);
        scroll.set_sticky_start(Some(StickyStart::Bottom));

        scroll.set_content_size(10, 10);
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_scroll_top(2);
        assert_eq!(scroll.scroll_top(), 2);
        scroll.set_scroll_top(6);
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_content_size(10, 20);
        assert_eq!(
            scroll.scroll_top(),
            16,
            "back at the bottom, the view follows"
        );
        Ok(())
    }

    // Piece 4: growth and start rules.

    #[test]
    fn a_bottom_start_follows_growth() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, true);
        scroll.scroll_to_bottom();
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_sticky_start(Some(StickyStart::Bottom));
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_content_size(10, 20);
        assert_eq!(scroll.scroll_top(), 16);
        scroll.set_content_size(10, 30);
        assert_eq!(scroll.scroll_top(), 26);
        Ok(())
    }

    #[test]
    fn a_manual_scroll_one_row_up_holds_through_growth() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, true);
        scroll.scroll_to_bottom();
        scroll.set_sticky_start(Some(StickyStart::Bottom));
        scroll.set_content_size(10, 20);
        assert_eq!(scroll.scroll_top(), 16);

        scroll.set_scroll_top(15);
        assert_eq!(scroll.scroll_top(), 15);

        scroll.set_content_size(10, 30);
        assert_eq!(
            scroll.scroll_top(),
            15,
            "15 is below the re-engage point 25"
        );
        assert_eq!(scroll.max_scroll_top(), 26);
        Ok(())
    }

    #[test]
    fn one_row_from_the_bottom_re_engages_on_a_width_change() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20, true);
        scroll.scroll_to_bottom();
        assert_eq!(scroll.scroll_top(), 16);
        scroll.set_sticky_start(Some(StickyStart::Bottom));

        scroll.set_scroll_top(15);
        assert_eq!(scroll.scroll_top(), 15);

        scroll.set_content_size(12, 20);
        assert_eq!(
            scroll.scroll_top(),
            16,
            "one row up re-engages the bottom start"
        );
        assert_eq!(scroll.max_scroll_top(), 16);
        Ok(())
    }

    #[test]
    fn a_top_start_does_not_follow_the_bottom() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, true);
        scroll.set_sticky_start(Some(StickyStart::Top));
        assert_eq!(scroll.scroll_top(), 0);

        scroll.set_scroll_top(6);
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_content_size(10, 20);
        assert_eq!(
            scroll.scroll_top(),
            6,
            "a manual scroll away from the top holds"
        );

        scroll.set_scroll_top(0);
        scroll.set_content_size(10, 30);
        assert_eq!(
            scroll.scroll_top(),
            0,
            "back at the top, the top start applies"
        );
        Ok(())
    }

    #[test]
    fn a_right_start_follows_horizontal_growth() -> TestResult {
        let mut scroll = scroll_box(10, 4, 20, 4, true);
        scroll.set_scroll_left(10);
        assert_eq!(scroll.scroll_left(), 10);

        scroll.set_sticky_start(Some(StickyStart::Right));
        assert_eq!(scroll.scroll_left(), 10);

        scroll.set_content_size(30, 4);
        assert_eq!(scroll.scroll_left(), 20, "the right start applies: 30 - 10");
        assert_eq!(scroll.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn without_sticky_scroll_a_start_changes_nothing_on_growth() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, false);
        scroll.scroll_to_bottom();
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_sticky_start(Some(StickyStart::Bottom));
        assert_eq!(scroll.scroll_top(), 6);

        scroll.set_content_size(10, 20);
        assert_eq!(scroll.scroll_top(), 6, "no sticky scroll, no follow");
        Ok(())
    }

    #[test]
    fn setting_a_bottom_start_at_the_top() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, true);
        assert_eq!(scroll.scroll_top(), 0);

        scroll.set_sticky_start(Some(StickyStart::Bottom));
        assert_eq!(
            scroll.scroll_top(),
            6,
            "with sticky scroll on, the setter applies the start"
        );

        scroll.set_content_size(10, 20);
        assert_eq!(
            scroll.scroll_top(),
            16,
            "the applied start is not a manual scroll"
        );
        Ok(())
    }
}

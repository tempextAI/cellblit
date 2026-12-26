//! Unit scrolling for [`ScrollBoxRenderable`](super::ScrollBoxRenderable):
//! upstream `ScrollBoxRenderable.scrollBy` with a [`ScrollUnit`]
//! (`ScrollBox.ts:404-412`), which hands each axis to its bar's `scrollBy`
//! (`ScrollBar.ts:246-258`).

use crate::retained::ScrollUnit;
use crate::retained::slider::{js_max, js_min, js_round};

impl super::ScrollBoxRenderable {
    /// Move both offsets by a delta in `unit`: upstream `scrollBy({ x, y },
    /// unit)` (`ScrollBox.ts:404-412`).
    ///
    /// Each axis multiplies its delta by the unit's size: the viewport height or
    /// width for [`ScrollUnit::Viewport`], the content height or width for
    /// [`ScrollUnit::Content`], the scroll step (1 when unset) for
    /// [`ScrollUnit::Step`], and 1 for [`ScrollUnit::Absolute`]. The new offset is
    /// the old one plus that product, clamped to the scrollable range and then
    /// rounded, a half rounding up (`ScrollBar.ts:73`). No fraction is carried to
    /// the next call. The vertical axis moves first (`ScrollBox.ts:408-409`).
    ///
    /// # Differences from upstream
    ///
    /// - One scroll step serves both axes. Upstream keeps one step on each bar
    ///   (`ScrollBar.ts:36`) and the scroll box has none of its own. When the
    ///   scroll box composes real bars, the setter will forward to both.
    /// - A result that is not a finite number (a NaN delta or step) leaves that
    ///   axis where it is. Upstream stores the NaN (`ScrollBar.ts:73`); an offset
    ///   here is a `u32` and has no NaN.
    pub fn scroll_by_unit(&mut self, delta_x: f64, delta_y: f64, unit: ScrollUnit) {
        let (content_width, content_height) = self.content_size();

        let size_y = self.unit_size(unit, self.viewport_height(), content_height);
        if let Some(top) = unit_offset(self.scroll_top, self.max_scroll_top(), size_y, delta_y) {
            self.set_scroll_top(top);
        }

        let size_x = self.unit_size(unit, self.viewport_width(), content_width);
        if let Some(left) = unit_offset(self.scroll_left, self.max_scroll_left(), size_x, delta_x) {
            self.set_scroll_left(left);
        }
    }

    /// The step that [`ScrollUnit::Step`] multiplies, shared by both axes.
    /// `None` counts as 1.
    #[must_use]
    pub const fn scroll_step(&self) -> Option<f64> {
        self.scroll_step
    }

    /// Set the step that [`ScrollUnit::Step`] multiplies, for both axes.
    pub fn set_scroll_step(&mut self, step: Option<f64>) {
        self.scroll_step = step;
    }

    /// The size one `unit` stands for on an axis whose viewport is `viewport`
    /// cells and whose content is `content` cells (`ScrollBar.ts:247-254`).
    fn unit_size(&self, unit: ScrollUnit, viewport: u32, content: u32) -> f64 {
        match unit {
            ScrollUnit::Viewport => f64::from(viewport),
            ScrollUnit::Content => f64::from(content),
            ScrollUnit::Step => self.scroll_step.unwrap_or(1.0),
            ScrollUnit::Absolute => 1.0,
        }
    }
}

/// The offset `delta` units of `size` cells past `current`, clamped to
/// `0..=max` and then rounded (`ScrollBar.ts:73`). `None` when the result is
/// not a finite number.
fn unit_offset(current: u32, max: u32, size: f64, delta: f64) -> Option<u32> {
    let target = f64::from(current) + size * delta;
    let offset = js_round(js_min(js_max(0.0, target), f64::from(max)));
    // The clamp keeps a finite result inside `0..=max`, so the cast is exact.
    offset.is_finite().then_some(offset as u32)
}

#[cfg(test)]
mod tests {
    use crate::retained::ScrollUnit;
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
                ..Default::default()
            },
        )
    }

    #[test]
    fn a_viewport_unit_moves_by_the_viewport_height() -> TestResult {
        let mut scroll = scroll_box(10, 8, 10, 40);
        scroll.scroll_by_unit(0.0, 0.5, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_top(), 4);
        scroll.scroll_by_unit(0.0, 1.0, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_top(), 12);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn a_content_unit_reaches_either_end() -> TestResult {
        let mut scroll = scroll_box(10, 8, 10, 40);
        scroll.set_scroll_top(12);
        assert_eq!(scroll.scroll_top(), 12);
        scroll.scroll_by_unit(0.0, 1.0, ScrollUnit::Content);
        assert_eq!(scroll.scroll_top(), 32);
        scroll.scroll_by_unit(0.0, -1.0, ScrollUnit::Content);
        assert_eq!(scroll.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn a_half_cell_rounds_up() -> TestResult {
        let mut scroll = scroll_box(10, 5, 10, 20);
        scroll.scroll_by_unit(0.0, 0.5, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_top(), 3);
        scroll.scroll_by_unit(0.0, -0.5, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_top(), 1);
        scroll.scroll_by_unit(0.0, -0.2, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_top(), 0);

        let mut taller = scroll_box(10, 7, 10, 20);
        taller.set_scroll_top(5);
        taller.scroll_by_unit(0.0, -0.2, ScrollUnit::Viewport);
        assert_eq!(taller.scroll_top(), 4);
        taller.scroll_by_unit(0.0, 0.2, ScrollUnit::Viewport);
        assert_eq!(taller.scroll_top(), 5);
        Ok(())
    }

    #[test]
    fn an_absolute_fraction_is_dropped_not_carried() -> TestResult {
        let mut scroll = scroll_box(10, 5, 10, 20);
        scroll.scroll_by_unit(0.0, 2.4, ScrollUnit::Absolute);
        assert_eq!(scroll.scroll_top(), 2);
        scroll.scroll_by_unit(0.0, 2.4, ScrollUnit::Absolute);
        assert_eq!(scroll.scroll_top(), 4);
        // A carried fraction would give round(7.2) = 7 here.
        scroll.scroll_by_unit(0.0, 2.4, ScrollUnit::Absolute);
        assert_eq!(scroll.scroll_top(), 6);
        Ok(())
    }

    #[test]
    fn the_step_unit_counts_one_until_a_step_is_set() -> TestResult {
        let mut scroll = scroll_box(10, 5, 10, 20);
        assert_eq!(scroll.scroll_step(), None);
        scroll.scroll_by_unit(0.0, 3.0, ScrollUnit::Step);
        assert_eq!(scroll.scroll_top(), 3);
        scroll.set_scroll_step(Some(2.0));
        assert_eq!(scroll.scroll_step(), Some(2.0));
        scroll.scroll_by_unit(0.0, 3.0, ScrollUnit::Step);
        assert_eq!(scroll.scroll_top(), 9);
        Ok(())
    }

    #[test]
    fn each_axis_uses_its_own_viewport_size() -> TestResult {
        let mut scroll = scroll_box(10, 8, 40, 40);
        scroll.scroll_by_unit(0.5, 0.25, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_left(), 5);
        assert_eq!(scroll.scroll_top(), 2);
        scroll.scroll_by_unit(0.5, 0.25, ScrollUnit::Viewport);
        assert_eq!(scroll.scroll_left(), 10);
        assert_eq!(scroll.scroll_top(), 4);
        Ok(())
    }
}

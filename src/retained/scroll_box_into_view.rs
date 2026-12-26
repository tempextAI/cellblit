//! Scroll a child into view for
//! [`ScrollBoxRenderable`](super::ScrollBoxRenderable): upstream
//! `scrollChildIntoView` (`ScrollBox.ts`:415-462).
//!
//! Written difference: upstream takes a child id, finds the child and reads
//! its screen rectangle. Here the caller passes the child's rectangle in
//! content coordinates, the same coordinates as a child's `left`/`top`.
//! Upstream translates the content by `-scrollTop` (:363), so a child's screen
//! row minus the viewport's screen row is its content row minus `scroll_top`.
//! In content coordinates the viewport is
//! `[scroll_top, scroll_top + viewport_height())` and
//! `[scroll_left, scroll_left + viewport_width())`.

use crate::retained::base::{Renderable, RenderableHandle};

/// Alignment policy for
/// [`ScrollBoxRenderable::scroll_child_into_view_with`](super::ScrollBoxRenderable::scroll_child_into_view_with),
/// [`ScrollBoxRenderable::scroll_handle_into_view`](super::ScrollBoxRenderable::scroll_handle_into_view),
/// and [`ScrollBoxRenderable::scroll_id_into_view`](super::ScrollBoxRenderable::scroll_id_into_view)
/// (GH #31 / upstream PR #1811).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScrollAlign {
    /// Scroll the smallest distance needed to reveal the child (default).
    #[default]
    Nearest,
    /// Align the child's start (top / left) edge to the viewport start plus `inset`.
    Start,
    /// Align the child's end (bottom / right) edge to the viewport end minus `inset`.
    End,
}

/// Options for scrolling a child into view (GH #31 / upstream PR #1811).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScrollIntoViewOptions {
    /// Alignment policy (`Nearest`, `Start`, or `End`).
    pub align: ScrollAlign,
    /// Margin in cells kept between the child and the viewport edge.
    pub inset: u32,
}

/// Deferred child target for post-layout `scroll_*_into_view` resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum IntoViewTarget {
    Handle(RenderableHandle),
    Id(String),
    Rect {
        left: i32,
        top: i32,
        width: u32,
        height: u32,
    },
}

/// Find a descendant's content-space `(left, top, width, height)` inside
/// `children`, stopping before descending into self-clipping nested containers
/// (such as an inner `ScrollBoxRenderable`) whose children use their own
/// coordinate space.
pub(super) fn find_child_rect(
    children: &[Box<dyn Renderable>],
    target: &IntoViewTarget,
    content_width: u32,
    content_height: u32,
) -> Option<(i32, i32, u32, u32)> {
    match target {
        IntoViewTarget::Rect {
            left,
            top,
            width,
            height,
        } => Some((*left, *top, *width, *height)),
        IntoViewTarget::Handle(handle) => find_descendant_rect(
            children,
            &|c| c.handle() == *handle,
            content_width,
            content_height,
        ),
        IntoViewTarget::Id(id) => find_descendant_rect(
            children,
            &|c| c.id() == id.as_str(),
            content_width,
            content_height,
        ),
    }
}

fn find_descendant_rect(
    children: &[Box<dyn Renderable>],
    pred: &dyn Fn(&dyn Renderable) -> bool,
    content_width: u32,
    content_height: u32,
) -> Option<(i32, i32, u32, u32)> {
    for child in children {
        if pred(child.as_ref()) {
            // Upstream PR #2201: a fragment has no geometry, so scrolling a
            // fragment itself into view (or anchoring it) does nothing.
            if child.is_fragment() {
                return None;
            }
            let st = child.state();
            let bounds = if st.width.is_none() || st.height.is_none() {
                child.paint_bounds(content_width.max(1), content_height.max(1))
            } else {
                None
            };
            let w = st.width.or_else(|| bounds.map(|b| b.width)).unwrap_or(1);
            let h = st.height.or_else(|| bounds.map(|b| b.height)).unwrap_or(1);
            return Some((st.left, st.top, w, h));
        }
        if !child.state().children.is_empty() {
            let mut cmds = Vec::new();
            child.collect_child_render_commands(&mut cmds);
            if cmds.is_empty() {
                continue;
            }
            if let Some(found) =
                find_descendant_rect(&child.state().children, pred, content_width, content_height)
            {
                return Some(found);
            }
        }
    }
    None
}

impl super::ScrollBoxRenderable {
    /// Upstream `scrollChildIntoView` (:415-462): scroll the smallest distance
    /// that shows the child rectangle `left`, `top`, `width`, `height`, given in
    /// content coordinates.
    ///
    /// Each axis uses upstream's `getNearestDelta` (:419-443). A child with
    /// both ends outside the viewport, or with no end outside, does not move
    /// it. A child smaller than the viewport scrolls until its outside end is
    /// visible. A child larger than the viewport aligns the end that is
    /// already inside. A child exactly the viewport size does not move it. The
    /// vertical delta is applied first, then the horizontal one (:459-461),
    /// through [`scroll_by`](super::ScrollBoxRenderable::scroll_by), so each
    /// offset is clamped to its range.
    pub fn scroll_child_into_view(&mut self, left: i32, top: i32, width: u32, height: u32) {
        self.scroll_child_into_view_with(
            left,
            top,
            width,
            height,
            ScrollIntoViewOptions::default(),
        );
    }

    /// Scroll a child rectangle into view using `options` (`align` and `inset`),
    /// applying immediately when laid out and re-applying after layout if the
    /// scroll box grows before paint (GH #31 / upstream PR #1811).
    pub fn scroll_child_into_view_with(
        &mut self,
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        options: ScrollIntoViewOptions,
    ) {
        self.anchor = None;
        self.pending_scroll_top = None;
        self.pending_scroll_left = None;
        self.apply_rect_into_view(left, top, width, height, options);
        let vp = self.viewport();
        let defer_y = vp.height == 0
            || self.effective_content_height() == 0
            || i64::from(top) + i64::from(height) > i64::from(self.opts.content_height);
        let defer_x = vp.width == 0
            || self.opts.content_width == 0
            || i64::from(left) + i64::from(width) > i64::from(self.opts.content_width);
        if defer_y || defer_x {
            self.pending_into_view = Some((
                IntoViewTarget::Rect {
                    left,
                    top,
                    width,
                    height,
                },
                options,
            ));
        } else {
            self.pending_into_view = None;
        }
    }

    /// Scroll the descendant identified by `handle` into view using `options`.
    ///
    /// Resolves immediately if the child and layout exist, and also resolves
    /// post-layout before paint so children added or repositioned in the same
    /// frame land cleanly with zero intermediate frames (GH #31 / PR #1811).
    pub fn scroll_handle_into_view(
        &mut self,
        handle: RenderableHandle,
        options: ScrollIntoViewOptions,
    ) {
        self.anchor = None;
        self.pending_scroll_top = None;
        self.pending_scroll_left = None;
        let target = IntoViewTarget::Handle(handle);
        if let Some((l, t, w, h)) = find_child_rect(
            &self.state.children,
            &target,
            self.opts.content_width,
            self.opts.content_height,
        ) {
            self.apply_rect_into_view(l, t, w, h, options);
        }
        self.pending_into_view = Some((target, options));
        self.mark_dirty();
    }

    /// Scroll the descendant identified by `id` into view using `options`.
    ///
    /// Resolves immediately if the child and layout exist, and also resolves
    /// post-layout before paint (GH #31 / upstream PR #1811).
    pub fn scroll_id_into_view(&mut self, id: impl Into<String>, options: ScrollIntoViewOptions) {
        self.anchor = None;
        self.pending_scroll_top = None;
        self.pending_scroll_left = None;
        let target = IntoViewTarget::Id(id.into());
        if let Some((l, t, w, h)) = find_child_rect(
            &self.state.children,
            &target,
            self.opts.content_width,
            self.opts.content_height,
        ) {
            self.apply_rect_into_view(l, t, w, h, options);
        }
        self.pending_into_view = Some((target, options));
        self.mark_dirty();
    }

    /// Apply any pending post-layout `scroll_*_into_view` request once layout
    /// is available. Returns whether a request was resolved.
    pub(super) fn apply_pending_into_view(&mut self) -> bool {
        if self.pending_into_view.is_none() {
            return false;
        }
        let vp = self.viewport();
        if vp.height == 0 && vp.width == 0 {
            return false;
        }
        let Some((target, options)) = self.pending_into_view.as_ref() else {
            return false;
        };
        let options = *options;
        let Some((l, t, w, h)) = find_child_rect(
            &self.state.children,
            target,
            self.opts.content_width,
            self.opts.content_height,
        ) else {
            return false;
        };
        self.pending_into_view = None;
        self.apply_rect_into_view(l, t, w, h, options);
        true
    }

    fn apply_rect_into_view(
        &mut self,
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        options: ScrollIntoViewOptions,
    ) {
        let padded_top = i64::from(top) + i64::from(self.padding_top);
        let viewport_top = i64::from(self.scroll_top);
        let viewport_left = i64::from(self.scroll_left);
        let vp_h = i64::from(self.viewport_height());
        let vp_w = i64::from(self.viewport_width());
        let inset = i64::from(options.inset);

        let dy = axis_delta(
            padded_top,
            padded_top + i64::from(height),
            viewport_top,
            vp_h,
            options.align,
            inset,
        );
        let dx = if self.max_scroll_left() > 0 {
            axis_delta(
                i64::from(left),
                i64::from(left) + i64::from(width),
                viewport_left,
                vp_w,
                options.align,
                inset,
            )
        } else {
            0
        };
        if dx != 0 || dy != 0 {
            self.scroll_by(to_i32(dx), to_i32(dy));
        }
    }
}

const fn axis_delta(
    element_start: i64,
    element_end: i64,
    viewport_start: i64,
    viewport_size: i64,
    align: ScrollAlign,
    inset: i64,
) -> i64 {
    if viewport_size <= 0 {
        return 0;
    }
    match align {
        ScrollAlign::Nearest => {
            if inset == 0 {
                return nearest_delta(
                    element_start,
                    element_end,
                    viewport_start,
                    viewport_start + viewport_size,
                );
            }
            let eff_inset = if inset * 2 >= viewport_size {
                viewport_size / 2
            } else {
                inset
            };
            let inner_start = viewport_start + eff_inset;
            let inner_end = viewport_start + viewport_size - eff_inset;
            let inner_size = inner_end - inner_start;
            let element_size = element_end - element_start;
            let start_outside = element_start < inner_start;
            let end_outside = element_end > inner_end;
            if start_outside && end_outside {
                0
            } else if (start_outside && element_size <= inner_size)
                || (end_outside && element_size > inner_size)
            {
                element_start - inner_start
            } else if (start_outside && element_size > inner_size)
                || (end_outside && element_size <= inner_size)
            {
                element_end - inner_end
            } else {
                0
            }
        }
        ScrollAlign::Start => {
            let target = element_start - inset;
            let clamped = if target < 0 { 0 } else { target };
            clamped - viewport_start
        }
        ScrollAlign::End => {
            let target = element_end + inset - viewport_size;
            let clamped = if target < 0 { 0 } else { target };
            clamped - viewport_start
        }
    }
}

/// Upstream `getNearestDelta` (:419-443): the signed distance that brings the
/// element `[element_start, element_end)` into the viewport
/// `[viewport_start, viewport_end)` on one axis, or 0 for no move.
const fn nearest_delta(
    element_start: i64,
    element_end: i64,
    viewport_start: i64,
    viewport_end: i64,
) -> i64 {
    let element_size = element_end - element_start;
    let viewport_size = viewport_end - viewport_start;
    let start_outside = element_start < viewport_start;
    let end_outside = element_end > viewport_end;

    if start_outside && end_outside {
        return 0;
    }
    if (start_outside && element_size < viewport_size)
        || (end_outside && element_size > viewport_size)
    {
        return element_start - viewport_start;
    }
    if (start_outside && element_size > viewport_size)
        || (end_outside && element_size < viewport_size)
    {
        return element_end - viewport_end;
    }
    0
}

/// Saturate a delta to the `i32` range that
/// [`scroll_by`](super::ScrollBoxRenderable::scroll_by) takes.
fn to_i32(delta: i64) -> i32 {
    i32::try_from(delta).unwrap_or(if delta < 0 { i32::MIN } else { i32::MAX })
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use crate::retained::{
        RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility,
    };

    type TestResult = Result<(), Box<dyn Error>>;

    /// Outer 10x5 with both bars `Never`, content `content_width`x20, scrolled
    /// to row 5, so the viewport is rows `[5, 10)` and columns `[0, 10)`.
    fn box_at_row_five(content_width: u32) -> Result<ScrollBoxRenderable, Box<dyn Error>> {
        let mut scroll = ScrollBoxRenderable::new(
            "s",
            RenderableOptions {
                width: Some(10),
                height: Some(5),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width,
                content_height: 20,
                vertical_scrollbar: ScrollbarVisibility::Never,
                horizontal_scrollbar: ScrollbarVisibility::Never,
                ..Default::default()
            },
        );
        scroll.set_scroll_top(5);
        if scroll.scroll_top() != 5 || scroll.scroll_left() != 0 {
            return Err(format!(
                "setup expected top 5 and left 0, got top {} and left {}",
                scroll.scroll_top(),
                scroll.scroll_left()
            )
            .into());
        }
        Ok(scroll)
    }

    #[test]
    fn a_short_child_below_scrolls_until_its_end_is_visible() -> TestResult {
        let mut scroll = box_at_row_five(10)?;
        assert_eq!(scroll.viewport_height(), 5);
        scroll.scroll_child_into_view(0, 12, 1, 2);
        assert_eq!(scroll.scroll_top(), 9);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn a_short_child_above_scrolls_until_its_start_is_visible() -> TestResult {
        let mut scroll = box_at_row_five(10)?;
        assert_eq!(scroll.viewport_height(), 5);
        scroll.scroll_child_into_view(0, 2, 1, 2);
        assert_eq!(scroll.scroll_top(), 2);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn a_visible_child_or_one_covering_the_viewport_does_not_move_it() -> TestResult {
        let mut scroll = box_at_row_five(10)?;
        scroll.scroll_child_into_view(0, 6, 1, 2);
        assert_eq!(scroll.scroll_top(), 5);
        assert_eq!(scroll.scroll_left(), 0);
        scroll.scroll_child_into_view(0, 3, 1, 9);
        assert_eq!(scroll.scroll_top(), 5);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn a_tall_child_aligns_the_edge_that_is_inside() -> TestResult {
        let mut scroll = box_at_row_five(10)?;
        scroll.scroll_child_into_view(0, 1, 1, 8);
        assert_eq!(scroll.scroll_top(), 4);
        scroll.set_scroll_top(5);
        assert_eq!(scroll.scroll_top(), 5);
        scroll.scroll_child_into_view(0, 7, 1, 8);
        assert_eq!(scroll.scroll_top(), 7);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn a_child_exactly_the_viewport_size_does_not_move_it() -> TestResult {
        let mut scroll = box_at_row_five(10)?;
        assert_eq!(scroll.viewport_height(), 5);
        scroll.scroll_child_into_view(0, 2, 1, 5);
        assert_eq!(scroll.scroll_top(), 5);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn both_axes_move_together() -> TestResult {
        let mut scroll = box_at_row_five(40)?;
        assert_eq!(scroll.viewport_width(), 10);
        scroll.scroll_child_into_view(12, 12, 3, 2);
        assert_eq!(scroll.scroll_top(), 9);
        assert_eq!(scroll.scroll_left(), 5);
        Ok(())
    }
}

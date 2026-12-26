//! Scroll viewport geometry and state.

use crate::renderer::Rect;

/// A scrollable viewport over content taller than the visible region.
///
/// `ScrollView` owns the *geometry and state* of a scroll region — the visible
/// rectangle, the total content height, the current vertical offset, and an
/// optional sticky header of fixed rows pinned to the top. It performs no
/// drawing itself: callers map [`ScrollView::visible_range`] onto their own
/// buffer and optionally clip to [`ScrollView::body_viewport`] (a [`Rect`]
/// usable as a scissor). This preserves the surface module's renderer-first
/// separation — geometry lives here, cells live in the demo or widget.
///
/// The offset is always kept within `0..=max_offset()`; every mutator clamps,
/// so an out-of-range request silently saturates rather than scrolling past the
/// end of the content. Sticky-header rows are counted off the top of the
/// viewport, shrinking the scrollable body by the same amount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollView {
    viewport: Rect,
    content_height: u32,
    scroll_offset: u32,
    sticky_rows: u32,
}

impl ScrollView {
    /// Create a scroll view over `content_height` content rows displayed inside
    /// `viewport`, starting scrolled to the top with no sticky header.
    #[must_use]
    pub const fn new(viewport: Rect, content_height: u32) -> Self {
        Self {
            viewport,
            content_height,
            scroll_offset: 0,
            sticky_rows: 0,
        }
    }

    /// Pin `rows` header rows to the top of the viewport. The scrollable body
    /// shrinks by `rows`; the header is *not* part of `content_height` and never
    /// scrolls. Builder-style; re-clamps the current offset to the new body.
    #[must_use]
    pub fn with_sticky_header(mut self, rows: u32) -> Self {
        self.sticky_rows = rows;
        self.scroll_offset = self.scroll_offset.min(self.max_offset());
        self
    }

    /// The full viewport rectangle (header + body).
    #[must_use]
    pub const fn viewport(&self) -> Rect {
        self.viewport
    }

    /// Total scrollable content height in rows (excludes the sticky header).
    #[must_use]
    pub const fn content_height(&self) -> u32 {
        self.content_height
    }

    /// Current vertical scroll offset, in content rows, of the body's top edge.
    #[must_use]
    pub const fn scroll_offset(&self) -> u32 {
        self.scroll_offset
    }

    /// Number of sticky header rows pinned to the top of the viewport.
    #[must_use]
    pub const fn sticky_rows(&self) -> u32 {
        self.sticky_rows
    }

    /// Number of body rows available for scrollable content (viewport height
    /// minus the sticky header). Saturates to zero when the header is taller
    /// than the viewport.
    #[must_use]
    pub const fn body_height(&self) -> u32 {
        (self.viewport.height).saturating_sub(self.sticky_rows)
    }

    /// The rectangle covering the sticky header, or `None` when there is none.
    #[must_use]
    pub fn sticky_viewport(&self) -> Option<Rect> {
        if self.sticky_rows == 0 || self.viewport.height == 0 {
            return None;
        }
        let rows = self.sticky_rows.min(self.viewport.height);
        Some(Rect::new(
            self.viewport.x,
            self.viewport.y,
            self.viewport.width,
            rows,
        ))
    }

    /// The rectangle covering the scrollable body — the scissor a caller should
    /// clip body draws to. Sits directly below the sticky header.
    #[must_use]
    pub fn body_viewport(&self) -> Rect {
        let rows = self.sticky_rows.min(self.viewport.height);
        Rect::new(
            self.viewport.x,
            self.viewport.y.saturating_add(rows),
            self.viewport.width,
            self.body_height(),
        )
    }

    /// The largest valid scroll offset — beyond it the body would show blank
    /// rows past the end of the content. Zero when the content fits.
    #[must_use]
    pub const fn max_offset(&self) -> u32 {
        self.content_height.saturating_sub(self.body_height())
    }

    /// Whether all content fits in the body without scrolling.
    #[must_use]
    pub const fn fits(&self) -> bool {
        self.content_height <= self.body_height()
    }

    /// Set the scroll offset, clamped to `0..=max_offset()`.
    pub fn set_offset(&mut self, offset: u32) {
        self.scroll_offset = offset.min(self.max_offset());
    }

    /// Scroll by a signed row delta, saturating at both ends. Positive scrolls
    /// down (toward the end of the content), negative scrolls up.
    pub fn scroll_by(&mut self, delta: i64) {
        let next = i64::from(self.scroll_offset).saturating_add(delta);
        let clamped = next.clamp(0, i64::from(self.max_offset()));
        // `clamped` is non-negative and <= max_offset (a u32), so the cast is exact.
        self.scroll_offset = u32::try_from(clamped).unwrap_or(0);
    }

    /// Scroll to the top of the content.
    pub fn scroll_to_top(&mut self) {
        self.scroll_offset = 0;
    }

    /// Scroll so the last content row sits at the bottom of the body.
    pub fn scroll_to_bottom(&mut self) {
        self.scroll_offset = self.max_offset();
    }

    /// Replace the content height (e.g. after the content grows or shrinks) and
    /// re-clamp the current offset so it stays valid.
    pub fn set_content_height(&mut self, content_height: u32) {
        self.content_height = content_height;
        self.scroll_offset = self.scroll_offset.min(self.max_offset());
    }

    /// Replace the viewport rectangle (e.g. on terminal resize) and re-clamp the
    /// current offset to the new body height.
    pub fn set_viewport(&mut self, viewport: Rect) {
        self.viewport = viewport;
        self.scroll_offset = self.scroll_offset.min(self.max_offset());
    }

    /// The half-open range `[start, end)` of content rows currently visible in
    /// the body, with `start == scroll_offset` and `end` clamped to the content.
    #[must_use]
    pub fn visible_range(&self) -> (u32, u32) {
        let start = self.scroll_offset;
        let end = start
            .saturating_add(self.body_height())
            .min(self.content_height);
        (start, end)
    }

    /// Map a content row to its absolute screen `y` inside the body, or `None`
    /// when that row is scrolled out of view. The header rows are skipped, so
    /// the first visible content row lands at `viewport.y + sticky_rows`.
    #[must_use]
    pub fn content_row_to_screen_y(&self, content_row: u32) -> Option<u32> {
        let (start, end) = self.visible_range();
        if content_row < start || content_row >= end {
            return None;
        }
        let header = self.sticky_rows.min(self.viewport.height);
        Some(self.viewport.y + header + (content_row - start))
    }

    /// Scroll progress as a whole-number percentage in `0..=100`. Reports `0`
    /// when the content fits (nothing to scroll).
    #[must_use]
    pub fn scroll_pct(&self) -> u32 {
        let max = self.max_offset();
        if max == 0 {
            return 0;
        }
        // offset <= max, so the product fits in u64 and the result is <= 100.
        ((u64::from(self.scroll_offset) * 100) / u64::from(max)) as u32
    }

    /// Compute a vertical scrollbar thumb for a track `track_height` cells tall.
    /// Returns `(thumb_offset, thumb_len)` in track-relative rows, or `None`
    /// when the content fits (no scrollbar needed) or the track is empty.
    ///
    /// The thumb length is proportional to the visible fraction (at least one
    /// cell), and its offset is proportional to the scroll progress so the thumb
    /// touches the track top at offset `0` and the track bottom at `max_offset`.
    #[must_use]
    pub fn scrollbar_thumb(&self, track_height: u32) -> Option<(u32, u32)> {
        if track_height == 0 || self.fits() {
            return None;
        }
        let total = self.content_height.max(1);
        // Thumb size ~ (body / total) of the track, clamped to [1, track_height].
        let thumb_len = ((u64::from(self.body_height()) * u64::from(track_height))
            / u64::from(total))
        .max(1)
        .min(u64::from(track_height)) as u32;
        let travel = track_height - thumb_len;
        let max = self.max_offset();
        let thumb_offset = if max == 0 {
            0
        } else {
            ((u64::from(self.scroll_offset) * u64::from(travel)) / u64::from(max)) as u32
        };
        Some((thumb_offset, thumb_len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(h: u32, content: u32) -> ScrollView {
        ScrollView::new(Rect::new(0, 0, 40, h), content)
    }

    #[test]
    fn new_starts_at_top_with_no_header() {
        let v = view(10, 100);
        assert_eq!(v.scroll_offset(), 0);
        assert_eq!(v.sticky_rows(), 0);
        assert_eq!(v.body_height(), 10);
        assert_eq!(v.visible_range(), (0, 10));
    }

    #[test]
    fn max_offset_leaves_a_full_body_visible() {
        // 100 rows of content, 10-row body => last page starts at 90.
        let v = view(10, 100);
        assert_eq!(v.max_offset(), 90);
        let (start, end) = {
            let mut v = v;
            v.scroll_to_bottom();
            v.visible_range()
        };
        assert_eq!((start, end), (90, 100));
    }

    #[test]
    fn set_offset_clamps_to_max() {
        let mut v = view(10, 100);
        v.set_offset(10_000);
        assert_eq!(v.scroll_offset(), 90);
        assert_eq!(v.scroll_pct(), 100);
    }

    #[test]
    fn scroll_by_saturates_both_ends() {
        let mut v = view(10, 100);
        v.scroll_by(-5); // already at top
        assert_eq!(v.scroll_offset(), 0);
        v.scroll_by(40);
        assert_eq!(v.scroll_offset(), 40);
        v.scroll_by(i64::MAX); // would overflow without saturation
        assert_eq!(v.scroll_offset(), 90);
        v.scroll_by(i64::MIN);
        assert_eq!(v.scroll_offset(), 0);
    }

    #[test]
    fn fitting_content_never_scrolls() {
        let mut v = view(20, 5);
        assert!(v.fits());
        assert_eq!(v.max_offset(), 0);
        v.scroll_by(100);
        assert_eq!(v.scroll_offset(), 0);
        assert_eq!(v.scroll_pct(), 0);
        assert_eq!(v.scrollbar_thumb(10), None);
    }

    #[test]
    fn sticky_header_shrinks_the_body() {
        // 14-row viewport, 2 sticky rows => 12-row body (matches 32_sticky_scroll).
        let v = view(14, 40).with_sticky_header(2);
        assert_eq!(v.sticky_rows(), 2);
        assert_eq!(v.body_height(), 12);
        assert_eq!(v.max_offset(), 28);
        assert_eq!(v.sticky_viewport(), Some(Rect::new(0, 0, 40, 2)));
        assert_eq!(v.body_viewport(), Rect::new(0, 2, 40, 12));
    }

    #[test]
    fn header_taller_than_viewport_yields_zero_body() {
        let v = ScrollView::new(Rect::new(0, 0, 40, 3), 40).with_sticky_header(5);
        assert_eq!(v.body_height(), 0);
        // With no body, every content row is "below the fold": max offset == all content.
        assert_eq!(v.max_offset(), 40);
        // Sticky region is clamped to the viewport height.
        assert_eq!(v.sticky_viewport(), Some(Rect::new(0, 0, 40, 3)));
    }

    #[test]
    fn content_row_maps_to_screen_y_below_header() {
        let mut v = ScrollView::new(Rect::new(4, 1, 40, 14), 40).with_sticky_header(2);
        v.set_offset(10);
        // First visible content row (10) lands just below the 2-row header.
        assert_eq!(v.content_row_to_screen_y(10), Some(1 + 2));
        assert_eq!(v.content_row_to_screen_y(11), Some(1 + 2 + 1));
        // Rows outside the visible window map to None.
        assert_eq!(v.content_row_to_screen_y(9), None);
        assert_eq!(v.content_row_to_screen_y(10 + 12), None);
    }

    #[test]
    fn set_content_height_reclamps_offset() {
        let mut v = view(10, 100);
        v.scroll_to_bottom();
        assert_eq!(v.scroll_offset(), 90);
        v.set_content_height(20); // content shrank; max offset now 10
        assert_eq!(v.scroll_offset(), 10);
    }

    #[test]
    fn set_viewport_reclamps_offset() {
        let mut v = view(10, 100);
        v.scroll_to_bottom(); // offset 90
        v.set_viewport(Rect::new(0, 0, 40, 50)); // taller body => max offset 50
        assert_eq!(v.scroll_offset(), 50);
    }

    #[test]
    fn scrollbar_thumb_spans_track_proportionally() -> Result<(), &'static str> {
        let mut v = view(10, 100); // body 10 / content 100 => 1/10 of track
        let track = 20;
        let (top_off, top_len) = v
            .scrollbar_thumb(track)
            .ok_or("expected scrollbar thumb at top")?;
        assert_eq!(top_off, 0); // at top
        assert_eq!(top_len, 2); // 10/100 * 20 = 2
        v.scroll_to_bottom();
        let (bot_off, bot_len) = v
            .scrollbar_thumb(track)
            .ok_or("expected scrollbar thumb at bottom")?;
        assert_eq!(bot_len, 2);
        assert_eq!(bot_off, track - bot_len); // thumb touches the track bottom
        assert_ne!(top_off, bot_off);
        Ok(())
    }

    #[test]
    fn scrollbar_thumb_is_at_least_one_cell() -> Result<(), &'static str> {
        // Huge content, tiny body => proportional thumb would round to 0.
        let mut v = view(1, 100_000);
        let (top_off, len) = v
            .scrollbar_thumb(10)
            .ok_or("expected scrollbar thumb for overflowing content")?;
        assert_eq!(top_off, 0);
        assert_eq!(len, 1);
        assert_eq!(v.scrollbar_thumb(0), None);
        v.scroll_to_bottom();
        assert_eq!(v.scrollbar_thumb(10), Some((9, 1)));
        Ok(())
    }
}

//! The scroll bars of [`ScrollBoxRenderable`](super::ScrollBoxRenderable),
//! drawn with [`ScrollBarRenderable`] as upstream composes them
//! (`ScrollBox.ts`). The thumb is upstream's
//! half-cell slider in `#9a9ea3` on a filled `#252527` track, unless the
//! box's colors say otherwise.
//!
//! The box keeps its own geometry: the vertical bar is the column after the
//! viewport, the horizontal bar the row below it, and the corner cell stays
//! empty (retained scroll boxes do not require an external Flexbox layout pass).
//!
//! # Differences from upstream
//!
//! The bars are built for each frame from the current sizes, scroll size
//! first. Upstream keeps them alive and sets the viewport size while the
//! content is not yet measured, so its slider keeps a view-port size of
//! 0.01 and draws a thumb of one half cell until the viewport size changes.
//! Here the thumb always follows the slider rule of `Slider.ts`.

use crate::buffer::OptimizedBuffer;
use crate::retained::base::{Renderable, RenderableOptions};
use crate::retained::scroll_bar::{ScrollBarOptions, ScrollBarRenderable, ScrollBarTrackOptions};
use crate::retained::slider::SliderOrientation;

/// Where a bar goes and what it shows, in cells.
struct BarPlace {
    orientation: SliderOrientation,
    left: i32,
    top: i32,
    length: u32,
    scroll_size: u32,
    viewport_size: u32,
    position: u32,
}

impl super::ScrollBoxRenderable {
    /// Draw the scroll bars over the frame, outside the viewport.
    pub(super) fn render_scrollbars(&self, buffer: &mut OptimizedBuffer) {
        let viewport = self.viewport();
        if viewport.show_vertical && viewport.height > 0 {
            self.bar(BarPlace {
                orientation: SliderOrientation::Vertical,
                left: self.state.left.saturating_add_unsigned(viewport.width),
                top: self.state.top,
                length: viewport.height,
                scroll_size: self.effective_content_height(),
                viewport_size: viewport.height,
                position: self.scroll_top,
            })
            .render(buffer, 0.0);
        }
        if viewport.show_horizontal && viewport.width > 0 {
            self.bar(BarPlace {
                orientation: SliderOrientation::Horizontal,
                left: self.state.left,
                top: self.state.top.saturating_add_unsigned(viewport.height),
                length: viewport.width,
                scroll_size: self.opts.content_width,
                viewport_size: viewport.width,
                position: self.scroll_left,
            })
            .render(buffer, 0.0);
        }
    }

    /// A shown bar one cell thick at `place`, in the box's colors.
    fn bar(&self, place: BarPlace) -> ScrollBarRenderable {
        let (width, height) = match place.orientation {
            SliderOrientation::Vertical => (1, place.length),
            SliderOrientation::Horizontal => (place.length, 1),
        };
        let mut track = ScrollBarTrackOptions::new();
        track.foreground_color = self.opts.scrollbar_color;
        track.background_color = self.opts.scrollbar_track_color;
        let mut bar = ScrollBarRenderable::new(
            ScrollBarOptions::new(place.orientation)
                .with_renderable(RenderableOptions {
                    left: place.left,
                    top: place.top,
                    width: Some(width),
                    height: Some(height),
                    ..RenderableOptions::default()
                })
                .with_track_options(track),
        );
        // Scroll size first: a new bar's slider has a range of 0, so a
        // viewport size set first would clamp to 0.01 (the upstream defect
        // in the module documentation).
        bar.set_scroll_size(f64::from(place.scroll_size));
        bar.set_viewport_size(f64::from(place.viewport_size));
        bar.set_scroll_position(f64::from(place.position));
        // The box decides when a bar shows (`ScrollbarVisibility`), so the
        // bar's own size rule does not hide it.
        bar.set_visible(true);
        bar
    }
}

#[cfg(test)]
mod tests {
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::color::Rgba;
    use crate::retained::TextRenderable;
    use crate::retained::base::{Renderable, RenderableOptions};
    use crate::retained::scroll_box::{ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility};

    /// Upstream's default thumb color, `#9a9ea3`.
    const THUMB: Rgba = Rgba::from_rgb_hex(0x9a9ea3);
    /// Upstream's default track color, `#252527`.
    const TRACK: Rgba = Rgba::from_rgb_hex(0x252527);

    /// A `width`x`height` box over `rows` rows labelled `r00`, `r01`, ...,
    /// each `content_width` cells wide, with a vertical bar on `Auto`.
    fn labelled(width: u32, height: u32, content_width: u32, rows: u32) -> ScrollBoxRenderable {
        let mut scroll = ScrollBoxRenderable::new(
            "scroll",
            RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width,
                content_height: rows,
                ..Default::default()
            },
        );
        for row in 0..rows {
            scroll.add(Box::new(TextRenderable::new(
                format!("r{row:02}"),
                format!("r{row:02}"),
                RenderableOptions {
                    top: row as i32,
                    fg: Some(Rgba::WHITE),
                    ..Default::default()
                },
            )));
        }
        scroll
    }

    fn frame_of(scroll: &ScrollBoxRenderable, width: u32, height: u32) -> OptimizedBuffer {
        let mut frame = OptimizedBuffer::new(width, height);
        scroll.render_recursive(&mut frame, 0.0);
        frame
    }

    /// The glyph, foreground and background of a cell; a blank cell reads
    /// as a space.
    fn cell(frame: &OptimizedBuffer, x: u32, y: u32) -> Option<(char, Rgba, Rgba)> {
        frame.get(x, y).map(|cell| {
            let glyph = match cell.content {
                CellContent::Char(c) => c,
                _ => ' ',
            };
            (glyph, cell.fg, cell.bg)
        })
    }

    /// The glyph and background of a cell; the foreground of a blank track
    /// cell is not drawn.
    fn blank(frame: &OptimizedBuffer, x: u32, y: u32) -> Option<(char, Rgba)> {
        cell(frame, x, y).map(|(glyph, _, bg)| (glyph, bg))
    }

    fn row_text(frame: &OptimizedBuffer, y: u32, width: u32) -> String {
        (0..width)
            .map(|x| cell(frame, x, y).map_or(' ', |(glyph, _, _)| glyph))
            .collect()
    }

    /// B1: a 12x12 box over 30 rows at offset 18 draws the vertical bar as
    /// upstream does after the resize in case D: track on rows 0 to 6, a
    /// lower half on row 7 and full cells on rows 8 to 11.
    #[test]
    fn the_vertical_bar_matches_upstream_after_a_resize() {
        let mut scroll = labelled(12, 12, 10, 30);
        scroll.set_scroll_top(18);
        let frame = frame_of(&scroll, 12, 12);

        for row in 0..7 {
            assert_eq!(
                blank(&frame, 11, row),
                Some((' ', TRACK)),
                "track row {row}"
            );
        }
        assert_eq!(cell(&frame, 11, 7), Some(('\u{2584}', THUMB, TRACK)));
        for row in 8..12 {
            assert_eq!(
                cell(&frame, 11, row),
                Some(('\u{2588}', THUMB, TRACK)),
                "thumb row {row}"
            );
        }
        for row in 0..12 {
            let label = format!("r{:02}", row + 18);
            assert_eq!(
                row_text(&frame, row, 10).trim_end(),
                label,
                "content row {row}"
            );
        }
    }

    /// B2: content that grows past the view gets the thumb of the slider
    /// rule, 2 half cells for 6 rows of 30. Upstream draws 1 half cell here,
    /// from a view-port size clamped at the first layout.
    #[test]
    fn a_thumb_follows_content_that_grows_past_the_view() {
        let mut scroll = labelled(12, 6, 10, 4);
        frame_of(&scroll, 12, 6);
        scroll.set_content_size(10, 30);
        let frame = frame_of(&scroll, 12, 6);

        assert_eq!(cell(&frame, 11, 0), Some(('\u{2588}', THUMB, TRACK)));
        for row in 1..6 {
            assert_eq!(
                blank(&frame, 11, row),
                Some((' ', TRACK)),
                "track row {row}"
            );
        }
    }

    /// B3: the horizontal bar on the row below the viewport, in half cells
    /// on the track, at both ends of a 20-column content in 11 columns. The
    /// corner cell is not drawn.
    #[test]
    fn the_horizontal_bar_uses_half_cells_on_its_row() {
        let mut scroll = labelled(12, 6, 20, 30);
        scroll.set_horizontal_scrollbar(ScrollbarVisibility::Auto);

        let frame = frame_of(&scroll, 12, 6);
        for column in 0..6 {
            assert_eq!(
                cell(&frame, column, 5),
                Some(('\u{2588}', THUMB, TRACK)),
                "left 0, column {column}"
            );
        }
        for column in 6..11 {
            assert_eq!(
                blank(&frame, column, 5),
                Some((' ', TRACK)),
                "left 0, column {column}"
            );
        }
        assert_eq!(
            cell(&frame, 11, 5),
            cell(&OptimizedBuffer::new(12, 6), 11, 5),
            "the corner"
        );

        scroll.set_scroll_left(9);
        let frame = frame_of(&scroll, 12, 6);
        for column in 0..5 {
            assert_eq!(
                blank(&frame, column, 5),
                Some((' ', TRACK)),
                "left 9, column {column}"
            );
        }
        for column in 5..11 {
            assert_eq!(
                cell(&frame, column, 5),
                Some(('\u{2588}', THUMB, TRACK)),
                "left 9, column {column}"
            );
        }
    }

    /// GH #39: A 1,000-row ScrollBox with a 40-row viewport produces identical
    /// output with culling on and off at top and bottom, while skipping render
    /// calls for offscreen children when culling is enabled.
    #[test]
    fn viewport_culling_matches_unculled_output_and_skips_offscreen_children() {
        use std::cell::Cell as StdCell;
        use std::rc::Rc;

        use crate::retained::base::{RenderableState, options_to_state};

        #[derive(Debug)]
        struct CountingRow {
            state: RenderableState,
            label: String,
            renders: Rc<StdCell<usize>>,
        }

        impl Renderable for CountingRow {
            fn state(&self) -> &RenderableState {
                &self.state
            }
            fn state_mut(&mut self) -> &mut RenderableState {
                &mut self.state
            }
            fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
                self.renders.set(self.renders.get() + 1);
                if let (Ok(x), Ok(y)) = (
                    u32::try_from(self.state.left),
                    u32::try_from(self.state.top),
                ) {
                    buffer.draw_text(x, y, &self.label, crate::style::Style::fg(Rgba::WHITE));
                }
            }
        }

        let rows: u32 = 1_000;
        let viewport_h: u32 = 40;
        let width: u32 = 40;
        let renders = Rc::new(StdCell::new(0usize));

        let mut scroll = ScrollBoxRenderable::new(
            "big-scroll",
            RenderableOptions {
                width: Some(width),
                height: Some(viewport_h),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width: width - 1,
                content_height: rows,
                ..Default::default()
            },
        );
        assert!(scroll.viewport_culling(), "culling must be on by default");
        for row in 0..rows {
            let mut state = options_to_state(RenderableOptions {
                left: 0,
                top: row as i32,
                width: Some(width - 1),
                height: Some(1),
                ..Default::default()
            });
            state.id = format!("row-{row:04}");
            scroll.add(Box::new(CountingRow {
                state,
                label: format!("line-{row:04}"),
                renders: Rc::clone(&renders),
            }));
        }

        for offset in [0u32, 480u32, rows - viewport_h] {
            scroll.set_scroll_top(offset);

            scroll.set_viewport_culling(true);
            renders.set(0);
            let culled = frame_of(&scroll, width, viewport_h);
            let culled_renders = renders.get();

            scroll.set_viewport_culling(false);
            renders.set(0);
            let unculled = frame_of(&scroll, width, viewport_h);
            let unculled_renders = renders.get();

            assert_eq!(
                culled_renders, viewport_h as usize,
                "offset {offset}: only visible rows should render when culled"
            );
            assert_eq!(
                unculled_renders, rows as usize,
                "negative control at offset {offset}: unculled path must render every row"
            );
            for y in 0..viewport_h {
                assert_eq!(
                    row_text(&culled, y, width),
                    row_text(&unculled, y, width),
                    "output differed at offset {offset}, row {y}"
                );
            }
        }
    }

    /// GH #39 regression checks:
    /// 1. Wide underlined glyphs straddling `vx0` and `vx1` clip identically
    ///    to unculled rendering (exact cell content, colors, and attributes).
    /// 2. Legacy `TextRenderable::new` whose content overflows explicit
    ///    `width`/`height` is not falsely culled when scrolled past its box.
    /// 3. Repeated culled renders with pooled multi-codepoint graphemes stay
    ///    identical to unculled renders without leaking orphan records.
    #[test]
    fn viewport_culling_handles_wide_edge_glyphs_and_overflowing_legacy_text() {
        use crate::retained::TextRenderable;

        let width: u32 = 12;
        let height: u32 = 4;
        let mut scroll = ScrollBoxRenderable::new(
            "edge-scroll",
            RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width: 30,
                content_height: 10,
                vertical_scrollbar: ScrollbarVisibility::Never,
                horizontal_scrollbar: ScrollbarVisibility::Never,
                ..Default::default()
            },
        );
        // Wide underlined glyphs straddling vx0=4 (starts at col 3) and
        // vx1=16 (starts at col 15), plus a pooled ZWJ emoji on row 2.
        scroll.add(Box::new(TextRenderable::new(
            "wide-edges",
            "   \u{6f22}abcdefghij\u{6f22}Z",
            RenderableOptions {
                left: 0,
                top: 0,
                fg: Some(Rgba::WHITE),
                underline: true,
                ..Default::default()
            },
        )));
        // Legacy TextRenderable whose explicit box (5x1) is smaller than its text.
        scroll.add(Box::new(TextRenderable::new(
            "overflow-legacy",
            "0123456789\nsecond-line",
            RenderableOptions {
                left: 0,
                top: 1,
                width: Some(5),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
        scroll.add(Box::new(TextRenderable::new(
            "zwj-row",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466} ok",
            RenderableOptions {
                left: 4,
                top: 3,
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));

        for (scroll_left, scroll_top) in [(4u32, 0u32), (6u32, 0u32), (0u32, 2u32)] {
            scroll.set_scroll_left(scroll_left);
            scroll.set_scroll_top(scroll_top);

            scroll.set_viewport_culling(true);
            let mut culled = frame_of(&scroll, width, height);
            for _ in 0..4 {
                culled = frame_of(&scroll, width, height);
            }
            scroll.set_viewport_culling(false);
            let unculled = frame_of(&scroll, width, height);

            for y in 0..height {
                for x in 0..width {
                    let c = culled.get(x, y);
                    let u = unculled.get(x, y);
                    assert_eq!(
                        c.map(|cell| (cell.content, cell.fg, cell.bg, cell.attributes)),
                        u.map(|cell| (cell.content, cell.fg, cell.bg, cell.attributes)),
                        "cell ({x}, {y}) differed at scroll=({scroll_left}, {scroll_top})"
                    );
                }
            }
        }

        // Verify overflowing legacy text actually drew at scroll=(6, 0) and (0, 2).
        scroll.set_viewport_culling(true);
        scroll.set_scroll_left(6);
        scroll.set_scroll_top(0);
        let right_frame = frame_of(&scroll, width, height);
        assert!(row_text(&right_frame, 1, width).starts_with("6789"));

        scroll.set_scroll_left(0);
        scroll.set_scroll_top(2);
        let below_frame = frame_of(&scroll, width, height);
        assert!(row_text(&below_frame, 0, width).starts_with("second-line"));
    }
}

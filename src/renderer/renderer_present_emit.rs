use super::renderer_present::{CellPaint, PresentOutcome};
use super::{
    AnsiWriter, DirtyRegion, FrameSideband, LinkPool, OptimizedBuffer, Rect, Renderer, SplitFooter,
    Write, frame_emits_nothing, io, row_shift,
};

/// Whether buffer row `row` (shifted by `row_origin` in split-footer mode)
/// falls inside any reserved inline graphics rectangle.
fn row_overlaps_reserved(row: u32, row_origin: u32, reserved: &[Rect]) -> bool {
    if reserved.is_empty() {
        return false;
    }
    let term_row = row.saturating_add(row_origin);
    reserved.iter().any(|rect| {
        !rect.is_empty() && term_row >= rect.y && term_row < rect.y.saturating_add(rect.height)
    })
}

/// Whether `region` (in buffer coordinates, shifted vertically by `row_origin`)
/// shares at least one cell with `rect`.
const fn dirty_region_overlaps_rect(region: DirtyRegion, row_origin: u32, rect: Rect) -> bool {
    if region.width == 0 || region.height == 0 || rect.is_empty() {
        return false;
    }
    let reg_x2 = region.x.saturating_add(region.width);
    let reg_y = region.y.saturating_add(row_origin);
    let reg_y2 = reg_y.saturating_add(region.height);
    let rect_x2 = rect.x.saturating_add(rect.width);
    let rect_y2 = rect.y.saturating_add(rect.height);
    region.x < rect_x2 && rect.x < reg_x2 && reg_y < rect_y2 && rect.y < reg_y2
}

/// Whether any dirty region in an incremental diff touches any reserved inline
/// graphics rectangle.
fn diff_overlaps_reserved(
    dirty_regions: &[DirtyRegion],
    row_origin: u32,
    reserved: &[Rect],
) -> bool {
    if reserved.is_empty() || dirty_regions.is_empty() {
        return false;
    }
    dirty_regions.iter().any(|&region| {
        reserved
            .iter()
            .any(|&rect| dirty_region_overlaps_rect(region, row_origin, rect))
    })
}

impl Renderer {
    /// Bring the emitted-byte policy in line with the terminal's capabilities.
    ///
    /// Returns the color tier to emit. Hyperlink support is taken from the
    /// capability flag alone — `COLORTERM` travels over ssh and says nothing
    /// about OSC 8 (upstream PR #879) — while the scheme allowlist is left to
    /// the application, which owns [`LinkPool::policy_mut`].
    ///
    /// A capability change also sets `force_redraw`, so switching hyperlinks
    /// off strips the links already on screen on the very next frame.
    pub(super) fn sync_output_policy(&mut self) -> crate::ansi::ColorMode {
        let caps = self.terminal.capabilities();
        let color_mode = crate::ansi::ColorMode::from(caps.color);
        let hyperlinks = caps.hyperlinks;
        self.link_pool.policy_mut().set_enabled(hyperlinks);
        color_mode
    }

    /// Replan the changed rows as one ICH, DCH, ECH, or EL sequence each,
    /// where a sequence is strictly cheaper than the cell rewrites it would
    /// displace.
    ///
    /// Rows overlapping any rectangle in `reserved_regions` skip row transforms
    /// so horizontal shifts and line erases cannot tear inline images.
    ///
    /// The front buffer's row is left in the state the terminal reaches after
    /// the sequence, and the row's dirty regions are rebuilt from the shifted
    /// buffers with the cells the operation manufactured kept dirty, so the
    /// plan's bytes and the remaining cell rewrites together reproduce the
    /// frame. A row with no accepted plan keeps the untouched diff.
    pub(super) fn plan_row_transforms(&mut self, reserved_regions: &[Rect], row_origin: u32) {
        let supports_line_edit = self.terminal.capabilities().supports_line_edit;
        if !self.scroll_optimization
            || !supports_line_edit
            || self.cached_diff.changed_cells.is_empty()
        {
            return;
        }
        row_shift::changed_rows_into(
            &self.cached_diff.changed_cells,
            &mut self.row_shift_scratch.rows,
        );
        row_shift::detect_into(
            &self.front_buffer,
            &self.back_buffer,
            &self.row_shift_scratch.rows,
            supports_line_edit,
            &mut self.row_shift_scratch.plans,
        );
        let width = self.width as usize;
        let blank = crate::cell::Cell::clear(self.background);
        self.pending_row_plans.clear();
        for idx in 0..self.row_shift_scratch.plans.len() {
            let plan = self.row_shift_scratch.plans[idx];
            // The plan carries the capability it was detected under; without
            // the sequences the row keeps its byte-identical cell rewrite.
            if !plan.supports_line_edit {
                continue;
            }
            if row_overlaps_reserved(plan.row, row_origin, reserved_regions) {
                continue;
            }
            let base = plan.row as usize * width;
            if base + width > self.front_buffer.cells().len() {
                continue;
            }
            let front = self.front_buffer.cells_mut();
            let back = self.back_buffer.cells();
            plan.apply(
                &mut front[base..base + width],
                &back[base..base + width],
                blank,
                &mut self.grapheme_pool,
            );
            row_shift::regions_into(
                &front[base..base + width],
                &back[base..base + width],
                &plan,
                &mut self.row_shift_scratch.rebuilt,
            );
            self.cached_diff
                .dirty_regions
                .retain(|region| region.y != plan.row);
            self.cached_diff
                .dirty_regions
                .extend_from_slice(&self.row_shift_scratch.rebuilt);
            self.pending_row_plans.push(plan);
        }
    }

    /// Present using diff detection.
    pub(super) fn present_diff(
        &mut self,
        sideband: Option<FrameSideband>,
    ) -> io::Result<PresentOutcome> {
        if self.verify_frame_diff
            && let Err(error) = self.verify_diff_matches_back_buffer()
        {
            // `front_buffer` may already hold scroll or row transforms that
            // were never emitted to the terminal; disarm pending edits and
            // force a full repaint on the next present so state never drifts.
            self.pending_scroll = None;
            self.pending_row_plans.clear();
            self.manual_dirty_regions.clear();
            self.force_redraw = true;
            return Err(error);
        }
        // Resolve `on_full_repaint` before checking whether the frame emits
        // nothing: an incremental diff that touches any reserved inline
        // graphics rectangle promotes `on_full_repaint` after cells so the
        // image is restored automatically, while an unrelated or empty diff
        // drops `on_full_repaint` so unchanged inline images emit zero bytes.
        let row_origin = self.footer_rows_after_prefix().map_or(0, |(top, _)| top);
        let sideband = sideband.and_then(|sb| {
            let overlaps = diff_overlaps_reserved(
                &self.cached_diff.dirty_regions,
                row_origin,
                sb.reserved_regions(),
            );
            if overlaps {
                Some(sb.into_with_full_repaint())
            } else {
                sb.into_diff_only()
            }
        });

        // A frame that changes nothing and carries nothing emits nothing.
        // Without this it still costs a cursor home, a reset, a write and a
        // flush; at 120 fps incremental relayout, that would be continuous
        // terminal traffic with nothing to show for it.
        //
        // Skipping is safe precisely because nothing is written. The cursor
        // home exists to resynchronize the writer's tracked position against a
        // terminal cursor left elsewhere, and the next frame that draws emits
        // its own. Manual dirty regions have already been folded into
        // `dirty_regions` by `append_manual_dirty_regions`, so injected damage
        // still draws. A row plan that covers the whole difference (a cleared
        // line) leaves the diff with no dirty cells and is still pending, which
        // is why its own check comes first.
        if self.pending_scroll.is_none()
            && self.pending_row_plans.is_empty()
            && !self
                .split
                .as_ref()
                .is_some_and(SplitFooter::has_pending_output)
            && self.cached_diff.dirty_regions.is_empty()
        {
            if frame_emits_nothing(&self.cached_diff.dirty_regions, sideband.as_ref()) {
                self.last_written_frame_bytes = 0;
                return Ok(PresentOutcome::Written);
            }
            // A sideband restores its own cursor. An unnecessary home and
            // reset would defer a payload that exactly fits a quiet frame forever.
            self.scratch_buffer.clear();
            return self.emit_or_drop_frame(sideband, false);
        }

        let scroll_bytes = if let Some(plan) = self.pending_scroll.take() {
            let mut buf = [0u8; 32];
            let mut cursor = io::Cursor::new(&mut buf[..]);
            plan.write(&mut cursor)?;
            let len = cursor.position() as usize;
            Some((buf, len))
        } else {
            None
        };
        let scroll = scroll_bytes
            .as_ref()
            .map_or(&[][..], |(buf, len)| &buf[..*len]);
        let outcome = self.emit_cell_frame(CellPaint::Diff(scroll), sideband);
        if !matches!(outcome, Ok(PresentOutcome::Written)) && !self.pending_row_plans.is_empty() {
            self.force_redraw = true;
        }
        self.pending_row_plans.clear();
        outcome
    }

    pub(super) fn paint_diff_cells(&self, writer: &mut AnsiWriter<io::Sink>) {
        // A retry needs the same row transforms as the original encoding.
        for plan in &self.pending_row_plans {
            plan.write(writer);
        }
        Self::emit_diff_cells(
            writer,
            &self.cached_diff.dirty_regions,
            &self.back_buffer,
            &self.grapheme_pool,
            &self.link_pool,
        );
    }

    /// Emit ANSI for every changed, non-continuation cell in the dirty regions.
    ///
    /// Each emitted cell is preceded by an explicit cursor move and advances
    /// the writer's tracked column by its full display width, so rows mixing
    /// double-width and single-width content reposition correctly (upstream
    /// #1296: correct frame buffer, corrupted emitted row).
    ///
    /// After a write that reaches the final column the writer's tracked column
    /// exceeds the real cursor position (terminals hold the cursor at the last
    /// column in pending-wrap state), so before any further output the cursor
    /// is resynchronized to column 0, which both the tracked and the real
    /// cursor reach identically.
    pub(super) fn emit_diff_cells<W: Write>(
        writer: &mut AnsiWriter<W>,
        regions: &[DirtyRegion],
        buffer: &OptimizedBuffer,
        grapheme_pool: &crate::grapheme_pool::GraphemePool,
        link_pool: &LinkPool,
    ) {
        let width = buffer.width();
        // Row of a pending cursor resync after a last-column write.
        let mut resync_row: Option<u32> = None;
        for region in regions {
            if region.width == 0 || region.height == 0 {
                continue;
            }
            for row in 0..region.height {
                let y = region.y + row;
                for col in 0..region.width {
                    let x = region.x + col;
                    let Some(cell) = buffer.get(x, y) else {
                        continue;
                    };
                    // Skip continuation cells - they don't produce output
                    if cell.is_continuation() {
                        continue;
                    }
                    if let Some(sync_y) = resync_row.take() {
                        // A column-0 target is safe without resync: a relative
                        // move left clamps at the margin, landing on column 0
                        // from either the tracked or the real position.
                        if x != 0 {
                            writer.move_cursor(sync_y, 0);
                        }
                    }
                    // Always move cursor to exact position before writing
                    // This ensures correct positioning even when continuation cells are skipped
                    writer.move_cursor(y, x);
                    let url = if link_pool.is_empty() {
                        None
                    } else {
                        cell.attributes.link_id().and_then(|id| link_pool.get(id))
                    };
                    let columns =
                        writer.write_cell_with_pool_and_link_width(cell, grapheme_pool, url);
                    if x.saturating_add(columns) >= width {
                        resync_row = Some(y);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod verify_diff_tests {
    use super::*;
    use crate::renderer::{Rect, scroll};
    use crate::style::Style;

    #[test]
    fn verify_diff_catches_stale_diff_and_continuation_only_region_and_recovers_state() {
        let mut renderer =
            Renderer::new_unmanaged_with_writer(8, 2, Box::new(io::sink())).expect("renderer");
        renderer.set_verify_frame_diff(true);

        // Present initial frame with a wide glyph at (0, 0)..(1, 0).
        renderer.buffer().draw_text(0, 0, "中AB", Style::NONE);
        renderer.present().expect("initial full frame");

        // Replace with another wide glyph at (0, 0)..(1, 0) and verify valid diff passes.
        renderer.buffer().draw_text(0, 0, "日AB", Style::NONE);
        renderer.present().expect("wide glyph replacement verifies");

        // Negative control 1: continuation-only dirty region (missing wide head cell)
        // must fail verification because `emit_diff_cells` skips continuation cells.
        renderer.back_buffer.draw_text(0, 0, "漢AB", Style::NONE);
        renderer.cached_diff.dirty_regions.clear();
        renderer
            .cached_diff
            .dirty_regions
            .push(DirtyRegion::new(1, 0, 1, 1));
        let err = renderer
            .verify_diff_matches_back_buffer()
            .expect_err("continuation-only dirty region must fail verification");
        assert!(err.to_string().contains("(0, 0)"));

        // Negative control 2: empty dirty_regions while back_buffer differs and
        // pending_scroll/manual_dirty_regions are armed must fail present_diff,
        // disarm pending edits, set force_redraw = true, and recover on next present().
        renderer.cached_diff.dirty_regions.clear();
        renderer.manual_dirty_regions.push(Rect::new(0, 0, 8, 1));
        renderer.pending_scroll = Some(scroll::ScrollPlan {
            top: 0,
            bottom: 1,
            lines: 1,
            up: true,
            vacated_top: 1,
        });
        let err = renderer
            .present_diff(None)
            .expect_err("desynced diff must fail present_diff");
        assert!(err.to_string().contains("(0, 0)"));
        assert!(
            renderer.force_redraw,
            "verification failure must force next full redraw"
        );
        assert!(renderer.pending_scroll.is_none());
        assert_eq!(renderer.pending_row_plans.len(), 0);
        assert_eq!(renderer.manual_dirty_regions, []);

        // Recovery: the very next present() repaints cleanly without error.
        renderer.buffer().draw_text(0, 0, "漢AB", Style::NONE);
        renderer
            .present()
            .expect("recovery present succeeds via full redraw");
    }
}

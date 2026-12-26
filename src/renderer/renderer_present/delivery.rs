use super::super::{
    AnsiWriter, DEFAULT_MAX_FRAME_BYTES, FrameDroppedEvent, FrameSideband, Instant,
    PlacementReport, Renderer, SplitFooter, fnv1a_bytes, io, park_split_footer_cursor, sequences,
    stage_frame_bytes_into, write_frame_output_with_stage,
};
use super::{CellPaint, PresentOutcome};

fn sync_bytes(synchronized: bool) -> usize {
    if synchronized {
        sequences::sync::BEGIN.len() + sequences::sync::END.len()
    } else {
        0
    }
}

impl Renderer {
    /// Verify that applying `cached_diff.dirty_regions` onto the already-shifted
    /// `front_buffer` reproduces `back_buffer` cell-for-cell (GH #40 / upstream
    /// PR #1783).
    ///
    /// Operates directly on raw cell slices to match [`emit_diff_cells`]
    /// without invoking `OptimizedBuffer::set` side effects (`repair_wide_span`,
    /// scissors, opacity, or grapheme-pool refcounts): continuation cells in a
    /// dirty region emit nothing on their own, while a wide head cell overwrites
    /// its trailing continuation columns.
    pub(in crate::renderer) fn verify_diff_matches_back_buffer(&self) -> io::Result<()> {
        let width = self.width as usize;
        let height = self.height as usize;
        let mut simulated = self.front_buffer.cells().to_vec();
        let back_cells = self.back_buffer.cells();

        for region in &self.cached_diff.dirty_regions {
            if region.width == 0 || region.height == 0 {
                continue;
            }
            for row in 0..region.height {
                let y = region.y.saturating_add(row) as usize;
                if y >= height {
                    continue;
                }
                for col in 0..region.width {
                    let x = region.x.saturating_add(col) as usize;
                    if x >= width {
                        continue;
                    }
                    let idx = y * width + x;
                    let cell = back_cells[idx];
                    if cell.is_continuation() {
                        continue;
                    }
                    simulated[idx] = cell;
                    let span = cell.display_width();
                    if span > 1 {
                        let max_tail = x.saturating_add(span).min(width);
                        for tx in (x + 1)..max_tail {
                            let tidx = y * width + tx;
                            if back_cells[tidx].is_continuation() {
                                simulated[tidx] = back_cells[tidx];
                            }
                        }
                    }
                }
            }
        }

        for y in 0..height {
            for x in 0..width {
                let idx = y * width + x;
                if !simulated[idx].bits_eq(&back_cells[idx]) {
                    return Err(io::Error::other(format!(
                        "frame diff verification mismatch at ({x}, {y}): diffed cell {:?} != full repaint {:?}",
                        simulated[idx], back_cells[idx]
                    )));
                }
            }
        }
        Ok(())
    }

    /// Hand a split footer the cursor report it waits for, once read: the
    /// startup report before the first frame, and the report requested by a
    /// resize after that.
    pub(in crate::renderer) fn seed_split_footer(&mut self) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let report = match split.awaited_report() {
            Some(PlacementReport::Startup) => self.terminal.startup_cursor_position(),
            Some(PlacementReport::Requested) => self.terminal.cursor_report(),
            Some(PlacementReport::Nothing | PlacementReport::BelowScreen) | None => None,
        };
        if let Some(cursor) = report {
            split.seed(cursor);
        }
        if split.wants_size_report()
            && let Some(size) = self.terminal.text_area_size_report()
        {
            split.seed_live_size(size, Instant::now());
        }
    }

    /// Whether a split-footer frame held for a cursor report can go out: the
    /// report has been read.
    pub(crate) fn split_footer_report_arrived(&self) -> bool {
        let cursor_arrived = self
            .split
            .as_ref()
            .and_then(SplitFooter::awaited_report)
            .is_some_and(|report| match report {
                PlacementReport::Startup => self.terminal.startup_cursor_position().is_some(),
                PlacementReport::Requested => self.terminal.cursor_report().is_some(),
                PlacementReport::Nothing | PlacementReport::BelowScreen => false,
            });
        let size_arrived = self
            .split
            .as_ref()
            .is_some_and(SplitFooter::wants_size_report)
            && self.terminal.text_area_size_report().is_some();
        cursor_arrived || size_arrived
    }

    pub(crate) fn record_external_dropped_frame(&mut self, bytes: usize, limit: usize, hash: u64) {
        self.record_dropped_frame(bytes, limit, hash);
    }

    pub(super) fn hold_sideband_bounded(&mut self, current: FrameSideband) {
        let cap = self
            .max_frame_bytes
            .unwrap_or(DEFAULT_MAX_FRAME_BYTES)
            .saturating_mul(2);
        let held = self
            .held_sideband
            .get_or_insert_with(FrameSideband::default);
        if held.byte_len().saturating_add(current.byte_len()) > cap {
            *held = current;
        } else {
            held.append(current);
        }
    }

    fn record_dropped_frame(&mut self, bytes: usize, limit: usize, hash: u64) {
        const MAX_PENDING_FRAME_DROPPED_EVENTS: usize = 64;
        self.dropped_frames = self.dropped_frames.saturating_add(1);
        self.dropped_frame_bytes = self.dropped_frame_bytes.saturating_add(bytes as u64);
        if self.last_dropped_frame_hash == Some(hash) {
            return;
        }
        self.last_dropped_frame_hash = Some(hash);
        let event = FrameDroppedEvent::new(bytes, limit);
        if self.pending_frame_dropped_events.len() >= MAX_PENDING_FRAME_DROPPED_EVENTS {
            self.pending_frame_dropped_events.remove(0);
        }
        self.pending_frame_dropped_events.push(event);
        if let Some(callback) = self.on_frame_dropped.as_mut() {
            (callback.0)(event);
        }
    }

    fn write_staged_frame(
        &mut self,
        sideband: Option<&FrameSideband>,
        synchronized: bool,
    ) -> io::Result<()> {
        if let Some(thread) = self.stdout_thread.as_ref() {
            let mut staged = thread.take_recycled_frame_buffer();
            stage_frame_bytes_into(&mut staged, &self.scratch_buffer, sideband, synchronized);
            thread.submit_frame(staged, synchronized)?;
            // A replay changes the physical footer placement. Do not commit
            // that placement based only on enqueueing the frame.
            if self
                .split
                .as_ref()
                .is_some_and(SplitFooter::replay_reset_pending)
            {
                thread.wait_until_idle()?;
            }
            Ok(())
        } else {
            write_frame_output_with_stage(
                &mut self.terminal,
                &self.scratch_buffer,
                sideband,
                synchronized,
                &mut self.frame_stage_buffer,
            )
        }
    }

    pub(in crate::renderer) fn emit_or_drop_frame(
        &mut self,
        sideband: Option<FrameSideband>,
        placement_changed: bool,
    ) -> io::Result<PresentOutcome> {
        let synchronized = self.synchronized_output();
        let brackets = sync_bytes(synchronized);
        let cell_bytes = brackets.saturating_add(self.scratch_buffer.len());
        let sideband_bytes = sideband.as_ref().map_or(0, FrameSideband::byte_len);
        let total_bytes = cell_bytes.saturating_add(sideband_bytes);

        if let Some(limit) = self.max_frame_bytes {
            if cell_bytes > limit {
                let hash = fnv1a_bytes(&self.scratch_buffer);
                self.record_dropped_frame(total_bytes, limit, hash);
                // Do not hold bytes addressed to rows a dropped reset or
                // append never established. Rebuild them at the next placement.
                if placement_changed {
                    self.terminal.bump_kitty_image_epoch();
                } else if let Some(sb) = sideband
                    && !sb.is_empty()
                {
                    self.held_sideband
                        .get_or_insert_with(FrameSideband::default)
                        .append(sb);
                }
                return Ok(PresentOutcome::Dropped);
            }
            if total_bytes > limit {
                self.write_staged_frame(None, synchronized)?;
                self.last_written_cell_bytes = cell_bytes;
                self.last_written_frame_bytes = cell_bytes;
                if let Some(sb) = sideband
                    && !sb.is_empty()
                {
                    if brackets.saturating_add(sb.byte_len()) <= limit {
                        // Sideband fits on its own in the next quiet frame: hold it
                        // so already-encoded uploads are never silently lost.
                        self.last_dropped_frame_hash = None;
                        self.held_sideband
                            .get_or_insert_with(FrameSideband::default)
                            .append(sb);
                    } else {
                        let mut hash = fnv1a_bytes(sb.before_cells());
                        hash ^= fnv1a_bytes(sb.after_cells()).rotate_left(7);
                        self.record_dropped_frame(total_bytes, limit, hash);
                    }
                } else {
                    self.last_dropped_frame_hash = None;
                }
                return Ok(PresentOutcome::Written);
            }
        }

        self.write_staged_frame(sideband.as_ref(), synchronized)?;
        self.last_written_cell_bytes = cell_bytes;
        self.last_written_frame_bytes = total_bytes;
        self.last_dropped_frame_hash = None;
        Ok(PresentOutcome::Written)
    }

    /// Encode the complete frame before committing any scrollback. Rebuild
    /// the prefix and cells together if a shorter batch moves the footer.
    pub(in crate::renderer) fn emit_cell_frame(
        &mut self,
        mut paint: CellPaint<'_>,
        sideband: Option<FrameSideband>,
    ) -> io::Result<PresentOutcome> {
        let color_mode = self.sync_output_policy();
        let rollback = self.split.as_ref().map(SplitFooter::snapshot_prefix_state);
        let previous_top = self.split.as_ref().and_then(SplitFooter::top);
        let brackets = sync_bytes(self.synchronized_output());
        let outcome = loop {
            let mut writer = AnsiWriter::with_buffer(
                io::sink(),
                color_mode,
                std::mem::take(&mut self.scratch_buffer),
            );
            writer.set_link_policy(self.link_pool.policy().clone());
            writer.set_styled_underlines(self.terminal.capabilities().styled_underlines);
            writer.set_explicit_width(self.terminal.capabilities().explicit_width);
            if let CellPaint::Diff(scroll) = paint
                && !scroll.is_empty()
            {
                writer.write_raw(scroll);
            }
            if let Some(split) = self.split.as_mut() {
                let top = split.write_prefix(&mut writer);
                writer.set_row_origin(top);
            }
            // The terminal may still be in pending-wrap state from the last frame.
            writer.write_home();
            match paint {
                CellPaint::Full | CellPaint::MovingFooter => self.paint_all_cells(&mut writer),
                CellPaint::Diff(_) => self.paint_diff_cells(&mut writer),
            }
            park_split_footer_cursor(&mut writer, self.split.as_ref());
            writer.reset();
            self.scratch_buffer = match writer.finish_into_buffer() {
                Ok(encoded) => encoded,
                Err(error) => break Err(error),
            };
            if let (Some(limit), Some(split), Some(state)) =
                (self.max_frame_bytes, self.split.as_mut(), rollback)
                && self.scratch_buffer.len().saturating_add(brackets) > limit
                && split.retry_smaller_batch(state)
            {
                if matches!(paint, CellPaint::MovingFooter) && !split.next_frame_repaints() {
                    if let Err(error) = self.prepare_stationary_footer_diff() {
                        break Err(error);
                    }
                    paint = CellPaint::Diff(&[]);
                }
                continue;
            }
            let placement_changed = self
                .split
                .as_ref()
                .is_some_and(|split| split.replay_reset_pending() || split.top() != previous_top);
            break self.emit_or_drop_frame(sideband, placement_changed);
        };
        if let (Some(split), Some(state)) = (self.split.as_mut(), rollback) {
            split.finish_prefix(state, outcome.as_ref().ok().copied());
        }
        outcome
    }

    fn prepare_stationary_footer_diff(&mut self) -> io::Result<()> {
        self.cached_diff
            .compute_into(&self.front_buffer, &self.back_buffer)
            .map_err(io::Error::from)?;
        self.append_manual_dirty_regions();
        if self.verify_frame_diff {
            self.verify_diff_matches_back_buffer()?;
        }
        Ok(())
    }

    pub(super) fn present_force_with_sideband(
        &mut self,
        sideband: Option<FrameSideband>,
        paint: CellPaint<'_>,
    ) -> io::Result<PresentOutcome> {
        self.pending_scroll = None;
        self.pending_row_plans.clear();
        let sideband = sideband.map(FrameSideband::into_with_full_repaint);
        self.emit_cell_frame(paint, sideband)
    }

    fn paint_all_cells(&self, writer: &mut AnsiWriter<io::Sink>) {
        // Clear any link state left by a torn frame.
        if !self.link_pool.is_empty() {
            writer.mark_link_state_unknown();
        }

        let width = self.width as usize;
        if width > 0 {
            let has_links = !self.link_pool.is_empty();
            for (y, row) in self
                .back_buffer
                .cells()
                .chunks_exact(width)
                .take(self.height as usize)
                .enumerate()
            {
                let y = y as u32;
                for (x, cell) in row.iter().enumerate() {
                    if !cell.is_continuation() {
                        // Always move cursor to exact position before writing
                        // This ensures correct positioning even when cells are skipped
                        writer.move_cursor(y, x as u32);
                        let url = if has_links {
                            cell.attributes
                                .link_id()
                                .and_then(|id| self.link_pool.get(id))
                        } else {
                            None
                        };
                        writer.write_cell_with_link_and_pool(cell, url, &self.grapheme_pool);
                    }
                }
            }
        }
    }
}

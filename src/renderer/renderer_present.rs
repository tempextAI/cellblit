mod delivery;
#[cfg(test)]
mod sideband_present_tests;

use super::{
    FrameSideband, Instant, OpenTuiResult, OptimizedBuffer, Rect, Renderer, SplitFooter,
    StdoutThreadState, io, scroll, take_resume_pending,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PresentOutcome {
    Written,
    Dropped,
}

/// A shorter batch may leave the footer in place. Only a repaint requested
/// solely for that move may revert to a diff during a retry.
#[derive(Clone, Copy)]
pub(super) enum CellPaint<'a> {
    Full,
    MovingFooter,
    Diff(&'a [u8]),
}

/// Whether a vertical scroll region `[plan.top..=plan.bottom]` (in buffer
/// rows, shifted by `row_origin` for split-footer mode) overlaps any reserved
/// inline graphics rectangle.
fn scroll_overlaps_reserved(plan: scroll::ScrollPlan, row_origin: u32, reserved: &[Rect]) -> bool {
    if reserved.is_empty() {
        return false;
    }
    let top = plan.top.saturating_add(row_origin);
    let bottom = plan.bottom.saturating_add(row_origin);
    reserved.iter().any(|rect| {
        !rect.is_empty() && rect.y <= bottom && rect.y.saturating_add(rect.height) > top
    })
}

impl Renderer {
    /// Clear the back buffer.
    pub fn clear(&mut self) {
        self.back_buffer
            .clear_with_pool(&mut self.grapheme_pool, self.background);
        self.back_hit_grid.clear();
        self.clear_overlay_layers();
    }

    /// Present the back buffer to screen (swap buffers).
    pub fn present(&mut self) -> io::Result<()> {
        self.try_present().map_err(Into::into)
    }

    /// Present one frame with protocol-neutral terminal output around its cell ANSI.
    ///
    /// The sideband is consumed by this call. It is written once: with this
    /// frame, or, when a split footer holds this frame for its cursor report
    /// and nothing is written, first with the next frame that is written.
    /// That is not a retry, because none of it reached the terminal.
    pub fn present_with_sideband(&mut self, sideband: FrameSideband) -> io::Result<()> {
        self.try_present_inner(Some(sideband)).map_err(Into::into)
    }

    /// Present the back buffer to screen with explicit renderer errors.
    pub fn try_present(&mut self) -> OpenTuiResult<()> {
        self.try_present_inner(None)
    }

    /// Whether the next present requires a full cell repaint.
    pub(crate) const fn needs_full_redraw(&self) -> bool {
        self.force_redraw || self.terminal_front_stale
    }

    /// Whether an unchanged retained frame can skip drawing into the back
    /// buffer and diffing against the front buffer.
    ///
    /// Consumes pending resume and capability-change flags into `force_redraw`
    /// first, so if either arrived since the last frame this returns `false`
    /// and the caller populates `back_buffer` for a full repaint.
    pub(crate) fn can_skip_unchanged_frame(&mut self) -> bool {
        if take_resume_pending() {
            self.force_redraw = true;
            if let Err(error) = self.refresh_terminal_size_after_resume() {
                tracing::debug!(%error, "could not refresh terminal size after resume");
            }
        }
        if self.terminal.take_capabilities_changed() {
            self.force_redraw = true;
            if self.applies_detected_width {
                crate::unicode::apply_detected_width_method(
                    self.terminal.capabilities().width_method,
                );
            }
        }
        self.seed_split_footer();
        // Pending footer output precludes reuse. Decide whether it needs a
        // repaint at presentation, when the batch size is known.
        !self.terminal_front_stale
            && self.can_skip_unchanged_export()
            && !self.split.as_ref().is_some_and(|split| {
                split.waiting_for_seed(Instant::now()) || split.has_pending_output()
            })
    }

    /// Check for pending cell work without servicing terminal output.
    /// Leave pending terminal resume and resize work for terminal presentation.
    pub(crate) fn can_skip_unchanged_export(&self) -> bool {
        !self.force_redraw
            && !self.coalesced_pending
            && !self.layers_dirty
            && !self.show_debug_overlay
            && self.manual_dirty_regions.is_empty()
            && self.pending_scroll.is_none()
            && self.pending_row_plans.is_empty()
            && self.held_sideband.is_none()
    }

    /// Record an unchanged frame when [`Self::can_skip_unchanged_frame`] held:
    /// flush any pending capability probe or rate-limited status report and
    /// advance frame statistics without swapping or clearing the cell buffers.
    pub(crate) fn finish_unchanged_frame(&mut self) -> io::Result<()> {
        self.check_pending_stdout_error()?;
        self.send_pending_capability_probe_if_raw()?;
        self.terminal.flush_status()?;
        self.record_unchanged_frame();
        Ok(())
    }

    /// Advance frame statistics without servicing terminal output.
    pub(crate) fn record_unchanged_frame(&mut self) {
        self.last_present_dropped = false;
        self.last_written_cell_bytes = 0;
        self.last_written_frame_bytes = 0;
        self.last_frame_damage.clear();
        self.export_frame_seq = self.export_frame_seq.saturating_add(1);
        self.update_stats(0, 0);
    }

    /// Export the current back buffer as a structured, zero-ANSI
    /// [`GpuFrameExport`](super::GpuFrameExport), computing incremental damage
    /// against the front buffer and advancing double-buffered state without
    /// writing any bytes to the terminal writer. The next ANSI present
    /// repaints in full if an export changed cells in the shared front buffer.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::BufferSizeMismatch`] if the front and back
    /// buffers have mismatched dimensions.
    pub fn export_frame(
        &mut self,
        options: super::GpuExportOptions,
    ) -> OpenTuiResult<super::GpuFrameExport> {
        self.export_frame_with_reserved(options, &[])
    }

    /// Export the current back buffer as a structured, zero-ANSI
    /// [`GpuFrameExport`](super::GpuFrameExport) with explicit reserved inline
    /// graphics rectangles.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::BufferSizeMismatch`] if the front and back
    /// buffers have mismatched dimensions.
    pub fn export_frame_with_reserved(
        &mut self,
        options: super::GpuExportOptions,
        reserved_regions: &[Rect],
    ) -> OpenTuiResult<super::GpuFrameExport> {
        if self.layers_dirty {
            self.merge_layers();
        }
        if self.show_debug_overlay {
            self.draw_debug_overlay();
        }
        if self.front_buffer.size() != self.back_buffer.size() {
            return Err(crate::error::Error::BufferSizeMismatch {
                old_size: self.front_buffer.size(),
                new_size: self.back_buffer.size(),
            });
        }

        let total_cells = (self.width as usize).saturating_mul(self.height as usize);
        let (full_redraw, changed_cells, damage) = if self.force_redraw {
            let full_damage = if self.width > 0 && self.height > 0 {
                vec![super::DamageRect::new(0, 0, self.width, self.height)]
            } else {
                Vec::new()
            };
            (true, total_cells, full_damage)
        } else {
            self.cached_diff
                .compute_into(&self.front_buffer, &self.back_buffer)?;
            self.append_manual_dirty_regions();
            let full_redraw = self.cached_diff.should_full_redraw(total_cells);
            let damage = if full_redraw {
                if self.width > 0 && self.height > 0 {
                    vec![super::DamageRect::new(0, 0, self.width, self.height)]
                } else {
                    Vec::new()
                }
            } else {
                self.cached_diff
                    .coalesced_damage((self.width, self.height), options.max_damage_rects)
            };
            (full_redraw, self.cached_diff.change_count, damage)
        };

        self.export_frame_seq = self.export_frame_seq.saturating_add(1);
        let meta = super::GpuFrameMetadata {
            frame_seq: self.export_frame_seq,
            full_redraw,
            synchronized_output: self.synchronized_output(),
            sync_frame: super::GpuSyncFrameState {
                sync_active: false,
                generation: self.export_frame_seq,
                hold_elapsed: std::time::Duration::ZERO,
            },
            damage: &damage,
            cursor: *self.terminal.cursor(),
            reserved_regions,
        };
        let export = super::export_buffer_frame(
            &self.back_buffer,
            Some(&self.grapheme_pool),
            Some(&self.link_pool),
            meta,
            options,
        );

        self.terminal_front_stale |= full_redraw || changed_cells != 0;
        self.last_frame_damage = damage;
        self.last_frame_reserved_regions.clear();
        self.last_frame_reserved_regions
            .extend_from_slice(reserved_regions);
        self.force_redraw = false;
        self.last_present_dropped = false;
        self.last_written_cell_bytes = 0;
        self.last_written_frame_bytes = 0;
        self.update_stats(changed_cells, 0);

        std::mem::swap(&mut self.front_buffer, &mut self.back_buffer);
        std::mem::swap(&mut self.front_hit_grid, &mut self.back_hit_grid);
        self.back_buffer
            .clear_with_pool(&mut self.grapheme_pool, self.background);
        self.back_hit_grid.clear();
        self.clear_overlay_layers();
        self.manual_dirty_regions.clear();

        Ok(export)
    }

    /// Whether the renderer's terminal is suspended: a present writes nothing
    /// until the terminal is resumed.
    pub(crate) const fn is_suspended(&self) -> bool {
        self.terminal.is_suspended()
    }

    fn check_pending_stdout_error(&mut self) -> io::Result<()> {
        if let Some(thread) = self.stdout_thread.as_ref()
            && let Err(error) = thread.take_error()
        {
            self.terminal_front_stale = true;
            return Err(error);
        }
        Ok(())
    }

    fn try_present_inner(&mut self, sideband: Option<FrameSideband>) -> OpenTuiResult<()> {
        self.check_pending_stdout_error()?;
        // A suspended terminal belongs to another program: write nothing and
        // keep the frame. The first present after the resume repaints in full.
        if self.terminal.is_suspended() {
            return Ok(());
        }
        self.send_pending_capability_probe_if_raw()?;
        // Program status reports held by the rate limit go out here, before
        // the frame's bytes, never inside them.
        self.terminal.flush_status()?;
        // A split footer goes below the cursor that the startup probe's reply
        // reports. Until the reply has been read, and for at most 120 ms after
        // the probe went out, the first frame is held: nothing is written and
        // the buffers are kept for the next call. The frame's sideband is kept
        // too, and goes out first with the next frame that is written.
        self.seed_split_footer();
        if self
            .split
            .as_ref()
            .is_some_and(|split| split.waiting_for_seed(Instant::now()))
        {
            if let Some(current) = sideband {
                self.hold_sideband_bounded(current);
            }
            return Ok(());
        }

        // One-frame-in-flight pacing (GH #46): when the background stdout
        // writer thread is busy, fold this frame into `coalesced_buffer` and
        // return immediately without blocking the caller's input loop.
        if self.stdout_thread_state() == StdoutThreadState::InFlight {
            if let Some(current) = sideband
                && !current.is_empty()
            {
                self.hold_sideband_bounded(current);
            }
            if self.layers_dirty {
                self.merge_layers();
            }
            if self.show_debug_overlay {
                self.draw_debug_overlay();
            }
            let width = self.width;
            let height = self.height;
            let coalesced = self
                .coalesced_buffer
                .get_or_insert_with(|| OptimizedBuffer::new(width, height));
            if coalesced.size() != (width, height) {
                coalesced.resize_with_pool(&mut self.grapheme_pool, width, height);
            }
            std::mem::swap(&mut self.back_buffer, coalesced);
            // Update `front_hit_grid` immediately so mouse hit testing stays
            // aligned with the application's latest rendered UI while stdout
            // catches up on a slow link.
            std::mem::swap(&mut self.front_hit_grid, &mut self.back_hit_grid);

            self.back_buffer
                .clear_with_pool(&mut self.grapheme_pool, self.background);
            self.back_hit_grid.clear();
            self.clear_overlay_layers();
            self.coalesced_pending = true;
            self.coalesced_frames = self.coalesced_frames.saturating_add(1);
            self.last_present_dropped = false;
            return Ok(());
        }

        // The writer is idle: this newer frame supersedes any older coalesced
        // frame, so release any grapheme refcounts held by the superseded copy.
        if self.coalesced_pending {
            self.coalesced_pending = false;
            if let Some(buf) = self.coalesced_buffer.as_mut() {
                buf.clear_with_pool(&mut self.grapheme_pool, self.background);
            }
        }

        self.try_present_ready(sideband, true)
    }

    /// Present the most recently coalesced frame once the background stdout
    /// thread becomes idle, preserving any caller drawing already in
    /// `self.back_buffer`.
    pub(super) fn present_coalesced_frame(&mut self) -> io::Result<bool> {
        if !self.coalesced_pending
            || self.stdout_thread_state() == StdoutThreadState::InFlight
            || self.terminal.is_suspended()
        {
            return Ok(false);
        }
        self.coalesced_pending = false;
        let Some(mut coalesced_buf) = self.coalesced_buffer.take() else {
            return Ok(false);
        };
        let prev_size = (self.width, self.height);
        std::mem::swap(&mut self.back_buffer, &mut coalesced_buf);
        let result = self.try_present_ready(None, false).map_err(io::Error::from);
        if (self.width, self.height) == prev_size {
            std::mem::swap(&mut self.back_buffer, &mut coalesced_buf);
        } else {
            // A SIGCONT resize inside `try_present_ready` already reallocated
            // `self.back_buffer` to the new size; keep it intact and resize
            // `coalesced_buf` to match.
            coalesced_buf.resize_with_pool(&mut self.grapheme_pool, self.width, self.height);
        }
        self.coalesced_buffer = Some(coalesced_buf);
        result?;
        Ok(true)
    }

    fn try_present_ready(
        &mut self,
        sideband: Option<FrameSideband>,
        apply_layers_and_overlay: bool,
    ) -> OpenTuiResult<()> {
        let sideband = match (self.held_sideband.take(), sideband) {
            (Some(mut held), Some(current)) => {
                held.append(current);
                Some(held)
            }
            (Some(held), None) => Some(held),
            (None, current) => current,
        };
        // Upstream parity #1008: force full repaint after terminal resume.
        // The flag is consumed here, once per frame. A resume that lands
        // while this frame is being written stays set for the next frame; a
        // frame that fails leaves `force_redraw` true, so the repaint is never
        // lost either way (H2).
        if take_resume_pending() {
            self.force_redraw = true;
            self.refresh_terminal_size_after_resume()?;
        }
        #[cfg(test)]
        if let Some(hook) = self.mid_frame_hook.as_mut() {
            hook();
        }
        // Upstream parity PR #877: a probe reply that changed capabilities
        // arrives after earlier frames were already drawn without those
        // features, and the diff will not redraw cells that did not change.
        // The flag is consumed here and `force_redraw` is cleared only after a
        // successful full frame, so one change costs exactly one repaint.
        if self.terminal.take_capabilities_changed() {
            self.force_redraw = true;
            if self.applies_detected_width {
                crate::unicode::apply_detected_width_method(
                    self.terminal.capabilities().width_method,
                );
            }
        }
        let moving_footer = self
            .split
            .as_ref()
            .is_some_and(SplitFooter::next_frame_repaints);
        if apply_layers_and_overlay {
            if self.layers_dirty {
                self.merge_layers();
            }
            if self.show_debug_overlay {
                self.draw_debug_overlay();
            }
        }

        let total_cells = (self.width as usize).saturating_mul(self.height as usize);
        let mut shifted = false;
        let full_redraw = if self.needs_full_redraw() || moving_footer {
            // Preserve the size-mismatch contract without computing an O(W*H)
            // diff that a forced full repaint would immediately discard.
            if self.front_buffer.size() != self.back_buffer.size() {
                return Err(crate::error::Error::BufferSizeMismatch {
                    old_size: self.front_buffer.size(),
                    new_size: self.back_buffer.size(),
                });
            }
            true
        } else {
            // Use cached diff to avoid per-frame allocation
            self.cached_diff
                .compute_into(&self.front_buffer, &self.back_buffer)?;
            // Rows that moved as a block are cheaper to scroll than to repaint.
            // Shift the front buffer the way the terminal will, mark the rows the
            // terminal blanks as dirty, and diff again so the rewrite patches the
            // rest. A change too small for any scroll to pay skips
            // `scroll::detect`, which hashes every row of both frames; the result
            // is the one running it would give. Never scroll across a reserved
            // inline graphics region, because CSI S / CSI T shifts terminal cells
            // independently of inline iTerm2 or Sixel images.
            let row_origin = self.footer_rows_after_prefix().map_or(0, |(top, _)| top);
            let reserved = sideband
                .as_ref()
                .map_or(&[][..], FrameSideband::reserved_regions);
            if self.scroll_optimization
                && scroll::could_pay(self.cached_diff.change_count, self.width)
                && let Some(hunk) = scroll::detect_with_scratch(
                    &self.front_buffer,
                    &self.back_buffer,
                    &mut self.scroll_scratch,
                )
            {
                let plan = scroll::ScrollPlan::for_hunk(hunk);
                if !scroll_overlaps_reserved(plan, row_origin, reserved)
                    && scroll::worth_it(&self.front_buffer, &self.back_buffer, plan)
                {
                    self.front_buffer.scroll_region_with_pool(
                        &mut self.grapheme_pool,
                        plan.top,
                        plan.bottom,
                        plan.lines,
                        plan.up,
                        self.background,
                    );
                    self.manual_dirty_regions.push(Rect::new(
                        0,
                        plan.vacated_top,
                        self.width,
                        plan.lines,
                    ));
                    self.pending_scroll = Some(plan);
                    shifted = true;
                }
            }
            if shifted {
                self.cached_diff
                    .compute_into(&self.front_buffer, &self.back_buffer)?;
            }

            let full_redraw = self.cached_diff.should_full_redraw(total_cells);
            // A row whose change is one insertion, deletion, or erase run goes out
            // as one terminal sequence instead of the cell rewrites that run
            // displaces. The plans are found in the diff just computed and are
            // already reflected in the front buffer, so they must be emitted this
            // frame; a frame that turns out to be a full repaint drops them.
            if !full_redraw {
                self.plan_row_transforms(reserved, row_origin);
                self.append_manual_dirty_regions();
            }
            full_redraw
        };

        let has_reserved = sideband
            .as_ref()
            .is_some_and(|sb| !sb.reserved_regions().is_empty());
        let reserved_snapshot = if has_reserved {
            sideband
                .as_ref()
                .map_or_else(Vec::new, |sb| sb.reserved_regions().to_vec())
        } else {
            Vec::new()
        };
        let outcome = if full_redraw {
            let paint = if moving_footer && !self.needs_full_redraw() {
                CellPaint::MovingFooter
            } else {
                CellPaint::Full
            };
            let outcome = self.present_force_with_sideband(sideband, paint)?;
            if outcome == PresentOutcome::Written {
                let bytes = self.last_written_frame_bytes;
                self.update_stats(total_cells, bytes);
                self.force_redraw = false;
                self.terminal_front_stale = false;
                self.last_frame_damage.clear();
                if self.width > 0 && self.height > 0 {
                    self.last_frame_damage.push(super::DamageRect::new(
                        0,
                        0,
                        self.width,
                        self.height,
                    ));
                }
            }
            outcome
        } else {
            let outcome = self.present_diff(sideband)?;
            if outcome == PresentOutcome::Written {
                let bytes = self.last_written_frame_bytes;
                self.update_stats(self.cached_diff.change_count, bytes);
                self.cached_diff.coalesce_damage_into(
                    (self.width, self.height),
                    super::DEFAULT_MAX_DAMAGE_RECTS,
                    &mut self.last_frame_damage,
                );
            }
            outcome
        };

        self.last_present_dropped = outcome == PresentOutcome::Dropped;
        if outcome == PresentOutcome::Written {
            self.last_frame_reserved_regions.clear();
            if has_reserved {
                self.last_frame_reserved_regions
                    .extend_from_slice(&reserved_snapshot);
            }
            self.export_frame_seq = self.export_frame_seq.saturating_add(1);
            // Swap buffers only when the frame actually reached the terminal.
            std::mem::swap(&mut self.front_buffer, &mut self.back_buffer);
            if apply_layers_and_overlay {
                std::mem::swap(&mut self.front_hit_grid, &mut self.back_hit_grid);
            }
        } else {
            // A dropped frame leaves the terminal at `front_buffer`; disarm any
            // pending scroll/row transforms and force a full redraw if
            // `front_buffer` was already mutated by scroll detection.
            if shifted {
                self.force_redraw = true;
            }
            self.pending_scroll = None;
            self.pending_row_plans.clear();
        }
        self.back_buffer
            .clear_with_pool(&mut self.grapheme_pool, self.background);
        if apply_layers_and_overlay {
            self.back_hit_grid.clear();
            self.clear_overlay_layers();
        }
        self.manual_dirty_regions.clear();
        self.trim_scratch_buffers();

        Ok(())
    }

    /// Force a full redraw.
    ///
    /// A split footer not yet on screen is placed now, below the reported
    /// cursor if the startup reply has been read and at the bottom otherwise.
    pub fn present_force(&mut self) -> io::Result<()> {
        if let Some(thread) = self.stdout_thread.as_ref() {
            thread.wait_until_idle()?;
        }
        self.send_pending_capability_probe_if_raw()?;
        if self.coalesced_pending {
            self.coalesced_pending = false;
            if let Some(buf) = self.coalesced_buffer.as_mut() {
                buf.clear_with_pool(&mut self.grapheme_pool, self.background);
            }
        }
        self.seed_split_footer();
        let held = self.held_sideband.take();
        let result = self.present_force_with_sideband(held, CellPaint::Full);
        // This method writes the back buffer without changing the front buffer.
        // A failed write can also leave the terminal out of sync.
        match result {
            Ok(outcome) => {
                self.terminal_front_stale |= outcome != PresentOutcome::Dropped;
                self.last_present_dropped = outcome == PresentOutcome::Dropped;
                Ok(())
            }
            Err(err) => {
                self.terminal_front_stale = true;
                Err(err)
            }
        }
    }
}

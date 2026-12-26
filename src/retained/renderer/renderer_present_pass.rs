use super::links::{with_paint_links, with_primitive_paint_links};
use super::{
    Capabilities, CliRenderer, Clock, FrameSideband, OptimizedBuffer, Rect, Renderable, Renderer,
    SidebandBudget, SidebandPass, clean_recursive, collect_frame_sideband, io,
    tail_column_after_commit,
};

enum FramePassOutcome {
    Rendered,
    Finished,
}

#[derive(Default)]
struct PrimitiveSideband {
    bytes: FrameSideband,
    tree_dirty: bool,
    uploads_deferred: bool,
    placements_deferred: bool,
}

impl CliRenderer {
    /// Render one frame: walk the renderable tree into the back buffer,
    /// then delegate to the primitive renderer for diff + ANSI output.
    ///
    /// # Failed sideband presentation
    ///
    /// Terminal writes are not atomic, so an error may mean that any prefix of
    /// the sideband reached the terminal. Each frame's sideband is attempted
    /// once and the original presentation error is returned unchanged. The
    /// application must direct any graphics recovery or recreation; this
    /// renderer never resends a failed frame's sideband automatically.
    pub fn render_frame(&mut self) -> io::Result<()> {
        let started = self.clock.now();
        let result = self.render_frame_untimed();
        self.record_frame_stats(started);
        result
    }

    /// The frame that [`render_frame`](Self::render_frame) times.
    pub(super) fn render_frame_untimed(&mut self) -> io::Result<()> {
        let delta_time = self.prepare_render_frame()?;
        let render_size = self.render_size();
        self.run_layout_changed_callbacks(render_size);
        self.flush_pending_selection_update();
        self.drain_split_footer_scrollback(render_size)?;

        let outcome = if self.primitive.is_some() {
            self.render_primitive_frame(render_size, delta_time)?
        } else {
            self.render_headless_fallback_frame(render_size, delta_time)?
        };

        if matches!(outcome, FramePassOutcome::Finished) {
            return Ok(());
        }

        // Clean dirty flags and record the drawn frame before hit-grid hover
        // checks so any hover listener that dirties a node or requests a
        // render invalidates the next frame instead of being wiped clean.
        clean_recursive(&mut self.root);
        self.record_clean_frame();
        self.rebuild_hit_grid();

        Ok(())
    }

    fn prepare_render_frame(&mut self) -> io::Result<f64> {
        let resumed_size = match self.primitive.as_mut() {
            Some(renderer) => renderer.refresh_on_resume_pending()?,
            None => None,
        };
        if let Some((width, height)) = resumed_size {
            self.sync_size_after_primitive_resize(width, height);
        }
        self.sync_kitty_keyboard()?;
        let delta_time = self.next_frame_delta();
        self.begin_pass(delta_time, false);
        self.run_animation_ticks();
        self.run_frame_callbacks(delta_time);
        Ok(delta_time)
    }

    fn drain_split_footer_scrollback(&mut self, render_size: (u32, u32)) -> io::Result<()> {
        if !self
            .primitive
            .as_ref()
            .is_some_and(|renderer| renderer.is_split_footer() && !renderer.is_suspended())
        {
            return Ok(());
        }
        // Commit any held unfinished stdout line before draining this
        // frame's batch (upstream PR #2067).
        self.flush_pending_stdout_row();

        let Some(ref mut renderer) = self.primitive else {
            return Ok(());
        };
        // In split-footer mode the queued scrollback output goes out
        // above the footer, in the same terminal write as this frame. It
        // goes to the renderer first, so the footer's rows below read
        // where that output leaves the footer. A frame with queued rows
        // is never skipped: `can_skip_unchanged_frame` is false while the
        // footer has pending output.
        // Cap per-frame drain at 64 commits (upstream PR #2084 / OT_SPLIT_SNAPSHOTS_MAX)
        // and enforce the single-frame byte limit (GH #51 / upstream PR #1890):
        // a single commit larger than the frame limit is dropped and reported via
        // `frame:dropped`, while additional fitting commits wait for the next frame.
        const MAX_SPLIT_COMMITS_PER_FRAME: usize = 64;
        // Replay lifts the commit-count cap, not the wire byte limit. Rows
        // beyond the frame budget stay queued in order (upstream #1631).
        let replay = renderer.split_replay_pending();
        let max_commits = if replay {
            usize::MAX
        } else {
            MAX_SPLIT_COMMITS_PER_FRAME
        };
        let width = self.config.width.max(1);
        // Finish a held or failed batch before transferring more rows. Only
        // request another frame after presentation shows we can make progress.
        if renderer.split_has_pending_rows() || self.scrollback_queue.is_empty() {
            return Ok(());
        }
        let mut budget = renderer.max_frame_bytes().and_then(|limit| {
            let last = renderer.last_written_cell_bytes();
            let reserve = sideband_cell_reserve(render_size, limit).max(if replay {
                last
            } else {
                last.min(limit / 2)
            });
            renderer
                .split_row_budget()
                .map(|meter| (meter, limit, limit.saturating_sub(reserve)))
        });
        let mut popped_count = 0_usize;
        let mut accepted = false;
        while popped_count < max_commits {
            let Some(front) = self.scrollback_queue.peek_front() else {
                break;
            };
            let row_widths = front.row_widths();
            if let Some((meter, limit, available)) = &mut budget {
                match meter.measure(
                    &front.snapshot,
                    &row_widths,
                    front.start_on_new_line,
                    front.trailing_newline,
                    *limit,
                ) {
                    Err((bytes, hash)) => {
                        // Single commit alone exceeds one frame: drop and report via frame:dropped.
                        drop(self.scrollback_queue.pop());
                        self.queued_scrollback_tail = None;
                        renderer.record_external_dropped_frame(bytes, *limit, hash);
                        popped_count += 1;
                        continue;
                    }
                    // The reset itself is progress. Let it go out alone
                    // rather than losing the first row with a dropped frame.
                    Ok(total) if (accepted || replay) && total > *available => break,
                    Ok(_) => accepted = true,
                }
            }
            let Some(commit) = self.scrollback_queue.pop() else {
                break;
            };
            self.scrollback_tail_column =
                tail_column_after_commit(&commit, self.scrollback_tail_column, width);
            renderer.append_above_footer(
                commit.snapshot,
                row_widths,
                commit.start_on_new_line,
                commit.trailing_newline,
            )?;
            popped_count += 1;
        }
        Ok(())
    }

    fn collect_primitive_sideband(&mut self, render_size: (u32, u32)) -> PrimitiveSideband {
        let Some(renderer) = self.primitive.as_ref() else {
            return PrimitiveSideband {
                tree_dirty: true,
                ..PrimitiveSideband::default()
            };
        };
        // Collect protocol-neutral output the tree wants to travel around
        // this frame's cell ANSI, before anything is drawn. Deduct any
        // sideband already held on `renderer` from this frame's budget so
        // newly encoded uploads never double-book the frame limit.
        let sideband_budget = self.max_frame_bytes.map(|limit| {
            let budget = SidebandBudget::new(limit, sideband_cell_reserve(render_size, limit));
            budget.deduct_saturating(renderer.held_sideband_bytes());
            budget
        });
        let probe_sideband = {
            let now = std::time::Instant::now();
            let mut file_tx = self.kitty_file_transport.borrow_mut();
            if file_tx.poll_timeouts(now) {
                self.kitty_status.sync_file_transport(&file_tx);
            }
            file_tx.take_probe_sideband(now)
        };
        let pass = SidebandPass::new(self.frame_id, renderer.capabilities())
            .with_cell_pixel_size(renderer.cell_pixel_size())
            .with_render_size(Some(render_size))
            .with_budget(sideband_budget.as_ref())
            .with_kitty_compression(self.requested_kitty_compression())
            .with_kitty_file_transport(
                (self.kitty_status.requested() == super::KittyImageTransport::File)
                    .then_some(&self.kitty_file_transport),
            );
        // A split footer draws buffer row 0 on its first terminal row, so
        // output placed apart from cells moves down to the footer's rows
        // and is cut to them. While those rows are not known, nothing is
        // placed this frame.
        let placements_deferred = std::cell::Cell::new(false);
        let mut pass = if renderer.is_split_footer() {
            if let Some((top, rows)) = renderer.footer_rows_for_sideband() {
                pass.within(
                    0,
                    i32::try_from(top).unwrap_or(i32::MAX),
                    Some(Rect::new(0, top, render_size.0, rows)),
                )
            } else {
                let mut pass = pass.within(0, 0, Some(Rect::new(0, 0, 0, 0)));
                pass.deferred_image_placement = Some(&placements_deferred);
                pass
            }
        } else {
            pass
        };
        // The count is read, never taken: a resume, screen clear (ESC[2J/3J),
        // or screen switch that lands after this read is seen by the next
        // frame's walk (upstream PR #2251).
        pass.resume_count = crate::renderer::RESUME_COUNT
            .load(std::sync::atomic::Ordering::Acquire)
            .wrapping_add(renderer.kitty_image_epoch());
        // While the terminal is suspended a present writes nothing, so the
        // walk does not run: nothing is marked sent, and the teardown of a
        // node removed meanwhile waits for the first walk after the
        // resume. The tree counts as dirty so this frame is not reused.
        let (mut sideband, tree_dirty) = if renderer.is_suspended() {
            (FrameSideband::default(), true)
        } else {
            collect_frame_sideband(
                &mut self.root,
                pass,
                &mut self.sideband_teardowns,
                &mut self.sideband_teardowns_next,
            )
        };
        if let Some(probe) = probe_sideband {
            let mut combined = probe;
            combined.append(sideband);
            sideband = combined;
        }
        let uploads_deferred = sideband_budget
            .as_ref()
            .is_some_and(SidebandBudget::uploads_deferred);
        let file_fallback = {
            let mut file_tx = self.kitty_file_transport.borrow_mut();
            let fallback = file_tx.take_last_fallback();
            self.kitty_status.sync_file_transport(&file_tx);
            fallback
        };
        self.kitty_status.record_frame(&sideband, file_fallback);
        PrimitiveSideband {
            bytes: sideband,
            tree_dirty,
            uploads_deferred,
            placements_deferred: placements_deferred.get(),
        }
    }

    fn can_reuse_primitive_base(
        &self,
        render_size: (u32, u32),
        sideband: &PrimitiveSideband,
    ) -> bool {
        let Some(renderer) = self.primitive.as_ref() else {
            return false;
        };
        let split_ready = !renderer.is_split_footer() || self.scrollback_queue.is_empty();
        let caps = renderer.capabilities();
        let cell_pixel_size = renderer.cell_pixel_size();
        self.post_process.is_empty()
            && !sideband.uploads_deferred
            && !sideband.placements_deferred
            && sideband.bytes.is_empty()
            && split_ready
            && self.clean_frame_state.as_ref().is_some_and(|clean| {
                clean.matches(
                    render_size,
                    (
                        self.config.background_color,
                        (self.selection_bg, self.selection_fg),
                    ),
                    self.config.use_mouse,
                    caps,
                    cell_pixel_size,
                    self.captured_renderable,
                )
            })
    }

    fn finish_reused_primitive_frame(&mut self, delta_time: f64) -> io::Result<()> {
        let Some(ref mut renderer) = self.primitive else {
            return Ok(());
        };
        if self.verify_frame_diff {
            with_primitive_paint_links(renderer, |renderer| {
                verify_skipped_frame_cells(
                    &self.root,
                    renderer.front_buffer(),
                    self.config.background_color,
                    delta_time,
                )
            })?;
        }
        self.band_repaint.record_skipped_frame();
        let result = renderer.finish_unchanged_frame();
        let dropped = renderer.take_frame_dropped_events();
        self.image_uploads_pending = renderer.image_uploads_pending();
        self.dispatch_frame_dropped_events(dropped);
        self.notify_stdout_drain_if_ready();
        result
    }

    fn paint_primitive_buffer(
        &mut self,
        render_size: (u32, u32),
        delta_time: f64,
        can_use_band: bool,
    ) -> io::Result<()> {
        let Some(ref mut renderer) = self.primitive else {
            return Ok(());
        };
        let background_color = self.config.background_color;
        if let Some(plan) = self.band_repaint.plan(
            super::renderer_bands::BandTarget::PrimitiveFront,
            &self.root,
            render_size.0,
            render_size.1,
            can_use_band,
        ) {
            renderer.sync_undamaged_rows_from_front(&plan.bands);
            let result = with_primitive_paint_links(renderer, |renderer| {
                self.band_repaint.execute(
                    plan,
                    &self.root,
                    renderer.buffer(),
                    background_color,
                    delta_time,
                );
                if self.verify_frame_diff {
                    verify_skipped_frame_cells(
                        &self.root,
                        renderer.buffer(),
                        background_color,
                        delta_time,
                    )?;
                }
                Ok(())
            });
            if let Err(error) = result {
                self.clean_frame_state = None;
                self.band_repaint.invalidate();
                return Err(error);
            }
        } else {
            // Clear back buffer
            renderer.buffer().clear(background_color);

            // Render the tree into the back buffer through render commands
            // so opacity stacks and scissor clips apply.
            with_primitive_paint_links(renderer, |renderer| {
                self.root
                    .render_with_commands(renderer.buffer(), delta_time);
            });
            self.post_process.run(renderer.buffer(), delta_time);
            self.band_repaint.record_full_frame(
                super::renderer_bands::BandTarget::PrimitiveFront,
                &self.root,
                render_size.0,
                render_size.1,
                self.post_process.is_empty(),
            );
        }
        Ok(())
    }

    fn present_primitive_frame(
        &mut self,
        sideband: PrimitiveSideband,
    ) -> io::Result<FramePassOutcome> {
        let Some(ref mut renderer) = self.primitive else {
            return Ok(FramePassOutcome::Finished);
        };
        // Delegate to primitive renderer for diff + ANSI. A tree with
        // nothing to say around the frame takes the plain path, so a
        // tree without a surface produces byte-identical output to
        // before this hook existed.
        let present_result = if sideband.bytes.is_empty() {
            renderer.present()
        } else {
            renderer.present_with_sideband(sideband.bytes)
        };
        let dropped = renderer.take_frame_dropped_events();
        let frame_was_dropped = renderer.last_present_dropped();
        // Retry after the present establishes the rows, or after a queued
        // present does so. If the footer is still waiting for a report,
        // input requests the frame that establishes its rows.
        let placement_retry = sideband.placements_deferred
            && present_result.is_ok()
            && !frame_was_dropped
            && (renderer.footer_rows_after_prefix().is_some() || renderer.has_coalesced_frame());
        let pending_uploads =
            sideband.uploads_deferred || renderer.image_uploads_pending() || placement_retry;
        if frame_was_dropped && renderer.is_split_footer() {
            // Keep retained tail column aligned with the rolled-back split footer.
            self.scrollback_tail_column = renderer.split_tail_column();
            self.queued_scrollback_tail = None;
        }
        self.image_uploads_pending = pending_uploads;
        if pending_uploads || frame_was_dropped || present_result.is_err() {
            self.clean_frame_state = None;
            self.band_repaint.invalidate();
        }
        // A shorter batch or a dropped ordinary row can leave work in
        // either queue. A dropped reset needs a different budget, not a
        // request to repeat the same frame indefinitely.
        let reset_blocked = frame_was_dropped && renderer.split_replay_pending();
        let rows_pending = renderer.is_split_footer()
            && !renderer.is_suspended()
            && (renderer.split_has_pending_rows() || !self.scrollback_queue.is_empty());
        if !reset_blocked && (pending_uploads || (present_result.is_ok() && rows_pending)) {
            self.render_requested = true;
        }
        self.dispatch_frame_dropped_events(dropped);
        self.notify_stdout_drain_if_ready();
        present_result?;
        if frame_was_dropped {
            // Do not mark the tree clean or record a clean-frame snapshot
            // when the frame was dropped; `front_buffer` still holds the
            // pre-drop screen.
            self.rebuild_hit_grid();
            return Ok(FramePassOutcome::Finished);
        }
        Ok(FramePassOutcome::Rendered)
    }

    fn render_primitive_frame(
        &mut self,
        render_size: (u32, u32),
        delta_time: f64,
    ) -> io::Result<FramePassOutcome> {
        let sideband = self.collect_primitive_sideband(render_size);
        let can_use_band = self
            .primitive
            .as_mut()
            .is_some_and(Renderer::can_skip_unchanged_frame)
            && self.can_reuse_primitive_base(render_size, &sideband);
        if self.reuse_clean_frames && !sideband.tree_dirty && can_use_band {
            self.finish_reused_primitive_frame(delta_time)?;
            return Ok(FramePassOutcome::Finished);
        }
        self.paint_primitive_buffer(render_size, delta_time, can_use_band)?;
        self.present_primitive_frame(sideband)
    }

    fn matches_headless_clean_frame(&self, render_size: (u32, u32)) -> bool {
        self.clean_frame_state.as_ref().is_some_and(|clean| {
            clean.matches(
                render_size,
                (self.config.background_color, self.selection_colors()),
                self.config.use_mouse,
                &self.headless_capabilities,
                self.headless_cell_pixel_size,
                self.captured_renderable,
            )
        })
    }

    fn paint_headless_buffer(
        &mut self,
        render_size: (u32, u32),
        delta_time: f64,
        can_use_band: bool,
    ) -> io::Result<()> {
        let background_color = self.config.background_color;
        if let Some(plan) = self.band_repaint.plan(
            super::renderer_bands::BandTarget::HeadlessBack,
            &self.root,
            render_size.0,
            render_size.1,
            can_use_band,
        ) {
            let result = with_paint_links(&mut self.headless_links, || {
                self.band_repaint.execute(
                    plan,
                    &self.root,
                    &mut self.back_buffer,
                    background_color,
                    delta_time,
                );
                self.back_buffer.drain_global_orphaned_graphemes();
                if self.verify_frame_diff {
                    verify_skipped_frame_cells(
                        &self.root,
                        &self.back_buffer,
                        background_color,
                        delta_time,
                    )?;
                }
                Ok(())
            });
            if let Err(error) = result {
                self.clean_frame_state = None;
                self.band_repaint.invalidate();
                return Err(error);
            }
        } else {
            self.back_buffer.clear(background_color);
            with_paint_links(&mut self.headless_links, || {
                self.root
                    .render_with_commands(&mut self.back_buffer, delta_time);
            });
            self.post_process.run(&mut self.back_buffer, delta_time);
            self.band_repaint.record_full_frame(
                super::renderer_bands::BandTarget::HeadlessBack,
                &self.root,
                render_size.0,
                render_size.1,
                self.post_process.is_empty(),
            );
        }
        Ok(())
    }

    fn render_headless_fallback_frame(
        &mut self,
        render_size: (u32, u32),
        delta_time: f64,
    ) -> io::Result<FramePassOutcome> {
        let can_use_band =
            self.post_process.is_empty() && self.matches_headless_clean_frame(render_size);
        if self.reuse_clean_frames && !self.root.is_subtree_dirty() && can_use_band {
            if self.verify_frame_diff {
                with_paint_links(&mut self.headless_links, || {
                    verify_skipped_frame_cells(
                        &self.root,
                        &self.back_buffer,
                        self.config.background_color,
                        delta_time,
                    )
                })?;
            }
            self.band_repaint.record_skipped_frame();
            return Ok(FramePassOutcome::Finished);
        }
        self.paint_headless_buffer(render_size, delta_time, can_use_band)?;
        Ok(FramePassOutcome::Rendered)
    }

    /// Render one frame headless (no terminal output). Returns a reference
    /// to the back buffer for testing/snapshotting.
    ///
    /// The sideband walk still runs, against
    /// [`headless_capabilities`](Self::set_headless_capabilities) since there
    /// is no terminal to detect capabilities from. Nothing presents the
    /// result; this frame's output is appended to whatever
    /// [`CliRenderer::take_headless_sideband`] has not yet collected, so
    /// calling this repeatedly without taking accumulates rather than
    /// losing earlier frames' output.
    pub fn render_frame_headless(&mut self) -> &OptimizedBuffer {
        let started = self.clock.now();
        self.render_frame_headless_untimed();
        self.record_frame_stats(started);
        &self.back_buffer
    }

    /// Render one retained frame and export it as a structured, zero-ANSI
    /// [`GpuFrameExport`](crate::renderer::GpuFrameExport) with bounded
    /// coalesced damage rectangles for native GPU presenters.
    ///
    /// Runs the full retained animation, callback, layout, `RenderCommand`
    /// compositing (including buffered layers and opacity), and hit-grid
    /// update pass without emitting ANSI bytes to stdout or a custom writer.
    /// A protected export omits live post-processing effects: a callback may
    /// retain a previously revealed frame.
    ///
    /// # Errors
    ///
    /// Returns any buffer-dimension mismatch reported during incremental diff
    /// computation.
    pub fn render_frame_export(
        &mut self,
        options: crate::renderer::GpuExportOptions,
    ) -> io::Result<crate::renderer::GpuFrameExport> {
        let started = self.clock.now();
        let result = if self.primitive.is_some() {
            self.render_primitive_frame_export(options)
        } else {
            self.render_headless_frame_export(options)
        };
        self.record_frame_stats(started);
        result
    }

    fn render_primitive_frame_export(
        &mut self,
        options: crate::renderer::GpuExportOptions,
    ) -> io::Result<crate::renderer::GpuFrameExport> {
        let delta_time = self.next_frame_delta();
        self.begin_pass(delta_time, false);
        self.run_animation_ticks();
        self.run_frame_callbacks(delta_time);
        let render_size = self.render_size();
        self.run_layout_changed_callbacks(render_size);
        self.flush_pending_selection_update();

        let sideband = self.collect_primitive_sideband(render_size);
        // A custom renderable may paint inputs it does not expose as children.
        // Protected exports must never depend on discovering them first.
        let redact_active = options.redact_secure_inputs;
        let can_reuse_base = !redact_active
            && self
                .primitive
                .as_ref()
                .is_some_and(Renderer::can_skip_unchanged_export)
            && self.can_reuse_primitive_base(render_size, &sideband);
        if self.reuse_clean_frames && !sideband.tree_dirty && can_reuse_base {
            let Some(ref mut renderer) = self.primitive else {
                return Err(io::Error::other("primitive renderer missing"));
            };
            renderer.record_unchanged_frame();
            let export = renderer.snapshot_front_frame(options);
            self.band_repaint.record_skipped_frame();
            return Ok(export);
        }

        self.paint_primitive_buffer(render_size, delta_time, can_reuse_base)?;
        let export = if redact_active {
            let mut redacted = OptimizedBuffer::new(render_size.0, render_size.1);
            redacted.clear(self.config.background_color);
            let mut redacted_links = crate::link::LinkPool::new();
            with_paint_links(&mut redacted_links, || {
                crate::retained::render_command::with_secure_input_redaction(|| {
                    self.root.render_with_commands(&mut redacted, delta_time);
                });
            });
            let Some(ref mut renderer) = self.primitive else {
                return Err(io::Error::other("primitive renderer missing"));
            };
            let live_export = renderer
                .export_frame_with_reserved(options, sideband.bytes.reserved_regions())
                .map_err(io::Error::from)?;
            // The consumer receives the masked frame, not the live front buffer.
            // Its next incremental export must repaint even unchanged cells.
            renderer.invalidate();
            let full_damage = if render_size.0 > 0 && render_size.1 > 0 {
                vec![crate::renderer::DamageRect::new(
                    0,
                    0,
                    render_size.0,
                    render_size.1,
                )]
            } else {
                Vec::new()
            };
            let meta = crate::renderer::GpuFrameMetadata {
                frame_seq: live_export.frame_seq,
                full_redraw: true,
                synchronized_output: live_export.synchronized_output,
                sync_frame: live_export.sync_frame,
                damage: &full_damage,
                cursor: live_export.cursor,
                reserved_regions: sideband.bytes.reserved_regions(),
            };
            crate::renderer::export_buffer_frame(
                &redacted,
                None,
                Some(&redacted_links),
                meta,
                options,
            )
        } else {
            let Some(ref mut renderer) = self.primitive else {
                return Err(io::Error::other("primitive renderer missing"));
            };
            renderer
                .export_frame_with_reserved(options, sideband.bytes.reserved_regions())
                .map_err(io::Error::from)?
        };
        if sideband.uploads_deferred {
            self.render_requested = true;
        }
        clean_recursive(&mut self.root);
        self.record_clean_frame();
        self.rebuild_hit_grid();
        Ok(export)
    }

    fn render_headless_frame_export(
        &mut self,
        options: crate::renderer::GpuExportOptions,
    ) -> io::Result<crate::renderer::GpuFrameExport> {
        self.render_frame_headless_untimed();
        let (width, height) = self.back_buffer.size();
        let total_cells = (width as usize).saturating_mul(height as usize);
        let (full_redraw, damage) = match self.headless_gpu_front.as_ref() {
            Some(front) if front.size() == (width, height) => {
                self.headless_gpu_diff
                    .compute_into(front, &self.back_buffer)
                    .map_err(io::Error::from)?;
                let full_redraw = self.headless_gpu_diff.should_full_redraw(total_cells);
                let damage = if full_redraw {
                    if width > 0 && height > 0 {
                        vec![crate::renderer::DamageRect::new(0, 0, width, height)]
                    } else {
                        Vec::new()
                    }
                } else {
                    self.headless_gpu_diff
                        .coalesced_damage((width, height), options.max_damage_rects)
                };
                (full_redraw, damage)
            }
            _ => {
                let full_damage = if width > 0 && height > 0 {
                    vec![crate::renderer::DamageRect::new(0, 0, width, height)]
                } else {
                    Vec::new()
                };
                (true, full_damage)
            }
        };

        self.headless_gpu_frame_seq = self.headless_gpu_frame_seq.saturating_add(1);
        let reserved_regions = self.headless_sideband.reserved_regions().to_vec();
        let export = if options.redact_secure_inputs {
            let mut redacted = OptimizedBuffer::new(width, height);
            redacted.clear(self.config.background_color);
            let mut redacted_links = crate::link::LinkPool::new();
            with_paint_links(&mut redacted_links, || {
                crate::retained::render_command::with_secure_input_redaction(|| {
                    self.root.render_with_commands(&mut redacted, 0.0);
                });
            });
            let full_damage = if width > 0 && height > 0 {
                vec![crate::renderer::DamageRect::new(0, 0, width, height)]
            } else {
                Vec::new()
            };
            let meta = crate::renderer::GpuFrameMetadata {
                frame_seq: self.headless_gpu_frame_seq,
                full_redraw: true,
                synchronized_output: self.headless_capabilities.sync_output,
                sync_frame: crate::renderer::GpuSyncFrameState {
                    sync_active: false,
                    generation: self.headless_gpu_frame_seq,
                    hold_elapsed: std::time::Duration::ZERO,
                },
                damage: &full_damage,
                cursor: crate::terminal::CursorState::default(),
                reserved_regions: &reserved_regions,
            };
            crate::renderer::export_buffer_frame(
                &redacted,
                None,
                Some(&redacted_links),
                meta,
                options,
            )
        } else {
            let meta = crate::renderer::GpuFrameMetadata {
                frame_seq: self.headless_gpu_frame_seq,
                full_redraw,
                synchronized_output: self.headless_capabilities.sync_output,
                sync_frame: crate::renderer::GpuSyncFrameState {
                    sync_active: false,
                    generation: self.headless_gpu_frame_seq,
                    hold_elapsed: std::time::Duration::ZERO,
                },
                damage: &damage,
                cursor: crate::terminal::CursorState::default(),
                reserved_regions: &reserved_regions,
            };
            crate::renderer::export_buffer_frame(
                &self.back_buffer,
                None,
                Some(&self.headless_links),
                meta,
                options,
            )
        };

        // Never diff a live frame against a buffer the consumer did not see.
        self.headless_gpu_front = (!options.redact_secure_inputs).then(|| self.back_buffer.clone());
        Ok(export)
    }

    /// The frame that [`render_frame_headless`](Self::render_frame_headless)
    /// times.
    pub(super) fn render_frame_headless_untimed(&mut self) {
        let delta_time = self.next_frame_delta();
        self.begin_pass(delta_time, true);
        self.run_animation_ticks();
        self.run_frame_callbacks(delta_time);

        let render_size = self.render_size();
        self.run_layout_changed_callbacks(render_size);
        self.flush_pending_selection_update();
        if self.back_buffer.size() != render_size {
            self.back_buffer = OptimizedBuffer::new(render_size.0, render_size.1);
        }
        let sideband_budget = self
            .max_frame_bytes
            .map(|limit| SidebandBudget::new(limit, sideband_cell_reserve(render_size, limit)));
        let mut pass = SidebandPass::new(self.frame_id, &self.headless_capabilities)
            .with_cell_pixel_size(self.headless_cell_pixel_size)
            .with_render_size(Some(render_size))
            .with_budget(sideband_budget.as_ref())
            .with_kitty_compression(self.requested_kitty_compression());
        pass.resume_count = crate::renderer::RESUME_COUNT
            .load(std::sync::atomic::Ordering::Acquire)
            .wrapping_add(self.headless_kitty_epoch);
        let (sideband, tree_dirty) = collect_frame_sideband(
            &mut self.root,
            pass,
            &mut self.sideband_teardowns,
            &mut self.sideband_teardowns_next,
        );
        let uploads_deferred = sideband_budget
            .as_ref()
            .is_some_and(SidebandBudget::uploads_deferred);
        self.image_uploads_pending = uploads_deferred;
        if uploads_deferred {
            self.render_requested = true;
            self.clean_frame_state = None;
        }
        self.kitty_status.record_frame(&sideband, None);
        let sideband_empty = sideband.is_empty();
        let headless_sideband_cap = self
            .max_frame_bytes
            .unwrap_or(crate::DEFAULT_MAX_FRAME_BYTES)
            .saturating_mul(2);
        if self
            .headless_sideband
            .byte_len()
            .saturating_add(sideband.byte_len())
            > headless_sideband_cap
        {
            self.headless_sideband = sideband;
        } else {
            self.headless_sideband.append(sideband);
        }

        let can_use_band = self.post_process.is_empty()
            && !uploads_deferred
            && sideband_empty
            && self.matches_headless_clean_frame(render_size);
        if self.reuse_clean_frames && !tree_dirty && can_use_band {
            self.band_repaint.record_skipped_frame();
            return;
        }
        if let Err(err) = self.paint_headless_buffer(render_size, delta_time, can_use_band) {
            tracing::error!(%err, "headless band repaint verification mismatch");
            return;
        }
        clean_recursive(&mut self.root);
        self.record_clean_frame();
        self.rebuild_hit_grid();
    }

    /// Set the terminal capabilities [`CliRenderer::render_frame_headless`]
    /// hands to the sideband walk.
    ///
    /// Defaults to [`Capabilities::default`] — conservative, no Kitty
    /// graphics — matching a fresh headless renderer's starting state.
    pub fn set_headless_capabilities(&mut self, caps: Capabilities) {
        self.headless_capabilities = caps;
        self.sync_session_width_method();
    }

    /// Set the exact terminal cell pixel size used by headless sideband passes.
    pub fn set_headless_cell_pixel_size(&mut self, size: Option<(u32, u32)>) {
        self.headless_cell_pixel_size = size.filter(|(width, height)| *width > 0 && *height > 0);
    }

    /// Return the sideband output every [`CliRenderer::render_frame_headless`]
    /// call has accumulated since the last call to this method, leaving an
    /// empty sideband in its place.
    ///
    /// Headless rendering never presents, so this is the only way to read
    /// back what a surface would have emitted.
    pub fn take_headless_sideband(&mut self) -> FrameSideband {
        std::mem::take(&mut self.headless_sideband)
    }

    /// Resize the renderer, logging a terminal failure for compatibility.
    ///
    /// Call [`CliRenderer::try_resize`] when the caller needs to handle that
    /// failure directly.
    pub fn resize(&mut self, width: u32, height: u32) {
        if let Err(error) = self.try_resize(width, height) {
            tracing::error!(%error, "retained renderer resize failed");
        }
    }

    /// Sync retained config, back buffer, and hit grid after `self.primitive`
    /// already resized itself (for example on terminal resume).
    pub(in crate::retained) fn sync_size_after_primitive_resize(
        &mut self,
        width: u32,
        height: u32,
    ) {
        let (width, height) =
            crate::buffer::bound_allocation(width, height, std::mem::size_of::<crate::Cell>());
        self.config.width = width;
        self.config.height = height;
        let (render_width, render_height) = self.render_size();
        if self.primitive.is_none() {
            self.back_buffer = OptimizedBuffer::new(render_width, render_height);
        } else if self.back_buffer.size() != (1, 1) {
            self.back_buffer = OptimizedBuffer::new(1, 1);
        }
        self.hit_grid.resize(render_width, render_height);
        self.hit_handles.clear();
        self.hit_rects.clear();
        self.queued_scrollback_tail = None;
        self.clean_frame_state = None;
        self.band_repaint.invalidate();
    }

    /// Resize the renderer and report a terminal clear failure.
    ///
    /// The retained state is updated before the terminal is cleared, so an
    /// error does not roll the resize back.
    ///
    /// In split-footer mode `width` and `height` are the terminal's new size,
    /// and the render area keeps the footer's height.
    pub fn try_resize(&mut self, width: u32, height: u32) -> io::Result<()> {
        let (width, height) =
            crate::buffer::bound_allocation(width, height, std::mem::size_of::<crate::Cell>());
        self.config.width = width;
        self.config.height = height;
        let resized = self
            .primitive
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.resize(width, height));
        let (render_width, render_height) = self.render_size();
        if self.primitive.is_none() {
            self.back_buffer = OptimizedBuffer::new(render_width, render_height);
        } else if self.back_buffer.size() != (1, 1) {
            self.back_buffer = OptimizedBuffer::new(1, 1);
        }
        self.hit_grid.resize(render_width, render_height);
        self.hit_handles.clear();
        self.hit_rects.clear();
        self.queued_scrollback_tail = None;
        self.clean_frame_state = None;
        self.band_repaint.invalidate();
        resized
    }
}

/// Conservative cell ANSI reserve deducted from `frame_limit` when budgeting
/// Kitty sideband uploads for a single frame (GH #51 / upstream PR #1890).
fn sideband_cell_reserve(render_size: (u32, u32), frame_limit: usize) -> usize {
    let cells = (render_size.0 as usize).saturating_mul(render_size.1 as usize);
    let per_cell = if frame_limit >= 64 * 1024 { 16 } else { 6 };
    cells.saturating_mul(per_cell).min(frame_limit / 4)
}

/// Repaint `root` into a scratch buffer of the same size as `presented` and
/// verify every cell matches `presented` (GH #40 / upstream PR #1783).
fn verify_skipped_frame_cells(
    root: &crate::retained::RootRenderable,
    presented: &OptimizedBuffer,
    background: crate::color::Rgba,
    delta_time: f64,
) -> io::Result<()> {
    let width = presented.width();
    let height = presented.height();
    let mut scratch = OptimizedBuffer::new(width, height);
    scratch.clear(background);
    root.render_with_commands(&mut scratch, delta_time);
    for y in 0..height {
        for x in 0..width {
            if let (Some(kept), Some(fresh)) = (presented.get(x, y), scratch.get(x, y))
                && !kept.bits_eq(fresh)
            {
                return Err(io::Error::other(format!(
                    "skipped clean frame verification mismatch at ({x}, {y}): kept cell {kept:?} != full repaint {fresh:?}"
                )));
            }
        }
    }
    Ok(())
}

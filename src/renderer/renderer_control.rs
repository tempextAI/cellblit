use super::{
    AnsiWriter, BoxOptions, BoxStyle, ClipRect, ClipboardTarget, CloseOutputStatus, ConsoleWriter,
    CursorStyle, Duration, EditorView, HitGrid, Instant, MousePointerStyle, Renderer, Rgba,
    SplitFooter, StatusId, StatusReport, StdoutThreadState, TitleAlign, diff, io, keep_first_error,
    stdout_thread::StdoutThread,
};

impl Renderer {
    /// Resize the renderer.
    ///
    /// Dimensions are bounded exactly as in the constructor. Without that, a
    /// bogus size query would leave `self.width`/`self.height` larger than the
    /// buffers they describe (the buffers clamp themselves), so `size()` would
    /// report cells that do not exist and every consumer loop of the form
    /// `for x in 0..size().0` would spend its time writing outside the buffer.
    ///
    /// It clears the screen, and the next [`present`](Self::present) repaints
    /// every cell of the new size. A renderer from
    /// [`new_unmanaged`](Self::new_unmanaged) writes nothing here; the repaint
    /// alone covers the new size.
    ///
    /// When pixel tracking is active (after a startup probe or
    /// [`query_cell_pixel_size`](Self::query_cell_pixel_size)), a new size
    /// also sends the pixel-size query `CSI 14 t`, as upstream's resize does,
    /// unless a query still waits for its reply or the terminal is suspended;
    /// then the query goes out when that reply arrives or on
    /// [`resume`](Self::resume). Pass input through
    /// [`filter_input`](Self::filter_input) to take the reply out of it.
    /// That reply also refills [`cell_pixel_size`](Self::cell_pixel_size); a
    /// reply to a query written before the resize never does.
    pub fn resize(&mut self, width: u32, height: u32) -> io::Result<()> {
        // In split-footer mode the size is the terminal's, and the buffers
        // hold the footer. Resizing while on the alternate screen drops any
        // parked split-footer state (upstream PR #2041, GH #73).
        let terminal_height = height;
        if self
            .parked_split
            .as_ref()
            .is_some_and(|parked| parked.terminal_size() != (width, height))
        {
            self.parked_split = None;
        }
        let mut cursor_report_needed = false;
        let mut narrow_probe_needed = false;
        let height = self.split.as_mut().map_or(height, |split| {
            let plan = split.resize(width, height);
            cursor_report_needed = plan.cursor_report_needed;
            narrow_probe_needed = plan.narrow_probe_needed;
            split.height()
        });
        self.reallocate_buffers(width, height);
        // Tell the profile the cell grid changed. Only an actual change
        // invalidates the pixel geometry; a same-size resize preserves any
        // pixel reply already on record. While the terminal keeps its pixel
        // size current, a new size also clears the pixel size that
        // `CliRenderer::resolution` reports and asks for it again with
        // `CSI 14 t`, as upstream's resize does.
        let columns = self.width.try_into().unwrap_or(u16::MAX);
        let rows = terminal_height.try_into().unwrap_or(u16::MAX);
        let pixel_query = if self.terminal.pixel_tracking() {
            self.terminal.resize_text_cell_geometry(columns, rows)
        } else {
            self.terminal.profile_set_text_cell_geometry(columns, rows);
            Ok(())
        };
        // A footer above the bottom of the screen asks where the terminal
        // moved it. The request goes out now, while the cursor is still where
        // the last frame left it, and the next frame waits for the reply. A
        // resize to the same size asks nothing and leaves the wait as it is.
        let cursor_report =
            self.split
                .as_mut()
                .filter(|_| cursor_report_needed)
                .map_or(Ok(()), |split| {
                    let requested = self.terminal.request_cursor_report();
                    if matches!(requested, Ok(true)) {
                        split.wait_for_seed(Instant::now());
                    } else {
                        split.cancel_relocation();
                    }
                    requested.map(|_| ())
                });
        let narrow_probe =
            self.split
                .as_mut()
                .filter(|_| narrow_probe_needed)
                .map_or(Ok(()), |split| {
                    let requested = self.terminal.request_text_area_size();
                    if matches!(requested, Ok(true)) {
                        split.wait_for_narrow_verify(Instant::now());
                    } else {
                        split.cancel_narrow_verify();
                    }
                    requested.map(|_| ())
                });
        // An unmanaged renderer leaves the screen to its caller; the forced
        // repaint on the next present still covers every cell of the new size.
        // A split footer erases only its own rows, on the next present: a
        // clear here would take the appended output with it.
        let cleared = if self.terminal.restore_on_drop() && self.split.is_none() {
            self.terminal.clear()
        } else {
            Ok(())
        };
        pixel_query
            .and(cursor_report)
            .and(narrow_probe)
            .and(cleared)
    }

    /// Give the buffers, hit grids, and overlay layers a new size, bounded
    /// as in the constructor, and repaint every cell on the next present.
    pub(super) fn reallocate_buffers(&mut self, width: u32, height: u32) {
        let (width, height) =
            crate::buffer::bound_allocation(width, height, std::mem::size_of::<crate::Cell>());
        self.width = width;
        self.height = height;
        self.front_buffer
            .resize_with_pool(&mut self.grapheme_pool, width, height);
        self.back_buffer
            .resize_with_pool(&mut self.grapheme_pool, width, height);
        self.front_hit_grid = HitGrid::new(width, height);
        self.back_hit_grid = HitGrid::new(width, height);
        if self.coalesced_pending {
            self.coalesced_pending = false;
            self.held_sideband = None;
        }
        // Release lazily-allocated coalesced buffer on resize when idle.
        self.coalesced_buffer = None;
        self.resize_overlay_layers(width, height);
        self.hit_scissor.clear();
        // Clear cached diff (it will grow as needed on next present)
        self.cached_diff.clear();
        self.manual_dirty_regions.clear();
        self.force_redraw = true;
        self.trim_scratch_buffers();
    }

    /// Shrink ANSI and diff staging buffers after burst frames or shrinks so
    /// multi-megabyte spikes do not stay pinned indefinitely.
    pub(super) fn trim_scratch_buffers(&mut self) {
        const MAX_SCRATCH: usize = 256 * 1024;
        if self.scratch_buffer.capacity() > MAX_SCRATCH {
            self.scratch_buffer.clear();
            self.scratch_buffer.shrink_to(MAX_SCRATCH);
        }
        if self.frame_stage_buffer.capacity() > MAX_SCRATCH {
            self.frame_stage_buffer.clear();
            self.frame_stage_buffer.shrink_to(MAX_SCRATCH);
        }
        if self.encode_buffer.capacity() > MAX_SCRATCH {
            self.encode_buffer.clear();
            self.encode_buffer.shrink_to(MAX_SCRATCH);
        }
        let max_cells = (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(2)
            .max(1024);
        self.cached_diff.shrink_to(max_cells);
        let max_rows = (self.height as usize).saturating_mul(4).max(128);
        if self.manual_dirty_regions.capacity() > max_rows {
            self.manual_dirty_regions.shrink_to(max_rows);
        }
        if self.pending_row_plans.capacity() > max_rows {
            self.pending_row_plans.shrink_to(max_rows);
        }
        self.scroll_scratch.trim(self.height as usize);
        self.row_shift_scratch.trim(self.height as usize);
    }

    /// Set cursor position.
    ///
    /// In split-footer mode `y` is a footer row; before the first frame puts
    /// the footer on screen only the visibility changes.
    pub fn set_cursor(&mut self, x: u32, y: u32, visible: bool) -> io::Result<()> {
        if visible {
            self.terminal.show_cursor()?;
            match self.split.as_mut() {
                None => self.terminal.move_cursor(x, y)?,
                Some(split) => {
                    if let Some(top) = split.top() {
                        self.terminal.move_cursor(x, y.saturating_add(top))?;
                        self.terminal.flush()?;
                        split.cursor_moved_to(y);
                    }
                }
            }
        } else {
            self.terminal.hide_cursor()?;
        }
        Ok(())
    }

    /// Set cursor style.
    pub fn set_cursor_style(&mut self, style: CursorStyle, blinking: bool) -> io::Result<()> {
        self.terminal.set_cursor_style(style, blinking)
    }

    /// Set the terminal mouse pointer shape.
    pub fn set_mouse_pointer(&mut self, style: MousePointerStyle) -> io::Result<()> {
        self.terminal.set_mouse_pointer(style)
    }

    /// Set window title.
    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        self.terminal.set_title(title)
    }

    /// Push the Kitty keyboard protocol with `flags` and flush it to the
    /// terminal; see [`Terminal::enable_kitty_keyboard`](crate::terminal::Terminal::enable_kitty_keyboard).
    ///
    /// # Errors
    ///
    /// Propagates the terminal write or flush error.
    pub fn enable_kitty_keyboard(&mut self, flags: u32) -> io::Result<()> {
        self.terminal.enable_kitty_keyboard(flags)?;
        self.terminal.flush()
    }

    /// Pop the Kitty keyboard protocol if it was pushed, and flush the pop;
    /// see [`Terminal::disable_kitty_keyboard`](crate::terminal::Terminal::disable_kitty_keyboard).
    ///
    /// # Errors
    ///
    /// Propagates the terminal write or flush error.
    pub fn disable_kitty_keyboard(&mut self) -> io::Result<()> {
        self.terminal.disable_kitty_keyboard()?;
        self.terminal.flush()
    }

    /// The Kitty keyboard flags currently pushed, or 0 when none are.
    #[must_use]
    pub const fn kitty_keyboard_flags(&self) -> u32 {
        self.terminal.kitty_keyboard_flags()
    }

    /// Send a desktop notification through the renderer's terminal.
    ///
    /// Capability-gated and fire-and-forget: writes nothing unless the
    /// detected terminal handles OSC 9 or OSC 777 (a managed GenTerm pane,
    /// `GENTERM_ENV=1`, is one). An empty `title` emits OSC 9, a non-empty
    /// one OSC 777; see [`Terminal::notify`](crate::terminal::Terminal::notify) for the forms and the control
    /// filtering.
    ///
    /// # Errors
    ///
    /// Returns the underlying write error.
    pub fn notify(&mut self, title: &str, body: &str) -> io::Result<()> {
        self.terminal.notify(title, body)
    }

    /// Report the program's state through the renderer's terminal.
    ///
    /// See [`Terminal::set_status`](crate::terminal::Terminal::set_status) for the forms, the change filter and the
    /// rate limit. A report held by the rate limit goes out with a later
    /// [`present`](Self::present).
    ///
    /// # Errors
    ///
    /// Returns the underlying write error.
    pub fn set_status(&mut self, report: &StatusReport) -> io::Result<()> {
        self.terminal.set_status(report)
    }

    /// Remove a program status record and its children; `None` removes every
    /// record. See [`Terminal::clear_status`](crate::terminal::Terminal::clear_status).
    ///
    /// # Errors
    ///
    /// Returns the underlying write error.
    pub fn clear_status(&mut self, id: Option<&StatusId>) -> io::Result<()> {
        self.terminal.clear_status(id)
    }

    /// Set the root record's progress; `None` is indeterminate. See
    /// [`Terminal::set_progress`](crate::terminal::Terminal::set_progress).
    ///
    /// # Errors
    ///
    /// Returns the underlying write error.
    pub fn set_progress(&mut self, percent: Option<u8>) -> io::Result<()> {
        self.terminal.set_progress(percent)
    }

    /// Store the terminal's `OSC7577_TOKEN` for OSC 7577 Program Resume
    /// reports (upstream PRs #2266, #2267, #2283).
    pub fn set_program_resume_token(&mut self, token: impl Into<String>) {
        self.terminal.set_program_resume_token(token);
    }

    /// Report an OSC 7577 Program Resume command through the renderer's
    /// terminal.
    ///
    /// # Errors
    ///
    /// Returns invalid-input errors for disallowed commands or propagates
    /// writer I/O failures.
    pub fn set_program_resume(&mut self, argv: &[&str], cwd: Option<&str>) -> io::Result<bool> {
        self.terminal.set_program_resume(argv, cwd)
    }

    /// Clear the terminal's stored OSC 7577 Program Resume record.
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn clear_program_resume(&mut self) -> io::Result<bool> {
        self.terminal.clear_program_resume()
    }

    /// Enable terminal focus reporting (`DECSET 1004`, upstream PR #2239).
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn enable_focus_reporting(&mut self) -> io::Result<()> {
        self.terminal.enable_focus_reporting()
    }

    /// Disable terminal focus reporting (`DECRST 1004`).
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn disable_focus_reporting(&mut self) -> io::Result<()> {
        self.terminal.disable_focus_reporting()
    }

    /// Whether terminal focus reporting is currently enabled.
    #[must_use]
    pub const fn focus_reporting_enabled(&self) -> bool {
        self.terminal.focus_reporting_enabled()
    }

    /// Write UTF-8 text to a terminal clipboard through OSC 52.
    pub fn write_clipboard(&mut self, target: ClipboardTarget, text: &str) -> io::Result<()> {
        self.terminal.write_clipboard(target, text)
    }

    /// Copy UTF-8 text to the standard clipboard target.
    pub fn copy_to_clipboard(&mut self, text: &str) -> io::Result<()> {
        self.terminal.copy_to_clipboard(text)
    }

    /// Clear a terminal clipboard target through OSC 52.
    pub fn clear_clipboard(&mut self, target: ClipboardTarget) -> io::Result<()> {
        self.terminal.clear_clipboard(target)
    }

    /// Current OSC 52 support state reported by the terminal.
    #[must_use]
    pub const fn osc52_support(&self) -> crate::terminal::Osc52Support {
        self.terminal.osc52_support()
    }

    /// Copy an editor's selected text to the standard clipboard target.
    ///
    /// Returns `false` and writes nothing when the editor has no selection.
    pub fn copy_editor_selection(&mut self, editor: &EditorView) -> io::Result<bool> {
        let Some(text) = editor.selected_text() else {
            return Ok(false);
        };
        self.copy_to_clipboard(&text)?;
        Ok(true)
    }

    /// Whether diffed frames are checked cell-for-cell against the full back
    /// buffer before swapping (GH #40 / upstream PR #1783). Defaults to `false`.
    #[must_use]
    pub const fn verify_frame_diff(&self) -> bool {
        self.verify_frame_diff
    }

    /// Enable or disable cell-for-cell verification comparing each diffed or
    /// skipped frame against a full repaint (GH #40 / upstream PR #1783).
    ///
    /// When enabled, [`present`](Self::present) verifies that applying the
    /// computed scroll shift, row transforms, and dirty regions onto the
    /// previous front buffer reproduces every cell of the back buffer,
    /// returning an [`io::Error`] naming the first differing `(x, y)` cell on
    /// mismatch.
    pub fn set_verify_frame_diff(&mut self, enabled: bool) {
        self.verify_frame_diff = enabled;
    }

    /// Maximum encoded bytes allowed in a single presented frame, or `None` when
    /// unlimited (GH #51 / upstream PR #1890; defaults to
    /// [`DEFAULT_MAX_FRAME_BYTES`](crate::renderer::DEFAULT_MAX_FRAME_BYTES)).
    #[must_use]
    pub const fn max_frame_bytes(&self) -> Option<usize> {
        self.max_frame_bytes
    }

    /// Set the single-frame encoded output byte limit, or `None` to disable it
    /// (GH #51 / upstream PR #1890).
    pub fn set_max_frame_bytes(&mut self, limit: Option<usize>) {
        self.max_frame_bytes = limit;
    }

    /// Register or clear a callback invoked once per distinct oversized dropped
    /// frame or split-footer scrollback commit (GH #51 / upstream PR #1890).
    pub fn set_on_frame_dropped(
        &mut self,
        callback: Option<Box<dyn FnMut(super::FrameDroppedEvent) + Send + Sync>>,
    ) {
        self.on_frame_dropped = callback.map(std::panic::AssertUnwindSafe);
    }

    /// Total frames and split-footer scrollback commits dropped for exceeding
    /// [`max_frame_bytes`](Self::max_frame_bytes).
    #[must_use]
    pub const fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// Cumulative encoded bytes dropped for exceeding
    /// [`max_frame_bytes`](Self::max_frame_bytes).
    #[must_use]
    pub const fn dropped_frame_bytes(&self) -> u64 {
        self.dropped_frame_bytes
    }

    /// Whether deferred image or graphics sideband output is waiting for a
    /// subsequent frame.
    #[must_use]
    pub fn image_uploads_pending(&self) -> bool {
        self.held_sideband
            .as_ref()
            .is_some_and(|sideband| !sideband.is_empty())
    }

    /// Drain queued `frame:dropped` events for forwarding to `CliRenderer` listeners.
    pub(crate) fn take_frame_dropped_events(&mut self) -> Vec<super::FrameDroppedEvent> {
        std::mem::take(&mut self.pending_frame_dropped_events)
    }

    /// Bytes currently held in `held_sideband` waiting for the next frame.
    pub(crate) fn held_sideband_bytes(&self) -> usize {
        self.held_sideband
            .as_ref()
            .map_or(0, super::FrameSideband::byte_len)
    }

    /// Whether the most recent `present` call dropped the frame.
    pub(crate) const fn last_present_dropped(&self) -> bool {
        self.last_present_dropped
    }

    /// Encoded cell-buffer byte length of the last successfully written frame.
    pub(crate) const fn last_written_cell_bytes(&self) -> usize {
        self.last_written_cell_bytes
    }

    /// Enable or disable the dedicated background stdout writer thread
    /// (GH #46 / upstream PRs #1858, #1881).
    ///
    /// When enabled, staged frames and terminal control sequences are written
    /// on a dedicated `"opentui-stdout"` thread so slow links do not stall the
    /// application's input loop, and intermediate frames arriving while a frame
    /// is in flight coalesce into the next diff. Disabling drains pending
    /// output and reclaims the underlying writer for synchronous output.
    ///
    /// # Errors
    ///
    /// Propagates OS thread creation errors when enabling, or pending writer
    /// I/O errors when disabling.
    pub fn set_stdout_thread_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.stdout_thread_explicitly_configured = true;
        if !enabled {
            self.resume_stdout_thread = false;
        }
        self.set_stdout_thread_enabled_inner(enabled)
    }

    pub(super) fn enable_stdout_thread_auto(&mut self) -> io::Result<()> {
        self.set_stdout_thread_enabled_inner(true)
    }

    fn set_stdout_thread_enabled_inner(&mut self, enabled: bool) -> io::Result<()> {
        if enabled == self.stdout_thread.is_some() {
            return Ok(());
        }
        if enabled {
            let custom_writer = self.terminal.uses_custom_writer();
            let initial_modes = self.terminal.mode_snapshot();
            let thread = StdoutThread::spawn_from_writer(
                self.terminal.writer_mut(),
                custom_writer,
                initial_modes,
            )?;
            self.stdout_thread = Some(thread);
            return Ok(());
        }
        let mut failure: Option<io::Error> = None;
        keep_first_error(&mut failure, self.flush_stdout_thread());
        if let Some(thread) = self.stdout_thread.take() {
            let outcome = thread.shutdown_and_reclaim(false);
            keep_first_error(&mut failure, outcome.error);
            if let Some(writer) = outcome.writer {
                self.terminal
                    .writer_mut()
                    .restore_from_stdout_thread(writer);
            } else if !self.terminal.uses_custom_writer() {
                self.terminal
                    .writer_mut()
                    .restore_from_stdout_thread(ConsoleWriter::stdout());
            }
        }
        if let Some(mut buf) = self.coalesced_buffer.take() {
            buf.clear_with_pool(&mut self.grapheme_pool, self.background);
        }
        failure.map_or(Ok(()), Err)
    }

    /// Whether the dedicated background stdout writer thread is currently active.
    #[must_use]
    pub const fn stdout_thread_enabled(&self) -> bool {
        self.stdout_thread.is_some()
    }

    /// Current activity state of the background stdout writer thread
    /// ([`StdoutThreadState::Idle`] when disabled).
    #[must_use]
    pub fn stdout_thread_state(&self) -> StdoutThreadState {
        self.stdout_thread
            .as_ref()
            .map_or(StdoutThreadState::Idle, StdoutThread::state)
    }

    /// Poll the background stdout writer thread: surface any background write
    /// error and submit a pending coalesced frame once the worker is idle.
    pub fn poll_stdout_thread(&mut self) -> io::Result<()> {
        if let Some(thread) = self.stdout_thread.as_ref() {
            thread.take_error()?;
        }
        if self.coalesced_pending && self.stdout_thread_state() == StdoutThreadState::Idle {
            self.present_coalesced_frame()?;
        }
        Ok(())
    }

    /// Wait until any in-flight frame, coalesced frame, and queued control
    /// writes have been written and flushed on the background stdout thread.
    pub fn flush_stdout_thread(&mut self) -> io::Result<()> {
        if let Some(thread) = self.stdout_thread.as_ref() {
            thread.wait_until_idle()?;
        }
        if self.coalesced_pending {
            self.present_coalesced_frame()?;
            if let Some(thread) = self.stdout_thread.as_ref() {
                thread.wait_until_idle()?;
            }
        }
        Ok(())
    }

    /// Discard any unsent coalesced frame and held sideband waiting behind an
    /// in-flight stdout write.
    pub fn drop_queued_stdout(&mut self) {
        self.coalesced_pending = false;
        self.held_sideband = None;
        if let Some(mut buf) = self.coalesced_buffer.take() {
            buf.clear_with_pool(&mut self.grapheme_pool, self.background);
        }
    }

    /// Configure the stall and maximum-wait timeouts used when draining queued
    /// stdout output during [`cleanup`](Self::cleanup) or
    /// [`cleanup_with_close_status`](Self::cleanup_with_close_status)
    /// (GH #46 / upstream PRs #1872, #1893).
    pub fn set_stdout_close_timeouts(&mut self, stall_timeout: Duration, max_wait: Duration) {
        self.stdout_close_stall_timeout = stall_timeout;
        self.stdout_close_max_wait = max_wait;
    }

    /// Number of intermediate frames coalesced while the background stdout
    /// thread was busy writing an earlier frame.
    #[must_use]
    pub const fn coalesced_frames(&self) -> u64 {
        self.coalesced_frames
    }

    /// Whether a coalesced frame is waiting for the background stdout thread.
    #[must_use]
    pub(crate) const fn has_coalesced_frame(&self) -> bool {
        self.coalesced_pending
    }

    /// Drain or abort the active stdout thread using the configured close
    /// timeouts, reclaiming the underlying writer into `self.terminal`.
    pub(super) fn stop_stdout_thread_with_timeouts(
        &mut self,
    ) -> (CloseOutputStatus, Option<io::Error>) {
        if self.stdout_thread.is_none() {
            return (CloseOutputStatus::Drained, None);
        }
        let close_started = Instant::now();
        let stall_timeout = self.stdout_close_stall_timeout;
        let max_wait = self.stdout_close_max_wait;
        let mut failure: Option<io::Error> = None;

        let mut drained = self.stdout_thread.as_ref().is_none_or(|thread| {
            thread.wait_for_idle_with_timeouts(stall_timeout, max_wait, close_started)
        });
        if drained && self.coalesced_pending {
            keep_first_error(&mut failure, self.present_coalesced_frame().map(|_| ()));
            drained = self.stdout_thread.as_ref().is_none_or(|thread| {
                thread.wait_for_idle_with_timeouts(stall_timeout, max_wait, close_started)
            });
        }

        if let Some(thread) = self.stdout_thread.take() {
            let outcome = thread.shutdown_and_reclaim(!drained);
            let output_failed = outcome.error.is_err();
            keep_first_error(&mut failure, outcome.error);
            if let Some(writer) = outcome.writer {
                self.terminal
                    .writer_mut()
                    .restore_from_stdout_thread(writer);
            } else if !self.terminal.uses_custom_writer() {
                self.terminal
                    .writer_mut()
                    .restore_from_stdout_thread(ConsoleWriter::stdout());
            }
            if outcome.sync_may_be_open {
                keep_first_error(&mut failure, self.terminal.end_sync());
            }
            if !drained || output_failed {
                // A queued switch can be lost on timeout or a write error.
                self.terminal
                    .reconcile_dropped_output(outcome.delivered_modes);
            }
            if !drained {
                // The raw output API can enable bracketed paste without
                // updating Terminal's mode flags. Reset it on a late close.
                keep_first_error(
                    &mut failure,
                    self.terminal
                        .write_output(crate::ansi::sequences::BRACKETED_PASTE_OFF.as_bytes()),
                );
            }
        }
        self.drop_queued_stdout();

        let status = if drained {
            CloseOutputStatus::Drained
        } else {
            CloseOutputStatus::DroppedQueuedAfterTimeout
        };
        (status, failure)
    }

    /// Register a hit area for mouse testing.
    pub fn register_hit_area(&mut self, x: u32, y: u32, width: u32, height: u32, id: u32) {
        let rect = ClipRect::new(x as i32, y as i32, width, height);
        if let Some(intersect) = self.hit_scissor.current().intersect(&rect) {
            if !intersect.is_empty() {
                let hit_grid = if self.active_hit_layer == 0 {
                    &mut self.back_hit_grid
                } else {
                    let width = self.width;
                    let height = self.height;
                    let grid = self
                        .layer_hit_grids
                        .entry(self.active_hit_layer)
                        .or_insert_with(|| HitGrid::new(width, height));
                    if grid.size() != (width, height) {
                        grid.resize(width, height);
                    }
                    self.layers_dirty = true;
                    grid
                };

                hit_grid.register(
                    intersect.x.max(0) as u32,
                    intersect.y.max(0) as u32,
                    intersect.width,
                    intersect.height,
                    id,
                );
            }
        }
    }

    /// Test which hit area contains a point.
    #[must_use]
    pub fn hit_test(&self, x: u32, y: u32) -> Option<u32> {
        self.front_hit_grid.test(x, y)
    }

    /// Push a hit-scissor rectangle (for hit testing).
    pub fn push_hit_scissor(&mut self, rect: ClipRect) {
        self.hit_scissor.push(rect);
    }

    /// Pop a hit-scissor rectangle.
    pub fn pop_hit_scissor(&mut self) {
        self.hit_scissor.pop();
    }

    /// Clear all hit-scissor rectangles.
    pub fn clear_hit_scissors(&mut self) {
        self.hit_scissor.clear();
    }

    /// Force next present to do a full redraw.
    pub fn invalidate(&mut self) {
        self.force_redraw = true;
    }

    /// Monotonic epoch bumped whenever screen clears (`ESC[2J]` / `ESC[3J]`)
    /// or screen switches invalidate transmitted Kitty images (upstream PR #2251).
    pub(crate) const fn kitty_image_epoch(&self) -> usize {
        self.terminal.kitty_image_epoch()
    }

    /// Whether this renderer manages terminal lifecycle (not created via `new_unmanaged`).
    pub(crate) fn is_managed(&self) -> bool {
        self.terminal.restore_on_drop()
    }

    /// Mark transmitted Kitty images as lost so the next retained frame sends
    /// visible images again (upstream PR #2251).
    pub fn invalidate_kitty_images(&mut self) {
        self.terminal.bump_kitty_image_epoch();
    }

    /// Write raw terminal output directly to the underlying terminal writer.
    ///
    /// If `bytes` contains `ESC[2J]` or `ESC[3J]`, transmitted Kitty images are
    /// marked lost so the next retained frame sends visible images again
    /// (upstream PR #2251).
    ///
    /// # Errors
    ///
    /// Returns any underlying terminal write or flush error.
    pub fn write_terminal_output(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.terminal.write_output(bytes)?;
        self.terminal.flush()
    }

    /// Cleanup and restore terminal state.
    ///
    /// In split-footer mode this first erases the footer's rows and puts the
    /// cursor on the row below the last appended output; a second cleanup
    /// writes those bytes no more. Right after a resize, while the resize
    /// still waits for its cursor report, the erase moves relative to the
    /// cursor, as [`set_screen_mode`](Self::set_screen_mode) describes.
    ///
    /// When the background stdout writer thread is active, queued output drains
    /// within the configured close timeouts before terminal restoration runs;
    /// see [`cleanup_with_close_status`](Self::cleanup_with_close_status).
    pub fn cleanup(&mut self) -> io::Result<()> {
        self.cleanup_with_close_status().map(|_| ())
    }

    /// Cleanup and restore terminal state, reporting whether queued background
    /// stdout output drained cleanly or was dropped after hitting a close
    /// timeout (GH #46 / upstream PRs #1872, #1893).
    pub fn cleanup_with_close_status(&mut self) -> io::Result<CloseOutputStatus> {
        if let Some(split) = self.split.as_mut()
            && split.replay_reset_pending()
        {
            split.cancel_replay_reset();
            self.drop_queued_stdout();
        }
        let (close_status, mut failure) = self.stop_stdout_thread_with_timeouts();

        // A cursor report already read says where a resize moved the footer.
        self.seed_split_footer();
        if close_status == CloseOutputStatus::Drained {
            keep_first_error(&mut failure, self.flush_split_footer_rows());
        } else if let Some(split) = self.split.as_mut() {
            // Drop queued split-footer backlog on slow-link timeout so
            // terminal restoration sequences go out promptly.
            split.commit_pending_rows();
        }
        let footer_exit = self.split.as_mut().map_or_default(SplitFooter::exit_bytes);
        if !footer_exit.is_empty() {
            keep_first_error(&mut failure, self.terminal.write_output(&footer_exit));
        }
        // If exiting directly from the alternate screen with a parked split
        // footer on the primary screen, leave the alternate screen first and
        // erase the parked footer rows before final terminal cleanup.
        if let Some(mut parked) = self.parked_split.take() {
            keep_first_error(&mut failure, self.terminal.leave_alt_screen());
            let exit = parked.exit_bytes();
            if !exit.is_empty() {
                keep_first_error(&mut failure, self.terminal.write_output(&exit));
            }
        }
        keep_first_error(&mut failure, self.terminal.cleanup());
        failure.map_or(Ok(close_status), Err)
    }

    /// Write rows queued above a split footer that no frame has written, as
    /// when the last frame was held for a cursor report, so that cleanup
    /// keeps them. The footer goes where it is already known to be; nothing
    /// waits for the report.
    pub(super) fn flush_split_footer_rows(&mut self) -> io::Result<()> {
        if !self
            .split
            .as_ref()
            .is_some_and(SplitFooter::has_pending_rows)
        {
            return Ok(());
        }
        let color_mode = self.sync_output_policy();
        let link_policy = self.link_pool.policy().clone();
        let styled_underlines = self.terminal.capabilities().styled_underlines;
        self.scratch_buffer.clear();
        let flushed = self.split.as_mut().map_or(Ok(()), |split| {
            let mut writer = AnsiWriter::with_buffer(
                &mut self.scratch_buffer,
                color_mode,
                std::mem::take(&mut self.encode_buffer),
            );
            writer.set_link_policy(link_policy);
            writer.set_styled_underlines(styled_underlines);
            split.write_prefix_without_replay(&mut writer);
            writer.reset();
            let result = writer.flush();
            self.encode_buffer = writer.into_buffer();
            result
        });
        let written = flushed.and_then(|()| self.terminal.write_output(&self.scratch_buffer));
        if written.is_ok()
            && let Some(split) = self.split.as_mut()
        {
            split.commit_pending_rows();
        }
        written
    }

    pub(super) fn update_stats(&mut self, cells_updated: usize, bytes_written: usize) {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last_present_at);
        self.last_present_at = now;

        self.stats.frames = self.stats.frames.saturating_add(1);
        self.stats.last_frame_time = frame_time;
        self.stats.last_frame_cells = cells_updated;
        self.stats.fps = if frame_time.as_secs_f32() > 0.0 {
            1.0 / frame_time.as_secs_f32()
        } else {
            0.0
        };

        self.throughput.frames = self.stats.frames;
        self.throughput.last_frame_cells = cells_updated;
        self.throughput.cells_changed = self
            .throughput
            .cells_changed
            .saturating_add(cells_updated as u64);
        self.throughput.last_frame_bytes = bytes_written;
        self.throughput.bytes_written = self
            .throughput
            .bytes_written
            .saturating_add(bytes_written as u64);

        let buffer_bytes = self.front_buffer.byte_size() + self.back_buffer.byte_size();
        let hitgrid_bytes = self.front_hit_grid.byte_size() + self.back_hit_grid.byte_size();
        self.stats.buffer_bytes = buffer_bytes;
        self.stats.hitgrid_bytes = hitgrid_bytes;
        self.stats.total_bytes = buffer_bytes + hitgrid_bytes;
    }

    pub(super) fn draw_debug_overlay(&mut self) {
        let stats = &self.stats;
        let total_cells = (self.width as usize).saturating_mul(self.height as usize);
        let dirty_regions = self.cached_diff.dirty_regions.len();
        let layers = self.layers.len();
        let pool_stats = self.grapheme_pool.stats();
        let pool_mem = self.grapheme_pool.get_memory_usage();
        let mem_total = stats.total_bytes.saturating_add(pool_mem);

        let lines = [
            format!(
                "FPS: {:.1} ({:.1}ms)",
                stats.fps,
                stats.last_frame_time.as_secs_f32() * 1000.0
            ),
            format!("Cells: {} / {}", stats.last_frame_cells, total_cells),
            format!("Dirty: {dirty_regions} regions"),
            format!("Layers: {layers}"),
            format!(
                "Pool: {}/{} active",
                pool_stats.active_slots, pool_stats.total_slots
            ),
            format!("Mem: {mem_total} B"),
        ];

        let title = "Debug";
        let max_line_width = lines
            .iter()
            .map(|line| crate::unicode::display_width(line))
            .max()
            .unwrap_or(0);
        let min_width = crate::unicode::display_width(title).saturating_add(4);
        let inner_width = max_line_width.max(min_width);
        let box_w = u32::try_from(inner_width.saturating_add(2)).unwrap_or(u32::MAX);
        let box_h = u32::try_from(lines.len().saturating_add(2)).unwrap_or(u32::MAX);

        if box_w < 2 || box_h < 2 || self.width < 2 || self.height < 2 {
            return;
        }

        let (mut x, mut y) = self.debug_overlay_position;
        let max_x = self.width.saturating_sub(box_w);
        let max_y = self.height.saturating_sub(box_h);
        x = x.min(max_x);
        y = y.min(max_y);

        let border_style = crate::style::Style::fg(Rgba::WHITE).with_bold();
        let mut options = BoxOptions::new(BoxStyle::rounded(border_style));
        options.fill = Some(Rgba::BLACK.with_alpha(0.6));
        options.title = Some(title.to_string());
        options.title_align = TitleAlign::Left;

        self.back_buffer
            .draw_box_with_options(x, y, box_w, box_h, options);

        let text_style = crate::style::Style::fg(Rgba::WHITE);
        for (idx, line) in lines.iter().enumerate() {
            let row = y.saturating_add(1 + idx as u32);
            self.back_buffer
                .draw_text(x.saturating_add(1), row, line, text_style);
        }
    }

    pub(super) fn clear_overlay_layers(&mut self) {
        for layer in self.layers.values_mut() {
            layer.clear_transparent_with_pool(&mut self.grapheme_pool);
        }
        for grid in self.layer_hit_grids.values_mut() {
            grid.clear();
        }
        self.active_hit_layer = 0;
        self.layers_dirty = false;
    }

    fn resize_overlay_layers(&mut self, width: u32, height: u32) {
        for layer in self.layers.values_mut() {
            layer.resize_with_pool(&mut self.grapheme_pool, width, height);
            layer.clear_transparent_with_pool(&mut self.grapheme_pool);
        }
        for grid in self.layer_hit_grids.values_mut() {
            grid.resize(width, height);
        }
        self.active_hit_layer = 0;
        self.layers_dirty = false;
    }

    pub(super) fn append_manual_dirty_regions(&mut self) {
        if self.manual_dirty_regions.is_empty() {
            return;
        }
        self.cached_diff
            .dirty_regions
            .reserve(self.manual_dirty_regions.len());
        for rect in &self.manual_dirty_regions {
            self.cached_diff.dirty_regions.push(diff::DirtyRegion::new(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
            ));
        }
    }
}

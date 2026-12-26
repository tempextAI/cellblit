use super::{
    CleanFrameState, CliRenderer, Clock, CloseOutputStatus, Event, HitRegistration, InputOutcome,
    KeyDispatch, KeyEvent, KeyEventType, KeyInput, KeyInputEvent, LifecyclePass, ListenerId,
    MouseButton, MouseDispatch, MouseEvent, MouseEventKind, OptimizedBuffer, PasteEvent,
    PixelResolution, RenderContext, Renderable, RenderableHandle, RenderableMouseEvent,
    RenderableMouseEventType, Renderer, ScreenMode, clean_recursive, find_renderable_by_handle,
    find_renderable_by_handle_mut, has_selection_recursive, io, lifecycle_pass_recursive,
    mouse_bubble_chain,
};

impl CliRenderer {
    /// The screen the renderer draws on: the alternate screen for
    /// [`with_terminal`](Self::with_terminal) and
    /// [`with_terminal_config`](Self::with_terminal_config), split-footer mode
    /// for [`with_terminal_split_footer`](Self::with_terminal_split_footer),
    /// or the mode last set with [`set_screen_mode`](Self::set_screen_mode).
    /// `None` headless and after the renderer is destroyed, when there is no
    /// screen. Upstream's counterpart is the `screenMode` getter.
    #[must_use]
    pub fn screen_mode(&self) -> Option<ScreenMode> {
        self.primitive.as_ref().map(Renderer::screen_mode)
    }

    /// Switch to another screen mode at runtime.
    ///
    /// The render area takes the new mode's size at once: the footer in
    /// split-footer mode, the terminal's size in the others. The next
    /// [`render_frame`](Self::render_frame) lays the tree out in it, and a
    /// render is requested through
    /// [`take_render_request`](Self::take_render_request). Leaving
    /// split-footer mode first writes the commits still queued for
    /// scrollback above the footer, then erases the footer; entering it puts
    /// the footer at the bottom of the screen, below the main-screen frame,
    /// when it comes from the main screen or from an alternate screen entered
    /// from the main screen, and below the cursor from a cursor report when
    /// it comes from another alternate screen, and the scrollback tail column
    /// starts again at 0. See
    /// [`Renderer::set_screen_mode`] for what reaches the terminal. Upstream's
    /// counterpart is the `screenMode` setter, which refuses to leave
    /// split-footer mode while it captures stdout; this crate accepts
    /// [`ExternalOutputMode::CaptureStdout`](crate::retained::ExternalOutputMode::CaptureStdout) in every mode, where outside
    /// split-footer mode the application drains the queue.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is headless or has
    /// been destroyed, or for a split-footer height of 0, and the terminal
    /// write error otherwise. On a write error the renderer is in the new
    /// mode anyway.
    pub fn set_screen_mode(&mut self, mode: ScreenMode) -> io::Result<()> {
        let Some(renderer) = self.primitive.as_ref() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "changing the screen mode needs a terminal-backed renderer",
            ));
        };
        if matches!(mode, ScreenMode::SplitFooter { footer_height: 0 }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "split-footer mode needs a footer height greater than 0",
            ));
        }
        let current_mode = renderer.screen_mode();
        if mode == current_mode {
            return Ok(());
        }
        if !renderer.is_managed() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "an unmanaged renderer leaves the screen mode to its caller",
            ));
        }
        let was_split = renderer.is_split_footer();
        let leaves_screen =
            (current_mode == ScreenMode::AlternateScreen) != (mode == ScreenMode::AlternateScreen);
        if was_split && !matches!(mode, ScreenMode::SplitFooter { .. }) {
            // Flush any held unfinished stdout line before draining the queue
            // so nothing is omitted or leaks across screen modes (PR #2067).
            self.flush_pending_stdout_utf8();
            self.flush_pending_stdout_row_all();
            let Some(renderer) = self.primitive.as_mut() else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "changing the screen mode needs a terminal-backed renderer",
                ));
            };
            for commit in self.scrollback_queue.drain() {
                let row_widths = commit.row_widths();
                renderer.append_above_footer(
                    commit.snapshot,
                    row_widths,
                    commit.start_on_new_line,
                    commit.trailing_newline,
                )?;
            }
            self.notify_stdout_drain_if_ready();
        }
        let Some(renderer) = self.primitive.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "changing the screen mode needs a terminal-backed renderer",
            ));
        };
        let mut delete_error: Option<io::Error> = None;
        if leaves_screen {
            // Each screen keeps its own Kitty images, and later deletes reach
            // only the new one (upstream PR #2253). Delete images on the
            // departing screen before entering or leaving the alternate screen,
            // then invalidate cached transmissions so the next frame re-sends
            // every visible image on the destination screen.
            let mut delete_bytes = Vec::new();
            for teardown in std::mem::take(&mut self.sideband_teardowns).into_values() {
                delete_bytes.extend_from_slice(teardown.before_cells());
                delete_bytes.extend_from_slice(teardown.after_cells());
            }
            if !delete_bytes.is_empty()
                && let Err(error) = renderer.write_terminal_output(&delete_bytes)
            {
                delete_error = Some(error);
            }
            renderer.invalidate_kitty_images();
        }
        let switched = renderer.set_screen_mode(mode);
        if was_split != renderer.is_split_footer() {
            // Keep scrollback_tail_column synchronized with the active
            // SplitFooter (0 when leaving or entering fresh; preserved when
            // returning from AlternateScreen to a parked split footer, PR #2041).
            self.scrollback_tail_column = renderer.split_tail_column();
            self.queued_scrollback_tail = None;
        }
        let (render_width, render_height) = self.render_size();
        if (render_width, render_height) != self.hit_grid.size() {
            if self.primitive.is_none() {
                self.back_buffer = OptimizedBuffer::new(render_width, render_height);
            }
            self.hit_grid.resize(render_width, render_height);
            self.hit_handles.clear();
            self.hit_rects.clear();
        }
        self.render_requested = true;
        self.clean_frame_state = None;
        delete_error.map_or(switched, Err)
    }

    /// Mark transmitted Kitty images as lost so the next rendered frame sends
    /// every visible image again (upstream PR #2251).
    pub fn invalidate_kitty_images(&mut self) {
        self.headless_kitty_epoch = self.headless_kitty_epoch.wrapping_add(1);
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.invalidate_kitty_images();
        }
        self.clean_frame_state = None;
        self.render_requested = true;
    }

    /// Write raw bytes directly to the terminal-backed renderer's output.
    ///
    /// If `bytes` contains `ESC[2J]` or `ESC[3J]`, transmitted Kitty images are
    /// marked lost so the next frame sends visible images again (upstream PR
    /// #2251).
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is headless or has
    /// been destroyed, or the underlying terminal write error.
    pub fn write_terminal_output(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.destroyed {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot write terminal output after renderer destroy",
            ));
        }
        let Some(renderer) = self.primitive.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "writing terminal output needs a terminal-backed renderer",
            ));
        };
        let before = renderer.kitty_image_epoch();
        let result = renderer.write_terminal_output(bytes);
        if renderer.kitty_image_epoch() != before {
            self.clean_frame_state = None;
            self.render_requested = true;
        }
        result
    }

    /// The requested footer height in split-footer mode: the height given to
    /// [`with_terminal_split_footer`](Self::with_terminal_split_footer), or to
    /// the last [`set_footer_height`](Self::set_footer_height) or
    /// [`set_screen_mode`](Self::set_screen_mode). `None` in the other screen
    /// modes, headless, and after the renderer is destroyed.
    #[must_use]
    pub fn footer_height(&self) -> Option<u32> {
        self.primitive.as_ref().and_then(Renderer::footer_height)
    }

    /// Change the footer height in split-footer mode.
    ///
    /// The render area takes the new height, clamped to the terminal height,
    /// at once, and the next [`render_frame`](Self::render_frame) lays the
    /// tree out in it; [`terminal_height`](Self::terminal_height) keeps
    /// reporting the terminal's. A render is requested through
    /// [`take_render_request`](Self::take_render_request). See
    /// [`Renderer::set_footer_height`] for what reaches the terminal.
    /// Upstream's counterpart is the `footerHeight` setter.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is not a
    /// split-footer renderer, has been destroyed, or `footer_height` is 0.
    pub fn set_footer_height(&mut self, footer_height: u32) -> io::Result<()> {
        let Some(renderer) = self
            .primitive
            .as_mut()
            .filter(|renderer| renderer.is_split_footer())
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "changing the footer height needs split-footer mode",
            ));
        };
        renderer.set_footer_height(footer_height)?;
        let (render_width, render_height) = self.render_size();
        if (render_width, render_height) != self.hit_grid.size() {
            if self.primitive.is_none() {
                self.back_buffer = OptimizedBuffer::new(render_width, render_height);
            }
            self.hit_grid.resize(render_width, render_height);
            self.hit_handles.clear();
            self.hit_rects.clear();
        }
        self.render_requested = true;
        self.clean_frame_state = None;
        Ok(())
    }

    /// [`reset_split_footer_for_replay`](Self::reset_split_footer_for_replay)
    /// with an options record, as upstream's `resetSplitFooterForReplay`
    /// takes one.
    ///
    /// # Errors
    ///
    /// The same as
    /// [`reset_split_footer_for_replay`](Self::reset_split_footer_for_replay).
    pub fn reset_split_footer_for_replay_with(
        &mut self,
        options: crate::renderer::SplitFooterReplayResetOptions,
    ) -> io::Result<()> {
        if self.destroyed {
            return Ok(());
        }
        if !self
            .primitive
            .as_ref()
            .is_some_and(Renderer::is_split_footer)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "resetting the footer for replay needs split-footer mode",
            ));
        }
        if options.defer_until_next_frame {
            let Some(renderer) = self.primitive.as_mut() else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "resetting the footer for replay needs split-footer mode",
                ));
            };
            renderer.reset_split_footer_for_replay_with(options)?;
            // Discard any stale pre-reset scrollback so nothing flushes outside
            // the atomic replay frame (upstream issue #1631).
            self.pending_stdout_row.clear();
            self.pending_stdout_utf8.clear();
            self.scrollback_queue.clear();
            self.scrollback_tail_column = 0;
            self.queued_scrollback_tail = None;
            self.render_requested = true;
            self.clean_frame_state = None;
            self.notify_stdout_drain_if_ready();
            return Ok(());
        }
        // Flush any held partial stdout row before draining pre-reset commits
        // so nothing stale survives the replay reset (upstream PR #2067).
        self.flush_pending_stdout_utf8();
        self.flush_pending_stdout_row_all();
        self.pending_stdout_row.clear();
        self.pending_stdout_utf8.clear();
        let Some(renderer) = self.primitive.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "resetting the footer for replay needs split-footer mode",
            ));
        };
        let flush_result = self
            .scrollback_queue
            .drain()
            .into_iter()
            .try_for_each(|commit| {
                let row_widths = commit.row_widths();
                renderer.append_above_footer(
                    commit.snapshot,
                    row_widths,
                    commit.start_on_new_line,
                    commit.trailing_newline,
                )
            });
        let reset =
            flush_result.and_then(|()| renderer.reset_split_footer_for_replay_with(options));
        self.scrollback_tail_column = 0;
        self.queued_scrollback_tail = None;
        self.render_requested = true;
        self.clean_frame_state = None;
        self.notify_stdout_drain_if_ready();
        reset
    }

    /// Erase the screen and start the split footer over at its top, for an
    /// application that writes its whole output again.
    ///
    /// Commits still queued for scrollback are written above the footer
    /// first, the screen is erased, and with `clear_saved_lines` the
    /// terminal's scrollback too; see
    /// [`Renderer::reset_split_footer_for_replay`]. The scrollback tail
    /// column returns to 0 and a render is requested through
    /// [`take_render_request`](Self::take_render_request). Upstream's
    /// counterpart is `resetSplitFooterForReplay`, whose options object holds
    /// the one flag `clearSavedLines`; upstream also requires
    /// [`ExternalOutputMode::CaptureStdout`](crate::retained::ExternalOutputMode::CaptureStdout), which this does not. A destroyed
    /// renderer does nothing, as upstream's does.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is not a
    /// split-footer renderer, and the terminal write error otherwise.
    pub fn reset_split_footer_for_replay(&mut self, clear_saved_lines: bool) -> io::Result<()> {
        self.reset_split_footer_for_replay_with(
            crate::renderer::SplitFooterReplayResetOptions::new()
                .with_clear_saved_lines(clear_saved_lines),
        )
    }

    /// Destroy the renderer and restore the terminal, logging a restore
    /// failure for compatibility.
    ///
    /// Call [`CliRenderer::try_destroy`] when the caller needs to handle that
    /// failure directly.
    pub fn destroy(&mut self) {
        if let Err(error) = self.try_destroy() {
            tracing::error!(%error, "retained renderer terminal restore failed");
        }
    }

    /// Destroy the renderer and report a terminal restore failure.
    pub fn try_destroy(&mut self) -> io::Result<()> {
        self.destroy_with_close_status().map(|_| ())
    }

    /// Destroy the renderer and restore the terminal, reporting whether queued
    /// background stdout output drained cleanly or was dropped after hitting a
    /// close timeout (GH #46 / upstream PRs #1872, #1893).
    pub fn destroy_with_close_status(&mut self) -> io::Result<CloseOutputStatus> {
        self.destroyed = true;
        self.clear_frame_callbacks();
        self.clear_layout_changed_callbacks();
        self.clear_animation_ticks();
        self.post_process.clear();
        self.media_budget.detach_viewport();
        self.root.destroy_recursive();
        if let Some(mut renderer) = self.primitive.take() {
            // Upstream keeps the resolution after destroy.
            self.headless_resolution = renderer
                .pixel_resolution()
                .map(|(width, height)| PixelResolution::new(width, height));
            return renderer.cleanup_with_close_status();
        }
        Ok(CloseOutputStatus::Drained)
    }

    /// Read-only access to the viewport's aggregate decoded media residency
    /// budget (`<= 64 MiB` default across Kitty, Sixel, and audio).
    #[must_use]
    pub const fn media_budget(&self) -> &crate::media_budget::ViewportMediaBudget {
        &self.media_budget
    }

    /// Mutable access to the viewport's aggregate decoded media residency budget.
    pub const fn media_budget_mut(&mut self) -> &mut crate::media_budget::ViewportMediaBudget {
        &mut self.media_budget
    }

    /// Register a callback that runs before each retained render pass.
    ///
    /// Returns the callback's id for
    /// [`remove_frame_callback`](Self::remove_frame_callback). A renderer
    /// never gives the same id twice, not even after
    /// [`clear_frame_callbacks`](Self::clear_frame_callbacks).
    pub fn set_frame_callback(&mut self, callback: impl FnMut(f64) + 'static) -> usize {
        let id = self.next_frame_callback_id;
        self.next_frame_callback_id += 1;
        self.frame_callbacks.push((id, Box::new(callback)));
        id
    }

    /// Clear all retained frame callbacks.
    pub fn clear_frame_callbacks(&mut self) {
        self.frame_callbacks.clear();
    }

    /// Subscribe `callback` to the renderer's shared animation clock at `fps`
    /// ticks per second (GH #29 / upstream PR #1803).
    ///
    /// Due times are aligned to multiples of `1000 / fps` so equal rates tick
    /// together. Slower subscribers coalesce onto faster frames within their
    /// tolerance window (default half an interval). A freshly mounted
    /// subscriber does not fire during the frame in which it joins.
    pub fn on_animation_tick(
        &mut self,
        fps: f64,
        callback: impl FnMut(super::AnimationTick) + 'static,
        options: super::AnimationTickOptions,
    ) -> Result<super::AnimationTickId, super::AnimationTickError> {
        if self.destroyed {
            crate::clock::AnimationClock::validate_options(fps, options)?;
            return Ok(super::AnimationTickId::noop());
        }
        let now_ms = self.animation_now_ms();
        self.animation_clock
            .subscribe(fps, now_ms, callback, options)
    }

    /// Unsubscribe the animation tick callback identified by `id`.
    pub fn remove_animation_tick(&mut self, id: super::AnimationTickId) -> bool {
        self.animation_clock.unsubscribe(id)
    }

    /// Remove all registered animation tick callbacks.
    pub fn clear_animation_ticks(&mut self) {
        self.animation_clock.clear();
    }

    /// Delay from the renderer's clock until the next animation tick wake, or
    /// `None` when no animation tick subscribers are active.
    #[must_use]
    pub fn next_animation_tick_delay(&self) -> Option<std::time::Duration> {
        let now_ms = self.animation_now_ms();
        self.animation_clock.delay_until_next_due(now_ms)
    }

    pub(super) fn animation_now_ms(&self) -> f64 {
        self.clock
            .now()
            .saturating_duration_since(self.animation_clock_origin)
            .as_secs_f64()
            * 1000.0
    }

    pub(super) fn run_animation_ticks(&mut self) {
        if self.animation_clock.is_empty() {
            return;
        }
        let now_ms = self.animation_now_ms();
        self.animation_clock.run_due(now_ms);
    }

    /// Read time from `clock` from now on, in place of the [`SystemClock`](crate::clock::SystemClock)
    /// a renderer starts with.
    ///
    /// The next frame's `delta_time` is measured from this call, and a click
    /// made before it no longer counts toward a double or triple click. With a
    /// [`ManualClock`](crate::clock::ManualClock), both then move only when the
    /// test advances the clock; [`SystemClock`](crate::clock::SystemClock) restores the default. Upstream
    /// parity: `CliRendererConfig.clock`.
    pub fn set_clock(&mut self, clock: impl Clock + 'static) {
        self.clock = Box::new(clock);
        let now = self.clock.now();
        self.last_frame = now;
        self.animation_clock_origin = now;
        self.animation_clock.rebase(0.0);
        self.last_selection_click = None;
    }

    /// Seconds since the previous frame, read from the clock.
    pub(super) fn next_frame_delta(&mut self) -> f64 {
        let now = self.clock.now();
        let delta = now.saturating_duration_since(self.last_frame).as_secs_f64();
        self.last_frame = now;
        delta
    }

    /// Register a listener for every key and paste dispatched to this
    /// renderer, and return the identity that removes it.
    ///
    /// Listeners run in registration order. [`KeyInputEvent`] describes
    /// `prevent_default` and `stop_propagation`. Upstream parity:
    /// `renderer.keyInput.on("keypress" | "keyrelease" | "paste")`.
    pub fn on_key_input(
        &mut self,
        listener: impl FnMut(&mut KeyInputEvent) + 'static,
    ) -> ListenerId {
        self.key_listeners.add(Box::new(listener))
    }

    /// Remove a listener registered with
    /// [`on_key_input`](Self::on_key_input). Returns whether it was present.
    pub fn off_key_input(&mut self, id: ListenerId) -> bool {
        self.key_listeners.remove(id)
    }

    /// Run the key listeners for one key event.
    ///
    /// The renderer keeps no focus and changes no renderable. The application
    /// applies the key to whatever it focused unless the result reports
    /// `default_prevented`.
    ///
    /// When [`CliRendererConfig::exit_on_ctrl_c`](crate::retained::CliRendererConfig::exit_on_ctrl_c) is true and the key is a
    /// Ctrl+C press or repeat, the renderer is destroyed after the listeners
    /// have run.
    pub fn dispatch_key(&mut self, key: KeyEvent) -> KeyDispatch {
        let dispatch = self.dispatch_key_listeners(key);
        if self.is_exit_key(&key) {
            self.destroy();
        }
        dispatch
    }

    pub(super) fn dispatch_key_listeners(&mut self, key: KeyEvent) -> KeyDispatch {
        self.key_listeners.dispatch(KeyInput::Key(key))
    }

    /// Whether `key` is a Ctrl+C press or repeat while `exit_on_ctrl_c` is on.
    pub(super) fn is_exit_key(&self, key: &KeyEvent) -> bool {
        self.config.exit_on_ctrl_c && key.is_ctrl_c() && key.event_type != KeyEventType::Release
    }

    /// Run the key listeners for one bracketed paste, as
    /// [`dispatch_key`](Self::dispatch_key) does for a key.
    pub fn dispatch_paste(&mut self, paste: PasteEvent) -> KeyDispatch {
        self.key_listeners.dispatch(KeyInput::Paste(paste))
    }

    /// Parse application input bytes and dispatch the events they hold, in
    /// wire order.
    ///
    /// Terminal replies are removed first, as
    /// [`filter_input`](Self::filter_input) does. Keys and pastes go to the key
    /// listeners and mouse reports to
    /// [`dispatch_mouse`](Self::dispatch_mouse); every other event comes back
    /// as [`InputOutcome::Other`]. A sequence split across calls is held until
    /// the rest arrives. An empty slice is the read timeout: a held lone `ESC`
    /// becomes the Escape key then, where upstream waits 20 ms of clock time.
    ///
    /// With [`CliRendererConfig::exit_on_ctrl_c`](crate::retained::CliRendererConfig::exit_on_ctrl_c) on, a Ctrl+C press in the
    /// call destroys the renderer after every event in the call has been
    /// dispatched.
    pub fn feed_input(&mut self, bytes: &[u8]) -> Vec<InputOutcome> {
        let app_bytes = self.filter_input(bytes);
        // A timeout feed must reach the buffer as an empty slice even when the
        // filter returned nothing for non-empty input, which is not a timeout.
        if !bytes.is_empty() && app_bytes.is_empty() {
            return Vec::new();
        }
        let events = self.input_buffer.feed(&app_bytes, &mut self.input_parser);
        let mut exit_requested = false;
        let outcomes = events
            .into_iter()
            .map(|event| match event {
                Event::Key(key) => {
                    exit_requested |= self.is_exit_key(&key);
                    InputOutcome::KeyInput {
                        dispatch: self.dispatch_key_listeners(key),
                        input: KeyInput::Key(key),
                    }
                }
                Event::Paste(paste) => InputOutcome::KeyInput {
                    dispatch: self.dispatch_paste(paste.clone()),
                    input: KeyInput::Paste(paste),
                },
                Event::Mouse(mouse) => InputOutcome::Mouse {
                    dispatch: self.dispatch_mouse(&mouse),
                    event: mouse,
                },
                other => InputOutcome::Other(other),
            })
            .collect();
        if exit_requested {
            self.destroy();
        }
        outcomes
    }

    /// Advance the frame counter and run every renderable's lifecycle hook.
    ///
    /// The hook runs before the frame callbacks and before anything is drawn,
    /// so a renderable that changes its own state in the hook has that change
    /// reflected in the frame it was told about.
    /// Propagate a session width-method change to every renderable in the tree (GH #83).
    pub(super) fn sync_session_width_method(&mut self) {
        let method = self.capabilities().width_method;
        if self.last_width_method != Some(method) {
            self.last_width_method = Some(method);
            super::propagate_width_method_recursive(&mut self.root, method);
            self.render_requested = true;
            self.clean_frame_state = None;
        }
    }

    fn sync_paint_link_policy(&mut self, force_headless: bool) {
        let (pool, enabled) = match self.primitive.as_mut() {
            Some(renderer) if !force_headless => {
                let enabled = renderer.capabilities().hyperlinks;
                (renderer.link_pool(), enabled)
            }
            _ => (
                &mut self.headless_links,
                self.headless_capabilities.hyperlinks,
            ),
        };
        pool.policy_mut().set_enabled(enabled);
        let key = super::links::PaintLinkKey::new(pool);
        if self
            .last_paint_link_key
            .as_ref()
            .is_some_and(|previous| *previous != key)
        {
            // Clean frames and buffered layers can retain IDs from the previous
            // policy, or from the other pool after a headless paint.
            fn invalidate(node: &dyn Renderable) {
                node.invalidate_buffered_cache();
                for child in node.children() {
                    invalidate(child.as_ref());
                }
            }
            invalidate(&self.root);
            self.clean_frame_state = None;
            self.band_repaint.invalidate();
        }
        self.last_paint_link_key = Some(key);
    }

    pub(super) fn begin_pass(&mut self, delta_time: f64, force_headless: bool) {
        self.sync_session_width_method();
        self.sync_paint_link_policy(force_headless);
        self.frame_id = self.frame_id.saturating_add(1);
        let pass = LifecyclePass {
            frame_id: self.frame_id,
            delta_time,
        };
        let capabilities = self.primitive.as_ref().map_or_else(
            || self.headless_capabilities.clone(),
            |renderer| renderer.capabilities().clone(),
        );
        let has_selection = self.selection.is_some() || has_selection_recursive(&self.root);
        let (render_width, render_height) = self.render_size();
        let mut context = RenderContext::new(
            render_width,
            render_height,
            self.terminal_width(),
            self.terminal_height(),
            self.frame_id,
            capabilities,
            has_selection,
        )
        .with_selection_colors(self.selection_bg, self.selection_fg);
        lifecycle_pass_recursive(&mut self.root, pass, &mut context);
        if context.clear_selection_requested() {
            self.clear_selection();
        }
        if context.render_requested() {
            self.render_requested = true;
            self.clean_frame_state = None;
        }
    }

    pub(super) fn run_frame_callbacks(&mut self, delta_time: f64) {
        for (_, callback) in &mut self.frame_callbacks {
            callback(delta_time);
        }
    }

    pub(super) fn record_clean_frame(&mut self) {
        let render_size = self.render_size();
        let background_color = self.config.background_color;
        let selection_colors = self.selection_colors();
        let use_mouse = self.config.use_mouse;
        let captured_renderable = self.captured_renderable;
        let (capabilities, cell_pixel_size) = match self.primitive.as_ref() {
            Some(renderer) => (renderer.capabilities(), renderer.cell_pixel_size()),
            None => (&self.headless_capabilities, self.headless_cell_pixel_size),
        };
        CleanFrameState::update(
            &mut self.clean_frame_state,
            render_size,
            (background_color, selection_colors),
            use_mouse,
            capabilities,
            cell_pixel_size,
            captured_renderable,
        );
    }

    pub(super) fn rebuild_hit_grid(&mut self) {
        self.hit_grid.clear();
        self.hit_handles.clear();
        self.hit_rects.clear();
        // Selection measures from the placements, so they are recorded with
        // mouse tracking off too; only pointer hit testing needs the grid.
        let use_mouse = self.config.use_mouse;
        let (render_width, render_height) = self.render_size();
        {
            let mut registration = HitRegistration::new(
                &mut self.hit_grid,
                &mut self.hit_handles,
                &mut self.hit_rects,
                render_width,
                render_height,
                self.captured_renderable,
            )
            .with_offscreen_rects(self.selection.is_some());
            if !use_mouse {
                registration = registration.without_hit_grid();
            }
            self.root
                .register_hits(&mut registration, render_width, render_height);
        }
        if use_mouse {
            self.recheck_hover_state();
        }
    }

    /// A terminal mouse event in render-area rows. In split-footer mode the
    /// footer's first row is subtracted, and an event above the footer, or
    /// before the footer is on screen, is dropped, as upstream drops it
    /// (`renderer.ts:3634-3639`). Other modes pass the event through.
    pub(super) fn footer_local_event(&self, raw: &MouseEvent) -> Option<MouseEvent> {
        self.primitive
            .as_ref()
            .filter(|renderer| renderer.is_split_footer())
            .map_or(Some(*raw), |renderer| {
                let y = raw.y.checked_sub(renderer.footer_top()?)?;
                Some(MouseEvent { y, ..*raw })
            })
    }

    /// Return the handle of the topmost renderable covering cell `(x, y)` in
    /// the last rendered frame, or `None` if empty.
    #[must_use]
    pub fn hit_test(&self, x: u32, y: u32) -> Option<RenderableHandle> {
        self.hit_target(x, y)
    }

    /// Enable or disable damaged-row band repainting for small-change frames
    /// (enabled by default; GH #32 / upstream PR #1810).
    ///
    /// Turn this off for trees containing custom renderables that mutate visual
    /// output from `delta_time` or interior state without calling `mark_dirty()`.
    pub fn set_band_repaint(&mut self, enabled: bool) {
        self.band_repaint.set_enabled(enabled);
    }

    /// Whether damaged-row band repainting is enabled.
    #[must_use]
    pub const fn band_repaint_enabled(&self) -> bool {
        self.band_repaint.enabled()
    }

    /// Whether the most recent rendered frame used damaged-row band repaint
    /// instead of a full-buffer clear and repaint (GH #32 / upstream PR #1810).
    #[must_use]
    pub const fn last_frame_band_repainted(&self) -> bool {
        self.band_repaint.last_band_repainted()
    }

    /// Row bands `[y0, y1)` cleared and repainted by the most recent
    /// damaged-row band repaint frame (empty after a full repaint or skipped
    /// clean frame).
    #[must_use]
    pub fn last_frame_damaged_bands(&self) -> &[(u32, u32)] {
        self.band_repaint.last_bands()
    }

    /// Number of cells cleared during the most recent rendered frame.
    #[must_use]
    pub const fn last_frame_cells_cleared(&self) -> usize {
        self.band_repaint.last_cells_cleared()
    }

    pub(super) fn hit_target(&self, x: u32, y: u32) -> Option<RenderableHandle> {
        let id = self.hit_grid.test(x, y)?;
        self.hit_handles.get(id as usize).copied()
    }

    pub(super) fn recheck_hover_state(&mut self) {
        let Some(pointer) = self.latest_pointer else {
            return;
        };
        if self.captured_renderable.is_some() {
            return;
        }
        let hit = self.hit_target(pointer.x, pointer.y);
        if hit == self.last_over_renderable {
            return;
        }
        let move_event = MouseEvent::new(
            pointer.x,
            pointer.y,
            MouseButton::None,
            MouseEventKind::Move,
        )
        .with_modifiers(pointer.shift, pointer.ctrl, pointer.alt);
        if self.last_over_renderable.is_some() {
            self.send_mouse_event(
                self.last_over_renderable,
                &move_event,
                RenderableMouseEventType::Out,
                None,
                false,
            );
        }
        self.last_over_renderable = hit;
        if hit.is_some() {
            self.send_mouse_event(
                hit,
                &move_event,
                RenderableMouseEventType::Over,
                None,
                false,
            );
        }
        if self.root.is_subtree_dirty() {
            self.clean_frame_state = None;
            clean_recursive(&mut self.root);
        }
    }

    pub(super) fn dispatch_hover_change(
        &mut self,
        raw: &MouseEvent,
        hit: Option<RenderableHandle>,
        result: &mut MouseDispatch,
    ) {
        if !matches!(raw.kind, MouseEventKind::Move) || hit == self.last_over_renderable {
            return;
        }
        if let Some(previous) = self.last_over_renderable
            && Some(previous) != self.captured_renderable
        {
            result.handled |= self.send_mouse_event(
                Some(previous),
                raw,
                RenderableMouseEventType::Out,
                None,
                false,
            );
        }
        self.last_over_renderable = hit;
        if hit.is_some() {
            result.handled |= self.send_mouse_event(
                hit,
                raw,
                RenderableMouseEventType::Over,
                self.captured_renderable,
                false,
            );
        }
    }

    pub(super) fn send_mouse_event(
        &mut self,
        target: Option<RenderableHandle>,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        source: Option<RenderableHandle>,
        is_dragging: bool,
    ) -> bool {
        self.send_mouse_event_with_result(target, raw, kind, source, is_dragging)
            .0
    }

    pub(super) fn send_mouse_event_with_result(
        &mut self,
        target: Option<RenderableHandle>,
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        source: Option<RenderableHandle>,
        is_dragging: bool,
    ) -> (bool, bool) {
        let Some(target) = target else {
            return (false, false);
        };
        let mut event = RenderableMouseEvent::from_terminal(raw, kind, target, source, is_dragging);
        let capabilities = self.primitive.as_ref().map_or_else(
            || self.headless_capabilities.clone(),
            |renderer| renderer.capabilities().clone(),
        );
        let (render_width, render_height) = self.render_size();
        let mut context = RenderContext::new(
            render_width,
            render_height,
            self.terminal_width(),
            self.terminal_height(),
            self.frame_id,
            capabilities,
            self.selection.is_some() || has_selection_recursive(&self.root),
        )
        .with_selection_colors(self.selection_bg, self.selection_fg);
        let chain = mouse_bubble_chain(&self.root, target);
        let handled = !chain.is_empty();
        for handle in chain {
            let space_offset = self
                .hit_rects
                .get(&handle)
                .map_or((0, 0), |rect| rect.space_offset);
            let Some(renderable) = find_renderable_by_handle_mut(&mut self.root, handle) else {
                continue;
            };
            event.current_target = Some(handle);
            event.set_space_offset(space_offset);
            renderable.on_mouse_event(&mut event, &mut context);
            renderable.on_mouse_default(&mut event, &mut context);
            if event.propagation_stopped() {
                break;
            }
        }
        if context.clear_selection_requested() {
            self.clear_selection();
        }
        if context.render_requested() {
            self.render_requested = true;
            self.clean_frame_state = None;
        }
        (handled, event.default_prevented())
    }

    pub(super) fn can_start_selection(&self, target: RenderableHandle, x: u32, y: u32) -> bool {
        let (Some(rect), Some(renderable)) = (
            self.hit_rects.get(&target),
            find_renderable_by_handle(&self.root, target),
        ) else {
            return false;
        };
        let (local_x, local_y) = rect.local(i64::from(x), i64::from(y));
        renderable.selectable() && renderable.should_start_selection(local_x, local_y)
    }
}

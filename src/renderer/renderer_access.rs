use super::{
    ColorScheme, ConsoleWriter, Entry, Instant, LinkPool, OptimizedBuffer, Rect, RenderStats,
    Renderer, Rgba, Stdout, Terminal, TerminalResponse, io, is_tty, register_resume_handler,
    stdin_is_non_canonical,
};

impl Renderer {
    /// Get buffer dimensions.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Read-only access to the underlying terminal. Exposed so callers can
    /// inspect [`profile`](crate::terminal::Terminal::profile) and
    /// [`capabilities`](crate::terminal::Terminal::capabilities) without
    /// constructing a separate `Terminal`. The terminal is owned by the
    /// renderer; mutable access is deliberately not exposed.
    #[must_use]
    pub fn terminal(&self) -> &Terminal<ConsoleWriter<Stdout>> {
        &self.terminal
    }

    /// Request a fresh bounded terminal capability query when the cooldown
    /// permits it.
    ///
    /// A re-query is not needed for the pixel size: once the terminal asked
    /// for it, a [`resize`](Self::resize) to a new size asks again and the
    /// reply refills the profile. A re-query right after a resize puts a
    /// second `CSI 14 t` in flight, and a second reply inside one window
    /// clears the pixel size. Feed subsequent input through
    /// [`filter_input`](Self::filter_input) so replies update the renderer-owned
    /// terminal and do not reach the application parser.
    pub fn request_capability_requery(&mut self) -> io::Result<bool> {
        self.terminal.request_capability_requery()
    }

    /// Get the back buffer for drawing.
    pub fn buffer(&mut self) -> &mut OptimizedBuffer {
        &mut self.back_buffer
    }

    /// Get the back buffer with the grapheme pool for pool-aware drawing.
    pub fn buffer_with_pool(
        &mut self,
    ) -> (
        &mut OptimizedBuffer,
        &mut crate::grapheme_pool::GraphemePool,
    ) {
        (&mut self.back_buffer, &mut self.grapheme_pool)
    }

    /// Get the front buffer (current display state).
    #[must_use]
    pub fn front_buffer(&self) -> &OptimizedBuffer {
        &self.front_buffer
    }

    /// Get the front hit-testing grid matching the last presented frame.
    #[must_use]
    pub fn front_hit_grid(&self) -> &super::HitGrid {
        &self.front_hit_grid
    }

    /// Coalesced 2D damage rectangles from the most recent written or exported
    /// frame (empty when the last frame changed no cells).
    #[must_use]
    pub fn last_frame_damage(&self) -> &[super::DamageRect] {
        &self.last_frame_damage
    }

    /// Build a non-mutating structured [`GpuFrameExport`](super::GpuFrameExport)
    /// snapshot of the already-presented front buffer, paired with the most
    /// recent frame's coalesced damage rectangles, cursor state, and reserved
    /// graphics regions.
    #[must_use]
    pub fn snapshot_front_frame(&self, options: super::GpuExportOptions) -> super::GpuFrameExport {
        let meta = super::GpuFrameMetadata {
            frame_seq: self.export_frame_seq,
            full_redraw: self.last_frame_damage.len() == 1
                && self.last_frame_damage[0]
                    == super::DamageRect::new(0, 0, self.width, self.height),
            synchronized_output: self.synchronized_output(),
            sync_frame: super::GpuSyncFrameState {
                sync_active: false,
                generation: self.export_frame_seq,
                hold_elapsed: std::time::Duration::ZERO,
            },
            damage: &self.last_frame_damage,
            cursor: *self.terminal.cursor(),
            reserved_regions: &self.last_frame_reserved_regions,
        };
        super::export_buffer_frame(
            &self.front_buffer,
            Some(&self.grapheme_pool),
            Some(&self.link_pool),
            meta,
            options,
        )
    }

    /// Copy all rows outside `damaged_bands` from `front_buffer` into
    /// `back_buffer` so `back_buffer` matches the previously presented frame on
    /// every undamaged row before damaged bands are cleared and repainted
    /// (GH #32 / upstream PR #1810).
    ///
    /// `Renderer::present` clears `back_buffer` to `self.background` after each
    /// swap, so every undamaged row must be seeded from `front_buffer` rather
    /// than assuming `back_buffer` retained an earlier frame.
    pub(crate) fn sync_undamaged_rows_from_front(&mut self, damaged_bands: &[(u32, u32)]) {
        let (width, height) = self.front_buffer.size();
        if self.back_buffer.size() != (width, height) {
            return;
        }
        let mut cursor = 0u32;
        for &(y0, y1) in damaged_bands {
            let start = y0.min(height);
            let end = y1.min(height);
            if cursor < start {
                self.back_buffer.copy_rows_from_with_pool(
                    &mut self.grapheme_pool,
                    &self.front_buffer,
                    cursor,
                    start,
                );
            }
            cursor = cursor.max(end);
        }
        if cursor < height {
            self.back_buffer.copy_rows_from_with_pool(
                &mut self.grapheme_pool,
                &self.front_buffer,
                cursor,
                height,
            );
        }
    }

    /// Get rendering stats.
    #[must_use]
    pub fn stats(&self) -> &RenderStats {
        &self.stats
    }

    /// Get per-frame and cumulative cell/byte write counters.
    #[must_use]
    pub const fn throughput_stats(&self) -> super::RenderThroughputStats {
        self.throughput
    }

    /// Force synchronized-output brackets (DEC private mode 2026) on or off
    /// around every frame, or `None` to follow the detected capability.
    ///
    /// Each frame is one write: begin bracket, the sideband bytes before the
    /// cells, the cell ANSI, the sideband bytes after, end bracket. A
    /// consumer that used to bracket `present()` with its own two writes can
    /// drop them and let the frame carry the brackets inside the same write:
    ///
    ///
    /// Applies to this direct renderer; [`ThreadedRenderer`](crate::renderer::ThreadedRenderer) follows the
    /// detected capability.
    pub fn set_synchronized_output(&mut self, forced: Option<bool>) {
        self.sync_output_override = forced;
    }

    /// Set the synchronized-output policy (`Auto`, `On`, or `Off`; upstream PR #1851).
    pub fn set_synchronized_output_mode(&mut self, mode: super::SynchronizedOutputMode) {
        self.sync_output_override = match mode {
            super::SynchronizedOutputMode::Auto => None,
            super::SynchronizedOutputMode::On => Some(true),
            super::SynchronizedOutputMode::Off => Some(false),
        };
    }

    /// Current synchronized-output policy (`Auto`, `On`, or `Off`).
    #[must_use]
    pub const fn synchronized_output_mode(&self) -> super::SynchronizedOutputMode {
        match self.sync_output_override {
            None => super::SynchronizedOutputMode::Auto,
            Some(true) => super::SynchronizedOutputMode::On,
            Some(false) => super::SynchronizedOutputMode::Off,
        }
    }

    /// Explicitly mark this renderer session as remote (`true`, e.g. SSH/mosh)
    /// or local (`false`) for [`SynchronizedOutputMode::Auto`](super::SynchronizedOutputMode::Auto) (upstream PR #1851).
    pub fn set_remote(&mut self, remote: bool) {
        self.remote_override = Some(remote);
    }

    /// Whether this renderer treats the session as remote (explicit override if
    /// set, otherwise detected `SSH_*`/`MOSH_CONNECTION`).
    #[must_use]
    pub fn is_remote(&self) -> bool {
        self.remote_override
            .unwrap_or_else(|| self.terminal.capabilities().remote)
    }

    /// Whether the next frame will be bracketed in synchronized output.
    #[must_use]
    pub fn synchronized_output(&self) -> bool {
        self.sync_output_override.unwrap_or_else(|| {
            let caps = self.terminal.capabilities();
            if caps.tmux || caps.screen || caps.zellij {
                false
            } else if self.remote_override.unwrap_or(caps.remote) {
                caps.sync_output_confirmed
            } else {
                caps.sync_output
            }
        })
    }

    /// Enable or disable scroll detection for incremental frames.
    ///
    /// When on, rows that moved as a block between frames are emitted as one
    /// DECSTBM-bracketed `SU`/`SD` instead of being repainted. It starts on
    /// when the renderer uses the alternate screen and off otherwise, because
    /// in the primary screen a scrolled-off row can enter the terminal's
    /// scrollback. Turn it off for a terminal that mishandles scroll regions.
    pub fn set_scroll_optimization(&mut self, enabled: bool) {
        self.scroll_optimization = enabled;
    }

    /// Whether scroll detection is on; see [`Self::set_scroll_optimization`].
    #[must_use]
    pub fn scroll_optimization(&self) -> bool {
        self.scroll_optimization
    }

    /// Enable or disable the debug overlay.
    pub fn set_debug_overlay(&mut self, enabled: bool) {
        self.show_debug_overlay = enabled;
    }

    /// Check if the debug overlay is enabled.
    #[must_use]
    pub fn is_debug_overlay_enabled(&self) -> bool {
        self.show_debug_overlay
    }

    /// Set the debug overlay position (top-left corner).
    pub fn set_debug_overlay_position(&mut self, x: u32, y: u32) {
        self.debug_overlay_position = (x, y);
    }

    /// Access the link pool for hyperlink registration.
    pub fn link_pool(&mut self) -> &mut LinkPool {
        &mut self.link_pool
    }

    /// Get a mutable reference to the grapheme pool.
    ///
    /// The grapheme pool stores multi-codepoint grapheme clusters (emoji, ZWJ sequences)
    /// and allows them to be referenced by [`GraphemeId`](crate::cell::GraphemeId) in cells.
    pub fn grapheme_pool(&mut self) -> &mut crate::grapheme_pool::GraphemePool {
        &mut self.grapheme_pool
    }

    /// Get an immutable reference to the grapheme pool.
    #[must_use]
    pub fn grapheme_pool_ref(&self) -> &crate::grapheme_pool::GraphemePool {
        &self.grapheme_pool
    }

    /// Get detected terminal capabilities.
    ///
    /// Capabilities include color support level, hyperlink support,
    /// synchronized output, mouse tracking, and other terminal features.
    /// Applications can use this to adapt their rendering or show
    /// capability status in an inspector panel.
    ///
    /// # Example
    ///
    #[must_use]
    pub fn capabilities(&self) -> &crate::terminal::Capabilities {
        self.terminal.capabilities()
    }

    /// Ask the terminal for its text area size in pixels (`CSI 14 t`) and
    /// nothing else, as
    /// [`Terminal::query_cell_pixel_size`](crate::terminal::Terminal::query_cell_pixel_size)
    /// does. The reply fills the profile only when input goes through
    /// `filter_input`; read the result with `cell_pixel_size()`. From then on
    /// a resize to a new size asks again and refills the size from its reply.
    ///
    /// Returns `Ok(false)` and writes nothing when a pixel query already
    /// waits, when the terminal is suspended, or when stdin is a terminal
    /// still in canonical mode (call it after `enter_raw_mode`, so the reply
    /// is not echoed).
    ///
    /// # Errors
    ///
    /// Returns the error of the write or the flush.
    pub fn query_cell_pixel_size(&mut self) -> io::Result<bool> {
        if !self.terminal.uses_custom_writer() && is_tty(&io::stdin()) && !stdin_is_non_canonical()
        {
            return Ok(false);
        }
        self.terminal.query_cell_pixel_size()
    }

    /// Exact terminal cell size in pixels from the correlated terminal profile.
    ///
    /// `None` unless the reported text-area pixel size divides evenly by the
    /// cell grid: [`TerminalProfile::cell_pixel_size`](crate::terminal::TerminalProfile::cell_pixel_size)
    /// never floors, because a floored cell size misplaces images.
    #[must_use]
    pub fn cell_pixel_size(&self) -> Option<(u32, u32)> {
        self.terminal.profile().cell_pixel_size()
    }

    /// Terminal profile populated by correlated startup-probe replies.
    #[must_use]
    pub fn terminal_profile(&self) -> &crate::terminal::TerminalProfile {
        self.terminal.profile()
    }

    /// The terminal's text-area size in pixels, width then height, read from
    /// the `CSI 14 t` replies with upstream's rules; `CliRenderer::resolution`
    /// reports it.
    pub(crate) const fn pixel_resolution(&self) -> Option<(u32, u32)> {
        self.terminal.pixel_resolution()
    }

    /// Get mutable access to terminal capabilities.
    ///
    /// This allows manually overriding detected capabilities, which can be
    /// useful for testing different terminal configurations or forcing
    /// specific behavior.
    ///
    /// **Note:** Generally prefer the immutable [`capabilities`](Self::capabilities)
    /// accessor unless you have a specific need to modify capability flags.
    pub fn capabilities_mut(&mut self) -> &mut crate::terminal::Capabilities {
        self.terminal.capabilities_mut()
    }

    /// Active terminal color support tier (upstream issue #2284).
    #[must_use]
    pub fn color_support(&self) -> crate::terminal::ColorSupport {
        self.terminal.capabilities().color
    }

    /// Explicitly override the renderer's color support tier (for example to
    /// honour or override `NO_COLOR`; upstream issue #2284).
    pub fn set_color_support(&mut self, color: crate::terminal::ColorSupport) {
        let caps = self.terminal.capabilities_mut();
        let next_no_color = color == crate::terminal::ColorSupport::None;
        let changed = caps.color != color || caps.no_color != next_no_color;
        caps.color = color;
        caps.no_color = next_no_color;
        if changed {
            self.force_redraw = true;
        }
    }

    /// Request default colors, then indexed palette entries, from the terminal.
    ///
    /// See [`Terminal::request_palette`](crate::terminal::Terminal::request_palette):
    /// the palette queries go out only once the terminal has reported a
    /// default color (upstream PR #2262). `size` is capped at 256. This method
    /// only writes queries; it never reads stdin. Pass subsequent
    /// application-owned input through
    /// [`filter_input_with_responses`](Self::filter_input_with_responses), which
    /// both shows the typed replies and releases a waiting palette query.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_terminal_palette(&mut self, size: u16) -> io::Result<()> {
        self.terminal.request_palette(size)
    }

    /// Like [`request_terminal_palette`](Self::request_terminal_palette), with
    /// a DA1 (`CSI c`) sentinel after each round outside tmux (upstream PRs
    /// #1969 and #2262).
    ///
    /// Returns `Ok(true)` when DA1 sentinels are appended, or `Ok(false)`
    /// inside tmux where DA1 is omitted.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_terminal_palette_with_sentinel(&mut self, size: u16) -> io::Result<bool> {
        self.terminal.request_palette_with_sentinel(size)
    }

    /// Request the gated palette and report whether it went out immediately.
    ///
    /// See [`Terminal::request_palette_after_default_colors`](crate::terminal::Terminal::request_palette_after_default_colors).
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_terminal_palette_after_default_colors(
        &mut self,
        size: u16,
        with_sentinel: bool,
    ) -> io::Result<bool> {
        self.terminal
            .request_palette_after_default_colors(size, with_sentinel)
    }

    /// Whether the terminal has answered an `OSC 10` or `OSC 11` default color
    /// query (upstream PR #2262).
    #[must_use]
    pub const fn default_colors_reported(&self) -> bool {
        self.terminal.default_colors_reported()
    }

    /// Request the foreground and background colors used to infer theme mode.
    ///
    /// The inferred result becomes available through
    /// [`Terminal::color_scheme`]. This method does not wait or read stdin.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_theme_mode(&mut self) -> io::Result<()> {
        self.terminal.request_theme_mode()
    }

    /// Request the foreground and background colors used to infer theme mode,
    /// appending a trailing DA1 (`CSI c`) sentinel outside tmux (upstream PR #1969).
    ///
    /// Returns `Ok(true)` when the DA1 sentinel was appended, or `Ok(false)`
    /// inside tmux where DA1 is omitted.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_theme_mode_with_sentinel(&mut self) -> io::Result<bool> {
        self.terminal.request_theme_mode_with_sentinel()
    }

    /// Return the light or dark scheme last reported by the terminal.
    ///
    /// [`ColorScheme::Unknown`] is returned until a theme notice or OSC 11
    /// background-color report has been filtered through this renderer.
    #[must_use]
    pub const fn color_scheme(&self) -> ColorScheme {
        self.terminal.color_scheme()
    }

    /// Remove terminal probe replies from a chunk of input bytes.
    ///
    /// The renderer does not read stdin; the application does. Every chunk the
    /// application reads must go through this method, and only the returned
    /// bytes may be handed to [`InputParser`](crate::input::InputParser).
    /// Otherwise the replies to the startup capability queries are delivered as
    /// keystrokes and, after teardown, land on the shell prompt, where the
    /// shell runs them as a command (upstream anomalyco/opentui #1034).
    ///
    /// A reply that changes capabilities also makes the next
    /// [`present`](Self::present) a full repaint, so cells drawn before the
    /// reply arrived are redrawn with the newly detected features (upstream
    /// PR #877).
    ///
    pub fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.terminal.feed_capability_input(bytes)
    }

    /// One-call replacement for the `filter_input`/`take_pending_input`
    /// read-result conditional.
    ///
    /// Pass the bytes just read from stdin, or an empty slice when the read
    /// timed out. A non-empty slice is filtered through
    /// [`filter_input`](Self::filter_input); an empty slice is treated as a
    /// timeout and releases whatever [`filter_input`](Self::filter_input) is
    /// holding mid-sequence via [`take_pending_input`](Self::take_pending_input),
    /// so a lone `ESC` still reaches the parser.
    ///
    pub fn ingest(&mut self, bytes: &[u8]) -> Vec<u8> {
        if bytes.is_empty() {
            self.take_pending_input()
        } else {
            self.filter_input(bytes)
        }
    }

    /// Remove terminal replies from input and report each typed reply in wire order.
    ///
    /// The callback runs after the replies have updated terminal state. It is
    /// the application-owned counterpart to upstream callback-based palette
    /// queries: this crate writes the query, while the application remains the
    /// sole stdin reader and decides how to store or await the reported values.
    ///
    /// # Example: poll for a theme reply with a deadline
    ///
    /// A blocking `stdin().read()` never re-checks a deadline once it is
    /// called, and hangs forever on an embedder that never sends EOF, so the
    /// loop must recompute the remaining time before each read and hand it to
    /// the embedder's own timed read.
    ///
    pub fn filter_input_with_responses<F>(&mut self, bytes: &[u8], mut on_response: F) -> Vec<u8>
    where
        F: FnMut(&TerminalResponse),
    {
        let scanned = self.terminal.scan_capability_input(bytes);
        for response in &scanned.responses {
            on_response(response);
        }
        scanned.passthrough
    }

    /// Release input bytes held mid-sequence after a read times out.
    ///
    /// A lone `ESC` keypress is indistinguishable from the start of a probe
    /// reply, so [`filter_input`](Self::filter_input) holds it until the next
    /// read. An application that waits on input with a timeout must call this
    /// when the wait expires and pass the result to the parser, or the key
    /// never arrives.
    pub fn take_pending_input(&mut self) -> Vec<u8> {
        self.terminal.take_pending_input()
    }

    /// Whether the renderer's terminal owns raw mode.
    #[must_use]
    pub fn is_raw_mode(&self) -> bool {
        self.terminal.is_raw_mode()
    }

    /// Enter raw mode with the guard owned by the renderer's terminal.
    ///
    /// [`install_suspend_handler`](Self::install_suspend_handler) and
    /// [`install_panic_hook`](Self::install_panic_hook) restore the settings
    /// saved when raw mode was entered, so the renderer's terminal must own the
    /// guard. An application holding its own guard from
    /// [`enable_raw_mode`](crate::terminal::enable_raw_mode) must use this
    /// instead if it wants those handlers.
    ///
    /// This is also where the restore paths are armed by default; see
    /// [`Terminal::enter_raw_mode`] for what that installs and why.
    ///
    /// # Errors
    ///
    /// Returns the underlying `termios` error when stdin is not a terminal.
    pub fn enter_raw_mode(&mut self) -> io::Result<()> {
        self.terminal.enter_raw_mode()?;
        self.send_pending_capability_probe()?;
        if !self.stdout_thread_explicitly_configured
            && self.stdout_thread.is_none()
            && !self.terminal.uses_custom_writer()
            && super::is_tty(&io::stdout())
            && !super::stdout_thread::stdout_thread_env_disabled()
            && let Err(error) = self.enable_stdout_thread_auto()
        {
            tracing::debug!(%error, "could not start background stdout writer thread on raw mode; staying synchronous");
        }
        Ok(())
    }

    fn send_pending_capability_probe(&mut self) -> io::Result<()> {
        if self.capability_probe_pending {
            self.terminal.query_capabilities()?;
            self.capability_probe_pending = false;
            if let Some(split) = self.split.as_mut() {
                split.wait_for_seed(Instant::now());
            }
        }
        Ok(())
    }

    pub(super) fn send_pending_capability_probe_if_raw(&mut self) -> io::Result<()> {
        if self.capability_probe_pending && stdin_is_non_canonical() {
            self.send_pending_capability_probe()?;
        }
        Ok(())
    }

    /// Restore the terminal on suspend (`Ctrl+Z`) and re-arm it on resume.
    ///
    /// Opt-in, because it requires raw mode and the renderer does not enter raw
    /// mode on its own: call [`enter_raw_mode`](Self::enter_raw_mode) first.
    ///
    /// The `SIGCONT` handler installed here supersedes the renderer's own
    /// resume handler, so [`register_resume_handler`] is called first (it is
    /// idempotent) to record that the repaint flag has an owner. The reverse
    /// order is safe too: the weaker handler is refused, not installed.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active.
    pub fn install_suspend_handler(&mut self) -> io::Result<()> {
        register_resume_handler();
        self.terminal.install_suspend_handler()
    }

    /// Restore the terminal if the process panics.
    ///
    /// Requires raw mode for the same reason as
    /// [`install_suspend_handler`](Self::install_suspend_handler), and is
    /// ordered with [`register_resume_handler`] for the same reason.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active.
    pub fn install_panic_hook(&mut self) -> io::Result<()> {
        register_resume_handler();
        self.terminal.install_panic_hook()
    }

    /// Set background color.
    pub fn set_background(&mut self, color: Rgba) {
        self.background = color;
    }

    /// Mark a rectangular region as dirty for the next present.
    ///
    /// This is useful when you know only a portion of the screen needs to be
    /// refreshed (for example, when updating a small widget).
    pub fn mark_region_dirty(&mut self, rect: Rect) {
        let Some(mut rect) = rect.clamp_to(self.width, self.height) else {
            return;
        };

        let mut i = 0;
        while i < self.manual_dirty_regions.len() {
            if rect.intersects_or_touches(&self.manual_dirty_regions[i]) {
                rect = rect.merge(&self.manual_dirty_regions[i]);
                self.manual_dirty_regions.swap_remove(i);
            } else {
                i += 1;
            }
        }

        self.manual_dirty_regions.push(rect);
    }

    /// Get the currently tracked dirty regions.
    #[must_use]
    pub fn get_dirty_regions(&self) -> &[Rect] {
        &self.manual_dirty_regions
    }

    /// Render into an offscreen layer buffer.
    ///
    /// Layer `0` is the base layer (the regular back buffer). Higher layer IDs are
    /// composited on top, in ascending order.
    ///
    /// The active layer is also used for hit registration via [`Self::register_hit_area`]:
    /// after calling `render_to_layer(layer_id, ...)`, subsequent hit registrations will
    /// target that layer until another `render_to_layer` call or a frame reset.
    pub fn render_to_layer<F>(&mut self, layer_id: u32, render_fn: F)
    where
        F: FnOnce(&mut OptimizedBuffer),
    {
        self.active_hit_layer = layer_id;

        if layer_id == 0 {
            render_fn(&mut self.back_buffer);
            return;
        }

        let width = self.width;
        let height = self.height;

        let layer = match self.layers.entry(layer_id) {
            Entry::Vacant(entry) => {
                let mut buf = OptimizedBuffer::new(width, height);
                // Layer buffers must start fully transparent (no tint/no-op cells).
                buf.clear_transparent_with_pool(&mut self.grapheme_pool);
                entry.insert(buf)
            }
            Entry::Occupied(entry) => entry.into_mut(),
        };
        if layer.size() != (width, height) {
            layer.resize_with_pool(&mut self.grapheme_pool, width, height);
            layer.clear_transparent_with_pool(&mut self.grapheme_pool);
        }

        render_fn(layer);
        self.layers_dirty = true;
    }

    /// Return the number of currently allocated overlay layers.
    #[must_use]
    pub fn get_layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Composite all active layers into the base back buffer.
    ///
    /// Higher layer IDs are composited on top of lower ones, using proper alpha blending.
    pub fn merge_layers(&mut self) {
        if !self.layers_dirty {
            self.active_hit_layer = 0;
            return;
        }

        for layer in self.layers.values() {
            self.back_buffer
                .draw_buffer_with_pool(&mut self.grapheme_pool, 0, 0, layer);
        }

        for grid in self.layer_hit_grids.values() {
            self.back_hit_grid.overlay(grid);
        }

        self.layers_dirty = false;
        self.active_hit_layer = 0;
    }
}

use super::{
    Capabilities, CliRenderer, ClipboardTarget, ColorScheme, ConsoleMode, EditorView,
    FrameDroppedEvent, KittyImageTransport, KittyImageTransportStatus, ListenerId,
    MousePointerStyle, PixelResolution, Renderable, Renderer, StdoutThreadState, TerminalResponse,
    io,
};
use std::time::Duration;

#[cfg(feature = "kitty-zlib")]
const fn kitty_compression_for_transport(
    transport: KittyImageTransport,
) -> crate::terminal::graphics::KittyCompression {
    match transport {
        KittyImageTransport::Zlib => crate::terminal::graphics::KittyCompression::Zlib,
        KittyImageTransport::Raw | KittyImageTransport::File => {
            crate::terminal::graphics::KittyCompression::None
        }
    }
}

#[cfg(not(feature = "kitty-zlib"))]
const fn kitty_compression_for_transport(
    _transport: KittyImageTransport,
) -> crate::terminal::graphics::KittyCompression {
    crate::terminal::graphics::KittyCompression::None
}

impl CliRenderer {
    /// Set the terminal window title.
    ///
    /// The equivalent of upstream's `CliRenderer.setTerminalTitle`. The whole
    /// stack below already existed — `Terminal::set_title` writes OSC 0 and
    /// filters control characters so a title cannot smuggle in an escape
    /// sequence — but the retained API had no route to it, because it
    /// exposes neither its primitive renderer nor its terminal.
    ///
    /// A headless renderer has no terminal. It reports success and writes
    /// nothing, which is what every other terminal-touching method here does.
    ///
    /// # Errors
    ///
    /// Propagates the write error from the terminal.
    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.set_title(title))
    }

    /// Set the terminal mouse pointer shape.
    ///
    /// Headless renderers have no terminal and write nothing.
    pub fn set_mouse_pointer(&mut self, style: MousePointerStyle) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.set_mouse_pointer(style))
    }

    /// Write UTF-8 text to a terminal clipboard through OSC 52.
    ///
    /// Headless renderers have no terminal and write nothing.
    pub fn write_clipboard(&mut self, target: ClipboardTarget, text: &str) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.write_clipboard(target, text))
    }

    /// Copy UTF-8 text to the standard clipboard target.
    pub fn copy_to_clipboard(&mut self, text: &str) -> io::Result<()> {
        self.write_clipboard(ClipboardTarget::Clipboard, text)
    }

    /// Clear a terminal clipboard target through OSC 52.
    ///
    /// Headless renderers have no terminal and write nothing.
    pub fn clear_clipboard(&mut self, target: ClipboardTarget) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.clear_clipboard(target))
    }

    /// Current OSC 52 support state reported by the terminal.
    #[must_use]
    pub fn osc52_support(&self) -> crate::terminal::Osc52Support {
        self.primitive.as_ref().map_or(
            crate::terminal::Osc52Support::Unknown,
            Renderer::osc52_support,
        )
    }

    /// Store the terminal's `OSC7577_TOKEN` for OSC 7577 Program Resume
    /// reports. Headless renderers ignore the token.
    pub fn set_program_resume_token(&mut self, token: impl Into<String>) {
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.set_program_resume_token(token);
        }
    }

    /// Report an OSC 7577 Program Resume command. Headless renderers return
    /// `Ok(false)` and write nothing.
    ///
    /// # Errors
    ///
    /// Returns invalid-input errors for disallowed commands or propagates
    /// writer I/O failures.
    pub fn set_program_resume(&mut self, argv: &[&str], cwd: Option<&str>) -> io::Result<bool> {
        self.primitive
            .as_mut()
            .map_or(Ok(false), |renderer| renderer.set_program_resume(argv, cwd))
    }

    /// Clear the terminal's stored OSC 7577 Program Resume record. Headless
    /// renderers return `Ok(false)` and write nothing.
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn clear_program_resume(&mut self) -> io::Result<bool> {
        self.primitive
            .as_mut()
            .map_or(Ok(false), Renderer::clear_program_resume)
    }

    /// Enable terminal focus reporting (`DECSET 1004`). Headless renderers
    /// succeed and write nothing.
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn enable_focus_reporting(&mut self) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), Renderer::enable_focus_reporting)
    }

    /// Disable terminal focus reporting (`DECRST 1004`). Headless renderers
    /// succeed and write nothing.
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn disable_focus_reporting(&mut self) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), Renderer::disable_focus_reporting)
    }

    /// Whether terminal focus reporting is currently enabled (`false` when
    /// headless).
    #[must_use]
    pub fn focus_reporting_enabled(&self) -> bool {
        self.primitive
            .as_ref()
            .is_some_and(Renderer::focus_reporting_enabled)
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

    /// The light or dark color scheme the terminal last reported.
    ///
    /// [`ColorScheme::Unknown`] until the terminal answers, and always
    /// [`ColorScheme::Unknown`] for a headless renderer. A late answer counts,
    /// so this is worth re-reading rather than sampling once at startup.
    ///
    /// This reads state the terminal reported voluntarily or in response to
    /// [`request_theme_mode`](Self::request_theme_mode). It does not block like
    /// upstream's `waitForThemeMode`; the application owns the input stream and
    /// any timeout policy.
    #[must_use]
    pub fn color_scheme(&self) -> ColorScheme {
        self.primitive
            .as_ref()
            .map_or(ColorScheme::Unknown, Renderer::color_scheme)
    }

    /// Capabilities currently used by terminal-backed or headless rendering.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        self.primitive
            .as_ref()
            .map_or(&self.headless_capabilities, Renderer::capabilities)
    }

    /// Mutable reference to the active terminal or headless capabilities.
    pub fn capabilities_mut(&mut self) -> &mut Capabilities {
        self.primitive
            .as_mut()
            .map_or(&mut self.headless_capabilities, Renderer::capabilities_mut)
    }

    /// Active color support tier (upstream issue #2284).
    #[must_use]
    pub fn color_support(&self) -> crate::terminal::ColorSupport {
        self.capabilities().color
    }

    /// Explicitly override the renderer's color support tier (upstream issue #2284).
    pub fn set_color_support(&mut self, color: crate::terminal::ColorSupport) {
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.set_color_support(color);
        } else {
            self.headless_capabilities.color = color;
            self.headless_capabilities.no_color = color == crate::terminal::ColorSupport::None;
        }
        self.clean_frame_state = None;
        self.render_requested = true;
    }

    /// Set the synchronized-output policy (`Auto`, `On`, or `Off`; upstream PR #1851)
    /// on the underlying terminal renderer. No-op when headless.
    pub fn set_synchronized_output_mode(&mut self, mode: crate::renderer::SynchronizedOutputMode) {
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.set_synchronized_output_mode(mode);
        }
    }

    /// Current synchronized-output policy (`Auto` when headless).
    #[must_use]
    pub fn synchronized_output_mode(&self) -> crate::renderer::SynchronizedOutputMode {
        self.primitive.as_ref().map_or(
            crate::renderer::SynchronizedOutputMode::Auto,
            Renderer::synchronized_output_mode,
        )
    }

    /// Explicitly mark this renderer session as remote (`true`, e.g. SSH/mosh)
    /// or local (`false`) for [`SynchronizedOutputMode::Auto`](crate::renderer::SynchronizedOutputMode::Auto)
    /// (upstream PR #1851). No-op when headless.
    pub fn set_remote(&mut self, remote: bool) {
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.set_remote(remote);
        }
    }

    /// Whether this renderer treats the session as remote.
    #[must_use]
    pub fn is_remote(&self) -> bool {
        self.primitive
            .as_ref()
            .map_or(self.headless_capabilities.remote, Renderer::is_remote)
    }

    /// Per-frame and cumulative cell and byte write counters.
    ///
    /// Headless renderers have no terminal writer and return zeroed counters.
    #[must_use]
    pub fn throughput_stats(&self) -> crate::renderer::RenderThroughputStats {
        self.primitive
            .as_ref()
            .map_or_else(Default::default, Renderer::throughput_stats)
    }

    /// Ask the terminal for its text area size in pixels (`CSI 14 t`) and
    /// nothing else, as
    /// [`Terminal::query_cell_pixel_size`](crate::terminal::Terminal::query_cell_pixel_size)
    /// does. The reply fills the profile only when input goes through
    /// `filter_input`; read the result with `cell_pixel_size()`. From then on
    /// a resize to a new size asks again and refills the size from its reply.
    ///
    /// Returns `Ok(false)` and writes nothing when a pixel query already
    /// waits, when the renderer has no terminal, when the terminal is suspended, or when stdin is a terminal
    /// still in canonical mode (call it after `enter_raw_mode`, so the reply
    /// is not echoed).
    ///
    /// # Errors
    ///
    /// Returns the error of the write or the flush.
    pub fn query_cell_pixel_size(&mut self) -> io::Result<bool> {
        self.primitive
            .as_mut()
            .map_or(Ok(false), Renderer::query_cell_pixel_size)
    }

    /// Exact terminal cell size in pixels, when the current profile proves it.
    #[must_use]
    pub fn cell_pixel_size(&self) -> Option<(u32, u32)> {
        self.primitive
            .as_ref()
            .map_or(self.headless_cell_pixel_size, Renderer::cell_pixel_size)
    }

    /// Terminal profile for a terminal-backed renderer.
    #[must_use]
    pub fn terminal_profile(&self) -> Option<&crate::terminal::TerminalProfile> {
        self.primitive.as_ref().map(Renderer::terminal_profile)
    }

    /// The terminal's text-area size in pixels, when the terminal reported it.
    ///
    /// Upstream's counterpart is the `resolution` getter (pinned head
    /// `da5507e1`, `renderer.ts:1604-1606`). A terminal-backed renderer reads
    /// the replies to `CSI 14 t` with upstream's rules (`@opentui/core`
    /// 0.5.14):
    ///
    /// - The startup capability probe sends the query. A reply counts only
    ///   while a query waits for it, so the first reply wins and a later one
    ///   is ignored. A reply of 0 by 0 pixels is stored.
    /// - A resize to a new size clears the value and sends the query again.
    ///   A resize while a query waits, or while the renderer is suspended,
    ///   owes the query: the reply to the old query is then dropped and the
    ///   query sent again, or the query goes out on [`resume`](Self::resume).
    /// - [`destroy`](Self::destroy) keeps the last value.
    ///
    /// Pass input through [`filter_input`](Self::filter_input) so the replies
    /// reach the renderer. The value is `None` until a reply arrives.
    ///
    /// [`terminal_profile`](Self::terminal_profile) reads the same replies
    /// with its own fail-closed rules, which image placement uses, so the
    /// two can differ: after a second reply inside the startup probe window
    /// or a reply of zero pixels, the profile's pixel size is unknown while
    /// this method keeps the first reply. After a resize both fill again from
    /// the new reply, because the startup probe turned pixel tracking on.
    ///
    /// A headless renderer reports the value set with
    /// [`set_headless_resolution`](Self::set_headless_resolution).
    #[must_use]
    pub fn resolution(&self) -> Option<PixelResolution> {
        let Some(renderer) = self.primitive.as_ref() else {
            return self.headless_resolution;
        };
        let (width, height) = renderer.pixel_resolution()?;
        Some(PixelResolution::new(width, height))
    }

    /// Set the pixel resolution that [`resolution`](Self::resolution) reports
    /// while the renderer has no terminal.
    ///
    /// This is the headless stand-in for the terminal's reply. It is
    /// independent of
    /// [`set_headless_cell_pixel_size`](Self::set_headless_cell_pixel_size),
    /// which sets the cell size that image placement uses. A terminal-backed
    /// renderer ignores this value: [`destroy`](Self::destroy) replaces it
    /// with the terminal's last value.
    pub fn set_headless_resolution(&mut self, resolution: Option<PixelResolution>) {
        self.headless_resolution = resolution;
    }

    /// The console mode, as last set with
    /// [`set_console_mode`](Self::set_console_mode).
    ///
    /// It starts at [`ConsoleMode::ConsoleOverlay`], upstream's default for
    /// `createCliRenderer`. Upstream's counterpart is the `consoleMode` getter
    /// (pinned head `da5507e1`, `renderer.ts:1550-1552`).
    #[must_use]
    pub const fn console_mode(&self) -> ConsoleMode {
        self.console_mode
    }

    /// Record the console mode.
    ///
    /// Carried, not applied: this crate has no console overlay
    ///, so the mode captures no output and draws nothing.
    /// Upstream's setter (`renderer.ts:1554-1561`) also activates or
    /// deactivates its overlay.
    pub fn set_console_mode(&mut self, mode: ConsoleMode) {
        self.console_mode = mode;
    }

    /// The Kitty compression policy derived from the active
    /// [`KittyImageTransport`] request (`o=z` when `kitty-zlib` is enabled).
    pub(super) const fn requested_kitty_compression(
        &self,
    ) -> crate::terminal::graphics::KittyCompression {
        kitty_compression_for_transport(self.kitty_status.requested())
    }

    /// The Kitty image transport last requested with
    /// [`set_kitty_image_transport`](Self::set_kitty_image_transport).
    ///
    /// It starts at [`KittyImageTransport::Raw`]. Reviewed head only: the
    /// `kittyImageTransport` getter exists at `32d67005`
    /// (`renderer.ts:1902-1904`), not at the stable pin `da5507e1`.
    #[must_use]
    pub const fn kitty_image_transport(&self) -> KittyImageTransport {
        self.kitty_status.requested()
    }

    /// Apply a Kitty image transport request, synchronizing local-pane `t=f`
    /// probe eligibility and status counters.
    pub(super) fn apply_kitty_transport_request(&mut self, mode: KittyImageTransport) -> bool {
        let terminal = self.primitive.is_some();
        let eligible_local_kitty = self.primitive.as_ref().is_some_and(|renderer| {
            crate::retained::kitty_file_transport_eligible(
                crate::retained::KittyFileTransportPlatform::current(),
                renderer.is_remote(),
                renderer.capabilities().tmux,
                renderer.capabilities().kitty_graphics,
            )
        });
        let changed = self.kitty_status.request(mode, terminal);
        {
            let mut file_tx = self.kitty_file_transport.borrow_mut();
            file_tx.on_request(
                mode,
                terminal,
                eligible_local_kitty,
                std::time::Instant::now(),
            );
            self.kitty_status.sync_file_transport(&file_tx);
        }
        changed
    }

    /// Request a Kitty image transport.
    ///
    /// Reviewed head only (`renderer.ts:1906-1914` at `32d67005`). As
    /// upstream does, the call is ignored after [`destroy`](Self::destroy),
    /// and a change requests a render through
    /// [`take_render_request`](Self::take_render_request). The effective
    /// encoding, the fallback and the file state stay until the next
    /// transfer sets them; see
    /// [`kitty_image_transport_status`](Self::kitty_image_transport_status).
    pub fn set_kitty_image_transport(&mut self, mode: KittyImageTransport) {
        if self.destroyed {
            return;
        }
        if self.apply_kitty_transport_request(mode) {
            self.render_requested = true;
        }
    }

    /// Configure the timeout for Kitty `t=f` capability probes and staged
    /// temporary files (defaults to 5 s, matching upstream
    /// `packages/native/src/kitty-transport.zig`).
    pub fn set_kitty_file_transport_timeout(&mut self, timeout: Duration) {
        self.kitty_file_transport.borrow_mut().set_timeout(timeout);
    }

    /// Override the directory used for local-pane Kitty `t=f` temporary files
    /// (defaults to `std::env::temp_dir()`).
    pub fn set_kitty_file_transport_dir(&mut self, dir: std::path::PathBuf) {
        self.kitty_file_transport.borrow_mut().set_temp_dir(dir);
    }

    /// Expire timed-out Kitty `t=f` probes and staged temporary files and
    /// synchronize [`kitty_image_transport_status`](Self::kitty_image_transport_status).
    pub fn poll_kitty_file_transport(&mut self) {
        let mut file_tx = self.kitty_file_transport.borrow_mut();
        if file_tx.poll_timeouts(std::time::Instant::now()) {
            self.render_requested = true;
        }
        self.kitty_status.sync_file_transport(&file_tx);
    }

    /// Cancel pending Kitty file transfers, unlink staged temporary files, and
    /// request a render.
    ///
    /// Upstream's counterpart is `cancelKittyImageTransport()`
    /// (`renderer.ts:1944-1948`). Unlinks any pending probe or image temp
    /// files immediately. Under a [`File`](KittyImageTransport::File) request,
    /// `Disabled`, `Probing`, and `Ready` transition to
    /// [`Cancelled`](super::KittyFileTransportState::Cancelled), while
    /// [`Unsupported`](super::KittyFileTransportState::Unsupported) stays
    /// unchanged. A render is requested through
    /// [`take_render_request`](Self::take_render_request). The call does
    /// nothing after [`destroy`](Self::destroy).
    pub fn cancel_kitty_image_transport(&mut self) {
        if self.destroyed {
            return;
        }
        let requested = self.kitty_status.requested();
        {
            let mut file_tx = self.kitty_file_transport.borrow_mut();
            file_tx.cancel(requested);
            self.kitty_status.cancel();
            self.kitty_status.sync_file_transport(&file_tx);
        }
        self.render_requested = true;
    }

    /// The Kitty image transport requested and the one in effect.
    ///
    /// Reviewed head only (`renderer.ts:1925-1941` at `32d67005`). As
    /// upstream does, each Kitty transfer in a frame's graphics output sets
    /// the effective encoding and the fallback, and they stay until the next
    /// transfer, also across a transport change:
    ///
    /// - Before the first transfer every request reports
    ///   [`Raw`](super::KittyImageEncoding::Raw) and no fallback.
    /// - A PNG sent unchanged (`f=100`) reports
    ///   [`Png`](super::KittyImageEncoding::Png); zlib-compressed raw pixels
    ///   (`o=z`) report [`Zlib`](super::KittyImageEncoding::Zlib); uncompressed
    ///   raw pixels report [`Raw`](super::KittyImageEncoding::Raw).
    /// - A [`Raw`](KittyImageTransport::Raw) request reports no fallback. A
    ///   [`Zlib`](KittyImageTransport::Zlib) request reports no fallback for a
    ///   PNG or a compressed (`o=z`) transfer, and
    ///   [`Compression`](super::KittyImageTransportFallback::Compression) when
    ///   compression did not shrink the payload or the `kitty-zlib` feature is
    ///   disabled. A [`File`](KittyImageTransport::File) request reports
    ///   [`Unavailable`](super::KittyImageTransportFallback::Unavailable).
    ///
    /// On an eligible local, non-tmux Unix Kitty terminal, a
    /// [`File`](KittyImageTransport::File) request stages a 1x1 `a=q,t=f`
    /// probe file and transitions `Disabled -> Probing -> Ready` on an `OK`
    /// reply (or `Unsupported` / `Timeout` on error or timeout). Remote panes,
    /// tmux panes, non-Kitty terminals, and Windows (`#2230`) refuse file
    /// transport with [`Unsupported`](super::KittyFileTransportState::Unsupported)
    /// without writing probe files; headless renderers stay
    /// [`Disabled`](super::KittyFileTransportState::Disabled).
    ///
    /// Upstream reports defaults after `destroy`, while this method keeps the
    /// last status. The status counts every Kitty transfer in the frame's
    /// graphics output, including one a custom renderable writes.
    #[must_use]
    pub const fn kitty_image_transport_status(&self) -> KittyImageTransportStatus {
        self.kitty_status.status()
    }

    /// Request default terminal colors, then indexed palette entries.
    ///
    /// The palette queries go out only once the terminal has reported a
    /// default color (upstream PR #2262); see
    /// [`Terminal::request_palette`](crate::terminal::Terminal::request_palette).
    /// This only writes bounded queries through a terminal-backed renderer. It
    /// is a no-op for a headless renderer and never reads stdin. The application
    /// must pass subsequent input through
    /// [`filter_input_with_responses`](Self::filter_input_with_responses), which
    /// also releases a waiting palette query.
    ///
    /// # Errors
    ///
    /// Returns the terminal write or flush error for a terminal-backed renderer.
    pub fn request_terminal_palette(&mut self, size: u16) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.request_terminal_palette(size))
    }

    /// Like [`request_terminal_palette`](Self::request_terminal_palette), with
    /// a DA1 sentinel after each round outside tmux (upstream PRs #1969 and
    /// #2262).
    ///
    /// Returns `Ok(true)` when a terminal-backed renderer writes DA1
    /// sentinels, or `Ok(false)` on headless or tmux renderers.
    ///
    /// # Errors
    ///
    /// Returns the terminal write or flush error for a terminal-backed renderer.
    pub fn request_terminal_palette_with_sentinel(&mut self, size: u16) -> io::Result<bool> {
        self.primitive.as_mut().map_or(Ok(false), |renderer| {
            renderer.request_terminal_palette_with_sentinel(size)
        })
    }

    /// Request the terminal colors used to infer light or dark mode.
    ///
    /// This only writes queries; the application remains responsible for
    /// reading stdin and feeding the replies back through this renderer.
    ///
    /// # Errors
    ///
    /// Returns the terminal write or flush error for a terminal-backed renderer.
    pub fn request_theme_mode(&mut self) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), Renderer::request_theme_mode)
    }

    /// Request the terminal colors used to infer light or dark mode with a
    /// trailing DA1 sentinel outside tmux (upstream PR #1969).
    ///
    /// Returns `Ok(true)` when a terminal-backed renderer wrote the DA1
    /// sentinel, or `Ok(false)` on headless or tmux renderers.
    ///
    /// # Errors
    ///
    /// Returns the terminal write or flush error for a terminal-backed renderer.
    pub fn request_theme_mode_with_sentinel(&mut self) -> io::Result<bool> {
        self.primitive
            .as_mut()
            .map_or(Ok(false), Renderer::request_theme_mode_with_sentinel)
    }

    /// Remove terminal replies from application-owned input.
    ///
    /// A headless renderer has no pending terminal queries and returns the bytes
    /// unchanged.
    #[must_use]
    pub fn filter_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut kitty_changed = false;
        let file_tx = &self.kitty_file_transport;
        let filtered = self.primitive.as_mut().map_or_else(
            || bytes.to_vec(),
            |renderer| {
                renderer.filter_input_with_responses(bytes, |resp| {
                    if file_tx.borrow_mut().handle_response(resp) {
                        kitty_changed = true;
                    }
                })
            },
        );
        if kitty_changed {
            self.kitty_status
                .sync_file_transport(&self.kitty_file_transport.borrow());
            self.render_requested = true;
        }
        self.sync_session_width_method();
        self.request_render_if_footer_seeded();
        filtered
    }

    /// Remove terminal replies and report each typed reply in wire order.
    ///
    /// The callback observes replies after terminal state has been updated. A
    /// headless renderer returns the input unchanged and invokes no callback.
    pub fn filter_input_with_responses<F>(&mut self, bytes: &[u8], mut on_response: F) -> Vec<u8>
    where
        F: FnMut(&TerminalResponse),
    {
        let mut kitty_changed = false;
        let file_tx = &self.kitty_file_transport;
        let filtered = self.primitive.as_mut().map_or_else(
            || bytes.to_vec(),
            |renderer| {
                renderer.filter_input_with_responses(bytes, |resp| {
                    if file_tx.borrow_mut().handle_response(resp) {
                        kitty_changed = true;
                    }
                    on_response(resp);
                })
            },
        );
        if kitty_changed {
            self.kitty_status
                .sync_file_transport(&self.kitty_file_transport.borrow());
            self.render_requested = true;
        }
        self.sync_session_width_method();
        self.request_render_if_footer_seeded();
        filtered
    }

    /// A split footer holds its first frame until the startup cursor report
    /// arrives, and the first frame after a resize until the cursor report
    /// that the resize asked for; once input has delivered the report, ask
    /// for that frame through [`take_render_request`](Self::take_render_request).
    pub(super) fn request_render_if_footer_seeded(&mut self) {
        let seeded = self
            .primitive
            .as_ref()
            .is_some_and(Renderer::split_footer_report_arrived);
        if seeded {
            self.render_requested = true;
        }
    }

    /// Release input bytes held while determining whether an escape sequence is
    /// a terminal reply. Headless renderers hold no input.
    #[must_use]
    pub fn take_pending_input(&mut self) -> Vec<u8> {
        self.primitive
            .as_mut()
            .map_or_else(Vec::new, Renderer::take_pending_input)
    }

    /// The number of retained render passes this renderer has run.
    ///
    /// Zero before the first pass, then one more after each. It is the same
    /// counter [`LifecyclePass::frame_id`](crate::retained::LifecyclePass::frame_id) carries, so a renderable's hook and
    /// the application agree on which frame they are in.
    #[must_use]
    pub const fn frame_id(&self) -> u64 {
        self.frame_id
    }

    /// Return whether a lifecycle hook requested another render, then reset it.
    #[must_use]
    pub fn take_render_request(&mut self) -> bool {
        std::mem::take(&mut self.render_requested)
    }

    /// Request another render pass and mark the current cached frame invalid.
    ///
    /// Sets the flag read by [`take_render_request`](Self::take_render_request)
    /// and ensures the next [`render_frame`](Self::render_frame) or
    /// [`render_frame_headless`](Self::render_frame_headless) call redraws the
    /// tree even when [`reuse_clean_frames`](Self::reuse_clean_frames) is on.
    pub fn request_render(&mut self) {
        self.render_requested = true;
        self.clean_frame_state = None;
    }

    /// Whether [`render_frame`](Self::render_frame) and
    /// [`render_frame_headless`](Self::render_frame_headless) skip the buffer
    /// clear, render walk, and hit-grid rebuild when no node in the tree is
    /// dirty.
    ///
    /// Defaults to `false`; see [`set_reuse_clean_frames`](Self::set_reuse_clean_frames)
    /// for the contract an application opts into.
    #[must_use]
    pub const fn reuse_clean_frames(&self) -> bool {
        self.reuse_clean_frames
    }

    /// Enable or disable reusing the previous frame when the tree and renderer
    /// state are clean.
    ///
    /// When `reuse` is `true`, [`render_frame`](Self::render_frame) and
    /// [`render_frame_headless`](Self::render_frame_headless) still advance the
    /// clock, run every node's
    /// [`on_lifecycle_pass_with_context`](crate::retained::Renderable::on_lifecycle_pass_with_context),
    /// invoke registered frame callbacks ([`set_frame_callback`](Self::set_frame_callback)),
    /// and run [`emit_sideband`](crate::retained::Renderable::emit_sideband). If
    /// after those hooks no node in the tree has `dirty == true`, no sideband
    /// bytes were emitted, no render was requested, and the render dimensions,
    /// background color, mouse-tracking flag, drag-capture target, terminal
    /// capabilities, and cell pixel size match the last drawn frame, the
    /// renderer keeps the existing cell buffer and hit grid without clearing,
    /// running the tree draw pass,
    /// rebuilding the hit grid, or re-cleaning the tree.
    ///
    /// # Why this is opt-in
    ///
    /// [`RenderableState`](crate::retained::RenderableState) fields (`left`,
    /// `top`, `width`, `height`, `visible`, `fg`, `bg`, `opacity`, `children`)
    /// are `pub` on the built-in renderables. A caller that writes
    /// `node.state.left = 5` directly without calling
    /// [`Renderable::mark_dirty`] or
    /// [`Renderable::set_position`]
    /// leaves `state.dirty` false. With `reuse_clean_frames` off (the default),
    /// every frame redraws the whole tree so direct field writes still appear.
    ///
    /// # Time-dependent renderables (animations and cursor blink)
    ///
    /// Built-in renderables do not compute cell output directly from the
    /// `delta_time` passed to [`Renderable::render`].
    /// [`TimeToFirstDrawRenderable`](crate::retained::TimeToFirstDrawRenderable)
    /// latches its elapsed time on its first draw (while dirty) and marks
    /// itself dirty on `reset()`. An animation driven by
    /// [`TimelineEngine::attach`](crate::animation::TimelineEngine::attach), a
    /// frame callback, or a cursor blink updated in
    /// [`on_lifecycle_pass`](crate::retained::Renderable::on_lifecycle_pass)
    /// runs before the dirty check on every pass; when its visual state
    /// changes, it must mark the affected renderable dirty (through its setter
    /// or [`Renderable::mark_dirty`])
    /// or call [`RenderContext::request_render`](crate::retained::RenderContext::request_render)
    /// / [`request_render`](Self::request_render). A custom `Renderable::render`
    /// implementation that derives cells from `delta_time` or external state
    /// without marking itself dirty in `on_lifecycle_pass` will not be called
    /// on clean frames.
    ///
    /// # Direct buffer drawing in `render_before` and `render_after`
    ///
    /// [`Renderable::render_before`]
    /// and [`Renderable::render_after`]
    /// run during the render command pass and receive `&self` and
    /// `&mut OptimizedBuffer`. When a clean frame is reused, the draw pass
    /// does not run and the previous frame's cells remain in the buffer. A hook
    /// that draws into the buffer from external state must mark its renderable
    /// dirty (or call [`request_render`](Self::request_render)) whenever that
    /// external state changes.
    pub fn set_reuse_clean_frames(&mut self, reuse: bool) {
        self.reuse_clean_frames = reuse;
        if !reuse {
            self.clean_frame_state = None;
        }
    }

    /// Whether diffed and skipped clean frames are checked cell-for-cell
    /// against a full repaint (GH #40 / upstream PR #1783). Defaults to `false`.
    #[must_use]
    pub const fn verify_frame_diff(&self) -> bool {
        self.verify_frame_diff
    }

    /// Enable or disable verification comparing diffed and skipped clean frames
    /// against a full repaint (GH #40 / upstream PR #1783).
    ///
    /// Forwards to the underlying primitive [`Renderer::set_verify_frame_diff`]
    /// when terminal-backed, and also verifies skipped frames inside
    /// [`render_frame`](Self::render_frame) under
    /// [`set_reuse_clean_frames`](Self::set_reuse_clean_frames) by repainting
    /// into a scratch buffer and comparing every cell.
    ///
    /// Note: [`render_frame_headless`](Self::render_frame_headless) returns
    /// `&OptimizedBuffer` rather than `io::Result`, so skipped-frame
    /// verification errors are surfaced through [`render_frame`](Self::render_frame).
    pub fn set_verify_frame_diff(&mut self, enabled: bool) {
        self.verify_frame_diff = enabled;
        if let Some(ref mut renderer) = self.primitive {
            renderer.set_verify_frame_diff(enabled);
        }
    }

    /// Maximum encoded bytes allowed in one rendered frame, or `None` when
    /// unlimited (GH #51 / upstream PR #1890; defaults to
    /// [`DEFAULT_MAX_FRAME_BYTES`](crate::renderer::DEFAULT_MAX_FRAME_BYTES) = 8 MiB).
    #[must_use]
    pub fn max_frame_bytes(&self) -> Option<usize> {
        self.primitive
            .as_ref()
            .map_or(self.max_frame_bytes, Renderer::max_frame_bytes)
    }

    /// Set the single-frame encoded output byte limit, or `None` to disable it
    /// (GH #51 / upstream PR #1890).
    pub fn set_max_frame_bytes(&mut self, limit: Option<usize>) {
        self.max_frame_bytes = limit;
        if let Some(ref mut renderer) = self.primitive {
            if renderer.max_frame_bytes() != limit
                && renderer.last_present_dropped()
                && renderer.split_replay_pending()
            {
                self.render_requested = true;
            }
            renderer.set_max_frame_bytes(limit);
        }
        self.clean_frame_state = None;
    }

    /// Register a listener for `frame:dropped` events fired once per distinct
    /// oversized frame or split-footer scrollback commit (GH #51 / upstream PR #1890).
    pub fn on_frame_dropped(
        &mut self,
        listener: impl FnMut(FrameDroppedEvent) + 'static,
    ) -> ListenerId {
        let id = ListenerId::next();
        self.frame_dropped_listeners.push((id, Box::new(listener)));
        id
    }

    /// Remove a listener registered with [`on_frame_dropped`](Self::on_frame_dropped).
    pub fn off_frame_dropped(&mut self, id: ListenerId) -> bool {
        let before = self.frame_dropped_listeners.len();
        self.frame_dropped_listeners
            .retain(|(listener_id, _)| *listener_id != id);
        self.frame_dropped_listeners.len() != before
    }

    /// Dispatch any `frame:dropped` events recorded during this frame.
    pub(super) fn dispatch_frame_dropped_events(&mut self, events: Vec<FrameDroppedEvent>) {
        for event in events {
            for (_, listener) in &mut self.frame_dropped_listeners {
                listener(event);
            }
        }
    }

    /// Total frames and split-footer commits dropped for exceeding
    /// [`max_frame_bytes`](Self::max_frame_bytes).
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.primitive
            .as_ref()
            .map_or(self.headless_dropped_frames, Renderer::dropped_frames)
    }

    /// Cumulative encoded bytes dropped for exceeding
    /// [`max_frame_bytes`](Self::max_frame_bytes).
    #[must_use]
    pub fn dropped_frame_bytes(&self) -> u64 {
        self.primitive.as_ref().map_or(
            self.headless_dropped_frame_bytes,
            Renderer::dropped_frame_bytes,
        )
    }

    /// Whether deferred Kitty image uploads are waiting for a subsequent frame
    /// (GH #51 / upstream PR #1890).
    #[must_use]
    pub fn image_uploads_pending(&self) -> bool {
        self.image_uploads_pending
            || self
                .primitive
                .as_ref()
                .is_some_and(Renderer::image_uploads_pending)
    }

    /// Enable or disable the dedicated background stdout writer thread on the
    /// underlying terminal renderer (GH #46 / upstream PRs #1858, #1881).
    ///
    /// Headless renderers have no terminal and succeed without starting a thread.
    pub fn set_stdout_thread_enabled(&mut self, enabled: bool) -> io::Result<()> {
        self.primitive.as_mut().map_or(Ok(()), |renderer| {
            renderer.set_stdout_thread_enabled(enabled)
        })
    }

    /// Whether the dedicated background stdout writer thread is currently active.
    #[must_use]
    pub fn stdout_thread_enabled(&self) -> bool {
        self.primitive
            .as_ref()
            .is_some_and(Renderer::stdout_thread_enabled)
    }

    /// Current activity state of the background stdout writer thread.
    #[must_use]
    pub fn stdout_thread_state(&self) -> StdoutThreadState {
        self.primitive
            .as_ref()
            .map_or(StdoutThreadState::Idle, Renderer::stdout_thread_state)
    }

    /// Poll the background stdout writer thread to surface any I/O error and
    /// present a pending coalesced frame once the worker is idle.
    pub fn poll_stdout_thread(&mut self) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), Renderer::poll_stdout_thread)
    }

    /// Wait until any in-flight frame, coalesced frame, and queued control
    /// writes have been written and flushed on the background stdout thread.
    pub fn flush_stdout_thread(&mut self) -> io::Result<()> {
        self.primitive
            .as_mut()
            .map_or(Ok(()), Renderer::flush_stdout_thread)
    }

    /// Discard any unsent coalesced frame and held sideband waiting behind an
    /// in-flight stdout write.
    pub fn drop_queued_stdout(&mut self) {
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.drop_queued_stdout();
        }
    }

    /// Configure the stall and maximum-wait close timeouts used when draining
    /// queued stdout output during teardown (GH #46 / upstream PRs #1872, #1893).
    pub fn set_stdout_close_timeouts(&mut self, stall_timeout: Duration, max_wait: Duration) {
        if let Some(renderer) = self.primitive.as_mut() {
            renderer.set_stdout_close_timeouts(stall_timeout, max_wait);
        }
    }

    /// Number of intermediate frames coalesced while the background stdout
    /// thread was busy writing an earlier frame.
    #[must_use]
    pub fn coalesced_frames(&self) -> u64 {
        self.primitive
            .as_ref()
            .map_or(0, Renderer::coalesced_frames)
    }

    /// Report whether a key came from the numeric keypad.
    ///
    /// When on, keypad keys that type text and arrive from a host terminal
    /// using the Kitty keyboard protocol carry
    /// [`KeyModifiers::KEYPAD`](crate::KeyModifiers::KEYPAD); see
    /// [`InputParser::set_report_keypad`](crate::input::InputParser::set_report_keypad) for the exact keys. Off by default,
    /// because code that checks `modifiers.is_empty()` would otherwise drop
    /// keypad digits.
    pub fn set_report_keypad(&mut self, on: bool) {
        self.input_parser.set_report_keypad(on);
    }

    /// Whether the retained tree or renderer state has changed since the last
    /// drawn frame.
    ///
    /// Returns `true` before the first frame, after a resize or screen-mode
    /// change, after a background-color or mouse-tracking change, after a
    /// capability or cell-pixel-size change, after
    /// [`request_render`](Self::request_render) or a selection change, when a
    /// split-footer scrollback commit is queued, or when any node in the
    /// retained tree is dirty.
    ///
    /// [`render_frame`](Self::render_frame) and
    /// [`render_frame_headless`](Self::render_frame_headless) re-evaluate this
    /// after running lifecycle hooks, frame callbacks, and `emit_sideband`, so
    /// a hook or callback that marks a node dirty during the pass still draws
    /// in that frame.
    #[must_use]
    pub fn needs_redraw(&self) -> bool {
        if self.image_uploads_pending() {
            return true;
        }
        if self.primitive.as_ref().is_some_and(|renderer| {
            renderer.needs_full_redraw()
                || renderer.has_coalesced_frame()
                || renderer.split_has_pending_rows()
        }) {
            return true;
        }
        if self
            .primitive
            .as_ref()
            .is_some_and(Renderer::is_split_footer)
            && (!self.scrollback_queue.is_empty() || !self.pending_stdout_row.is_empty())
        {
            return true;
        }
        let render_size = self.render_size();
        let clean_matches = self.clean_frame_state.as_ref().is_some_and(|clean| {
            clean.matches(
                render_size,
                (self.config.background_color, self.selection_colors()),
                self.config.use_mouse,
                self.capabilities(),
                self.cell_pixel_size(),
                self.captured_renderable,
            )
        });
        !clean_matches || self.root.is_subtree_dirty()
    }
}

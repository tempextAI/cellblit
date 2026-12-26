use super::{
    ActiveProbe, CAPABILITY_PROBE_DEADLINE, Capabilities, CapabilityQueryState, ColorScheme,
    CursorReports, CursorState, ExpectedReply, Instant, Osc52Support, Osc66Probe,
    PendingPaletteQuery, ProbeTarget, RawModeGuard, ScannedInput, Terminal, TerminalProfile,
    TerminalResponse, TextAreaSizeReports, Write, capabilities, enable_raw_mode,
    install_panic_hook_once, io, pixel_resolution, probe_expected, program_resume, program_status,
    query_constants, suspend,
};

impl<W: Write> Terminal<W> {
    /// Create a new terminal with the given writer.
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            capabilities: Capabilities::detect(),
            queries: CapabilityQueryState::new(),
            cursor: CursorState::default(),
            alt_screen: false,
            mouse_enabled: false,
            focus_reporting: false,
            modify_other_keys: false,
            kitty_keyboard: 0,
            kitty_keyboard_query_pending: false,
            kitty_keyboard_confirmed: false,
            decrpm_2027_resolved: false,
            initial_mode_2027: None,
            unicode_grapheme_mode: false,
            unicode_grapheme_mode_touched: false,
            mouse_pointer: None,
            color_scheme_updates: false,
            title_set: false,
            cursor_color_set: false,
            background_set: false,
            color_scheme: ColorScheme::Unknown,
            default_colors_reported: false,
            pending_palette_query: None,
            restore_armed: false,
            auto_restore: true,
            restore_on_drop: true,
            capabilities_changed: false,
            raw_mode_guard: None,
            suspended: None,
            profile: TerminalProfile::unknown(),
            active_probe: None,
            osc66_probe: Osc66Probe::Idle,
            osc52_support: Osc52Support::Unknown,
            startup_cursor: None,
            cursor_reports: CursorReports::default(),
            size_reports: TextAreaSizeReports::default(),
            scroll_region: false,
            status: program_status::StatusOutput::default(),
            resume: program_resume::ProgramResumeOutput::default(),
            pixel_resolution: pixel_resolution::PixelResolutionReading::default(),
            pixel_probe: None,
            pixel_tracking: false,
            program_status_override: capabilities::program_status_override(),
            custom_writer: false,
            kitty_image_epoch: 0,
            clear_screen_prefix: super::output_ops::ClearScreenPrefix::default(),
        }
    }

    /// Whether entering raw mode also arms the out-of-band restore paths.
    #[must_use]
    pub fn auto_restore(&self) -> bool {
        self.auto_restore
    }

    /// Choose whether [`enter_raw_mode`](Self::enter_raw_mode) arms the
    /// out-of-band restore paths. On by default; see that method for why.
    ///
    /// Only read when raw mode is entered, so set it before that. Turning it
    /// off after the fact is [`remove_suspend_handler`](Self::remove_suspend_handler)
    /// and [`remove_terminate_handler`](Self::remove_terminate_handler); the
    /// panic hook cannot be removed, because it chains to the hook it replaced
    /// and restores nothing once the terminal has been handed back.
    pub fn set_auto_restore(&mut self, enabled: bool) {
        self.auto_restore = enabled;
    }

    /// Whether dropping the terminal runs [`cleanup`](Self::cleanup).
    pub(crate) fn restore_on_drop(&self) -> bool {
        self.restore_on_drop
    }

    /// Choose whether dropping the terminal runs [`cleanup`](Self::cleanup).
    /// An explicit `cleanup` call writes either way.
    pub(crate) fn set_restore_on_drop(&mut self, enabled: bool) {
        self.restore_on_drop = enabled;
    }

    /// Whether this terminal writes to a caller-supplied custom writer rather
    /// than the process's stdout TTY.
    pub(crate) const fn uses_custom_writer(&self) -> bool {
        self.custom_writer
    }

    /// Mark whether output targets a caller-supplied custom writer.
    pub(crate) fn set_custom_writer(&mut self, custom: bool) {
        self.custom_writer = custom;
    }

    /// Check if terminal is in raw mode.
    #[must_use]
    pub fn is_raw_mode(&self) -> bool {
        self.raw_mode_guard.is_some()
    }

    /// Enter raw mode.
    ///
    /// Raw mode disables terminal line buffering, echo, and signal processing,
    /// allowing the application to receive individual key presses.
    ///
    /// # This also arms the restore paths
    ///
    /// Unless [`set_auto_restore(false)`](Self::set_auto_restore) says
    /// otherwise, entering raw mode installs the panic hook and the `SIGTSTP` /
    /// `SIGCONT` and `SIGINT` / `SIGTERM` handlers — exactly what
    /// [`install_panic_hook`](Self::install_panic_hook),
    /// [`install_suspend_handler`](Self::install_suspend_handler) and
    /// [`install_terminate_handler`](Self::install_terminate_handler) do, which
    /// remain available for a program that wants them unconditionally.
    ///
    /// Installing process-wide handlers from a library is normally rude, and
    /// these were opt-in for that reason. They are on by default because the
    /// alternative turned out to be worse. Release builds set
    /// `panic = "abort"`, so no `Drop` runs on a panic: not this type's, not
    /// the renderer's, not [`RawModeGuard`]'s. A program that never called
    /// `install_panic_hook` therefore had *no* restore path at all, and any
    /// panic anywhere in the process — including one from a dependency, on a
    /// thread that has never heard of this crate — left the user at a shell
    /// with echo off and mouse reports printing as text. The default was the
    /// unsafe one, and the two handlers that mattered most were the two that
    /// were off.
    ///
    /// Raw mode is the right moment for it. It is the point where the terminal
    /// enters a state only this crate knows how to leave, so it is also the
    /// point where something has to be able to leave it. Before that call there
    /// is nothing to restore *from*: the handlers replay the settings saved
    /// when raw mode was entered.
    ///
    /// What keeps this from being the rudeness it looks like:
    ///
    /// - Arming by default claims only signals nobody else wanted. A signal
    ///   already carrying a handler the program installed is left alone; a
    ///   program that means to own `SIGTERM` owns it by installing first.
    /// - Every handler restores the terminal and then re-raises the signal with
    ///   the default disposition, so the process still stops on `Ctrl+Z` and
    ///   still dies of the signal with the wait status the parent expects.
    /// - The panic hook chains to the hook it replaced, so the program's own
    ///   panic reporting still runs — against a readable screen.
    /// - Nothing is written unless a mode is actually on, and
    ///   [`cleanup`](Self::cleanup) stands the handlers down as soon as an
    ///   ordinary exit has flushed the restore.
    ///
    /// # Errors
    ///
    /// Returns the underlying `termios` error when stdin is not a terminal.
    /// Failing to arm is not an error: raw mode was entered either way, and
    /// reporting it would push callers into treating a working terminal as a
    /// failure.
    pub fn enter_raw_mode(&mut self) -> io::Result<()> {
        if self.raw_mode_guard.is_none() {
            self.raw_mode_guard = Some(enable_raw_mode()?);
            if self.auto_restore {
                self.arm_default_restore();
            }
        }
        Ok(())
    }

    /// Arm every out-of-band restore path, claiming no signal the program has
    /// already taken.
    pub(super) fn arm_default_restore(&mut self) {
        // Cannot fail: the guard was installed immediately above, and that is
        // the only thing `arm_restore_state` needs.
        if self.arm_restore_state(suspend::Claim::IfUnclaimed).is_err() {
            return;
        }
        suspend::arm_terminate(suspend::Claim::IfUnclaimed);
        install_panic_hook_once();
    }

    /// Exit raw mode.
    ///
    /// Restores the terminal to its original state before raw mode was
    /// enabled. Raw mode counts as exited even when the restore fails.
    ///
    /// # Errors
    ///
    /// Returns the error when the terminal cannot be put back in its saved
    /// mode.
    pub fn exit_raw_mode(&mut self) -> io::Result<()> {
        self.raw_mode_guard
            .take()
            .map_or(Ok(()), RawModeGuard::restore_now)
    }

    /// Get terminal capabilities.
    #[must_use]
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Get mutable access to terminal capabilities.
    pub fn capabilities_mut(&mut self) -> &mut Capabilities {
        &mut self.capabilities
    }

    /// Read-only access to the bounded probe profile. The profile is
    /// populated automatically from the same replies that update
    /// [`capabilities`](Self::capabilities), correlated against the window
    /// opened by [`query_capabilities`](Self::query_capabilities). Every
    /// unproven field is [`Reported::Unknown`](crate::terminal::Reported::Unknown).
    #[must_use]
    pub fn profile(&self) -> &TerminalProfile {
        &self.profile
    }

    /// The terminal's text-area size in pixels, width then height, read from
    /// the `CSI 14 t` replies with upstream's rules (`pixel_resolution.rs`).
    pub(crate) const fn pixel_resolution(&self) -> Option<(u32, u32)> {
        self.pixel_resolution.value()
    }

    /// Update the profile's cell grid for a resize, as
    /// [`profile_set_text_cell_geometry`](Self::profile_set_text_cell_geometry)
    /// does, and follow upstream for the pixel size: a new size clears it and
    /// sends `CSI 14 t`, or owes the query while one waits or the terminal is
    /// suspended. A resize to the same size changes nothing.
    pub(crate) fn resize_text_cell_geometry(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        let unchanged = matches!(
            (
                self.profile.text_columns.as_value(),
                self.profile.text_rows.as_value(),
            ),
            (Some(&c), Some(&r)) if c == columns && r == rows
        );
        self.profile.set_text_cell_geometry(columns, rows);
        if !unchanged && self.pixel_resolution.resized(self.suspended.is_some()) {
            self.send_pixel_query()?;
        }
        Ok(())
    }

    /// Write `CSI 14 t`, flush, and record that a query waits. While pixel
    /// tracking is on, open a fresh pixel window for the reply once the write
    /// succeeds.
    pub(super) fn send_pixel_query(&mut self) -> io::Result<()> {
        self.writer
            .write_all(query_constants::PIXEL_RESOLUTION.as_bytes())?;
        self.pixel_resolution.query_sent();
        if self.pixel_tracking {
            self.open_pixel_probe();
        }
        self.writer.flush()
    }

    /// Open a pixel window that closes [`CAPABILITY_PROBE_DEADLINE`] from now.
    pub(super) fn open_pixel_probe(&mut self) {
        self.pixel_probe = Some(ActiveProbe::open(
            &[ExpectedReply::PixelSize],
            Instant::now() + CAPABILITY_PROBE_DEADLINE,
        ));
    }

    /// Whether the terminal keeps its pixel size current: it has asked for
    /// the pixel size through `query_capabilities` or
    /// `query_cell_pixel_size`.
    pub(crate) const fn pixel_tracking(&self) -> bool {
        self.pixel_tracking
    }

    /// After a resume, send the pixel-size query a resize owed while
    /// suspended.
    pub(super) fn send_owed_pixel_query(&mut self) -> io::Result<()> {
        if self.pixel_resolution.resumed() {
            self.send_pixel_query()?;
        }
        Ok(())
    }

    /// Update the cell grid the profile uses to derive pixel-to-cell
    /// relations. Call from renderer construction and resize paths (the
    /// terminal itself does not observe the cell grid; the renderer does).
    /// A change in `(columns, rows)`, including the first assignment,
    /// clears the pixel size until a fresh pixel-size reply is correlated; a
    /// same-size re-assignment keeps any pixel reply already on record. This
    /// method sends no query and does not mark older replies stale: call
    /// [`query_cell_pixel_size`](Self::query_cell_pixel_size) after it.
    pub fn profile_set_text_cell_geometry(&mut self, columns: u16, rows: u16) {
        self.profile.set_text_cell_geometry(columns, rows);
    }

    /// Ask for the text area size in pixels (`CSI 14 t`) and nothing else.
    ///
    /// Writes `ESC [ 14 t`, flushes, and returns `Ok(true)`. It turns pixel
    /// tracking on, so every later `CSI 14 t` (a resize to a new size, a
    /// resume that sends an owed query) also opens a window for its reply,
    /// and opens a 2 s window that takes the first `ESC [ 4 ; h ; w t` reply
    /// into [`profile`](Self::profile).
    ///
    /// Returns `Ok(false)` and writes nothing when a pixel query already
    /// waits for its reply (tracking then turns on and a fresh window opens
    /// for that reply) or when the terminal is suspended (nothing changes;
    /// call it again after `resume`).
    ///
    /// It sends no other query, changes no [`Capabilities`] field, applies no
    /// width method, starts no re-query cooldown and expects no cursor
    /// report. The reply reaches the profile only through
    /// [`feed_capability_input`](Self::feed_capability_input),
    /// [`scan_capability_input`](Self::scan_capability_input) or the other
    /// input scanners, such as a renderer's `filter_input`.
    ///
    /// # Errors
    ///
    /// Returns the error of the write or the flush.
    pub fn query_cell_pixel_size(&mut self) -> io::Result<bool> {
        if self.suspended.is_some() {
            return Ok(false);
        }
        self.pixel_tracking = true;
        if self.pixel_resolution.waiting() {
            self.open_pixel_probe();
            return Ok(false);
        }
        self.send_pixel_query()?;
        Ok(true)
    }

    /// Send terminal capability queries.
    ///
    /// Sends the following queries:
    /// - Kitty graphics (a direct-transmission query that stores no image)
    /// - DA1 (Primary Device Attributes)
    /// - DA2 (Secondary Device Attributes)
    /// - XTVERSION (terminal version)
    /// - Pixel resolution
    /// - Kitty keyboard protocol
    /// - XTGETTCAP `Ms` (OSC 52 clipboard support)
    /// - XTSMGRAPHICS color registers and sixel geometry
    /// - OSC 66 explicit width and scaled text, each followed by a cursor
    ///   position report
    ///
    /// Three conditions remove queries from that list:
    ///
    /// - Inside tmux ([`Capabilities::tmux`]) the Kitty graphics, DA1, DA2,
    ///   and XTSMGRAPHICS queries are not sent. tmux either drops them or
    ///   answers for itself, so no reply can describe the terminal outside
    ///   tmux. Graphics replies that arrive anyway are ignored. Upstream
    ///   parity: anomalyco/opentui 0450fadc (#1460). Upstream also turns on
    ///   focus reporting inside tmux; this crate leaves it to
    ///   [`enable_focus_reporting`](Self::enable_focus_reporting), because
    ///   focus reports reach the input of an application that never asked
    ///   for them, and an application that treats any input as a key would
    ///   react to a focus change.
    /// - When [`Capabilities::kitty`] is set (`KITTY_WINDOW_ID` is set or
    ///   `TERM` is `xterm-kitty`), outside tmux, the XTSMGRAPHICS reads are
    ///   not sent. kitty draws no sixel and logs a parse error for each read.
    ///   A kitty that only answers XTVERSION is not covered: that reply
    ///   arrives after the queries have gone out.
    /// - The OSC 66 probe is sent only on the alternate screen. It draws its
    ///   test cells at the home position, which on the primary screen holds
    ///   the user's own output. `OPENTUI_FORCE_EXPLICIT_WIDTH=false` (or `0`)
    ///   also skips it, and `true` (or `1`) sets
    ///   [`Capabilities::explicit_width`] without a reply. Upstream sends the
    ///   probe on either screen.
    ///
    /// Every one of these provokes a reply on stdin. Feed the input stream
    /// through [`feed_capability_input`](Self::feed_capability_input) so the
    /// replies are consumed instead of reaching the application or, after
    /// teardown, the shell (upstream anomalyco/opentui #1034).
    ///
    /// This also opens a bounded active probe window with a deadline of
    /// [`CAPABILITY_PROBE_DEADLINE`] over the reply kinds the sent queries
    /// can produce: `CAPABILITY_PROBE_EXPECTED` when every query goes out,
    /// fewer under the conditions above. Subsequent replies fed through
    /// [`feed_capability_input`](Self::feed_capability_input) (or
    /// [`parse_response`](Self::parse_response)) update
    /// [`profile`](Self::profile) within that window. A reply that arrives
    /// after the deadline is still consumed by the scanner (so it cannot
    /// leak) but is not attributed to the profile, because at that point it
    /// might equally be a response to a later, unrelated query.
    ///
    /// The probe window is opened only after the queries are successfully
    /// written, so a failed send cannot create a fresh attribution window.
    pub fn query_capabilities(&mut self) -> io::Result<()> {
        let explicit_width_override = std::env::var("OPENTUI_FORCE_EXPLICIT_WIDTH");
        // The OSC 66 probe writes test cells at the home position. On the
        // primary screen those cells hold the user's shell output, and a
        // terminal that implements OSC 66 would overwrite them.
        let run_osc66 =
            self.alt_screen && !matches!(explicit_width_override.as_deref(), Ok("false" | "0"));
        self.capabilities.explicit_width =
            matches!(explicit_width_override.as_deref(), Ok("true" | "1"));
        if self.capabilities.explicit_width {
            self.reset_mode_2027_if_left();
        }
        self.capabilities.scaled_text = false;
        self.startup_cursor = None;
        self.osc66_probe = if run_osc66 {
            Osc66Probe::Startup
        } else {
            Osc66Probe::StartupOnly
        };
        let target = if self.capabilities.tmux {
            ProbeTarget::Tmux
        } else if self.capabilities.kitty {
            ProbeTarget::Kitty
        } else {
            ProbeTarget::Direct
        };
        let write_result = self
            .writer
            .write_all(query_constants::CURSOR_PROBE_PREFIX.as_bytes())
            .and_then(|()| {
                let ask = self.program_status_override.is_none();
                let include_osc52 = !self.capabilities.screen;
                let include_truecolor = !self.capabilities.screen
                    && self.capabilities.color < super::ColorSupport::TrueColor;
                self.writer.write_all(
                    target
                        .queries_with_options(ask, include_osc52, include_truecolor)
                        .as_bytes(),
                )
            })
            .and_then(|()| {
                if run_osc66 {
                    self.writer
                        .write_all(query_constants::OSC66_PROBE.as_bytes())
                } else {
                    Ok(())
                }
            })
            .and_then(|()| {
                self.writer
                    .write_all(query_constants::CURSOR_PROBE_SUFFIX.as_bytes())
            });
        if let Err(error) = write_result {
            self.osc66_probe = Osc66Probe::Idle;
            return Err(error);
        }
        let deadline = Instant::now() + CAPABILITY_PROBE_DEADLINE;
        self.active_probe = Some(ActiveProbe::open(probe_expected(target), deadline));
        // Every target's queries ask for the pixel size. The startup window
        // takes that reply, so any pixel window closes, and from now on the
        // terminal keeps its pixel size current.
        self.pixel_resolution.query_sent();
        self.pixel_tracking = true;
        self.pixel_probe = None;
        self.queries.record_query();
        // Replies still owed to `request_cursor_report` arrive ahead of the
        // probe's own, and the scanner takes them out of the input too.
        let owed = self.owed_cursor_reports(Instant::now());
        self.queries
            .expect_cursor_reports(owed.saturating_add(if run_osc66 { 3 } else { 1 }), deadline);
        self.writer.flush()
    }

    /// Request the terminal's default colors, then its indexed palette.
    ///
    /// Upstream parity: PR #2262. This writes the default foreground and
    /// background queries (OSC 10 and OSC 11) at once. The indexed palette
    /// (OSC 4 for entries `0..size.min(256)`) and cursor color (OSC 12)
    /// queries go out only once the terminal has reported a default color:
    ///
    /// - When a default color has already been reported, they follow the
    ///   default-color queries in the same write.
    /// - Otherwise they wait. The first OSC 10 or OSC 11 reply passed through
    ///   [`scan_capability_input`](Self::scan_capability_input),
    ///   [`feed_capability_input`](Self::feed_capability_input), or
    ///   [`parse_response`](Self::parse_response) writes them.
    ///
    /// A terminal that reports no default color, such as the Windows 10
    /// console, gets no palette query; it is reported to cut long palette
    /// replies short and pass the rest on as typed text. `size == 0` asks only
    /// for the default colors. This never reads stdin.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_palette(&mut self, size: u16) -> io::Result<()> {
        self.request_palette_rounds(size, false)
    }

    /// Like [`request_palette`](Self::request_palette), with a DA1 (`CSI c`)
    /// sentinel after each round outside tmux, so callers can end a reply
    /// scan without a timeout (upstream PRs #1969 and #2262).
    ///
    /// The default-color round ends with DA1. When the palette waits for a
    /// default color, its later round ends with its own DA1, so a caller that
    /// wants the palette keeps scanning until the second DA1 whenever
    /// [`default_colors_reported`](Self::default_colors_reported) turned true
    /// during the first round.
    ///
    /// Returns `Ok(true)` when DA1 sentinels are appended (`!capabilities.tmux`),
    /// or `Ok(false)` inside tmux where DA1 is omitted.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_palette_with_sentinel(&mut self, size: u16) -> io::Result<bool> {
        self.request_palette_rounds(size, true)?;
        Ok(!self.capabilities.tmux)
    }

    /// Whether this terminal has answered an OSC 10 or OSC 11 default-color
    /// query, so palette queries go out at once (upstream PR #2262).
    #[must_use]
    pub const fn default_colors_reported(&self) -> bool {
        self.default_colors_reported
    }

    /// Request the gated palette and report whether it went out immediately.
    ///
    /// A zero size cancels a pending query without writing anything.
    /// See [`Self::request_palette`] for reply handling.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_palette_after_default_colors(
        &mut self,
        size: u16,
        with_sentinel: bool,
    ) -> io::Result<bool> {
        if size == 0 {
            self.pending_palette_query = None;
            return Ok(false);
        }
        self.request_palette_rounds(size, with_sentinel)?;
        Ok(self.default_colors_reported)
    }

    fn request_palette_rounds(&mut self, size: u16, with_sentinel: bool) -> io::Result<()> {
        let size = size.min(256);
        let immediate_palette = size > 0 && self.default_colors_reported;
        let io_result = self.write_palette_round_bytes(size, with_sentinel, immediate_palette);
        // A failed replacement must not release the older request.
        self.pending_palette_query = (io_result.is_ok() && !immediate_palette && size > 0)
            .then_some(PendingPaletteQuery {
                size,
                with_sentinel,
            });
        io_result
    }

    fn write_palette_round_bytes(
        &mut self,
        size: u16,
        with_sentinel: bool,
        immediate_palette: bool,
    ) -> io::Result<()> {
        self.writer
            .write_all(query_constants::DEFAULT_FOREGROUND_COLOR.as_bytes())?;
        self.writer
            .write_all(query_constants::DEFAULT_BACKGROUND_COLOR.as_bytes())?;
        if immediate_palette {
            return self.write_palette_and_cursor_queries(size, with_sentinel);
        }
        self.write_sentinel(with_sentinel)?;
        self.writer.flush()
    }

    fn write_sentinel(&mut self, with_sentinel: bool) -> io::Result<()> {
        if with_sentinel && !self.capabilities.tmux {
            self.writer
                .write_all(crate::ansi::sequences::query::DEVICE_ATTRIBUTES.as_bytes())?;
        }
        Ok(())
    }

    fn write_palette_and_cursor_queries(
        &mut self,
        size: u16,
        with_sentinel: bool,
    ) -> io::Result<()> {
        for index in 0..size.min(256) {
            write!(self.writer, "\x1b]4;{index};?\x1b\\")?;
        }
        self.writer
            .write_all(query_constants::CURSOR_COLOR.as_bytes())?;
        self.write_sentinel(with_sentinel)?;
        self.writer.flush()
    }

    /// Request the terminal colors needed to infer light or dark mode.
    ///
    /// The reply arrives on the application-owned input stream. Feeding it
    /// through [`scan_capability_input`](Self::scan_capability_input) updates
    /// [`color_scheme`](Self::color_scheme) from the OSC 11 background report.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_theme_mode(&mut self) -> io::Result<()> {
        self.writer
            .write_all(query_constants::DEFAULT_FOREGROUND_COLOR.as_bytes())?;
        self.writer
            .write_all(query_constants::DEFAULT_BACKGROUND_COLOR.as_bytes())?;
        self.writer.flush()
    }

    /// Request the terminal colors needed to infer light or dark mode, appending
    /// a trailing DA1 (`CSI c`) sentinel outside tmux so callers can stop
    /// waiting as soon as DA1 returns (upstream PR #1969).
    ///
    /// Returns `Ok(true)` when the DA1 sentinel was appended (`!capabilities.tmux`),
    /// or `Ok(false)` inside tmux where DA1 is omitted.
    ///
    /// # Errors
    ///
    /// Returns the first terminal write or flush error.
    pub fn request_theme_mode_with_sentinel(&mut self) -> io::Result<bool> {
        self.writer
            .write_all(query_constants::DEFAULT_FOREGROUND_COLOR.as_bytes())?;
        self.writer
            .write_all(query_constants::DEFAULT_BACKGROUND_COLOR.as_bytes())?;
        let sentinel = !self.capabilities.tmux;
        if sentinel {
            self.writer
                .write_all(crate::ansi::sequences::query::DEVICE_ATTRIBUTES.as_bytes())?;
        }
        self.writer.flush()?;
        Ok(sentinel)
    }

    /// Send the capability queries again, unless the cooldown blocks it.
    ///
    /// Returns whether the queries were sent. Upstream parity: PR #1228 — a
    /// terminal that answers a query by emitting the notification that
    /// prompted it must not be able to drive a query loop.
    pub fn request_capability_requery(&mut self) -> io::Result<bool> {
        if !self.queries.may_query() {
            return Ok(false);
        }
        self.query_capabilities()?;
        Ok(true)
    }

    /// Take terminal replies out of an input chunk and return both parts.
    ///
    /// The returned bytes are what the application should see. Recognized
    /// replies update [`capabilities`](Self::capabilities) and are dropped,
    /// however late they arrive: a terminal that answers OSC 11 a second
    /// after the query is still honored (upstream PR #1213).
    #[must_use]
    pub fn scan_capability_input(&mut self, bytes: &[u8]) -> ScannedInput {
        let scanned = self.queries.feed(bytes);
        self.apply_responses(&scanned.responses);
        scanned
    }

    /// Take terminal replies out of one input chunk and return application input.
    ///
    /// Use [`scan_capability_input`](Self::scan_capability_input) instead when
    /// the application also needs the typed replies for palette or theme state.
    pub fn feed_capability_input(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.scan_capability_input(bytes).passthrough
    }

    /// Apply parsed responses and record whether a repaint is owed.
    ///
    /// Every entry point that consumes responses goes through here, so
    /// [`take_capabilities_changed`](Self::take_capabilities_changed) reports
    /// the same changes no matter which one the caller drives. The bounded
    /// [`profile`](Self::profile) is also updated here from any reply that
    /// correlates against the active probe window.
    pub(super) fn apply_responses(&mut self, responses: &[TerminalResponse]) {
        self.apply_responses_impl(responses, Instant::now());
    }

    /// Shared body for production and deterministic tests. Takes `now` so
    /// tests can land replies before or after a chosen deadline without
    /// racing the wall clock. Production callers go through
    /// [`apply_responses`](Self::apply_responses), which always uses
    /// `Instant::now`.
    ///
    /// If the active probe window has expired by `now`, it is cleared before
    /// correlation so subsequent reads on the same `Terminal` do not keep a
    /// stale window around. Late replies are still consumed by the underlying
    /// scanner (the caller already scanned them off the input), so they
    /// cannot leak to the application — they simply do not confirm a profile
    /// field.
    pub(super) fn apply_responses_impl(&mut self, responses: &[TerminalResponse], now: Instant) {
        if responses.is_empty() {
            return;
        }
        if self
            .pixel_probe
            .as_ref()
            .is_some_and(|probe| !probe.is_open(now))
        {
            self.pixel_probe = None;
        }
        let before = self.capabilities.clone();
        for response in responses {
            // The pixel-size reading decides first whether a reply is stale:
            // it answers a query written before a resize. A stale reply never
            // reaches the profile; the reading asks again, and that query
            // opens its own window while tracking is on.
            let stale = matches!(
                response,
                TerminalResponse::PixelSize { width, height }
                    if self.pixel_resolution.reply(*width, *height)
            );
            if stale {
                if let Err(error) = self.send_pixel_query() {
                    tracing::warn!(%error, "pixel-size query failed");
                }
            } else {
                self.correlate_with_profile(response, now);
            }
            self.apply_osc66_response(response);
            self.apply_text_area_size_response(response, now);
            self.apply_default_color_palette_gate(response);
            self.update_capabilities_from_response(response);
        }
        // Drop the windows once they have expired, so a later reply stream
        // cannot attribute itself to a window the caller thought was closed.
        if self
            .active_probe
            .as_ref()
            .is_some_and(|probe| !probe.is_open(now))
        {
            self.active_probe = None;
        }
        if self
            .pixel_probe
            .as_ref()
            .is_some_and(|probe| !probe.is_open(now))
        {
            self.pixel_probe = None;
        }
        // `Capabilities::color_scheme` mirrors `self.color_scheme`, so a
        // theme flip already shows up in this comparison; no separate
        // `color_scheme` check is needed.
        self.capabilities_changed |= self.capabilities != before;
    }

    /// Give one reply to the profile: a pixel-size reply to the pixel window
    /// when one is open, every other reply (and a pixel-size reply with no
    /// pixel window) to the startup window.
    pub(super) fn correlate_with_profile(&mut self, response: &TerminalResponse, now: Instant) {
        let pixel = matches!(response, TerminalResponse::PixelSize { .. });
        let probe = match self.pixel_probe.as_mut() {
            Some(probe) if pixel && probe.is_open(now) => Some(probe),
            _ => self.active_probe.as_mut(),
        };
        if let Some(probe) = probe {
            self.profile.apply_correlated(response, probe, now);
        }
    }

    pub(super) fn apply_default_color_palette_gate(&mut self, response: &TerminalResponse) {
        // Device attributes cannot identify which request they answer. Only
        // a default-color reply can release the pending palette query.
        if matches!(response, TerminalResponse::Color { index: 10 | 11, .. }) {
            self.default_colors_reported = true;
            if let Some(pending) = self.pending_palette_query.take()
                && let Err(error) =
                    self.write_palette_and_cursor_queries(pending.size, pending.with_sentinel)
            {
                tracing::warn!(%error, "deferred palette query failed");
            }
        }
    }

    pub(super) fn apply_text_area_size_response(
        &mut self,
        response: &TerminalResponse,
        now: Instant,
    ) {
        let TerminalResponse::TextAreaSize { width, height } = response else {
            return;
        };
        let reports = &mut self.size_reports;
        if reports.deadline.is_some_and(|deadline| now >= deadline) {
            reports.pending = 0;
        }
        if reports.pending > 0 {
            reports.pending -= 1;
            if reports.pending == 0 {
                reports.size = Some((u32::from(*width), u32::from(*height)));
            }
        }
    }

    pub(super) fn apply_osc66_response(&mut self, response: &TerminalResponse) {
        let TerminalResponse::CursorPosition { row, column } = response else {
            return;
        };
        let position = (
            u32::from(*column).saturating_sub(1),
            u32::from(*row).saturating_sub(1),
        );
        // Replies to `request_cursor_report` come first. It sends nothing
        // while probe replies are owed, so a request still owed went out
        // before any probe now running, and a terminal answers in order.
        let reports = &mut self.cursor_reports;
        if reports.pending > 0 {
            reports.pending -= 1;
            self.cursor.set_position(position.0, position.1);
            if reports.pending == 0 {
                reports.position = Some(position);
            }
            return;
        }
        match self.osc66_probe {
            Osc66Probe::Idle => {}
            Osc66Probe::Startup => {
                self.cursor.set_position(position.0, position.1);
                self.startup_cursor = Some(position);
                self.osc66_probe = Osc66Probe::ExplicitWidth;
            }
            Osc66Probe::StartupOnly => {
                self.cursor.set_position(position.0, position.1);
                self.startup_cursor = Some(position);
                self.osc66_probe = Osc66Probe::Idle;
            }
            Osc66Probe::ExplicitWidth => {
                if (*row, *column) == (1, 2) {
                    self.capabilities.explicit_width = true;
                    self.reset_mode_2027_if_left();
                }
                self.osc66_probe = Osc66Probe::ScaledText;
            }
            Osc66Probe::ScaledText => {
                if (*row, *column) == (1, 3) {
                    self.capabilities.explicit_width = true;
                    self.capabilities.scaled_text = true;
                    self.reset_mode_2027_if_left();
                }
                self.osc66_probe = Osc66Probe::Idle;
            }
        }
    }

    /// Whether anything that affects how a frame should be drawn has changed
    /// since this was last asked, clearing the flag.
    ///
    /// Two things set it:
    ///
    /// - A probe reply that changed [`capabilities`](Self::capabilities).
    ///   Upstream PR #877: capability replies arrive after the first frame is
    ///   already on screen, so cells drawn before the answer are missing
    ///   features such as hyperlinks and are not redrawn until they change.
    /// - A `CSI ? 997` notice that changed [`color_scheme`](Self::color_scheme).
    ///   `Capabilities::color_scheme` mirrors it, so every light/dark flip
    ///   changes `capabilities` too, not only the first notice — a theme
    ///   switch restyles cells the frame diff considers unchanged, so every
    ///   flip owes a repaint. That is the whole point of subscribing to mode
    ///   2031.
    ///
    /// A caller that draws frames should force a full repaint when this
    /// returns true. Each change is reported once.
    pub fn take_capabilities_changed(&mut self) -> bool {
        std::mem::take(&mut self.capabilities_changed)
    }

    /// Hand back input bytes held mid-sequence.
    ///
    /// Call this when a read times out, so a lone `ESC` keypress is not held
    /// waiting for a terminator that will never arrive.
    pub fn take_pending_input(&mut self) -> Vec<u8> {
        self.queries.take_pending()
    }

    /// Parse a terminal response and update capabilities.
    ///
    /// Returns the parsed response if recognized. Like
    /// [`feed_capability_input`](Self::feed_capability_input), this records a
    /// repaint for [`take_capabilities_changed`](Self::take_capabilities_changed)
    /// when the response changes capabilities or the colour scheme.
    pub fn parse_response(&mut self, response: &[u8]) -> Option<TerminalResponse> {
        let parsed = TerminalResponse::parse(response)?;
        self.apply_responses(std::slice::from_ref(&parsed));
        Some(parsed)
    }
}

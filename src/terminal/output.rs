use super::{
    CAPABILITY_PROBE_DEADLINE, CURSOR_REPORT_EXIT_WAIT, ColorScheme, CursorState, Instant,
    KITTY_KEYBOARD_POP, MODIFY_OTHER_KEYS_OFF, MODIFY_OTHER_KEYS_ON, Osc52Support, Osc66Probe,
    Terminal, TerminalResponse, Write, color_scheme_from_background, io, raw, sequences,
    stdin_is_non_canonical,
};

/// Terminal mouse tracking level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MouseTrackingLevel {
    /// Mouse tracking is disabled.
    #[default]
    Off,
    /// Report button presses, releases, and wheel events (DECSET 1000 + SGR 1006).
    ///
    /// Leaves motion reporting (DECSET 1002 and 1003) disabled so the terminal
    /// keeps native drag selection.
    ClicksOnly,
    /// Report all mouse events including pointer motion (DECSET 1003 + SGR 1006).
    AllEvents,
}

impl MouseTrackingLevel {
    /// ANSI sequence that enables this tracking level, or `None` for [`Self::Off`].
    #[must_use]
    pub const fn enable_sequence(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::ClicksOnly => Some(sequences::MOUSE_CLICKS_ON),
            Self::AllEvents => Some(sequences::MOUSE_ON),
        }
    }

    /// ANSI sequence that disables this tracking level, or `None` for [`Self::Off`].
    #[must_use]
    pub const fn disable_sequence(self) -> Option<&'static str> {
        match self {
            Self::Off => None,
            Self::ClicksOnly => Some(sequences::MOUSE_CLICKS_OFF),
            Self::AllEvents => Some(sequences::MOUSE_OFF),
        }
    }

    /// Whether mouse tracking is active at this level.
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    #[cfg(unix)]
    pub(super) const fn to_u8(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::ClicksOnly => 1,
            Self::AllEvents => 2,
        }
    }

    #[cfg(unix)]
    pub(super) const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::ClicksOnly,
            2 => Self::AllEvents,
            _ => Self::Off,
        }
    }
}

const XTVERSION_OSC52_TERMINALS: &[&str] = &[
    "iterm",
    "kitty",
    "alacritty",
    "wezterm",
    "contour",
    "foot",
    "rio",
    "ghostty",
    "tmux",
    "screen",
];
const XTVERSION_PROGRESS_OSC94_TERMINALS: &[&str] = &["ghostty", "genterm"];
const XTVERSION_KITTY_FAMILY_TERMINALS: &[&str] = &["kitty", "genterm"];
const XTVERSION_SYNC_HYPERLINK_TERMINALS: &[&str] = &["foot", "alacritty", "wezterm", "ghostty"];

fn matches_any_terminal(name_lower: &str, names: &[&str]) -> bool {
    names.iter().any(|known| name_lower.contains(known))
}

impl<W: Write> Terminal<W> {
    /// Update capabilities based on a parsed response.
    ///
    /// Inside tmux, the graphics replies (DA1, the Kitty graphics query
    /// reply, XTSMGRAPHICS) are ignored, and an XTVERSION name of kitty or
    /// GenTerm does not turn on kitty graphics. tmux answers DA1 and
    /// XTSMGRAPHICS for itself, and a passthrough reply carries no pane
    /// identity, so none of them describes the terminal outside tmux.
    /// Upstream parity: anomalyco/opentui 0450fadc (#1460).
    pub(super) fn update_capabilities_from_response(&mut self, response: &TerminalResponse) {
        let in_tmux = self.capabilities.tmux;
        match response {
            TerminalResponse::DeviceAttributes {
                primary: true,
                params,
            } => self.apply_primary_device_attributes(params, in_tmux),
            TerminalResponse::XtVersion { name, version } => {
                self.apply_xtversion_response(name, version, in_tmux);
            }
            TerminalResponse::PixelSize { width, height } => {
                if *width > 0 && *height > 0 {
                    self.capabilities.sgr_pixels = true;
                }
            }
            TerminalResponse::Osc52Support => {
                self.osc52_support = Osc52Support::Supported;
                self.capabilities.osc52 = true;
            }
            TerminalResponse::TrueColorSupport => {
                self.capabilities.apply_truecolor_reply();
            }
            TerminalResponse::ProgramStatusSupport => self.apply_program_status_support(),
            TerminalResponse::KittyKeyboard { flags } => {
                self.apply_kitty_keyboard_response(*flags);
            }
            TerminalResponse::Decrpm { mode, value } => {
                self.apply_decrpm_response(*mode, *value);
            }
            TerminalResponse::KittyGraphics { supported: true } => {
                self.capabilities.apply_kitty_graphics_reply();
            }
            TerminalResponse::GraphicsAttributes { .. } if !in_tmux => {
                self.apply_graphics_attributes_response(response);
            }
            TerminalResponse::ColorSchemeChange { dark } => {
                self.apply_color_scheme_change(*dark);
            }
            TerminalResponse::Color {
                index: 11,
                red,
                green,
                blue,
            } => self.apply_color_scheme(color_scheme_from_background(*red, *green, *blue)),
            _ => {}
        }
    }

    fn apply_primary_device_attributes(&mut self, params: &[u32], in_tmux: bool) {
        // DA1 param 4 indicates sixel support
        if params.contains(&4) && !in_tmux {
            self.capabilities.sixel = true;
        }
    }

    fn apply_xtversion_response(&mut self, name: &str, version: &str, in_tmux: bool) {
        self.capabilities.apply_xtversion_capabilities_with_version(
            name,
            version,
            !self.decrpm_2027_resolved,
        );
        let name_lower = name.to_lowercase();
        if matches_any_terminal(&name_lower, XTVERSION_OSC52_TERMINALS) {
            self.capabilities.osc52 = true;
        }
        // Ghostty 1.2 and GenTerm read OSC 9;4 progress. tmux answers
        // XTVERSION for itself, so its reply never names either.
        if !in_tmux && matches_any_terminal(&name_lower, XTVERSION_PROGRESS_OSC94_TERMINALS) {
            self.capabilities.progress_osc94 = true;
        }
        self.apply_xtversion_terminal_features(&name_lower);
        if let Some(forced) = super::capabilities::forced_hyperlinks() {
            self.capabilities.hyperlinks = forced;
        }
        self.reset_mode_2027_if_left();
    }

    fn apply_xtversion_terminal_features(&mut self, name_lower: &str) {
        let allow_sync = self.allows_xtversion_sync_output();
        // GenTerm replies `GenTerm <version>` and draws kitty graphics.
        if matches_any_terminal(name_lower, XTVERSION_KITTY_FAMILY_TERMINALS) {
            self.capabilities.kitty_keyboard = true;
            self.capabilities.apply_kitty_graphics_reply();
            self.enable_xtversion_sync_and_hyperlinks(allow_sync);
        } else if matches_any_terminal(name_lower, XTVERSION_SYNC_HYPERLINK_TERMINALS) {
            self.enable_xtversion_sync_and_hyperlinks(allow_sync);
        }
    }

    const fn allows_xtversion_sync_output(&self) -> bool {
        !(self.capabilities.sync_output_denied
            || self.capabilities.tmux
            || self.capabilities.screen
            || self.capabilities.zellij)
    }

    fn enable_xtversion_sync_and_hyperlinks(&mut self, allow_sync: bool) {
        if allow_sync {
            self.capabilities.sync_output = true;
        }
        self.capabilities.hyperlinks = true;
    }

    fn apply_program_status_support(&mut self) {
        if self.program_status_override != Some(false) && !self.capabilities.program_status {
            self.capabilities.program_status = true;
            // Reports sent before the reply went out as OSC 9;4 or a
            // notification; send each record again as OSC 7501.
            self.status.resend_all(Instant::now());
        }
    }

    fn apply_kitty_keyboard_response(&mut self, flags: u32) {
        self.capabilities.kitty_keyboard = true;
        if self.kitty_keyboard_query_pending {
            self.kitty_keyboard_query_pending = false;
            // Disambiguate (bit 0 = 1) or report-all-keys-as-escapes (bit 3 = 8)
            // confirms the current push so Escape needs no timeout (GH #66).
            self.kitty_keyboard_confirmed = (flags & 0b1001) != 0;
        }
    }

    fn apply_decrpm_response(&mut self, mode: u16, value: u8) {
        if mode == 2027 && value <= 4 {
            self.decrpm_2027_resolved = true;
            self.initial_mode_2027.get_or_insert(value);
        }
        self.capabilities.apply_decrpm(mode, value);
        if mode == 2027 {
            self.reset_mode_2027_if_left();
        }
    }

    fn apply_graphics_attributes_response(&mut self, response: &TerminalResponse) {
        // A zero limit is not a limit; recording it would tell a
        // caller the terminal accepts no image at all. Sixel support
        // itself still comes from DA1 parameter 4, which is the
        // signal that says the terminal can draw one.
        if let Some(geometry) = response
            .sixel_max_geometry()
            .filter(|&(width, height)| width > 0 && height > 0)
        {
            self.capabilities.sixel_max_geometry = Some(geometry);
        }
        if let Some(registers) = response
            .sixel_color_registers()
            .filter(|&registers| registers > 0)
        {
            self.capabilities.sixel_color_registers = Some(registers);
        }
    }

    fn apply_color_scheme_change(&mut self, dark: bool) {
        // Answering at all proves mode 2031 is implemented; only the
        // terminals that support it ever send this (upstream #513).
        self.capabilities.color_scheme_updates = true;
        let scheme = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        self.apply_color_scheme(scheme);
    }

    fn apply_color_scheme(&mut self, scheme: ColorScheme) {
        self.color_scheme = scheme;
        self.capabilities.color_scheme = scheme;
    }

    /// Apply a raw capability response to update detection hints.
    pub fn apply_capability_response(&mut self, response: &str) {
        self.capabilities.apply_query_response(response);
    }

    /// Get cursor state.
    #[must_use]
    pub fn cursor(&self) -> &CursorState {
        &self.cursor
    }

    /// Where the cursor was when the capability probe ran, as a zero-based
    /// `(column, row)`, once the terminal's reply has been read.
    ///
    /// The probe asks for the cursor position before it moves the cursor, so
    /// this is where the application left it. Unlike
    /// [`cursor`](Self::cursor), later cursor moves do not change it. `None`
    /// before the reply is read and when no probe was sent.
    #[must_use]
    pub fn startup_cursor_position(&self) -> Option<(u32, u32)> {
        self.startup_cursor
    }

    /// Ask the terminal where the cursor is now (`CSI 6n`), and return
    /// whether the request went out.
    ///
    /// The reply arrives on the application's input and is taken out of it,
    /// like the probe's replies, by
    /// [`feed_capability_input`](Self::feed_capability_input);
    /// [`cursor_report`](Self::cursor_report) then holds it. Nothing is sent
    /// unless the terminal answered the startup probe's cursor report and
    /// every probe reply has been read: that answer shows that the terminal
    /// answers `CSI 6n` and that the application passes its input through
    /// the filter, and a request sent while probe replies are still due would
    /// have its reply taken for one of theirs.
    ///
    /// A capability probe sent while replies to these requests are still owed
    /// does not take them for its own: they arrive first, and are counted
    /// first. [`cleanup`](Self::cleanup) waits briefly for a reply still owed.
    pub(crate) fn request_cursor_report(&mut self) -> io::Result<bool> {
        if self.startup_cursor.is_none() || self.osc66_probe != Osc66Probe::Idle {
            return Ok(false);
        }
        self.writer
            .write_all(sequences::query::CURSOR_POSITION.as_bytes())?;
        let now = Instant::now();
        let owed = self.owed_cursor_reports(now);
        let reports = &mut self.cursor_reports;
        reports.pending = owed.saturating_add(1);
        reports.position = None;
        reports.sent = Some(now);
        let deadline = now + CAPABILITY_PROBE_DEADLINE;
        reports.deadline = Some(deadline);
        // The scanner takes as many reports as are owed, so set the total.
        self.queries
            .expect_cursor_reports(reports.pending, deadline);
        self.writer.flush()?;
        Ok(true)
    }

    /// Zero-based `(column, row)` from the reply to the last
    /// [`request_cursor_report`](Self::request_cursor_report), once the
    /// replies to every request have been read.
    pub(crate) fn cursor_report(&self) -> Option<(u32, u32)> {
        self.cursor_reports.position
    }

    /// Ask the terminal for its live text-area size in character cells (`CSI 18 t`),
    /// returning whether the query went out.
    ///
    /// Used by split-footer narrowing resizes to detect
    /// when a multiplexer (such as tmux) has already transitioned to a newer grid
    /// size while delaying `TIOCSWINSZ`.
    pub(crate) fn request_text_area_size(&mut self) -> io::Result<bool> {
        if self.startup_cursor.is_none() {
            return Ok(false);
        }
        self.writer.write_all(sequences::REQUEST_SIZE.as_bytes())?;
        let now = Instant::now();
        let reports = &mut self.size_reports;
        if reports.deadline.is_some_and(|deadline| now >= deadline) {
            reports.pending = 0;
        }
        reports.pending = reports.pending.saturating_add(1);
        reports.size = None;
        reports.deadline = Some(now + CAPABILITY_PROBE_DEADLINE);
        self.writer.flush()?;
        Ok(true)
    }

    /// Live `(width, height)` in character cells from the reply to the last
    /// [`request_text_area_size`](Self::request_text_area_size), once every owed
    /// reply has arrived.
    pub(crate) fn text_area_size_report(&self) -> Option<(u32, u32)> {
        self.size_reports.size
    }

    /// Replies to [`request_cursor_report`](Self::request_cursor_report) still
    /// owed at `now`. A reply that never came is not waited for again.
    pub(super) fn owed_cursor_reports(&mut self, now: Instant) -> u8 {
        let reports = &mut self.cursor_reports;
        if reports.deadline.is_some_and(|deadline| now >= deadline) {
            reports.pending = 0;
        }
        reports.pending
    }

    /// Let the reply to a cursor report requested just before exit arrive
    /// while echo is still off, waiting at most until
    /// [`CURSOR_REPORT_EXIT_WAIT`] after the request.
    ///
    /// The line discipline echoes a reply that arrives after cooked mode
    /// returns, and the shell shows it as `^[[16;1R`. A reply that arrives
    /// before is discarded with the rest of the unread input. Nothing is read
    /// here, so the wait also ends at once when other input is already
    /// waiting.
    pub(super) fn await_owed_cursor_report(&self) {
        let reports = &self.cursor_reports;
        let Some(sent) = reports.sent else {
            return;
        };
        if !self.custom_writer && reports.pending > 0 && stdin_is_non_canonical() {
            raw::wait_for_stdin_input(sent + CURSOR_REPORT_EXIT_WAIT);
        }
    }

    /// Record that frames set a scroll region around some of their writes, so
    /// the suspend and terminate handlers reset it.
    pub(crate) fn set_scroll_region_in_use(&mut self, in_use: bool) {
        self.scroll_region = in_use;
        self.publish_suspend_state();
    }

    /// Enter alternate screen buffer.
    pub fn enter_alt_screen(&mut self) -> io::Result<()> {
        if !self.alt_screen {
            self.writer.write_all(sequences::ALT_SCREEN_ON.as_bytes())?;
            self.alt_screen = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Whether the alternate screen buffer is in use.
    pub(crate) fn is_alt_screen(&self) -> bool {
        self.alt_screen
    }

    /// Leave alternate screen buffer.
    pub fn leave_alt_screen(&mut self) -> io::Result<()> {
        if self.alt_screen {
            self.writer
                .write_all(sequences::ALT_SCREEN_OFF.as_bytes())?;
            self.alt_screen = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// The modes this terminal has asked for, as a starting point for
    /// [`DeliveredModes`](super::DeliveredModes) tracking.
    pub(crate) const fn mode_snapshot(&self) -> super::DeliveredModes {
        let mouse = self.cursor_reports.mouse_tracking;
        super::DeliveredModes {
            alt_screen: self.alt_screen,
            kitty_keyboard: self.kitty_keyboard,
            mouse_buttons: matches!(mouse, MouseTrackingLevel::ClicksOnly),
            mouse_any_motion: matches!(mouse, MouseTrackingLevel::AllEvents),
            focus_reporting: self.focus_reporting,
            color_scheme_updates: self.color_scheme_updates,
            modify_other_keys: self.modify_other_keys,
            unicode_grapheme: self.unicode_grapheme_mode,
            unicode_grapheme_touched: self.unicode_grapheme_mode_touched,
        }
    }

    /// Set this terminal's mode flags to the modes the terminal received,
    /// after a late close dropped queued output (upstream PR #2261).
    ///
    /// Cleanup then resets every mode the terminal received, including one
    /// whose reset was dropped, and resets nothing that only dropped output
    /// asked for.
    pub(crate) fn reconcile_dropped_output(&mut self, modes: super::DeliveredModes) {
        self.alt_screen = modes.alt_screen;
        self.kitty_keyboard = modes.kitty_keyboard;
        if modes.kitty_keyboard == 0 {
            self.kitty_keyboard_query_pending = false;
            self.kitty_keyboard_confirmed = false;
        }
        let mouse = modes.mouse_tracking();
        self.cursor_reports.mouse_tracking = mouse;
        self.mouse_enabled = mouse.is_enabled();
        self.focus_reporting = modes.focus_reporting;
        self.color_scheme_updates = modes.color_scheme_updates;
        self.modify_other_keys = modes.modify_other_keys;
        self.unicode_grapheme_mode = modes.unicode_grapheme;
        self.unicode_grapheme_mode_touched = modes.unicode_grapheme_touched;
        self.publish_mouse_tracking_state();
    }

    /// Enable mouse tracking for all events (clicks, wheel, and motion).
    pub fn enable_mouse(&mut self) -> io::Result<()> {
        self.set_mouse_tracking(MouseTrackingLevel::AllEvents)
    }

    /// Enable click-only mouse tracking (DECSET 1000 + SGR 1006).
    ///
    /// Reports button presses, releases, and wheel events without enabling
    /// motion reporting (DECSET 1002 or 1003), preserving native terminal drag
    /// selection.
    pub fn enable_mouse_clicks_only(&mut self) -> io::Result<()> {
        self.set_mouse_tracking(MouseTrackingLevel::ClicksOnly)
    }

    /// Disable mouse tracking.
    pub fn disable_mouse(&mut self) -> io::Result<()> {
        self.set_mouse_tracking(MouseTrackingLevel::Off)
    }

    /// Set the active mouse tracking level.
    ///
    /// Writing the active level again is a no-op. Switching between active
    /// levels disables the previous mode before enabling the new one so no
    /// stale DECSET mouse mode remains active.
    pub fn set_mouse_tracking(&mut self, level: MouseTrackingLevel) -> io::Result<()> {
        let current = self.cursor_reports.mouse_tracking;
        if current == level {
            return Ok(());
        }
        let (applied, write_result) = match current.disable_sequence() {
            Some(disable) => match self.writer.write_all(disable.as_bytes()) {
                Ok(()) => (MouseTrackingLevel::Off, Ok(())),
                Err(err) => (current, Err(err)),
            },
            None => (current, Ok(())),
        };
        let (applied, write_result) = match (write_result, level.enable_sequence()) {
            (Ok(()), Some(enable)) => match self.writer.write_all(enable.as_bytes()) {
                Ok(()) => (level, Ok(())),
                Err(err) => (applied, Err(err)),
            },
            (res, _) => (applied, res),
        };
        if applied != current {
            self.cursor_reports.mouse_tracking = applied;
            self.mouse_enabled = applied.is_enabled();
            self.publish_mouse_tracking_state();
        }
        write_result
    }

    /// Current mouse tracking level.
    #[must_use]
    pub const fn mouse_tracking(&self) -> MouseTrackingLevel {
        self.cursor_reports.mouse_tracking
    }

    /// Whether mouse tracking is currently enabled at any level.
    #[must_use]
    pub const fn mouse_enabled(&self) -> bool {
        self.cursor_reports.mouse_tracking.is_enabled()
    }

    fn publish_mouse_tracking_state(&self) {
        #[cfg(unix)]
        {
            let level = self.cursor_reports.mouse_tracking;
            if self.restore_armed {
                super::suspend::publish_mouse_tracking(level);
            } else {
                super::suspend::record_unarmed_mouse_tracking(level);
            }
        }
        self.publish_suspend_state();
    }

    /// Enable focus reporting (DECSET 1004).
    ///
    /// Upstream evidence: anomalyco/opentui #402. The input parser already
    /// decodes `ESC [ I` and `ESC [ O` into [`Event::FocusGained`] and
    /// [`Event::FocusLost`](crate::input::Event::FocusLost), but no terminal
    /// sends them until this mode is set. Pair every call with
    /// [`disable_focus_reporting`](Self::disable_focus_reporting), which
    /// [`cleanup`](Self::cleanup) does on the way out.
    ///
    /// [`Event::FocusGained`]: crate::input::Event::FocusGained
    pub fn enable_focus_reporting(&mut self) -> io::Result<()> {
        if !self.focus_reporting {
            self.writer.write_all(sequences::FOCUS_ON.as_bytes())?;
            self.focus_reporting = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Disable focus reporting (DECRST 1004).
    pub fn disable_focus_reporting(&mut self) -> io::Result<()> {
        if self.focus_reporting {
            self.writer.write_all(sequences::FOCUS_OFF.as_bytes())?;
            self.focus_reporting = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Whether focus reporting is currently enabled.
    #[must_use]
    pub const fn focus_reporting_enabled(&self) -> bool {
        self.focus_reporting
    }

    /// Subscribe to color-scheme change notifications (DECSET 2031).
    ///
    /// Upstream evidence: anomalyco/opentui #513. While the mode is set the
    /// terminal sends `CSI ? 997 ; Ps n` whenever the user switches between a
    /// light and a dark theme. Feed the input stream through
    /// [`feed_capability_input`](Self::feed_capability_input) to consume those
    /// notices; each one updates [`color_scheme`](Self::color_scheme) and sets
    /// [`Capabilities::color_scheme_updates`](crate::terminal::Capabilities::color_scheme_updates).
    ///
    /// Terminals that do not implement the mode ignore the sequence and never
    /// answer, which is why the capability flag is set from a reply rather than
    /// from having sent the subscription.
    pub fn enable_color_scheme_updates(&mut self) -> io::Result<()> {
        if !self.color_scheme_updates {
            self.writer
                .write_all(sequences::COLOR_SCHEME_UPDATES_ON.as_bytes())?;
            self.color_scheme_updates = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Unsubscribe from color-scheme change notifications (DECRST 2031).
    pub fn disable_color_scheme_updates(&mut self) -> io::Result<()> {
        if self.color_scheme_updates {
            self.writer
                .write_all(sequences::COLOR_SCHEME_UPDATES_OFF.as_bytes())?;
            self.color_scheme_updates = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Whether the color-scheme subscription is currently active.
    #[must_use]
    pub const fn color_scheme_updates_enabled(&self) -> bool {
        self.color_scheme_updates
    }

    /// The light or dark scheme the terminal last reported.
    ///
    /// [`ColorScheme::Unknown`] until a `CSI ? 997 ; Ps n` notice or an OSC 11
    /// background-color report arrives. A late report counts: the reply is
    /// honored whenever it turns up, so this is worth re-reading rather than
    /// sampling once at startup.
    #[must_use]
    pub const fn color_scheme(&self) -> ColorScheme {
        self.color_scheme
    }

    /// Raise `modifyOtherKeys` to level 2.
    ///
    /// Level 2 reports modified ordinary keys as CSI sequences, which is the
    /// only way to tell `ctrl+g` from `ctrl+shift+g` where the kitty keyboard
    /// protocol is unavailable — notably under tmux (upstream #1184 / PR
    /// #1220). Level 1, which upstream requested before that fix, collapses
    /// the two.
    pub fn enable_modify_other_keys(&mut self) -> io::Result<()> {
        if !self.modify_other_keys {
            self.writer.write_all(MODIFY_OTHER_KEYS_ON.as_bytes())?;
            self.modify_other_keys = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Return `modifyOtherKeys` to the terminal's default level.
    pub fn disable_modify_other_keys(&mut self) -> io::Result<()> {
        if self.modify_other_keys {
            self.writer.write_all(MODIFY_OTHER_KEYS_OFF.as_bytes())?;
            self.modify_other_keys = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Whether `modifyOtherKeys` level 2 is currently requested.
    #[must_use]
    pub const fn modify_other_keys_enabled(&self) -> bool {
        self.modify_other_keys
    }

    /// Push the Kitty keyboard protocol with `flags` (`CSI > flags u`).
    ///
    /// Upstream `enableKittyKeyboard` (`renderer.ts:3186-3204` at `891bb88`).
    /// The flags are the protocol's progressive enhancement bits, as
    /// [`KittyKeyboardOptions::flags`](crate::retained::KittyKeyboardOptions::flags)
    /// computes them. The push is written once: the same flags again write
    /// nothing, other flags pop the earlier push first, and 0 is
    /// [`disable_kitty_keyboard`](Self::disable_kitty_keyboard).
    /// [`cleanup`](Self::cleanup), a and the panic and terminate
    /// restore paths pop it; a resume pushes it again.
    pub fn enable_kitty_keyboard(&mut self, flags: u32) -> io::Result<()> {
        if flags == 0 {
            return self.disable_kitty_keyboard();
        }
        if self.kitty_keyboard != flags {
            self.disable_kitty_keyboard()?;
            self.writer.write_all(
                format!("\x1b[>{flags}u{}", sequences::query::KITTY_KEYBOARD).as_bytes(),
            )?;
            self.kitty_keyboard = flags;
            self.kitty_keyboard_query_pending = true;
            self.kitty_keyboard_confirmed = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Pop the Kitty keyboard protocol (`CSI < u`) if
    /// [`enable_kitty_keyboard`](Self::enable_kitty_keyboard) pushed it.
    pub fn disable_kitty_keyboard(&mut self) -> io::Result<()> {
        if self.kitty_keyboard != 0 {
            self.writer.write_all(KITTY_KEYBOARD_POP.as_bytes())?;
            self.kitty_keyboard = 0;
            self.kitty_keyboard_query_pending = false;
            self.kitty_keyboard_confirmed = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// The Kitty keyboard flags currently pushed, or 0 when none are.
    #[must_use]
    pub const fn kitty_keyboard_flags(&self) -> u32 {
        self.kitty_keyboard
    }

    /// Whether the current Kitty keyboard push was confirmed by a `CSI ? flags u`
    /// reply carrying disambiguate (1) or report-all-keys-as-escapes (8) (GH #66).
    #[must_use]
    pub const fn kitty_keyboard_confirmed(&self) -> bool {
        self.kitty_keyboard_confirmed
    }

    /// Enable Unicode grapheme cluster width mode (`CSI ? 2027 h`, upstream PR #1986).
    ///
    /// Writes the sequence only when mode 2027 is not already active on this terminal.
    pub fn enable_unicode_grapheme_mode(&mut self) -> io::Result<()> {
        if !self.unicode_grapheme_mode {
            self.writer
                .write_all(sequences::UNICODE_GRAPHEME_ON.as_bytes())?;
            self.unicode_grapheme_mode = true;
            self.unicode_grapheme_mode_touched = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Disable Unicode grapheme cluster width mode (`CSI ? 2027 l`, upstream PR #1986).
    ///
    /// Writes the sequence only when mode 2027 is currently active on this terminal.
    pub fn disable_unicode_grapheme_mode(&mut self) -> io::Result<()> {
        if self.unicode_grapheme_mode {
            self.writer
                .write_all(sequences::UNICODE_GRAPHEME_OFF.as_bytes())?;
            self.unicode_grapheme_mode = false;
            self.unicode_grapheme_mode_touched = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Synchronize DEC mode 2027 (`CSI ? 2027 h` / `CSI ? 2027 l`) with the
    /// current detected capabilities (upstream PR #1986).
    ///
    /// Enables mode 2027 when the width method uses mode-2027 grapheme
    /// clustering ([`WidthMethod::WcWidth`](crate::unicode::WidthMethod::WcWidth)
    /// or [`WidthMethod::UnicodeWide`](crate::unicode::WidthMethod::UnicodeWide))
    /// and OSC 66 explicit width is not active; resets mode 2027 otherwise.
    pub fn sync_unicode_grapheme_mode(&mut self) -> io::Result<()> {
        let want = self.wants_unicode_grapheme_mode();
        if want {
            self.enable_unicode_grapheme_mode()
        } else {
            self.disable_unicode_grapheme_mode()
        }
    }

    /// Whether DEC mode 2027 is currently enabled by this terminal.
    #[must_use]
    pub const fn unicode_grapheme_mode_enabled(&self) -> bool {
        self.unicode_grapheme_mode
    }

    const fn wants_unicode_grapheme_mode(&self) -> bool {
        matches!(
            self.capabilities.width_method,
            crate::unicode::WidthMethod::WcWidth | crate::unicode::WidthMethod::UnicodeWide
        ) && !self.capabilities.explicit_width
    }

    /// If a capability reply moved the width method away from mode 2027 while
    /// mode 2027 was enabled, emit `CSI ? 2027 l` immediately (upstream PR #1986),
    /// unless DECRPM reported mode 2027 is already permanently reset (`4`).
    pub(super) fn reset_mode_2027_if_left(&mut self) {
        if self.unicode_grapheme_mode && !self.wants_unicode_grapheme_mode() {
            if self.initial_mode_2027 == Some(4) {
                self.unicode_grapheme_mode = false;
                self.publish_suspend_state();
            } else if let Err(error) = self.disable_unicode_grapheme_mode() {
                tracing::debug!(%error, "failed to disable mode 2027 after capability reply");
            }
        }
    }
}

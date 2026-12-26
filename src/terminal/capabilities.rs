//! Terminal capability detection.

use crate::unicode::WidthMethod;
use std::env;

#[derive(Clone, Debug, Default)]
struct EnvHints {
    term: String,
    colorterm: String,
    term_program: String,
    term_program_version: String,
    /// `TERMINAL_EMULATOR` (for example `JetBrains-JediTerm`, upstream issue #2309).
    terminal_emulator: String,
    /// Non-empty `NO_COLOR` (`https://no-color.org/`, upstream issue #2284).
    no_color: bool,
    /// `FORCE_HYPERLINK` override if present in the queried environment.
    force_hyperlinks: Option<bool>,
    /// `OPENTUI_NOTIFICATION_PROTOCOL` / `OPENTUI_NOTIFICATIONS` override if
    /// present in the queried environment (upstream PR #2319 / `542530f3`).
    force_notifications: Option<bool>,
    /// `GENESIS_PROGRAM_STATUS` override if present in the queried environment.
    program_status_override: Option<bool>,
    /// Locale signals (`LANG`, `LC_ALL`, `LC_CTYPE`) for UTF-8 detection.
    utf8_locale: bool,
    kitty_window_id: bool,
    /// `GENTERM_ENV=1`: a GenTerm pane. GenTerm speaks the kitty graphics
    /// protocol without claiming to be kitty, so it sets neither
    /// `TERM=xterm-kitty` nor `KITTY_WINDOW_ID`.
    genterm_env: bool,
    tmux: bool,
    /// Running inside GNU Screen, detected by `STY` or a `screen*` TERM.
    screen: bool,
    /// Running inside a zellij multiplexer. Like tmux, zellij may not forward
    /// every escape sequence, so it is treated conservatively (upstream parity:
    /// anomalyco/opentui ff7d82e2, which folds zellij into the multiplexer set).
    zellij: bool,
    /// Remote shell session (SSH or mosh). Mirrors upstream `isRemoteSessionEnv`
    /// (anomalyco/opentui f07a9594): SSH_CONNECTION/SSH_CLIENT/SSH_TTY or
    /// MOSH_CONNECTION.
    ssh: bool,
    wsl: bool,
    wt_session: bool,
    /// `VTE_VERSION`, as the number VTE exports (for example 7600 for 0.76).
    vte_version: Option<u32>,
    /// `OPENTUI_FORCE_TRUECOLOR=1` or `true` (GH #69 / upstream PR #1967).
    force_truecolor: bool,
    /// `OPENTUI_FORCE_WCWIDTH` / `OPENTUI_FORCE_UNICODE` / `OPENTUI_FORCE_NO_ZWJ`
    /// explicit width-method override (GH #61 / upstream PR #1920).
    force_width_method: Option<WidthMethod>,
}

/// A GenTerm pane: `GENTERM_ENV=1` or `TERM_PROGRAM=GenTerm`.
fn is_genterm(hints: &EnvHints) -> bool {
    hints.genterm_env || hints.term_program.eq_ignore_ascii_case("GenTerm")
}

/// A Rex pane: `TERM_PROGRAM=rex`.
fn is_rex(hints: &EnvHints) -> bool {
    hints.term_program.eq_ignore_ascii_case("rex")
}

/// A GenTerm pane that draws Kitty placeholder cells: `TERM_PROGRAM=GenTerm`
/// with `TERM_PROGRAM_VERSION` 0.4.53 or later, the first build whose
/// placeholder images passed at scale 1 and 2. The
/// version counts only when `TERM_PROGRAM` names GenTerm.
fn genterm_draws_placeholders(hints: &EnvHints) -> bool {
    hints.term_program.eq_ignore_ascii_case("GenTerm")
        && version_at_least(&hints.term_program_version, [0, 4, 53])
}

/// Parse `GENESIS_PROGRAM_STATUS` from a value (`"1"` -> `Some(true)`,
/// `"0"` -> `Some(false)`, anything else -> `None`).
fn parse_program_status_override(value: Option<&str>) -> Option<bool> {
    match value?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// `GENESIS_PROGRAM_STATUS`: `1` sends OSC 7501 reports without asking the
/// terminal, `0` never sends them and skips the query, any other value or no
/// value asks.
pub fn program_status_override() -> Option<bool> {
    parse_program_status_override(env::var("GENESIS_PROGRAM_STATUS").ok().as_deref())
}

/// Parse `FORCE_HYPERLINK` from a value.
fn parse_forced_hyperlinks(value: Option<&str>) -> Option<bool> {
    let value = value?.trim();
    Some(
        !(value == "0" || value.eq_ignore_ascii_case("false") || value.eq_ignore_ascii_case("off")),
    )
}

/// Parse `OPENTUI_NOTIFICATION_PROTOCOL` and `OPENTUI_NOTIFICATIONS` overrides
/// (upstream PR #2319 / `542530f3`). An explicit disable (`OPENTUI_NOTIFICATIONS`
/// set to `0`/`false`/`off`) wins over `OPENTUI_NOTIFICATION_PROTOCOL`.
fn parse_forced_notifications(protocol: Option<&str>, enabled: Option<&str>) -> Option<bool> {
    let mut result = protocol.and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("osc9")
            || trimmed.eq_ignore_ascii_case("osc777")
            || trimmed.eq_ignore_ascii_case("osc99")
        {
            Some(true)
        } else if trimmed.eq_ignore_ascii_case("none")
            || trimmed == "0"
            || trimmed.eq_ignore_ascii_case("false")
            || trimmed.eq_ignore_ascii_case("off")
        {
            Some(false)
        } else {
            None
        }
    });
    if let Some(raw) = enabled {
        let trimmed = raw.trim();
        if trimmed == "0"
            || trimmed.eq_ignore_ascii_case("false")
            || trimmed.eq_ignore_ascii_case("off")
        {
            result = Some(false);
        }
    }
    result
}

/// `FORCE_HYPERLINK`: `0`, `false` or `off` turns hyperlinks off, any other
/// value turns them on, and an unset variable leaves detection alone
/// (upstream `hyperlinks_override`, 5f6f286c).
pub(super) fn forced_hyperlinks() -> Option<bool> {
    parse_forced_hyperlinks(env::var("FORCE_HYPERLINK").ok().as_deref())
}

impl EnvHints {
    fn gather_from<F>(lookup: &F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let term = lookup("TERM").unwrap_or_default();
        let term_program = lookup("TERM_PROGRAM").unwrap_or_default();
        let tmux = lookup("TMUX").is_some() || term.starts_with("tmux");
        // Inside GNU screen (`STY`, or `screen*` TERM without `TMUX`).
        let screen = lookup("STY").is_some() || (!tmux && term.starts_with("screen"));
        let utf8_locale = ["LANG", "LC_ALL", "LC_CTYPE"]
            .iter()
            .any(|key| lookup(key).is_some_and(|value| value.to_ascii_lowercase().contains("utf")));
        Self {
            term,
            colorterm: lookup("COLORTERM").unwrap_or_default(),
            term_program_version: lookup("TERM_PROGRAM_VERSION").unwrap_or_default(),
            terminal_emulator: lookup("TERMINAL_EMULATOR").unwrap_or_default(),
            // Per https://no-color.org/, only a non-empty NO_COLOR disables color.
            no_color: lookup("NO_COLOR").is_some_and(|value| !value.is_empty()),
            force_hyperlinks: parse_forced_hyperlinks(lookup("FORCE_HYPERLINK").as_deref()),
            force_notifications: parse_forced_notifications(
                lookup("OPENTUI_NOTIFICATION_PROTOCOL").as_deref(),
                lookup("OPENTUI_NOTIFICATIONS").as_deref(),
            ),
            program_status_override: parse_program_status_override(
                lookup("GENESIS_PROGRAM_STATUS").as_deref(),
            ),
            utf8_locale,
            kitty_window_id: lookup("KITTY_WINDOW_ID").is_some(),
            genterm_env: lookup("GENTERM_ENV").as_deref() == Some("1"),
            tmux,
            screen,
            zellij: lookup("ZELLIJ").is_some()
                || lookup("ZELLIJ_SESSION_NAME").is_some()
                || lookup("ZELLIJ_PANE_ID").is_some(),
            ssh: lookup("SSH_CONNECTION").is_some()
                || lookup("SSH_CLIENT").is_some()
                || lookup("SSH_TTY").is_some()
                || lookup("MOSH_CONNECTION").is_some(),
            wsl: lookup("WSL_DISTRO_NAME").is_some() || lookup("WSL_INTEROP").is_some(),
            wt_session: lookup("WT_SESSION").is_some()
                || term_program.eq_ignore_ascii_case("Windows_Terminal"),
            term_program,
            vte_version: lookup("VTE_VERSION").and_then(|v| v.trim().parse().ok()),
            force_truecolor: detection::forced_truecolor_from(lookup),
            force_width_method: detection::forced_width_method_from(lookup),
        }
    }
}

mod types;
pub use types::{
    ColorScheme, ColorSupport, DebugOverlayCorner, ImageRenderProtocol, TerminalCapabilities,
    TerminalCapabilityState, TerminalInfo, TerminalMultiplexer, ThemeMode,
    width_method_from_upstream_name, width_method_upstream_name,
};

/// Detected terminal capabilities.
///
/// `PartialEq` exists so a caller can tell whether a probe reply actually
/// changed anything. Upstream PR #877: replies arrive after the first frame
/// is already on screen, so features such as hyperlinks are missing from
/// cells that will not be redrawn until they change.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Capabilities {
    /// Color support level.
    pub color: ColorSupport,
    /// Terminal supports Unicode.
    pub unicode: bool,
    /// Preferred width calculation method.
    pub width_method: WidthMethod,
    /// Terminal supports hyperlinks (OSC 8).
    pub hyperlinks: bool,
    /// Terminal supports synchronized output.
    pub sync_output: bool,
    /// Whether the terminal explicitly confirmed mode 2026 via DECRPM 2026
    /// (`CSI ? 2026 ; 1|2|3 $ y`, upstream PR #1851).
    pub sync_output_confirmed: bool,
    /// Whether the terminal explicitly denied mode 2026 via DECRPM 2026
    /// (`CSI ? 2026 ; 0|4 $ y`) so a later XTVERSION cannot clobber it.
    pub(crate) sync_output_denied: bool,
    /// Terminal supports mouse tracking.
    pub mouse: bool,
    /// Terminal supports focus events.
    pub focus: bool,
    /// Terminal supports bracketed paste.
    pub bracketed_paste: bool,
    /// Kitty keyboard protocol.
    pub kitty_keyboard: bool,
    /// Kitty graphics protocol.
    pub kitty_graphics: bool,
    /// The terminal draws Kitty virtual placements: images shown through
    /// U+10EEEE Unicode placeholder cells
    /// ([`kitty_virtual`](crate::terminal::graphics::kitty_virtual)).
    ///
    /// Meaningful only when [`kitty_graphics`](Self::kitty_graphics) is
    /// true. Some terminals take Kitty graphics but draw placeholder cells
    /// as missing-glyph boxes; GenTerm before 0.4.53 does so (its bug
    /// ). For those, the retained image primitives use
    /// Kitty direct placements instead; see
    /// [`SurfacePlacement`](crate::retained::SurfacePlacement).
    ///
    /// [`Capabilities::detect`] sets it from the environment only. It is
    /// true when the environment names kitty itself (`KITTY_WINDOW_ID` or
    /// `TERM=xterm-kitty`; under Rex only `TERM=xterm-kitty`) outside a
    /// GenTerm pane, and true for `TERM_PROGRAM=GenTerm` with
    /// `TERM_PROGRAM_VERSION` 0.4.53 or later, compared as three numbers.
    /// It is false for an older, missing or unreadable GenTerm version, for
    /// `GENTERM_ENV=1` under another `TERM_PROGRAM`, and for every other
    /// terminal, because no evidence in this repository shows another
    /// terminal drawing placeholder cells. No query reply changes it.
    ///
    /// [`Default`] sets it to true. [`Default`] also sets
    /// [`kitty_graphics`](Self::kitty_graphics) to false, so this default
    /// matters only to a caller who sets `kitty_graphics` by hand, and for
    /// that caller `true` keeps the virtual placements this crate sent before
    /// the field existed.
    pub kitty_unicode_placeholders: bool,
    /// SGR pixel mouse mode.
    pub sgr_pixels: bool,
    /// Terminal supports dynamic color scheme updates.
    pub color_scheme_updates: bool,
    /// The light or dark scheme the terminal last reported.
    ///
    /// Mirrors [`Terminal::color_scheme`](crate::terminal::Terminal::color_scheme),
    /// which is the source of truth; the crate updates them together whenever
    /// a `CSI ? 997` notice or an OSC 11 background report is applied. Writing
    /// this field directly through
    /// [`capabilities_mut`](crate::terminal::Terminal::capabilities_mut)
    /// breaks the mirror — read it, do not set it.
    pub color_scheme: ColorScheme,
    /// Terminal supports explicit width reporting.
    pub explicit_width: bool,
    /// Terminal supports scaled text.
    pub scaled_text: bool,
    /// Terminal is expected to accept OSC 52 clipboard writes.
    pub osc52: bool,
    /// Process is running inside tmux.
    pub tmux: bool,
    /// Process is running inside GNU Screen.
    pub screen: bool,
    /// Process is running inside Zellij.
    pub zellij: bool,
    /// Process is running inside a remote shell session (SSH or mosh, upstream PR #1851).
    pub remote: bool,
    /// The environment names kitty as the terminal: `KITTY_WINDOW_ID` is set
    /// or `TERM` is `xterm-kitty`. Under Rex (`TERM_PROGRAM=rex`),
    /// `KITTY_WINDOW_ID` does not count: it comes from a kitty window that
    /// started Rex, not from the terminal that draws.
    ///
    /// Outside tmux it decides which queries
    /// [`Terminal::query_capabilities`](crate::terminal::Terminal::query_capabilities)
    /// sends. It is not a feature flag; kitty features are
    /// [`kitty_keyboard`](Self::kitty_keyboard) and
    /// [`kitty_graphics`](Self::kitty_graphics). It can be set inside tmux,
    /// which passes `KITTY_WINDOW_ID` down, and no query reply changes it.
    pub kitty: bool,
    /// Whether `XTVERSION` identified `xterm.js` (e.g. VS Code integrated
    /// terminal, upstream PR #2275). In `xterm.js`, automatic image protocol
    /// selection avoids Kitty graphics and prefers Sixel or half-blocks.
    pub xterm_js: bool,
    /// Process is running inside a JetBrains IDE terminal (`TERMINAL_EMULATOR`
    /// contains `JetBrains-JediTerm`, upstream issue #2309).
    pub jetbrains_jediterm: bool,
    /// Terminal activates OSC 8 hyperlinks on plain left-click even while mouse
    /// capture is active (e.g. JetBrains 2026.3+ `libghostty`, upstream issue
    /// #2309), so apps should avoid opening a duplicate tab on plain click.
    pub plain_click_hyperlinks: bool,
    /// User requested monochrome output via a non-empty `NO_COLOR` environment
    /// variable (`https://no-color.org/`, upstream issue #2284).
    pub no_color: bool,
    /// Sixel graphics support.
    pub sixel: bool,
    /// Whether the terminal shows inline images through the iTerm2 protocol (OSC 1337 File=).
    pub iterm2_images: bool,
    /// Largest sixel image the terminal reported, in pixels (width, height).
    ///
    /// Set from an XTSMGRAPHICS reply (`CSI ? 2 ; 0 ; width ; height S`).
    /// `None` means the terminal was never asked or did not answer; it is not
    /// a statement that the terminal has no limit.
    pub sixel_max_geometry: Option<(u32, u32)>,
    /// Number of sixel color registers the terminal reported.
    ///
    /// Set from an XTSMGRAPHICS reply (`CSI ? 1 ; 0 ; count S`). `None` means
    /// the terminal was never asked or did not answer.
    pub sixel_color_registers: Option<u32>,
    /// Terminal supports explicit cursor positioning (DECCRA).
    pub explicit_cursor_positioning: bool,
    /// Terminal handles desktop notifications (OSC 9 or OSC 777).
    pub notifications: bool,
    /// Terminal reads Program Status Protocol reports (OSC 7501).
    ///
    /// Set by a `?` reply to the feature query that
    /// [`Terminal::query_capabilities`](crate::terminal::Terminal::query_capabilities)
    /// sends, by a GenTerm pane (`GENTERM_ENV=1` or `TERM_PROGRAM=GenTerm`),
    /// or by `GENESIS_PROGRAM_STATUS=1`. `GENESIS_PROGRAM_STATUS=0` keeps it
    /// off whatever the terminal answers.
    pub program_status: bool,
    /// Terminal reads OSC 9;4 progress (the `ConEmu` form).
    ///
    /// Profile-derived and conservative: Ghostty, a GenTerm pane and Windows
    /// Terminal. Off under tmux, screen and zellij. A terminal that knows
    /// only the iTerm2 OSC 9 notification would show OSC 9;4 as a
    /// notification, so an unknown terminal stays off.
    pub progress_osc94: bool,
    /// Terminal handles the per-line transforms ICH, DCH, ECH, and EL, so the
    /// row diff may replace cell rewrites with them.
    ///
    /// Profile-derived, not query-derived: the sequences are ECMA-48 and
    /// standard on every terminal in the detection table. Unknown profiles
    /// keep it off and get the byte-identical cell rewrite.
    pub supports_line_edit: bool,
    /// Terminal draws styled underlines (SGR `4:n`: double, curly, dotted,
    /// dashed) and underline colours (SGR `58`).
    ///
    /// Profile-derived and conservative: off for unknown terminals, and off
    /// under tmux, zellij and remote sessions, because a terminal that does
    /// not parse the colon form may read `4:3` as underline plus italic.
    /// When off, [`ExtendedStyle`](crate::ExtendedStyle) underlines are
    /// written as plain underlines and underline colours are dropped.
    pub styled_underlines: bool,
    /// Terminal name if known.
    pub term_name: Option<String>,
}

impl Default for Capabilities {
    /// Returns conservative defaults suitable for unknown/basic terminals.
    ///
    /// This ensures that if capability detection fails or is skipped, the
    /// terminal won't receive escape sequences it can't handle. Use
    /// [`Capabilities::detect()`] to probe the actual terminal capabilities.
    fn default() -> Self {
        Self {
            // Conservative: assume basic color until detected
            color: ColorSupport::Basic,
            // Conservative: don't assume Unicode support
            unicode: false,
            width_method: WidthMethod::default(),
            // Conservative: disable advanced features by default
            hyperlinks: false,
            sync_output: false,
            sync_output_confirmed: false,
            sync_output_denied: false,
            mouse: false,
            focus: false,
            bracketed_paste: false,
            kitty_keyboard: false,
            kitty_graphics: false,
            // Not conservative on purpose: it matters only once a caller turns
            // `kitty_graphics` on by hand, and `true` keeps the virtual
            // placements such a caller got before this field existed.
            kitty_unicode_placeholders: true,
            sgr_pixels: false,
            color_scheme_updates: false,
            color_scheme: ColorScheme::Unknown,
            explicit_width: false,
            scaled_text: false,
            osc52: false,
            tmux: false,
            screen: false,
            zellij: false,
            remote: false,
            kitty: false,
            xterm_js: false,
            jetbrains_jediterm: false,
            plain_click_hyperlinks: false,
            no_color: false,
            sixel: false,
            iterm2_images: false,
            sixel_max_geometry: None,
            sixel_color_registers: None,
            // Conservative: DECCRA is widely supported but not universal
            explicit_cursor_positioning: false,
            // Conservative: a terminal that prints an unhandled OSC shows the
            // raw bytes to the user, so notifications stay off without evidence
            notifications: false,
            // Conservative: only a reply or a named terminal turns these on
            program_status: false,
            progress_osc94: false,
            // Conservative: an unknown profile gets the cell rewrite
            supports_line_edit: false,
            // Conservative: a terminal that misreads the colon form would show
            // italics where an underline style was meant
            styled_underlines: false,
            term_name: None,
        }
    }
}

impl Capabilities {
    /// Detect terminal capabilities using a custom environment variable lookup
    /// without mutating process-wide environment state.
    #[must_use]
    pub fn detect_from_env<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut hints = EnvHints::gather_from(&lookup);
        if is_rex(&hints) {
            hints.kitty_window_id = false;
        }

        let color = Self::detect_color(&hints);
        let unicode = hints.utf8_locale;
        let hyperlinks = hints
            .force_hyperlinks
            .unwrap_or_else(|| Self::detect_hyperlinks(&hints));
        let sync_output = Self::detect_sync(&hints);
        let kitty_keyboard = hints.kitty_window_id;
        let kitty_graphics = Self::detect_kitty_graphics(&hints);
        let kitty = hints.kitty_window_id || hints.term == "xterm-kitty";
        let width_method = Self::detect_width_method(&hints);
        let jetbrains_jediterm = hints
            .terminal_emulator
            .to_ascii_lowercase()
            .contains("jetbrains-jediterm");
        let no_color = hints.no_color;

        // Detect basic terminal features based on TERM value
        // These features are widely supported in any xterm-compatible terminal
        let is_xterm_compatible = Self::is_xterm_compatible(&hints.term);

        Self {
            color,
            unicode,
            width_method,
            hyperlinks,
            sync_output,
            sync_output_confirmed: false,
            sync_output_denied: false,
            // Mouse/bracketed-paste require xterm compatibility; focus reports
            // work in Konsole, Zellij, mosh, and older tmux without DECRQM 1004
            // (upstream PR #2239), so any non-dumb terminal reports `focus: true`.
            mouse: is_xterm_compatible,
            focus: !hints.term.eq_ignore_ascii_case("dumb"),
            bracketed_paste: is_xterm_compatible,
            kitty_keyboard,
            kitty_graphics,
            // kitty itself and GenTerm 0.4.53 or later draw placeholder
            // cells. Older GenTerm draws them as missing-glyph boxes
            //.
            kitty_unicode_placeholders: (kitty && !is_genterm(&hints))
                || genterm_draws_placeholders(&hints),
            sgr_pixels: false,
            color_scheme_updates: false,
            color_scheme: ColorScheme::Unknown,
            explicit_width: false,
            scaled_text: false,
            osc52: Self::detect_osc52(&hints),
            tmux: hints.tmux,
            screen: hints.screen,
            zellij: hints.zellij,
            remote: hints.ssh,
            kitty,
            xterm_js: false,
            jetbrains_jediterm,
            plain_click_hyperlinks: false,
            no_color,
            sixel: hints.term.contains("sixel"),
            iterm2_images: Self::detect_iterm2_images(&hints),
            // Geometry limits only ever come from an XTSMGRAPHICS reply.
            sixel_max_geometry: None,
            sixel_color_registers: None,
            // DECCRA (explicit cursor positioning) is widely supported in modern terminals
            explicit_cursor_positioning: is_xterm_compatible,
            notifications: Self::detect_notifications(&hints),
            program_status: Self::detect_program_status(&hints),
            progress_osc94: Self::detect_progress_osc94(&hints),
            // ICH/DCH/ECH/EL are ECMA-48 and honoured by every terminal in the
            // table, so the profile alone opens the gate.
            supports_line_edit: is_xterm_compatible,
            styled_underlines: Self::detect_styled_underlines(&hints),
            term_name: if hints.term.is_empty() {
                None
            } else {
                Some(hints.term)
            },
        }
    }

    /// Detect terminal capabilities from environment.
    ///
    /// Probes environment variables (TERM, COLORTERM, TERM_PROGRAM, etc.)
    /// to determine terminal capabilities. Starts from conservative defaults
    /// and enables features only when detection confirms support.
    ///
    /// Under Rex (`TERM_PROGRAM=rex`), detection ignores `KITTY_WINDOW_ID`:
    /// a process started from a kitty window inherits it, and it then names
    /// the outer kitty rather than Rex. Rex turns on OSC 8 links and Kitty
    /// graphics; `TERM=xterm-kitty` still names kitty.
    #[must_use]
    pub fn detect() -> Self {
        Self::detect_from_env(|key| env::var(key).ok())
    }

    /// Check if the terminal is xterm-compatible (supports basic features).
    ///
    /// Returns true for terminals that support common features like mouse tracking,
    /// focus events, and bracketed paste mode.
    fn is_xterm_compatible(term: &str) -> bool {
        if term.is_empty() {
            return false;
        }

        // Known compatible terminal types
        let compatible_prefixes = [
            "xterm", "screen", "tmux", "rxvt", "vt100", "vt102", "vt220", "linux",
        ];

        let compatible_names = [
            "alacritty",
            "kitty",
            "wezterm",
            "ghostty",
            "konsole",
            "gnome",
            "gnome-terminal",
            "mate-terminal",
            "xfce4-terminal",
            "rex",
        ];

        let term_lower = term.to_lowercase();

        // Check prefixes (e.g., "xterm-256color", "screen-256color")
        if compatible_prefixes
            .iter()
            .any(|p| term_lower.starts_with(p))
        {
            return true;
        }

        // Check exact matches or contains for known terminals
        compatible_names.iter().any(|n| term_lower.contains(n))
    }

    /// Apply a best-effort capability response (from query output).
    ///
    /// Inside tmux ([`tmux`](Self::tmux)) no reply sets
    /// [`kitty_graphics`](Self::kitty_graphics), neither a Kitty graphics
    /// query reply nor a kitty or GenTerm terminal name; see
    /// [`Terminal::query_capabilities`](crate::terminal::Terminal::query_capabilities).
    pub fn apply_query_response(&mut self, response: &str) {
        match super::TerminalResponse::parse(response.as_bytes()) {
            Some(super::TerminalResponse::XtVersion { name, version }) => {
                self.apply_xtversion_capabilities_with_version(&name, &version, true);
            }
            Some(super::TerminalResponse::Decrpm { mode, value }) => {
                self.apply_decrpm(mode, value);
            }
            Some(super::TerminalResponse::TrueColorSupport) => {
                self.apply_truecolor_reply();
            }
            Some(super::TerminalResponse::KittyGraphics { supported: true })
                if response
                    .strip_prefix("\x1b_Gi=")
                    .and_then(|rest| rest.split_once(';'))
                    .is_some_and(|(id, _)| {
                        id.parse::<u32>().ok()
                            == Some(super::graphics::KITTY_CAPABILITY_PROBE_IMAGE_ID)
                    }) =>
            {
                self.apply_kitty_graphics_reply();
            }
            _ => {}
        }
        if response.contains("[?u") {
            self.kitty_keyboard = true;
        }

        if let Some((width, height)) = parse_pixel_resolution(response)
            && width > 0
            && height > 0
        {
            self.sgr_pixels = true;
        }

        let lower = response.to_lowercase();
        if is_osc52_name(&lower) {
            self.osc52 = true;
        }
        let allow_xtversion_sync =
            !(self.sync_output_denied || self.tmux || self.screen || self.zellij);
        if lower.contains("kitty") || lower.contains("genterm") {
            self.apply_kitty_graphics_reply();
            self.kitty_keyboard = true;
            self.hyperlinks = true;
            if allow_xtversion_sync {
                self.sync_output = true;
            }
            // A GenTerm reply (XTVERSION) names the terminal that draws, even
            // over ssh. Inside tmux the multiplexer owns the screen.
            if lower.contains("genterm") && !self.tmux {
                self.styled_underlines = true;
            }
        } else if lower.contains("wezterm")
            || lower.contains("alacritty")
            || lower.contains("ghostty")
            || lower.contains("foot")
        {
            self.hyperlinks = true;
            if allow_xtversion_sync {
                self.sync_output = true;
            }
        } else if lower.contains("iterm")
            || lower.contains("xterm.js")
            || lower.contains("terminology")
        {
            // Upstream `isHyperlinkTerm` (5f6f286c): these handle OSC 8 too.
            self.hyperlinks = true;
        }
        // iTerm2 and WezTerm draw OSC 1337 inline images. Inside tmux or
        // screen the multiplexer owns the screen.
        if (lower.contains("iterm") || lower.contains("wezterm")) && !self.tmux && !self.screen {
            self.iterm2_images = true;
        }
        // `FORCE_HYPERLINK` wins over every reply, as upstream applies it
        // after the terminal name.
        if let Some(forced) = forced_hyperlinks() {
            self.hyperlinks = forced;
        }
    }

    /// Detect synchronized output support from multiple signals.
    ///
    /// Considers:
    /// - `TERM_PROGRAM`: kitty, Alacritty, WezTerm, ghostty
    /// - `TERM`: kitty, ghostty, wezterm, alacritty
    /// - `KITTY_WINDOW_ID` presence
    fn detect_sync(hints: &EnvHints) -> bool {
        // Multiplexers and remote/WSL/WT sessions are guarded before any
        // inherited terminal hint such as KITTY_WINDOW_ID (GH #33 / PR #1851).
        if hints.tmux || hints.screen || hints.zellij || hints.ssh || hints.wsl || hints.wt_session
        {
            return false;
        }

        // KITTY_WINDOW_ID present -> kitty features supported
        if hints.kitty_window_id {
            return true;
        }

        // A GenTerm pane: GENTERM_ENV marks it and TERM_PROGRAM names it;
        // TERM is inherited and never says so. librio buffers a 2026
        // bracket until the end marker, so the default is safe there. The
        // multiplexer guard above still wins: inside tmux the multiplexer
        // owns the screen, whatever hosts it.
        if hints.genterm_env {
            return true;
        }

        // Terminals known to support synchronized output via TERM_PROGRAM
        let supported_programs = [
            "kitty",
            "Alacritty",
            "WezTerm",
            "ghostty",
            "foot",
            "GenTerm",
        ];
        if supported_programs
            .iter()
            .any(|t| hints.term_program.eq_ignore_ascii_case(t) || hints.term_program.contains(t))
        {
            return true;
        }

        // Known terminals via TERM value
        let term_lower = hints.term.to_lowercase();
        let supported_terms = ["kitty", "ghostty", "wezterm", "alacritty", "foot"];
        supported_terms.iter().any(|t| term_lower.contains(t))
    }

    /// Detect desktop-notification support (OSC 9 and OSC 777).
    ///
    /// Known handlers:
    /// - iTerm2 (`TERM_PROGRAM=iTerm.app`): OSC 9
    /// - `WezTerm`, Ghostty, kitty: OSC 9 and OSC 777
    /// - urxvt (`TERM=rxvt-unicode*`): OSC 777, the form it originated
    ///
    /// Multiplexers are treated as unsupported for the same reason hyperlinks
    /// are: tmux and zellij drop OSC sequences they do not recognize, so a
    /// notification emitted inside one may never reach the outer terminal.
    fn detect_notifications(hints: &EnvHints) -> bool {
        if let Some(forced) = hints.force_notifications {
            return forced;
        }
        if hints.tmux || hints.zellij {
            return false;
        }

        // KITTY_WINDOW_ID present -> kitty features supported
        if hints.kitty_window_id {
            return true;
        }

        // A managed GenTerm pane handles OSC 777 `notify` and generic OSC 9
        // (its scanner excludes `OSC 9;4`, the ConEmu progress form). Gated on
        // GENTERM_ENV for the reason given in `detect_hyperlinks`.
        if hints.genterm_env {
            return true;
        }

        let supported_programs = ["iTerm.app", "WezTerm", "ghostty", "kitty"];
        if supported_programs
            .iter()
            .any(|t| hints.term_program.eq_ignore_ascii_case(t) || hints.term_program.contains(t))
        {
            return true;
        }

        let term_lower = hints.term.to_lowercase();
        let supported_terms = ["kitty", "ghostty", "wezterm", "rxvt-unicode", "terminology"];
        supported_terms.iter().any(|t| term_lower.contains(t))
    }

    /// OSC 7501 without a query: the `GENESIS_PROGRAM_STATUS` override, else
    /// a GenTerm pane outside a multiplexer. Other terminals are found by
    /// the query reply.
    fn detect_program_status(hints: &EnvHints) -> bool {
        if let Some(forced) = hints.program_status_override {
            return forced;
        }
        !(hints.tmux || hints.zellij || hints.screen) && is_genterm(hints)
    }

    /// OSC 9;4 progress for the terminals documented to read it.
    fn detect_progress_osc94(hints: &EnvHints) -> bool {
        if hints.tmux || hints.zellij || hints.screen {
            return false;
        }
        let program = hints.term_program.to_ascii_lowercase();
        is_genterm(hints)
            || hints.wt_session
            || program == "ghostty"
            || hints.term.eq_ignore_ascii_case("xterm-ghostty")
    }

    fn detect_osc52(hints: &EnvHints) -> bool {
        if hints.wt_session || hints.tmux || hints.screen {
            return true;
        }
        let term = hints.term.to_ascii_lowercase();
        let program = hints.term_program.to_ascii_lowercase();
        is_osc52_name(&term)
            || is_osc52_name(&program)
            || term.contains("256color")
            || term.contains("xterm")
    }

    /// Check if true color is supported.
    #[must_use]
    pub fn has_true_color(&self) -> bool {
        self.color >= ColorSupport::TrueColor
    }

    /// Check if 256 colors are supported.
    #[must_use]
    pub fn has_256_colors(&self) -> bool {
        self.color >= ColorSupport::Extended
    }

    /// Return the detected terminal multiplexer as a [`TerminalMultiplexer`].
    ///
    /// Applies the precedence `tmux` -> `zellij` -> `screen` -> `none`.
    #[must_use]
    pub const fn multiplexer(&self) -> TerminalMultiplexer {
        if self.tmux {
            TerminalMultiplexer::Tmux
        } else if self.zellij {
            TerminalMultiplexer::Zellij
        } else if self.screen {
            TerminalMultiplexer::Screen
        } else {
            TerminalMultiplexer::None
        }
    }

    /// Query a named terminal capability as a tri-state [`TerminalCapabilityState`].
    ///
    /// Recognizes upstream `TerminalCapabilities` field names (`"kitty_keyboard"`,
    /// `"kitty_graphics"`, `"rgb"`, `"ansi256"`, `"sgr_pixels"`,
    /// `"color_scheme_updates"`, `"explicit_width"`, `"scaled_text"`, `"sixel"`,
    /// `"focus_tracking"`, `"sync"`, `"bracketed_paste"`, `"hyperlinks"`,
    /// `"osc52"`, `"notifications"`, `"explicit_cursor_positioning"`) as well as
    /// Rust [`Capabilities`] field names (`"focus"`, `"sync_output"`, `"mouse"`,
    /// `"unicode"`, `"iterm2_images"`, `"program_status"`, `"progress_osc94"`,
    /// `"supports_line_edit"`, `"styled_underlines"`).
    ///
    /// For `"sync"` / `"sync_output"`, returns [`TerminalCapabilityState::Unknown`]
    /// when synchronized output has neither been enabled/confirmed nor denied via
    /// DECRPM 2026. For `"osc52"`, returns [`TerminalCapabilityState::Unknown`]
    /// when OSC 52 is not enabled, because absence of detection does not prove
    /// explicit denial. Any unrecognized capability name returns
    /// [`TerminalCapabilityState::Unknown`].
    #[must_use]
    pub fn capability_state(&self, name: &str) -> TerminalCapabilityState {
        match name {
            "kitty_keyboard" => TerminalCapabilityState::from_bool(self.kitty_keyboard),
            "kitty_graphics" => TerminalCapabilityState::from_bool(self.kitty_graphics),
            "rgb" => TerminalCapabilityState::from_bool(self.has_true_color()),
            "ansi256" => TerminalCapabilityState::from_bool(self.has_256_colors()),
            "sgr_pixels" => TerminalCapabilityState::from_bool(self.sgr_pixels),
            "color_scheme_updates" => TerminalCapabilityState::from_bool(self.color_scheme_updates),
            "explicit_width" => TerminalCapabilityState::from_bool(self.explicit_width),
            "scaled_text" => TerminalCapabilityState::from_bool(self.scaled_text),
            "sixel" => TerminalCapabilityState::from_bool(self.sixel),
            "iterm2_images" => TerminalCapabilityState::from_bool(self.iterm2_images),
            "focus_tracking" | "focus" => TerminalCapabilityState::from_bool(self.focus),
            "sync" | "sync_output" => {
                if self.sync_output || self.sync_output_confirmed {
                    TerminalCapabilityState::Supported
                } else if self.sync_output_denied {
                    TerminalCapabilityState::Unsupported
                } else {
                    TerminalCapabilityState::Unknown
                }
            }
            "bracketed_paste" => TerminalCapabilityState::from_bool(self.bracketed_paste),
            "hyperlinks" => TerminalCapabilityState::from_bool(self.hyperlinks),
            "plain_click_hyperlinks" => {
                TerminalCapabilityState::from_bool(self.plain_click_hyperlinks)
            }
            "jetbrains_jediterm" => TerminalCapabilityState::from_bool(self.jetbrains_jediterm),
            "no_color" => TerminalCapabilityState::from_bool(self.no_color),
            "osc52" => {
                if self.osc52 {
                    TerminalCapabilityState::Supported
                } else {
                    TerminalCapabilityState::Unknown
                }
            }
            "notifications" => TerminalCapabilityState::from_bool(self.notifications),
            "explicit_cursor_positioning" => {
                TerminalCapabilityState::from_bool(self.explicit_cursor_positioning)
            }
            "mouse" => TerminalCapabilityState::from_bool(self.mouse),
            "unicode" => TerminalCapabilityState::from_bool(self.unicode),
            "program_status" => TerminalCapabilityState::from_bool(self.program_status),
            "progress_osc94" => TerminalCapabilityState::from_bool(self.progress_osc94),
            "supports_line_edit" => TerminalCapabilityState::from_bool(self.supports_line_edit),
            "styled_underlines" => TerminalCapabilityState::from_bool(self.styled_underlines),
            _ => TerminalCapabilityState::Unknown,
        }
    }

    /// Return the highest-priority [`ImageRenderProtocol`] supported by these
    /// capabilities.
    #[must_use]
    pub const fn image_render_protocol(&self) -> ImageRenderProtocol {
        ImageRenderProtocol::from_capabilities(self)
    }

    /// Build a [`TerminalInfo`] record from the terminal name stored in these
    /// capabilities.
    ///
    /// Leaves `version` empty and `from_xtversion` as `false` because
    /// [`Capabilities`] does not retain the raw `XTVERSION` version string; use
    /// [`TerminalInfo::from_profile`] when a probed
    /// [`TerminalProfile`](super::TerminalProfile) is available.
    #[must_use]
    pub fn to_terminal_info(&self) -> TerminalInfo {
        self.term_name
            .as_deref()
            .map_or_else(TerminalInfo::default, |name| {
                TerminalInfo::new(name, "", false)
            })
    }

    /// Convert these capabilities into an upstream-shaped
    /// [`TerminalCapabilities`] record.
    #[must_use]
    pub fn to_terminal_capabilities(&self) -> TerminalCapabilities {
        TerminalCapabilities::from(self)
    }
}

mod detection;
use detection::{is_osc52_name, parse_pixel_resolution, version_at_least};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod record_tests;

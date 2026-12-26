//! Terminal abstraction and capability detection.
//!
//! This module is responsible for toggling terminal state (raw mode, alt screen,
//! mouse tracking) and discovering capabilities (color depth, sync output).
//! It sits below the renderer and above the OS/TTY boundary.

mod capabilities;
#[cfg(unix)]
mod capture;
mod clipboard;
mod console;
mod cursor;
mod delivered_modes;
mod explicit_suspend;
pub mod graphics;
pub mod loop_helper;
mod mouse;
mod palette;
mod pixel_resolution;
pub mod profile;
mod program_resume;
mod program_status;
mod queries;
#[cfg(unix)]
mod raw;
pub mod resize_signal;
// Crate-visible, not private: the render thread's panic path and the
// renderer's SIGCONT registration both have to reach into it.
#[cfg(unix)]
pub(crate) mod suspend;

// termios, signals and descriptor redirection are Unix-only. Windows gets raw
// mode, the terminal size and input waits from the console API
// (`windows/raw.rs`); output capture and the signal restore paths stay
// unsupported there. Other targets build against fallbacks that keep the same
// names and report `io::ErrorKind::Unsupported`; see `unsupported/raw.rs`.
#[cfg(not(unix))]
#[path = "unsupported/capture.rs"]
mod capture;
#[cfg(windows)]
#[path = "windows/raw.rs"]
mod raw;
#[cfg(not(any(unix, windows)))]
#[path = "unsupported/raw.rs"]
mod raw;
#[cfg(not(unix))]
#[path = "unsupported/suspend.rs"]
pub(crate) mod suspend;

pub use capabilities::{
    Capabilities, ColorScheme, ColorSupport, DebugOverlayCorner, ImageRenderProtocol,
    TerminalCapabilities, TerminalCapabilityState, TerminalInfo, TerminalMultiplexer, ThemeMode,
    width_method_from_upstream_name, width_method_upstream_name,
};
pub use capture::{OutputCapture, READ_CHUNK_BYTES};
pub use clipboard::{ClipboardTarget, Osc52Support};
pub use console::ConsoleWriter;
pub use cursor::{CursorState, CursorStyle, CursorStyleOptions};
pub(crate) use delivered_modes::DeliveredModes;
pub use loop_helper::{CliTerminalLoop, InteractiveInputPump, TerminalLoop, TerminalLoopConfig};
pub use mouse::{MouseButton, MouseEvent, MouseEventKind};
pub use output::MouseTrackingLevel;
pub use palette::{
    NormalizedTerminalPalette, TerminalColors, build_terminal_palette_signature,
    normalize_terminal_palette,
};
pub use profile::{
    ActiveProbe, Correlation, ExpectedReply, ImageScale, Occupancy, OccupancyError, ProfileContext,
    Reported, TerminalProfile,
};
use queries::ProbeTarget;
pub use queries::{
    CapabilityQueryState, REQUERY_COOLDOWN, ResponseScanner, ScannedInput, TerminalResponse,
    all_queries, query_constants,
};
pub(crate) use raw::stdin_is_non_canonical;
pub use raw::{
    DEFAULT_TERMINAL_SIZE, RawModeGuard, enable_raw_mode, is_tty, poll_stdin, terminal_size,
    terminal_size_or_default,
};
pub use resize_signal::{
    install_resize_handler, is_resize_handler_installed, remove_resize_handler, take_resize_pending,
};

use crate::ansi::sequences;
use std::io::{self, Write};
use std::time::{Duration, Instant};

// The restore state and the `modifyOtherKeys` sequences live here, not in
// `suspend`, so the Unix module and the fallback share one definition.
// Suspend plumbing is reached through Terminal's install_* methods; only the
// mode sequences are public, for a consumer emitting them directly.

/// Request `modifyOtherKeys` level 2.
///
/// Upstream evidence: anomalyco/opentui #1184 / PR #1220. Level 1 cannot
/// distinguish `ctrl+g` from `ctrl+shift+g`, which matters under tmux, where
/// the kitty keyboard protocol is unavailable.
pub const MODIFY_OTHER_KEYS_ON: &str = "\x1b[>4;2m";

/// Return `modifyOtherKeys` to the terminal's default level.
pub const MODIFY_OTHER_KEYS_OFF: &str = "\x1b[>4m";

/// Pop one entry off the Kitty keyboard protocol stack (`CSI < u`), undoing
/// the push [`Terminal::enable_kitty_keyboard`] wrote.
pub const KITTY_KEYBOARD_POP: &str = "\x1b[<u";

/// Terminal features that an external suspend would otherwise leave on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SuspendState {
    /// Mouse tracking is enabled.
    pub mouse: bool,
    /// Focus reporting is enabled.
    pub focus: bool,
    /// The alternate screen is in use.
    pub alt_screen: bool,
    /// `modifyOtherKeys` has been raised.
    pub modify_other_keys: bool,
    /// The Kitty keyboard flags pushed, or 0 when none are.
    pub kitty_keyboard: u32,
    /// The cursor is hidden.
    pub cursor_hidden: bool,
    /// Color-scheme change notifications are subscribed to (mode 2031).
    pub color_scheme_updates: bool,
    /// Unicode grapheme cluster mode 2027 was enabled by this terminal.
    pub unicode_grapheme_mode: bool,
    /// Frames set a scroll region around some of their writes (split-footer
    /// mode), so a restore that interrupts one must reset it.
    pub scroll_region: bool,
}

/// Deadline the active probe window closes at after
/// [`Terminal::query_capabilities`] sends the standard capability queries.
///
/// Two seconds balances slow muxed SSH links against the practical need to
/// stop waiting before the user notices a hang.
pub const CAPABILITY_PROBE_DEADLINE: Duration = Duration::from_secs(2);

/// Expected reply kinds opened by [`Terminal::query_capabilities`] when it
/// sends every query.
///
/// Under tmux, and to kitty, it sends fewer queries and expects only the
/// kinds it asked for, so a stray reply of another kind is not attributed to
/// the profile.
pub const CAPABILITY_PROBE_EXPECTED: &[ExpectedReply] = &[
    ExpectedReply::PrimaryDeviceAttributes,
    ExpectedReply::TerminalVersion,
    ExpectedReply::PixelSize,
    ExpectedReply::ColorRegisters,
    ExpectedReply::MaxImageGeometry,
];

/// Expected reply kinds when the XTSMGRAPHICS reads are not sent.
const KITTY_PROBE_EXPECTED: &[ExpectedReply] = &[
    ExpectedReply::PrimaryDeviceAttributes,
    ExpectedReply::TerminalVersion,
    ExpectedReply::PixelSize,
];

/// Expected reply kinds under tmux, where DA1 and the graphics queries are
/// not sent.
const TMUX_PROBE_EXPECTED: &[ExpectedReply] =
    &[ExpectedReply::TerminalVersion, ExpectedReply::PixelSize];

/// The reply kinds the queries sent to `target` can produce.
const fn probe_expected(target: ProbeTarget) -> &'static [ExpectedReply] {
    match target {
        ProbeTarget::Direct => CAPABILITY_PROBE_EXPECTED,
        ProbeTarget::Kitty => KITTY_PROBE_EXPECTED,
        ProbeTarget::Tmux => TMUX_PROBE_EXPECTED,
    }
}

/// State for live text-area size queries (`CSI 18 t` -> `CSI 8 ; rows ; cols t`).
#[derive(Default)]
struct TextAreaSizeReports {
    pending: u8,
    size: Option<(u32, u32)>,
    deadline: Option<Instant>,
}

/// A deferred OSC 4/12 palette query waiting for an OSC 10 or OSC 11 default
/// color reply before sending indexed palette queries (upstream PR #2262).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingPaletteQuery {
    size: u16,
    with_sentinel: bool,
}

/// Terminal state manager.
pub struct Terminal<W: Write> {
    writer: W,
    capabilities: Capabilities,
    queries: CapabilityQueryState,
    cursor: CursorState,
    alt_screen: bool,
    mouse_enabled: bool,
    focus_reporting: bool,
    modify_other_keys: bool,
    /// The Kitty keyboard flags pushed, or 0 when none are.
    kitty_keyboard: u32,
    /// True after a Kitty keyboard push while awaiting its `CSI ? u` confirmation reply (GH #66).
    kitty_keyboard_query_pending: bool,
    /// True once the current Kitty keyboard push was confirmed with disambiguate or report-all.
    kitty_keyboard_confirmed: bool,
    /// True once DECRPM 2027 settled the width method (outranks later XTVERSION, GH #61).
    decrpm_2027_resolved: bool,
    /// Pre-setup DECRPM 2027 value (`0..=4`), recorded once so `cleanup()`
    /// restores mode 2027 back to its pre-setup state (upstream PR #1986).
    initial_mode_2027: Option<u8>,
    /// Whether this terminal currently has DEC mode 2027 enabled (`CSI ? 2027 h`).
    unicode_grapheme_mode: bool,
    /// Whether this terminal emitted any DEC mode 2027 sequence since creation
    /// or the last successful cleanup restoration (prevents spurious `CSI ? 2027 h`
    /// on untouched terminals or on `Drop` after explicit `cleanup()`).
    unicode_grapheme_mode_touched: bool,
    mouse_pointer: Option<MousePointerStyle>,
    color_scheme_updates: bool,
    color_scheme: ColorScheme,
    /// True once the terminal has answered an OSC 10 or OSC 11 default-color
    /// query, proving it handles dynamic color probes (upstream PR #2262).
    default_colors_reported: bool,
    /// Deferred OSC 4/12 palette query awaiting a default-color reply
    /// (upstream PR #2262).
    pending_palette_query: Option<PendingPaletteQuery>,
    /// This terminal changed the title, the cursor colour or the terminal
    /// background, so [`cleanup`](Self::cleanup) resets it. A setting this
    /// terminal never changed is left as the user or shell set it.
    title_set: bool,
    cursor_color_set: bool,
    background_set: bool,
    /// The suspend handler or panic hook is restoring on this terminal's
    /// behalf, so mode changes must be published to it.
    restore_armed: bool,
    /// Arm the out-of-band restore paths when raw mode is entered.
    auto_restore: bool,
    /// Run [`cleanup`](Self::cleanup) when the terminal is dropped.
    restore_on_drop: bool,
    /// A probe reply has changed capabilities since the last frame.
    capabilities_changed: bool,
    raw_mode_guard: Option<RawModeGuard>,
    /// Set by [`suspend`](Self::suspend) until [`resume`](Self::resume):
    /// whether the out-of-band restore paths were armed before the suspend.
    suspended: Option<bool>,
    /// Bounded typed probe result. Populated from the same responses that
    /// update [`capabilities`](Self::capabilities), correlated against
    /// [`active_probe`](Self::active_probe) when one is open.
    profile: TerminalProfile,
    /// Active window for the probe replies, opened by
    /// [`query_capabilities`](Self::query_capabilities). Late replies are
    /// still consumed by the underlying scanner (so they cannot leak to the
    /// application), but a reply that arrives after the deadline is not
    /// attributed to the profile.
    active_probe: Option<ActiveProbe>,
    osc66_probe: Osc66Probe,
    osc52_support: Osc52Support,
    /// Zero-based `(column, row)` from the startup probe's first cursor
    /// report.
    startup_cursor: Option<(u32, u32)>,
    /// Replies owed to [`request_cursor_report`](Self::request_cursor_report).
    cursor_reports: CursorReports,
    /// Replies owed to [`request_text_area_size`](Self::request_text_area_size).
    size_reports: TextAreaSizeReports,
    /// Frames set a scroll region around some of their writes; see
    /// [`SuspendState::scroll_region`].
    scroll_region: bool,
    /// What [`set_status`](Self::set_status) last wrote, per record.
    status: program_status::StatusOutput,
    /// Per-terminal OSC 7577 Program Resume state (upstream PRs #2266, #2267, #2283).
    resume: program_resume::ProgramResumeOutput,
    /// The pixel size read from the `CSI 14 t` replies with upstream's
    /// rules, which `CliRenderer::resolution` reports.
    pixel_resolution: pixel_resolution::PixelResolutionReading,
    /// Window for the reply to a `CSI 14 t` written outside
    /// [`query_capabilities`](Self::query_capabilities). It expects only the
    /// pixel size and closes [`CAPABILITY_PROBE_DEADLINE`] after it opens.
    pixel_probe: Option<ActiveProbe>,
    /// Set the first time the terminal asks for the pixel size; never
    /// cleared. While set, every `CSI 14 t` written outside
    /// [`query_capabilities`](Self::query_capabilities) opens a pixel window,
    /// so the profile keeps the pixel size current after a resize.
    pixel_tracking: bool,
    /// `GENESIS_PROGRAM_STATUS`, read once: `Some(false)` keeps OSC 7501 off
    /// whatever the terminal answers and skips the query.
    program_status_override: Option<bool>,
    /// Output is routed to a caller-supplied custom writer instead of the
    /// process's local stdout TTY, so local stdin/stdout TTY probes and flushes
    /// are skipped unless this terminal owns a local raw-mode guard.
    custom_writer: bool,
    /// Monotonic epoch bumped whenever terminal output clears the screen
    /// (`ESC[2J]` or `ESC[3J]`) or explicitly invalidates Kitty images so the
    /// next frame re-transmits visible Kitty images (upstream PR #2251).
    kitty_image_epoch: usize,
    /// Incomplete screen-clear sequence at the end of the last raw write.
    clear_screen_prefix: output_ops::ClearScreenPrefix,
}

/// Cursor reports requested after the startup probe, one per
/// [`Terminal::request_cursor_report`].
#[derive(Clone, Copy, Debug, Default)]
struct CursorReports {
    /// Requests whose replies have not been read.
    pending: u8,
    /// When the input scanner stops taking those replies out of the input.
    deadline: Option<Instant>,
    /// When the last request went out.
    sent: Option<Instant>,
    /// Zero-based `(column, row)` from the last reply, once none is owed.
    position: Option<(u32, u32)>,
    /// Active mouse tracking level for this terminal.
    mouse_tracking: MouseTrackingLevel,
}

/// How long after a cursor report request [`Terminal::cleanup`] still waits
/// for its reply: the 120 ms a split-footer frame waits for it.
const CURSOR_REPORT_EXIT_WAIT: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Osc66Probe {
    #[default]
    Idle,
    Startup,
    StartupOnly,
    ExplicitWidth,
    ScaledText,
}

/// Mouse pointer shape sent through OSC 22.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MousePointerStyle {
    /// Sends `auto`: the terminal picks the shape for the content under the
    /// pointer.
    Auto,
    /// Sends `default`: the normal arrow pointer. This is the default value.
    #[default]
    Default,
    /// Sends `none`: the pointer is hidden.
    None,
    /// Sends `context-menu`: a context menu is available.
    ContextMenu,
    /// Sends `help`: help is available.
    Help,
    /// Sends `pointer`: a link or other clickable item, usually a hand.
    Pointer,
    /// Sends `progress`: the program is busy but still takes input.
    Progress,
    /// Sends `wait`: the program is busy and takes no input.
    Wait,
    /// Sends `cell`: a cell or a group of cells can be selected.
    Cell,
    /// Sends `crosshair`: a precise position can be selected.
    Crosshair,
    /// Sends `text`: text can be selected, usually an I-beam.
    Text,
    /// Sends `vertical-text`: vertical text can be selected.
    VerticalText,
    /// Sends `alias`: a drop makes an alias or a shortcut.
    Alias,
    /// Sends `copy`: a drop copies the dragged item.
    Copy,
    /// Sends `move`: a drop moves the dragged item.
    Move,
    /// Sends `no-drop`: the dragged item cannot be dropped here.
    NoDrop,
    /// Sends `not-allowed`: the action is not available.
    NotAllowed,
    /// Sends `grab`: the item under the pointer can be dragged.
    Grab,
    /// Sends `grabbing`: an item is being dragged.
    Grabbing,
    /// Sends `all-scroll`: the content can scroll in any direction.
    AllScroll,
    /// Sends `col-resize`: a column can be resized horizontally.
    ColResize,
    /// Sends `row-resize`: a row can be resized vertically.
    RowResize,
    /// Sends `n-resize`: the top edge can be moved.
    NResize,
    /// Sends `e-resize`: the right edge can be moved.
    EResize,
    /// Sends `s-resize`: the bottom edge can be moved.
    SResize,
    /// Sends `w-resize`: the left edge can be moved.
    WResize,
    /// Sends `ne-resize`: the top-right corner can be moved.
    NeResize,
    /// Sends `nw-resize`: the top-left corner can be moved.
    NwResize,
    /// Sends `se-resize`: the bottom-right corner can be moved.
    SeResize,
    /// Sends `sw-resize`: the bottom-left corner can be moved.
    SwResize,
    /// Sends `ew-resize`: the item can be resized left or right.
    EwResize,
    /// Sends `ns-resize`: the item can be resized up or down.
    NsResize,
    /// Sends `nesw-resize`: the item can be resized along the diagonal from
    /// top-right to bottom-left.
    NeswResize,
    /// Sends `nwse-resize`: the item can be resized along the diagonal from
    /// top-left to bottom-right.
    NwseResize,
    /// Sends `zoom-in`: the content can be zoomed in.
    ZoomIn,
    /// Sends `zoom-out`: the content can be zoomed out.
    ZoomOut,
}

impl MousePointerStyle {
    const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Default => "default",
            Self::None => "none",
            Self::ContextMenu => "context-menu",
            Self::Help => "help",
            Self::Pointer => "pointer",
            Self::Progress => "progress",
            Self::Wait => "wait",
            Self::Cell => "cell",
            Self::Crosshair => "crosshair",
            Self::Text => "text",
            Self::VerticalText => "vertical-text",
            Self::Alias => "alias",
            Self::Copy => "copy",
            Self::Move => "move",
            Self::NoDrop => "no-drop",
            Self::NotAllowed => "not-allowed",
            Self::Grab => "grab",
            Self::Grabbing => "grabbing",
            Self::AllScroll => "all-scroll",
            Self::ColResize => "col-resize",
            Self::RowResize => "row-resize",
            Self::NResize => "n-resize",
            Self::EResize => "e-resize",
            Self::SResize => "s-resize",
            Self::WResize => "w-resize",
            Self::NeResize => "ne-resize",
            Self::NwResize => "nw-resize",
            Self::SeResize => "se-resize",
            Self::SwResize => "sw-resize",
            Self::EwResize => "ew-resize",
            Self::NsResize => "ns-resize",
            Self::NeswResize => "nesw-resize",
            Self::NwseResize => "nwse-resize",
            Self::ZoomIn => "zoom-in",
            Self::ZoomOut => "zoom-out",
        }
    }

    /// Return the upstream OpenTUI / OSC 22 name for this pointer style (for
    /// example `"default"`, `"pointer"`, or `"col-resize"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        self.name()
    }

    /// Parse an upstream OpenTUI / OSC 22 pointer style name.
    ///
    /// Returns `None` for any unrecognized string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "auto" => Some(Self::Auto),
            "default" => Some(Self::Default),
            "none" => Some(Self::None),
            "context-menu" => Some(Self::ContextMenu),
            "help" => Some(Self::Help),
            "pointer" => Some(Self::Pointer),
            "progress" => Some(Self::Progress),
            "wait" => Some(Self::Wait),
            "cell" => Some(Self::Cell),
            "crosshair" => Some(Self::Crosshair),
            "text" => Some(Self::Text),
            "vertical-text" => Some(Self::VerticalText),
            "alias" => Some(Self::Alias),
            "copy" => Some(Self::Copy),
            "move" => Some(Self::Move),
            "no-drop" => Some(Self::NoDrop),
            "not-allowed" => Some(Self::NotAllowed),
            "grab" => Some(Self::Grab),
            "grabbing" => Some(Self::Grabbing),
            "all-scroll" => Some(Self::AllScroll),
            "col-resize" => Some(Self::ColResize),
            "row-resize" => Some(Self::RowResize),
            "n-resize" => Some(Self::NResize),
            "e-resize" => Some(Self::EResize),
            "s-resize" => Some(Self::SResize),
            "w-resize" => Some(Self::WResize),
            "ne-resize" => Some(Self::NeResize),
            "nw-resize" => Some(Self::NwResize),
            "se-resize" => Some(Self::SeResize),
            "sw-resize" => Some(Self::SwResize),
            "ew-resize" => Some(Self::EwResize),
            "ns-resize" => Some(Self::NsResize),
            "nesw-resize" => Some(Self::NeswResize),
            "nwse-resize" => Some(Self::NwseResize),
            "zoom-in" => Some(Self::ZoomIn),
            "zoom-out" => Some(Self::ZoomOut),
            _ => None,
        }
    }
}

mod output;
mod output_ops;
mod restoration;
mod session;

/// Infer terminal theme mode with OpenTUI's exact eight-bit weighted threshold.
fn color_scheme_from_background(red: u16, green: u16, blue: u16) -> ColorScheme {
    let to_u8 = |channel: u16| (u64::from(channel) * 255 + 32_767) / 65_535;
    let weighted = to_u8(red) * 299 + to_u8(green) * 587 + to_u8(blue) * 114;
    if weighted > 128_000 {
        ColorScheme::Light
    } else {
        ColorScheme::Dark
    }
}

/// Chain the terminal restore in front of the panic hook already installed.
///
/// The hook is process-wide, so it is installed once however many terminals
/// exist. It restores nothing unless a terminal is armed at the time the panic
/// happens, which is what makes installing it unconditionally harmless.
fn install_panic_hook_once() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            suspend::restore_now();
            previous(info);
        }));
    });
}

/// Whether an I/O error from leaving raw mode or cleaning up a terminal
/// indicates a hung-up controlling terminal (`EIO` on Unix; `anomalyco/opentui`
/// PR #2194).
#[must_use]
pub fn is_hangup_restore_error(error: &io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::EIO)
    }
    #[cfg(not(unix))]
    {
        let _ = error;
        false
    }
}

/// Keep the first error of a sequence of steps that all have to run.
///
/// Used by [`Terminal::cleanup`], where a later restore step must not be
/// skipped because an earlier one failed, and the caller still has to learn
/// that something went wrong.
fn keep_first(slot: &mut Option<io::Error>, result: io::Result<()>) {
    if let Err(error) = result
        && slot.is_none()
    {
        *slot = Some(error);
    }
}

impl<W: Write> Drop for Terminal<W> {
    fn drop(&mut self) {
        if self.restore_on_drop {
            if let Err(error) = self.cleanup()
                && !is_hangup_restore_error(&error)
            {
                tracing::error!(%error, "terminal cleanup failed during drop");
            }
        } else if self.restore_armed {
            // Nothing is restored, but the signal handlers must not go on
            // restoring for a terminal that no longer exists.
            suspend::disarm();
            suspend::disarm_terminate();
        }
    }
}

#[cfg(test)]
impl<W: Write> Terminal<W> {
    /// Test-only entry point that drives the shared
    /// [`apply_responses_impl`](Self::apply_responses_impl) at a deterministic
    /// instant. Production callers go through `feed_capability_input` or
    /// `parse_response`, which always correlate against `Instant::now`.
    pub(crate) fn apply_responses_at(&mut self, responses: &[TerminalResponse], now: Instant) {
        self.apply_responses_impl(responses, now);
    }

    pub(crate) fn feed_capability_input_at(&mut self, bytes: &[u8], now: Instant) -> Vec<u8> {
        let scanned = self.queries.feed(bytes);
        self.apply_responses_impl(&scanned.responses, now);
        scanned.passthrough
    }

    /// Test-only constructor that lets a test pin the active probe window
    /// to a chosen deadline.
    pub(crate) fn open_probe_for_test(&mut self, kinds: &[ExpectedReply], deadline: Instant) {
        self.active_probe = Some(ActiveProbe::open(kinds, deadline));
    }

    /// Test-only check: is an active probe currently installed and open?
    pub(crate) fn active_probe_is_open(&self, now: Instant) -> bool {
        self.active_probe
            .as_ref()
            .is_some_and(|probe| probe.is_open(now))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pointer_style_tests {
    use super::MousePointerStyle;

    #[test]
    fn mouse_pointer_style_upstream_names_round_trip_and_reject_unknown() {
        let all = [
            MousePointerStyle::Auto,
            MousePointerStyle::Default,
            MousePointerStyle::None,
            MousePointerStyle::ContextMenu,
            MousePointerStyle::Help,
            MousePointerStyle::Pointer,
            MousePointerStyle::Progress,
            MousePointerStyle::Wait,
            MousePointerStyle::Cell,
            MousePointerStyle::Crosshair,
            MousePointerStyle::Text,
            MousePointerStyle::VerticalText,
            MousePointerStyle::Alias,
            MousePointerStyle::Copy,
            MousePointerStyle::Move,
            MousePointerStyle::NoDrop,
            MousePointerStyle::NotAllowed,
            MousePointerStyle::Grab,
            MousePointerStyle::Grabbing,
            MousePointerStyle::AllScroll,
            MousePointerStyle::ColResize,
            MousePointerStyle::RowResize,
            MousePointerStyle::NResize,
            MousePointerStyle::EResize,
            MousePointerStyle::SResize,
            MousePointerStyle::WResize,
            MousePointerStyle::NeResize,
            MousePointerStyle::NwResize,
            MousePointerStyle::SeResize,
            MousePointerStyle::SwResize,
            MousePointerStyle::EwResize,
            MousePointerStyle::NsResize,
            MousePointerStyle::NeswResize,
            MousePointerStyle::NwseResize,
            MousePointerStyle::ZoomIn,
            MousePointerStyle::ZoomOut,
        ];
        assert_eq!(all.len(), 36);
        for style in all {
            let name = style.as_upstream_name();
            assert_eq!(MousePointerStyle::from_upstream_name(name), Some(style));
        }

        // Negative controls: invalid or wrongly cased names return None.
        assert_eq!(MousePointerStyle::from_upstream_name("hand"), None);
        assert_eq!(MousePointerStyle::from_upstream_name("Pointer"), None);
        assert_eq!(MousePointerStyle::from_upstream_name("col_resize"), None);
        assert_eq!(MousePointerStyle::from_upstream_name(""), None);
    }
}

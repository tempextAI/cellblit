//! Upstream-shaped terminal capability enums and boundary records.

use super::Capabilities;
use crate::terminal::{Osc52Support, ProfileContext, TerminalProfile, graphics};
use crate::unicode::WidthMethod;

/// Color support level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColorSupport {
    /// No color support.
    #[default]
    None,
    /// 16 colors (basic ANSI).
    Basic,
    /// 256 colors.
    Extended,
    /// True color (16 million colors).
    TrueColor,
}

/// The light or dark scheme the terminal last reported.
///
/// Upstream evidence: anomalyco/opentui #513. The terminal only reports this
/// while mode 2031 is set (see
/// [`Terminal::enable_color_scheme_updates`](crate::terminal::Terminal::enable_color_scheme_updates)),
/// and terminals that do not implement the mode never answer, so
/// [`Unknown`](ColorScheme::Unknown) is the honest starting value rather than
/// a guess at the user's theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    /// The terminal has not reported a scheme.
    #[default]
    Unknown,
    /// The terminal reported a dark scheme (`CSI ? 997 ; 1 n`).
    Dark,
    /// The terminal reported a light scheme (`CSI ? 997 ; 2 n`).
    Light,
}

/// Known terminal theme polarity without the unknown state.
///
/// Mirrors upstream `ThemeMode` (`types.ts:32`). [`ColorScheme::theme_mode`]
/// maps [`ColorScheme::Unknown`] to `None`, matching upstream `null`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemeMode {
    /// Dark color scheme (upstream `"dark"`).
    Dark,
    /// Light color scheme (upstream `"light"`).
    Light,
}

impl ThemeMode {
    /// Return the upstream OpenTUI boundary name (`"dark"` or `"light"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    /// Parse an upstream OpenTUI theme mode name (`"dark"` or `"light"`).
    ///
    /// Returns `None` for any other string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

impl From<ThemeMode> for ColorScheme {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::Dark,
            ThemeMode::Light => Self::Light,
        }
    }
}

impl ColorScheme {
    /// Convert this scheme to upstream [`ThemeMode`], or `None` when unknown.
    #[must_use]
    pub const fn theme_mode(self) -> Option<ThemeMode> {
        match self {
            Self::Unknown => None,
            Self::Dark => Some(ThemeMode::Dark),
            Self::Light => Some(ThemeMode::Light),
        }
    }

    /// Return the upstream OpenTUI boundary name, or `None` while unknown.
    #[must_use]
    pub const fn as_upstream_name(self) -> Option<&'static str> {
        match self {
            Self::Unknown => None,
            Self::Dark => Some("dark"),
            Self::Light => Some("light"),
        }
    }

    /// Parse an upstream OpenTUI theme mode name into a [`ColorScheme`].
    ///
    /// Returns `None` for unrecognized strings rather than guessing.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        ThemeMode::from_upstream_name(name).map(Self::from)
    }
}

/// Corner where a debug overlay anchors.
///
/// Mirrors upstream `DebugOverlayCorner` (`types.ts:92`). Numeric discriminants
/// match upstream (`0..=3`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[repr(u8)]
pub enum DebugOverlayCorner {
    /// Top-left corner (upstream `DebugOverlayCorner.topLeft = 0`).
    #[default]
    TopLeft = 0,
    /// Top-right corner (upstream `DebugOverlayCorner.topRight = 1`).
    TopRight = 1,
    /// Bottom-left corner (upstream `DebugOverlayCorner.bottomLeft = 2`).
    BottomLeft = 2,
    /// Bottom-right corner (upstream `DebugOverlayCorner.bottomRight = 3`).
    BottomRight = 3,
}

impl DebugOverlayCorner {
    /// Return the upstream numeric value (`0`, `1`, `2`, or `3`).
    #[must_use]
    pub const fn value(self) -> u8 {
        self as u8
    }

    /// Convert an upstream numeric value (`0..=3`) into a corner, or `None` for
    /// any other value.
    #[must_use]
    pub const fn from_value(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::TopLeft),
            1 => Some(Self::TopRight),
            2 => Some(Self::BottomLeft),
            3 => Some(Self::BottomRight),
            _ => None,
        }
    }

    /// Return the canonical upstream member name (`"topLeft"`, `"topRight"`,
    /// `"bottomLeft"`, or `"bottomRight"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        match self {
            Self::TopLeft => "topLeft",
            Self::TopRight => "topRight",
            Self::BottomLeft => "bottomLeft",
            Self::BottomRight => "bottomRight",
        }
    }

    /// Parse an upstream corner name in camelCase (`"topLeft"`) or kebab-case
    /// (`"top-left"`).
    ///
    /// Returns `None` for any other string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "topLeft" | "top-left" => Some(Self::TopLeft),
            "topRight" | "top-right" => Some(Self::TopRight),
            "bottomLeft" | "bottom-left" => Some(Self::BottomLeft),
            "bottomRight" | "bottom-right" => Some(Self::BottomRight),
            _ => None,
        }
    }
}

/// Terminal multiplexer running between the application and the outer terminal.
///
/// Mirrors upstream `TerminalMultiplexer` (`types.ts:106`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TerminalMultiplexer {
    /// No multiplexer detected (upstream `"none"`).
    #[default]
    None,
    /// Running inside tmux (upstream `"tmux"`).
    Tmux,
    /// Running inside GNU Screen (upstream `"screen"`).
    Screen,
    /// Running inside Zellij (upstream `"zellij"`).
    Zellij,
    /// Multiplexer state could not be determined (upstream `"unknown"`).
    Unknown,
}

impl TerminalMultiplexer {
    /// Return the upstream OpenTUI boundary name (`"none"`, `"tmux"`,
    /// `"screen"`, `"zellij"`, or `"unknown"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Tmux => "tmux",
            Self::Screen => "screen",
            Self::Zellij => "zellij",
            Self::Unknown => "unknown",
        }
    }

    /// Parse an upstream OpenTUI multiplexer name.
    ///
    /// Returns `None` for any other string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "none" => Some(Self::None),
            "tmux" => Some(Self::Tmux),
            "screen" => Some(Self::Screen),
            "zellij" => Some(Self::Zellij),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// Tri-state support level for a terminal capability.
///
/// Mirrors upstream `TerminalCapabilityState` (`types.ts:107`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TerminalCapabilityState {
    /// Support has neither been confirmed nor denied (upstream `"unknown"`).
    #[default]
    Unknown,
    /// Capability is supported (upstream `"supported"`).
    Supported,
    /// Capability is unsupported or denied (upstream `"unsupported"`).
    Unsupported,
}

impl TerminalCapabilityState {
    /// Return the upstream OpenTUI boundary name (`"unknown"`, `"supported"`,
    /// or `"unsupported"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Supported => "supported",
            Self::Unsupported => "unsupported",
        }
    }

    /// Parse an upstream OpenTUI capability state name.
    ///
    /// Returns `None` for any other string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "unknown" => Some(Self::Unknown),
            "supported" => Some(Self::Supported),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }

    /// Convert a boolean capability flag into [`Supported`](Self::Supported) or
    /// [`Unsupported`](Self::Unsupported).
    #[must_use]
    pub const fn from_bool(supported: bool) -> Self {
        if supported {
            Self::Supported
        } else {
            Self::Unsupported
        }
    }
}

impl From<Osc52Support> for TerminalCapabilityState {
    fn from(support: Osc52Support) -> Self {
        match support {
            Osc52Support::Unknown => Self::Unknown,
            Osc52Support::Supported => Self::Supported,
            Osc52Support::Unsupported => Self::Unsupported,
        }
    }
}

impl From<TerminalCapabilityState> for Osc52Support {
    fn from(state: TerminalCapabilityState) -> Self {
        match state {
            TerminalCapabilityState::Unknown => Self::Unknown,
            TerminalCapabilityState::Supported => Self::Supported,
            TerminalCapabilityState::Unsupported => Self::Unsupported,
        }
    }
}

/// Boundary enum for terminal image rendering protocols.
///
/// Mirrors upstream `ImageRenderProtocol` (`types.ts:108`) and adds
/// [`ITerm2`](Self::ITerm2) for OSC 1337 inline image support.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageRenderProtocol {
    /// No image rendering protocol available (upstream `"none"`).
    #[default]
    None,
    /// Unicode half-block / quadrant-block cell fallback (upstream `"halfblock"`).
    HalfBlock,
    /// Kitty graphics protocol (upstream `"kitty"`).
    Kitty,
    /// DEC Sixel graphics protocol (upstream `"sixel"`).
    Sixel,
    /// iTerm2 OSC 1337 inline image protocol (upstream `"iterm2"`).
    ITerm2,
}

impl ImageRenderProtocol {
    /// Return the upstream OpenTUI boundary name (`"none"`, `"halfblock"`,
    /// `"kitty"`, `"sixel"`, or `"iterm2"`).
    #[must_use]
    pub const fn as_upstream_name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::HalfBlock => "halfblock",
            Self::Kitty => "kitty",
            Self::Sixel => "sixel",
            Self::ITerm2 => "iterm2",
        }
    }

    /// Parse an upstream image protocol name.
    ///
    /// Accepts `"halfblock"`, `"half-block"`, and `"blocks"` for
    /// [`HalfBlock`](Self::HalfBlock). Returns `None` for any other string.
    #[must_use]
    pub fn from_upstream_name(name: &str) -> Option<Self> {
        match name {
            "none" => Some(Self::None),
            "halfblock" | "half-block" | "blocks" => Some(Self::HalfBlock),
            "kitty" => Some(Self::Kitty),
            "sixel" => Some(Self::Sixel),
            "iterm2" => Some(Self::ITerm2),
            _ => None,
        }
    }

    /// Convert to the low-level graphics encoder [`Protocol`](graphics::Protocol)
    /// when a dedicated terminal graphics protocol is selected.
    ///
    /// Returns `None` for [`None`](Self::None) and [`HalfBlock`](Self::HalfBlock).
    #[must_use]
    pub const fn to_graphics_protocol(self) -> Option<graphics::Protocol> {
        match self {
            Self::Kitty => Some(graphics::Protocol::Kitty),
            Self::Sixel => Some(graphics::Protocol::Sixel),
            Self::ITerm2 => Some(graphics::Protocol::Iterm2),
            Self::None | Self::HalfBlock => None,
        }
    }

    /// Select the highest-priority image render protocol supported by `caps`.
    ///
    /// Outside tmux, prefers [`Kitty`](Self::Kitty), then [`Sixel`](Self::Sixel),
    /// then [`ITerm2`](Self::ITerm2) (also gated off inside GNU Screen). When no
    /// native graphics protocol is available, falls back to
    /// [`HalfBlock`](Self::HalfBlock) if Unicode is enabled, or [`None`](Self::None).
    #[must_use]
    pub const fn from_capabilities(caps: &Capabilities) -> Self {
        if !caps.tmux && caps.kitty_graphics && !caps.xterm_js {
            Self::Kitty
        } else if !caps.tmux && caps.sixel {
            Self::Sixel
        } else if !caps.tmux && !caps.screen && caps.iterm2_images {
            Self::ITerm2
        } else if caps.unicode {
            Self::HalfBlock
        } else {
            Self::None
        }
    }
}

impl From<graphics::Protocol> for ImageRenderProtocol {
    fn from(protocol: graphics::Protocol) -> Self {
        match protocol {
            graphics::Protocol::Kitty => Self::Kitty,
            graphics::Protocol::Sixel => Self::Sixel,
            graphics::Protocol::Iterm2 => Self::ITerm2,
        }
    }
}

/// Return the upstream boundary name for a [`WidthMethod`].
///
/// Maps `WcWidth` to `"wcwidth"`, `Unicode` to `"unicode"`, `UnicodeWide` to
/// `"unicode-wide"`, and Rust's `NoZwj` extension to `"no-zwj"`.
#[must_use]
pub const fn width_method_upstream_name(method: WidthMethod) -> &'static str {
    match method {
        WidthMethod::WcWidth => "wcwidth",
        WidthMethod::Unicode => "unicode",
        WidthMethod::UnicodeWide => "unicode-wide",
        WidthMethod::NoZwj => "no-zwj",
    }
}

/// Parse an upstream boundary name into a [`WidthMethod`].
///
/// Accepts `"wcwidth"`, `"unicode"`, `"unicode-wide"`, and `"no-zwj"` (plus
/// `"no_zwj"`). Returns `None` for any other string.
#[must_use]
pub fn width_method_from_upstream_name(name: &str) -> Option<WidthMethod> {
    match name {
        "wcwidth" => Some(WidthMethod::WcWidth),
        "unicode" => Some(WidthMethod::Unicode),
        "unicode-wide" => Some(WidthMethod::UnicodeWide),
        "no-zwj" | "no_zwj" => Some(WidthMethod::NoZwj),
        _ => None,
    }
}

/// Maximum byte length upstream keeps for [`TerminalInfo::name`].
const TERMINAL_NAME_MAX_BYTES: usize = 64;

/// Maximum byte length upstream keeps for [`TerminalInfo::version`].
const TERMINAL_VERSION_MAX_BYTES: usize = 32;

/// Truncate `value` to at most `max_bytes` bytes on a valid UTF-8 boundary.
fn truncate_utf8(value: &str, max_bytes: usize) -> String {
    let end = value.floor_char_boundary(max_bytes);
    value.get(..end).unwrap_or_default().to_owned()
}

/// Terminal identity record.
///
/// Mirrors upstream `TerminalInfo` (`types.ts:110-114`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TerminalInfo {
    /// Terminal name (for example `"kitty"` or `"xterm-256color"`); empty when unknown.
    pub name: String,
    /// Terminal version string; empty when unknown.
    pub version: String,
    /// Whether an `XTVERSION` reply supplied the identity rather than environment variables.
    pub from_xtversion: bool,
}

impl TerminalInfo {
    /// Create a [`TerminalInfo`] record, bounding `name` to 64 UTF-8 bytes and
    /// `version` to 32 UTF-8 bytes.
    #[must_use]
    pub fn new(name: &str, version: &str, from_xtversion: bool) -> Self {
        Self {
            name: truncate_utf8(name, TERMINAL_NAME_MAX_BYTES),
            version: truncate_utf8(version, TERMINAL_VERSION_MAX_BYTES),
            from_xtversion,
        }
    }

    /// Build a [`TerminalInfo`] record from an `XTVERSION` reply name and version.
    ///
    /// Sets [`from_xtversion`](Self::from_xtversion) to `true` when `name` is
    /// non-empty, and `false` for an empty reply.
    #[must_use]
    pub fn from_xtversion_reply(name: &str, version: &str) -> Self {
        let trimmed_name = name.trim();
        let trimmed_version = version.trim();
        if trimmed_name.is_empty() {
            return Self::default();
        }
        Self::new(trimmed_name, trimmed_version, true)
    }

    /// Build a [`TerminalInfo`] record from a [`TerminalProfile`].
    ///
    /// Marks [`from_xtversion`](Self::from_xtversion) as `true` only when the
    /// profile context is [`ProfileContext::Probed`]
    /// and a non-empty terminal name was reported.
    #[must_use]
    pub fn from_profile(profile: &TerminalProfile) -> Self {
        let name = profile
            .terminal_name
            .as_value()
            .map_or_else(String::new, |v| truncate_utf8(v, TERMINAL_NAME_MAX_BYTES));
        let version = profile
            .terminal_version
            .as_value()
            .map_or_else(String::new, |v| {
                truncate_utf8(v, TERMINAL_VERSION_MAX_BYTES)
            });
        let from_xtversion = profile.context == ProfileContext::Probed && !name.is_empty();
        Self {
            name,
            version,
            from_xtversion,
        }
    }
}

/// Upstream-shaped terminal capability snapshot built from [`Capabilities`].
///
/// Mirrors upstream `TerminalCapabilities` (`types.ts:116-139`) while leaving
/// [`Capabilities`] untouched as the crate's native capability struct.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TerminalCapabilities {
    /// Kitty keyboard protocol support.
    pub kitty_keyboard: bool,
    /// Kitty graphics protocol support.
    pub kitty_graphics: bool,
    /// 24-bit true color support (`Capabilities::has_true_color`).
    pub rgb: bool,
    /// 256-color palette support (`Capabilities::has_256_colors`).
    pub ansi256: bool,
    /// Active width calculation method (`Capabilities::width_method`).
    pub unicode: WidthMethod,
    /// SGR pixel mouse reporting support.
    pub sgr_pixels: bool,
    /// Dynamic color-scheme update notifications (mode 2031).
    pub color_scheme_updates: bool,
    /// Explicit width reporting support.
    pub explicit_width: bool,
    /// Scaled text support.
    pub scaled_text: bool,
    /// Sixel graphics support.
    pub sixel: bool,
    /// Focus reporting support (`Capabilities::focus`).
    pub focus_tracking: bool,
    /// Synchronized output support (`Capabilities::sync_output`).
    pub sync: bool,
    /// Bracketed paste mode support.
    pub bracketed_paste: bool,
    /// OSC 8 hyperlink support.
    pub hyperlinks: bool,
    /// Whether the terminal activates OSC 8 hyperlinks on plain left-click even
    /// while mouse capture is enabled (upstream issue #2309).
    pub plain_click_hyperlinks: bool,
    /// OSC 52 clipboard write support.
    pub osc52: bool,
    /// Tri-state OSC 52 probe status.
    pub osc52_support: TerminalCapabilityState,
    /// Desktop notification support.
    pub notifications: bool,
    /// Explicit cursor positioning support (DECCRA).
    pub explicit_cursor_positioning: bool,
    /// Process is running inside a remote shell session (SSH or mosh).
    pub remote: bool,
    /// Multiplexer between the application and the outer terminal.
    pub multiplexer: TerminalMultiplexer,
    /// Highest-priority image render protocol (reviewed head `32d67005`).
    pub image_protocol: ImageRenderProtocol,
    /// Terminal identity record.
    pub terminal: TerminalInfo,
}

impl TerminalCapabilities {
    /// Override [`osc52_support`](Self::osc52_support) with an explicit probe
    /// result (for example from [`Terminal::osc52_support`](crate::terminal::Terminal)).
    #[must_use]
    pub fn with_osc52_support(mut self, support: TerminalCapabilityState) -> Self {
        self.osc52_support = support;
        self
    }

    /// Override [`terminal`](Self::terminal) with an explicit [`TerminalInfo`]
    /// record (for example from [`TerminalInfo::from_profile`]).
    #[must_use]
    pub fn with_terminal_info(mut self, terminal: TerminalInfo) -> Self {
        self.terminal = terminal;
        self
    }
}

impl From<&Capabilities> for TerminalCapabilities {
    fn from(caps: &Capabilities) -> Self {
        Self {
            kitty_keyboard: caps.kitty_keyboard,
            kitty_graphics: caps.kitty_graphics,
            rgb: caps.has_true_color(),
            ansi256: caps.has_256_colors(),
            unicode: caps.width_method,
            sgr_pixels: caps.sgr_pixels,
            color_scheme_updates: caps.color_scheme_updates,
            explicit_width: caps.explicit_width,
            scaled_text: caps.scaled_text,
            sixel: caps.sixel,
            focus_tracking: caps.focus,
            sync: caps.sync_output,
            bracketed_paste: caps.bracketed_paste,
            hyperlinks: caps.hyperlinks,
            plain_click_hyperlinks: caps.plain_click_hyperlinks,
            osc52: caps.osc52,
            osc52_support: caps.capability_state("osc52"),
            notifications: caps.notifications,
            explicit_cursor_positioning: caps.explicit_cursor_positioning,
            remote: caps.remote,
            multiplexer: caps.multiplexer(),
            image_protocol: caps.image_render_protocol(),
            terminal: caps.to_terminal_info(),
        }
    }
}

use super::{Capabilities, ColorSupport, EnvHints, WidthMethod, env, is_genterm, is_rex};

/// `OPENTUI_FORCE_TRUECOLOR`: `1` or `true` forces 24-bit color output even
/// inside GNU screen or under `NO_COLOR` (GH #69 / upstream PR #1967).
pub(super) fn forced_truecolor() -> bool {
    forced_truecolor_from(&|name| env::var(name).ok())
}

pub(super) fn forced_truecolor_from<F>(lookup: &F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    env_flag_true_from(lookup, "OPENTUI_FORCE_TRUECOLOR")
}

/// `OPENTUI_FORCE_WCWIDTH`, `OPENTUI_FORCE_UNICODE`, and `OPENTUI_FORCE_NO_ZWJ`
/// (alias `OPENTUI_FORCE_NOZWJ`): force the width calculation method above
/// every query and environment hint (GH #61 / upstream PR #1920).
///
/// Upstream OpenTUI's two modes map onto `cellblit`'s [`WidthMethod`]
/// variants as follows:
/// - Upstream `"unicode"` (mode 2027 grapheme clustering, East Asian Ambiguous
///   width 1) -> [`WidthMethod::WcWidth`].
/// - Upstream `"wcwidth"` (no mode 2027 / ZWJ sequences split into component
///   widths, East Asian Ambiguous width 1) -> [`WidthMethod::NoZwj`].
/// - Upstream `"unicode-wide"` (Ghostty 1.3+) -> [`WidthMethod::UnicodeWide`].
///
/// [`WidthMethod::Unicode`] uses `width_cjk` (East Asian Ambiguous = 2, which
/// doubles box-drawing, block elements, and UI punctuation) and is NEVER
/// auto-detected or forced by these upstream flags; callers who explicitly want
/// CJK ambiguous width 2 call `unicode::set_width_method(WidthMethod::Unicode)`.
pub(super) fn forced_width_method() -> Option<WidthMethod> {
    forced_width_method_from(&|name| env::var(name).ok())
}

pub(super) fn forced_width_method_from<F>(lookup: &F) -> Option<WidthMethod>
where
    F: Fn(&str) -> Option<String>,
{
    if env_flag_true_from(lookup, "OPENTUI_FORCE_WCWIDTH") {
        Some(WidthMethod::NoZwj)
    } else if env_flag_true_from(lookup, "OPENTUI_FORCE_UNICODE") {
        Some(WidthMethod::WcWidth)
    } else if env_flag_true_from(lookup, "OPENTUI_FORCE_NO_ZWJ")
        || env_flag_true_from(lookup, "OPENTUI_FORCE_NOZWJ")
    {
        Some(WidthMethod::NoZwj)
    } else {
        None
    }
}

fn env_flag_true_from<F>(lookup: &F, name: &str) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    lookup(name).is_some_and(|v| {
        let trimmed = v.trim();
        trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
    })
}

fn parse_leading_major_minor(version: &str) -> Option<(u32, u32)> {
    let trimmed = version.trim().trim_start_matches(['(', 'v', 'V']);
    let mut parts = trimmed.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor_raw = parts.next()?;
    let minor_digits: String = minor_raw.chars().take_while(char::is_ascii_digit).collect();
    if minor_digits.is_empty() {
        return None;
    }
    let minor: u32 = minor_digits.parse().ok()?;
    Some((major, minor))
}

fn is_wcwidth_term(term_lower: &str) -> bool {
    term_lower == "st"
        || term_lower.starts_with("st-")
        || term_lower.contains("rxvt")
        || term_lower == "linux"
        || term_lower.starts_with("vt100")
        || term_lower.starts_with("vt220")
        || term_lower == "dumb"
}

fn is_unicode_term(term_lower: &str) -> bool {
    ["kitty", "wezterm", "foot", "alacritty", "contour", "rio"]
        .iter()
        .any(|known| term_lower.contains(known))
        || is_rex_term(term_lower)
}

fn is_unicode_term_program(program_lower: &str) -> bool {
    [
        "kitty",
        "wezterm",
        "foot",
        "alacritty",
        "iterm",
        "genterm",
        "contour",
        "rio",
        "rex",
        "vscode",
        "zed",
    ]
    .iter()
    .any(|known| program_lower == *known || program_lower.contains(known))
}

fn is_rex_term(term: &str) -> bool {
    term.eq_ignore_ascii_case("rex") || term.eq_ignore_ascii_case("xterm-rex")
}

fn is_rex_xtversion_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "rex"
        || lower.starts_with("rex ")
        || lower.starts_with("rex/")
        || lower.starts_with("rex(")
}

fn is_truecolor_xtversion_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("apple_terminal") {
        return false;
    }
    [
        "ghostty", "wezterm", "foot", "xterm", "iterm2", "iterm", "tmux",
    ]
    .iter()
    .any(|known| lower.contains(known))
}

impl Capabilities {
    pub(super) fn detect_color(hints: &EnvHints) -> ColorSupport {
        if hints.force_truecolor {
            return ColorSupport::TrueColor;
        }
        // Respect https://no-color.org/ (upstream issue #2284): non-empty
        // NO_COLOR suppresses ANSI color output unless explicitly overridden.
        if hints.no_color {
            return ColorSupport::None;
        }

        // Terminal.app has no true color at any version, so it is denied
        // before any promoting signal is read. It sets no COLORTERM itself and
        // a plain launch would already land on Extended below; the case that
        // needs this check is a COLORTERM=truecolor inherited from a shell
        // profile, which would otherwise promote it to a depth it cannot
        // render.
        if hints.term_program.eq_ignore_ascii_case("Apple_Terminal") {
            return if hints.term.contains("256") {
                ColorSupport::Extended
            } else {
                ColorSupport::Basic
            };
        }

        // GH #69 (upstream PR #1967 / #1982): GNU screen drops 24-bit SGR
        // unless truecolor is explicitly enabled, so ignore COLORTERM and
        // WT_SESSION and stay at 256-color SGR unless OPENTUI_FORCE_TRUECOLOR.
        if hints.screen {
            return ColorSupport::Extended;
        }

        // Check for explicit true color support
        if hints.colorterm.eq_ignore_ascii_case("truecolor")
            || hints.colorterm.eq_ignore_ascii_case("24bit")
        {
            return ColorSupport::TrueColor;
        }

        // Check term for true color indicators
        if hints.term.contains("24bit") || hints.term.contains("truecolor") {
            return ColorSupport::TrueColor;
        }

        // Known true color terminals
        let truecolor_terms = ["alacritty", "kitty", "wezterm", "ghostty", "foot"];

        if hints.wt_session
            || truecolor_terms.iter().any(|t| hints.term.contains(t))
            || truecolor_terms.iter().any(|t| {
                hints.term_program.eq_ignore_ascii_case(t) || hints.term_program.contains(t)
            })
        {
            return ColorSupport::TrueColor;
        }

        // 256 color
        if hints.term.contains("256") {
            return ColorSupport::Extended;
        }

        // Basic color
        if hints.term.starts_with("xterm")
            || hints.term.starts_with("screen")
            || hints.term.starts_with("tmux")
            || hints.term.starts_with("vt100")
        {
            return ColorSupport::Basic;
        }

        // Assume basic color if TERM is set
        if !hints.term.is_empty() {
            return ColorSupport::Basic;
        }

        ColorSupport::None
    }

    /// Record a reply that says the terminal draws kitty graphics: a Kitty
    /// graphics query reply, or an XTVERSION name of kitty or GenTerm.
    ///
    /// Ignored inside tmux. tmux answers the queries it implements for
    /// itself, and a reply passed through it carries no pane identity, so no
    /// reply describes the terminal that would draw an image. Upstream
    /// parity: anomalyco/opentui 0450fadc (#1460). Every reply path goes
    /// through here so the tmux rule has one home.
    pub(crate) fn apply_kitty_graphics_reply(&mut self) {
        if !self.tmux {
            self.kitty_graphics = true;
        }
    }

    /// Decline Ghostty's `unicode-wide` width method when an XTVERSION reply
    /// names another terminal: the environment said Ghostty, and the terminal
    /// itself says otherwise.
    pub(crate) fn apply_xtversion_name(&mut self, name: &str) {
        if !name.eq_ignore_ascii_case("ghostty") && self.width_method == WidthMethod::UnicodeWide {
            self.width_method = WidthMethod::default();
        }
    }

    /// Apply shared XTVERSION capability promotions (GH #42 Rex hyperlinks,
    /// GH #61 width method, GH #65 24-bit color promotion, and GH #69
    /// tmux-vs-screen resolution).
    pub(crate) fn apply_xtversion_capabilities_with_version(
        &mut self,
        name: &str,
        version: &str,
        update_width: bool,
    ) {
        if update_width {
            self.apply_xtversion_name(name);
        } else if !name.eq_ignore_ascii_case("ghostty")
            && self.width_method == WidthMethod::UnicodeWide
        {
            // DECRPM 2027 already confirmed Unicode grapheme support; decline
            // Ghostty-only UnicodeWide without downgrading to NoZwj.
            self.width_method = WidthMethod::WcWidth;
        }
        let base_name = name.split('(').next().unwrap_or(name);
        if base_name.eq_ignore_ascii_case("xterm.js") {
            self.xterm_js = true;
        }
        // JetBrains 2026.3+ reworked terminal uses libghostty (XTVERSION
        // `ghostty ...` with `TERMINAL_EMULATOR=JetBrains-JediTerm`) and opens
        // OSC 8 links on plain left-click even under mouse capture (issue #2309).
        if self.jetbrains_jediterm && base_name.eq_ignore_ascii_case("ghostty") {
            self.plain_click_hyperlinks = true;
        }
        if name.to_ascii_lowercase().contains("tmux") {
            self.screen = false;
            self.tmux = true;
        }
        if is_rex_xtversion_name(name) {
            self.hyperlinks = true;
        }
        if is_truecolor_xtversion_name(name)
            && ((!self.screen && !self.no_color) || forced_truecolor())
        {
            self.color = ColorSupport::TrueColor;
        }
        if update_width {
            self.apply_xtversion_width(name, version);
        }
    }

    /// Apply a DECRPM private mode report (`CSI ? mode ; value $ y`).
    ///
    /// Mode 2027 (Unicode grapheme clusters) outranks XTVERSION and environment
    /// heuristics, while `OPENTUI_FORCE_*` and GNU Screen outrank mode 2027
    /// (GH #61 / upstream PR #1920). Never selects [`WidthMethod::Unicode`]
    /// (`width_cjk`, East Asian Ambiguous = 2): supported mode 2027 selects
    /// [`WidthMethod::WcWidth`] (narrow ambiguous = 1 with UAX #29 ZWJ
    /// clustering), and unsupported mode 2027 selects [`WidthMethod::NoZwj`].
    pub(crate) fn apply_decrpm(&mut self, mode: u16, value: u8) {
        if mode == 1004 {
            if matches!(value, 1..=3) {
                self.focus = true;
            }
            return;
        }
        if mode == 2026 {
            match value {
                1..=3 => {
                    self.sync_output_confirmed = true;
                    self.sync_output_denied = false;
                    if !(self.tmux || self.screen || self.zellij) {
                        self.sync_output = true;
                    }
                }
                0 | 4 => {
                    self.sync_output_confirmed = false;
                    self.sync_output_denied = true;
                    self.sync_output = false;
                }
                _ => {}
            }
            return;
        }
        if mode != 2027 {
            return;
        }
        if let Some(forced) = forced_width_method() {
            self.width_method = forced;
            return;
        }
        if self.screen {
            self.width_method = WidthMethod::NoZwj;
            return;
        }
        match value {
            1..=3 => {
                if self.width_method != WidthMethod::UnicodeWide {
                    self.width_method = WidthMethod::WcWidth;
                }
            }
            0 | 4 => {
                self.width_method = WidthMethod::NoZwj;
            }
            _ => {}
        }
    }

    /// Choose width method from an XTVERSION reply when neither
    /// `OPENTUI_FORCE_*`, GNU Screen, nor DECRPM 2027 has settled it (GH #61).
    pub(super) fn apply_xtversion_width(&mut self, name: &str, version: &str) {
        if let Some(forced) = forced_width_method() {
            self.width_method = forced;
            return;
        }
        if self.screen {
            self.width_method = WidthMethod::NoZwj;
            return;
        }
        let lower = name.trim().to_ascii_lowercase();
        if lower.contains("tmux") {
            let ver = if version.is_empty() {
                lower.split_whitespace().nth(1).unwrap_or("")
            } else {
                version
            };
            self.width_method = if parse_leading_major_minor(ver).is_some_and(|v| v >= (3, 6)) {
                WidthMethod::WcWidth
            } else {
                WidthMethod::NoZwj
            };
            return;
        }
        if lower.contains("ghostty") {
            self.width_method = if ghostty_wide_grapheme_widths(version) {
                WidthMethod::UnicodeWide
            } else {
                WidthMethod::WcWidth
            };
            return;
        }
        if is_unicode_term_program(&lower) {
            self.width_method = WidthMethod::WcWidth;
        } else if lower.contains("xterm")
            || lower.contains("apple_terminal")
            || lower.contains("rxvt")
            || lower.contains("screen")
        {
            self.width_method = WidthMethod::NoZwj;
        }
    }

    /// Promote to 24-bit color on a positive XTGETTCAP `RGB`/`Tc` reply when
    /// not capped inside GNU screen or suppressed by `NO_COLOR` (GH #65 / #69 / #2284).
    pub(crate) fn apply_truecolor_reply(&mut self) {
        if (!self.screen && !self.no_color) || forced_truecolor() {
            self.color = ColorSupport::TrueColor;
        }
    }

    /// Select initial width method with upstream #1920 precedence:
    /// `OPENTUI_FORCE_*` > multiplexer > `TERM` > inherited `TERM_PROGRAM`.
    ///
    /// Never returns [`WidthMethod::Unicode`] (`width_cjk`, East Asian
    /// Ambiguous = 2): modern grapheme-capable terminals get
    /// [`WidthMethod::WcWidth`] (or [`WidthMethod::UnicodeWide`] on Ghostty
    /// 1.3+), and multiplexers or legacy non-ZWJ terminals get
    /// [`WidthMethod::NoZwj`].
    pub(super) fn detect_width_method(hints: &EnvHints) -> WidthMethod {
        if let Some(forced) = hints.force_width_method {
            return forced;
        }
        if hints.tmux || hints.zellij || hints.screen {
            return WidthMethod::NoZwj;
        }
        let term_lower = hints.term.to_ascii_lowercase();
        if is_wcwidth_term(&term_lower) {
            return WidthMethod::NoZwj;
        }
        if term_lower.contains("ghostty") {
            return if !hints.ssh
                && hints.term_program.eq_ignore_ascii_case("ghostty")
                && ghostty_wide_grapheme_widths(&hints.term_program_version)
            {
                WidthMethod::UnicodeWide
            } else {
                WidthMethod::WcWidth
            };
        }
        if is_unicode_term(&term_lower) {
            return WidthMethod::WcWidth;
        }
        if hints.term_program.eq_ignore_ascii_case("Apple_Terminal") {
            return WidthMethod::NoZwj;
        }
        if !hints.ssh && hints.term_program.eq_ignore_ascii_case("ghostty") {
            return if ghostty_wide_grapheme_widths(&hints.term_program_version) {
                WidthMethod::UnicodeWide
            } else {
                WidthMethod::WcWidth
            };
        }
        let program_lower = hints.term_program.to_ascii_lowercase();
        if (!hints.ssh || hints.genterm_env) && is_unicode_term_program(&program_lower) {
            return WidthMethod::WcWidth;
        }
        WidthMethod::default()
    }

    /// Whether the environment names a terminal that draws styled and
    /// coloured underlines (SGR `4:n` and `58`).
    ///
    /// Named terminals only: kitty, ghostty, WezTerm, foot, Alacritty, VTE
    /// 0.52 and later (GNOME Terminal and its relatives), the VS Code
    /// terminal (xterm.js), and a GenTerm pane. GenTerm draws all five
    /// underline styles and parses SGR `58` but draws the line in the text
    /// colour (matching terminal cell-grid semantics). tmux, zellij and
    /// remote sessions stay off: the multiplexer or the far terminal may not
    /// pass the colon form through.
    pub(super) fn detect_styled_underlines(hints: &EnvHints) -> bool {
        if hints.tmux || hints.zellij || hints.ssh {
            return false;
        }
        if hints.kitty_window_id {
            return true;
        }
        if hints.vte_version.is_some_and(|version| version >= 5200) || is_genterm(hints) {
            return true;
        }
        let term = hints.term.to_ascii_lowercase();
        let program = hints.term_program.to_ascii_lowercase();
        ["kitty", "ghostty", "wezterm", "foot", "alacritty"]
            .iter()
            .any(|name| term.contains(name) || program.contains(name))
            || program == "vscode"
    }

    /// Whether the environment names a terminal that draws kitty graphics.
    ///
    /// The name set matches the graphics encoder's `infer_protocol` (kitty and
    /// ghostty by name, `KITTY_WINDOW_ID` by presence) plus GenTerm, which
    /// advertises `TERM_PROGRAM=GenTerm` and `GENTERM_ENV=1` and nothing
    /// kitty-flavoured, and Rex, which advertises `TERM_PROGRAM=rex`. Query replies can still promote the flag later;
    /// nothing here demotes it.
    pub(super) fn detect_kitty_graphics(hints: &EnvHints) -> bool {
        if hints.kitty_window_id || hints.genterm_env || is_rex(hints) {
            return true;
        }
        let term = hints.term.to_ascii_lowercase();
        let program = hints.term_program.to_ascii_lowercase();
        term.contains("kitty")
            || program.contains("kitty")
            || program.contains("ghostty")
            || program.contains("genterm")
    }

    /// Whether the environment names a terminal that draws iTerm2 inline
    /// images (OSC 1337 `File=`): iTerm2 or WezTerm by `TERM_PROGRAM`.
    ///
    /// Off under tmux, screen and zellij, which own the screen. Query replies
    /// can still promote the flag later; nothing here demotes it.
    pub(super) fn detect_iterm2_images(hints: &EnvHints) -> bool {
        if hints.tmux || hints.screen || hints.zellij {
            return false;
        }
        let program = hints.term_program.to_ascii_lowercase();
        program.contains("iterm") || program.contains("wezterm")
    }

    /// Detect hyperlink support from multiple signals.
    ///
    /// Considers:
    /// - `TERM_PROGRAM`: WezTerm, Alacritty, kitty, ghostty, iTerm.app, Apple_Terminal, Hyper
    /// - `TERM_PROGRAM=rex`, after the multiplexer and remote guards
    /// - `TERM`: kitty, ghostty, wezterm, alacritty, xterm-kitty
    /// - `KITTY_WINDOW_ID` presence
    pub(super) fn detect_hyperlinks(hints: &EnvHints) -> bool {
        // KITTY_WINDOW_ID present -> kitty features supported
        if hints.kitty_window_id {
            return true;
        }

        // Remote shells and multiplexers are ambiguous until query evidence arrives.
        if hints.tmux || hints.zellij || hints.screen {
            return false;
        }
        // GH #42 (upstream PR #1819): `TERM=rex` and `TERM=xterm-rex` turn on
        // OSC 8 hyperlinks even when `TERM_PROGRAM` is stripped over SSH.
        if is_rex_term(&hints.term) {
            return true;
        }
        // GH #69 (upstream PR #1976): auto-detected SSH ignores forwarded
        // WT_SESSION; outside SSH/multiplexers WT_SESSION enables OSC 8 when
        // TERM is unset, empty, or starts with `xterm`.
        if hints.ssh {
            return false;
        }
        if hints.wt_session {
            return hints.term.is_empty() || hints.term.to_ascii_lowercase().starts_with("xterm");
        }
        if hints.wsl {
            return false;
        }

        // A managed GenTerm pane handles OSC 8. Gate on GENTERM_ENV, not
        // TERM_PROGRAM: TERM_PROGRAM names whichever terminal drew the pixels
        // and travels through an ssh or tmux hop, while GENTERM_ENV=1 asserts
        // this pane is managed by GenTerm (terminal host contract). The
        // multiplexer guards above still win.
        if hints.genterm_env {
            return true;
        }

        // Rex draws OSC 8 links. The multiplexer and remote guards above
        // still win.
        if is_rex(hints) {
            return true;
        }

        // Known terminals with hyperlink support via TERM_PROGRAM
        let supported_programs = [
            "iTerm.app",
            "WezTerm",
            "Hyper",
            "Alacritty",
            "kitty",
            "ghostty",
            "foot",
            "Windows_Terminal",
        ];
        if supported_programs
            .iter()
            .any(|t| hints.term_program.eq_ignore_ascii_case(t) || hints.term_program.contains(t))
        {
            return true;
        }

        // Known terminals via TERM value
        let term_lower = hints.term.to_lowercase();
        let supported_terms = [
            "kitty",
            "ghostty",
            "wezterm",
            "alacritty",
            "foot",
            "iterm",
            "xterm.js",
            "terminology",
        ];
        if supported_terms.iter().any(|t| term_lower.contains(t)) {
            return true;
        }

        // Hosts that export no terminal name of their own (upstream
        // `isHyperlinkHostEnv`, 5f6f286c). A multiplexed pane inherits these
        // variables from the outer terminal, so screen is ruled out here as
        // tmux and zellij are above. VTE before 0.52.2 has OSC 8 versions that
        // can crash.
        !hints.screen
            && (["vscode", "zed", "mintty"].contains(&hints.term_program.as_str())
                || hints.vte_version.is_some_and(|version| version >= 5202))
    }
}

pub(super) fn is_osc52_name(value: &str) -> bool {
    [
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
    ]
    .iter()
    .any(|name| value.contains(name))
}

pub(super) fn semantic_version_at_least(
    version: &str,
    required_major: u32,
    required_minor: u32,
) -> bool {
    let (core, suffix) = version
        .split_once('-')
        .map_or((version, None), |(core, suffix)| (core, Some(suffix)));
    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Ok(major), Ok(minor), Ok(patch)) = (
        major.parse::<u32>(),
        minor.parse::<u32>(),
        patch.parse::<u32>(),
    ) else {
        return false;
    };
    if major > required_major || (major == required_major && minor > required_minor) {
        return true;
    }
    if major != required_major || minor != required_minor {
        return false;
    }
    if patch > 0 {
        return true;
    }
    let Some(suffix) = suffix else {
        return true;
    };
    let mut suffix_parts = suffix.split('-');
    let (Some(commits), Some(revision), None) = (
        suffix_parts.next(),
        suffix_parts.next(),
        suffix_parts.next(),
    ) else {
        return false;
    };
    !commits.is_empty()
        && commits.bytes().all(|byte| byte.is_ascii_digit())
        && revision.len() >= 2
        && revision.starts_with('g')
        && revision[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `version` is three dot-separated whole numbers at or above
/// `required`, compared as numbers, so 0.4.100 is above 0.4.53. Any other
/// form is false.
pub(super) fn version_at_least(version: &str, required: [u32; 3]) -> bool {
    let mut parts = version.split('.').map(str::parse::<u32>);
    let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch)), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [major, minor, patch] >= required
}

/// Whether a Ghostty `TERM_PROGRAM_VERSION` draws wide graphemes: release 1.3
/// or later, or a dev build `0.0.0-YYYYMMDD.` dated 2026-02-24 or later
/// (upstream `ghosttyWideGraphemeWidths`, `terminal.zig`).
pub(super) fn ghostty_wide_grapheme_widths(version: &str) -> bool {
    if semantic_version_at_least(version, 1, 3) {
        return true;
    }
    let Some(dev) = version.strip_prefix("0.0.0-") else {
        return false;
    };
    let Some((date, _)) = dev.split_once('.') else {
        return false;
    };
    date.len() == 8
        && date.bytes().all(|byte| byte.is_ascii_digit())
        && date.parse::<u32>().is_ok_and(|date| date >= 20_260_224)
}

pub(super) fn parse_pixel_resolution(response: &str) -> Option<(u32, u32)> {
    let start = response.find("[4;")?;
    let payload = &response[start + 3..];
    let end = payload.find('t')?;
    let payload = &payload[..end];
    let mut parts = payload.split(';');
    let height = parts.next()?.parse::<u32>().ok()?;
    let width = parts.next()?.parse::<u32>().ok()?;
    Some((width, height))
}

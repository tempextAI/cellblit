use super::{Capabilities, ColorSupport, Duration, OsString, RendererOptions, Section, opentui};

pub const HELP_TEXT: &str = "demo_showcase - CellBlit demonstration binary

USAGE:
    demo_showcase [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --tour                  Start in tour mode immediately
    --fps <N>               Cap frames per second (default: 60)

    --no-mouse              Disable mouse tracking
    --no-alt-screen         Don't enter alternate screen
    --no-cap-queries        Skip terminal capability queries

    --max-frames <N>        Exit after presenting N frames
    --exit-after-tour       Exit automatically when tour completes

    --headless              Run headless test (no TTY required)
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --headless-frames-json  With --headless: print the rows and a style
                            hash per row of every frame as JSON
    --headless-check <NAME> Run specific headless check (layout, config,
                            palette, hitgrid, logs)
    --review-v1             Enable the application-local review surface

    --section <NAME>        Open on a specific page (default: Overview)
    --list-sections         Print every page name, one per line, and exit

    --cap-preset <NAME>     Capability preset: auto, ideal, no_truecolor,
                            no_hyperlinks, no_mouse, minimal (default: auto)

    --threaded              Use ThreadedRenderer backend
    --seed <N>              Deterministic seed for animations (default: 0)

    --check-updates         Check for newer releases and exit
    --check-updates-json    Check for newer releases and print JSON
    --update-manifest <SRC> Override update manifest file path or HTTPS URL
    --update-channel <NAME> Update channel: manifest, github, or tempext

EXAMPLES:
    demo_showcase                       # Interactive mode
    demo_showcase --tour                # Start tour immediately
    demo_showcase --fps 30 --no-mouse   # 30 FPS, keyboard only
    demo_showcase --headless             # CI behavior test
    demo_showcase --max-frames 100      # Run exactly 100 frames then exit
    demo_showcase --section Unicode     # Open on the Unicode page
";

/// Capability preset for testing different terminal configurations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CapPreset {
    #[default]
    Auto,
    Ideal,
    NoTruecolor,
    NoHyperlinks,
    NoMouse,
    Minimal,
}

impl CapPreset {
    pub(super) fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "ideal" => Some(Self::Ideal),
            "no_truecolor" | "notruecolor" => Some(Self::NoTruecolor),
            "no_hyperlinks" | "nohyperlinks" => Some(Self::NoHyperlinks),
            "no_mouse" | "nomouse" => Some(Self::NoMouse),
            "minimal" => Some(Self::Minimal),
            _ => None,
        }
    }

    /// Highest color tier this preset allows.
    ///
    /// `NoTruecolor` only removes 24-bit color, so the 256-color cube is still
    /// available. `Minimal` stands for a terminal that has nothing beyond the
    /// 16 ANSI colors.
    pub(super) const fn color_ceiling(self) -> ColorSupport {
        match self {
            Self::Auto | Self::Ideal | Self::NoHyperlinks | Self::NoMouse => {
                ColorSupport::TrueColor
            }
            Self::NoTruecolor => ColorSupport::Extended,
            Self::Minimal => ColorSupport::Basic,
        }
    }
}

/// Effective capabilities after applying preset constraints.
///
/// In interactive mode: `effective = detected ∩ preset` (preset can only DISABLE).
/// In headless mode: preset defines capabilities directly.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // Capabilities naturally map to booleans
pub struct EffectiveCaps {
    /// Color tier the renderer is allowed to emit.
    pub color: ColorSupport,
    /// True color (24-bit) support. Shorthand for `color == TrueColor`.
    pub truecolor: bool,
    /// Mouse tracking support.
    pub mouse: bool,
    /// Hyperlink (OSC 8) support.
    pub hyperlinks: bool,
    /// Focus event support.
    pub focus: bool,
    /// Synchronized output support.
    pub sync_output: bool,
    /// List of features that were disabled by the preset.
    pub degraded: Vec<&'static str>,
}

impl Default for EffectiveCaps {
    fn default() -> Self {
        Self {
            color: ColorSupport::TrueColor,
            truecolor: true,
            mouse: true,
            hyperlinks: true,
            focus: true,
            sync_output: true,
            degraded: Vec::new(),
        }
    }
}

impl EffectiveCaps {
    /// Compute effective capabilities from detected caps and preset.
    ///
    /// For interactive mode, pass detected capabilities from the renderer.
    /// For headless mode, pass `None` to use preset directly.
    #[must_use]
    pub fn compute(detected: Option<&opentui::terminal::Capabilities>, preset: CapPreset) -> Self {
        let mut caps = Self::default();
        let mut degraded = Vec::new();

        // Start with detected capabilities (or ideal defaults for headless)
        if let Some(det) = detected {
            caps.color = det.color;
            caps.truecolor = det.has_true_color();
            caps.mouse = det.mouse;
            caps.hyperlinks = det.hyperlinks;
            caps.focus = det.focus;
            caps.sync_output = det.sync_output;
        }

        // Apply preset constraints (can only disable in interactive mode)
        match preset {
            CapPreset::Auto | CapPreset::Ideal => {
                // No additional constraints
            }
            CapPreset::NoTruecolor => {
                if caps.truecolor {
                    degraded.push("truecolor (preset)");
                }
            }
            CapPreset::NoHyperlinks => {
                if caps.hyperlinks {
                    degraded.push("hyperlinks (preset)");
                }
                caps.hyperlinks = false;
            }
            CapPreset::NoMouse => {
                if caps.mouse {
                    degraded.push("mouse (preset)");
                }
                caps.mouse = false;
            }
            CapPreset::Minimal => {
                if caps.truecolor {
                    degraded.push("truecolor (minimal)");
                }
                if caps.mouse {
                    degraded.push("mouse (minimal)");
                }
                if caps.hyperlinks {
                    degraded.push("hyperlinks (minimal)");
                }
                if caps.sync_output {
                    degraded.push("sync_output (minimal)");
                }
                caps.mouse = false;
                caps.hyperlinks = false;
                caps.sync_output = false;
            }
        }

        // The color tier is what the renderer emits from; a preset can only
        // lower it, never raise it above what the terminal reported.
        caps.color = caps.color.min(preset.color_ceiling());
        caps.truecolor = caps.color >= ColorSupport::TrueColor;

        // Track features that were unavailable from detection
        if let Some(det) = detected {
            if !det.has_true_color()
                && preset != CapPreset::NoTruecolor
                && preset != CapPreset::Minimal
            {
                degraded.push("truecolor (terminal)");
            }
            if !det.mouse && preset != CapPreset::NoMouse && preset != CapPreset::Minimal {
                degraded.push("mouse (terminal)");
            }
            if !det.hyperlinks && preset != CapPreset::NoHyperlinks && preset != CapPreset::Minimal
            {
                degraded.push("hyperlinks (terminal)");
            }
        }

        caps.degraded = degraded;
        caps
    }

    /// Check if any features are degraded.
    #[must_use]
    pub const fn is_degraded(&self) -> bool {
        !self.degraded.is_empty()
    }

    /// Push the effective capabilities into the renderer's capability record.
    ///
    /// Without this the preset would only change what the capability panel
    /// displays; the renderer would keep emitting whatever the terminal was
    /// detected to support. Only the fields the ANSI writer consults are
    /// pushed - the color tier, OSC 8 hyperlinks, and synchronized output.
    /// Mouse and focus are input-side and stay gated by the demo itself.
    pub const fn apply_to(&self, caps: &mut Capabilities) {
        caps.color = self.color;
        caps.hyperlinks = self.hyperlinks;
        caps.sync_output = self.sync_output;
    }
}

/// Application configuration parsed from command-line arguments.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // Config naturally has many boolean flags
pub struct Config {
    // Interactive mode
    pub start_in_tour: bool,
    pub fps_cap: u32,

    // Renderer options
    pub enable_mouse: bool,
    pub use_alt_screen: bool,
    pub query_capabilities: bool,

    // Deterministic termination
    pub max_frames: Option<u64>,
    pub exit_after_tour: bool,

    // Headless/testing
    pub headless: bool,
    pub headless_size: (u16, u16),
    pub headless_dump_json: bool,
    /// Print every frame of a headless run (`--headless-frames-json`).
    pub headless_frames_json: bool,
    /// Enable the application-local PRS-V1 review surface.
    pub review_v1: bool,
    /// Run a specific headless check (layout, config, palette, hitgrid, logs).
    pub headless_check: Option<String>,
    /// Page to open on, instead of the default `Section::Overview`.
    ///
    /// Set by `--section`. The page-by-page validation in
    /// `tests/demo_showcase_snapshots.rs` uses this to render each page on its
    /// own; interactively it just picks the starting page.
    pub start_section: Option<Section>,

    // Capability override
    pub cap_preset: CapPreset,

    // Advanced
    pub threaded: bool,
    pub seed: u64,

    // Update checking
    pub check_updates: bool,
    pub check_updates_json: bool,
    pub update_manifest: Option<String>,
    pub update_channel: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            start_in_tour: false,
            fps_cap: 60,
            enable_mouse: true,
            use_alt_screen: true,
            query_capabilities: true,
            max_frames: None,
            exit_after_tour: false,
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            headless_frames_json: false,
            review_v1: false,
            headless_check: None,
            start_section: None,
            cap_preset: CapPreset::Auto,
            threaded: false,
            seed: 0,
            check_updates: false,
            check_updates_json: false,
            update_manifest: None,
            update_channel: None,
        }
    }
}

/// Result of CLI parsing.
pub enum ParseResult {
    /// Successfully parsed configuration.
    Config(Config),
    /// User requested help.
    Help,
    /// User asked for the page list (`--list-sections`).
    ///
    /// The page-by-page validation reads this list rather than hard-coding the
    /// page names, so a page added to `Section::ALL` is covered without anyone
    /// remembering to update the test.
    ListSections,
    /// Parse error with message.
    Error(String),
}

impl Config {
    /// Parse configuration from command-line arguments.
    pub fn from_args<I>(args: I) -> ParseResult
    where
        I: IntoIterator<Item = OsString>,
    {
        let mut config = Self::default();
        let mut args = args.into_iter();

        // Skip program name
        args.next();

        while let Some(arg) = args.next() {
            let arg_str = arg.to_string_lossy();
            match arg_str.as_ref() {
                "-h" | "--help" => return ParseResult::Help,
                "--list-sections" => return ParseResult::ListSections,
                flag if config.apply_bool_flag(flag) => {}
                flag => match config.apply_value_flag(flag, &mut args) {
                    Ok(true) => {}
                    Ok(false) if flag.starts_with('-') => {
                        return ParseResult::Error(format!("Unknown option: {flag}"));
                    }
                    // Ignore positional arguments for now
                    Ok(false) => {}
                    Err(message) => return ParseResult::Error(message),
                },
            }
        }

        ParseResult::Config(config)
    }

    fn apply_bool_flag(&mut self, flag: &str) -> bool {
        match flag {
            "--tour" => self.start_in_tour = true,
            "--no-mouse" => self.enable_mouse = false,
            "--no-alt-screen" => self.use_alt_screen = false,
            "--no-cap-queries" => self.query_capabilities = false,
            "--exit-after-tour" => self.exit_after_tour = true,
            "--headless" => self.headless = true,
            "--headless-dump-json" => self.headless_dump_json = true,
            "--headless-frames-json" => self.headless_frames_json = true,
            "--review-v1" => self.review_v1 = true,
            "--threaded" => self.threaded = true,
            "--check-updates" => self.check_updates = true,
            "--check-updates-json" => {
                self.check_updates = true;
                self.check_updates_json = true;
            }
            _ => return false,
        }
        true
    }

    fn apply_value_flag<I>(&mut self, flag: &str, args: &mut I) -> Result<bool, String>
    where
        I: Iterator<Item = OsString>,
    {
        match flag {
            "--fps" => self.parse_fps(args)?,
            "--max-frames" => self.parse_max_frames(args)?,
            "--headless-size" => self.parse_headless_size(args)?,
            "--headless-check" => self.parse_headless_check(args)?,
            "--section" => self.parse_section(args)?,
            "--cap-preset" => self.parse_cap_preset(args)?,
            "--seed" => self.parse_seed(args)?,
            "--update-manifest" => {
                self.update_manifest = Some(next_arg_value(
                    args,
                    "--update-manifest requires a path or URL",
                )?);
            }
            "--update-channel" => {
                self.update_channel = Some(next_arg_value(
                    args,
                    "--update-channel requires manifest, github, or tempext",
                )?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn parse_fps<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        let value = next_arg_value(args, "--fps requires a value")?;
        match value.parse::<u32>() {
            Ok(n) if n > 0 => {
                self.fps_cap = n;
                Ok(())
            }
            _ => Err(format!(
                "Invalid --fps value: {value} (must be positive integer)"
            )),
        }
    }

    fn parse_max_frames<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        let value = next_arg_value(args, "--max-frames requires a value")?;
        let n = value
            .parse::<u64>()
            .map_err(|_| format!("Invalid --max-frames value: {value}"))?;
        self.max_frames = Some(n);
        Ok(())
    }

    fn parse_headless_size<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        let value = next_arg_value(args, "--headless-size requires a value (e.g., 80x24)")?;
        let size = parse_size(&value).ok_or_else(|| {
            format!("Invalid --headless-size: {value} (use WxH format, e.g., 80x24)")
        })?;
        self.headless_size = size;
        Ok(())
    }

    fn parse_headless_check<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        const VALID_CHECKS: [&str; 5] = ["layout", "config", "palette", "hitgrid", "logs"];
        let value = next_arg_value(
            args,
            "--headless-check requires a value (layout, config, palette, hitgrid, logs)",
        )?;
        if VALID_CHECKS.contains(&value.as_str()) {
            self.headless_check = Some(value);
            Ok(())
        } else {
            Err(format!(
                "Unknown --headless-check: {value} (valid: layout, config, palette, hitgrid, logs)"
            ))
        }
    }

    fn parse_section<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        let value = args
            .next()
            .map(|v| v.to_string_lossy().into_owned())
            .ok_or_else(|| {
                format!(
                    "--section requires a value (valid: {})",
                    Section::name_list()
                )
            })?;
        let section = Section::from_name(&value).ok_or_else(|| {
            format!(
                "Unknown --section: {value} (valid: {})",
                Section::name_list()
            )
        })?;
        self.start_section = Some(section);
        Ok(())
    }

    fn parse_cap_preset<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        let value = next_arg_value(args, "--cap-preset requires a value")?;
        let preset = CapPreset::from_str(&value).ok_or_else(|| {
            format!(
                "Unknown --cap-preset: {value} \
                 (valid: auto, ideal, no_truecolor, no_mouse, minimal)"
            )
        })?;
        self.cap_preset = preset;
        Ok(())
    }

    fn parse_seed<I>(&mut self, args: &mut I) -> Result<(), String>
    where
        I: Iterator<Item = OsString>,
    {
        let value = next_arg_value(args, "--seed requires a value")?;
        self.seed = value
            .parse::<u64>()
            .map_err(|_| format!("Invalid --seed value: {value}"))?;
        Ok(())
    }

    /// Get renderer options from config.
    #[must_use]
    pub fn renderer_options(&self) -> RendererOptions {
        RendererOptions {
            use_alt_screen: self.use_alt_screen,
            hide_cursor: true,
            enable_mouse: self.enable_mouse && self.cap_preset != CapPreset::NoMouse,
            query_capabilities: self.query_capabilities,
        }
    }

    /// Get target frame duration.
    #[must_use]
    pub fn frame_duration(&self) -> Duration {
        Duration::from_micros(1_000_000 / u64::from(self.fps_cap))
    }
}

/// Consume the next CLI argument as a UTF-8 lossy `String`, or return `missing`.
fn next_arg_value<I>(args: &mut I, missing: &str) -> Result<String, String>
where
    I: Iterator<Item = OsString>,
{
    args.next()
        .map(|value| value.to_string_lossy().into_owned())
        .ok_or_else(|| missing.to_string())
}

/// Parse a size string like "80x24" into (width, height).
#[allow(clippy::missing_const_for_fn, clippy::must_use_candidate)] // str::split is not const
pub fn parse_size(s: &str) -> Option<(u16, u16)> {
    let parts: Vec<&str> = s.split('x').collect();
    if parts.len() != 2 {
        return None;
    }
    let w = parts[0].parse::<u16>().ok()?;
    let h = parts[1].parse::<u16>().ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

// ============================================================================
// Backend Abstraction (Direct vs Threaded Renderer)
// ============================================================================

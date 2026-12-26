use super::{Focus, Rect, Section, easing};

/// Animation state for overlay transitions.
#[derive(Clone, Copy, Debug, Default)]
pub struct OverlayAnim {
    /// Progress from 0.0 (closed) to 1.0 (fully open).
    pub progress: f32,
    /// Whether we're animating in (true) or out (false).
    pub opening: bool,
}

impl OverlayAnim {
    /// Animation speed in progress units per second.
    ///
    /// At 9.0/sec, the full 0→1 transition takes ~0.11 seconds (snappy).
    const SPEED: f32 = 9.0;

    /// Create a new animation starting to open.
    #[must_use]
    pub const fn opening() -> Self {
        Self {
            progress: 0.0,
            opening: true,
        }
    }

    /// Update the animation state. Returns true if animation is complete.
    ///
    /// `dt` is the delta time in seconds from the animation clock.
    pub fn tick(&mut self, dt: f32) -> bool {
        let delta = Self::SPEED * dt;
        if self.opening {
            self.progress = (self.progress + delta).min(1.0);
            self.progress >= 1.0
        } else {
            self.progress = (self.progress - delta).max(0.0);
            self.progress <= 0.0
        }
    }

    /// Start closing the overlay.
    pub const fn start_close(&mut self) {
        self.opening = false;
    }

    /// Get the current opacity (eased).
    #[must_use]
    pub fn opacity(&self) -> f32 {
        // Use ease-out cubic from our easing module
        easing::ease_out_cubic(self.progress)
    }

    /// Check if fully closed.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.progress <= 0.0 && !self.opening
    }

    /// Check if fully open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.progress >= 1.0
    }
}

/// State for the Help overlay.
#[derive(Clone, Debug, Default)]
pub struct HelpState {
    /// Current scroll offset (line index).
    pub scroll: usize,
    /// Which help section is focused (for future use).
    pub focused_section: usize,
}

impl HelpState {
    /// Help content sections.
    pub const SECTIONS: &'static [(&'static str, &'static [&'static str])] = &[
        (
            "Navigation",
            &[
                "Tab / Shift+Tab    Cycle focus between panels",
                "1-9, 0, -, =       Jump to section (12 total)",
                "↑/↓                Navigate within focused panel",
            ],
        ),
        (
            "Actions",
            &[
                "Ctrl+Q             Quit application",
                "Ctrl+N             Cycle UI theme",
                "Ctrl+R             Force redraw",
                "Ctrl+D             Toggle debug overlay",
            ],
        ),
        (
            "Overlays",
            &[
                "F1                 Toggle this help overlay",
                "Ctrl+P             Toggle command palette",
                "Ctrl+T             Toggle guided tour",
                "Esc                Close current overlay",
            ],
        ),
        (
            "Mouse",
            &[
                "Click              Focus panel / activate button",
                "Scroll             Scroll within logs/lists",
                "Sidebar click      Navigate to section",
            ],
        ),
        (
            "Feature Legend",
            &[
                "• Alpha blending   Overlays + glass panels",
                "• Scissor stack    Sidebar/log scroll clipping",
                "• Opacity stack    Tinted UI + overlay backdrop",
                "• Grapheme pool    Unicode panel + emoji",
                "• OSC 8 links      Logs + help (in term)",
                "• Hit grid         Clickable buttons/nav",
                "• Pixel buffers    Preview animated orb",
                "• Diff rendering   Efficient partial updates",
            ],
        ),
        (
            "Links",
            &["Repo: github.com/anomalyco/opentui", "Docs: opentui.dev"],
        ),
    ];

    /// Scroll up by one line.
    pub const fn scroll_up(&mut self) {
        self.scroll = self.scroll.saturating_sub(1);
    }

    /// Scroll down by one line.
    pub const fn scroll_down(&mut self, max_scroll: usize) {
        if self.scroll < max_scroll {
            self.scroll += 1;
        }
    }
}

/// State for the Command Palette overlay.
#[derive(Clone, Debug, Default)]
pub struct PaletteState {
    /// Current search query.
    pub query: String,
    /// Selected command index.
    pub selected: usize,
    /// Filtered command indices.
    pub filtered: Vec<usize>,
}

impl PaletteState {
    /// Available commands in the palette.
    pub const COMMANDS: &'static [(&'static str, &'static str)] = &[
        ("Toggle Help", "Show keyboard shortcuts and tips"),
        ("Toggle Tour", "Start the guided feature tour"),
        ("Cycle Theme", "Switch to the next color theme"),
        ("Force Redraw", "Refresh the entire display"),
        ("Toggle Debug", "Show/hide performance overlay"),
        ("Go to Overview", "Navigate to Overview section [1]"),
        ("Go to Editor", "Navigate to Editor section [2]"),
        ("Go to Preview", "Navigate to Preview section [3]"),
        ("Go to Logs", "Navigate to Logs section [4]"),
        ("Go to Unicode", "Navigate to Unicode section [5]"),
        ("Go to Performance", "Navigate to Performance section [6]"),
        ("Go to Drawing", "Navigate to Drawing section [7]"),
        ("Go to Colors", "Navigate to Colors section [8]"),
        ("Go to Input", "Navigate to Input section [9]"),
        ("Go to Editing", "Navigate to Editing section [0]"),
        ("Go to Capabilities", "Navigate to Capabilities section [-]"),
        ("Go to Animations", "Navigate to Animations section [=]"),
        ("Quit", "Exit the application"),
    ];

    /// Update filtered commands based on query.
    pub fn update_filter(&mut self) {
        let query_lower = self.query.to_lowercase();
        self.filtered = Self::COMMANDS
            .iter()
            .enumerate()
            .filter(|(_, (name, desc))| {
                query_lower.is_empty()
                    || name.to_lowercase().contains(&query_lower)
                    || desc.to_lowercase().contains(&query_lower)
            })
            .map(|(i, _)| i)
            .collect();

        // Clamp selection to valid range
        if !self.filtered.is_empty() && self.selected >= self.filtered.len() {
            self.selected = self.filtered.len() - 1;
        }
    }

    /// Move selection up.
    pub const fn select_prev(&mut self) {
        if !self.filtered.is_empty() {
            self.selected = self.selected.saturating_sub(1);
        }
    }

    /// Move selection down.
    pub const fn select_next(&mut self) {
        if !self.filtered.is_empty() && self.selected < self.filtered.len() - 1 {
            self.selected += 1;
        }
    }
}

/// State for the Tour overlay.
#[derive(Clone, Debug, Default)]
pub struct TourState {
    /// Current tour step: a 0-based index into `TOUR_SCRIPT`.
    pub step: usize,
    /// Highlight rectangle for the current step (if any).
    pub spotlight: Option<Rect>,
}

// ============================================================================
// Tour Runner (Script Executor)
// ============================================================================

/// Action that a tour step can trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourAction {
    /// No action, just show the message.
    None,
    /// Change focus to a specific panel.
    SetFocus(Focus),
    /// Navigate to a specific section.
    SetSection(Section),
    /// Open the help overlay.
    OpenHelp,
    /// Open the command palette.
    OpenPalette,
    /// Close any open overlay.
    CloseOverlay,
    /// Cycle to the next theme.
    CycleTheme,
    /// Show the debug overlay.
    ShowDebug,
}

/// A single tour step with timing and action.
#[derive(Clone, Copy, Debug)]
pub struct TourStep {
    /// Step title shown in the tour overlay.
    pub title: &'static str,
    /// Step description/explanation.
    pub description: &'static str,
    /// Duration in milliseconds before auto-advancing.
    pub duration_ms: u32,
    /// Action to execute when step begins.
    pub action: TourAction,
    /// Spotlight target (panel name for highlighting).
    pub spotlight: Option<&'static str>,
}

/// The canonical tour script - 19 steps proving all major features.
pub const TOUR_SCRIPT: &[TourStep] = &[
    // 1. Welcome
    TourStep {
        title: "Welcome to OpenTUI!",
        description: "This tour demonstrates the key features.\nDiff rendering eliminates flicker.",
        duration_ms: 4000,
        action: TourAction::None,
        spotlight: None,
    },
    // 2. Sidebar Navigation
    TourStep {
        title: "Sidebar Navigation",
        description: "Scissor-clipped scrolling inside panel bounds.\nUse 1-6 or click to navigate.",
        duration_ms: 4000,
        action: TourAction::SetFocus(Focus::Sidebar),
        spotlight: Some("sidebar"),
    },
    // 3. Focus & Hit Testing
    TourStep {
        title: "Focus & Hit Testing",
        description: "Tab cycles focus between panels.\nClick anywhere for instant focus.",
        duration_ms: 3500,
        action: TourAction::SetFocus(Focus::Editor),
        spotlight: Some("editor"),
    },
    // 4. Command Palette
    TourStep {
        title: "Command Palette",
        description: "Glass overlay with alpha blending.\nCtrl+P to open anytime.",
        duration_ms: 4000,
        action: TourAction::OpenPalette,
        spotlight: None,
    },
    // 5. Editor Panel
    TourStep {
        title: "Editor: Rope + Undo",
        description: "Rope-backed text buffer for efficient edits.\nUndo/redo with Ctrl+Z/Y.",
        duration_ms: 4000,
        action: TourAction::CloseOverlay,
        spotlight: Some("editor"),
    },
    // 6. Syntax Highlighting
    TourStep {
        title: "Syntax Highlighting",
        description: "Built-in tokenizers for Rust and Markdown.\nTheme-aware token colors.",
        duration_ms: 3500,
        action: TourAction::SetSection(Section::Editor),
        spotlight: Some("editor"),
    },
    // 7. Theme System (warning)
    TourStep {
        title: "Theme Demo",
        description: "⚠️ Screen will change to LIGHT THEME in 3 seconds!\nThis demonstrates the theme system.",
        duration_ms: 3000,
        action: TourAction::None,
        spotlight: None,
    },
    // 8. Theme System (actual change)
    TourStep {
        title: "Light Theme Active",
        description: "Now showing Paper (light) theme.\nPress Ctrl+N anytime to cycle between 4 themes.",
        duration_ms: 4000,
        action: TourAction::CycleTheme,
        spotlight: None,
    },
    // 9. Unicode & Grapheme Pool
    TourStep {
        title: "Unicode & Graphemes",
        description: "CJK, emoji, ZWJ sequences rendered correctly.\nGrapheme pool handles multi-codepoint chars.",
        duration_ms: 4500,
        action: TourAction::SetSection(Section::Unicode),
        spotlight: Some("preview"),
    },
    // 10. Preview Panel
    TourStep {
        title: "Preview: Alpha Blending",
        description: "Porter-Duff compositing for translucent layers.\nReal RGBA blending, not dithering.",
        duration_ms: 4000,
        action: TourAction::SetSection(Section::Preview),
        spotlight: Some("preview"),
    },
    // 11. Logs Panel
    TourStep {
        title: "Logs & Hyperlinks",
        description: "Event stream with OSC 8 hyperlinks.\nClick links to open in browser.",
        duration_ms: 4000,
        action: TourAction::SetSection(Section::Logs),
        spotlight: Some("logs"),
    },
    // 12. Performance
    TourStep {
        title: "Performance Stats",
        description: "Diff rendering: only changed cells written.\nTypically <1KB per frame after first.",
        duration_ms: 4000,
        action: TourAction::SetSection(Section::Performance),
        spotlight: Some("preview"),
    },
    // 13. Drawing Primitives
    TourStep {
        title: "Drawing Primitives",
        description: "5 box styles: Single, Double, Rounded, Heavy, ASCII.\nTitled boxes, partial sides, fills.",
        duration_ms: 4000,
        action: TourAction::SetSection(Section::Drawing),
        spotlight: Some("editor"),
    },
    // 14. Color System
    TourStep {
        title: "Color System",
        description: "Gradients, HSV color wheel, alpha blending.\nOpacity stacking for layered effects.",
        duration_ms: 4000,
        action: TourAction::SetSection(Section::Colors),
        spotlight: Some("editor"),
    },
    // 15. Input Handling
    TourStep {
        title: "Input Handling",
        description: "Cursor styles: Block, Underline, Bar.\nFocus events and bracketed paste.",
        duration_ms: 3500,
        action: TourAction::SetSection(Section::Input),
        spotlight: Some("editor"),
    },
    // 16. Editing Features
    TourStep {
        title: "Editing Features",
        description: "EditBuffer with rope-backed storage.\nUndo/Redo and wrap modes.",
        duration_ms: 4000,
        action: TourAction::SetSection(Section::Editing),
        spotlight: Some("editor"),
    },
    // 17. Terminal Capabilities
    TourStep {
        title: "Terminal Capabilities",
        description: "Detected features shown with checkmarks.\nEnvironment and preset information.",
        duration_ms: 3500,
        action: TourAction::SetSection(Section::Capabilities),
        spotlight: Some("editor"),
    },
    // 18. Animations & Easing
    TourStep {
        title: "Animations & Easing",
        description: "Easing curves: linear, smoothstep, cubic.\nPulse animations at different frequencies.",
        duration_ms: 4500,
        action: TourAction::SetSection(Section::Animations),
        spotlight: Some("editor"),
    },
    // 19. Finale
    TourStep {
        title: "Tour Complete!",
        description: "You've seen all 12 sections.\nPress Esc to explore freely.",
        duration_ms: 5000,
        action: TourAction::None,
        spotlight: None,
    },
];

/// Tour runner that executes the script with deterministic timing.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // Tour state naturally has multiple flags
pub struct TourRunner {
    /// Current step index (0-based).
    pub step_idx: usize,
    /// Animation time when current step started.
    pub step_started_t: f32,
    /// Whether tour is currently paused.
    pub paused: bool,
    /// Whether to auto-advance steps (for unattended mode).
    pub auto_advance: bool,
    /// Whether to exit the app when tour completes.
    pub exit_on_complete: bool,
    /// Whether the tour has completed.
    pub completed: bool,
}

impl Default for TourRunner {
    fn default() -> Self {
        Self {
            step_idx: 0,
            step_started_t: 0.0,
            paused: false,
            auto_advance: true,
            exit_on_complete: false,
            completed: false,
        }
    }
}

impl TourRunner {
    /// Create a new tour runner with the given settings.
    #[must_use]
    pub const fn new(auto_advance: bool, exit_on_complete: bool) -> Self {
        Self {
            step_idx: 0,
            step_started_t: 0.0,
            paused: false,
            auto_advance,
            exit_on_complete,
            completed: false,
        }
    }

    /// Get the current tour step.
    #[must_use]
    pub fn current_step(&self) -> Option<&'static TourStep> {
        TOUR_SCRIPT.get(self.step_idx)
    }

    /// Get the total number of steps.
    #[must_use]
    pub const fn total_steps(&self) -> usize {
        TOUR_SCRIPT.len()
    }

    /// Check if there are more steps.
    #[must_use]
    pub const fn has_next(&self) -> bool {
        self.step_idx < TOUR_SCRIPT.len() - 1
    }

    /// Advance to the next step. Returns true if this was the last step.
    pub const fn next_step(&mut self, current_t: f32) -> bool {
        if self.step_idx < TOUR_SCRIPT.len() - 1 {
            self.step_idx += 1;
            self.step_started_t = current_t;
            false
        } else {
            self.completed = true;
            true
        }
    }

    /// Go back to the previous step.
    pub const fn prev_step(&mut self, current_t: f32) {
        if self.step_idx > 0 {
            self.step_idx -= 1;
            self.step_started_t = current_t;
        }
    }

    /// Reset tour to the beginning.
    pub const fn reset(&mut self, current_t: f32) {
        self.step_idx = 0;
        self.step_started_t = current_t;
        self.completed = false;
    }

    /// Toggle pause state.
    pub const fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// Check if auto-advance timer has elapsed for current step.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // duration_ms fits in f32 mantissa
    pub fn should_auto_advance(&self, current_t: f32) -> bool {
        if !self.auto_advance || self.paused || self.completed {
            return false;
        }
        self.current_step().is_some_and(|step| {
            let elapsed_ms = (current_t - self.step_started_t) * 1000.0;
            elapsed_ms >= step.duration_ms as f32
        })
    }

    /// Get progress through current step (0.0 to 1.0).
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // duration_ms fits in f32 mantissa
    pub fn step_progress(&self, current_t: f32) -> f32 {
        self.current_step().map_or(1.0, |step| {
            let elapsed_ms = (current_t - self.step_started_t) * 1000.0;
            (elapsed_ms / step.duration_ms as f32).clamp(0.0, 1.0)
        })
    }

    /// Execute the action for the current step, returning actions to apply.
    #[must_use]
    pub fn execute_step_action(&self) -> Option<TourAction> {
        self.current_step().map(|s| s.action)
    }
}

use super::{
    AnimationClock, AppMode, CapPreset, EffectiveCaps, ExitReason, Focus, OverlayManager, Section,
    TOUR_SCRIPT, ToastManager, TourRunner, UiTheme, VecDeque, content, review,
};

/// Actions that can be performed (decouples input from state mutation).
#[derive(Clone, Debug)]
pub enum Action {
    /// Quit the application.
    Quit,
    /// Toggle help overlay.
    ToggleHelp,
    /// Toggle command palette.
    TogglePalette,
    /// Toggle tour mode.
    ToggleTour,
    /// Tour: go to the next step (Enter).
    TourNext,
    /// Tour: go to the previous step (Backspace).
    TourPrev,
    /// Close current overlay (Esc).
    CloseOverlay,
    /// Cycle focus forward (Tab).
    CycleFocusForward,
    /// Cycle focus backward (Shift+Tab).
    CycleFocusBackward,
    /// Navigate to a specific section.
    NavigateSection(Section),
    /// Force redraw (Ctrl+R).
    ForceRedraw,
    /// Toggle debug overlay (Ctrl+D).
    ToggleDebug,
    /// Cycle to next UI theme (Ctrl+N).
    CycleTheme,
    /// Terminal resized.
    Resize(u32, u32),
    /// Focus gained/lost.
    FocusChanged(bool),
    /// Command palette: navigate up.
    PaletteUp,
    /// Command palette: navigate down.
    PaletteDown,
    /// Command palette: execute selected item.
    PaletteExecute,
    /// Command palette: delete character.
    PaletteBackspace,
    /// Command palette: input character.
    PaletteChar(char),
    /// Mouse: directly set focus to a panel.
    SetFocus(Focus),
    /// Mouse: click on palette item by index.
    PaletteClick(usize),
    /// No action (event was handled or ignored).
    None,
}

/// Application state machine.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // App state naturally has many boolean flags
pub struct App {
    // Core state
    /// Current application mode.
    pub mode: AppMode,
    /// Which panel has keyboard focus.
    pub focus: Focus,
    /// Current content section.
    pub section: Section,
    /// Whether the app is paused (e.g., focus lost).
    pub paused: bool,

    // Theme state
    /// Current UI theme.
    pub ui_theme: UiTheme,

    // Runtime state
    /// Whether the app should quit.
    pub should_quit: bool,
    /// Reason for quitting (used for exit summary).
    pub exit_reason: ExitReason,
    /// Frame counter.
    pub frame_count: u64,
    /// Maximum frames before exit (from config).
    pub max_frames: Option<u64>,
    /// Whether to show debug overlay.
    pub show_debug: bool,
    /// Whether a force redraw was requested.
    pub force_redraw: bool,

    // Tour state
    /// Current tour step (0-indexed).
    pub tour_step: usize,
    /// Total tour steps.
    pub tour_total: usize,
    /// Tour runner for script execution (when in tour mode).
    pub tour_runner: Option<TourRunner>,

    // Overlay state
    /// Overlay manager for modal overlays.
    pub overlays: OverlayManager,

    // Animation state
    /// Animation clock for timing animations.
    pub clock: AnimationClock,

    // Content state (wired from DemoContent)
    /// Index of current file in editor (into content.files).
    pub current_file_idx: usize,
    /// Log entries (starts with `seed_logs`, bounded to `MAX_LOGS`).
    pub logs: VecDeque<content::LogEntry>,
    /// Target FPS for metrics computation.
    pub target_fps: u32,
    /// Current computed metrics (updated each frame).
    pub metrics: content::Metrics,

    // Toast state
    /// Toast notification manager.
    pub toasts: ToastManager,

    // Capability state
    /// Effective capabilities (detected ∩ preset).
    pub effective_caps: EffectiveCaps,
    /// Capability preset from config.
    pub cap_preset: CapPreset,
    /// Optional application-local review surface. The default path never constructs it.
    pub(super) review: Option<review::ReviewScreen>,
}

impl Default for App {
    fn default() -> Self {
        let demo_content = content::DemoContent::default();
        Self {
            mode: AppMode::Normal,
            focus: Focus::Sidebar,
            section: Section::Overview,
            paused: false,
            ui_theme: UiTheme::default(),
            should_quit: false,
            exit_reason: ExitReason::UserQuit,
            frame_count: 0,
            max_frames: None,
            show_debug: false,
            force_redraw: false,
            tour_step: 0,
            tour_total: TOUR_SCRIPT.len(),
            tour_runner: None,
            overlays: OverlayManager::default(),
            clock: AnimationClock::new(),
            // Content state (from default DemoContent)
            current_file_idx: 0,
            logs: VecDeque::from(demo_content.seed_logs.to_vec()),
            target_fps: demo_content.metric_params.target_fps,
            metrics: content::Metrics::compute(0, demo_content.metric_params.target_fps),
            // Toast state
            toasts: ToastManager::new(),
            // Capability state (defaults to ideal)
            effective_caps: EffectiveCaps::default(),
            cap_preset: CapPreset::Auto,
            review: None,
        }
    }
}

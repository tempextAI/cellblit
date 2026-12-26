use super::{HelpState, LayoutMode, OverlayAnim, PaletteState, Rect, TourState, VecDeque, layout};

/// Which overlay is currently active.
#[derive(Clone, Debug)]
pub enum Overlay {
    /// Help overlay with keyboard shortcuts.
    Help(HelpState),
    /// Command palette for quick actions.
    Palette(PaletteState),
    /// Guided tour overlay.
    Tour(TourState),
}

/// Manages overlay state and transitions.
#[derive(Clone, Debug, Default)]
pub struct OverlayManager {
    /// Currently active overlay (if any).
    pub active: Option<Overlay>,
    /// Animation state for the current overlay.
    pub anim: OverlayAnim,
}

impl OverlayManager {
    /// Open a new overlay.
    pub fn open(&mut self, overlay: Overlay) {
        self.active = Some(overlay);
        self.anim = OverlayAnim::opening();
    }

    /// Close the current overlay.
    pub const fn close(&mut self) {
        self.anim.start_close();
    }

    /// Update overlay state for a new frame.
    ///
    /// `dt` is the delta time in seconds from the animation clock.
    pub fn tick(&mut self, dt: f32) {
        if self.active.is_some() {
            let done = self.anim.tick(dt);
            if done && self.anim.is_closed() {
                self.active = None;
            }
        }
    }

    /// Check if any overlay is active (including closing animation).
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Get the current overlay kind (for mode matching).
    #[must_use]
    pub fn kind(&self) -> Option<AppMode> {
        self.active.as_ref().map(|o| match o {
            Overlay::Help(_) => AppMode::Help,
            Overlay::Palette(_) => AppMode::CommandPalette,
            Overlay::Tour(_) => AppMode::Tour,
        })
    }
}

// ============================================================================
// Toast / Notification System
// ============================================================================

/// Toast severity level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToastLevel {
    /// Informational message.
    #[default]
    Info,
    /// Warning message.
    Warn,
    /// Error message.
    Error,
}

impl ToastLevel {
    /// Get the level name for display.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    /// Get icon glyph for this level.
    #[must_use]
    pub const fn icon(&self) -> &'static str {
        match self {
            Self::Info => "ℹ",
            Self::Warn => "⚠",
            Self::Error => "✗",
        }
    }
}

/// A single toast notification.
#[derive(Clone, Debug)]
pub struct Toast {
    /// Severity level.
    pub level: ToastLevel,
    /// Short title text.
    pub title: String,
    /// Optional detail line.
    pub detail: Option<String>,
    /// Time-to-live in seconds (auto-dismiss).
    pub ttl: f32,
    /// Time elapsed since creation (for fade animation).
    pub elapsed: f32,
}

impl Toast {
    /// Default TTL for toasts (3 seconds).
    pub const DEFAULT_TTL: f32 = 3.0;

    /// Fade-out duration at end of life.
    pub const FADE_DURATION: f32 = 0.3;

    /// Create a new info toast.
    #[must_use]
    pub fn info(title: impl Into<String>) -> Self {
        Self {
            level: ToastLevel::Info,
            title: title.into(),
            detail: None,
            ttl: Self::DEFAULT_TTL,
            elapsed: 0.0,
        }
    }

    /// Create a new warning toast.
    #[must_use]
    pub fn warn(title: impl Into<String>) -> Self {
        Self {
            level: ToastLevel::Warn,
            title: title.into(),
            detail: None,
            ttl: Self::DEFAULT_TTL,
            elapsed: 0.0,
        }
    }

    /// Create a new error toast.
    #[must_use]
    pub fn error(title: impl Into<String>) -> Self {
        Self {
            level: ToastLevel::Error,
            title: title.into(),
            detail: None,
            ttl: Self::DEFAULT_TTL,
            elapsed: 0.0,
        }
    }

    /// Add detail text to the toast.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Set custom TTL.
    #[must_use]
    pub const fn with_ttl(mut self, ttl: f32) -> Self {
        self.ttl = ttl;
        self
    }

    /// Check if this toast has expired.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.elapsed >= self.ttl
    }

    /// Get the opacity for rendering (fades out at end of life).
    #[must_use]
    pub fn opacity(&self) -> f32 {
        let remaining = self.ttl - self.elapsed;
        if remaining <= Self::FADE_DURATION {
            (remaining / Self::FADE_DURATION).max(0.0)
        } else {
            1.0
        }
    }
}

/// Manager for toast notifications.
#[derive(Clone, Debug, Default)]
pub struct ToastManager {
    /// Stack of active toasts (newest at back).
    toasts: VecDeque<Toast>,
}

impl ToastManager {
    /// Maximum number of visible toasts.
    pub const MAX_VISIBLE: usize = 5;

    /// Spacing between toasts (rows).
    pub const TOAST_GAP: u32 = 1;

    /// Toast width (characters).
    pub const TOAST_WIDTH: u32 = 40;

    /// Create a new empty manager.
    #[must_use]
    #[allow(clippy::missing_const_for_fn, clippy::must_use_candidate)] // VecDeque::new() is not const
    pub fn new() -> Self {
        Self {
            toasts: VecDeque::new(),
        }
    }

    /// Add a new toast to the stack.
    pub fn push(&mut self, toast: Toast) {
        self.toasts.push_back(toast);
        // Limit stack size
        while self.toasts.len() > Self::MAX_VISIBLE {
            self.toasts.pop_front();
        }
    }

    /// Update all toasts for a new frame.
    ///
    /// Returns the number of toasts that expired.
    pub fn tick(&mut self, dt: f32) -> usize {
        for toast in &mut self.toasts {
            toast.elapsed += dt;
        }
        // Remove expired toasts
        let before = self.toasts.len();
        self.toasts.retain(|t: &Toast| !t.is_expired());
        before - self.toasts.len()
    }

    /// Get iterator over visible toasts.
    #[must_use]
    #[allow(clippy::iter_without_into_iter)] // Simple internal iteration
    pub fn iter(&self) -> std::collections::vec_deque::Iter<'_, Toast> {
        self.toasts.iter()
    }

    /// Get the number of active toasts.
    #[must_use]
    pub fn len(&self) -> usize {
        self.toasts.len()
    }

    /// Check if there are no toasts.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    /// Clear all toasts.
    pub fn clear(&mut self) {
        self.toasts.clear();
    }
}

// ============================================================================
// Render Pass System
// ============================================================================

/// Render passes in back-to-front order.
///
/// Each pass draws on top of the previous one:
/// 1. **Background** - Fill screen with bg0
/// 2. **Chrome** - Top bar and status bar
/// 3. **Panels** - Sidebar, editor, preview, logs (each clipped)
/// 4. **Overlays** - Help, command palette, tour (semi-transparent)
/// 5. **Toasts** - Ephemeral notifications
/// 6. **Debug** - Performance overlay
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RenderPass {
    /// Fill screen with background color.
    Background = 0,
    /// Draw top bar and status bar.
    Chrome = 1,
    /// Draw main panels (sidebar, editor, preview, logs).
    Panels = 2,
    /// Draw modal overlays (help, command palette, tour).
    Overlays = 3,
    /// Draw toast notifications.
    Toasts = 4,
    /// Draw debug/performance overlay.
    Debug = 5,
}

impl RenderPass {
    /// Get all passes in order.
    pub const ALL: [Self; 6] = [
        Self::Background,
        Self::Chrome,
        Self::Panels,
        Self::Overlays,
        Self::Toasts,
        Self::Debug,
    ];
}

/// Computed panel rectangles for the current layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct PanelLayout {
    /// The layout mode in effect.
    pub mode: LayoutMode,
    /// Full screen bounds.
    pub screen: Rect,
    /// Top bar (full width, 1 row at top).
    pub top_bar: Rect,
    /// Status bar (full width, 1 row at bottom).
    pub status_bar: Rect,
    /// Content area (between top and status bar).
    pub content: Rect,
    /// Sidebar (left side of content area).
    pub sidebar: Rect,
    /// Main area (right of sidebar).
    pub main_area: Rect,
    /// Upper main area (editor + preview in Full mode).
    pub upper_main: Rect,
    /// Editor panel (left portion of upper main area in Full mode).
    pub editor: Rect,
    /// Preview panel (right portion of upper main area in Full mode).
    pub preview: Rect,
    /// Logs panel (bottom of main area, spans full width).
    pub logs: Rect,
}

impl PanelLayout {
    /// Compute panel layout from terminal dimensions.
    #[must_use]
    pub fn compute(width: u32, height: u32) -> Self {
        let mode = LayoutMode::from_size(width, height);
        let screen = Rect::from_size(width, height);

        if mode == LayoutMode::TooSmall {
            // For TooSmall, we just set screen bounds; nothing else makes sense.
            return Self {
                mode,
                screen,
                ..Self::default()
            };
        }

        // Split off top bar.
        let (top_bar, rest) = screen.split_v(layout::TOP_BAR_HEIGHT);
        // Split off status bar from bottom.
        let status_h = rest.h.saturating_sub(layout::STATUS_BAR_HEIGHT);
        let (content, status_bar) = rest.split_v(status_h);

        // Sidebar width depends on mode.
        let sidebar_w = match mode {
            LayoutMode::Full => layout::SIDEBAR_WIDTH_FULL,
            LayoutMode::Compact => layout::SIDEBAR_WIDTH_COMPACT,
            LayoutMode::Minimal | LayoutMode::TooSmall => 0,
        };

        let (sidebar, main_area) = content.split_h(sidebar_w);

        // Logs height depends on mode and available space.
        let logs_h = match mode {
            LayoutMode::Full => layout::LOGS_HEIGHT_FULL.min(main_area.h / 3),
            LayoutMode::Compact => layout::LOGS_HEIGHT_COMPACT.min(main_area.h / 3),
            LayoutMode::Minimal | LayoutMode::TooSmall => 0,
        };

        // Split main area: upper for editor/preview, lower for logs.
        let upper_h = main_area.h.saturating_sub(logs_h);
        let (upper_main, logs) = main_area.split_v(upper_h);

        // Editor/Preview split only in Full mode.
        let (editor, preview) =
            if mode == LayoutMode::Full && upper_main.w > layout::EDITOR_MIN_WIDTH {
                let preview_w = upper_main.w * layout::PREVIEW_WIDTH_RATIO / 100;
                let editor_w = upper_main.w.saturating_sub(preview_w);
                upper_main.split_h(editor_w)
            } else {
                // Compact/Minimal: editor takes all upper main area, no preview.
                (upper_main, Rect::default())
            };

        Self {
            mode,
            screen,
            top_bar,
            status_bar,
            content,
            sidebar,
            main_area,
            upper_main,
            editor,
            preview,
            logs,
        }
    }

    /// Get a panel rect by name (for tour spotlight targeting).
    ///
    /// Supported names: "sidebar", "editor", "preview", "logs", "`top_bar`", "`status_bar`"
    #[must_use]
    pub fn get_panel_rect(&self, name: &str) -> Option<Rect> {
        match name {
            "sidebar" => Some(self.sidebar),
            "editor" => Some(self.editor),
            "preview" => Some(self.preview),
            "logs" => Some(self.logs),
            "top_bar" => Some(self.top_bar),
            "status_bar" => Some(self.status_bar),
            "content" => Some(self.content),
            "main_area" => Some(self.main_area),
            _ => None,
        }
    }
}

// ============================================================================
// Application State Machine
// ============================================================================

/// Application mode (from `DEMO_SHOWCASE_KEYBINDINGS.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppMode {
    /// Standard operation, all panels interactive.
    #[default]
    Normal,
    /// Help overlay is open.
    Help,
    /// Command palette is open.
    CommandPalette,
    /// Guided tour mode.
    Tour,
}

/// Reason for application exit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExitReason {
    /// No exit yet or normal user-initiated quit.
    #[default]
    UserQuit,
    /// Exited due to --max-frames limit.
    MaxFrames,
    /// Exited after tour completion (--exit-after-tour).
    TourComplete,
}

/// Which panel has keyboard focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    /// Sidebar panel (section navigation).
    #[default]
    Sidebar,
    /// Editor panel (text editing).
    Editor,
    /// Preview panel (visual output).
    Preview,
    /// Logs panel (event stream).
    Logs,
}

impl Focus {
    /// Cycle to the next focus (Tab behavior).
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Sidebar => Self::Editor,
            Self::Editor => Self::Preview,
            Self::Preview => Self::Logs,
            Self::Logs => Self::Sidebar,
        }
    }

    /// Cycle to the previous focus (Shift+Tab behavior).
    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Sidebar => Self::Logs,
            Self::Editor => Self::Sidebar,
            Self::Preview => Self::Editor,
            Self::Logs => Self::Preview,
        }
    }
}

/// Content section being displayed/emphasized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    /// Overview / welcome screen.
    #[default]
    Overview,
    /// Editor demonstration.
    Editor,
    /// Preview panel demonstration.
    Preview,
    /// Logs panel demonstration.
    Logs,
    /// Unicode / grapheme cluster demonstration.
    Unicode,
    /// Performance / FPS demonstration.
    Performance,
    /// Drawing primitives demonstration (box styles, lines, fills).
    Drawing,
    /// Color system demonstration (gradients, alpha blending, color modes).
    Colors,
    /// Input handling demonstration (cursor styles, focus events, paste).
    Input,
    /// Editing demonstration (`EditBuffer`, undo/redo, wrap modes).
    Editing,
    /// Terminal capabilities detection.
    Capabilities,
    /// Animation easing functions demonstration.
    Animations,
}

impl Section {
    /// All sections for iteration.
    pub const ALL: [Self; 12] = [
        Self::Overview,
        Self::Editor,
        Self::Preview,
        Self::Logs,
        Self::Unicode,
        Self::Performance,
        Self::Drawing,
        Self::Colors,
        Self::Input,
        Self::Editing,
        Self::Capabilities,
        Self::Animations,
    ];

    /// Get section by index (for number key navigation).
    /// Keys 1-9 map to sections 0-8, 0 maps to section 9, - to 10, = to 11.
    #[must_use]
    pub fn from_index(idx: usize) -> Option<Self> {
        Self::ALL.get(idx).copied()
    }

    /// Look a section up by its display name, ignoring case.
    ///
    /// This is the inverse of [`name()`](Self::name) and backs `--section`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(name))
    }

    /// Every section name, comma separated, for help and error messages.
    #[must_use]
    pub fn name_list() -> String {
        Self::ALL
            .iter()
            .map(|s| s.name())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Get display name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Editor => "Editor",
            Self::Preview => "Preview",
            Self::Logs => "Logs",
            Self::Unicode => "Unicode",
            Self::Performance => "Performance",
            Self::Drawing => "Drawing",
            Self::Colors => "Colors",
            Self::Input => "Input",
            Self::Editing => "Editing",
            Self::Capabilities => "Capabilities",
            Self::Animations => "Animations",
        }
    }

    /// Get short key hint for sidebar display.
    #[must_use]
    pub const fn key_hint(self) -> &'static str {
        match self {
            Self::Overview => "1",
            Self::Editor => "2",
            Self::Preview => "3",
            Self::Logs => "4",
            Self::Unicode => "5",
            Self::Performance => "6",
            Self::Drawing => "7",
            Self::Colors => "8",
            Self::Input => "9",
            Self::Editing => "0",
            Self::Capabilities => "-",
            Self::Animations => "=",
        }
    }
}

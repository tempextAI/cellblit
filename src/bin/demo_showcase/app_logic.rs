use super::{
    Action, App, AppMode, Config, EffectiveCaps, Event, ExitReason, Focus, HelpState, KeyCode,
    KeyModifiers, MouseEventKind, Overlay, OverlayManager, PaletteState, Renderer, Section, Toast,
    TourAction, TourRunner, TourState, VecDeque, content, discover_review_root,
    emit_nonterminal_stderr, hit_ids, opentui, review,
};

impl App {
    /// Create a new app instance from config with default content.
    #[must_use]
    pub fn new(config: &Config) -> Self {
        Self::with_content(config, &content::DemoContent::default())
    }

    /// Update effective capabilities from detected terminal capabilities.
    ///
    /// Call this after the renderer is created to apply capability gating.
    pub fn update_effective_caps(&mut self, detected: Option<&opentui::terminal::Capabilities>) {
        self.effective_caps = EffectiveCaps::compute(detected, self.cap_preset);

        // Show toast if any features are degraded
        if self.effective_caps.is_degraded() {
            let msg = format!("Degraded: {}", self.effective_caps.degraded.join(", "));
            self.toasts.push(Toast::warn(msg));
        }
    }

    /// Recompute effective capabilities from the renderer and push them back.
    ///
    /// Computing and applying in one place keeps the capability panel (which
    /// reads `effective_caps`) and the bytes the renderer emits from drifting
    /// apart. Recomputing is safe to repeat: a preset can only disable, so
    /// reading back the already-lowered capabilities yields the same result.
    pub fn sync_capabilities(&mut self, renderer: &mut Renderer) {
        self.update_effective_caps(Some(renderer.capabilities()));
        self.effective_caps.apply_to(renderer.capabilities_mut());
    }

    /// Create a new app instance from config and custom demo content.
    ///
    /// This allows the demo to boot with rich content immediately visible:
    /// - Initial editor buffer with syntax-highlighted code
    /// - Log backlog for scrolling demonstration
    /// - Deterministic metrics for charts and animations
    #[must_use]
    pub fn with_content(config: &Config, demo_content: &content::DemoContent) -> Self {
        // Initialize tour runner if starting in tour mode
        let tour_runner = if config.start_in_tour {
            Some(TourRunner::new(true, config.exit_after_tour))
        } else {
            None
        };
        let review = if config.review_v1 {
            let (width, height) = config.headless_size;
            Some(
                std::env::current_dir()
                    .and_then(|dir| dir.canonicalize())
                    .and_then(|dir| discover_review_root(&dir))
                    .map_or_else(
                        |_| {
                            emit_nonterminal_stderr(format_args!(
                                "REVIEW_V1_SOURCE_ERROR category=repository root unavailable"
                            ));
                            review::ReviewScreen::unavailable(u32::from(width), u32::from(height))
                        },
                        |root| {
                            review::ReviewScreen::from_canonical_root(
                                root,
                                u32::from(width),
                                u32::from(height),
                            )
                            .unwrap_or_else(|error| {
                                emit_nonterminal_stderr(format_args!(
                                    "REVIEW_V1_SOURCE_ERROR category={}",
                                    error.category()
                                ));
                                review::ReviewScreen::unavailable(
                                    u32::from(width),
                                    u32::from(height),
                                )
                            })
                        },
                    ),
            )
        } else {
            None
        };

        Self {
            max_frames: config.max_frames,
            mode: if config.start_in_tour {
                AppMode::Tour
            } else {
                AppMode::Normal
            },
            tour_runner,
            // `--tour` shows the tour panel from the first frame, as Ctrl+T does.
            overlays: if config.start_in_tour {
                let mut overlays = OverlayManager::default();
                overlays.open(Overlay::Tour(TourState::default()));
                overlays
            } else {
                OverlayManager::default()
            },
            // Content wiring
            current_file_idx: 0,
            logs: VecDeque::from(demo_content.seed_logs.to_vec()),
            target_fps: demo_content.metric_params.target_fps,
            metrics: content::Metrics::compute(0, demo_content.metric_params.target_fps),
            // Capability preset from config (effective caps computed after renderer init)
            cap_preset: config.cap_preset,
            review,
            // `--section` picks the opening page; without it the default stands.
            section: config.start_section.unwrap_or_default(),
            ..Self::default()
        }
    }

    /// Get the current editor file content.
    #[must_use]
    pub fn current_file(&self) -> Option<&'static content::DemoFile> {
        content::DEFAULT_FILES.get(self.current_file_idx)
    }

    /// Get the current file name for display.
    #[must_use]
    pub fn current_file_name(&self) -> &'static str {
        self.current_file().map_or("untitled.txt", |f| f.name)
    }

    /// Get the current file content for the editor.
    #[must_use]
    pub fn current_file_content(&self) -> &'static str {
        self.current_file().map_or("", |f| f.text)
    }

    /// Get the current file language for syntax highlighting.
    #[must_use]
    pub fn current_file_language(&self) -> content::Language {
        self.current_file().map_or_default(|f| f.language)
    }

    /// Switch to the next file in the file list.
    pub const fn next_file(&mut self) {
        self.current_file_idx = (self.current_file_idx + 1) % content::DEFAULT_FILES.len();
    }

    /// Switch to the previous file in the file list.
    pub const fn prev_file(&mut self) {
        self.current_file_idx = if self.current_file_idx == 0 {
            content::DEFAULT_FILES.len() - 1
        } else {
            self.current_file_idx - 1
        };
    }

    /// Maximum number of log entries to retain.
    pub const MAX_LOGS: usize = 1000;

    /// Add a log entry to the log stream.
    ///
    /// Maintains bounded size by removing oldest entries when at capacity.
    pub fn add_log(&mut self, entry: content::LogEntry) {
        self.logs.push_back(entry);
        while self.logs.len() > Self::MAX_LOGS {
            self.logs.pop_front();
        }
    }

    /// Show a toast notification.
    pub fn show_toast(&mut self, toast: Toast) {
        self.toasts.push(toast);
    }

    /// Show an info toast with the given message.
    pub fn toast_info(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast::info(message));
    }

    /// Show a warning toast with the given message.
    pub fn toast_warn(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast::warn(message));
    }

    /// Show an error toast with the given message.
    pub fn toast_error(&mut self, message: impl Into<String>) {
        self.toasts.push(Toast::error(message));
    }

    /// Update metrics for the current frame.
    pub fn update_metrics(&mut self) {
        self.metrics = content::Metrics::compute(self.frame_count, self.target_fps);
    }

    // ========================================================================
    // Tour Mode Methods
    // ========================================================================

    /// Start the tour with optional auto-advance and exit settings.
    pub fn start_tour(&mut self, auto_advance: bool, exit_on_complete: bool) {
        self.mode = AppMode::Tour;
        self.tour_step = 0;
        self.tour_runner = Some(TourRunner::new(auto_advance, exit_on_complete));
        self.overlays.open(Overlay::Tour(TourState::default()));

        // Execute the first step's action
        if let Some(runner) = &self.tour_runner
            && let Some(action) = runner.execute_step_action()
        {
            self.apply_tour_action(action);
        }
    }

    /// Stop the tour and return to normal mode.
    pub const fn stop_tour(&mut self) {
        self.mode = AppMode::Normal;
        self.tour_runner = None;
        self.overlays.close();
    }

    /// Advance to the next tour step.
    pub fn tour_next_step(&mut self) {
        let current_t = self.clock.t;

        // Extract all values from runner before calling methods on self
        let (completed, step_idx, action, exit_on_complete) = {
            let Some(runner) = self.tour_runner.as_mut() else {
                return;
            };
            let completed = runner.next_step(current_t);
            let step_idx = runner.step_idx;
            let action = runner.execute_step_action();
            let exit_on_complete = runner.exit_on_complete;
            (completed, step_idx, action, exit_on_complete)
        };

        // Now we can use self freely
        self.tour_step = step_idx;

        // Execute the new step's action
        if let Some(action) = action {
            self.apply_tour_action(action);
        }
        self.sync_tour_overlay(step_idx, action);

        // Check for completion
        if completed && exit_on_complete {
            self.should_quit = true;
            self.exit_reason = ExitReason::TourComplete;
        }
    }

    /// Go back to the previous tour step.
    pub fn tour_prev_step(&mut self) {
        let current_t = self.clock.t;

        // Extract all values from runner before calling methods on self
        let (step_idx, action) = {
            let Some(runner) = self.tour_runner.as_mut() else {
                return;
            };
            runner.prev_step(current_t);
            let step_idx = runner.step_idx;
            let action = runner.execute_step_action();
            (step_idx, action)
        };

        // Now we can use self freely
        self.tour_step = step_idx;

        // Execute the step's action
        if let Some(action) = action {
            self.apply_tour_action(action);
        }
        self.sync_tour_overlay(step_idx, action);
    }

    /// Show the tour panel at `step_idx` after the step's action has run.
    ///
    /// A step that opens another overlay (the palette step) keeps that overlay
    /// on screen. Any other step brings the tour panel back, so the panel
    /// returns after the palette closes and when the user steps back past it.
    pub(super) fn sync_tour_overlay(&mut self, step_idx: usize, action: Option<TourAction>) {
        if let Some(Overlay::Tour(ref mut tour_state)) = self.overlays.active {
            tour_state.step = step_idx;
        } else if !matches!(action, Some(TourAction::OpenHelp | TourAction::OpenPalette)) {
            self.overlays.open(Overlay::Tour(TourState {
                step: step_idx,
                spotlight: None,
            }));
        }
    }

    /// Handle an input event and return the resulting action.
    pub fn handle_event(&mut self, event: &Event) -> Action {
        if self
            .review
            .as_mut()
            .is_some_and(|review| review.handle_event(event))
        {
            return Action::None;
        }

        // Parse event into action.
        let action = self.event_to_action(event);

        // Apply action to state.
        self.apply_action(&action);

        action
    }

    pub(super) fn review_visible(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(review::ReviewScreen::visible)
    }

    /// Convert an event to an action based on current mode.
    pub(super) fn event_to_action(&self, event: &Event) -> Action {
        match event {
            Event::Key(key) => self.key_to_action(key),
            // Mouse and Paste are handled separately in their respective panels;
            // the showcase reads the scheme from the renderer, not the event.
            Event::Mouse(_) | Event::Paste(_) | Event::ColorScheme(_) => Action::None,
            Event::FocusGained => Action::FocusChanged(true),
            Event::FocusLost => Action::FocusChanged(false),
            Event::Resize(resize) => {
                Action::Resize(u32::from(resize.width), u32::from(resize.height))
            }
        }
    }

    /// Convert a key event to an action.
    pub(super) fn key_to_action(&self, key: &opentui::input::KeyEvent) -> Action {
        // Global shortcuts (always active)
        match (key.code, key.modifiers.contains(KeyModifiers::CTRL)) {
            (KeyCode::Char('q'), true) => return Action::Quit,
            (KeyCode::F(1), _) => return Action::ToggleHelp,
            (KeyCode::Char('p'), true) => return Action::TogglePalette,
            (KeyCode::Char('t'), true) => return Action::ToggleTour,
            (KeyCode::Char('r'), true) => return Action::ForceRedraw,
            (KeyCode::Char('d'), true) => return Action::ToggleDebug,
            (KeyCode::Char('n'), true) => return Action::CycleTheme,
            (KeyCode::Tab, _) if !key.modifiers.contains(KeyModifiers::SHIFT) => {
                return Action::CycleFocusForward;
            }
            (KeyCode::Tab | KeyCode::BackTab, _) => {
                return Action::CycleFocusBackward;
            }
            _ => {}
        }

        // Number keys for section navigation (in Normal mode)
        // Keys 1-9 map to sections 0-8, 0 maps to section 9, - to 10, = to 11
        if self.mode == AppMode::Normal {
            let idx = match key.code {
                KeyCode::Char(c @ '1'..='9') => Some((c as usize) - ('1' as usize)),
                KeyCode::Char('0') => Some(9),  // Editing section
                KeyCode::Char('-') => Some(10), // Capabilities section
                KeyCode::Char('=') => Some(11), // Animations section
                _ => None,
            };
            if let Some(idx) = idx
                && let Some(section) = Section::from_index(idx)
            {
                return Action::NavigateSection(section);
            }
        }

        // Mode-specific handling
        match self.mode {
            AppMode::Normal => {
                if key.code == KeyCode::Esc {
                    return Action::Quit;
                }
                Action::None
            }
            AppMode::Help => {
                if key.code == KeyCode::Esc {
                    return Action::CloseOverlay;
                }
                Action::None
            }
            AppMode::CommandPalette => {
                match key.code {
                    KeyCode::Esc => return Action::CloseOverlay,
                    KeyCode::Up => return Action::PaletteUp,
                    KeyCode::Down => return Action::PaletteDown,
                    KeyCode::Enter => return Action::PaletteExecute,
                    KeyCode::Backspace => return Action::PaletteBackspace,
                    KeyCode::Char(c) => return Action::PaletteChar(c),
                    _ => {}
                }
                Action::None
            }
            AppMode::Tour => match key.code {
                KeyCode::Esc => Action::ToggleTour,
                KeyCode::Enter => Action::TourNext,
                KeyCode::Backspace => Action::TourPrev,
                _ => Action::None,
            },
        }
    }

    /// Convert a mouse hit ID to an action.
    ///
    /// This method maps hit test results to app actions for mouse interactions.
    pub(super) fn hit_to_action(hit_id: u32, kind: MouseEventKind) -> Action {
        use hit_ids::{
            BTN_HELP, BTN_PALETTE, BTN_THEME, BTN_TOUR, OVERLAY_CLOSE, PALETTE_ITEM_BASE,
            PANEL_EDITOR, PANEL_LOGS, PANEL_PREVIEW, PANEL_SIDEBAR, SIDEBAR_ROW_BASE,
        };

        // Only respond to press events (not release/move)
        if kind != MouseEventKind::Press {
            return Action::None;
        }

        match hit_id {
            // Chrome buttons
            BTN_HELP => Action::ToggleHelp,
            BTN_PALETTE => Action::TogglePalette,
            BTN_TOUR => Action::ToggleTour,
            BTN_THEME => Action::CycleTheme,

            // Panel focus areas
            PANEL_SIDEBAR => Action::SetFocus(Focus::Sidebar),
            PANEL_EDITOR => Action::SetFocus(Focus::Editor),
            PANEL_PREVIEW => Action::SetFocus(Focus::Preview),
            PANEL_LOGS => Action::SetFocus(Focus::Logs),

            // Sidebar rows (click to navigate section)
            id if (SIDEBAR_ROW_BASE..SIDEBAR_ROW_BASE + 100).contains(&id) => {
                let idx = (id - SIDEBAR_ROW_BASE) as usize;
                Section::from_index(idx).map_or(Action::None, Action::NavigateSection)
            }

            // Palette items (click to select and execute)
            id if (PALETTE_ITEM_BASE..PALETTE_ITEM_BASE + 100).contains(&id) => {
                let idx = (id - PALETTE_ITEM_BASE) as usize;
                Action::PaletteClick(idx)
            }

            // Overlay close button
            OVERLAY_CLOSE => Action::CloseOverlay,

            // No hit or unknown ID
            _ => Action::None,
        }
    }

    /// Mapping from command palette command indices to actions.
    const PALETTE_ACTIONS: [Action; 18] = [
        Action::ToggleHelp,
        Action::ToggleTour,
        Action::CycleTheme,
        Action::ForceRedraw,
        Action::ToggleDebug,
        Action::NavigateSection(Section::Overview),
        Action::NavigateSection(Section::Editor),
        Action::NavigateSection(Section::Preview),
        Action::NavigateSection(Section::Logs),
        Action::NavigateSection(Section::Unicode),
        Action::NavigateSection(Section::Performance),
        Action::NavigateSection(Section::Drawing),
        Action::NavigateSection(Section::Colors),
        Action::NavigateSection(Section::Input),
        Action::NavigateSection(Section::Editing),
        Action::NavigateSection(Section::Capabilities),
        Action::NavigateSection(Section::Animations),
        Action::Quit,
    ];

    /// Apply an action to update state.
    pub(super) fn apply_action(&mut self, action: &Action) {
        match action {
            Action::Quit => self.should_quit = true,
            Action::ForceRedraw => self.force_redraw = true,
            Action::ToggleDebug => self.show_debug = !self.show_debug,
            Action::CycleTheme => self.ui_theme = self.ui_theme.next(),
            Action::FocusChanged(gained) => self.paused = !gained,
            Action::ToggleHelp
            | Action::TogglePalette
            | Action::ToggleTour
            | Action::CloseOverlay => self.apply_overlay_action(action),
            Action::CycleFocusForward
            | Action::CycleFocusBackward
            | Action::SetFocus(_)
            | Action::NavigateSection(_)
            | Action::TourNext
            | Action::TourPrev => self.apply_navigation_action(action),
            Action::PaletteUp
            | Action::PaletteDown
            | Action::PaletteBackspace
            | Action::PaletteChar(_)
            | Action::PaletteExecute
            | Action::PaletteClick(_) => self.apply_palette_action(action),
            // Resize is handled in render loop, None is a no-op
            Action::Resize(_, _) | Action::None => {}
        }
    }

    fn apply_overlay_action(&mut self, action: &Action) {
        match action {
            Action::ToggleHelp => self.toggle_help(),
            Action::TogglePalette => self.toggle_palette(),
            Action::ToggleTour => self.toggle_tour(),
            Action::CloseOverlay => {
                self.mode = AppMode::Normal;
                self.overlays.close();
            }
            _ => {}
        }
    }

    fn toggle_help(&mut self) {
        if self.mode == AppMode::Help {
            self.mode = AppMode::Normal;
            self.overlays.close();
        } else {
            self.mode = AppMode::Help;
            self.overlays.open(Overlay::Help(HelpState::default()));
        }
    }

    fn toggle_palette(&mut self) {
        if self.mode == AppMode::CommandPalette {
            self.mode = AppMode::Normal;
            self.overlays.close();
        } else {
            self.mode = AppMode::CommandPalette;
            let mut state = PaletteState::default();
            state.update_filter(); // Initialize with all commands
            self.overlays.open(Overlay::Palette(state));
        }
    }

    fn toggle_tour(&mut self) {
        if self.mode == AppMode::Tour {
            self.mode = AppMode::Normal;
            self.tour_runner = None;
            self.overlays.close();
            return;
        }
        self.mode = AppMode::Tour;
        self.tour_step = 0;
        // Create tour runner with auto-advance but no exit-on-complete
        // (exit-on-complete is only set via --exit-after-tour CLI flag)
        self.tour_runner = Some(TourRunner::new(true, false));
        self.overlays.open(Overlay::Tour(TourState::default()));
        // Execute first step's action immediately
        if let Some(action) = self
            .tour_runner
            .as_ref()
            .and_then(TourRunner::execute_step_action)
        {
            self.apply_tour_action(action);
        }
    }

    fn apply_navigation_action(&mut self, action: &Action) {
        match action {
            Action::CycleFocusForward if self.mode == AppMode::Normal => {
                self.focus = self.focus.next();
            }
            Action::CycleFocusBackward if self.mode == AppMode::Normal => {
                self.focus = self.focus.prev();
            }
            Action::SetFocus(focus) if self.mode == AppMode::Normal => {
                self.focus = *focus;
            }
            Action::NavigateSection(section) => {
                self.section = *section;
            }
            Action::TourNext => self.tour_next_step(),
            Action::TourPrev => self.tour_prev_step(),
            _ => {}
        }
    }

    fn apply_palette_action(&mut self, action: &Action) {
        match action {
            Action::PaletteUp => self.with_palette_mut(PaletteState::select_prev),
            Action::PaletteDown => self.with_palette_mut(PaletteState::select_next),
            Action::PaletteBackspace => self.with_palette_mut(|state| {
                state.query.pop();
                state.update_filter();
            }),
            Action::PaletteChar(c) => self.with_palette_mut(|state| {
                state.query.push(*c);
                state.update_filter();
            }),
            Action::PaletteExecute => self.execute_palette_command(),
            Action::PaletteClick(idx) => self.click_palette_item(*idx),
            _ => {}
        }
    }

    fn with_palette_mut(&mut self, update: impl FnOnce(&mut PaletteState)) {
        if let Some(Overlay::Palette(state)) = &mut self.overlays.active {
            update(state);
        }
    }

    fn selected_palette_command(&self) -> Option<(&'static str, Action)> {
        let Some(Overlay::Palette(state)) = &self.overlays.active else {
            return None;
        };
        let &cmd_idx = state.filtered.get(state.selected)?;
        let (name, _) = PaletteState::COMMANDS[cmd_idx];
        let action = Self::PALETTE_ACTIONS.get(cmd_idx)?.clone();
        Some((name, action))
    }

    fn execute_palette_command(&mut self) {
        // Get the selected command name and action before closing
        let cmd_info = self.selected_palette_command();
        // Close the palette first
        self.mode = AppMode::Normal;
        self.overlays.close();
        // Then execute the command if any, with toast notification
        if let Some((name, cmd)) = cmd_info {
            // Show toast for non-quit commands
            if !matches!(cmd, Action::Quit) {
                self.toast_info(format!("Executed: {name}"));
            }
            self.apply_action(&cmd);
        }
    }

    fn click_palette_item(&mut self, idx: usize) {
        // Click on palette item - select it and execute
        self.with_palette_mut(|state| {
            if idx < state.filtered.len() {
                state.selected = idx;
            }
        });
        // Now execute via PaletteExecute
        self.apply_action(&Action::PaletteExecute);
    }

    /// Update app state for a new frame.
    #[allow(clippy::missing_const_for_fn, clippy::must_use_candidate)] // const fn with &mut self not stable
    pub fn tick(&mut self) {
        // Update animation clock first (respects pause state)
        self.clock.tick(self.paused);

        self.frame_count = self.frame_count.wrapping_add(1);

        // Update deterministic metrics for this frame
        self.update_metrics();

        // Clear force redraw flag after use
        self.force_redraw = false;

        // Update overlay animations with dt from clock
        self.overlays.tick(self.clock.dt);

        // Update toast lifetimes
        self.toasts.tick(self.clock.dt);

        // Tour mode: tick the tour runner and apply actions
        if self.mode == AppMode::Tour {
            self.tick_tour();
        }

        // If overlay finished closing, ensure mode is Normal (but not during tour)
        if !self.overlays.is_active() && self.mode != AppMode::Normal && self.mode != AppMode::Tour
        {
            // Overlay closed, sync mode
            self.mode = AppMode::Normal;
        }

        // Check max frames limit
        if let Some(max) = self.max_frames
            && self.frame_count >= max
        {
            self.should_quit = true;
            self.exit_reason = ExitReason::MaxFrames;
        }
    }

    /// Handle terminal resize event.
    ///
    /// Called when the terminal is resized. This method:
    /// - Resets any scroll positions that might be out of bounds
    /// - Pushes a toast notification with the new size
    /// - Sets `force_redraw` to ensure immediate visual update
    pub fn handle_resize(&mut self, width: u32, height: u32) {
        if let Some(review) = self.review.as_mut() {
            review.resize(width, height);
        }

        // Reset overlay scroll positions if active
        if let Some(Overlay::Help(ref mut state)) = self.overlays.active {
            state.scroll = 0;
        }

        // Push a toast notification
        self.toasts
            .push(Toast::info(format!("Resized to {width}×{height}")));

        // Force a full redraw
        self.force_redraw = true;
    }

    /// Tick the tour runner and apply any resulting actions.
    pub(super) fn tick_tour(&mut self) {
        let current_t = self.clock.t;

        // Get mutable access to tour runner and extract needed data
        let Some(runner) = self.tour_runner.as_mut() else {
            return;
        };

        // Check for auto-advance
        if runner.should_auto_advance(current_t) {
            let is_last = runner.next_step(current_t);

            // Extract values before releasing the borrow
            let action = runner.execute_step_action();
            let step_idx = runner.step_idx;
            let exit_on_complete = runner.exit_on_complete;

            // Sync tour_step for display
            self.tour_step = step_idx;

            // Execute the new step's action (now runner borrow is released)
            if let Some(action) = action {
                self.apply_tour_action(action);
            }
            self.sync_tour_overlay(step_idx, action);

            // Handle tour completion
            if is_last && exit_on_complete {
                self.should_quit = true;
                self.exit_reason = ExitReason::TourComplete;
            }
        }
    }

    /// Apply a tour action to the app state.
    pub(super) fn apply_tour_action(&mut self, action: TourAction) {
        match action {
            TourAction::None => {}
            TourAction::SetFocus(focus) => {
                self.focus = focus;
            }
            TourAction::SetSection(section) => {
                self.section = section;
            }
            TourAction::OpenHelp => {
                if self.mode != AppMode::Help {
                    self.overlays.open(Overlay::Help(HelpState::default()));
                }
            }
            TourAction::OpenPalette => {
                if self.mode != AppMode::CommandPalette {
                    let mut state = PaletteState::default();
                    state.update_filter();
                    self.overlays.open(Overlay::Palette(state));
                }
            }
            TourAction::CloseOverlay => {
                self.overlays.close();
            }
            TourAction::CycleTheme => {
                self.ui_theme = self.ui_theme.next();
            }
            TourAction::ShowDebug => {
                self.show_debug = true;
            }
        }
    }

    /// Get the current mode name for display.
    #[must_use]
    pub const fn mode_name(&self) -> &'static str {
        match self.mode {
            AppMode::Normal => "Normal",
            AppMode::Help => "Help",
            AppMode::CommandPalette => "Palette",
            AppMode::Tour => "Tour",
        }
    }

    /// Get the current focus name for display.
    #[must_use]
    pub const fn focus_name(&self) -> &'static str {
        match self.focus {
            Focus::Sidebar => "Sidebar",
            Focus::Editor => "Editor",
            Focus::Preview => "Preview",
            Focus::Logs => "Logs",
        }
    }
}

// ============================================================================
// Input Pump
// ============================================================================

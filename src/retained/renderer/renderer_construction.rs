use super::{
    AnimationClock, BTreeMap, Capabilities, CliRenderer, CliRendererConfig,
    DEFAULT_CAPTURED_STDOUT_MAX_BYTES, DEFAULT_MAX_FRAME_BYTES, FrameSideband, HashMap, HitGrid,
    InputBuffer, InputParser, Instant, KeyListeners, KittyKeyboardOptions, OptimizedBuffer,
    Renderable, Renderer, RendererOptions, RootRenderable, ScreenMode, ScrollbackCommit,
    ScrollbackError, ScrollbackQueue, ScrollbackRenderContext, ScrollbackSurface,
    ScrollbackSurfaceOptions, ScrollbackWriter, SystemClock, io, kitty_status, post_process, stats,
};

/// Upstream default ID for [`CliRenderer`]'s root container (`Renderable.ts`).
const DEFAULT_ROOT_ID: &str = "__root__";

const fn split_footer_height_for_config(config: &CliRendererConfig) -> Option<u32> {
    match config.screen_mode {
        ScreenMode::SplitFooter { footer_height } => Some(footer_height),
        ScreenMode::AlternateScreen => match config.experimental_split_height {
            Some(height) if height > 0 => Some(height),
            _ => None,
        },
        ScreenMode::MainScreen => None,
    }
}

fn renderer_options_for_config(config: &CliRendererConfig) -> RendererOptions {
    RendererOptions {
        use_alt_screen: config.use_alternate_screen
            && !matches!(config.screen_mode, ScreenMode::MainScreen),
        enable_mouse: config.use_mouse,
        query_capabilities: !config.testing,
        ..RendererOptions::default()
    }
}

impl CliRenderer {
    /// Create a headless renderer (no terminal output). For testing and headless use.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self::from_config_headless(CliRendererConfig {
            width,
            height,
            ..CliRendererConfig::default()
        })
    }

    /// Create a headless renderer from a Rust-native config object.
    ///
    /// Size, background color, console mode, Kitty image transport, remote
    /// hint, and stats settings are applied; terminal-only and scheduler
    /// options are carried and read back through [`CliRenderer::config`].
    #[must_use]
    pub fn from_config_headless(mut config: CliRendererConfig) -> Self {
        let (width, height) = crate::buffer::bound_allocation(
            config.width,
            config.height,
            std::mem::size_of::<crate::Cell>(),
        );
        config.width = width;
        config.height = height;
        let console_mode = config.console_mode;
        let kitty_file_transport = std::cell::RefCell::new(
            crate::retained::kitty_file_transport::KittyFileTransport::new(),
        );
        let mut kitty_status = kitty_status::KittyTransportTracker::new();
        kitty_status.request(config.kitty_image_transport, false);
        kitty_status.sync_file_transport(&kitty_file_transport.borrow());
        let mut headless_capabilities = Capabilities::default();
        if let Some(remote) = config.remote {
            headless_capabilities.remote = remote;
        }
        let back_buffer = OptimizedBuffer::new(width, height);
        Self {
            root: RootRenderable::new(DEFAULT_ROOT_ID),
            config,
            back_buffer,
            primitive: None,
            clock: Box::new(SystemClock::new()),
            animation_clock_origin: Instant::now(),
            animation_clock: AnimationClock::new(),
            last_frame: Instant::now(),
            frame_callbacks: Vec::new(),
            layout_changed_callbacks: Vec::new(),
            post_process: post_process::PostProcessFns::default(),
            next_frame_callback_id: 0,
            next_layout_changed_callback_id: 0,
            last_layout_snapshot: None,
            frame_id: 0,
            render_requested: false,
            destroyed: false,
            selection_update_pending: false,
            scrollback_queue: ScrollbackQueue::new(),
            pending_stdout_row: String::new(),
            pending_stdout_utf8: Vec::new(),
            stdout_max_bytes: DEFAULT_CAPTURED_STDOUT_MAX_BYTES,
            stdout_backpressure: false,
            stdout_dropped_lines: 0,
            stdout_drain_listeners: Vec::new(),
            max_frame_bytes: Some(DEFAULT_MAX_FRAME_BYTES),
            frame_dropped_listeners: Vec::new(),
            image_uploads_pending: false,
            headless_dropped_frames: 0,
            headless_dropped_frame_bytes: 0,
            scrollback_tail_column: 0,
            queued_scrollback_tail: None,
            headless_capabilities,
            headless_cell_pixel_size: None,
            headless_resolution: None,
            console_mode,
            kitty_status,
            kitty_file_transport,
            headless_sideband: FrameSideband::default(),
            sideband_teardowns: BTreeMap::new(),
            sideband_teardowns_next: BTreeMap::new(),
            headless_kitty_epoch: 0,
            hit_grid: HitGrid::new(width, height),
            hit_handles: Vec::new(),
            hit_rects: HashMap::new(),
            pressed_renderable: None,
            left_pressed_renderable: None,
            captured_renderable: None,
            last_drag: None,
            last_over_renderable: None,
            latest_pointer: None,
            selection: None,
            selection_containers: Vec::new(),
            last_selection_click: None,
            selection_finished: false,
            selection_bg: None,
            selection_fg: None,
            key_listeners: KeyListeners::default(),
            input_parser: InputParser::new(),
            input_buffer: InputBuffer::new(),
            reuse_clean_frames: false,
            verify_frame_diff: crate::renderer::verify_frame_diff_env_enabled(),
            clean_frame_state: None,
            frame_stats: stats::FrameStats::default(),
            last_width_method: None,
            band_repaint: super::renderer_bands::BandRepaintState::default(),
            headless_gpu_front: None,
            headless_gpu_diff: crate::renderer::BufferDiff::with_capacity(0),
            headless_gpu_frame_seq: 0,
            headless_links: crate::link::LinkPool::new(),
            last_paint_link_key: None,
            media_budget: crate::media_budget::ViewportMediaBudget::new(),
        }
    }

    /// Create a renderer connected to the real terminal.
    ///
    /// # Errors
    ///
    /// Propagates the terminal setup error from the primitive renderer.
    pub fn with_terminal(width: u32, height: u32) -> io::Result<Self> {
        Self::with_terminal_config(CliRendererConfig {
            width,
            height,
            ..CliRendererConfig::default()
        })
    }

    /// Create a terminal-backed renderer from a Rust-native config object.
    ///
    /// Applies size, background color, screen mode, alternate-screen toggle,
    /// capability query toggle (`testing`), mouse tracking, Kitty keyboard
    /// flags, external output mode, console mode, Kitty image transport,
    /// remote-session hint, stats settings, and Ctrl+C teardown. Carried
    /// scheduler and overlay fields are stored and read back through
    /// [`CliRenderer::config`].
    ///
    /// # Errors
    ///
    /// Propagates the terminal setup error from the primitive renderer.
    pub fn with_terminal_config(mut config: CliRendererConfig) -> io::Result<Self> {
        let (width, height) = crate::buffer::bound_allocation(
            config.width,
            config.height,
            std::mem::size_of::<crate::Cell>(),
        );
        config.width = width;
        config.height = height;
        let renderer_options = renderer_options_for_config(&config);
        let primitive = if let Some(footer_height) = split_footer_height_for_config(&config) {
            Renderer::new_split_footer(width, height, footer_height, renderer_options)?
        } else {
            Renderer::new_with_options(width, height, renderer_options)?
        };
        let mut renderer = Self::with_primitive(config, primitive);
        renderer.sync_kitty_keyboard()?;
        Ok(renderer)
    }

    /// Create a full-screen terminal-backed renderer writing all startup,
    /// frame, sideband, and teardown bytes to `writer` instead of stdout.
    ///
    /// Behavior matches [`with_terminal_config`](Self::with_terminal_config),
    /// routing output through [`Renderer::new_with_writer`] (or
    /// [`Renderer::new_split_footer_with_writer`] when `config` requests
    /// split-footer mode).
    ///
    /// # Errors
    ///
    /// Propagates the terminal setup error from the primitive renderer.
    pub fn with_terminal_config_and_writer(
        mut config: CliRendererConfig,
        writer: Box<dyn io::Write + Send>,
    ) -> io::Result<Self> {
        let (width, height) = crate::buffer::bound_allocation(
            config.width,
            config.height,
            std::mem::size_of::<crate::Cell>(),
        );
        config.width = width;
        config.height = height;
        let renderer_options = renderer_options_for_config(&config);
        let primitive = if let Some(footer_height) = split_footer_height_for_config(&config) {
            Renderer::new_split_footer_with_writer(
                width,
                height,
                footer_height,
                renderer_options,
                writer,
            )?
        } else {
            Renderer::new_with_writer(width, height, renderer_options, writer)?
        };
        let mut renderer = Self::with_primitive(config, primitive);
        renderer.sync_kitty_keyboard()?;
        Ok(renderer)
    }

    /// Create an unmanaged full-screen retained renderer writing frame and
    /// sideband bytes to `writer` with zero startup/teardown terminal escape
    /// sequences.
    ///
    /// Uses [`Renderer::new_unmanaged_with_writer`], making full-screen
    /// retained ANSI output deterministic in headless tests and harnesses.
    ///
    /// # Errors
    ///
    /// Propagates any error from [`Renderer::new_unmanaged_with_writer`].
    pub fn with_terminal_unmanaged_writer(
        mut config: CliRendererConfig,
        writer: Box<dyn io::Write + Send>,
    ) -> io::Result<Self> {
        let (width, height) = crate::buffer::bound_allocation(
            config.width,
            config.height,
            std::mem::size_of::<crate::Cell>(),
        );
        config.width = width;
        config.height = height;
        let primitive = Renderer::new_unmanaged_with_writer(width, height, writer)?;
        Ok(Self::with_primitive(config, primitive))
    }

    /// Create a terminal-backed renderer that draws its tree in a footer on
    /// the primary screen, with scrollback output above it.
    ///
    /// Upstream calls this the `split-footer` screen mode. `config.width` and
    /// `config.height` are the terminal's size, and
    /// [`terminal_height`](Self::terminal_height) keeps reporting it. The tree
    /// is laid out in a render area `footer_height` rows tall (fewer when the
    /// terminal is shorter): row 0 is the footer's first row. Mouse events
    /// above the footer are dropped and the rest are moved into footer rows.
    /// The footer starts below the cursor once input passed through
    /// [`filter_input`](Self::filter_input) has delivered the startup cursor
    /// report; until then, for at most 120 ms, `render_frame` writes nothing,
    /// and [`take_render_request`](Self::take_render_request) reports when the
    /// report arrives.
    ///
    /// Set [`ExternalOutputMode::CaptureStdout`](crate::retained::ExternalOutputMode::CaptureStdout) to append output with
    /// [`write_to_scrollback`](Self::write_to_scrollback) and
    /// [`capture_stdout_to_scrollback`](Self::capture_stdout_to_scrollback).
    /// [`render_frame`](Self::render_frame) writes the queued output above the
    /// footer in the same terminal write as the footer, so the application
    /// does not drain the queue itself. See
    /// [`Renderer::new_split_footer`] for what reaches the terminal.
    ///
    /// This constructor does not enter raw mode. Call
    /// [`enter_raw_mode`](Self::enter_raw_mode) next. That arms the suspend,
    /// terminate, and panic restore paths, which reset the scroll region a
    /// frame sets. A guard the application holds from
    /// [`enable_raw_mode`](crate::terminal::enable_raw_mode) arms none of
    /// them, so a signal that stops the process in the middle of a frame can
    /// leave that frame's scroll region set.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `footer_height` is 0, and the
    /// terminal setup error otherwise.
    pub fn with_terminal_split_footer(
        mut config: CliRendererConfig,
        footer_height: u32,
    ) -> io::Result<Self> {
        let (width, height) = crate::buffer::bound_allocation(
            config.width,
            config.height,
            std::mem::size_of::<crate::Cell>(),
        );
        config.width = width;
        config.height = height;
        let primitive = Renderer::new_split_footer(
            width,
            height,
            footer_height,
            RendererOptions {
                enable_mouse: config.use_mouse,
                query_capabilities: !config.testing,
                ..RendererOptions::default()
            },
        )?;
        let mut renderer = Self::with_primitive(config, primitive);
        renderer.sync_kitty_keyboard()?;
        Ok(renderer)
    }

    /// Create a split-footer renderer writing all terminal output to `writer`
    /// instead of stdout.
    ///
    /// Behavior matches [`with_terminal_split_footer`](Self::with_terminal_split_footer),
    /// while routing all ANSI output through `writer` via
    /// [`Renderer::new_split_footer_with_writer`].
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `footer_height` is 0, and the
    /// terminal setup error otherwise.
    pub fn with_terminal_split_footer_and_writer(
        mut config: CliRendererConfig,
        footer_height: u32,
        writer: Box<dyn io::Write + Send>,
    ) -> io::Result<Self> {
        let (width, height) = crate::buffer::bound_allocation(
            config.width,
            config.height,
            std::mem::size_of::<crate::Cell>(),
        );
        config.width = width;
        config.height = height;
        let primitive = Renderer::new_split_footer_with_writer(
            width,
            height,
            footer_height,
            RendererOptions {
                enable_mouse: config.use_mouse,
                query_capabilities: !config.testing,
                ..RendererOptions::default()
            },
            writer,
        )?;
        let mut renderer = Self::with_primitive(config, primitive);
        renderer.sync_kitty_keyboard()?;
        Ok(renderer)
    }

    /// Push or pop the Kitty keyboard protocol so the terminal holds the
    /// flags `use_kitty_keyboard` asks for. Headless renderers write nothing.
    pub(super) fn sync_kitty_keyboard(&mut self) -> io::Result<()> {
        let flags = self
            .config
            .use_kitty_keyboard
            .map_or(0, KittyKeyboardOptions::flags);
        match self.primitive.as_mut() {
            Some(renderer) if renderer.kitty_keyboard_flags() != flags => {
                renderer.enable_kitty_keyboard(flags)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn with_primitive(config: CliRendererConfig, mut primitive: Renderer) -> Self {
        let (width, height) = primitive.size();
        if let Some(remote) = config.remote {
            primitive.set_remote(remote);
        }
        let console_mode = config.console_mode;
        let mut kitty_file_transport =
            crate::retained::kitty_file_transport::KittyFileTransport::new();
        let eligible_local_kitty = crate::retained::kitty_file_transport_eligible(
            crate::retained::KittyFileTransportPlatform::current(),
            primitive.is_remote(),
            primitive.capabilities().tmux,
            primitive.capabilities().kitty_graphics,
        );
        kitty_file_transport.on_request(
            config.kitty_image_transport,
            true,
            eligible_local_kitty,
            Instant::now(),
        );
        let mut kitty_status = kitty_status::KittyTransportTracker::new();
        kitty_status.request(config.kitty_image_transport, true);
        kitty_status.sync_file_transport(&kitty_file_transport);
        let kitty_file_transport = std::cell::RefCell::new(kitty_file_transport);
        let mut headless_capabilities = Capabilities::default();
        if let Some(remote) = config.remote {
            headless_capabilities.remote = remote;
        }
        // Terminal-backed renderers draw directly into `primitive.buffer()`;
        // keep `back_buffer` minimal until `render_frame_headless` is actually called.
        let back_buffer = OptimizedBuffer::new(1, 1);
        Self {
            root: RootRenderable::new(DEFAULT_ROOT_ID),
            config,
            back_buffer,
            primitive: Some(primitive),
            clock: Box::new(SystemClock::new()),
            animation_clock_origin: Instant::now(),
            animation_clock: AnimationClock::new(),
            last_frame: Instant::now(),
            frame_callbacks: Vec::new(),
            layout_changed_callbacks: Vec::new(),
            post_process: post_process::PostProcessFns::default(),
            next_frame_callback_id: 0,
            next_layout_changed_callback_id: 0,
            last_layout_snapshot: None,
            frame_id: 0,
            render_requested: false,
            destroyed: false,
            selection_update_pending: false,
            scrollback_queue: ScrollbackQueue::new(),
            pending_stdout_row: String::new(),
            pending_stdout_utf8: Vec::new(),
            stdout_max_bytes: DEFAULT_CAPTURED_STDOUT_MAX_BYTES,
            stdout_backpressure: false,
            stdout_dropped_lines: 0,
            stdout_drain_listeners: Vec::new(),
            max_frame_bytes: Some(DEFAULT_MAX_FRAME_BYTES),
            frame_dropped_listeners: Vec::new(),
            image_uploads_pending: false,
            headless_dropped_frames: 0,
            headless_dropped_frame_bytes: 0,
            scrollback_tail_column: 0,
            queued_scrollback_tail: None,
            headless_capabilities,
            headless_cell_pixel_size: None,
            headless_resolution: None,
            console_mode,
            kitty_status,
            kitty_file_transport,
            headless_sideband: FrameSideband::default(),
            sideband_teardowns: BTreeMap::new(),
            sideband_teardowns_next: BTreeMap::new(),
            headless_kitty_epoch: 0,
            hit_grid: HitGrid::new(width, height),
            hit_handles: Vec::new(),
            hit_rects: HashMap::new(),
            pressed_renderable: None,
            left_pressed_renderable: None,
            captured_renderable: None,
            last_drag: None,
            last_over_renderable: None,
            latest_pointer: None,
            selection: None,
            selection_containers: Vec::new(),
            last_selection_click: None,
            selection_finished: false,
            selection_bg: None,
            selection_fg: None,
            key_listeners: KeyListeners::default(),
            input_parser: InputParser::new(),
            input_buffer: InputBuffer::new(),
            reuse_clean_frames: false,
            verify_frame_diff: crate::renderer::verify_frame_diff_env_enabled(),
            clean_frame_state: None,
            frame_stats: stats::FrameStats::default(),
            last_width_method: None,
            band_repaint: super::renderer_bands::BandRepaintState::default(),
            headless_gpu_front: None,
            headless_gpu_diff: crate::renderer::BufferDiff::with_capacity(0),
            headless_gpu_frame_seq: 0,
            headless_links: crate::link::LinkPool::new(),
            last_paint_link_key: None,
            media_budget: crate::media_budget::ViewportMediaBudget::new(),
        }
    }

    /// The size the tree is laid out and drawn in: the footer in
    /// split-footer mode, the configured size otherwise.
    pub(super) fn render_size(&self) -> (u32, u32) {
        match &self.primitive {
            Some(renderer) if renderer.is_split_footer() => renderer.size(),
            _ => (self.config.width, self.config.height),
        }
    }

    /// The renderer's configuration, including every carried option.
    ///
    /// Nothing the renderer was created with is discarded, so an application
    /// that honors an option the renderer does not apply reads it back here.
    /// `width`, `height`, and `background_color` always report the renderer's
    /// live values, not only the ones it was constructed with.
    #[must_use]
    pub const fn config(&self) -> &CliRendererConfig {
        &self.config
    }

    /// Mutable access to the renderer's configuration.
    ///
    /// Upstream exposes runtime setters for several of the carried options
    /// (`targetFps`, `useMouse`, `externalOutputMode`, `useKittyKeyboard`);
    /// this is the equivalent. Changing a carried option changes what the
    /// renderer reports, not what it does. `use_kitty_keyboard` is applied:
    /// a change takes effect at the next [`render_frame`](Self::render_frame).
    ///
    /// `width` and `height` are the exception: they are applied state, and
    /// writing them here records a size without reallocating the buffers. Call
    /// [`CliRenderer::resize`] to change the size.
    pub const fn config_mut(&mut self) -> &mut CliRendererConfig {
        &mut self.config
    }

    /// Replace the configuration wholesale, applying the new size and
    /// background color and carrying the rest. A new `use_kitty_keyboard`
    /// takes effect at the next [`render_frame`](Self::render_frame).
    pub fn set_config(&mut self, config: CliRendererConfig) {
        if let Err(error) = self.try_set_config(config) {
            tracing::error!(%error, "retained renderer configuration resize failed");
        }
    }

    /// Replace the configuration and report a terminal resize failure.
    /// A new `use_kitty_keyboard` takes effect at the next
    /// [`render_frame`](Self::render_frame).
    ///
    /// The retained state is updated before the terminal is cleared, so an
    /// error does not roll the resize back.
    ///
    /// # Errors
    ///
    /// Propagates any terminal resize error from [`try_resize`](Self::try_resize).
    pub fn try_set_config(&mut self, config: CliRendererConfig) -> io::Result<()> {
        let (width, height) = (config.width, config.height);
        self.console_mode = config.console_mode;
        if let Some(remote) = config.remote {
            self.headless_capabilities.remote = remote;
            if let Some(primitive) = self.primitive.as_mut() {
                primitive.set_remote(remote);
            }
        }
        self.apply_kitty_transport_request(config.kitty_image_transport);
        self.config = config;
        self.try_resize(width, height)
    }

    /// Overwrite the non-geometry options, leaving the applied size and
    /// background color alone.
    pub(super) fn carry_options(&mut self, options: CliRendererConfig) {
        let CliRendererConfig {
            width: _,
            height: _,
            background_color: _,
            external_output_mode,
            target_fps,
            max_fps,
            use_thread,
            debounce_delay,
            memory_snapshot_interval,
            max_stat_samples,
            gather_stats,
            exit_on_ctrl_c,
            exit_signals,
            screen_mode,
            footer_height,
            experimental_split_height,
            use_alternate_screen,
            use_kitty_keyboard,
            auto_focus,
            use_console,
            console_mode,
            open_console_on_error,
            use_mouse,
            enable_mouse_movement,
            kitty_image_transport,
            testing,
            remote,
            console_options,
        } = options;
        self.config.external_output_mode = external_output_mode;
        self.config.target_fps = target_fps;
        self.config.max_fps = max_fps;
        self.config.use_thread = use_thread;
        self.config.debounce_delay = debounce_delay;
        self.config.memory_snapshot_interval = memory_snapshot_interval;
        self.config.max_stat_samples = max_stat_samples;
        self.config.gather_stats = gather_stats;
        self.config.exit_on_ctrl_c = exit_on_ctrl_c;
        self.config.exit_signals = exit_signals;
        self.config.screen_mode = screen_mode;
        self.config.footer_height = footer_height;
        self.config.experimental_split_height = experimental_split_height;
        self.config.use_alternate_screen = use_alternate_screen;
        self.config.use_kitty_keyboard = use_kitty_keyboard;
        self.config.auto_focus = auto_focus;
        self.config.use_console = use_console;
        self.config.console_mode = console_mode;
        self.config.open_console_on_error = open_console_on_error;
        self.config.use_mouse = use_mouse;
        self.config.enable_mouse_movement = enable_mouse_movement;
        self.config.kitty_image_transport = kitty_image_transport;
        self.config.testing = testing;
        self.config.remote = remote;
        self.config.console_options = console_options;
        self.console_mode = console_mode;
        if let Some(remote) = remote {
            self.headless_capabilities.remote = remote;
            if let Some(primitive) = self.primitive.as_mut() {
                primitive.set_remote(remote);
            }
        }
        self.apply_kitty_transport_request(kitty_image_transport);
    }

    /// The carried renderer options.
    #[deprecated(since = "0.9.0", note = "renamed to CliRenderer::config")]
    #[must_use]
    pub const fn options(&self) -> &CliRendererConfig {
        self.config()
    }

    /// Mutable access to the carried renderer options.
    #[deprecated(since = "0.9.0", note = "renamed to CliRenderer::config_mut")]
    pub const fn options_mut(&mut self) -> &mut CliRendererConfig {
        self.config_mut()
    }

    /// Replace the carried renderer options wholesale, leaving the size and
    /// background color alone.
    #[deprecated(
        since = "0.9.0",
        note = "use CliRenderer::set_config, which also applies size and background color"
    )]
    pub fn set_options(&mut self, options: CliRendererConfig) {
        self.carry_options(options);
    }

    /// Create a headless renderer from a config object and a separate option
    /// set: size and background color come from `config`, the nine carried
    /// options from `options`.
    #[deprecated(
        since = "0.9.0",
        note = "the two structs were folded into one; use CliRenderer::from_config_headless"
    )]
    #[must_use]
    pub fn from_config_headless_with_options(
        config: CliRendererConfig,
        options: CliRendererConfig,
    ) -> Self {
        let mut renderer = Self::from_config_headless(config);
        renderer.carry_options(options);
        renderer
    }

    /// Create a terminal-backed renderer from a config object and a separate
    /// option set: size and background color come from `config`, the nine
    /// carried options from `options`.
    ///
    /// # Errors
    ///
    /// Propagates the terminal setup error from the primitive renderer.
    #[deprecated(
        since = "0.9.0",
        note = "the two structs were folded into one; use CliRenderer::with_terminal_config"
    )]
    pub fn with_terminal_config_and_options(
        config: CliRendererConfig,
        options: CliRendererConfig,
    ) -> io::Result<Self> {
        let mut renderer = Self::with_terminal_config(config)?;
        renderer.carry_options(options);
        Ok(renderer)
    }

    pub(crate) fn has_secure_input(&self) -> bool {
        crate::retained::render_command::tree_has_secure_redacted(&self.root)
    }

    /// Get the root renderable for adding children.
    pub fn root(&mut self) -> &mut RootRenderable {
        &mut self.root
    }

    /// Start the renderer. Terminal-backed renderers are initialized by
    /// construction; headless renderers intentionally make this a no-op.
    pub fn start(&mut self) -> io::Result<()> {
        Ok(())
    }

    /// Render a tree and queue it as one scrollback append.
    ///
    /// This is the inline-output path: finished lines go into the terminal's
    /// own history above the live region, and the renderer keeps drawing only
    /// the footer. The writer is called with the terminal's current
    /// measurements — including the tail column, so it can line a continuation
    /// up with what came before — and returns the tree to commit.
    ///
    /// The tree is rendered immediately, into an off-screen buffer clamped to
    /// the terminal width, and the rendered cells are queued. Nothing reaches
    /// the terminal here: the crate does not own the host's output stream, so
    /// the application drains the queue with
    /// [`take_scrollback_commits`](Self::take_scrollback_commits) and emits
    /// each commit with [`write_commit`](crate::retained::write_commit).
    ///
    /// # Errors
    ///
    /// [`ScrollbackError::NotCapturingStdout`] when the renderer's external
    /// output mode is not [`ExternalOutputMode::CaptureStdout`](crate::retained::ExternalOutputMode::CaptureStdout) — without it
    /// there is no reserved footer, and an append would scroll the live region
    /// away. [`ScrollbackError::Destroyed`] when the renderer has been torn
    /// down.
    pub fn write_to_scrollback<W: ScrollbackWriter>(
        &mut self,
        write: W,
    ) -> Result<(), ScrollbackError> {
        self.check_scrollback_ready()?;
        self.flush_pending_stdout_row();

        let context = ScrollbackRenderContext {
            width: self.config.width,
            height: self.config.height,
            tail_column: self.pending_scrollback_tail_column(),
            width_method: crate::unicode::width_method(),
        };
        let snapshot = write.write(&context);

        let terminal_width = self.config.width.max(1);
        let width = snapshot
            .width
            .or_else(|| snapshot.root.width())
            .unwrap_or(terminal_width)
            .clamp(1, terminal_width);
        // Height is deliberately not capped at the terminal height: a commit
        // taller than the screen is a legitimate append, it just scrolls.
        let height = snapshot
            .height
            .or_else(|| snapshot.root.height())
            .unwrap_or(self.config.height)
            .max(1);

        let mut buffer = OptimizedBuffer::new(width, height).with_id("scrollback-snapshot-commit");
        let mut root = RootRenderable::new("scrollback-snapshot-commit");
        root.add(snapshot.root);
        root.render_with_commands(&mut buffer, 0.0);
        root.destroy_recursive();

        self.queue_scrollback_commits([ScrollbackCommit::new(
            buffer,
            snapshot.row_columns,
            snapshot.start_on_new_line,
            snapshot.trailing_newline,
        )]);

        Ok(())
    }

    /// Create a long-lived surface whose rendered rows can be committed to
    /// scrollback.
    ///
    /// Mirrors upstream `createScrollbackSurface`. The surface starts empty
    /// and unrendered; build its tree with
    /// [`ScrollbackSurface::root_mut`] and render it with
    /// [`ScrollbackSurface::render`].
    ///
    /// Upstream requires split-footer screen mode as well as capture-stdout.
    /// This crate checks only the output mode, as
    /// [`write_to_scrollback`](Self::write_to_scrollback) does, for the reason
    /// given on [`ScrollbackError::NotCapturingStdout`].
    ///
    /// # Errors
    ///
    /// The same conditions as [`write_to_scrollback`](Self::write_to_scrollback).
    pub fn create_scrollback_surface(
        &self,
        options: ScrollbackSurfaceOptions,
    ) -> Result<ScrollbackSurface, ScrollbackError> {
        self.check_scrollback_ready()?;
        Ok(ScrollbackSurface::new(options))
    }
}

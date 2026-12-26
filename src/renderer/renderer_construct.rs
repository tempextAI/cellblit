use super::{
    BTreeMap, BufferDiff, ConsoleWriter, HitGrid, Instant, LinkPool, OptimizedBuffer,
    PlacementReport, RenderStats, RenderThroughputStats, Renderer, RendererOptions, Rgba,
    ScissorStack, ScreenMode, SplitFooter, SplitFooterReplayResetOptions, Stdout, Terminal, Write,
    io, is_tty, keep_first_error, register_resume_handler, stdin_is_non_canonical,
};

/// Environment variable that enables diff-vs-full-repaint verification on new
/// [`Renderer`] and [`CliRenderer`](crate::retained::CliRenderer) instances
/// without modifying application code.
pub const VERIFY_FRAME_DIFF_ENV: &str = "GENESIS_VERIFY_FRAME_DIFF";

pub fn verify_frame_diff_from_value(value: Option<&std::ffi::OsStr>) -> bool {
    matches!(
        value.and_then(|v| v.to_str()),
        Some("1" | "true" | "TRUE" | "yes")
    )
}

pub fn verify_frame_diff_env_enabled() -> bool {
    verify_frame_diff_from_value(std::env::var_os(VERIFY_FRAME_DIFF_ENV).as_deref())
}

impl Renderer {
    /// Create a new renderer with the given dimensions.
    pub fn new(width: u32, height: u32) -> io::Result<Self> {
        Self::new_with_options(width, height, RendererOptions::default())
    }

    /// Create a renderer that leaves terminal state to the caller.
    ///
    /// Construction switches no terminal mode and sends no capability query,
    /// and dropping the renderer writes no restore sequence. Use it when the
    /// caller owns the terminal, or when stdout is not a terminal at all, as
    /// in tests. [`present`](Self::present) still writes frames to stdout.
    /// [`resize`](Self::resize) does not clear the screen; the next `present`
    /// repaints every cell of the new size, and screen cells outside it are
    /// the caller's. Modes the caller later switches on through this renderer
    /// are the caller's to restore; an explicit [`cleanup`](Self::cleanup)
    /// still writes the full restore sequence. The screen mode is the
    /// caller's too: [`screen_mode`](Self::screen_mode) reports
    /// [`ScreenMode::MainScreen`], and [`set_screen_mode`](Self::set_screen_mode)
    /// returns [`io::ErrorKind::Unsupported`] for any other mode.
    pub fn new_unmanaged(width: u32, height: u32) -> io::Result<Self> {
        let options = RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        };
        let mut renderer = Self::new_with_options(width, height, options)?;
        renderer.terminal.set_restore_on_drop(false);
        Ok(renderer)
    }

    /// Create an unmanaged renderer that sends every frame, sideband, and
    /// explicit cleanup byte to `writer` and writes nothing to stdout.
    ///
    /// Behaviour matches [`new_unmanaged`](Self::new_unmanaged), except all
    /// output goes to `writer` instead of stdout.
    pub fn new_unmanaged_with_writer(
        width: u32,
        height: u32,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<Self> {
        let options = RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        };
        let mut renderer = Self::new_with_writer(width, height, options, writer)?;
        renderer.terminal.set_restore_on_drop(false);
        Ok(renderer)
    }

    /// Create a new renderer with custom options.
    pub fn new_with_options(width: u32, height: u32, options: RendererOptions) -> io::Result<Self> {
        Self::build_with_terminal(
            width,
            height,
            options,
            Terminal::new(ConsoleWriter::stdout()),
            false,
        )
    }

    /// Create a new renderer with custom options that sends every startup,
    /// `present`, `present_with_sideband`, and teardown byte to `writer`
    /// instead of stdout.
    ///
    /// Output bytes are identical to [`new_with_options`](Self::new_with_options)
    /// for the same options and frames, and nothing is written to stdout.
    pub fn new_with_writer(
        width: u32,
        height: u32,
        options: RendererOptions,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<Self> {
        Self::build_with_terminal(
            width,
            height,
            options,
            Terminal::new(ConsoleWriter::from_boxed_writer(writer)),
            true,
        )
    }

    fn build_with_terminal(
        width: u32,
        height: u32,
        options: RendererOptions,
        mut terminal: Terminal<ConsoleWriter<Stdout>>,
        custom_writer: bool,
    ) -> io::Result<Self> {
        // Upstream parity #1008: register SIGCONT handler for resume repaint
        register_resume_handler();
        terminal.set_custom_writer(custom_writer);
        if options.use_alt_screen {
            terminal.enter_alt_screen()?;
        }
        if options.hide_cursor {
            terminal.hide_cursor()?;
        }
        if options.enable_mouse {
            terminal.enable_mouse()?;
        }
        let capability_probe_pending = !custom_writer
            && options.query_capabilities
            && is_tty(&io::stdin())
            && !stdin_is_non_canonical();
        if options.query_capabilities && !capability_probe_pending {
            terminal.query_capabilities()?;
        }
        if options.query_capabilities {
            crate::unicode::apply_detected_width_method(terminal.capabilities().width_method);
        }

        // Bound dimensions so the stored dims stay consistent with the backing
        // buffers and the capacity reservations below (scratch = total_cells*20,
        // diff = total_cells/8) cannot be driven huge by a bogus terminal size.
        let (width, height) =
            crate::buffer::bound_allocation(width, height, std::mem::size_of::<crate::Cell>());
        // Record the cell grid on the profile. Initial assignment clears any
        // pixel geometry (which is Unknown here anyway); a fresh pixel-size
        // reply will fill it in through the active probe window.
        terminal.profile_set_text_cell_geometry(
            width.try_into().unwrap_or(u16::MAX),
            height.try_into().unwrap_or(u16::MAX),
        );
        let total_cells = (width as usize).saturating_mul(height as usize);
        let renderer = Self {
            width,
            height,
            front_buffer: OptimizedBuffer::new(width, height),
            back_buffer: OptimizedBuffer::new(width, height),
            terminal,
            front_hit_grid: HitGrid::new(width, height),
            back_hit_grid: HitGrid::new(width, height),
            layer_hit_grids: BTreeMap::new(),
            hit_scissor: ScissorStack::new(),
            link_pool: LinkPool::new(),
            grapheme_pool: crate::grapheme_pool::GraphemePool::new(),
            scratch_buffer: Vec::with_capacity(total_cells.saturating_mul(20).min(256 * 1024)),
            frame_stage_buffer: Vec::new(),
            encode_buffer: Vec::new(),
            cached_diff: BufferDiff::with_capacity(total_cells / 8),
            manual_dirty_regions: Vec::new(),
            scroll_optimization: options.use_alt_screen,
            pending_scroll: None,
            pending_row_plans: Vec::new(),
            scroll_scratch: super::scroll::ScrollScratch::default(),
            row_shift_scratch: super::row_shift::RowShiftScratch::default(),
            layers: BTreeMap::new(),
            active_hit_layer: 0,
            layers_dirty: false,
            background: Rgba::BLACK,
            sync_output_override: None,
            remote_override: None,
            force_redraw: true,
            verify_frame_diff: verify_frame_diff_env_enabled(),
            max_frame_bytes: Some(super::DEFAULT_MAX_FRAME_BYTES),
            on_frame_dropped: None,
            last_dropped_frame_hash: None,
            dropped_frames: 0,
            dropped_frame_bytes: 0,
            pending_frame_dropped_events: Vec::new(),
            last_present_dropped: false,
            last_written_cell_bytes: 0,
            last_written_frame_bytes: 0,
            #[cfg(test)]
            mid_frame_hook: None,
            stats: RenderStats::default(),
            throughput: RenderThroughputStats::default(),
            last_present_at: Instant::now(),
            capability_probe_pending,
            applies_detected_width: options.query_capabilities,
            show_debug_overlay: false,
            debug_overlay_position: (0, 0),
            split: None,
            parked_split: None,
            alt_covers_main_frame: false,
            held_sideband: None,
            last_terminal_size: if custom_writer {
                None
            } else {
                crate::terminal::terminal_size()
                    .ok()
                    .filter(|&(cols, rows)| cols > 0 && rows > 0)
            },
            stdout_thread: None,
            stdout_thread_explicitly_configured: false,
            resume_stdout_thread: false,
            coalesced_buffer: None,
            coalesced_pending: false,
            coalesced_frames: 0,
            stdout_close_stall_timeout: super::DEFAULT_STDOUT_CLOSE_STALL_TIMEOUT,
            stdout_close_max_wait: super::DEFAULT_STDOUT_CLOSE_MAX_WAIT,
            last_frame_damage: Vec::with_capacity(super::DEFAULT_MAX_DAMAGE_RECTS),
            last_frame_reserved_regions: Vec::new(),
            export_frame_seq: 0,
            terminal_front_stale: false,
        };
        let mut renderer = renderer;
        // Auto-enable the background stdout writer thread on real managed
        // stdout TTYs after startup sequences have gone out synchronously,
        // unless disabled by `OTUI_STDOUT_THREAD=0` (GH #46 / upstream PR #1858).
        // Unmanaged/all-disabled renderers and custom writers stay synchronous
        // until raw mode is entered or opted in via `set_stdout_thread_enabled`.
        let managed_terminal_session = options.use_alt_screen
            || options.hide_cursor
            || options.enable_mouse
            || options.query_capabilities;
        if !custom_writer
            && managed_terminal_session
            && is_tty(&io::stdout())
            && !super::stdout_thread::stdout_thread_env_disabled()
            && let Err(error) = renderer.enable_stdout_thread_auto()
        {
            tracing::debug!(%error, "could not start background stdout writer thread; staying synchronous");
        }
        Ok(renderer)
    }

    /// Create a renderer that draws a footer on the primary screen, with
    /// output appended above it.
    ///
    /// Upstream calls this the `split-footer` screen mode. `width` and
    /// `height` are the terminal's size; the renderer draws `footer_height`
    /// rows, fewer when the terminal is shorter, and [`size`](Self::size)
    /// reports the footer's size. Row 0 of the buffer is the footer's first
    /// row, which [`footer_top`](Self::footer_top) reports as a terminal row
    /// once the footer is on screen.
    ///
    /// The alternate screen is never entered, so `options.use_alt_screen` is
    /// ignored. Nothing is written until the first
    /// [`present`](Self::present), which draws the footer on the rows below
    /// the cursor, scrolling the screen up first when they run past the
    /// bottom. The row the cursor is on stays above the footer, and the first
    /// appended output goes there. The cursor's row comes from the startup
    /// capability probe, so it is known only when `query_capabilities` is on
    /// and the application passes input through
    /// [`filter_input`](Self::filter_input) or [`ingest`](Self::ingest). Until
    /// the reply has been read, and for at most 120 ms after the probe went
    /// out, `present` writes nothing and returns `Ok`; call it again. Without
    /// the reply the footer goes at the bottom of the screen, and the rows
    /// between the cursor and the footer stay blank.
    ///
    /// Rows passed to [`append_above_footer`](Self::append_above_footer) are
    /// written above the footer by the next `present`, and scroll into the
    /// terminal's scrollback; the footer moves down with them until it reaches
    /// the bottom of the screen. Anything else written to stdout while the
    /// renderer is alive lands at an unknown place and is not repaired.
    ///
    /// [`resize`](Self::resize) takes the terminal's new size and does not
    /// clear the screen. When the footer has not reached the bottom of the
    /// screen yet, the terminal may move it on a resize, so `resize` asks the
    /// terminal where the cursor is (`CSI 6n`), once the startup reply has
    /// shown that it answers; the next `present` waits for that reply in the
    /// same way, for at most 120 ms, and places the footer from it. A resize
    /// to the size the renderer already has asks nothing more. Cleanup erases
    /// the footer's rows and leaves the cursor on the row below the last
    /// appended output. Cleanup that runs before the reply to such a request
    /// has arrived waits for it, until 120 ms after the request, so that the
    /// reply is discarded with the rest of the unread input when cooked mode
    /// returns; a reply slower than that arrives after cooked mode has
    /// returned, and the line discipline echoes it (`^[[16;1R`).
    ///
    /// [`set_footer_height`](Self::set_footer_height) changes the footer
    /// height later,
    /// [`reset_split_footer_for_replay`](Self::reset_split_footer_for_replay)
    /// erases the screen and starts the footer over at its top, and
    /// [`set_screen_mode`](Self::set_screen_mode) switches to another screen
    /// mode and back.
    ///
    /// Appending frames set a scroll region and reset it in the same write.
    /// The suspend, terminate, and panic restore paths reset it too, but like
    /// every restore byte they run only when raw mode was entered through
    /// [`enter_raw_mode`](Self::enter_raw_mode). An application that holds its
    /// own guard from [`enable_raw_mode`](crate::terminal::enable_raw_mode)
    /// gets none of them.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `footer_height` is 0, and the
    /// terminal setup error otherwise.
    pub fn new_split_footer(
        width: u32,
        height: u32,
        footer_height: u32,
        options: RendererOptions,
    ) -> io::Result<Self> {
        Self::build_split_footer(width, height, footer_height, options, None)
    }

    /// Create a split-footer renderer that sends every frame, sideband, and
    /// teardown byte to `writer` instead of stdout.
    ///
    /// Behaviour matches [`new_split_footer`](Self::new_split_footer), except
    /// all output goes to `writer` and nothing is written to stdout.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `footer_height` is 0, and the
    /// terminal setup error otherwise.
    pub fn new_split_footer_with_writer(
        width: u32,
        height: u32,
        footer_height: u32,
        options: RendererOptions,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<Self> {
        Self::build_split_footer(width, height, footer_height, options, Some(writer))
    }

    fn build_split_footer(
        width: u32,
        height: u32,
        footer_height: u32,
        options: RendererOptions,
        writer: Option<Box<dyn Write + Send>>,
    ) -> io::Result<Self> {
        if footer_height == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "split-footer mode needs a footer height greater than 0",
            ));
        }
        let mut split = SplitFooter::new(footer_height, width, height);
        let options = RendererOptions {
            use_alt_screen: false,
            ..options
        };
        let mut renderer = match writer {
            Some(writer) => Self::new_with_writer(width, split.height(), options, writer)?,
            None => Self::new_with_options(width, split.height(), options)?,
        };
        // Appending frames set a scroll region; a suspend or a termination
        // signal that interrupts one must not leave it to the shell.
        renderer.terminal.set_scroll_region_in_use(true);
        renderer.terminal.profile_set_text_cell_geometry(
            width.try_into().unwrap_or(u16::MAX),
            height.try_into().unwrap_or(u16::MAX),
        );
        // The probe went out during construction when stdin was already in
        // raw mode or is not a terminal; otherwise it goes out on entering
        // raw mode, or with the first frame in raw mode.
        if options.query_capabilities && !renderer.capability_probe_pending {
            split.wait_for_seed(Instant::now());
        }
        renderer.split = Some(split);
        Ok(renderer)
    }

    /// Whether this renderer draws in split-footer mode.
    #[must_use]
    pub fn is_split_footer(&self) -> bool {
        self.split.is_some()
    }

    /// The screen this renderer draws on.
    ///
    /// A renderer from [`new_unmanaged`](Self::new_unmanaged) never enters the
    /// alternate screen, so it reports [`ScreenMode::MainScreen`] whatever
    /// screen its caller has set up. After [`cleanup`](Self::cleanup) has
    /// left the alternate screen, a renderer reports the main screen too.
    #[must_use]
    pub fn screen_mode(&self) -> ScreenMode {
        match &self.split {
            Some(split) => ScreenMode::SplitFooter {
                footer_height: split.requested_height(),
            },
            None if self.terminal.is_alt_screen() => ScreenMode::AlternateScreen,
            None => ScreenMode::MainScreen,
        }
    }

    /// Switch to another screen mode at runtime, as upstream's `screenMode`
    /// setter does (`renderer.ts:1671-1686, 2836-3025`).
    ///
    /// The buffers take the new mode's size at once, so [`size`](Self::size)
    /// reports it, and the next [`present`](Self::present) repaints every
    /// cell. The scroll optimization is turned on in the alternate screen and
    /// off in the others, as the constructors set it; call
    /// [`set_scroll_optimization`](Self::set_scroll_optimization) afterward
    /// to choose otherwise. Mouse tracking, the cursor's visibility, and the
    /// other terminal modes stay as they are. Asking for the mode the
    /// renderer is already in does nothing, and asking for split-footer mode
    /// with another height while in it is
    /// [`set_footer_height`](Self::set_footer_height).
    ///
    /// Leaving split-footer mode first writes the rows still queued with
    /// [`append_above_footer`](Self::append_above_footer). When switching to
    /// [`ScreenMode::MainScreen`], it erases the footer's rows and leaves the
    /// cursor below the last appended output, as [`cleanup`](Self::cleanup)
    /// does; when switching to [`ScreenMode::AlternateScreen`], the primary
    /// screen stays intact behind the alternate screen and the placed
    /// split-footer state is parked so returning to split-footer mode restores
    /// placement and history (upstream PR #2041, GH #73). Resizing while on
    /// the alternate screen or switching to [`ScreenMode::MainScreen`] drops
    /// the parked state. Leaving the alternate screen (`ESC[?1049l`) brings
    /// back the screen it covered; entering it (`ESC[?1049h`) saves the cursor
    /// and shows an empty screen. The main screen is drawn whole from its first
    /// row, over what is there.
    ///
    /// Entering split-footer mode from the main screen puts the footer at the
    /// bottom of the screen. Every row of the main screen is the renderer's,
    /// so the next `present` takes the whole screen as output: it scrolls the
    /// screen up by the footer's height and one row more, with newlines on
    /// the last row, and draws the footer below an empty output row. The
    /// main-screen frame stays above the footer, its first rows in the
    /// terminal's scrollback. Where the last frame or
    /// [`set_cursor`](Self::set_cursor) left the cursor does not matter, and
    /// no cursor report is asked for. The same holds from an alternate screen
    /// that was entered from the main screen: leaving it brings the
    /// main-screen frame back, with the cursor where that frame left it.
    ///
    /// Behind an alternate screen that the renderer was built in, or that was
    /// entered from split-footer mode, the primary screen holds the shell's
    /// output or the output appended above the footer, and the cursor the
    /// terminal saved is below it. Entering split-footer mode from such an
    /// alternate screen places the footer below that cursor, the way a resize
    /// places a footer that is above the bottom of the screen: the renderer
    /// asks the terminal where the cursor is (`CSI 6n`), and the next
    /// `present` waits up to 120 ms for the reply and draws the footer on the
    /// rows below the cursor, scrolling the screen up first when they run
    /// past the bottom. The request goes out only once the startup capability
    /// probe's reply has shown that the terminal answers and has been read;
    /// when the probe has not gone out yet, its own cursor report places the
    /// footer, and without either the footer goes at the bottom of the
    /// screen.
    ///
    /// Leaving split-footer mode right after a [`resize`](Self::resize), while
    /// the resize still waits for the cursor report that says where the
    /// terminal moved the footer, erases the footer relative to the cursor,
    /// which the terminal moved with it, so output that the terminal brought
    /// back from its history stays. A [`set_cursor`](Self::set_cursor) call
    /// since the resize moved the cursor to a row worked out from the
    /// resize's guess; then nothing is erased and the footer stays on screen.
    /// Rows still queued are written first, where the resize guessed the
    /// footer is, as a frame that stops waiting for the report writes them;
    /// the erase then starts from that guess as well and can take output
    /// that the terminal brought back.
    ///
    /// Upstream differs in four ways (line numbers at upstream `da5507e1`).
    /// From the main screen to split-footer mode it scrolls the screen down
    /// by the rows above the footer (`CSI n T`), which drops the main-screen
    /// frame and leaves those rows empty. From the main screen to the
    /// alternate screen it erases the visible screen first: `suspendRenderer`
    /// runs `performShutdownSequence`, which writes `ESC[H ESC[J` because
    /// `clearOnShutdown` is on by default (`renderer.ts:3007-3008`,
    /// `renderer.zig:123, 441-456`), so the main-screen frame does not come
    /// back when the alternate screen is left. Here only `ESC[?1049h` is
    /// written, and the frame comes back. Leaving the alternate screen, it
    /// sends its capability queries again, then writes `ESC[s` and one
    /// newline less than the new mode's render height from the cursor the
    /// terminal restored (`makeRoomForRendererOutput`, `renderer.zig:385-415`,
    /// `ansi.zig:408-415`); the height is set before the switch
    /// (`renderer.ts:2947-2952`). For the main screen that is the
    /// terminal's height, so the lines above the cursor go into the
    /// terminal's scrollback, and the main screen is drawn over the rest. For
    /// split-footer mode it is the footer's height, so the screen scrolls
    /// only when the cursor is below the first row of a footer at the bottom
    /// of the screen, by the rows it is below it; the footer then goes at the
    /// bottom of the screen (`syncSplitFooterState`, `renderer.ts:2778-2799`),
    /// or while stdout is captured, below the renderer's recorded cursor row
    /// when that is higher (`getSplitCursorSeedRows`, `renderer.ts:2680-2684`).
    /// Here no newlines are written: the main screen is drawn over the
    /// restored lines, as the main-screen constructor draws over the shell's
    /// screen, and a split footer is placed as described above. When leaving
    /// split-footer mode for the alternate screen, the placed split-footer
    /// state is parked behind the alternate screen so a round trip back to
    /// split-footer mode keeps the primary-screen history and placement intact.
    ///
    /// A renderer from [`new_unmanaged`](Self::new_unmanaged) leaves the
    /// terminal's modes to its caller, the alternate screen among them, so it
    /// cannot switch: it returns [`io::ErrorKind::Unsupported`] for any mode
    /// but its own and changes nothing.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] for a split-footer height of 0,
    /// [`io::ErrorKind::Unsupported`] on a renderer from `new_unmanaged`, and
    /// the terminal write error otherwise. On a write error the renderer is
    /// in the new mode anyway, and the first error is returned.
    pub fn set_screen_mode(&mut self, mode: ScreenMode) -> io::Result<()> {
        if matches!(mode, ScreenMode::SplitFooter { footer_height: 0 }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "split-footer mode needs a footer height greater than 0",
            ));
        }
        let current = self.screen_mode();
        if mode == current {
            return Ok(());
        }
        if !self.terminal.restore_on_drop() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "an unmanaged renderer leaves the screen mode to its caller",
            ));
        }
        if let (ScreenMode::SplitFooter { .. }, ScreenMode::SplitFooter { footer_height }) =
            (current, mode)
        {
            return self.set_footer_height(footer_height);
        }
        let (terminal_width, terminal_height) = self
            .split
            .as_ref()
            .map_or((self.width, self.height), SplitFooter::terminal_size);
        let mut failure: Option<io::Error> = None;
        // Drop any unsent coalesced frame and its sideband from the old screen
        // mode before switching screens.
        self.drop_queued_stdout();
        // Leave the current mode.
        if let Some(split) = self.split.as_mut() {
            split.cancel_replay_reset();
            self.seed_split_footer();
            keep_first_error(&mut failure, self.flush_split_footer_rows());
            if mode == ScreenMode::AlternateScreen {
                // Keep split-footer state parked behind the alternate screen so
                // returning preserves primary-screen history and placement
                // (upstream PR #2041, GH #73).
                let taken = self.split.take();
                self.parked_split = taken.filter(|split| split.top().is_some());
            } else {
                self.parked_split = None;
                let exit = self
                    .split
                    .take()
                    .map_or_default(|mut split| split.exit_bytes());
                if !exit.is_empty() {
                    keep_first_error(&mut failure, self.terminal.write_output(&exit));
                }
            }
            self.terminal.set_scroll_region_in_use(false);
        }
        // Whether the primary screen holds a main-screen frame, every row of
        // which is the renderer's, once the new mode is on.
        let primary_holds_main_frame = match current {
            ScreenMode::MainScreen => true,
            ScreenMode::AlternateScreen => self.alt_covers_main_frame,
            ScreenMode::SplitFooter { .. } => false,
        };
        if mode != ScreenMode::AlternateScreen {
            keep_first_error(&mut failure, self.terminal.leave_alt_screen());
            self.alt_covers_main_frame = false;
        }
        // Enter the new one.
        let height = match mode {
            ScreenMode::AlternateScreen => {
                keep_first_error(&mut failure, self.terminal.enter_alt_screen());
                self.alt_covers_main_frame = current == ScreenMode::MainScreen;
                terminal_height
            }
            ScreenMode::MainScreen => {
                self.parked_split = None;
                terminal_height
            }
            ScreenMode::SplitFooter { footer_height } => {
                let split =
                    if let Some(mut parked) = self.parked_split.take().filter(|parked| {
                        parked.terminal_size() == (terminal_width, terminal_height)
                    }) {
                        parked.set_requested_height(footer_height);
                        parked
                    } else {
                        let report = if primary_holds_main_frame {
                            // Every row of the main-screen frame is the renderer's,
                            // and the cursor says nothing about where the frame ends.
                            PlacementReport::BelowScreen
                        } else if self.capability_probe_pending {
                            // The probe's own cursor report, read once it has gone
                            // out, says where the cursor is then.
                            PlacementReport::Startup
                        } else {
                            match self.terminal.request_cursor_report() {
                                Ok(true) => PlacementReport::Requested,
                                Ok(false) => PlacementReport::Nothing,
                                Err(error) => {
                                    keep_first_error(&mut failure, Err(error));
                                    PlacementReport::Nothing
                                }
                            }
                        };
                        let mut split =
                            SplitFooter::new(footer_height, terminal_width, terminal_height)
                                .placed_from(report);
                        if report == PlacementReport::Requested {
                            split.wait_for_seed(Instant::now());
                        }
                        split
                    };
                self.terminal.set_scroll_region_in_use(true);
                let height = split.height();
                self.split = Some(split);
                height
            }
        };
        self.scroll_optimization = mode == ScreenMode::AlternateScreen;
        self.reallocate_buffers(terminal_width, height);
        keep_first_error(&mut failure, self.terminal.flush());
        failure.map_or(Ok(()), Err)
    }

    /// The terminal row of the footer's first row in split-footer mode, once
    /// the first frame has put the footer on screen.
    ///
    /// Add it to a buffer row to get a terminal row; subtract it from a mouse
    /// event's row to get a buffer row. `None` in the other screen modes and
    /// before the first frame.
    #[must_use]
    pub fn footer_top(&self) -> Option<u32> {
        self.split.as_ref().and_then(SplitFooter::top)
    }

    /// Current output-row tail column tracked by the active split footer, or 0
    /// outside split-footer mode.
    #[must_use]
    pub(crate) fn split_tail_column(&self) -> u32 {
        self.split.as_ref().map_or(0, SplitFooter::tail_column)
    }

    /// In split-footer mode, the footer's first terminal row and its row
    /// count as the next [`present`](Self::present) draws them, once it has
    /// written the queued rows above the footer.
    ///
    /// Unless a replay reset sets the next placement, return `None` outside
    /// split-footer mode, before placement, while a resize waits for a cursor
    /// report, and when the next frame changes the footer's height.
    #[must_use]
    pub(crate) fn footer_rows_after_prefix(&self) -> Option<(u32, u32)> {
        self.split.as_ref().and_then(SplitFooter::rows_after_prefix)
    }

    /// The requested footer height in split-footer mode: the height given at
    /// construction, or to the last [`set_footer_height`](Self::set_footer_height)
    /// or [`set_screen_mode`](Self::set_screen_mode).
    ///
    /// The drawn height, [`size`](Self::size)'s second value, is this clamped
    /// to the terminal height.
    #[must_use]
    pub fn footer_height(&self) -> Option<u32> {
        self.split.as_ref().map(SplitFooter::requested_height)
    }

    /// Change the footer height in split-footer mode.
    ///
    /// The buffers take the new height, clamped to the terminal height, at
    /// once, so [`size`](Self::size) reports it and the application draws the
    /// next frame at it; the next [`present`](Self::present) repaints the
    /// footer at it. Before the first frame that is all. After it, a shorter
    /// footer keeps its first row and erases the rows it gave up, and a taller
    /// one keeps its first row when it fits below it. A taller footer that
    /// does not fit scrolls the screen up by the rows it lacks first, so the
    /// output above it goes into the terminal's scrollback and stays next to
    /// the footer. Changes made before a frame count as one, from the height
    /// on screen to the last height set, and a frame held for a cursor report
    /// after a resize applies the change once the footer has been placed from
    /// the report. Upstream's counterpart is the `footerHeight` setter.
    ///
    /// A footer at least as tall as the terminal fills the screen and leaves
    /// no row for output: rows appended while it does reach neither the
    /// screen nor the terminal's scrollback. Made shorter again, such a
    /// footer goes to the bottom of the screen, where upstream puts it
    /// directly below the output rows it counts on screen.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode or `footer_height` is 0.
    pub fn set_footer_height(&mut self, footer_height: u32) -> io::Result<()> {
        let Some(split) = self.split.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "changing the footer height needs split-footer mode",
            ));
        };
        if footer_height == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "split-footer mode needs a footer height greater than 0",
            ));
        }
        split.set_requested_height(footer_height);
        let height = split.height();
        if height != self.height {
            self.reallocate_buffers(self.width, height);
        }
        Ok(())
    }

    /// [`reset_split_footer_for_replay`](Self::reset_split_footer_for_replay)
    /// with an options record, as upstream's `resetSplitFooterForReplay`
    /// takes one. A deferred reset changes placement only when its frame
    /// reaches the writer. That frame waits for the write even when the
    /// background stdout thread is enabled.
    ///
    /// # Errors
    ///
    /// The same as
    /// [`reset_split_footer_for_replay`](Self::reset_split_footer_for_replay).
    pub fn reset_split_footer_for_replay_with(
        &mut self,
        options: SplitFooterReplayResetOptions,
    ) -> io::Result<()> {
        if self.split.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "resetting the footer for replay needs split-footer mode",
            ));
        }
        // Drop any stale pre-reset coalesced frame so it cannot paint over the
        // cleared replay screen later.
        self.drop_queued_stdout();
        // A report a resize asked for, once read, says where the footer is;
        // without it the footer's rows are only a guess. Writing the queued
        // rows takes the resize's placement either way, so ask first.
        self.seed_split_footer();
        let footer_rows_known = self
            .split
            .as_ref()
            .is_some_and(SplitFooter::footer_rows_known);
        if options.defer_until_next_frame {
            // Defer the erase into the next presented frame so the clear,
            // replayed rows, and footer go out in one synchronized update
            // (upstream issue #1631).
            if let Some(split) = self.split.as_mut() {
                split.defer_replay_reset(options.clear_saved_lines);
            }
            // Pre-invalidate Kitty image epoch so inline images collected for
            // the replay frame re-upload atomically with the clear.
            self.terminal.bump_kitty_image_epoch();
            self.force_redraw = true;
            return Ok(());
        }
        let flushed = self.flush_split_footer_rows();
        let reset = self.split.as_mut().map_or_default(|split| {
            split.reset_for_replay(options.clear_saved_lines, footer_rows_known)
        });
        self.force_redraw = true;
        let synchronized = self.synchronized_output();
        let written = super::write_frame_output(&mut self.terminal, &reset, None, synchronized);
        flushed.and(written)
    }

    /// Erase the screen and start the split footer over at its top, for an
    /// application that writes its whole output again.
    ///
    /// Rows queued with [`append_above_footer`](Self::append_above_footer) are
    /// written first, above the footer where it is, without waiting for a
    /// cursor report. Then the footer's rows are erased one at a time, so
    /// that a terminal that keeps an erased screen in its scrollback (tmux,
    /// by default) keeps no copy of the footer, and the bytes of upstream's
    /// `resetSplitFooterForReplay` follow: the scroll region and attributes
    /// reset, the screen erased, and with `clear_saved_lines` the terminal's
    /// scrollback erased too, `ESC[r ESC[0m ESC[H ESC[2J`, then `ESC[3J` on
    /// request, then `ESC[H`. While a resize still waits for its cursor
    /// report the footer's rows are not known, and they are not erased
    /// first. The cursor then goes to the footer's last row, where every
    /// frame leaves it, so a resize before the next frame places the footer
    /// as after any frame. The next [`present`](Self::present)
    /// repaints the footer on the second row, below an empty output row, or
    /// on the first row when the footer fills the screen, and output appended
    /// after the reset pushes it down to the bottom again. A cursor report
    /// the first frame or a resize was waiting for is no longer waited for.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode, and the terminal write error otherwise. The footer
    /// starts over even when a write fails.
    pub fn reset_split_footer_for_replay(&mut self, clear_saved_lines: bool) -> io::Result<()> {
        self.reset_split_footer_for_replay_with(
            SplitFooterReplayResetOptions::new().with_clear_saved_lines(clear_saved_lines),
        )
    }

    /// Queue rows to append above the footer in split-footer mode.
    ///
    /// The next [`present`](Self::present) writes them, oldest first, in the
    /// same terminal write as the footer. Row `y` of `rows` contributes its
    /// first `row_widths[y]` cells; pass widths with trailing blanks trimmed
    /// ([`snapshot_row_widths`](crate::retained::snapshot_row_widths) does
    /// that) so the terminal's history keeps no padding. `start_on_new_line`
    /// opens a fresh row first when the previous append ended mid-row;
    /// `trailing_newline` closes the last row.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode.
    pub fn append_above_footer(
        &mut self,
        rows: OptimizedBuffer,
        row_widths: Vec<u32>,
        start_on_new_line: bool,
        trailing_newline: bool,
    ) -> io::Result<()> {
        let Some(split) = self.split.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "appending above the footer needs split-footer mode",
            ));
        };
        split.append(rows, row_widths, start_on_new_line, trailing_newline);
        Ok(())
    }
}

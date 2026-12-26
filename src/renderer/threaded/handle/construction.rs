//! Construction and buffer access for [`ThreadedRenderer`](super::super::ThreadedRenderer).

use super::super::commands::WorkerConfig;
use super::super::{
    RenderCommand, RenderReply, ThreadedRenderStats, ThreadedRenderer, bound_dims,
    render_thread_main,
};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::RendererOptions;
use std::io::{self, Write};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

impl ThreadedRenderer {
    /// Create a new threaded renderer with the given dimensions.
    ///
    /// This spawns a render thread that handles all terminal I/O.
    pub fn new(width: u32, height: u32) -> io::Result<Self> {
        Self::new_with_options(width, height, RendererOptions::default())
    }

    /// Create a threaded renderer that leaves terminal state to the caller.
    ///
    /// Construction switches no terminal mode and sends no capability query,
    /// and neither [`shutdown`](Self::shutdown) nor dropping the renderer
    /// writes a restore sequence; `shutdown` still stops the render thread and
    /// returns `Ok`. Use it when the caller owns the terminal, or when stdout
    /// is not a terminal at all, as in tests. [`present`](Self::present) still
    /// writes frames to stdout. [`resize`](Self::resize) does not clear the
    /// screen; the next `present` repaints every cell of the new size, and
    /// screen cells outside it are the caller's. Modes the caller later
    /// switches on through this renderer, such as a hidden cursor from
    /// [`set_cursor`](Self::set_cursor), are the caller's to restore. Raw mode
    /// entered through [`enter_raw_mode`](Self::enter_raw_mode) still ends
    /// when the render thread stops, because the guard that holds it restores
    /// the saved settings when it is dropped, as with
    /// [`Renderer::new_unmanaged`](crate::renderer::Renderer::new_unmanaged).
    pub fn new_unmanaged(width: u32, height: u32) -> io::Result<Self> {
        let options = RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        };
        Self::spawn(width, height, options, false, None, None)
    }

    /// Create an unmanaged threaded renderer that sends every frame and
    /// sideband byte to `writer` and writes nothing to stdout.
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
        Self::spawn(width, height, options, false, None, Some(writer))
    }

    /// Create a new threaded renderer with custom options.
    pub fn new_with_options(width: u32, height: u32, options: RendererOptions) -> io::Result<Self> {
        Self::spawn(width, height, options, true, None, None)
    }

    /// Create a new threaded renderer with custom options that sends every
    /// startup, `present`, `present_with_sideband`, and shutdown/drop teardown
    /// byte to `writer` instead of stdout.
    ///
    /// Output bytes are identical to [`new_with_options`](Self::new_with_options)
    /// for the same options and frames, and nothing is written to stdout.
    pub fn new_with_writer(
        width: u32,
        height: u32,
        options: RendererOptions,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<Self> {
        Self::spawn(width, height, options, true, None, Some(writer))
    }

    /// Create a threaded renderer that draws a footer on the primary screen,
    /// with committed output appended above it.
    ///
    /// Terminal dimensions are read from the current terminal, defaulting to
    /// 80x24 when stdout is not a terminal. The renderer draws `footer_height`
    /// rows, clamped to the terminal height, and [`size`](Self::size) reports
    /// the footer's `(width, height)`. `options.use_alt_screen` is ignored
    /// because split-footer mode always renders on the primary screen.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when `footer_height` is `0`,
    /// or the render thread or terminal setup error otherwise.
    pub fn new_split_footer(footer_height: u32, options: RendererOptions) -> io::Result<Self> {
        let (cols, rows) = crate::terminal::terminal_size_or_default();
        Self::spawn(
            u32::from(cols),
            u32::from(rows),
            options,
            true,
            Some(footer_height),
            None,
        )
    }

    /// Create a split-footer threaded renderer with explicit terminal
    /// dimensions that writes every startup, frame, sideband, and teardown
    /// byte to `writer` instead of stdout.
    ///
    /// `width` and `height` are the terminal's dimensions; the renderer draws
    /// `footer_height` rows, clamped to `height`, and [`size`](Self::size)
    /// reports the footer's `(width, height)`. `options.use_alt_screen` is
    /// ignored because split-footer mode always renders on the primary screen.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when `footer_height` is `0`,
    /// or the render thread or terminal setup error otherwise.
    pub fn new_split_footer_with_writer(
        width: u32,
        height: u32,
        footer_height: u32,
        options: RendererOptions,
        writer: Box<dyn Write + Send>,
    ) -> io::Result<Self> {
        Self::spawn(
            width,
            height,
            options,
            true,
            Some(footer_height),
            Some(writer),
        )
    }

    /// Start the render thread and wait for its terminal setup.
    ///
    /// `managed` decides whether the render thread restores the terminal on
    /// shutdown and drop, and clears the screen on resize.
    fn spawn(
        width: u32,
        height: u32,
        options: RendererOptions,
        managed: bool,
        split_footer_height: Option<u32>,
        writer: Option<Box<dyn Write + Send>>,
    ) -> io::Result<Self> {
        if split_footer_height == Some(0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "split-footer mode needs a footer height greater than 0",
            ));
        }
        let options = if split_footer_height.is_some() {
            RendererOptions {
                use_alt_screen: false,
                ..options
            }
        } else {
            options
        };

        // Upstream parity #1008: register SIGCONT handler for resume repaint
        crate::renderer::register_resume_handler();
        // Bounded channels with capacity 1 enforce backpressure:
        // the producer blocks until the render thread consumes the previous
        // frame, preventing unbounded memory growth from slow consumers.
        // (Phase 10 — forensic audit MEDIUM item)
        let (tx, render_rx) = mpsc::sync_channel::<RenderCommand>(1);
        let (render_tx, rx) = mpsc::sync_channel::<RenderReply>(1);

        // Bound the dimensions once, here, so the render thread, the back
        // buffer and the reported size() all describe the same allocation.
        let (terminal_width, terminal_height) = bound_dims(width, height);
        let (buf_width, buf_height) = split_footer_height
            .map_or((terminal_width, terminal_height), |footer_height| {
                bound_dims(terminal_width, footer_height.min(terminal_height.max(1)))
            });

        let config = WorkerConfig {
            width: terminal_width,
            height: terminal_height,
            options,
            managed,
            split_footer_height,
            writer,
        };

        // Spawn the render thread
        let handle = thread::Builder::new()
            .name("opentui-render".to_string())
            .spawn(move || {
                render_thread_main(render_rx, render_tx, config);
            })?;

        // Construction succeeds only after the worker has applied every
        // requested terminal option. Without this handshake, setup failures
        // arrive as an unrelated error on the caller's first command.
        match rx.recv() {
            Ok(RenderReply::StartupComplete(Ok(()))) => {}
            Ok(RenderReply::StartupComplete(Err(error))) => {
                drop(tx);
                join_startup_thread(handle)?;
                return Err(error);
            }
            Ok(RenderReply::Error(message)) => {
                drop(tx);
                join_startup_thread(handle)?;
                return Err(io::Error::other(message));
            }
            Err(_) => {
                drop(tx);
                join_startup_thread(handle)?;
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "render thread disconnected during startup",
                ));
            }
            Ok(_) => {
                drop(tx);
                join_startup_thread(handle)?;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected render thread startup reply",
                ));
            }
        }

        Ok(Self {
            tx,
            rx,
            handle: Some(handle),
            back_buffer: Some(OptimizedBuffer::new(buf_width, buf_height)),
            grapheme_pool: GraphemePool::new(),
            link_pool: LinkPool::new(),
            width: buf_width,
            height: buf_height,
            background: Rgba::BLACK,
            stats: ThreadedRenderStats::default(),
            throughput: crate::renderer::RenderThroughputStats::default(),
            last_present_at: Instant::now(),
            sync_output_override: None,
            remote_override: None,
            // As in the direct renderer: in the primary screen a row scrolled
            // off the top can land in the terminal's scrollback.
            scroll_optimization: options.use_alt_screen,
        })
    }

    /// Get buffer dimensions.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Get the back buffer for drawing.
    pub fn buffer(&mut self) -> &mut OptimizedBuffer {
        self.back_buffer_mut()
    }

    /// The back buffer, guaranteed present.
    ///
    /// `back_buffer` is `None` only transiently inside
    /// [`present_inner`](Self::present_inner); it is `Some` on entry to every
    /// public method. `get_or_insert_with` therefore reuses the existing
    /// buffer and never allocates on the drawing path — the closure runs only
    /// on the otherwise unreachable `None` case, which keeps the accessor
    /// panic-free.
    pub(super) fn back_buffer_mut(&mut self) -> &mut OptimizedBuffer {
        let (width, height) = (self.width, self.height);
        self.back_buffer
            .get_or_insert_with(|| OptimizedBuffer::new(width, height))
    }

    /// Get the grapheme pool for multi-codepoint graphemes.
    pub fn grapheme_pool(&mut self) -> &mut GraphemePool {
        &mut self.grapheme_pool
    }

    /// Get the link pool for hyperlinks.
    pub fn link_pool(&mut self) -> &mut LinkPool {
        &mut self.link_pool
    }

    /// Set the background color for clear operations.
    pub fn set_background(&mut self, color: Rgba) {
        self.background = color;
    }

    /// Clear the back buffer with the current background color.
    pub fn clear(&mut self) {
        let background = self.background;
        self.back_buffer_mut().clear(background);
    }

    /// Get rendering statistics.
    #[must_use]
    pub fn stats(&self) -> &ThreadedRenderStats {
        &self.stats
    }

    /// Get per-frame and cumulative cell and byte write counters.
    #[must_use]
    pub const fn throughput_stats(&self) -> crate::renderer::RenderThroughputStats {
        self.throughput
    }
}

fn join_startup_thread(handle: thread::JoinHandle<()>) -> io::Result<()> {
    handle.join().map_err(|payload| {
        io::Error::other(format!(
            "render thread panicked during startup: {}",
            panic_payload_message(payload.as_ref())
        ))
    })
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload")
}

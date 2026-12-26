//! CliRenderer — retained-mode renderer that owns the renderable tree,
//! render loop, and terminal lifecycle. Wraps the primitive `Renderer`.

use crate::buffer::OptimizedBuffer;
use crate::clock::{
    AnimationClock, AnimationTick, AnimationTickError, AnimationTickId, AnimationTickOptions,
    Clock, SystemClock,
};
use crate::color::Rgba;
use crate::input::{Event, InputBuffer, InputParser, KeyEvent, KeyEventType, PasteEvent};
use crate::renderer::{
    CloseOutputStatus, DEFAULT_MAX_FRAME_BYTES, FrameDroppedEvent, FrameSideband, HitGrid, Rect,
    Renderer, RendererOptions, ScreenMode, StdoutThreadState,
};
use crate::retained::base::{
    LifecyclePass, ListenerId, Renderable, RenderableHandle, RootRenderable, SidebandBudget,
    SidebandPass,
};
use crate::retained::context::RenderContext;
use crate::retained::key_input::{
    InputOutcome, KeyDispatch, KeyInput, KeyInputEvent, KeyListeners,
};
use crate::retained::mouse::{
    HitRegistration, MouseDispatch, PlacedRect, RenderableMouseEvent, RenderableMouseEventType,
};
use crate::retained::scrollback::{
    DEFAULT_CAPTURED_STDOUT_MAX_BYTES, ScrollbackCommit, ScrollbackError, ScrollbackQueue,
    ScrollbackRenderContext, ScrollbackSurface, ScrollbackSurfaceOptions, ScrollbackWriter,
    StdoutRowChunk, captured_stdout_row_bytes, dropped_lines_marker_commit,
    stdout_row_chunks_at_with_width_method, tail_column_after_commit,
    tail_column_after_stdout_line,
};
use crate::retained::selection::{LocalSelectionBounds, Selection};
use crate::terminal::{
    Capabilities, ClipboardTarget, ColorScheme, MouseButton, MouseEvent, MouseEventKind,
    MousePointerStyle, TerminalResponse,
};
use crate::text::{EditorView, SelectionBehavior};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::time::Instant;

#[path = "renderer_frame_callbacks.rs"]
mod frame_callbacks;
#[path = "renderer_key_records.rs"]
mod key_records;
#[path = "renderer_kitty_status.rs"]
mod kitty_status;
#[path = "renderer_links.rs"]
pub(super) mod links;
#[path = "renderer_post_process.rs"]
mod post_process;
#[path = "renderer_raw_mode.rs"]
mod raw_mode;
#[path = "renderer_stats.rs"]
mod stats;
#[path = "renderer_suspend.rs"]
mod suspend_resume;

pub use stats::CliRendererStats;

#[derive(Clone, Copy, Debug)]
struct LastSelectionClick {
    handle: RenderableHandle,
    count: u8,
    time: Instant,
    x: u32,
    y: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct CleanFrameState {
    render_size: (u32, u32),
    background_color: Rgba,
    selection_colors: (Option<Rgba>, Option<Rgba>),
    use_mouse: bool,
    captured_renderable: Option<RenderableHandle>,
    capabilities: Capabilities,
    cell_pixel_size: Option<(u32, u32)>,
}

impl CleanFrameState {
    fn matches(
        &self,
        render_size: (u32, u32),
        colors: (Rgba, (Option<Rgba>, Option<Rgba>)),
        use_mouse: bool,
        capabilities: &Capabilities,
        cell_pixel_size: Option<(u32, u32)>,
        captured_renderable: Option<RenderableHandle>,
    ) -> bool {
        let (background_color, selection_colors) = colors;
        self.render_size == render_size
            && self.background_color == background_color
            && self.selection_colors == selection_colors
            && self.use_mouse == use_mouse
            && self.captured_renderable == captured_renderable
            && &self.capabilities == capabilities
            && self.cell_pixel_size == cell_pixel_size
    }

    fn update(
        slot: &mut Option<Self>,
        render_size: (u32, u32),
        colors: (Rgba, (Option<Rgba>, Option<Rgba>)),
        use_mouse: bool,
        capabilities: &Capabilities,
        cell_pixel_size: Option<(u32, u32)>,
        captured_renderable: Option<RenderableHandle>,
    ) {
        let (background_color, selection_colors) = colors;
        if let Some(existing) = slot.as_mut() {
            existing.render_size = render_size;
            existing.background_color = background_color;
            existing.selection_colors = selection_colors;
            existing.use_mouse = use_mouse;
            existing.captured_renderable = captured_renderable;
            existing.cell_pixel_size = cell_pixel_size;
            if &existing.capabilities != capabilities {
                existing.capabilities.clone_from(capabilities);
            }
        } else {
            *slot = Some(Self {
                render_size,
                background_color,
                selection_colors,
                use_mouse,
                captured_renderable,
                capabilities: capabilities.clone(),
                cell_pixel_size,
            });
        }
    }
}

/// Rust-native renderer creation options for the OpenTUI compatibility layer.
///
/// One struct, matching upstream: `createCliRenderer` takes a single options
/// object, and so does this. Applied fields control target geometry, screen
/// mode, alternate screen, capability probing, mouse tracking, Kitty keyboard
/// flags, external output capture, console mode, Kitty image transport,
/// remote-session hint, frame stats collection and sample limit, and Ctrl+C
/// teardown. Scheduler and host-overlay fields (`target_fps`, `max_fps`,
/// `use_thread`, `debounce_delay`, `memory_snapshot_interval`,
/// `enable_mouse_movement`, `auto_focus`, `use_console`,
/// `open_console_on_error`, `console_options`, `footer_height`, `exit_signals`)
/// are *carried*: the renderer stores them and reports them back through
/// [`CliRenderer::config`].
///
/// Upstream stream, callback, and clock fields (`stdin`, `stdout`,
/// `bufferedOutput`, `postProcessFns`, `prependInputHandlers`, `onDestroy`,
/// `clock`) cannot live in a `Clone + PartialEq` configuration struct and are
/// written exceptions: use [`CliRenderer::add_post_process_fn`],
/// [`CliRenderer::on_key_input`], [`CliRenderer::set_clock`], and the
/// writer constructors instead.
///
/// # Construction
///
/// The struct is not `#[non_exhaustive]`, so a struct literal must name every
/// field. Spread the defaults to name only what you change:
///
#[derive(Clone, Debug, PartialEq)]
pub struct CliRendererConfig {
    /// Fallback/render target width in cells.
    pub width: u32,
    /// Fallback/render target height in cells.
    pub height: u32,
    /// Initial buffer background color.
    pub background_color: Rgba,
    /// What happens to writes the host sends to its own stdout.
    ///
    /// [`ExternalOutputMode::CaptureStdout`] turns on the scrollback queue; in
    /// any other mode the scrollback writes return
    /// [`ScrollbackError::NotCapturingStdout`]. This crate never takes over
    /// host stdout. Upstream default: [`ExternalOutputMode::Passthrough`].
    pub external_output_mode: ExternalOutputMode,
    /// Frames per second the application should aim for in continuous mode.
    ///
    /// Carried, not applied: this crate prescribes no frame loop. The
    /// application calls [`CliRenderer::render_frame`] on whatever schedule it
    /// chooses. Upstream default: 30.
    pub target_fps: u32,
    /// Maximum frames per second ceiling for an application frame scheduler.
    ///
    /// Carried, not applied: this crate prescribes no frame loop. Upstream
    /// default: 60.
    pub max_fps: u32,
    /// Whether the renderer should use a dedicated rendering thread when
    /// supported by the host runtime.
    ///
    /// Carried, not applied during construction; see
    /// [`CliRenderer::set_stdout_thread_enabled`] for the background stdout
    /// writer thread. Upstream default: true.
    pub use_thread: bool,
    /// Debounce delay in milliseconds for resize and redraw scheduling.
    ///
    /// Carried, not applied: this crate prescribes no frame loop. Upstream
    /// default: 100.
    pub debounce_delay: u64,
    /// Interval in milliseconds between memory snapshots, or 0 to disable.
    ///
    /// Carried, not applied. Upstream default: 0.
    pub memory_snapshot_interval: u64,
    /// Maximum number of frame time samples retained while `gather_stats` is
    /// true.
    ///
    /// Applied by [`CliRenderer::stats`]. Setting this to 0 retains no frame
    /// time samples. Upstream default: 300.
    pub max_stat_samples: usize,
    /// Whether each frame records its frame time for
    /// [`CliRenderer::stats`].
    ///
    /// When true, the renderer keeps the last `max_stat_samples` frame times.
    /// Setting it to false clears them at the next frame. Upstream default:
    /// false.
    pub gather_stats: bool,
    /// Whether a Ctrl+C key press destroys the renderer.
    ///
    /// When true, [`CliRenderer::dispatch_key`] and [`CliRenderer::feed_input`]
    /// call [`CliRenderer::destroy`] after the key listeners have run, for a
    /// Ctrl+C press or repeat (not a release). `feed_input` dispatches every
    /// event in its call first and destroys at the end. A listener calling
    /// `prevent_default` does not stop the exit. The renderer never exits the
    /// process; the application sees [`CliRenderer::is_destroyed`] and ends
    /// its own loop. Upstream default: true.
    ///
    /// Visible change: an application that feeds input through the renderer and
    /// handles Ctrl+C itself, for example in a confirm prompt, must set this
    /// to false. Before, the field was carried and never acted on.
    pub exit_on_ctrl_c: bool,
    /// Signal names that trigger graceful shutdown in host runtimes, or `None`
    /// for the upstream default list (`SIGTERM`, `SIGINT`, `SIGQUIT`,
    /// `SIGABRT`).
    ///
    /// Carried, not applied: signal ownership belongs to the application.
    pub exit_signals: Option<Vec<String>>,
    /// Screen presentation mode for terminal-backed construction.
    ///
    /// Applied by [`CliRenderer::with_terminal_config`] and
    /// [`CliRenderer::with_terminal_config_and_writer`]:
    /// [`ScreenMode::MainScreen`] disables the alternate screen, and
    /// [`ScreenMode::SplitFooter`] opens a split footer of the requested
    /// height. Upstream default: [`ScreenMode::AlternateScreen`].
    pub screen_mode: ScreenMode,
    /// Optional split-footer height mirroring upstream `footerHeight`.
    ///
    /// Carried; for split-footer construction prefer
    /// [`ScreenMode::SplitFooter`] in `screen_mode` or
    /// [`CliRenderer::with_terminal_split_footer`]. Upstream default: `None`.
    pub footer_height: Option<u32>,
    /// Legacy experimental split-footer height mirroring upstream
    /// `experimental_splitHeight`.
    ///
    /// When `screen_mode` is [`ScreenMode::AlternateScreen`] and this is
    /// `Some(h)` with `h > 0`, [`CliRenderer::with_terminal_config`] and
    /// [`CliRenderer::with_terminal_config_and_writer`] construct a split
    /// footer of `h` rows. Upstream default: `None`.
    pub experimental_split_height: Option<u32>,
    /// Whether terminal-backed construction enters the alternate screen.
    ///
    /// Applied when `screen_mode` is not [`ScreenMode::MainScreen`] or
    /// [`ScreenMode::SplitFooter`]. Upstream default: true.
    pub use_alternate_screen: bool,
    /// Kitty keyboard protocol settings, or `None` to disable the protocol.
    ///
    /// Applied by terminal-backed renderers: construction pushes
    /// [`KittyKeyboardOptions::flags`] to the terminal, destroy pops them, and
    /// a change through [`CliRenderer::config_mut`] or
    /// [`CliRenderer::set_config`] pushes or pops before the next
    /// [`CliRenderer::render_frame`]. Flags of 0 count as `None`. Headless
    /// renderers write nothing. The terminal then reports keys as CSI-u
    /// sequences, which [`CliRenderer::feed_input`] parses. Upstream default:
    /// `Some(KittyKeyboardOptions::default())` — upstream treats an absent
    /// option and an empty object identically, so a single `Option` loses
    /// nothing.
    pub use_kitty_keyboard: Option<KittyKeyboardOptions>,
    /// Whether a left click should focus the nearest focusable renderable.
    ///
    /// Carried, not applied: focus was deliberately removed from the retained
    /// tree in 0.8.0 because focus is an application concern, and this option
    /// does not bring it back. Upstream default: true.
    pub auto_focus: bool,
    /// Whether the console overlay is enabled (legacy alias for
    /// `console_mode`).
    ///
    /// Carried, not applied: this crate has no console overlay. Upstream
    /// default: true.
    pub use_console: bool,
    /// Initial console overlay mode, mirrored to [`CliRenderer::console_mode`].
    ///
    /// Carried, not applied: this crate has no console overlay. Upstream
    /// default: [`ConsoleMode::ConsoleOverlay`].
    pub console_mode: ConsoleMode,
    /// Whether an uncaught error should open the console overlay.
    ///
    /// Carried, not applied: this crate has no console overlay.
    /// Upstream default: true.
    pub open_console_on_error: bool,
    /// Whether terminal mouse tracking is enabled during terminal-backed
    /// construction. Headless renderers carry the value without terminal I/O.
    /// Upstream default: true.
    pub use_mouse: bool,
    /// Whether mouse movement events are reported when `use_mouse` is true.
    ///
    /// Carried, not applied separately from `use_mouse`. Upstream default:
    /// true.
    pub enable_mouse_movement: bool,
    /// Initial Kitty graphics image transport mode, mirrored to
    /// [`CliRenderer::kitty_image_transport`].
    ///
    /// Upstream default: [`KittyImageTransport::Raw`].
    pub kitty_image_transport: KittyImageTransport,
    /// Whether the renderer runs in test mode without startup terminal
    /// capability queries.
    ///
    /// Applied by terminal-backed constructors: when true, startup capability
    /// probing (`query_capabilities`) is disabled. Upstream default: false.
    pub testing: bool,
    /// Explicit override for whether the session runs over a remote link
    /// (such as SSH or mosh), or `None` to auto-detect from environment
    /// variables.
    ///
    /// Applied during construction to [`CliRenderer::is_remote`]. Upstream
    /// default: `None`.
    pub remote: Option<bool>,
    /// Console-overlay options.
    ///
    /// Carried, not applied: this crate has no console overlay.
    pub console_options: ConsoleOptions,
}

impl CliRendererConfig {
    /// Set fallback/target `(width, height)` in cells.
    #[must_use]
    pub const fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Set the initial buffer background color.
    #[must_use]
    pub const fn with_background_color(mut self, background_color: Rgba) -> Self {
        self.background_color = background_color;
        self
    }

    /// Set the terminal screen presentation mode.
    #[must_use]
    pub const fn with_screen_mode(mut self, screen_mode: ScreenMode) -> Self {
        self.screen_mode = screen_mode;
        self
    }

    /// Set whether terminal mouse tracking is enabled.
    #[must_use]
    pub const fn with_mouse(mut self, use_mouse: bool) -> Self {
        self.use_mouse = use_mouse;
        self
    }

    /// Set whether Ctrl+C destroys the renderer.
    #[must_use]
    pub const fn with_exit_on_ctrl_c(mut self, exit_on_ctrl_c: bool) -> Self {
        self.exit_on_ctrl_c = exit_on_ctrl_c;
        self
    }

    /// Set Kitty keyboard protocol options, or `None` to disable it.
    #[must_use]
    pub const fn with_kitty_keyboard(mut self, options: Option<KittyKeyboardOptions>) -> Self {
        self.use_kitty_keyboard = options;
        self
    }

    /// Set whether test mode disables startup capability queries.
    #[must_use]
    pub const fn with_testing(mut self, testing: bool) -> Self {
        self.testing = testing;
        self
    }
}

impl Default for CliRendererConfig {
    fn default() -> Self {
        Self {
            width: 80,
            height: 24,
            background_color: Rgba::TRANSPARENT,
            external_output_mode: ExternalOutputMode::Passthrough,
            target_fps: 30,
            max_fps: 60,
            use_thread: true,
            debounce_delay: 100,
            memory_snapshot_interval: 0,
            max_stat_samples: stats::DEFAULT_MAX_STAT_SAMPLES,
            gather_stats: false,
            exit_on_ctrl_c: true,
            exit_signals: None,
            screen_mode: ScreenMode::AlternateScreen,
            footer_height: None,
            experimental_split_height: None,
            use_alternate_screen: true,
            use_kitty_keyboard: Some(KittyKeyboardOptions::default()),
            auto_focus: true,
            use_console: true,
            console_mode: ConsoleMode::ConsoleOverlay,
            open_console_on_error: true,
            use_mouse: true,
            enable_mouse_movement: true,
            kitty_image_transport: KittyImageTransport::Raw,
            testing: false,
            remote: None,
            console_options: ConsoleOptions::default(),
        }
    }
}

impl CliRendererConfig {
    /// Return this config with the size upstream `createCliRenderer` would
    /// choose.
    ///
    /// Upstream takes each dimension from the terminal first, then from the
    /// config, then from 80 by 24: `stdout.columns || config.width || 80` and
    /// `stdout.rows || config.height || 24` (`renderer.ts:684-685` at
    /// `da5507e1`). As with JavaScript's `||`, a zero at any step counts as no
    /// value. `terminal` is the terminal's `(columns, rows)`, or `None` when
    /// it reports no size, as [`terminal_size`](crate::terminal::terminal_size)
    /// does when stdout is not a terminal. The other fields are unchanged.
    #[must_use]
    pub fn sized_to_terminal(mut self, terminal: Option<(u16, u16)>) -> Self {
        let (columns, rows) = terminal.unwrap_or((0, 0));
        self.width = first_nonzero(u32::from(columns), self.width, 80);
        self.height = first_nonzero(u32::from(rows), self.height, 24);
        self
    }
}

/// The first nonzero of a terminal value and a config value, else the default.
const fn first_nonzero(terminal: u32, config: u32, default: u32) -> u32 {
    if terminal != 0 {
        terminal
    } else if config != 0 {
        config
    } else {
        default
    }
}

/// Former name of [`CliRendererConfig`]'s carried option set.
///
/// The two structs were folded into one in 0.9.0. This alias keeps the name
/// resolving, but a struct literal written against the old type will not
/// compile unchanged: it must also supply `width`, `height`, and
/// `background_color`, or spread `..Default::default()`.
#[deprecated(
    since = "0.9.0",
    note = "the option set was folded into CliRendererConfig; use CliRendererConfig"
)]
pub type CliRendererOptions = CliRendererConfig;

/// How writes the host sends to its own stdout are treated while the renderer
/// owns the screen.
///
/// Mirrors upstream `ExternalOutputMode`, read from `anomalyco/opentui` at this
/// repository's pinned head `da5507e1`, `packages/core/src/renderer.ts:227-233`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExternalOutputMode {
    /// Queue host stdout and replay it above a reserved footer. Upstream
    /// accepts this only together with its `split-footer` screen mode, which
    /// here is [`CliRenderer::with_terminal_split_footer`]; this crate also
    /// accepts it in the other modes, where the application drains the queue.
    CaptureStdout,
    /// Leave host stdout alone. Upstream's default.
    #[default]
    Passthrough,
}

/// What the renderer does with the console overlay.
///
/// Mirrors upstream `ConsoleMode`, pinned head `da5507e1`,
/// `packages/core/src/renderer.ts:242-248`. Read and set it with
/// [`CliRenderer::console_mode`] and [`CliRenderer::set_console_mode`].
///
/// Carried, not applied: this crate has no console overlay,
/// so neither value captures console output or draws anything.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ConsoleMode {
    /// Capture console output and show the overlay. Upstream's default for
    /// `createCliRenderer`.
    #[default]
    ConsoleOverlay,
    /// Hide the overlay. Upstream's default for `createTestRenderer`.
    Disabled,
}

/// The terminal's text-area size in pixels.
///
/// Mirrors upstream `PixelResolution`, pinned head `da5507e1`,
/// `packages/core/src/renderer.ts:250-253`. [`CliRenderer::resolution`]
/// reports it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelResolution {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl PixelResolution {
    /// A resolution of `width` by `height` pixels.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

/// How a Kitty graphics transfer sends image data.
///
/// Mirrors upstream `KittyImageTransport` at the reviewed head `32d67005`,
/// `packages/core/src/renderer.ts:110`. Reviewed head only: the stable pin
/// `da5507e1` has no such export.
///
/// Transfers use the in-tree terminal graphics encoder. With the `kitty-zlib`
/// (or `image`) feature enabled, [`Zlib`](Self::Zlib) compresses Kitty payloads
/// with RFC-1950 zlib (`o=z`) whenever the deflated bytes are strictly smaller
/// than raw input; otherwise (or without `kitty-zlib`) transfers fall back to
/// uncompressed data and [`CliRenderer::kitty_image_transport_status`] reports
/// the fallback. File transfers (`t=f`) remain pending their encoder medium.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KittyImageTransport {
    /// Send the image data inline and uncompressed. Upstream's default.
    #[default]
    Raw,
    /// Send the image data inline, zlib-compressed when that is smaller.
    Zlib,
    /// Write the image data to a temporary file and send its path.
    File,
}

/// The encoding of a Kitty graphics transfer.
///
/// Mirrors the `effective` member of upstream `KittyImageTransportStatus`
/// (reviewed head `32d67005`, `packages/core/src/renderer.ts:115`). Reviewed
/// head only.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KittyImageEncoding {
    /// Uncompressed pixels.
    Raw,
    /// Zlib-compressed pixels.
    Zlib,
    /// A PNG file's bytes, unchanged.
    Png,
    /// A temporary file's path.
    File,
}

/// The state of the Kitty file-transfer medium.
///
/// Mirrors the `fileState` member of upstream `KittyImageTransportStatus`
/// (reviewed head `32d67005`, `packages/core/src/renderer.ts:116`). Reviewed
/// head only.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KittyFileTransportState {
    /// File transfer was not requested.
    Disabled,
    /// The terminal is being asked whether it reads local files.
    Probing,
    /// The terminal reads local files.
    Ready,
    /// File transfer cannot work here.
    Unsupported,
    /// The terminal did not confirm a file in time.
    Timeout,
    /// A file could not be written or removed.
    IoError,
    /// The application cancelled the pending files.
    Cancelled,
}

/// The reason a Kitty transfer did not use the requested transport.
///
/// Mirrors the `fallback` member of upstream `KittyImageTransportStatus`
/// (reviewed head `32d67005`, `packages/core/src/renderer.ts:117`). Reviewed
/// head only.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KittyImageTransportFallback {
    /// The requested transport was used.
    None,
    /// The file medium was still being probed.
    NotReady,
    /// The file medium is not available.
    Unavailable,
    /// The pending files would exceed the byte or file budget.
    Budget,
    /// A file for the same image is still pending.
    Busy,
    /// The temporary file could not be prepared.
    Preparation,
    /// Compression did not make the data smaller, or was not applied.
    Compression,
}

/// The Kitty image transport requested and the one in effect.
///
/// Mirrors upstream `KittyImageTransportStatus` at the reviewed head
/// `32d67005`, `packages/core/src/renderer.ts:113-120`. Reviewed head only.
/// [`CliRenderer::kitty_image_transport_status`] reports it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KittyImageTransportStatus {
    /// The transport last requested.
    pub requested: KittyImageTransport,
    /// The encoding the transfers use.
    pub effective: KittyImageEncoding,
    /// The state of the file medium.
    pub file_state: KittyFileTransportState,
    /// Why the transfers do not use the requested transport.
    pub fallback: KittyImageTransportFallback,
    /// Temporary files sent and not yet confirmed.
    pub pending_files: u32,
    /// Total size of the pending files in bytes.
    pub pending_bytes: u32,
}

/// Kitty keyboard protocol progressive-enhancement flags.
///
/// Mirrors upstream `KittyKeyboardOptions`, pinned head `da5507e1`,
/// `packages/core/src/renderer.ts:554-568`. Upstream treats an absent option
/// and an empty object alike: both mean "enabled with the defaults below".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KittyKeyboardOptions {
    /// Disambiguate escape codes. Fixes ESC timing, alt+key ambiguity, and
    /// makes Ctrl+C a key event. Upstream default: true.
    pub disambiguate: bool,
    /// Report alternate keys (numpad, shifted, base layout). Upstream
    /// default: true.
    pub alternate_keys: bool,
    /// Report event types (press, repeat, release). Upstream default: false.
    pub events: bool,
    /// Report all keys as escape codes. Upstream default: false.
    pub all_keys_as_escapes: bool,
    /// Report the text associated with key events. Upstream default: false.
    pub report_text: bool,
}

impl Default for KittyKeyboardOptions {
    fn default() -> Self {
        Self {
            disambiguate: true,
            alternate_keys: true,
            events: false,
            all_keys_as_escapes: false,
            report_text: false,
        }
    }
}

impl KittyKeyboardOptions {
    /// The combined protocol flag value these options describe.
    ///
    /// The bit values are the Kitty keyboard protocol's own: 1 disambiguate,
    /// 2 event types, 4 alternate keys, 8 all keys as escape codes, 16
    /// associated text. A terminal-backed [`CliRenderer`] writes
    /// `CSI > {flags} u` to turn the protocol on.
    #[must_use]
    pub const fn flags(self) -> u32 {
        let mut flags = 0;
        if self.disambiguate {
            flags |= 0b1;
        }
        if self.events {
            flags |= 0b10;
        }
        if self.alternate_keys {
            flags |= 0b100;
        }
        if self.all_keys_as_escapes {
            flags |= 0b1000;
        }
        if self.report_text {
            flags |= 0b1_0000;
        }
        flags
    }
}

/// An action the upstream console overlay can bind a key to.
///
/// Mirrors upstream's `ConsoleAction` string union, pinned head `da5507e1`,
/// `packages/core/src/console.ts:241` and its default bindings at `:243-255`.
/// It is a closed set upstream, so it is an enum here rather than a string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConsoleAction {
    /// Scroll the log up one line.
    ScrollUp,
    /// Scroll the log down one line.
    ScrollDown,
    /// Jump to the top of the log.
    ScrollToTop,
    /// Jump to the bottom of the log.
    ScrollToBottom,
    /// Move the overlay to the previous screen position.
    PositionPrevious,
    /// Move the overlay to the next screen position.
    PositionNext,
    /// Grow the overlay.
    SizeIncrease,
    /// Shrink the overlay.
    SizeDecrease,
    /// Write the stored log to a file.
    SaveLogs,
    /// Copy the current selection.
    CopySelection,
}

/// One console-overlay key binding.
///
/// Mirrors the element type of upstream's `ConsoleOptions.keyBindings`,
/// pinned head `da5507e1`, `packages/core/src/console.ts:275`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ConsoleKeyBinding {
    /// The key name, as upstream spells it: `"y"`, `"up"`, `"+"`.
    pub name: String,
    /// Whether Ctrl must be held.
    pub ctrl: bool,
    /// Whether Shift must be held.
    pub shift: bool,
    /// The action the binding runs.
    pub action: ConsoleAction,
}

impl ConsoleKeyBinding {
    /// A binding with no modifiers.
    #[must_use]
    pub fn new(name: impl Into<String>, action: ConsoleAction) -> Self {
        Self {
            name: name.into(),
            ctrl: false,
            shift: false,
            action,
        }
    }

    /// Require Ctrl.
    #[must_use]
    pub fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    /// Require Shift.
    #[must_use]
    pub fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }
}

/// Console-overlay options.
///
/// Upstream's type is `Omit<ConsoleOptions, "clock">`, 22 optional members
/// (pinned head `da5507e1`, `packages/core/src/console.ts:257-280`). This
/// crate has no console overlay, so it carries the one member the renderer
/// integration actually sets and records the rest as not carried. Adding a
/// member here later is additive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsoleOptions {
    /// Key bindings for the console overlay. Carried, never applied: this
    /// crate draws cells and has no overlay to bind keys on.
    pub key_bindings: Vec<ConsoleKeyBinding>,
}

type StdoutDrainListeners = Vec<(ListenerId, Box<dyn FnMut()>)>;
type FrameDroppedListeners = Vec<(ListenerId, Box<dyn FnMut(FrameDroppedEvent)>)>;

/// Retained-mode CLI renderer. Owns the root renderable, render loop,
/// and delegates to the primitive `Renderer` for cell-buffer diff and ANSI output.
pub struct CliRenderer {
    root: RootRenderable,
    config: CliRendererConfig,
    back_buffer: OptimizedBuffer,
    primitive: Option<Renderer>,
    /// Time source for frame deltas and multi-click detection.
    clock: Box<dyn Clock>,
    /// Origin timestamp for converting `Clock::now()` instants to milliseconds
    /// on `animation_clock`.
    animation_clock_origin: Instant,
    /// Shared animation clock (GH #29 / upstream PR #1803).
    animation_clock: AnimationClock,
    last_frame: Instant,
    /// Frame callbacks with their ids, in registration order.
    frame_callbacks: Vec<(usize, frame_callbacks::FrameCallback)>,
    /// Layout-changed callbacks with their ids, in registration order
    /// (`anomalyco/opentui` `#2228`).
    layout_changed_callbacks: Vec<(usize, frame_callbacks::LayoutChangedCallback)>,
    /// The functions that change each finished frame; see
    /// [`CliRenderer::add_post_process_fn`].
    post_process: post_process::PostProcessFns,
    /// The id the next frame callback gets. It never goes back.
    next_frame_callback_id: usize,
    /// The id the next layout-changed callback gets. It never goes back.
    next_layout_changed_callback_id: usize,
    /// Last retained-tree layout fingerprint observed when layout-changed
    /// callbacks are registered.
    last_layout_snapshot: Option<frame_callbacks::LayoutSnapshot>,
    frame_id: u64,
    render_requested: bool,
    destroyed: bool,
    selection_update_pending: bool,
    scrollback_queue: ScrollbackQueue,
    /// Unfinished trailing captured stdout row held across writes so split
    /// combining marks or variation selectors attach to their base character
    /// before being committed (upstream PR #2067).
    pending_stdout_row: String,
    /// Trailing incomplete UTF-8 bytes (0..=3) carried across
    /// [`CliRenderer::capture_stdout_bytes_to_scrollback`] writes (GH #47 / PR #1735).
    pending_stdout_utf8: Vec<u8>,
    /// Maximum accounted bytes held for queued captured stdout rows (GH #47 / PR #1856).
    stdout_max_bytes: usize,
    /// Whether captured stdout backpressure is currently active (`write` returned `false`).
    stdout_backpressure: bool,
    /// Cumulative captured stdout rows dropped by overflow (GH #47 / PR #1856).
    stdout_dropped_lines: u64,
    /// Listeners fired when queued captured stdout bytes fall below half the bound.
    stdout_drain_listeners: StdoutDrainListeners,
    /// Single-frame output byte limit mirrored to the primitive renderer (GH #51 / PR #1890).
    max_frame_bytes: Option<usize>,
    /// Listeners notified once per distinct oversized dropped frame or scrollback commit.
    frame_dropped_listeners: FrameDroppedListeners,
    /// Whether Kitty image uploads were deferred to subsequent frames.
    image_uploads_pending: bool,
    /// Dropped-frame counter when running without a primitive terminal renderer.
    headless_dropped_frames: u64,
    /// Cumulative dropped bytes when running without a primitive terminal renderer.
    headless_dropped_frame_bytes: u64,
    scrollback_tail_column: u32,
    /// The tail column after the last queued commit and the width it was
    /// computed at, so each captured write reads it without a pass over the
    /// whole queue. A width change voids it; a tail reset clears it.
    queued_scrollback_tail: Option<(u32, u32)>,
    /// Terminal capabilities [`CliRenderer::render_frame_headless`] hands to
    /// the sideband walk. There is no terminal to detect these from headless,
    /// so a caller that wants a surface to behave as if Kitty graphics (or
    /// another capability) were available sets this explicitly.
    headless_capabilities: Capabilities,
    /// Optional pixel geometry used as the headless stand-in for a terminal
    /// profile's correlated cell size.
    headless_cell_pixel_size: Option<(u32, u32)>,
    /// The pixel resolution a headless renderer reports; see
    /// [`CliRenderer::set_headless_resolution`].
    headless_resolution: Option<PixelResolution>,
    /// The carried console mode; see [`CliRenderer::set_console_mode`].
    console_mode: ConsoleMode,
    /// The requested Kitty image transport and what the transfers so far
    /// report; see [`CliRenderer::kitty_image_transport_status`].
    kitty_status: kitty_status::KittyTransportTracker,
    /// Local-pane Kitty `t=f` probe and bounded temp-file staging manager
    ///.
    kitty_file_transport:
        std::cell::RefCell<crate::retained::kitty_file_transport::KittyFileTransport>,
    /// The sideband output headless render passes have collected since the
    /// last [`CliRenderer::take_headless_sideband`] call. Headless rendering
    /// never presents, so nothing else consumes this; each pass appends
    /// rather than replacing, so nothing is lost between passes until it is
    /// taken.
    headless_sideband: FrameSideband,
    /// Each node's [`Renderable::teardown_sideband`] as of the last sideband
    /// walk, keyed by handle. A handle the next walk does not visit has left
    /// the tree, and its bytes go out once in that frame.
    sideband_teardowns: BTreeMap<RenderableHandle, FrameSideband>,
    /// Scratch map the next walk fills; swapped with `sideband_teardowns`
    /// so a tree with nothing to tear down never allocates.
    sideband_teardowns_next: BTreeMap<RenderableHandle, FrameSideband>,
    /// Headless-mode Kitty image invalidation epoch incremented by
    /// [`CliRenderer::invalidate_kitty_images`] (upstream PR #2251).
    headless_kitty_epoch: usize,
    hit_grid: HitGrid,
    hit_handles: Vec<RenderableHandle>,
    hit_rects: HashMap<RenderableHandle, PlacedRect>,
    pressed_renderable: Option<RenderableHandle>,
    /// The node that got the last left press, until a left release. A left
    /// drag goes to it; other buttons do not change it.
    left_pressed_renderable: Option<RenderableHandle>,
    captured_renderable: Option<RenderableHandle>,
    /// Last left-drag pointer event, used to synthesize `DragEnd` + `Up` at
    /// the last drag coordinates if a new left press reveals a lost release
    /// (upstream PR #2065).
    last_drag: Option<MouseEvent>,
    last_over_renderable: Option<RenderableHandle>,
    latest_pointer: Option<MouseEvent>,
    selection: Option<Selection>,
    selection_containers: Vec<RenderableHandle>,
    last_selection_click: Option<LastSelectionClick>,
    selection_finished: bool,
    /// Renderer default selection colors inherited by renderables that do not
    /// set their own `selection_bg` or `selection_fg` (upstream PRs #2196, #2198).
    selection_bg: Option<Rgba>,
    selection_fg: Option<Rgba>,
    key_listeners: KeyListeners,
    input_parser: InputParser,
    input_buffer: InputBuffer,
    reuse_clean_frames: bool,
    /// When true, verify skipped clean frames and primitive diffs against a
    /// full repaint (GH #40 / upstream PR #1783).
    verify_frame_diff: bool,
    clean_frame_state: Option<CleanFrameState>,
    frame_stats: stats::FrameStats,
    /// Last session width method propagated through the retained tree (GH #83).
    last_width_method: Option<crate::unicode::WidthMethod>,
    /// Damaged-row band repaint tracking state (GH #32 / upstream PR #1810).
    band_repaint: renderer_bands::BandRepaintState,
    /// Presenting pool for headless retained GPU exports.
    headless_links: crate::link::LinkPool,
    last_paint_link_key: Option<links::PaintLinkKey>,
    /// Previous headless frame buffer used by [`CliRenderer::render_frame_export`]
    /// to compute incremental coalesced damage rectangles without a terminal.
    headless_gpu_front: Option<OptimizedBuffer>,
    /// Reusable buffer diff for headless GPU frame exports.
    headless_gpu_diff: crate::renderer::BufferDiff,
    /// Monotonic frame sequence number for headless GPU frame exports.
    headless_gpu_frame_seq: u64,
    /// Per-viewport aggregate decoded media residency budget (`<= 64 MiB` default).
    media_budget: crate::media_budget::ViewportMediaBudget,
}

mod renderer_bands;
mod renderer_construction;
mod renderer_frame;
mod renderer_mouse;
mod renderer_present_pass;
mod renderer_projection;
mod renderer_selection;
mod renderer_stdout;
mod renderer_terminal;

pub use renderer_projection::{ProjectedTreeReport, TreeNodeProjectionMeta, TreeProjectionOptions};

impl Drop for CliRenderer {
    fn drop(&mut self) {
        if let Some(primitive) = &self.primitive
            && primitive.terminal().restore_on_drop()
        {
            self.destroy();
        }
    }
}

/// Create a terminal-backed renderer of `width` by `height` cells.
///
/// The size is used as given. Upstream `createCliRenderer` takes the
/// terminal's size first; [`create_cli_renderer_sized_to_terminal`] does the
/// same.
///
/// # Errors
///
/// Propagates the terminal setup error from the primitive renderer.
#[path = "renderer_support.rs"]
mod support;
use support::{
    clean_recursive, clear_selection_recursive, collect_frame_sideband, find_renderable_by_handle,
    find_renderable_by_handle_mut, has_selection_recursive, lifecycle_pass_recursive,
    mouse_bubble_chain, notify_selection_recursive, propagate_width_method_recursive,
    raw_event_kind, renderable_path,
};
#[allow(deprecated)]
pub use support::{
    create_cli_renderer, create_cli_renderer_sized_to_terminal, create_cli_renderer_with_config,
    create_cli_renderer_with_options, create_headless_renderer,
    create_headless_renderer_with_config, create_headless_renderer_with_options,
};

#[cfg(test)]
#[path = "renderer_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "renderer_negative_path_tests.rs"]
mod negative_path_tests;

#[cfg(test)]
#[path = "renderer_scrollback_tests.rs"]
mod scrollback_tests;

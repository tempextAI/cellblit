//! `cellblit` — Renderer-first terminal UI engine for Rust
//!
//! CellBlit is a pure-Rust terminal rendering engine. It gives you precise control
//! over double-buffered cell grids, Porter-Duff alpha compositing, grapheme-safe
//! Unicode, streaming Markdown, and terminal graphics without forcing a prescribed
//! widget framework or event loop.
//!
//! # How This Crate Fits In
//!
//! You provide your own application loop and state architecture; CellBlit provides
//! the rendering, diffing, text, input, and terminal primitives that make that loop
//! fast and predictable. Every layer works independently.
//!
//! # Architecture At A Glance
//!
//! - `renderer`: Double-buffered rendering, diff detection, hit testing, threaded output
//! - `retained`: App-grade retained `Renderable` tree (`CliRenderer`, widgets, scrollback, typed downcasting)
//! - `surface`: Multi-layer cell compositing (`SurfaceStack`, `CellLayer`, `ScrollView`, `SplitPane`)
//! - `buffer`: Cell grids, scissor clipping, opacity stacking, compositing
//! - `cell` / `style` / `color`: The core visual primitives (`Cell`, `Style`, `Rgba`)
//! - `ansi`: ANSI escape emission with state tracking for minimal output
//! - `terminal`: Raw mode, capability detection, `TerminalLoop`/`CliTerminalLoop`, and image protocols
//! - `input`: Parsers (`InputParser`, `InputPump`, timed `StdinParser`) and `FocusStack`
//! - `text`: Rope-backed text buffers, editing, wrapping, views, and `CodeView`
//! - `markdown` (default feature `markdown`): Incremental streaming CommonMark/GFM renderer
//! - `highlight`: Syntax tokenization, capture layers, and themes
//! - `clipboard` (feature `host-clipboard`): OSC 52 and host clipboard services
//! - `image` / `video` / `audio` / `qrcode`: Optional media and QR subsystems
//! - `animation` / `clock` / `post`: Timelines, injectable clocks, and post-processing filters
//! - `console` / `report` / `plugins` / `slot` / `hast` / `framework`: Supporting primitives
//! - `unicode` / `grapheme_pool` / `link` / `link_detect`: Widths, interned graphemes, OSC 8 links
//! - `termctrl` (feature `termctrl`): Semantic terminal snapshot queries over Unix sockets
//! - `prelude`: Everyday imports for direct and retained applications
//!
//! # Data Flow
//!
//! ```text
//! App draws into OptimizedBuffer
//!     -> Renderer diffs back vs front buffers
//!     -> AnsiWriter emits minimal ANSI sequences
//!     -> Terminal writes to stdout (optionally with sync output)
//! ```
//!
//! This flow is intentionally simple: the rendering engine owns output timing
//! and correctness, while your application owns structure and behavior.

// Crate-level lint configuration
#![deny(unsafe_code)] // Unsafe code requires explicit boundary allow + justification (POSIX/Win32 terminal FFI)
#![allow(dead_code)] // Public API functions not yet used internally
#![allow(clippy::cast_possible_truncation)] // Intentional coordinate casts
#![allow(clippy::cast_sign_loss)] // Intentional coordinate conversions
#![allow(clippy::cast_precision_loss)] // Intentional for color math
#![allow(clippy::cast_possible_wrap)] // Intentional coordinate conversions
#![allow(clippy::module_name_repetitions)] // Allow Cell::CellContent etc
#![allow(clippy::struct_excessive_bools)] // Terminal state needs multiple flags
#![allow(clippy::missing_errors_doc)] // Docs WIP
#![allow(clippy::missing_panics_doc)] // Docs WIP
#![allow(clippy::missing_const_for_fn)] // Many functions could be const, not critical
#![allow(clippy::doc_markdown)] // Allow technical names without backticks
#![allow(clippy::use_self)] // Allow explicit type names in impl blocks
#![allow(clippy::format_push_string)] // format! with push_str is fine
#![allow(clippy::needless_pass_by_value)] // Allow pass by value for small Copy types
#![allow(clippy::suboptimal_flops)] // Standard math notation is clearer than mul_add
#![allow(clippy::branches_sharing_code)] // Code clarity over DRY in branching
#![allow(clippy::inherent_to_string)] // to_string methods are convenient
#![allow(clippy::should_implement_trait)] // from_str naming is intentional
#![allow(clippy::collapsible_if)] // Sometimes nested ifs are clearer
#![allow(clippy::cast_lossless)] // as casts are fine for primitive widening
#![allow(clippy::items_after_statements)] // Common pattern in tests
#![allow(clippy::redundant_clone)] // Clones in tests for clarity are fine
#![allow(clippy::semicolon_if_nothing_returned)] // Style preference
#![allow(clippy::needless_collect)] // Collect for assertions is clear

pub mod animation;
pub mod ansi;
#[cfg(any(feature = "audio", feature = "audio-core"))]
pub mod audio;
pub mod buffer;
pub mod cell;
#[cfg(feature = "host-clipboard")]
pub mod clipboard;
pub mod clock;
pub mod color;
pub mod console;
pub mod error;
pub mod event;
pub mod framework;
pub mod grapheme_pool;
pub mod hast;
pub mod highlight;
#[cfg(feature = "image")]
pub mod image;
pub mod input;
pub mod link;
pub mod link_detect;
#[cfg(feature = "markdown")]
pub mod markdown;
pub mod media_budget;
pub mod plugins;
pub mod post;
pub mod projection;
#[cfg(feature = "qrcode")]
pub mod qrcode;
pub mod renderer;
pub mod report;
pub mod retained;
pub mod slot;
pub mod style;
/// Compositing of cell layers into one frame.
///
/// [`SurfaceStack`] blends a base [`CellLayer`] and further [`Layer`] values in
/// order. The module also holds geometry helpers for scroll views and split panes.
pub mod surface;
#[cfg(all(unix, feature = "termctrl"))]
pub mod termctrl;
pub mod terminal;
pub mod text;
pub mod unicode;
pub mod update_check;
#[cfg(feature = "video")]
pub mod video;

// Re-export core types at crate root
pub use animation::{
    AnimatedProperty, AnimationLoop, AnimationOptions, Easing, JSAnimation, Spring, SpringError,
    SpringState, Timeline, TimelineEngine, TimelineId, TimelineOptions,
};
pub use cell::{Cell, CellContent, GraphemeId};
#[cfg(feature = "host-clipboard")]
pub use clipboard::{
    ClipboardCancelToken, ClipboardClearResult, ClipboardCommandSpec, ClipboardHostClearOutcome,
    ClipboardHostWriteOutcome, ClipboardReadOptions, ClipboardReadResult, ClipboardRepresentation,
    ClipboardSelection, ClipboardService, ClipboardWriteDestination, ClipboardWriteOptions,
    ClipboardWriteResult, CommandHostClipboardBackend, HostClipboardBackend,
    HostClipboardClearResult, HostClipboardOperationOptions, HostClipboardOptions,
    HostClipboardService, HostClipboardWriteResult, SystemHostClipboardBackend,
    TerminalClipboardAdapter, TerminalClipboardOperationResult, TerminalClipboardStatus,
    detect_remote_session, resolve_linux_backend_order, resolve_linux_write_backend_order,
};
pub use clock::{
    AnimationClock, AnimationTick, AnimationTickError, AnimationTickId, AnimationTickOptions,
    Clock, ManualClock, SystemClock,
};
pub use color::{
    ColorInput, ColorIntent, ColorParseError, DEFAULT_BACKGROUND_RGB, DEFAULT_FOREGROUND_RGB,
    IndexedColorRangeError, NormalizedColorValue, RgbTriplet, Rgba, TerminalColors, ThemedColor,
    ThemedColorInput, ansi256_index_to_rgb, hex_to_rgb, hsv_to_rgb, normalize_color_value,
    normalize_indexed_color_index, parse_color, parse_color_input, rgb_to_hex,
};
pub use error::{Error, Result};
pub use event::{LogLevel, emit_event, emit_log, set_event_callback, set_log_callback};
pub use grapheme_pool::GraphemePool;
pub use link::{DEFAULT_LINK_SCHEMES, LinkPolicy, LinkPool};
pub use link_detect::{
    LinkHighlight, LinkRange, detect_link_ranges, detect_links, detect_links_with_policy,
    detect_links_with_syntax_style, normalize_markdown_link_target,
};
pub use style::{ExtendedStyle, Style, TextAttributes, UnderlineStyle};
pub use style::{TextAttributeOptions, create_text_attributes};

// Re-export input types
#[cfg(feature = "image")]
pub use image::{ImageError, ImageFormat, ImageInfo, ImageSource, NativeImage};
pub use input::{
    Event, FocusKeyBinding, FocusStack, InputParser, InputPump, InputSource, KeyCode, KeyEvent,
    KeyEventType, KeyModifiers, LONE_ESC_DELAY, MouseEvent, PasteEvent, ProbeFilter, TaggedEvent,
};
pub use input::{InputRecord, PasteRecord};
pub use input::{
    MouseEncoding, StdinEvent, StdinParser, StdinParserContextPatch, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
};
pub use input::{
    MouseEventType, MouseParser, RawMouseEvent, RawMouseModifiers, RawScrollDirection,
    RawScrollInfo,
};
pub use input::{NON_ALPHANUMERIC_KEYS, TERMINAL_NAMED_SINGLE_STROKE_KEYS};
pub use input::{ParseKeypressOptions, ParsedKey, ParsedKeySource, parse_keypress};
pub use input::{PasteKind, PasteMetadata, decode_paste_bytes, strip_ansi_sequences};

// Re-export ANSI types
pub use ansi::{
    ColorMode, PROGRAM_RESUME_MAX_ARGV, PROGRAM_RESUME_MAX_BYTES, PROGRAM_RESUME_PREFIX,
    PROGRAM_RESUME_REVISION, PROGRAM_RESUME_SUFFIX, ProgramResume, ProgramResumeError,
    program_resume_clear, program_resume_report, validate_program_resume,
};

// Re-export commonly used types
pub use buffer::context::{DrawContext, Position};
pub use buffer::{
    BlockGrid, BorderSides, BorderStyle, BoxCorner, BoxOptions, BoxSideColors, BoxSideStyles,
    BoxSides, BoxStyle, CapturedFrame, CapturedLine, CapturedSpan, CpuShader, DitherMode,
    DitherOptions, DrawTextSelection, HalfBlockShaderRenderer, OptimizedBuffer, PixelBuffer,
    ScreenSelection, ShaderUniforms, ShaderVec2, TitleAlign, TonePrep, WaterRippleShader,
    bayer_threshold, box_corner_char,
};
pub use framework::ReactiveState;
pub use hast::{
    HastElement, HastNode, HastProperties, HastRecord, HastRenderer, HastText, hast_to_styled_text,
};
pub use highlight::{
    HighlightedBuffer, Theme, ThemeRegistry, Token, TokenKind, TokenizerRegistry,
    UniversalTokenizer, is_plain_fence_tag,
};
pub use media_budget::{
    DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES, MediaAllocError, MediaAssetKey, MediaBudgetReject,
    MediaBudgetStats, MediaCacheInsert, MediaEviction, MediaKind, MediaReserveOutcome,
    MediaResidencyCache, ViewportMediaBudget,
};
pub use post::{
    BloomEffect, CellEffect, CellFilter, CloudsEffect, ColorMatrix, ColorMatrixEffect,
    CrtRollingBarEffect, DistortionCellEffect, DistortionEffect, EffectContext, FilteredEffect,
    FlamesEffect, MotionPreference, ParallelEffect, RainbowTextEffect, SequenceEffect,
    TargetChannel, VignetteEffect, color_matrix, color_matrix_uniform,
};
pub use renderer::{
    AllocatorStats, BuildOptions, CloseOutputStatus, DEFAULT_MAX_DAMAGE_RECTS,
    DEFAULT_MAX_FRAME_BYTES, DEFAULT_MAX_SYNC_HOLD, DEFAULT_STDOUT_CLOSE_MAX_WAIT,
    DEFAULT_STDOUT_CLOSE_STALL_TIMEOUT, DamageRect, DirtyRegion, FrameDroppedEvent,
    GpuBackgroundRun, GpuExportOptions, GpuExportScope, GpuFrameExport, GpuFrameFeatures,
    GpuFrameMetadata, GpuSyncFrameState, GpuTextRun, HitRegion, NativeRenderStats, Rect,
    RenderStats, RenderThroughputStats, Renderer, RendererOptions, STDOUT_THREAD_ENV, ScreenMode,
    SplitFooterReplayResetOptions, StdoutThreadState, SynchronizedOutputMode,
    coalesce_damage_rects, coalesce_damage_rects_into, export_buffer_frame,
};
pub use retained::RenderCommand;
pub use retained::RenderableHandle;
pub use retained::{AsciiFontName, AsciiFontOptions, AsciiFontRenderable};
pub use retained::{
    CliRendererExternalOutputEvent, ConsoleMode, KITTY_FILE_DEFAULT_TIMEOUT,
    KITTY_FILE_MAX_PENDING_BYTES, KITTY_FILE_MAX_PENDING_FILES, KITTY_FILE_PROBE_IMAGE_ID,
    KittyFileTransportState, KittyImageEncoding, KittyImageTransport, KittyImageTransportFallback,
    KittyImageTransportStatus, PixelResolution,
};
#[cfg(feature = "terminal-embed")]
pub use retained::{
    DEFAULT_TERMINAL_AUTO_SCROLL_SPEED, TerminalCursor, TerminalDataCallback, TerminalDataSource,
    TerminalError, TerminalOptions, TerminalRenderable, TerminalResizeCallback, TerminalScreen,
    TerminalScreenCallback, TerminalScrollState,
};
pub use retained::{Fragment, FragmentRenderable};
pub use retained::{FrameBufferError, FrameBufferOptions, FrameBufferRenderable};
#[cfg(feature = "image")]
pub use retained::{
    ImageErrorCallback, ImageFit, ImageLoadCallback, ImageProtocol, ImageRenderCacheStats,
    ImageRenderable, ImageRenderableError, ImageRenderableOptions, ImageRenderableSource,
    resolve_image_protocol,
};
pub use retained::{
    TextTableCacheStats, TextTableCellContent, TextTableColumnFitter, TextTableColumnWidthMode,
    TextTableContent, TextTableOptions, TextTableRenderable,
};
#[cfg(feature = "video")]
pub use retained::{VideoCrop, VideoRenderable, VideoRenderableOptions};
pub use surface::{
    BlendMode, CellLayer, Layer, ScissorRect, ScrollView, SplitDirection, SplitLayout, SplitPane,
    SurfaceStack,
};
pub use terminal::{
    Capabilities, CliTerminalLoop, ClipboardTarget, ColorScheme, ColorSupport, CursorState,
    CursorStyle, CursorStyleOptions, DebugOverlayCorner, ImageRenderProtocol, MousePointerStyle,
    Osc52Support, RawModeGuard, Terminal, TerminalCapabilities, TerminalCapabilityState,
    TerminalInfo, TerminalLoop, TerminalLoopConfig, TerminalMultiplexer, ThemeMode,
    enable_raw_mode, is_hangup_restore_error, is_tty, terminal_size,
    width_method_from_upstream_name, width_method_upstream_name,
};
pub use text::node::{TextNode, render_text_node};
pub use text::{
    CaptureHighlightRun, EditBuffer, EditCursorFlags, EditExtmark, EditorView, Extmark, ExtmarkId,
    ExtmarkKind, ExtmarkOptions, ExtmarkSet, ExtmarksController, Highlight, HighlightLayerId,
    LineColumnInfo, LineInfoProvider, LogicalCursor, MeasureResult, SelectionBehavior,
    SelectionOccupancy, StyledText, TextBuffer, TextBufferView, TextChunk, TextChunkLink,
    VisualCursor, WrapIndent, WrapMode, create_extmarks_controller, measure_edit_text,
};
pub use text::{StyledLinkLimits, allocate_styled_text_links};
pub use unicode::{WidthMethod, set_width_method};
#[cfg(all(feature = "video", feature = "audio"))]
pub use video::VideoAudioPacket;
#[cfg(feature = "video")]
pub use video::{
    FfmpegDecoder, VideoBackendConfig, VideoDecoder, VideoError, VideoFrame, VideoMetadata,
};

// Re-export high-level modules
#[cfg(feature = "markdown")]
pub use markdown::{MarkdownRenderer, MarkdownStyle};
#[cfg(feature = "qrcode")]
pub use qrcode::{RenderError, render_qrcode, render_qrcode_fullblock, render_qrcode_quarterblock};

// Re-export retained renderable API
#[expect(
    deprecated,
    reason = "the 0.9.0 compatibility aliases stay re-exported for one release"
)]
pub use retained::{
    BaseRenderable, BoxRenderable, ChildRenderBuffer, ChildRenderRegion, CliRenderer,
    CliRendererConfig, CliRendererOptions, CliRendererStats, ConsoleAction, ConsoleKeyBinding,
    ConsoleOptions, EdgeAutoScrollConfig, EditorKind, ExternalOutputMode, ImePreedit, InputOptions,
    InputRenderable, KittyKeyboardOptions, LifecyclePass, Renderable, RenderableOptions,
    RootRenderable, ScrollAlign, ScrollBoxOptions, ScrollBoxRenderable, ScrollChangeEvent,
    ScrollIntoViewOptions, ScrollbarVisibility, StickyStart, TextRenderable, TextareaOptions,
    TextareaRenderable, create_cli_renderer, create_cli_renderer_sized_to_terminal,
    create_cli_renderer_with_config, create_cli_renderer_with_options,
    create_headless_renderer_with_config, create_headless_renderer_with_options,
    is_input_renderable, is_textarea_renderable,
};
pub use retained::{
    BoxWidgetOptions, CodeOptions, CodeRenderable, DiffOptions, DiffRenderable, OptionLineOptions,
    OptionLineRenderable, PopupOptions, PopupRenderable, ProgressBarOptions, ProgressBarRenderable,
    SelectRenderable, SelectRenderableOptions, SelectorOptions, SelectorRenderable,
    SideRailOptions, SideRailRenderable, SliderOptions, SliderRenderable, SurfaceOptions,
    SurfaceRenderable, TabBarOptions, TabBarRenderable, TabSelectRenderable,
    TabSelectRenderableOptions, TextOptions, TreeViewOptions, TreeViewRenderable,
    create_headless_renderer,
};
pub use retained::{
    ContentChangeCallback, ContentChangeEvent, CursorChangeCallback, CursorChangeEvent,
    EditBufferRenderable, EditorCapture, EditorTraits, SubmitCallback, SubmitEvent,
    TraitsChangeCallback, is_edit_buffer_renderable,
};
#[cfg(feature = "markdown")]
pub use retained::{MarkdownRenderable, MarkdownRenderableOptions};
pub use retained::{RootTextNodeRenderable, TextBufferOptions, TextBufferRenderable};
pub use retained::{TextNodeChild, TextNodeOptions, TextNodeRenderable, TextNodeStyle};

/// Curated everyday imports for direct and retained `cellblit` applications.
pub mod prelude {
    pub use crate::buffer::{BorderStyle, BoxOptions, BoxStyle, OptimizedBuffer, TitleAlign};
    pub use crate::cell::Cell;
    pub use crate::color::Rgba;
    pub use crate::input::{
        Event, FocusStack, InputParser, InputPump, KeyCode, KeyEvent, KeyEventType, KeyModifiers,
        MouseEvent, PasteEvent, TaggedEvent,
    };
    pub use crate::renderer::{HitRegion, Rect, Renderer, RendererOptions, ScreenMode};
    pub use crate::retained::{
        BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, CodeOptions,
        CodeRenderable, DiffOptions, DiffRenderable, InputOptions, InputOutcome, InputRenderable,
        KeyInput, Renderable, RenderableHandle, RenderableOptions, RootRenderable,
        ScrollBoxOptions, ScrollBoxRenderable, TextOptions, TextRenderable, TextareaOptions,
        TextareaRenderable, create_cli_renderer, create_headless_renderer,
    };
    #[cfg(feature = "markdown")]
    pub use crate::retained::{MarkdownRenderable, MarkdownRenderableOptions};
    pub use crate::style::{Style, TextAttributes};
    pub use crate::surface::{BlendMode, CellLayer, ScrollView, SplitPane, SurfaceStack};
    pub use crate::terminal::{
        CliTerminalLoop, TerminalLoop, TerminalLoopConfig, terminal_size, terminal_size_or_default,
    };
}

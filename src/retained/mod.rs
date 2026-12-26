//! Retained renderable API for app-grade terminal UI.
//!
//! Provides `CliRenderer`, `Renderable` trait, `TextRenderable`, `BoxRenderable`,
//! and the renderable tree lifecycle. Built on top of the primitive renderer
//! (cell buffer, diff, ANSI) — does not replace it.
//!
//! # Example
//!

pub mod action_key_binding;
pub mod arrow;
pub mod ascii_font;
pub mod base;
pub mod box_widget;
pub mod code;
pub mod code_chunks;
pub mod code_highlight;
pub mod context;
pub mod diff;
mod diff_wrap;
pub mod edit_buffer_renderable;
pub mod fragment;
pub mod frame_buffer;
#[cfg(feature = "image")]
pub mod image;
pub mod input;
pub mod key_binding;
pub mod key_binding_map;
mod key_input;
mod kitty_direct;
pub(crate) mod kitty_file_transport;
pub mod line_number;
pub mod line_number_renderable;
#[cfg(feature = "markdown")]
pub mod markdown;
#[cfg(feature = "markdown")]
pub mod markdown_block_state;
#[cfg(feature = "markdown")]
mod markdown_conceal_code;
#[cfg(feature = "markdown")]
pub mod markdown_node;
#[cfg(feature = "markdown")]
pub mod markdown_parse_state;
#[cfg(feature = "markdown")]
pub mod markdown_table_options;
pub mod mouse;
pub mod option_line;
pub mod popup;
pub mod progress_bar;
pub mod render_command;
pub mod renderer;
pub mod scroll_bar;
pub mod scroll_box;
pub mod scrollback;
mod scrollback_surface;
pub mod select;
pub mod select_keys;
pub mod selection;
pub mod selector;
pub mod side_rail;
pub mod slider;
pub mod surface;
pub mod tab_bar;
pub mod tab_select;
#[cfg(feature = "terminal-embed")]
pub mod terminal;
pub mod text;
mod text_buffer;
pub mod text_node;
pub mod text_table;
mod time_to_first_draw;
mod tree;
pub mod tree_view;
#[cfg(feature = "video")]
pub mod video;

pub use crate::clock::{Clock, ManualClock, SystemClock};
#[cfg(feature = "markdown")]
pub use crate::markdown::{
    MarkdownInlineContext, MarkdownInlineHook, MarkdownInlineSpan, MarkdownTextLink, TaskMarkers,
};
pub use action_key_binding::{
    ActionKeyBinding, ActionKeyBindingMap, action_key_binding_lookup,
    build_action_key_bindings_map, merge_action_key_bindings,
};
pub use arrow::{ArrowChars, ArrowDirection, ArrowOptions, ArrowRenderable};
pub use ascii_font::{
    AsciiFontDefinition, AsciiFontName, AsciiFontOptions, AsciiFontRenderable,
    AsciiFontSelectionHelper, AsciiFontSize, RenderFontOptions,
};
#[expect(
    deprecated,
    reason = "the BaseRenderable compatibility alias remains exported for 0.9"
)]
pub use base::{
    BaseRenderable, ChildRenderBuffer, ChildRenderRegion, EditorKind, LifecyclePass, ListenerId,
    PositionMode, Renderable, RenderableEvent, RenderableHandle, RenderableListeners,
    RenderableOptions, RenderableState, RootRenderable, SidebandPass,
};
pub use box_widget::{BoxBorderStyle, BoxRenderable, BoxWidgetOptions, InvalidBorderGlyph};
pub use code::{CodeOptions, CodeRenderable};
pub use code_chunks::{highlights_to_text_chunks, highlights_to_text_chunks_with_conceal};
pub use code_highlight::{
    ChunkRenderContext, HighlightContext, HighlightMeta, OnChunksCallback, OnHighlightCallback,
    SimpleHighlight, line_start_offsets, tokens_to_highlights,
};
pub use context::RenderContext;
pub use diff::{
    DiffGutterOptions, DiffOptions, DiffParseError, DiffRenderable, DiffRow, DiffView, Hunk, Patch,
    parse_patch, split_rows, unified_rows,
};
pub use edit_buffer_renderable::{
    ContentChangeCallback, ContentChangeEvent, CursorChangeCallback, CursorChangeEvent,
    EditBufferRenderable, EditorCapture, EditorTraits, SubmitCallback, SubmitEvent,
    TraitsChangeCallback, is_edit_buffer_renderable,
};
pub use fragment::{Fragment, FragmentRenderable};
pub use frame_buffer::{FrameBufferError, FrameBufferOptions, FrameBufferRenderable};
#[cfg(feature = "image")]
pub use image::{
    ImageCrop, ImageErrorCallback, ImageFit, ImageLoadCallback, ImageProtocol,
    ImageRenderCacheStats, ImageRenderable, ImageRenderableError, ImageRenderableOptions,
    ImageRenderableSource, resolve_image_protocol,
};
pub use input::{
    ImePreedit, InputLengthError, InputOptions, InputRenderable, InputValueCallback,
    TextareaOptions, TextareaRenderable, is_input_renderable, is_textarea_renderable,
};
pub use key_binding::{KeyBinding, TextareaAction};
pub use key_binding_map::{
    KeyAliasMap, KeyBindingMap, TextareaKeyAliasMap, build_key_bindings_map, default_key_aliases,
    default_textarea_key_bindings, key_binding_action, key_binding_to_string, matches_key_binding,
    merge_key_aliases, merge_key_bindings,
};
pub use key_input::{InputOutcome, KeyDispatch, KeyInput, KeyInputEvent};
pub use kitty_file_transport::{
    KITTY_FILE_DEFAULT_TIMEOUT, KITTY_FILE_MAX_PENDING_BYTES, KITTY_FILE_MAX_PENDING_FILES,
    KITTY_FILE_PROBE_IMAGE_ID, KittyFileTransportPlatform, kitty_file_transport_eligible,
    kitty_file_transport_platform_supported,
};
pub use line_number::{LineColor, LineColorConfig, LineNumberOptions, LineSign};
pub use line_number_renderable::LineNumberRenderable;
#[cfg(feature = "markdown")]
pub use markdown::{
    MarkdownOptions, MarkdownRenderable, MarkdownRenderableOptions, markdown_stable_boundary,
};
#[cfg(feature = "markdown")]
pub use markdown_block_state::BlockState;
#[cfg(feature = "markdown")]
pub use markdown_node::{
    MarkdownCodeBlockRenderer, MarkdownMath, MarkdownMathRenderer, MarkdownRenderNode,
    MarkdownToken, MarkdownTokenKind, RenderNodeContext, create_markdown_code_block_renderer,
    create_markdown_math_renderer,
};
#[cfg(feature = "markdown")]
pub use markdown_parse_state::{ParseState, ParsedToken, parse_markdown_incremental};
#[cfg(feature = "markdown")]
pub use markdown_table_options::{MarkdownTableOptions, MarkdownTableStyle};
pub use mouse::{
    HitRegistration, MouseDispatch, RenderableMouseEvent, RenderableMouseEventType,
    ScrollDirection, ScrollInfo,
};
pub use option_line::{
    OptionLineChangeCallback, OptionLineKind, OptionLineOptions, OptionLineRenderable,
};
pub use popup::{PopupOptions, PopupRenderable};
pub use progress_bar::{
    ProgressBarColors, ProgressBarOptions, ProgressBarRenderable, ProgressBarRole,
    ProgressBarStyle, ProgressBarThresholds,
};
pub use render_command::{RenderCommand, collect_render_commands, execute_render_commands};
#[expect(
    deprecated,
    reason = "the 0.9.0 fold-in names stay re-exported for one release"
)]
pub use renderer::{
    CliRenderer, CliRendererConfig, CliRendererOptions, CliRendererStats, ConsoleAction,
    ConsoleKeyBinding, ConsoleOptions, ExternalOutputMode, KittyKeyboardOptions,
    create_cli_renderer, create_cli_renderer_sized_to_terminal, create_cli_renderer_with_config,
    create_cli_renderer_with_options, create_headless_renderer,
    create_headless_renderer_with_config, create_headless_renderer_with_options,
};
pub use renderer::{
    ConsoleMode, KittyFileTransportState, KittyImageEncoding, KittyImageTransport,
    KittyImageTransportFallback, KittyImageTransportStatus, PixelResolution, ProjectedTreeReport,
    TreeNodeProjectionMeta, TreeProjectionOptions,
};
pub use scroll_bar::{
    ScrollBarArrowOptions, ScrollBarChangeCallback, ScrollBarOptions, ScrollBarRenderable,
    ScrollBarTrackOptions, ScrollUnit,
};
pub use scroll_box::{
    EdgeAutoScrollConfig, ScrollAlign, ScrollBoxOptions, ScrollBoxRenderable, ScrollChangeEvent,
    ScrollIntoViewOptions, ScrollbarVisibility, StickyStart,
};
pub use scrollback::CliRendererExternalOutputEvent;
pub use scrollback::{
    DEFAULT_CAPTURED_STDOUT_MAX_BYTES, ScrollbackCommit, ScrollbackError, ScrollbackQueue,
    ScrollbackRenderContext, ScrollbackSnapshot, ScrollbackSurface, ScrollbackSurfaceCommitOptions,
    ScrollbackSurfaceError, ScrollbackSurfaceOptions, ScrollbackWriter, StdoutRow,
    advance_tail_column, captured_stdout_commit_bytes, snapshot_row_widths, split_stdout_rows,
    stdout_snapshot_commit, stdout_snapshot_commits, tail_column_after_commit, write_commit,
};
pub use select::{
    SelectChangeCallback, SelectItemCallback, SelectOption, SelectRenderable,
    SelectRenderableEvent, SelectRenderableOptions,
};
pub use select_keys::{
    SelectAction, SelectKeyBinding, TabSelectAction, TabSelectKeyBinding,
    default_select_key_bindings, default_tab_select_key_bindings,
};
pub use selection::{LocalSelectionBounds, Selection};
pub use selector::{SelectorOption, SelectorOptions, SelectorRenderable};
pub use side_rail::{
    SideRailHit, SideRailItem, SideRailOptions, SideRailRenderable, SideRailSelectCallback,
};
pub use slider::{SliderChangeCallback, SliderOptions, SliderOrientation, SliderRenderable};
pub use surface::{
    MAX_DAMAGE_RECTS, PixelSource, SurfaceError, SurfaceOptions, SurfacePlacement,
    SurfaceRenderable,
};
pub use tab_bar::{
    TabBarAction, TabBarActionCallback, TabBarHit, TabBarItem, TabBarOptions, TabBarRenderable,
    TabBarSelectCallback,
};
pub use tab_select::{
    TabSelectChangeCallback, TabSelectItemCallback, TabSelectOption, TabSelectRenderable,
    TabSelectRenderableEvent, TabSelectRenderableOptions,
};
#[cfg(feature = "terminal-embed")]
pub use terminal::{
    DEFAULT_TERMINAL_AUTO_SCROLL_SPEED, TerminalCursor, TerminalDataCallback, TerminalDataSource,
    TerminalError, TerminalOptions, TerminalRenderable, TerminalResizeCallback, TerminalScreen,
    TerminalScreenCallback, TerminalScrollState,
};
pub use text::{TextOptions, TextRenderable};
pub use text_buffer::{TextBufferOptions, TextBufferRenderable};
pub use text_node::{
    RootTextNodeRenderable, TextNodeChild, TextNodeOptions, TextNodeRenderable, TextNodeStyle,
};
pub use text_table::{
    TextTableCacheStats, TextTableCellContent, TextTableColumnFitter, TextTableColumnWidthMode,
    TextTableContent, TextTableOptions, TextTableRenderable,
};
pub use time_to_first_draw::{TimeToFirstDrawOptions, TimeToFirstDrawRenderable};
pub use tree::{DEFAULT_TREE_MAX_DEPTH, visualize_renderable_tree};
pub use tree_view::{
    TreeGuideCharset, TreeNode, TreeViewOptions, TreeViewRenderable, VisibleTreeRow,
};
#[cfg(feature = "video")]
pub use video::{VideoCrop, VideoRenderable, VideoRenderableOptions};

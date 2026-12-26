//! `demo_showcase` — `OpenTUI` demonstration binary
//!
//! A comprehensive showcase of `OpenTUI`'s rendering capabilities, presenting
//! a Developer Workbench with editor, preview, logs, and overlays.
//!
//! # Usage
//!
//! ```bash
//! cargo run --bin demo_showcase
//! cargo run --bin demo_showcase -- --help
//! cargo run --bin demo_showcase -- --fps 30 --no-mouse
//! cargo run --bin demo_showcase -- --headless
//! ```
//!
//! Press Ctrl+Q to quit.

// Required for libc FFI (fcntl for non-blocking stdin).
#![allow(unsafe_code)]

use cellblit as opentui;
use opentui::GraphemePool;
use opentui::buffer::{
    Align, ClipRect, GrayscaleBuffer, OptimizedBuffer, PixelBuffer, ScissorStack,
};
use opentui::event::{LogLevel as OpentuiLogLevel, set_log_callback};
use opentui::input::{Event, KeyCode, KeyModifiers};
use opentui::renderer::{HitGrid, ThreadedRenderer};
use opentui::terminal::{Capabilities, ColorSupport, CursorStyle};
use opentui::terminal::{MouseButton, MouseEventKind, terminal_size};
use opentui::{Cell, CellContent, Renderer, RendererOptions, Rgba, Style};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[path = "demo_showcase/frames.rs"]
mod frames;
#[path = "demo_showcase/review/mod.rs"]
mod review;

/// Most directory levels searched upward for the repository root.
const REVIEW_ROOT_MAX_DEPTH: usize = 64;

/// The repository root that holds `start`: the nearest directory, `start`
/// included, with a `.git` entry (a directory, or the file a linked worktree
/// has), searched at most [`REVIEW_ROOT_MAX_DEPTH`] levels up. `start` must
/// already be canonical. The review source adapter checks the result against
/// Git's own top level before it reads anything.
fn discover_review_root(start: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    start
        .ancestors()
        .take(REVIEW_ROOT_MAX_DEPTH)
        .find(|dir| dir.join(".git").exists())
        .map(std::path::Path::to_path_buf)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no repository root"))
}

fn emit_nonterminal_stderr(arguments: std::fmt::Arguments<'_>) {
    if !io::stderr().is_terminal() {
        eprintln!("{arguments}");
    }
}

// ============================================================================
// CLI Parsing
// ============================================================================

#[path = "demo_showcase/app_logic.rs"]
mod app_logic;
#[path = "demo_showcase/app_types.rs"]
mod app_types;
#[path = "demo_showcase/backend.rs"]
mod backend;
#[path = "demo_showcase/chrome.rs"]
mod chrome;
#[path = "demo_showcase/config.rs"]
mod config;
#[path = "demo_showcase/content.rs"]
pub mod content;
#[path = "demo_showcase/headless.rs"]
mod headless;
#[path = "demo_showcase/input.rs"]
mod input;
#[path = "demo_showcase/interactive.rs"]
mod interactive;
#[path = "demo_showcase/overlay_render.rs"]
mod overlay_render;
#[path = "demo_showcase/overlays.rs"]
mod overlays;
#[path = "demo_showcase/pages_editor.rs"]
mod pages_editor;
#[path = "demo_showcase/pages_sections.rs"]
mod pages_sections;
#[path = "demo_showcase/pages_unicode.rs"]
mod pages_unicode;
#[path = "demo_showcase/primitives.rs"]
mod primitives;
#[path = "demo_showcase/render.rs"]
mod render;
#[path = "demo_showcase/runtime.rs"]
mod runtime;
#[path = "demo_showcase/tour.rs"]
mod tour;

pub use app_types::{Action, App};
pub use backend::{Backend, RenderStatsView, easing, hit_ids};
use chrome::{
    draw_gradient_bar, draw_rect_bg, draw_sidebar, draw_too_small_message, is_tty,
    set_stdin_nonblocking,
};
pub use config::{CapPreset, Config, EffectiveCaps, HELP_TEXT, ParseResult};
use headless::{
    extract_buffer_row, frame_content_signature, headless_draw_frame, run_headless,
    run_headless_check,
};
pub use input::{InputPump, InputSource, ProbeFilter, TaggedEvent};
use interactive::run_interactive;
use overlay_render::{draw_help_overlay, draw_palette_overlay, draw_pass_debug, draw_tour_overlay};
pub use overlays::{
    HelpState, OverlayAnim, PaletteState, TOUR_SCRIPT, TourAction, TourRunner, TourState,
};
use pages_editor::{draw_editor_panel, draw_logs_panel, draw_preview_panel, hsv_to_rgb};
use pages_sections::{
    draw_animations_section, draw_capabilities_section, draw_colors_section, draw_editing_section,
    draw_input_section,
};
use pages_unicode::{draw_drawing_section, draw_unicode_showcase};
pub use primitives::{AnimationClock, LayoutMode, Rect, Styles, Theme, UiTheme, layout};
use render::{
    InspectorData, PreallocatedLinks, draw_frame, draw_pass_background, draw_pass_chrome,
    draw_pass_overlays, draw_pass_panels, draw_pass_toasts,
};
use runtime::drain_log_queue;
pub use tour::{
    AppMode, ExitReason, Focus, Overlay, OverlayManager, PanelLayout, RenderPass, Section, Toast,
    ToastLevel, ToastManager,
};

fn main() -> io::Result<()> {
    runtime::main()
}

#[cfg(test)]
#[path = "demo_showcase/tests.rs"]
mod tests;

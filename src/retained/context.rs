//! Per-pass context for retained renderables.

use crate::color::Rgba;
use crate::terminal::Capabilities;
use crate::unicode::WidthMethod;

/// Renderer state and deferred requests available during a lifecycle pass.
///
/// The renderer creates one context for the whole tree. Renderables can inspect
/// the current frame and record requests, which the renderer applies after the
/// lifecycle walk finishes.
#[derive(Clone, Debug)]
pub struct RenderContext {
    width: u32,
    height: u32,
    terminal_width: u32,
    terminal_height: u32,
    frame_id: u64,
    capabilities: Capabilities,
    width_method: WidthMethod,
    has_selection: bool,
    selection_bg: Option<Rgba>,
    selection_fg: Option<Rgba>,
    render_requested: bool,
    clear_selection_requested: bool,
}

impl RenderContext {
    pub(crate) fn new(
        width: u32,
        height: u32,
        terminal_width: u32,
        terminal_height: u32,
        frame_id: u64,
        capabilities: Capabilities,
        has_selection: bool,
    ) -> Self {
        let width_method = capabilities.width_method;
        Self {
            width,
            height,
            terminal_width,
            terminal_height,
            frame_id,
            capabilities,
            width_method,
            has_selection,
            selection_bg: None,
            selection_fg: None,
            render_requested: false,
            clear_selection_requested: false,
        }
    }

    /// Attach the renderer's default selection colors for this pass (upstream PRs #2196, #2198).
    pub(crate) const fn with_selection_colors(
        mut self,
        bg: Option<Rgba>,
        fg: Option<Rgba>,
    ) -> Self {
        self.selection_bg = bg;
        self.selection_fg = fg;
        self
    }

    /// Width of the render target in cells.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Height of the render target in cells.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Width of the terminal in cells.
    #[must_use]
    pub const fn terminal_width(&self) -> u32 {
        self.terminal_width
    }

    /// Height of the terminal in cells.
    #[must_use]
    pub const fn terminal_height(&self) -> u32 {
        self.terminal_height
    }

    /// Monotonic identifier for this retained render pass.
    #[must_use]
    pub const fn frame_id(&self) -> u64 {
        self.frame_id
    }

    /// Terminal capabilities used for this pass.
    #[must_use]
    pub const fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    /// Width calculation method used for this pass.
    #[must_use]
    pub const fn width_method(&self) -> WidthMethod {
        self.width_method
    }

    /// Whether any renderable had a selection before this pass began.
    #[must_use]
    pub const fn has_selection(&self) -> bool {
        self.has_selection
    }

    /// Renderer default selection background color, if set (upstream PRs #2196, #2198).
    #[must_use]
    pub const fn selection_bg(&self) -> Option<Rgba> {
        self.selection_bg
    }

    /// Renderer default selection foreground color, if set (upstream PRs #2196, #2198).
    #[must_use]
    pub const fn selection_fg(&self) -> Option<Rgba> {
        self.selection_fg
    }

    /// Ask the application to schedule another render.
    pub const fn request_render(&mut self) {
        self.render_requested = true;
    }

    /// Ask the renderer to clear every selection after this pass.
    pub const fn clear_selection(&mut self) {
        self.clear_selection_requested = true;
    }

    pub(crate) const fn render_requested(&self) -> bool {
        self.render_requested
    }

    pub(crate) const fn clear_selection_requested(&self) -> bool {
        self.clear_selection_requested
    }
}

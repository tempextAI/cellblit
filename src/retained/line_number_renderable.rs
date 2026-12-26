//! `LineNumberRenderable` — a line number gutter beside a text node.
//!
//! Port of the `LineNumberRenderable` class of upstream
//! `src/renderables/LineNumberRenderable.ts` of `anomalyco/opentui` (class
//! at :365-735). The node owns one target that reports its line layout
//! through [`LineInfoProvider`] and places that target to the right of a
//! gutter as wide as the target's line count needs.
//!
//! # Placement
//!
//! [`Renderable::render`] takes `&self`, so the target is placed only in the
//! `&mut` methods: when the target or the flag changes, when the node moves,
//! and in every lifecycle pass. The gutter width comes from the target's
//! visual line count. The target's box starts that many cells right of the
//! node's left edge, at the node's top, and is that many cells narrower than
//! the node. A node with no width or height of its own leaves the target
//! without one too, so both reach the frame edge together. Drawing reads the
//! width the last placement stored and never counts it again, so the gutter
//! and the target cannot disagree within a frame.
//!
//! The target is not a child, and the retained renderer walks only the
//! children, so the node forwards each lifecycle pass to the target itself.
//! A target's own pass can change its line count, as a diff that lays its
//! rows out again does, so the node places the target before and after it.
//!
//! # Draw order
//!
//! The node paints the line content colors right of the gutter first, then
//! the gutter rows, both from the target's top visual row, and draws the
//! target last, over the colors, as upstream draws its children after
//! `renderSelf`. A target that fills its own background covers the colors:
//! a [`CodeRenderable`](crate::retained::CodeRenderable) paints its theme
//! background by default, where the upstream default is transparent, so give
//! it a transparent background to show them.
//!
//! Written differences from upstream:
//!
//! - Upstream declares `showLineNumbers` in its options, but its
//!   constructor never reads it; here the option is honoured.
//! - The flag survives [`set_target`](LineNumberRenderable::set_target);
//!   upstream builds a fresh, visible gutter for each new target.
//! - Upstream `add` adopts the first child that reports line info, and
//!   `remove` throws for the gutter and the target. Here the target is a
//!   typed field taken by value, so it can leave only through
//!   [`clear_target`](LineNumberRenderable::clear_target) or
//!   [`set_target`](LineNumberRenderable::set_target).
//! - Upstream listens for the target's `line-info-change` event; here the
//!   lifecycle pass places the target again.

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::{
    LifecyclePass, Renderable, RenderableOptions, RenderableState, options_to_state,
    reach_to_frame_edge,
};
use crate::retained::context::RenderContext;
use crate::retained::line_number::{LineNumberGutter, LineNumberOptions};
use crate::text::LineInfoProvider;

#[path = "line_number_accessors.rs"]
mod accessors;

/// A text node with a line number gutter on its left (upstream
/// `LineNumberRenderable`).
#[derive(Debug)]
pub struct LineNumberRenderable<T: Renderable + LineInfoProvider> {
    /// Tree state: position, size, visibility, children, dirty flag.
    pub state: RenderableState,
    gutter: LineNumberGutter,
    target: Option<T>,
    show_line_numbers: bool,
    /// The gutter width of the last placement, in cells. Drawing reads this
    /// and never counts the width again.
    placed_gutter_width: u32,
}

impl<T: Renderable + LineInfoProvider> LineNumberRenderable<T> {
    /// Build a node with no target. It shows no numbers until it has one.
    #[must_use]
    pub fn new(id: impl Into<String>, options: LineNumberOptions) -> Self {
        let mut state = options_to_state(RenderableOptions::default());
        state.id = id.into();
        Self {
            state,
            gutter: LineNumberGutter::new(&options),
            target: None,
            show_line_numbers: options.show_line_numbers,
            placed_gutter_width: 0,
        }
    }

    /// Build a node around `target` and place the target beside the gutter.
    #[must_use]
    pub fn with_target(id: impl Into<String>, target: T, options: LineNumberOptions) -> Self {
        let mut node = Self::new(id, options);
        node.target = Some(target);
        node.place_target();
        node
    }

    /// Put `target` beside the gutter and return the old target, if any.
    pub fn set_target(&mut self, target: T) -> Option<T> {
        let old = self.target.replace(target);
        self.place_target();
        self.mark_dirty();
        old
    }

    /// Take the target out of the node (upstream `clearTarget`, :528).
    pub fn clear_target(&mut self) -> Option<T> {
        let old = self.target.take();
        self.place_target();
        self.mark_dirty();
        old
    }

    /// The target, if the node has one.
    #[must_use]
    pub fn target(&self) -> Option<&T> {
        self.target.as_ref()
    }

    /// The target, for changes. A change that alters the line count moves
    /// the target at the next lifecycle pass.
    pub fn target_mut(&mut self) -> Option<&mut T> {
        self.target.as_mut()
    }

    /// Whether the gutter shows. False without a target, as upstream
    /// (:571-575).
    #[must_use]
    pub fn show_line_numbers(&self) -> bool {
        self.show_line_numbers && self.target.is_some()
    }

    /// Show or hide the gutter and place the target again.
    pub fn set_show_line_numbers(&mut self, show: bool) {
        self.show_line_numbers = show;
        self.place_target();
        self.mark_dirty();
    }

    /// Color of the line numbers.
    #[must_use]
    pub fn fg(&self) -> Rgba {
        self.gutter.fg()
    }

    /// Set the color of the line numbers.
    pub fn set_fg(&mut self, fg: Rgba) {
        self.gutter.set_fg(fg);
        self.mark_dirty();
    }

    /// Background of the gutter.
    #[must_use]
    pub fn bg(&self) -> Rgba {
        self.gutter.bg()
    }

    /// Set the background of the gutter.
    pub fn set_bg(&mut self, bg: Rgba) {
        self.gutter.set_bg(bg);
        self.mark_dirty();
    }

    /// Count the gutter width and write the target's box beside it.
    ///
    /// The width is zero when the gutter is hidden or there is no target.
    /// The node is marked dirty when the width changes, because the target
    /// then draws in a different place.
    pub(super) fn place_target(&mut self) {
        let show = self.show_line_numbers();
        let Some(target) = self.target.as_mut() else {
            self.placed_gutter_width = 0;
            return;
        };
        let gutter_width = if show {
            self.gutter.width(target.virtual_line_count())
        } else {
            0
        };
        let left = self.state.left.saturating_add_unsigned(gutter_width);
        let top = self.state.top;
        let width = self.state.width.map(|w| w.saturating_sub(gutter_width));
        let height = self.state.height;
        let target_state = target.state_mut();
        target_state.left = left;
        target_state.top = top;
        target_state.width = width;
        target_state.height = height;
        if gutter_width != self.placed_gutter_width {
            self.placed_gutter_width = gutter_width;
            self.mark_dirty();
        }
    }
}

impl<T: Renderable + LineInfoProvider> Renderable for LineNumberRenderable<T> {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    /// Whether the target owns a selection.
    fn has_selection(&self) -> bool {
        self.target.as_ref().is_some_and(Renderable::has_selection)
    }

    /// Clear the target's selection.
    fn clear_selection(&mut self) {
        if let Some(target) = self.target.as_mut() {
            target.clear_selection();
        }
    }

    /// Whether the target takes part in renderer-level selection.
    fn selectable(&self) -> bool {
        self.target.as_ref().is_some_and(Renderable::selectable)
    }

    /// Whether a cell of the node may start a selection in the target; a
    /// gutter cell never does.
    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        // `local_x` is relative to the node's box; the target's box starts
        // `placed_gutter_width` cells further right.
        let gutter = i32::try_from(self.placed_gutter_width).unwrap_or(i32::MAX);
        if local_x < gutter {
            return false;
        }
        self.target
            .as_ref()
            .is_some_and(|target| target.should_start_selection(local_x - gutter, local_y))
    }

    /// Hand the selection to the target and report whether it selected text.
    fn on_selection_changed(
        &mut self,
        selection: Option<&crate::retained::selection::LocalSelectionBounds>,
    ) -> bool {
        let Some(target) = self.target.as_mut() else {
            return false;
        };
        let Some(selection) = selection else {
            return target.on_selection_changed(None);
        };
        // The bounds are relative to the node's box; shift them into the
        // target's box, which starts `placed_gutter_width` cells further right.
        let gutter = i32::try_from(self.placed_gutter_width).unwrap_or(i32::MAX);
        let mut shifted = *selection;
        shifted.anchor_x = shifted.anchor_x.saturating_sub(gutter);
        shifted.focus_x = shifted.focus_x.saturating_sub(gutter);
        target.on_selection_changed(Some(&shifted))
    }

    /// The text the target has selected.
    fn selection_text(&self) -> Option<String> {
        self.target.as_ref().and_then(Renderable::selection_text)
    }

    /// Hand the caller-defined mouse handling to the target. The event is in
    /// frame cells, so it goes on unchanged.
    fn on_mouse_event(
        &mut self,
        event: &mut crate::retained::mouse::RenderableMouseEvent,
        ctx: &mut RenderContext,
    ) {
        if let Some(target) = self.target.as_mut() {
            target.on_mouse_event(event, ctx);
        }
    }

    /// Hand the built-in mouse handling, such as wheel scrolling, to the
    /// target. The event is in frame cells, so it goes on unchanged.
    fn on_mouse_default(
        &mut self,
        event: &mut crate::retained::mouse::RenderableMouseEvent,
        ctx: &mut RenderContext,
    ) {
        if let Some(target) = self.target.as_mut() {
            target.on_mouse_default(event, ctx);
        }
    }

    /// The target's editor kind.
    fn editor_kind(&self) -> Option<crate::retained::base::EditorKind> {
        self.target.as_ref().and_then(Renderable::editor_kind)
    }

    /// Let the target append its terminal output around the frame.
    fn emit_sideband(
        &mut self,
        pass: crate::retained::base::SidebandPass<'_>,
        out: &mut crate::renderer::FrameSideband,
    ) {
        if let Some(target) = self.target.as_mut() {
            target.emit_sideband(pass, out);
        }
    }

    /// The bytes that clear what the target has on screen.
    fn teardown_sideband(&self) -> Option<crate::renderer::FrameSideband> {
        self.target.as_ref().and_then(Renderable::teardown_sideband)
    }

    /// Whether the node or its target is dirty.
    fn is_dirty(&self) -> bool {
        self.state.is_dirty() || self.target.as_ref().is_some_and(Renderable::is_dirty)
    }

    /// Whether the node, its target or any child is dirty.
    fn is_subtree_dirty(&self) -> bool {
        self.is_dirty()
            || self
                .target
                .as_ref()
                .is_some_and(Renderable::is_subtree_dirty)
            || self
                .state
                .children
                .iter()
                .any(|child| child.is_subtree_dirty())
    }

    // The renderer cannot discover this separately painted target via children.
    fn is_secure_redacted(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| super::render_command::tree_has_secure_redacted(target))
    }

    /// Clean the node and its target.
    fn mark_clean(&mut self) {
        self.state.mark_clean();
        if let Some(target) = self.target.as_mut() {
            target.mark_clean();
        }
    }

    /// Place the target, forward the pass to it, and place it again,
    /// because the target's own pass may change its line count.
    fn on_lifecycle_pass(&mut self, pass: LifecyclePass) {
        self.place_target();
        if let Some(target) = self.target.as_mut() {
            target.on_lifecycle_pass(pass);
        }
        self.place_target();
    }

    /// As [`Renderable::on_lifecycle_pass`], with the renderer context
    /// handed on to the target.
    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        self.place_target();
        if let Some(target) = self.target.as_mut() {
            target.on_lifecycle_pass_with_context(pass, ctx);
        }
        self.place_target();
    }

    fn on_width_method_changed(&mut self, method: crate::unicode::WidthMethod) {
        if let Some(target) = self.target.as_mut() {
            target.on_width_method_changed(method);
            self.place_target();
            self.mark_dirty();
        }
    }

    /// Move the node, as the default does, and the target with it.
    fn set_position(&mut self, left: i32, top: i32) {
        if self.state.left != left || self.state.top != top {
            self.state.left = left;
            self.state.top = top;
            self.mark_dirty();
        }
        self.place_target();
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        let width = self
            .state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(buffer.width(), self.state.left));
        let height = self
            .state
            .height
            .unwrap_or_else(|| reach_to_frame_edge(buffer.height(), self.state.top));
        if width == 0 || height == 0 {
            return;
        }
        let Some(target) = self.target.as_ref() else {
            return;
        };
        let gutter_width = self.placed_gutter_width.min(width);
        let first_row = target.scroll_y();
        crate::retained::base::draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            width,
            height,
            |buffer, x, y| {
                // Upstream renderSelf (:540-565) tints from the gutter's right edge, or from
                // the left edge when the gutter is hidden, to the node's right edge.
                let tint_x = x.saturating_add(gutter_width);
                let tint_width = width - gutter_width;
                self.gutter
                    .draw_content_tint(buffer, tint_x, y, tint_width, height, target, first_row);
                if gutter_width > 0 {
                    self.gutter
                        .draw_rows(buffer, x, y, gutter_width, height, target, first_row);
                }
            },
        );
        // The target draws from the box `place_target` wrote into its state, and handles a
        // negative origin itself, so it is not drawn through `draw_at_signed_origin`.
        target.render(buffer, delta_time);
    }
}

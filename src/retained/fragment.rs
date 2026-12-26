//! Boxless sibling container ([`FragmentRenderable`] / [`Fragment`]),
//! porting `anomalyco/opentui` PR `#2201` (`4cd002ef`).
//!
//! A fragment groups children without adding a box or geometry of its own:
//! its children paint, register hits, and resolve inside scroll boxes as
//! children of the fragment's parent, while tree operations (`add`,
//! `insert_before`, `detach_handle`, `remove`, moving between parents) move
//! the entire run together. Fragments may be nested arbitrarily.

use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state, render_children,
};
use crate::retained::mouse::HitRegistration;

/// A container of siblings with no box, geometry, clip, or opacity of its own
/// (`anomalyco/opentui` PR `#2201`).
///
/// The parent holds the fragment as one child, so detaching or moving the
/// fragment moves all of its children together. Fragments nest, and children
/// added while a fragment is detached appear when it is attached.
///
/// Because a fragment has no box, [`hit_rect`](Renderable::hit_rect) is
/// always `None`, [`paint_bounds`](Renderable::paint_bounds) is empty,
/// [`visible`](Renderable::visible) is always `true`, and box/visibility/opacity
/// setters (`set_visible`, `set_position`, `set_width`, `set_height`,
/// `set_z_index`, `set_opacity`) are no-ops. `ScrollBoxRenderable::scroll_*_into_view`
/// ignores a fragment itself while still resolving descendants inside it.
#[derive(Debug)]
pub struct FragmentRenderable {
    /// Shared renderable tree state (holds ID, handle, parent link, and children).
    pub state: RenderableState,
}

/// Short alias matching upstream Rust `opentui::widget::Fragment` (`#2201`).
pub type Fragment = FragmentRenderable;

impl FragmentRenderable {
    /// Create an empty fragment with an explicit `id`.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            state: options_to_state(RenderableOptions {
                id: Some(id.into()),
                ..RenderableOptions::default()
            }),
        }
    }

    /// Create an empty fragment with an auto-generated `renderable-<handle>` ID.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            state: RenderableState::default(),
        }
    }

    /// Append a child to this fragment and return `self` for fluent construction.
    #[must_use]
    pub fn with_child(mut self, child: Box<dyn Renderable>) -> Self {
        self.add(child);
        self
    }

    /// Append multiple children in order and return `self`.
    #[must_use]
    pub fn with_children(
        mut self,
        children: impl IntoIterator<Item = Box<dyn Renderable>>,
    ) -> Self {
        for child in children {
            self.add(child);
        }
        self
    }
}

impl Default for FragmentRenderable {
    fn default() -> Self {
        Self::empty()
    }
}

impl Renderable for FragmentRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn is_fragment(&self) -> bool {
        true
    }

    fn visible(&self) -> bool {
        true
    }

    fn set_visible(&mut self, _visible: bool) {}

    fn set_position(&mut self, _left: i32, _top: i32) {}

    fn set_width(&mut self, _width: Option<u32>) {}

    fn set_height(&mut self, _height: Option<u32>) {}

    fn set_z_index(&mut self, _z_index: i32) {}

    fn set_opacity(&mut self, _opacity: f32) {}

    fn hit_rect(&self, _frame_width: u32, _frame_height: u32) -> Option<Rect> {
        None
    }

    fn paint_bounds(&self, _frame_width: u32, _frame_height: u32) -> Option<Rect> {
        Some(Rect::new(0, 0, 0, 0))
    }

    fn scissor_rect(&self) -> Option<ClipRect> {
        None
    }

    fn render_command_opacity(&self) -> f32 {
        1.0
    }

    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}

    fn render_recursive(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        render_children(&self.state.children, buffer, delta_time);
    }

    fn register_hits(
        &self,
        registration: &mut HitRegistration<'_>,
        frame_width: u32,
        frame_height: u32,
    ) {
        registration.register_children(&self.state.children, frame_width, frame_height);
    }
}

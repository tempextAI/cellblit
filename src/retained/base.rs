//! Core renderable trait and shared state.

#[path = "base_setters.rs"]
mod setters;
#[path = "base_tree.rs"]
mod tree;

mod buffered;
mod renderable;
mod state;
mod support;

pub(in crate::retained) use buffered::BufferedLayerCache;
pub use buffered::{ChildRenderBuffer, ChildRenderRegion};
pub use renderable::Renderable;
pub(crate) use state::SidebandBudget;
pub use state::{
    EditorKind, LifecyclePass, ListenerId, PositionMode, RenderHook, RenderableEvent,
    RenderableHandle, RenderableListeners, RenderableOptions, RenderableState, SidebandPass,
};
#[expect(
    deprecated,
    reason = "the BaseRenderable compatibility alias remains exported for 0.9"
)]
pub use support::{BaseRenderable, RootRenderable};
pub(in crate::retained) use support::{
    default_id, draw_at_signed_origin, for_each_in_z_order, options_to_state,
    options_to_state_with_default_id, reach_to_frame_edge, rect_from_box, render_children,
    subtree_intersects_viewport,
};

#[cfg(test)]
mod tests;

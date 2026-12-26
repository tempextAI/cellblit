//! Named plugin slots for renderer-first composition.
//!
//! Port of the upstream OpenTUI core plugin-slot system
//! (`packages/core/src/plugins`). A [`SlotRegistry`] holds plugins that
//! contribute content to named slots ("header", "sidebar", ...). The
//! registry keeps iteration deterministic (explicit order, then registration
//! order, then plugin id), caches built content until it is invalidated, and
//! captures plugin failures as typed [`PluginErrorEvent`] and [`PluginError`]
//! records instead of panicking. Hosts can subscribe to registry changes,
//! batch them, and listen for failures.
//!
//! The module is framework-free: it owns no widget tree, event loop, or
//! global state. Content is any type the host chooses — text lines, a panel
//! struct, or retained renderables — and the host decides how resolved
//! entries are drawn into an `OptimizedBuffer`.
//!
//! Upstream also exports a renderer-keyed registry factory
//! (`createSlotRegistry`, `createCoreSlotRegistry`) and a managed slot node
//! (`SlotRenderable`, `CoreManagedSlot`, `CoreSlotFailurePlaceholder`). Both
//! own global or retained-tree state, so this module leaves them to the host
//! or the TypeScript compatibility layer. A host that builds failure
//! placeholders reports their failures with [`PluginErrorPhase::ErrorPlaceholder`].
//!
//! See `examples/67_plugin_slots.rs` for the ported upstream demo.

mod registry;
mod slot;

pub use registry::SlotRegistry;
pub use slot::{
    ErrorPhase, Plugin, PluginError, PluginErrorEvent, PluginErrorPhase, PluginErrorReport,
    PluginErrorSource, RegisterError, ResolvedSlotRenderer, SlotEntry, SlotListenerId, SlotMode,
    SlotRegistryOptions, SlotRenderer,
};

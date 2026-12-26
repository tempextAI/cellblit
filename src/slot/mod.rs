//! Hierarchical dot-path plugin slot tree (`anomalyco/opentui` `#2204` / `#2205`).
//!
//! A host mounts named dot paths (`prompt.footer`, `prompt.footer.status`); a
//! path contains every path it prefixes at a `.` boundary. Owners (plugins)
//! claim placements relative to a target path, and the pure [`resolve`]
//! function turns the mounted paths and ordered claims into placed, suppressed,
//! and degraded entries.
//!
//! The module is framework-free: a mounted [`Slot`] manages claim lifecycles
//! and exposes the ordered composition sequence ([`SlotPart::Mount`] and
//! [`SlotPart::Content`]) without prescribing a widget framework or event loop.

mod resolve;
mod tree;

pub use resolve::{
    ClaimId, Kind, MountError, Placed, Placement, Resolution, contains, resolve, validate_path,
};
pub use tree::{Mount, Owner, Slot, SlotPart, Tree, WeakSlot};

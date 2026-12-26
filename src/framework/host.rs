//! Framework-neutral retained document host.

mod implementation;
pub mod incremental;
mod types;
mod validation;

pub use incremental::{
    HostEvent, HostEventKind, HostEventModifiers, HostMouseButton, HostPatch, HostScrollDirection,
    IncrementalCommit, IncrementalHost, IncrementalHostError, IncrementalHostLimits,
    IncrementalNodeSpec, NodeId,
};
pub use types::*;

#[cfg(test)]
mod tests;

//! Incremental V2 framework host.
//!
//! Provides keyed patch application, an expanded finite retained node catalogue,
//! render-command execution with opacity and buffered subtrees, and hit-test
//! event routing.

mod compile;
mod runtime;
mod types;
mod validation;

pub use runtime::IncrementalHost;
pub use types::{
    HostEvent, HostEventKind, HostEventModifiers, HostMouseButton, HostPatch, HostScrollDirection,
    IncrementalCommit, IncrementalHostError, IncrementalHostLimits, IncrementalNodeSpec, NodeId,
};

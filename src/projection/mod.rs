//! Personal OS L2 renderer projection contract.
//!
//! Keeps `cellblit` strictly read-only at L2: validates strict
//! [`SemanticNodeId`]s, revision-bound [`TargetBinding`]s, mandatory four-zone
//! roots (`zone:header.status`, `zone:nav.tree`, `zone:stage.viewport`,
//! `zone:footer.console`), deterministic `M0`–`M3` media capability fallbacks,
//! non-obscurable top-z steering indicators, immediate human preemption with
//! CFR custody events, and pure-Rust BLAKE3-256 digests.

#![forbid(unsafe_code)]

mod blake3;
mod contract;
mod dispatch;
mod identity;
mod media_tier;
mod steering;

pub use blake3::{blake3_hash, blake3_hex};
pub use contract::{AppDescribe, AppObservation, ProjectedNode, ProjectionFrame};
pub use dispatch::{
    ActRejectionCode, ActionIntent, AppControlReceipt, IntentOrigin, ProjectionDispatcher,
    StateDiffEntry,
};
pub use identity::{
    ActionDescriptor, ActionId, CONTROL_DENIED_EXIT_CODE, DisplayMode, MANDATORY_ZONE_ROOTS,
    PendingHilCard, ProjectionError, SemanticNodeId, SideEffectClass, TargetBinding,
    ZONE_FOOTER_CONSOLE, ZONE_HEADER_STATUS, ZONE_NAV_TREE, ZONE_STAGE_VIEWPORT,
    sanitize_untrusted_terminal_text,
};
pub use media_tier::{MediaClass, MediaFallbackDescriptor, MediaTier, RenderedMediaProjection};
pub use steering::{
    AttachRole, CfrCustodyEvent, PreemptionTrigger, SteeringCustody, SteeringGate,
    SteeringIndicator, SteeringPlacementStatus,
};

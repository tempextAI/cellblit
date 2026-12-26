//! Strict semantic identity, mandatory Personal OS four-zone roots, target
//! revision bindings, and untrusted terminal payload sanitization.

#![forbid(unsafe_code)]

use std::fmt;

/// Mandatory zone root ID for the status header.
pub const ZONE_HEADER_STATUS: &str = "zone:header.status";
/// Mandatory zone root ID for the navigation tree.
pub const ZONE_NAV_TREE: &str = "zone:nav.tree";
/// Mandatory zone root ID for the active stage viewport.
pub const ZONE_STAGE_VIEWPORT: &str = "zone:stage.viewport";
/// Mandatory zone root ID for the footer console and `PENDING_HIL` queue.
pub const ZONE_FOOTER_CONSOLE: &str = "zone:footer.console";

/// All four mandatory Personal OS zone root identifiers.
pub const MANDATORY_ZONE_ROOTS: [&str; 4] = [
    ZONE_HEADER_STATUS,
    ZONE_NAV_TREE,
    ZONE_STAGE_VIEWPORT,
    ZONE_FOOTER_CONSOLE,
];

/// Fail-closed exit code for stale, watch-only, revoked, or preempted
/// programmatic control intents.
pub const CONTROL_DENIED_EXIT_CODE: i32 = 3;

/// Validation error returned when building a strict Personal OS projection.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectionError {
    /// A semantic node identifier was empty or whitespace-only.
    EmptySemanticNodeId,
    /// A semantic node identifier contained control characters.
    InvalidSemanticNodeId(String),
    /// An action identifier was empty, whitespace-only, or contained controls.
    EmptyActionId,
    /// Two nodes in the same projection frame shared one `SemanticNodeId`.
    DuplicateSemanticNodeId(String),
    /// One of the four mandatory `zone:*` roots was omitted.
    MissingZoneRoot(&'static str),
    /// A node referenced an `action_id` not declared in `AppDescribe`.
    UndeclaredActionId(String),
    /// A `PENDING_HIL` item was placed outside `zone:footer.console`.
    HilCardOutsideFooter(String),
    /// Steering indicator or custody metadata was missing or out of bounds.
    InvalidSteeringMetadata(String),
    /// A query string did not follow deterministic `=expr` syntax.
    InvalidQueryExpr(String),
}

impl fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySemanticNodeId => f.write_str("SemanticNodeId must not be empty"),
            Self::InvalidSemanticNodeId(id) => {
                write!(
                    f,
                    "SemanticNodeId contains forbidden control characters: {id:?}"
                )
            }
            Self::EmptyActionId => f.write_str("ActionId must not be empty"),
            Self::DuplicateSemanticNodeId(id) => {
                write!(f, "duplicate SemanticNodeId in projection frame: {id}")
            }
            Self::MissingZoneRoot(zone) => {
                write!(f, "missing mandatory Personal OS zone root: {zone}")
            }
            Self::UndeclaredActionId(id) => {
                write!(f, "node binds undeclared action_id: {id}")
            }
            Self::HilCardOutsideFooter(id) => {
                write!(
                    f,
                    "PENDING_HIL node {id} must reside in {ZONE_FOOTER_CONSOLE}"
                )
            }
            Self::InvalidSteeringMetadata(msg) => {
                write!(f, "invalid steering metadata: {msg}")
            }
            Self::InvalidQueryExpr(expr) => {
                write!(f, "invalid deterministic =expr query: {expr}")
            }
        }
    }
}

impl std::error::Error for ProjectionError {}

/// Strict, non-empty, control-free semantic target identifier.
///
/// Missing or duplicate identifiers are rejected rather than rewritten with
/// synthesized suffixes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SemanticNodeId(String);

impl SemanticNodeId {
    /// Validate and construct a `SemanticNodeId`.
    pub fn new(id: impl Into<String>) -> Result<Self, ProjectionError> {
        let raw = id.into();
        if raw.trim().is_empty() {
            return Err(ProjectionError::EmptySemanticNodeId);
        }
        if raw.chars().any(char::is_control) {
            return Err(ProjectionError::InvalidSemanticNodeId(raw));
        }
        Ok(Self(raw))
    }

    /// Borrow the underlying identifier string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SemanticNodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Strict, non-empty declared application action identifier.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActionId(String);

impl ActionId {
    /// Validate and construct an `ActionId`.
    pub fn new(id: impl Into<String>) -> Result<Self, ProjectionError> {
        let raw = id.into();
        if raw.trim().is_empty() || raw.chars().any(char::is_control) {
            return Err(ProjectionError::EmptyActionId);
        }
        Ok(Self(raw))
    }

    /// Borrow the underlying action identifier string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Side-effect classification required on every `app.describe` action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SideEffectClass {
    /// Pure observation or query; mutates no state.
    ReadOnly,
    /// Mutates ephemeral UI state (focus, scroll, filter, layout split).
    StateLocal,
    /// Mutates repository, document, or memory partition data.
    WorkspaceWrite,
    /// Network egress, message send, publish, or external mutation (`PENDING_HIL`).
    ExternalEffect,
    /// Package install, daemon restart, host setting change, or VM boundary crossing.
    PrivilegedHost,
}

impl SideEffectClass {
    /// Canonical wire string for side-effect classification.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::StateLocal => "state_local",
            Self::WorkspaceWrite => "workspace_write",
            Self::ExternalEffect => "external_effect",
            Self::PrivilegedHost => "privileged_host",
        }
    }
}

/// One declared action in the `app.describe` catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionDescriptor {
    /// Stable action identifier.
    pub action_id: ActionId,
    /// Required side-effect classification.
    pub side_effect: SideEffectClass,
    /// Plain-English description of what this action does.
    pub description: String,
    /// Whether callers must supply a target semantic node.
    pub requires_target: bool,
}

impl ActionDescriptor {
    /// Construct an action descriptor.
    #[must_use]
    pub fn new(
        action_id: ActionId,
        side_effect: SideEffectClass,
        description: impl Into<String>,
        requires_target: bool,
    ) -> Self {
        Self {
            action_id,
            side_effect,
            description: sanitize_untrusted_terminal_text(&description.into()),
            requires_target,
        }
    }
}

/// Revision-bound association between durable workspace/dock identity and live
/// terminal pane, host-qualified job, view, layout, and frame revisions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TargetBinding {
    /// Durable workspace identifier (owned by Zero / application).
    pub workspace_id: String,
    /// Durable dock anchor identifier (persists across pane reconnects).
    pub dock_anchor: String,
    /// Live GenTerm pane identifier (rebound on restore/reconnect).
    pub pane_id: String,
    /// Host-qualified job identifier (for example `node-a:job-42`).
    pub host_job_id: String,
    /// Connection-specific view identifier.
    pub view_id: String,
    /// Monotonic application state revision.
    pub state_rev: u64,
    /// Monotonic Layout revision.
    pub layout_rev: u64,
    /// Monotonic presented frame revision.
    pub frame_rev: u64,
}

impl TargetBinding {
    /// Whether two bindings refer to the same live target coordinates and
    /// layout/frame placement (ignoring `state_rev`, which is checked separately
    /// for `STALE_STATE_REV`).
    #[must_use]
    pub fn matches_live_target(&self, other: &Self) -> bool {
        self.workspace_id == other.workspace_id
            && self.dock_anchor == other.dock_anchor
            && self.pane_id == other.pane_id
            && self.host_job_id == other.host_job_id
            && self.view_id == other.view_id
            && self.layout_rev == other.layout_rev
            && self.frame_rev == other.frame_rev
    }
}

/// Calm default vs on-demand Inspector Mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DisplayMode {
    /// Calm default: hides internal leases, trust scores, and raw addresses.
    #[default]
    CalmDefault,
    /// Inspector Mode: reveals mesh peer, `τ_LCB`, `(D_X, U_X)`, leases, and addresses.
    Inspector,
}

impl DisplayMode {
    /// Canonical wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CalmDefault => "calm_default",
            Self::Inspector => "inspector",
        }
    }
}

/// Single-gesture pending human-in-the-loop approval card displayed inside
/// `zone:footer.console`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingHilCard {
    id: String,
    summary: String,
    approve_action: ActionId,
    reject_action: ActionId,
}

impl PendingHilCard {
    /// Create a validated `PENDING_HIL` card.
    pub fn new(
        id: impl Into<String>,
        summary: impl Into<String>,
        approve_action: ActionId,
        reject_action: ActionId,
    ) -> Result<Self, ProjectionError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(ProjectionError::EmptySemanticNodeId);
        }
        Ok(Self {
            id: sanitize_untrusted_terminal_text(&id),
            summary: sanitize_untrusted_terminal_text(&summary.into()),
            approve_action,
            reject_action,
        })
    }

    /// Card identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Sanitized human-readable summary.
    #[must_use]
    pub fn summary(&self) -> &str {
        &self.summary
    }

    /// Bound approval action identifier.
    #[must_use]
    pub const fn approve_action(&self) -> &ActionId {
        &self.approve_action
    }

    /// Bound rejection action identifier.
    #[must_use]
    pub const fn reject_action(&self) -> &ActionId {
        &self.reject_action
    }
}

/// Strip raw ANSI/VT control sequences from untrusted terminal text.
///
/// Removes ESC CSI/OSC/DCS/APC/PM/SOS sequences, 8-bit C1 CSI (`U+009B`), and
/// C0/C1 control characters before untrusted payloads enter host cells, plain
/// `M3` descriptions, or semantic labels.
#[must_use]
pub fn sanitize_untrusted_terminal_text(input: &str) -> String {
    let stripped = crate::input::strip_ansi_sequences(input);
    let mut out = String::with_capacity(stripped.len());
    let mut chars = stripped.chars().peekable();
    while let Some(ch) = chars.next() {
        // Strip residual 8-bit C1 CSI sequences (`U+009B ... <final 0x40..=0x7E>`).
        if ch == '\u{009b}' {
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }
        // Strip residual 8-bit C1 string sequences (DCS/OSC/SOS/PM/APC -> ST `U+009C` or BEL).
        if matches!(
            ch,
            '\u{0090}' | '\u{0098}' | '\u{009d}' | '\u{009e}' | '\u{009f}'
        ) {
            for next in chars.by_ref() {
                if next == '\u{009c}' || next == '\x07' {
                    break;
                }
            }
            continue;
        }
        if ch == '\t' || ch == '\n' {
            out.push(' ');
        } else if ch.is_control() {
            // Drop C0/DEL/C1 control scalars so raw bytes never reach host TTY.
        } else {
            out.push(ch);
        }
    }
    out
}

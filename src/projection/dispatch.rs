//! Fail-closed actuation dispatch, idempotency, and deterministic `=expr`
//! query evaluation for the Personal OS L2 projection contract.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use super::blake3::blake3_hex;
use super::contract::{ProjectedNode, ProjectionFrame};
use super::identity::{
    ActionId, CONTROL_DENIED_EXIT_CODE, ProjectionError, SemanticNodeId, SideEffectClass,
    TargetBinding,
};
use super::steering::{AttachRole, SteeringGate};

/// Maximum cached idempotency receipts retained per [`ProjectionDispatcher`].
const MAX_IDEMPOTENCY_ENTRIES: usize = 256;

/// Origin of a typed intent entering the shared application reducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntentOrigin {
    /// Human keyboard shortcut or navigation key.
    Keyboard,
    /// Human pointer click or drag.
    Pointer,
    /// Programmatic `app.act` call over external protocol adapters.
    AuthorizedApi,
}

/// One typed actuation intent targeting a specific semantic node and revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionIntent {
    /// Declared `action_id` to invoke.
    pub action_id: ActionId,
    /// Exact `SemanticNodeId` targeted by this intent.
    pub target_node_id: SemanticNodeId,
    /// Key-value action arguments.
    pub args: Vec<(String, String)>,
    /// Optional optimistic concurrency state revision (`expected_state_rev`).
    pub expected_state_rev: Option<u64>,
    /// Target binding observed when the intent was formed.
    pub expected_binding: TargetBinding,
    /// Idempotency key preventing duplicate side effects on retry.
    pub idempotency_key: String,
    /// Origin route (`Keyboard`, `Pointer`, or `AuthorizedApi`).
    pub origin: IntentOrigin,
    /// Caller's attach role.
    pub attach_role: AttachRole,
    /// Whether the L3 host lease broker attested a valid non-revoked lease.
    pub lease_valid: bool,
    /// Optional custody epoch captured when an agent formed the intent.
    pub custody_epoch: Option<u64>,
}

impl ActionIntent {
    /// Build a new actuation intent.
    #[must_use]
    pub fn new(
        action_id: ActionId,
        target_node_id: SemanticNodeId,
        expected_binding: TargetBinding,
        idempotency_key: impl Into<String>,
        origin: IntentOrigin,
    ) -> Self {
        Self {
            action_id,
            target_node_id,
            args: Vec::new(),
            expected_state_rev: None,
            expected_binding,
            idempotency_key: idempotency_key.into(),
            origin,
            attach_role: match origin {
                IntentOrigin::Keyboard | IntentOrigin::Pointer => AttachRole::Owner,
                IntentOrigin::AuthorizedApi => AttachRole::Watch,
            },
            lease_valid: matches!(origin, IntentOrigin::Keyboard | IntentOrigin::Pointer),
            custody_epoch: None,
        }
    }

    /// Add one named argument.
    #[must_use]
    pub fn with_arg(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.args.push((key.into(), value.into()));
        self
    }

    /// Look up an argument value by key.
    #[must_use]
    pub fn arg(&self, key: &str) -> Option<&str> {
        self.args
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Set `expected_state_rev` for optimistic concurrency checking.
    #[must_use]
    pub const fn with_expected_state_rev(mut self, rev: u64) -> Self {
        self.expected_state_rev = Some(rev);
        self
    }

    /// Set the caller's attach role (`Owner`, `Steer`, or `Watch`).
    #[must_use]
    pub const fn with_attach_role(mut self, role: AttachRole) -> Self {
        self.attach_role = role;
        self
    }

    /// Set whether L3 lease validation succeeded.
    #[must_use]
    pub const fn with_lease_valid(mut self, valid: bool) -> Self {
        self.lease_valid = valid;
        self
    }

    /// Attach the custody epoch observed before preemption.
    #[must_use]
    pub const fn with_custody_epoch(mut self, epoch: u64) -> Self {
        self.custody_epoch = Some(epoch);
        self
    }
}

/// Fail-closed rejection reason on `AppControlReceipt` (`v_ingress = 0`, exit `3`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ActRejectionCode {
    /// `expected_state_rev` disagreed with the frame's `state_rev`.
    StaleStateRev,
    /// `target_node_id` does not exist in the current projection frame.
    WrongTarget,
    /// Live pane, host job, view, layout revision, or frame revision changed.
    ReplacedTarget,
    /// Caller holds `Watch` custody for a mutating action.
    WatchOnlyDenied,
    /// L3 host lease was missing, expired, or revoked.
    LeaseInvalidOrRevoked,
    /// Human preemption downgraded `Steer` to `Watch` or incremented custody epoch.
    PreemptedCustody,
    /// Action is not bound on the target node or missing from `AppDescribe`.
    UndeclaredAction,
    /// Target node is disabled.
    TargetDisabled,
    /// Caller's application reducer returned an error.
    ReducerFailed,
}

/// One changed state key recorded inside an [`AppControlReceipt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateDiffEntry {
    /// Observable state key name.
    pub key: String,
    /// Value before the reducer ran.
    pub before: String,
    /// Value after the reducer ran.
    pub after: String,
}

/// Binary actuation confirmation record for `app.act`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppControlReceipt {
    /// Strict binary verification outcome: `1` on verified completion, `0` on rejection.
    pub v_ingress: u8,
    /// `0` on success; `3` (`CONTROL_DENIED_EXIT_CODE`) on fail-closed rejection.
    pub exit_code: i32,
    /// Typed rejection code when `v_ingress == 0`.
    pub error_code: Option<ActRejectionCode>,
    /// BLAKE3-256 digest before actuation.
    pub before_hash: String,
    /// BLAKE3-256 digest after actuation (equals `before_hash` on rejection).
    pub after_hash: String,
    /// Structured state diff (empty on rejection).
    pub state_diff: Vec<StateDiffEntry>,
    /// Deterministic BLAKE3-derived CFR receipt identifier.
    pub cfr_id: String,
    /// True when served from the idempotency cache without re-running the reducer.
    pub idempotent_replay: bool,
}

type ReducerResult = Result<(ProjectionFrame, Vec<StateDiffEntry>), String>;
type ReducerCallback<'a> = &'a mut dyn FnMut(&ActionIntent) -> ReducerResult;

/// Thin L2 validation and idempotency dispatcher routing keyboard, pointer, and
/// authorized API intents to one shared caller-owned application reducer.
#[derive(Debug, Default)]
pub struct ProjectionDispatcher {
    idempotency_cache: HashMap<String, AppControlReceipt>,
    idempotency_order: Vec<String>,
}

impl ProjectionDispatcher {
    /// Create a fresh dispatcher with an empty bounded idempotency cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Validate `intent` against `frame` and optional `steering_gate`, check
    /// idempotency, and invoke `reducer` only when every precondition holds.
    pub fn dispatch<F>(
        &mut self,
        frame: &ProjectionFrame,
        intent: &ActionIntent,
        steering_gate: Option<&SteeringGate>,
        reducer: F,
    ) -> AppControlReceipt
    where
        F: FnOnce(&ActionIntent) -> ReducerResult,
    {
        let mut slot = Some(reducer);
        self.dispatch_dyn(frame, intent, steering_gate, &mut |valid_intent| {
            slot.take().map_or_else(
                || Err("reducer already consumed".to_owned()),
                |f| f(valid_intent),
            )
        })
    }

    fn dispatch_dyn(
        &mut self,
        frame: &ProjectionFrame,
        intent: &ActionIntent,
        steering_gate: Option<&SteeringGate>,
        reducer: ReducerCallback<'_>,
    ) -> AppControlReceipt {
        if !intent.idempotency_key.is_empty()
            && let Some(cached) = self.idempotency_cache.get(&intent.idempotency_key)
        {
            let mut replay = cached.clone();
            replay.idempotent_replay = true;
            return replay;
        }

        let before_hash = frame.state_hash_blake3().to_owned();

        // 1. Live binding check (detect pane/job/view replacement or reflow).
        if !frame
            .binding()
            .matches_live_target(&intent.expected_binding)
        {
            return reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::ReplacedTarget,
            );
        }

        // 2. Optimistic concurrency check (`STALE_STATE_REV`).
        if let Some(expected_rev) = intent.expected_state_rev
            && expected_rev != frame.binding().state_rev
        {
            return reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::StaleStateRev,
            );
        }

        // 3. Target semantic node lookup and action binding check.
        let Some(node) = frame.node(intent.target_node_id.as_str()) else {
            return reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::WrongTarget,
            );
        };
        if node.disabled {
            return reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::TargetDisabled,
            );
        }
        let Some(descriptor) = frame.describe().action(&intent.action_id) else {
            return reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::UndeclaredAction,
            );
        };
        if !node.action_ids.contains(&intent.action_id) {
            return reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::UndeclaredAction,
            );
        }

        // 4. Fail-closed custody & L3 lease attestation gate for mutating API intents.
        let mutates = descriptor.side_effect != SideEffectClass::ReadOnly;
        if intent.origin == IntentOrigin::AuthorizedApi {
            if let Some(gate) = steering_gate {
                let stale_epoch = intent
                    .custody_epoch
                    .is_some_and(|epoch| epoch != gate.custody_epoch());
                if mutates && (gate.role() != AttachRole::Steer || stale_epoch) {
                    return reject_receipt(
                        &before_hash,
                        &intent.idempotency_key,
                        ActRejectionCode::PreemptedCustody,
                    );
                }
            }
            if !intent.lease_valid {
                return reject_receipt(
                    &before_hash,
                    &intent.idempotency_key,
                    ActRejectionCode::LeaseInvalidOrRevoked,
                );
            }
            if mutates && intent.attach_role == AttachRole::Watch {
                return reject_receipt(
                    &before_hash,
                    &intent.idempotency_key,
                    ActRejectionCode::WatchOnlyDenied,
                );
            }
        }

        // 5. Execute the single shared application reducer.
        let receipt = match reducer(intent) {
            Ok((after_frame, state_diff)) => {
                let after_hash = after_frame.state_hash_blake3().to_owned();
                let cfr_seed = format!(
                    "cfr:act:{}:{}:{}:{}:{}",
                    intent.action_id.as_str(),
                    intent.target_node_id.as_str(),
                    before_hash,
                    after_hash,
                    intent.idempotency_key
                );
                let cfr_id = format!("cfr-{}", &blake3_hex(cfr_seed.as_bytes())[..16]);
                AppControlReceipt {
                    v_ingress: 1,
                    exit_code: 0,
                    error_code: None,
                    before_hash,
                    after_hash,
                    state_diff,
                    cfr_id,
                    idempotent_replay: false,
                }
            }
            Err(_) => reject_receipt(
                &before_hash,
                &intent.idempotency_key,
                ActRejectionCode::ReducerFailed,
            ),
        };

        if receipt.v_ingress == 1 && !intent.idempotency_key.is_empty() {
            if self.idempotency_order.len() >= MAX_IDEMPOTENCY_ENTRIES {
                let evicted = self.idempotency_order.remove(0);
                self.idempotency_cache.remove(&evicted);
            }
            self.idempotency_order.push(intent.idempotency_key.clone());
            self.idempotency_cache
                .insert(intent.idempotency_key.clone(), receipt.clone());
        }

        receipt
    }
}

fn reject_receipt(
    before_hash: &str,
    idempotency_key: &str,
    code: ActRejectionCode,
) -> AppControlReceipt {
    let seed = format!("cfr:deny:{code:?}:{before_hash}:{idempotency_key}");
    let cfr_id = format!("cfr-{}", &blake3_hex(seed.as_bytes())[..16]);
    AppControlReceipt {
        v_ingress: 0,
        exit_code: CONTROL_DENIED_EXIT_CODE,
        error_code: Some(code),
        before_hash: before_hash.to_owned(),
        after_hash: before_hash.to_owned(),
        state_diff: Vec::new(),
        cfr_id,
        idempotent_replay: false,
    }
}

pub(super) enum QueryTerm {
    IdEq(String),
    RoleEq(String),
    ZoneEq(String),
    ActionEq(String),
    NameEq(String),
    FocusedEq(bool),
    DisabledEq(bool),
    StateContains(String),
}

impl QueryTerm {
    pub(super) fn matches(&self, node: &ProjectedNode) -> bool {
        match self {
            Self::IdEq(val) => node.id.as_str() == val,
            Self::RoleEq(val) => node.role == *val,
            Self::ZoneEq(val) => node.zone.as_str() == val,
            Self::ActionEq(val) => node.action_ids.iter().any(|a| a.as_str() == val),
            Self::NameEq(val) => node.name == *val,
            Self::FocusedEq(val) => node.focused == *val,
            Self::DisabledEq(val) => node.disabled == *val,
            Self::StateContains(val) => node.state.iter().any(|s| s == val),
        }
    }
}

pub(super) fn parse_query_expr(expr: &str) -> Result<Vec<Vec<QueryTerm>>, ProjectionError> {
    expr.split("||")
        .map(|or_part| {
            or_part
                .split("&&")
                .map(|raw_term| {
                    let trimmed = raw_term.trim();
                    let term = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
                    if term.is_empty() {
                        return Err(ProjectionError::InvalidQueryExpr(expr.to_owned()));
                    }
                    parse_single_term(term, expr)
                })
                .collect::<Result<Vec<QueryTerm>, ProjectionError>>()
        })
        .collect()
}

fn parse_single_term(term: &str, full_expr: &str) -> Result<QueryTerm, ProjectionError> {
    if let Some((lhs, rhs)) = term.split_once("==") {
        let key = lhs.trim();
        let val = rhs.trim();
        return match key {
            "id" => Ok(QueryTerm::IdEq(parse_quoted(val, full_expr)?)),
            "role" => Ok(QueryTerm::RoleEq(parse_quoted(val, full_expr)?)),
            "zone" => Ok(QueryTerm::ZoneEq(parse_quoted(val, full_expr)?)),
            "action" => Ok(QueryTerm::ActionEq(parse_quoted(val, full_expr)?)),
            "name" => Ok(QueryTerm::NameEq(parse_quoted(val, full_expr)?)),
            "focused" => Ok(QueryTerm::FocusedEq(parse_bool(val, full_expr)?)),
            "disabled" => Ok(QueryTerm::DisabledEq(parse_bool(val, full_expr)?)),
            _ => Err(ProjectionError::InvalidQueryExpr(full_expr.to_owned())),
        };
    }
    if let Some(rest) = term.strip_prefix("state contains ") {
        return Ok(QueryTerm::StateContains(parse_quoted(
            rest.trim(),
            full_expr,
        )?));
    }
    Err(ProjectionError::InvalidQueryExpr(full_expr.to_owned()))
}

fn parse_quoted(val: &str, full_expr: &str) -> Result<String, ProjectionError> {
    let inner = val
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| ProjectionError::InvalidQueryExpr(full_expr.to_owned()))?;
    Ok(inner.to_owned())
}

fn parse_bool(val: &str, full_expr: &str) -> Result<bool, ProjectionError> {
    match val {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ProjectionError::InvalidQueryExpr(full_expr.to_owned())),
    }
}

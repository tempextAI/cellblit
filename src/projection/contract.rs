//! Revision-bound Personal OS projection contract (`app.describe`,
//! `app.observe`, deterministic `=expr` `app.query`, and fail-closed `app.act`
//! dispatch wrapper).
//!
//! Strictly read-only at L2: validates projection integrity, binds identity to
//! live target revisions, enforces redaction of `sensitive: true` fields, and
//! routes keyboard, pointer, and authorized API intents to the caller's single
//! shared reducer without minting leases or embedding an authorization engine.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::renderer::Rect;

use super::blake3::blake3_hex;
use super::dispatch::parse_query_expr;
use super::identity::{
    ActionDescriptor, ActionId, DisplayMode, MANDATORY_ZONE_ROOTS, PendingHilCard, ProjectionError,
    SemanticNodeId, TargetBinding, ZONE_FOOTER_CONSOLE, sanitize_untrusted_terminal_text,
};
use super::media_tier::{MediaTier, RenderedMediaProjection};
use super::steering::SteeringCustody;

/// One validated semantic node inside a [`ProjectionFrame`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedNode {
    /// Strict, unique semantic node identifier (never empty, never suffixed).
    pub id: SemanticNodeId,
    /// Optional parent node identifier.
    pub parent_id: Option<SemanticNodeId>,
    /// Owning mandatory `zone:*` root identifier.
    pub zone: SemanticNodeId,
    /// Semantic / ARIA role (for example `"region"`, `"treeitem"`, `"button"`, `"alert"`).
    pub role: String,
    /// Accessible human-readable name.
    pub name: String,
    /// Structured state tokens (for example `"selected"`, `"pending_hil"`, `"disabled"`).
    pub state: Vec<String>,
    /// Whether this node holds keyboard focus.
    pub focused: bool,
    /// Whether this node refuses actuation.
    pub disabled: bool,
    /// Whether text content is sensitive and MUST be redacted on `app.observe`.
    pub sensitive: bool,
    /// Optional textual content (redacted in `app.observe` when `sensitive == true`).
    pub text_value: Option<String>,
    /// Logical cell bounding box inside the viewport.
    pub bounds: Rect,
    /// Declared `action_id`s executable on this node.
    pub action_ids: Vec<ActionId>,
    /// Optional tier-projected rich media attachment.
    pub media: Option<RenderedMediaProjection>,
}

impl ProjectedNode {
    /// Build a semantic node with default unfocused, enabled, non-sensitive state.
    #[must_use]
    pub fn new(
        id: SemanticNodeId,
        parent_id: Option<SemanticNodeId>,
        zone: SemanticNodeId,
        role: impl Into<String>,
        name: impl Into<String>,
        bounds: Rect,
    ) -> Self {
        Self {
            id,
            parent_id,
            zone,
            role: sanitize_untrusted_terminal_text(&role.into()),
            name: sanitize_untrusted_terminal_text(&name.into()),
            state: Vec::new(),
            focused: false,
            disabled: false,
            sensitive: false,
            text_value: None,
            bounds,
            action_ids: Vec::new(),
            media: None,
        }
    }

    /// Build one of the four mandatory `zone:*` landmark root nodes.
    #[must_use]
    pub fn zone_root(
        zone_id: SemanticNodeId,
        name: impl Into<String>,
        bounds: Rect,
        action_ids: Vec<ActionId>,
    ) -> Self {
        Self::new(zone_id.clone(), None, zone_id, "region", name, bounds).with_actions(action_ids)
    }

    /// Attach declared `action_id`s bound to this node.
    #[must_use]
    pub fn with_actions(mut self, action_ids: Vec<ActionId>) -> Self {
        self.action_ids = action_ids;
        self
    }

    /// Set keyboard focus state.
    #[must_use]
    pub const fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Set disabled state.
    #[must_use]
    pub const fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Mark whether `text_value` carries sensitive data that `app.observe` must redact.
    #[must_use]
    pub const fn with_sensitive(mut self, sensitive: bool) -> Self {
        self.sensitive = sensitive;
        self
    }

    /// Attach sanitized textual content.
    #[must_use]
    pub fn with_text_value(mut self, text: impl Into<String>) -> Self {
        self.text_value = Some(sanitize_untrusted_terminal_text(&text.into()));
        self
    }

    /// Attach a media tier projection.
    #[must_use]
    pub fn with_media(mut self, media: RenderedMediaProjection) -> Self {
        self.media = Some(media);
        self
    }

    /// Conditionally add a state token if `condition` is true.
    #[must_use]
    pub fn with_state_if(mut self, condition: bool, token: impl Into<String>) -> Self {
        if condition {
            let clean = sanitize_untrusted_terminal_text(&token.into());
            if !self.state.contains(&clean) {
                self.state.push(clean);
            }
        }
        self
    }
}

/// `app.describe` capability manifest (gate B5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppDescribe {
    /// Target application name.
    pub target: String,
    /// Supported control tiers (defaults to `["C1", "C2"]`).
    pub supported_tiers: Vec<String>,
    /// Negotiated active media fidelity tier.
    pub media_tier: MediaTier,
    /// Mandatory four zone root identifiers.
    pub zones: Vec<SemanticNodeId>,
    /// Complete declared action catalog.
    pub actions: Vec<ActionDescriptor>,
    /// Observable state keys exposed by this surface.
    pub state_keys: Vec<String>,
    /// Active redaction rules enforced on `app.observe`.
    pub redaction_rules: Vec<String>,
    /// Binary B5 readiness outcome (`1` when valid and ready, `0` otherwise).
    pub v_ingress: u8,
}

impl AppDescribe {
    /// Schema identifier for `app.describe` JSON payloads.
    pub const SCHEMA: &'static str = "genesis.app.describe/v1";

    /// Construct a validated `AppDescribe` manifest carrying the four mandatory
    /// `zone:*` roots.
    pub fn new(
        target: impl Into<String>,
        media_tier: MediaTier,
        actions: Vec<ActionDescriptor>,
        state_keys: Vec<String>,
        redaction_rules: Vec<String>,
    ) -> Result<Self, ProjectionError> {
        let target = sanitize_untrusted_terminal_text(&target.into());
        let mut zones = Vec::with_capacity(MANDATORY_ZONE_ROOTS.len());
        for root in MANDATORY_ZONE_ROOTS {
            zones.push(SemanticNodeId::new(root)?);
        }
        let v_ingress = u8::from(!target.trim().is_empty() && !actions.is_empty());
        Ok(Self {
            target,
            supported_tiers: vec!["C1".to_owned(), "C2".to_owned()],
            media_tier,
            zones,
            actions,
            state_keys,
            redaction_rules,
            v_ingress,
        })
    }

    /// Look up one declared action descriptor by ID.
    #[must_use]
    pub fn action(&self, id: &ActionId) -> Option<&ActionDescriptor> {
        self.actions.iter().find(|a| &a.action_id == id)
    }

    /// Serialize the `app.describe` payload as deterministic JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("{\"schema\":");
        push_json_str(&mut out, Self::SCHEMA);
        out.push_str(",\"target\":");
        push_json_str(&mut out, &self.target);
        out.push_str(",\"v_ingress\":");
        let _ = write!(out, "{}", self.v_ingress);
        out.push_str(",\"media_tier\":");
        push_json_str(&mut out, self.media_tier.as_str());
        out.push_str(",\"supported_tiers\":[");
        for (idx, tier) in self.supported_tiers.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_str(&mut out, tier);
        }
        out.push_str("],\"zones\":[");
        for (idx, zone) in self.zones.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_str(&mut out, zone.as_str());
        }
        out.push_str("],\"actions\":[");
        for (idx, act) in self.actions.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"action_id\":");
            push_json_str(&mut out, act.action_id.as_str());
            out.push_str(",\"side_effect\":");
            push_json_str(&mut out, act.side_effect.as_str());
            out.push_str(",\"description\":");
            push_json_str(&mut out, &act.description);
            let _ = write!(out, ",\"requires_target\":{}}}", act.requires_target);
        }
        out.push_str("],\"state_keys\":[");
        for (idx, key) in self.state_keys.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_str(&mut out, key);
        }
        out.push_str("],\"redaction_rules\":[");
        for (idx, rule) in self.redaction_rules.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_json_str(&mut out, rule);
        }
        out.push_str("]}");
        out
    }
}

/// Redacted, revision-bound read-only observation returned by `app.observe`.
#[derive(Clone, Debug, PartialEq)]
pub struct AppObservation {
    /// Live pane/job/view/layout/frame revision binding.
    pub binding: TargetBinding,
    /// Active calm-default or Inspector display mode.
    pub display_mode: DisplayMode,
    /// Active media capability tier (`M0`–`M3`).
    pub media_tier: MediaTier,
    /// 64-char BLAKE3-256 hash of canonical projected state.
    pub state_hash_blake3: String,
    /// Currently focused semantic node, if any.
    pub active_focus: Option<SemanticNodeId>,
    /// Number of `sensitive: true` node text fields redacted from `nodes`.
    pub redacted_fields_count: usize,
    /// Active steering custody metadata, if any.
    pub steering: Option<SteeringCustody>,
    /// Redacted semantic node list.
    pub nodes: Vec<ProjectedNode>,
}

impl AppObservation {
    /// Schema identifier for `app.observe` JSON payloads.
    pub const SCHEMA: &'static str = "genesis.app.observe/v1";

    /// Serialize this redacted observation to deterministic JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(1024);
        out.push_str("{\"schema\":");
        push_json_str(&mut out, Self::SCHEMA);
        out.push_str(",\"workspace_id\":");
        push_json_str(&mut out, &self.binding.workspace_id);
        out.push_str(",\"dock_anchor\":");
        push_json_str(&mut out, &self.binding.dock_anchor);
        out.push_str(",\"pane_id\":");
        push_json_str(&mut out, &self.binding.pane_id);
        out.push_str(",\"host_job_id\":");
        push_json_str(&mut out, &self.binding.host_job_id);
        out.push_str(",\"view_id\":");
        push_json_str(&mut out, &self.binding.view_id);
        let _ = write!(
            out,
            ",\"state_rev\":{},\"layout_rev\":{},\"frame_rev\":{}",
            self.binding.state_rev, self.binding.layout_rev, self.binding.frame_rev
        );
        out.push_str(",\"display_mode\":");
        push_json_str(&mut out, self.display_mode.as_str());
        out.push_str(",\"media_tier\":");
        push_json_str(&mut out, self.media_tier.as_str());
        out.push_str(",\"state_hash_blake3\":");
        push_json_str(&mut out, &self.state_hash_blake3);
        out.push_str(",\"active_focus\":");
        match &self.active_focus {
            Some(id) => push_json_str(&mut out, id.as_str()),
            None => out.push_str("null"),
        }
        let _ = write!(
            out,
            ",\"redacted_fields_count\":{}",
            self.redacted_fields_count
        );
        out.push_str(",\"nodes\":[");
        for (idx, node) in self.nodes.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_node_json(&mut out, node);
        }
        out.push_str("]}");
        out
    }
}

/// Immutable, validated Personal OS projection snapshot for one presented frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectionFrame {
    binding: TargetBinding,
    display_mode: DisplayMode,
    describe: AppDescribe,
    nodes: Vec<ProjectedNode>,
    pending_hil: Vec<PendingHilCard>,
    steering: Option<SteeringCustody>,
    state_hash_blake3: String,
    active_focus: Option<SemanticNodeId>,
}

impl ProjectionFrame {
    /// Validate all invariants and construct a [`ProjectionFrame`].
    ///
    /// Rejects duplicate `SemanticNodeId`s, missing mandatory `zone:*` roots,
    /// undeclared `action_id` bindings, and `PENDING_HIL` items placed outside
    /// `zone:footer.console`.
    pub fn try_new(
        binding: TargetBinding,
        display_mode: DisplayMode,
        describe: AppDescribe,
        nodes: Vec<ProjectedNode>,
        pending_hil: Vec<PendingHilCard>,
        steering: Option<SteeringCustody>,
    ) -> Result<Self, ProjectionError> {
        let declared_actions: HashSet<&str> = describe
            .actions
            .iter()
            .map(|a| a.action_id.as_str())
            .collect();

        let mut seen_ids: HashSet<&str> = HashSet::with_capacity(nodes.len());
        let mut active_focus: Option<SemanticNodeId> = None;

        for node in &nodes {
            if !seen_ids.insert(node.id.as_str()) {
                return Err(ProjectionError::DuplicateSemanticNodeId(
                    node.id.as_str().to_owned(),
                ));
            }
            for action_id in &node.action_ids {
                if !declared_actions.contains(action_id.as_str()) {
                    return Err(ProjectionError::UndeclaredActionId(
                        action_id.as_str().to_owned(),
                    ));
                }
            }
            if node.state.iter().any(|s| s == "pending_hil")
                && node.zone.as_str() != ZONE_FOOTER_CONSOLE
            {
                return Err(ProjectionError::HilCardOutsideFooter(
                    node.id.as_str().to_owned(),
                ));
            }
            if node.focused && active_focus.is_none() {
                active_focus = Some(node.id.clone());
            }
        }

        for required_zone in MANDATORY_ZONE_ROOTS {
            if !seen_ids.contains(required_zone) {
                return Err(ProjectionError::MissingZoneRoot(required_zone));
            }
        }

        let canonical = canonical_state_bytes(&binding, display_mode, &nodes);
        let state_hash_blake3 = blake3_hex(&canonical);

        Ok(Self {
            binding,
            display_mode,
            describe,
            nodes,
            pending_hil,
            steering,
            state_hash_blake3,
            active_focus,
        })
    }

    /// Revision-bound target association.
    #[must_use]
    pub const fn binding(&self) -> &TargetBinding {
        &self.binding
    }

    /// Active calm-default vs Inspector Mode.
    #[must_use]
    pub const fn display_mode(&self) -> DisplayMode {
        self.display_mode
    }

    /// `app.describe` capability manifest.
    #[must_use]
    pub const fn describe(&self) -> &AppDescribe {
        &self.describe
    }

    /// Validated projected nodes.
    #[must_use]
    pub fn nodes(&self) -> &[ProjectedNode] {
        &self.nodes
    }

    /// Pending human-in-the-loop cards owned by `zone:footer.console`.
    #[must_use]
    pub fn pending_hil(&self) -> &[PendingHilCard] {
        &self.pending_hil
    }

    /// Currently focused semantic node ID, if any.
    #[must_use]
    pub const fn active_focus(&self) -> Option<&SemanticNodeId> {
        self.active_focus.as_ref()
    }

    /// 64-character BLAKE3-256 digest of the canonical semantic state.
    #[must_use]
    pub fn state_hash_blake3(&self) -> &str {
        &self.state_hash_blake3
    }

    /// Look up a single node by its exact `SemanticNodeId`.
    #[must_use]
    pub fn node(&self, id: &str) -> Option<&ProjectedNode> {
        self.nodes.iter().find(|n| n.id.as_str() == id)
    }

    /// Produce a read-only, redacted [`AppObservation`] (`app.observe`).
    ///
    /// Every node with `sensitive == true` has its `text_value` cleared to
    /// `None`, gains `"sensitive_redacted"` in `state`, and increments
    /// `redacted_fields_count`.
    #[must_use]
    pub fn observe(&self) -> AppObservation {
        let mut redacted_fields_count = 0_usize;
        let redacted_nodes: Vec<ProjectedNode> = self
            .nodes
            .iter()
            .map(|node| {
                let mut cloned = node.clone();
                if cloned.sensitive {
                    if cloned.text_value.take().is_some() {
                        redacted_fields_count = redacted_fields_count.saturating_add(1);
                    }
                    if !cloned.state.iter().any(|s| s == "sensitive_redacted") {
                        cloned.state.push("sensitive_redacted".to_owned());
                    }
                }
                cloned
            })
            .collect();

        AppObservation {
            binding: self.binding.clone(),
            display_mode: self.display_mode,
            media_tier: self.describe.media_tier,
            state_hash_blake3: self.state_hash_blake3.clone(),
            active_focus: self.active_focus.clone(),
            redacted_fields_count,
            steering: self.steering.clone(),
            nodes: redacted_nodes,
        }
    }

    /// Evaluate a pure deterministic `=expr` semantic selector query.
    ///
    /// Supports `&&` and `||` clauses over:
    /// - `=id=="<value>"`
    /// - `=role=="<value>"`
    /// - `=zone=="<value>"`
    /// - `=action=="<value>"`
    /// - `=name=="<value>"`
    /// - `=focused==true|false`
    /// - `=disabled==true|false`
    /// - `=state contains "<value>"`
    ///
    /// Rejects non-`=` prose queries rather than guessing.
    pub fn query(
        &self,
        selector_expr: &str,
        limit: usize,
    ) -> Result<Vec<&ProjectedNode>, ProjectionError> {
        let trimmed = selector_expr.trim();
        if !trimmed.starts_with('=') {
            return Err(ProjectionError::InvalidQueryExpr(trimmed.to_owned()));
        }
        let or_groups = parse_query_expr(trimmed)?;
        let mut matches = Vec::new();
        for node in &self.nodes {
            if matches.len() >= limit {
                break;
            }
            let matched = or_groups
                .iter()
                .any(|and_terms| and_terms.iter().all(|term| term.matches(node)));
            if matched {
                matches.push(node);
            }
        }
        Ok(matches)
    }
}

fn canonical_state_bytes(
    binding: &TargetBinding,
    display_mode: DisplayMode,
    nodes: &[ProjectedNode],
) -> Vec<u8> {
    let mut out = String::with_capacity(512);
    let _ = write!(
        out,
        "ws={}|dock={}|pane={}|job={}|view={}|srev={}|lrev={}|frev={}|mode={}",
        binding.workspace_id,
        binding.dock_anchor,
        binding.pane_id,
        binding.host_job_id,
        binding.view_id,
        binding.state_rev,
        binding.layout_rev,
        binding.frame_rev,
        display_mode.as_str()
    );
    for node in nodes {
        let _ = write!(
            out,
            "\nN|{}|{}|{}|{}|f={}|d={}|s={}|b={},{},{},{}",
            node.id.as_str(),
            node.zone.as_str(),
            node.role,
            node.name,
            node.focused,
            node.disabled,
            node.sensitive,
            node.bounds.x,
            node.bounds.y,
            node.bounds.width,
            node.bounds.height
        );
        for st in &node.state {
            out.push('|');
            out.push_str(st);
        }
        for act in &node.action_ids {
            out.push_str("|act:");
            out.push_str(act.as_str());
        }
        if !node.sensitive
            && let Some(text) = &node.text_value
        {
            out.push_str("|txt:");
            out.push_str(text);
        }
    }
    out.into_bytes()
}

fn write_node_json(out: &mut String, node: &ProjectedNode) {
    out.push_str("{\"id\":");
    push_json_str(out, node.id.as_str());
    out.push_str(",\"zone\":");
    push_json_str(out, node.zone.as_str());
    out.push_str(",\"role\":");
    push_json_str(out, &node.role);
    out.push_str(",\"name\":");
    push_json_str(out, &node.name);
    let _ = write!(
        out,
        ",\"focused\":{},\"disabled\":{},\"sensitive\":{}",
        node.focused, node.disabled, node.sensitive
    );
    if let Some(text) = &node.text_value {
        out.push_str(",\"text\":");
        push_json_str(out, text);
    }
    out.push_str(",\"state\":[");
    for (idx, st) in node.state.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_str(out, st);
    }
    out.push_str("],\"action_ids\":[");
    for (idx, act) in node.action_ids.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_str(out, act.as_str());
    }
    let _ = write!(
        out,
        "],\"bounds\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}}}}",
        node.bounds.x, node.bounds.y, node.bounds.width, node.bounds.height
    );
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

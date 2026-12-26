use std::collections::HashSet;

use crate::projection::{
    ActionId, AppDescribe, DisplayMode, MANDATORY_ZONE_ROOTS, PendingHilCard, ProjectedNode,
    ProjectionError, ProjectionFrame, SemanticNodeId, SteeringGate, SteeringIndicator,
    SteeringPlacementStatus, TargetBinding, ZONE_FOOTER_CONSOLE, ZONE_HEADER_STATUS, ZONE_NAV_TREE,
    ZONE_STAGE_VIEWPORT,
};
use crate::renderer::Rect;
use crate::retained::Renderable;

use super::CliRenderer;

/// Optional per-node overrides supplied by a [`TreeProjectionOptions`] hook.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeNodeProjectionMeta {
    /// Override semantic/ARIA role (for example `"button"`, `"treeitem"`).
    pub role: Option<String>,
    /// Override accessible human-readable name.
    pub name: Option<String>,
    /// Override owning mandatory `zone:*` landmark identifier.
    pub zone: Option<SemanticNodeId>,
    /// Override keyboard focus flag.
    pub focused: Option<bool>,
    /// Override disabled flag.
    pub disabled: Option<bool>,
    /// Optional textual content to attach to the node.
    pub text_value: Option<String>,
    /// Declared `action_id`s bound to this node.
    pub action_ids: Vec<ActionId>,
}

type NodeMetaResolver = dyn Fn(&dyn Renderable, &SemanticNodeId) -> Option<TreeNodeProjectionMeta>;

/// Configuration for [`CliRenderer::project_tree`] and
/// [`CliRenderer::project_tree_with_steering`].
pub struct TreeProjectionOptions {
    /// Default mandatory `zone:*` landmark assigned to semantic nodes that are
    /// not descendants of an explicit `zone:*` renderable.
    pub default_zone: &'static str,
    /// Pending HITL cards attached to the projection frame.
    pub pending_hil: Vec<PendingHilCard>,
    /// Whether to include hidden (`!visible()`) renderables. Defaults to `false`.
    pub include_hidden: bool,
    /// Optional caller hook providing role, label, zone, text, or actions for each semantic node.
    node_meta: Option<Box<NodeMetaResolver>>,
}

impl std::fmt::Debug for TreeProjectionOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TreeProjectionOptions")
            .field("default_zone", &self.default_zone)
            .field("pending_hil_len", &self.pending_hil.len())
            .field("include_hidden", &self.include_hidden)
            .field("has_node_meta", &self.node_meta.is_some())
            .finish()
    }
}

impl Default for TreeProjectionOptions {
    fn default() -> Self {
        Self {
            default_zone: ZONE_STAGE_VIEWPORT,
            pending_hil: Vec::new(),
            include_hidden: false,
            node_meta: None,
        }
    }
}

impl TreeProjectionOptions {
    /// Override the default mandatory zone assigned to semantic nodes without an
    /// enclosing `zone:*` ancestor.
    #[must_use]
    pub const fn with_default_zone(mut self, zone: &'static str) -> Self {
        self.default_zone = zone;
        self
    }

    /// Attach pending HITL cards to the resulting [`ProjectionFrame`].
    #[must_use]
    pub fn with_pending_hil(mut self, pending_hil: Vec<PendingHilCard>) -> Self {
        self.pending_hil = pending_hil;
        self
    }

    /// Control whether hidden (`!visible()`) renderables are included.
    #[must_use]
    pub const fn with_include_hidden(mut self, include_hidden: bool) -> Self {
        self.include_hidden = include_hidden;
        self
    }

    /// Attach a metadata resolver invoked for each projected semantic node.
    #[must_use]
    pub fn with_node_meta(
        mut self,
        resolver: impl Fn(&dyn Renderable, &SemanticNodeId) -> Option<TreeNodeProjectionMeta> + 'static,
    ) -> Self {
        self.node_meta = Some(Box::new(resolver));
        self
    }
}

/// Result of [`CliRenderer::project_tree_with_steering`]: the validated
/// [`ProjectionFrame`] paired with the active [`SteeringIndicator`] and its
/// live viewport placement check.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedTreeReport {
    /// Validated, content-hashed L2 projection frame.
    pub frame: ProjectionFrame,
    /// Active top-z steering indicator when an agent currently steers the surface.
    pub steering_indicator: Option<SteeringIndicator>,
    /// Live viewport placement evaluation for [`Self::steering_indicator`].
    pub steering_placement: Option<SteeringPlacementStatus>,
}

fn default_zone_label(zone_id: &str) -> &'static str {
    match zone_id {
        ZONE_HEADER_STATUS => "Header Status",
        ZONE_NAV_TREE => "Navigation Tree",
        ZONE_STAGE_VIEWPORT => "Stage Viewport",
        ZONE_FOOTER_CONSOLE => "Footer Console",
        _ => "Region",
    }
}

fn default_zone_rect(zone_id: &str, width: u32, height: u32) -> Rect {
    let w = width.max(1);
    let h = height.max(1);
    match zone_id {
        ZONE_HEADER_STATUS => Rect::new(0, 0, w, 1),
        ZONE_FOOTER_CONSOLE => Rect::new(0, h.saturating_sub(1), w, 1),
        ZONE_NAV_TREE => Rect::new(
            0,
            1.min(h.saturating_sub(1)),
            (w / 4).max(1),
            h.saturating_sub(2).max(1),
        ),
        _ => Rect::new(0, 0, w, h),
    }
}

fn is_mandatory_zone(id: &str) -> bool {
    MANDATORY_ZONE_ROOTS.contains(&id)
}

fn infer_role(node: &dyn Renderable, semantic_id: &SemanticNodeId) -> &'static str {
    if is_mandatory_zone(semantic_id.as_str()) {
        return "region";
    }
    if node.editor_kind().is_some() || node.is_secure_redacted() {
        return "textbox";
    }
    if node.children_count() > 0 {
        "group"
    } else {
        "generic"
    }
}

fn infer_focused(node: &dyn Renderable) -> bool {
    if let Some(input) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::InputRenderable>())
    {
        return input.is_focused();
    }
    if let Some(textarea) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::TextareaRenderable>())
    {
        return textarea.is_focused();
    }
    if let Some(select) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::SelectRenderable>())
    {
        return select.is_focused();
    }
    if let Some(tab) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::TabSelectRenderable>())
    {
        return tab.is_focused();
    }
    false
}

fn infer_text_value(node: &dyn Renderable) -> Option<String> {
    if let Some(text) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::TextRenderable>())
    {
        return Some(text.content().to_owned());
    }
    if let Some(input) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::InputRenderable>())
    {
        return Some(input.plain_text());
    }
    if let Some(textarea) = node
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::retained::TextareaRenderable>())
    {
        return Some(textarea.plain_text());
    }
    if node.editor_kind().is_some() {
        return node.selection_text();
    }
    None
}

struct WalkContext<'a> {
    frame_width: u32,
    frame_height: u32,
    default_zone: SemanticNodeId,
    options: &'a TreeProjectionOptions,
    nodes: Vec<ProjectedNode>,
    seen_zones: HashSet<&'static str>,
}

fn walk_children(
    children: &[Box<dyn Renderable>],
    parent_semantic: Option<&SemanticNodeId>,
    active_zone: &SemanticNodeId,
    ctx: &mut WalkContext<'_>,
) {
    for child in children {
        if child.is_destroyed() || (!ctx.options.include_hidden && !child.visible()) {
            continue;
        }

        // Boxless fragments never emit a geometric node; walk their children
        // directly under the enclosing semantic parent and zone.
        if child.is_fragment() {
            walk_children(child.children(), parent_semantic, active_zone, ctx);
            continue;
        }

        let maybe_semantic = SemanticNodeId::new(child.id()).ok();
        let (next_parent, next_zone) = if let Some(semantic_id) = maybe_semantic {
            let is_zone = is_mandatory_zone(semantic_id.as_str());
            let meta = ctx
                .options
                .node_meta
                .as_ref()
                .and_then(|f| f(child.as_ref(), &semantic_id));
            let resolved_zone = if is_zone {
                for &required in &MANDATORY_ZONE_ROOTS {
                    if required == semantic_id.as_str() {
                        ctx.seen_zones.insert(required);
                    }
                }
                semantic_id.clone()
            } else if let Some(ref m) = meta
                && let Some(ref z) = m.zone
            {
                z.clone()
            } else {
                active_zone.clone()
            };

            let bounds = child
                .hit_rect(ctx.frame_width, ctx.frame_height)
                .unwrap_or_else(|| {
                    if is_zone {
                        default_zone_rect(semantic_id.as_str(), ctx.frame_width, ctx.frame_height)
                    } else {
                        Rect::new(0, 0, ctx.frame_width.max(1), ctx.frame_height.max(1))
                    }
                });

            let role = meta
                .as_ref()
                .and_then(|m| m.role.clone())
                .unwrap_or_else(|| infer_role(child.as_ref(), &semantic_id).to_owned());
            let name = meta
                .as_ref()
                .and_then(|m| m.name.clone())
                .unwrap_or_else(|| {
                    if is_zone {
                        default_zone_label(semantic_id.as_str()).to_owned()
                    } else {
                        semantic_id.as_str().to_owned()
                    }
                });
            let parent_id = if is_zone {
                None
            } else {
                parent_semantic
                    .cloned()
                    .or_else(|| Some(resolved_zone.clone()))
            };
            let focused = meta
                .as_ref()
                .and_then(|m| m.focused)
                .unwrap_or_else(|| infer_focused(child.as_ref()));
            let disabled = meta.as_ref().and_then(|m| m.disabled).unwrap_or(false);
            let sensitive = child.is_secure_redacted();
            let text_value = meta
                .as_ref()
                .and_then(|m| m.text_value.clone())
                .or_else(|| infer_text_value(child.as_ref()));

            let mut projected = ProjectedNode::new(
                semantic_id.clone(),
                parent_id,
                resolved_zone.clone(),
                role,
                name,
                bounds,
            )
            .with_focused(focused)
            .with_disabled(disabled)
            .with_sensitive(sensitive);

            if let Some(actions) = meta.map(|m| m.action_ids)
                && !actions.is_empty()
            {
                projected = projected.with_actions(actions);
            }
            if let Some(text) = text_value {
                projected = projected.with_text_value(text);
            }

            ctx.nodes.push(projected);
            (Some(semantic_id), resolved_zone)
        } else {
            (parent_semantic.cloned(), active_zone.clone())
        };

        walk_children(child.children(), next_parent.as_ref(), &next_zone, ctx);
    }
}

impl CliRenderer {
    /// Project the live retained renderable tree into a validated, content-hashed
    /// L2 [`ProjectionFrame`].
    ///
    /// Walks visible non-destroyed renderables, flattens boxless fragments,
    /// preserves [`Renderable::is_secure_redacted`] on `sensitive: true` fields,
    /// automatically supplies any missing mandatory `zone:*` landmark roots sized
    /// to the live viewport, and validates every [`ProjectionFrame`] invariant
    /// fail-closed (including duplicate semantic IDs and undeclared action IDs).
    ///
    /// # Errors
    ///
    /// Propagates any [`ProjectionError`] reported by [`SemanticNodeId::new`] or
    /// [`ProjectionFrame::try_new`].
    pub fn project_tree(
        &self,
        binding: TargetBinding,
        display_mode: DisplayMode,
        describe: AppDescribe,
        steering: Option<&SteeringGate>,
        options: &TreeProjectionOptions,
    ) -> Result<ProjectionFrame, ProjectionError> {
        let (frame_width, frame_height) = self.render_size();
        let default_zone = SemanticNodeId::new(options.default_zone)?;
        let mut ctx = WalkContext {
            frame_width,
            frame_height,
            default_zone: default_zone.clone(),
            options,
            nodes: Vec::new(),
            seen_zones: HashSet::new(),
        };

        walk_children(self.root.children(), None, &default_zone, &mut ctx);

        // Prepend any mandatory zone roots not explicitly present in the tree.
        let mut final_nodes = Vec::with_capacity(ctx.nodes.len() + MANDATORY_ZONE_ROOTS.len());
        for &zone_id in &MANDATORY_ZONE_ROOTS {
            if !ctx.seen_zones.contains(zone_id) {
                let id = SemanticNodeId::new(zone_id)?;
                final_nodes.push(ProjectedNode::zone_root(
                    id,
                    default_zone_label(zone_id),
                    default_zone_rect(zone_id, frame_width, frame_height),
                    Vec::new(),
                ));
            }
        }
        final_nodes.extend(ctx.nodes);

        ProjectionFrame::try_new(
            binding,
            display_mode,
            describe,
            final_nodes,
            options.pending_hil.clone(),
            steering.map(SteeringGate::custody),
        )
    }

    /// Project the live retained tree into a [`ProjectionFrame`] and evaluate
    /// any active [`SteeringIndicator`] against the current viewport dimensions.
    ///
    /// # Errors
    ///
    /// Propagates any [`ProjectionError`] from [`Self::project_tree`].
    pub fn project_tree_with_steering(
        &self,
        binding: TargetBinding,
        display_mode: DisplayMode,
        describe: AppDescribe,
        steering: Option<&SteeringGate>,
        options: &TreeProjectionOptions,
    ) -> Result<ProjectedTreeReport, ProjectionError> {
        let frame = self.project_tree(binding, display_mode, describe, steering, options)?;
        let (width, height) = self.render_size();
        let w = u16::try_from(width).unwrap_or(u16::MAX);
        let h = u16::try_from(height).unwrap_or(u16::MAX);
        let steering_indicator = steering.and_then(SteeringGate::active_indicator);
        let steering_placement = steering_indicator
            .as_ref()
            .map(|indicator| indicator.evaluate_viewport(w, h));
        Ok(ProjectedTreeReport {
            frame,
            steering_indicator,
            steering_placement,
        })
    }
}

use std::collections::{HashMap, HashSet};

use crate::color::Rgba;
use crate::retained::{
    BoxBorderStyle, BoxWidgetOptions, InputOptions, ProgressBarColors, ProgressBarThresholds,
    RenderableOptions, ScrollBoxOptions, SelectOption, TabSelectOption,
};

use super::runtime::NodeMeta;
use super::types::{
    HARD_MAX_COORDINATE, HARD_MAX_DEPTH, HARD_MAX_EXTENT, HARD_MAX_IMAGE_BYTES, HARD_MAX_NODES,
    HARD_MAX_PATCHES_PER_BATCH, HARD_MAX_TEXT_BYTES, HostPatch, IncrementalHostError,
    IncrementalHostLimits, IncrementalNodeSpec, NodeId, NodeKindTag,
};

pub(super) fn validate_limits(limits: IncrementalHostLimits) -> Result<(), IncrementalHostError> {
    validate_usize_limit("max_nodes", limits.max_nodes, HARD_MAX_NODES)?;
    validate_usize_limit("max_depth", limits.max_depth, HARD_MAX_DEPTH)?;
    validate_usize_limit(
        "max_patches_per_batch",
        limits.max_patches_per_batch,
        HARD_MAX_PATCHES_PER_BATCH,
    )?;
    validate_usize_limit("max_text_bytes", limits.max_text_bytes, HARD_MAX_TEXT_BYTES)?;
    validate_u32_limit("max_coordinate", limits.max_coordinate, HARD_MAX_COORDINATE)?;
    validate_u32_limit("max_extent", limits.max_extent, HARD_MAX_EXTENT)?;
    validate_usize_limit(
        "max_image_bytes",
        limits.max_image_bytes,
        HARD_MAX_IMAGE_BYTES,
    )
}

fn validate_usize_limit(
    field: &'static str,
    value: usize,
    hard_max: usize,
) -> Result<(), IncrementalHostError> {
    let hard = u64::try_from(hard_max).map_err(|_| IncrementalHostError::InvalidLimits {
        field,
        value: u64::MAX,
        hard_max: u64::MAX,
    })?;
    let val = u64::try_from(value).map_err(|_| IncrementalHostError::InvalidLimits {
        field,
        value: u64::MAX,
        hard_max: hard,
    })?;
    validate_u64_limit(field, val, hard)
}

fn validate_u32_limit(
    field: &'static str,
    value: u32,
    hard_max: u32,
) -> Result<(), IncrementalHostError> {
    validate_u64_limit(field, u64::from(value), u64::from(hard_max))
}

fn validate_u64_limit(
    field: &'static str,
    value: u64,
    hard_max: u64,
) -> Result<(), IncrementalHostError> {
    if value == 0 || value > hard_max {
        return Err(IncrementalHostError::InvalidLimits {
            field,
            value,
            hard_max,
        });
    }
    Ok(())
}

const fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

pub(super) fn validate_safe_text(
    field: &'static str,
    value: &str,
    allow_line_controls: bool,
) -> Result<(), IncrementalHostError> {
    for (char_index, character) in value.chars().enumerate() {
        let allowed_line = allow_line_controls && matches!(character, '\n' | '\r' | '\t');
        if (character.is_control() && !allowed_line) || is_bidi_control(character) {
            return Err(IncrementalHostError::UnsafeText { field, char_index });
        }
    }
    Ok(())
}

pub(super) fn validate_color(field: &'static str, color: Rgba) -> Result<(), IncrementalHostError> {
    for channel in [color.r, color.g, color.b, color.a] {
        if !channel.is_finite() || !(0.0..=1.0).contains(&channel) {
            return Err(IncrementalHostError::InvalidColor { field });
        }
    }
    Ok(())
}

fn validate_optional_color(
    field: &'static str,
    color: Option<Rgba>,
) -> Result<(), IncrementalHostError> {
    if let Some(value) = color {
        validate_color(field, value)?;
    }
    Ok(())
}

fn validate_opacity(opacity: f32) -> Result<(), IncrementalHostError> {
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return Err(IncrementalHostError::InvalidOpacity {
            value_bits: opacity.to_bits(),
        });
    }
    Ok(())
}

fn validate_coordinate(
    field: &'static str,
    value: i32,
    max_coordinate: u32,
) -> Result<(), IncrementalHostError> {
    let clamped =
        u64::try_from(value.max(0)).map_err(|_| IncrementalHostError::GeometryOverflow)?;
    let max = u64::from(max_coordinate);
    if clamped > max {
        return Err(IncrementalHostError::InvalidGeometry {
            field,
            value: i64::from(value.max(0)),
            max,
        });
    }
    Ok(())
}

fn validate_extent(
    field: &'static str,
    value: Option<u32>,
    max_extent: u32,
) -> Result<(), IncrementalHostError> {
    if let Some(extent) = value
        && extent > max_extent
    {
        return Err(IncrementalHostError::InvalidGeometry {
            field,
            value: i64::from(extent),
            max: u64::from(max_extent),
        });
    }
    Ok(())
}

fn validate_common_options(
    options: &RenderableOptions,
    limits: IncrementalHostLimits,
) -> Result<(), IncrementalHostError> {
    validate_coordinate("left", options.left, limits.max_coordinate)?;
    validate_coordinate("top", options.top, limits.max_coordinate)?;
    validate_extent("width", options.width, limits.max_extent)?;
    validate_extent("height", options.height, limits.max_extent)?;
    validate_opacity(options.opacity)?;
    validate_optional_color("fg", options.fg)?;
    validate_optional_color("bg", options.bg)?;
    Ok(())
}

fn validate_box_options(box_options: &BoxWidgetOptions) -> Result<(), IncrementalHostError> {
    if let Some(title) = &box_options.title {
        validate_safe_text("title", title, false)?;
    }
    validate_optional_color("background_color", box_options.background_color)?;
    validate_optional_color("border_color", box_options.border_color)?;
    validate_optional_color("title_color", box_options.title_color)?;
    validate_border_glyph_widths(box_options)
}

fn validate_border_glyph_widths(
    box_options: &BoxWidgetOptions,
) -> Result<(), IncrementalHostError> {
    if !box_options.border {
        return Ok(());
    }
    let glyphs: &[char] = match box_options.border_style {
        BoxBorderStyle::Single => &['┌', '┐', '└', '┘', '─', '│'],
        BoxBorderStyle::Double => &['╔', '╗', '╚', '╝', '═', '║'],
        BoxBorderStyle::Round => &['╭', '╮', '╰', '╯', '─', '│'],
        BoxBorderStyle::Bold => &['┏', '┓', '┗', '┛', '━', '┃'],
        BoxBorderStyle::Ascii => &['+', '-', '|'],
        BoxBorderStyle::None => &[],
    };
    for &glyph in glyphs {
        let width = crate::unicode::display_width_char(glyph);
        if width != 1 {
            return Err(IncrementalHostError::InvalidBorderGlyphWidth { glyph, width });
        }
    }
    Ok(())
}

fn validate_scroll_options(scroll_options: &ScrollBoxOptions) -> Result<(), IncrementalHostError> {
    validate_optional_color("background_color", scroll_options.background_color)?;
    validate_optional_color("scrollbar_color", scroll_options.scrollbar_color)?;
    validate_optional_color(
        "scrollbar_track_color",
        scroll_options.scrollbar_track_color,
    )
}

fn validate_input_options(input_options: &InputOptions) -> Result<(), IncrementalHostError> {
    validate_safe_text("text", &input_options.value, true)?;
    validate_safe_text("placeholder", &input_options.placeholder, false)?;
    validate_optional_color("placeholder_color", input_options.placeholder_color)?;
    validate_optional_color("text_color", input_options.text_color)?;
    validate_optional_color("cursor_color", input_options.cursor_color)?;
    validate_optional_color("selection_color", input_options.selection_color)?;
    validate_optional_color("selection_fg", input_options.selection_fg)?;
    validate_optional_color("background_color", input_options.background_color)?;
    validate_optional_color(
        "focused_background_color",
        input_options.focused_background_color,
    )?;
    validate_optional_color("focused_text_color", input_options.focused_text_color)
}

fn validate_select_items(
    items: &[SelectOption],
    colors: [(&'static str, Rgba); 4],
) -> Result<(), IncrementalHostError> {
    for item in items {
        validate_safe_text("select_name", &item.name, false)?;
        validate_safe_text("select_description", &item.description, false)?;
    }
    for (field, color) in colors {
        validate_color(field, color)?;
    }
    Ok(())
}

fn validate_tab_items(
    tabs: &[TabSelectOption],
    colors: [(&'static str, Option<Rgba>); 4],
) -> Result<(), IncrementalHostError> {
    for tab in tabs {
        validate_safe_text("tab_name", &tab.name, false)?;
        validate_safe_text("tab_description", &tab.description, false)?;
    }
    for (field, color) in colors {
        validate_optional_color(field, color)?;
    }
    Ok(())
}

fn validate_progress_fields(
    fraction: f64,
    pace_fraction: Option<f64>,
    thresholds: ProgressBarThresholds,
    colors: ProgressBarColors,
) -> Result<(), IncrementalHostError> {
    let check_unit = |field: &'static str, value: f64| -> Result<(), IncrementalHostError> {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(IncrementalHostError::InvalidProgressFraction { field });
        }
        Ok(())
    };
    check_unit("fraction", fraction)?;
    if let Some(pace) = pace_fraction {
        check_unit("pace_fraction", pace)?;
    }
    check_unit("thresholds.warning", thresholds.warning)?;
    check_unit("thresholds.critical", thresholds.critical)?;
    validate_color("colors.plenty", colors.plenty)?;
    validate_color("colors.warning", colors.warning)?;
    validate_color("colors.critical", colors.critical)?;
    validate_color("colors.track", colors.track)?;
    validate_color("colors.pace_marker", colors.pace_marker)?;
    validate_color("colors.background", colors.background)
}

fn validate_image_payload(
    width_px: u32,
    height_px: u32,
    rgba_len: usize,
    max_image_bytes: usize,
) -> Result<(), IncrementalHostError> {
    #[cfg(not(feature = "image"))]
    {
        let _ = (width_px, height_px, rgba_len, max_image_bytes);
        Err(IncrementalHostError::FeatureDisabled { feature: "image" })
    }
    #[cfg(feature = "image")]
    {
        if rgba_len > max_image_bytes {
            return Err(IncrementalHostError::ImageLimitExceeded {
                bytes: rgba_len,
                max: max_image_bytes,
            });
        }
        let expected_bytes = (width_px as usize)
            .checked_mul(height_px as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(IncrementalHostError::GeometryOverflow)?;
        if expected_bytes == 0 || rgba_len != expected_bytes {
            return Err(IncrementalHostError::ImageBufferMismatch {
                width: width_px,
                height: height_px,
                expected_bytes,
                actual_bytes: rgba_len,
            });
        }
        Ok(())
    }
}

fn validate_markdown_spec(content: &str) -> Result<(), IncrementalHostError> {
    #[cfg(not(feature = "markdown"))]
    {
        let _ = content;
        Err(IncrementalHostError::FeatureDisabled {
            feature: "markdown",
        })
    }
    #[cfg(feature = "markdown")]
    {
        validate_safe_text("markdown", content, true)
    }
}

pub(super) fn validate_node_spec(
    spec: &IncrementalNodeSpec,
    limits: IncrementalHostLimits,
) -> Result<(), IncrementalHostError> {
    match spec {
        IncrementalNodeSpec::Box {
            options,
            box_options,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_box_options(box_options)
        }
        IncrementalNodeSpec::Text {
            content, options, ..
        } => {
            validate_common_options(options, limits)?;
            validate_safe_text("text", content, true)
        }
        IncrementalNodeSpec::Fragment => Ok(()),
        IncrementalNodeSpec::ScrollBox {
            options,
            scroll_options,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_scroll_options(scroll_options)
        }
        IncrementalNodeSpec::Input {
            options,
            input_options,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_input_options(input_options)
        }
        IncrementalNodeSpec::Textarea {
            options,
            textarea_options,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_input_options(&textarea_options.common)
        }
        IncrementalNodeSpec::Select {
            options,
            items,
            background_color,
            text_color,
            selected_background_color,
            selected_text_color,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_select_items(
                items,
                [
                    ("background_color", *background_color),
                    ("text_color", *text_color),
                    ("selected_background_color", *selected_background_color),
                    ("selected_text_color", *selected_text_color),
                ],
            )
        }
        IncrementalNodeSpec::TabSelect {
            options,
            tabs,
            background_color,
            text_color,
            selected_background_color,
            selected_text_color,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_tab_items(
                tabs,
                [
                    ("background_color", *background_color),
                    ("text_color", *text_color),
                    ("selected_background_color", *selected_background_color),
                    ("selected_text_color", *selected_text_color),
                ],
            )
        }
        IncrementalNodeSpec::Code {
            content, options, ..
        } => {
            validate_common_options(options, limits)?;
            validate_safe_text("code", content, true)
        }
        IncrementalNodeSpec::Diff { diff, options, .. } => {
            validate_common_options(options, limits)?;
            validate_safe_text("diff", diff, true)
        }
        IncrementalNodeSpec::Markdown {
            content, options, ..
        } => {
            validate_common_options(options, limits)?;
            validate_markdown_spec(content)
        }
        IncrementalNodeSpec::Image {
            width_px,
            height_px,
            rgba,
            options,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_image_payload(*width_px, *height_px, rgba.len(), limits.max_image_bytes)
        }
        IncrementalNodeSpec::TextTable { rows, options, .. } => {
            validate_common_options(options, limits)?;
            for row in rows {
                for cell in row {
                    validate_safe_text("table_cell", cell, true)?;
                }
            }
            Ok(())
        }
        IncrementalNodeSpec::ProgressBar {
            fraction,
            pace_fraction,
            thresholds,
            colors,
            options,
            ..
        } => {
            validate_common_options(options, limits)?;
            validate_progress_fields(*fraction, *pace_fraction, *thresholds, *colors)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParentLookup {
    Missing,
    Root,
    ChildOf(NodeId),
}

impl ParentLookup {
    const fn from_parent(parent: Option<NodeId>) -> Self {
        match parent {
            None => Self::Root,
            Some(parent_id) => Self::ChildOf(parent_id),
        }
    }

    const fn into_option_parent(self) -> Option<NodeId> {
        match self {
            Self::Missing | Self::Root => None,
            Self::ChildOf(parent_id) => Some(parent_id),
        }
    }
}

#[derive(Clone)]
struct StagedNode {
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    kind: NodeKindTag,
    text_bytes: usize,
}

impl From<&NodeMeta> for StagedNode {
    fn from(meta: &NodeMeta) -> Self {
        Self {
            parent: meta.parent,
            children: meta.children.clone(),
            kind: meta.kind,
            text_bytes: meta.text_bytes,
        }
    }
}

/// Copy-on-write transactional overlay over committed host metadata.
///
/// Validates an entire patch batch in `O(patches)` touched-node work without
/// cloning untouched committed nodes or mutating live state on error.
pub(super) struct BatchValidator<'a> {
    limits: IncrementalHostLimits,
    committed_nodes: &'a HashMap<NodeId, NodeMeta>,
    committed_roots: &'a [NodeId],
    staged_nodes: HashMap<NodeId, Option<StagedNode>>,
    staged_roots: Option<Vec<NodeId>>,
    node_count: usize,
    text_bytes: usize,
    dirty_ids: HashSet<NodeId>,
}

impl<'a> BatchValidator<'a> {
    pub(super) fn new(
        limits: IncrementalHostLimits,
        committed_nodes: &'a HashMap<NodeId, NodeMeta>,
        committed_roots: &'a [NodeId],
        total_text_bytes: usize,
    ) -> Self {
        Self {
            limits,
            committed_nodes,
            committed_roots,
            staged_nodes: HashMap::new(),
            staged_roots: None,
            node_count: committed_nodes.len(),
            text_bytes: total_text_bytes,
            dirty_ids: HashSet::new(),
        }
    }

    pub(super) fn validate_batch(
        mut self,
        patches: &[HostPatch],
    ) -> Result<usize, IncrementalHostError> {
        if patches.len() > self.limits.max_patches_per_batch {
            return Err(IncrementalHostError::PatchBatchLimitExceeded {
                patches: patches.len(),
                max: self.limits.max_patches_per_batch,
            });
        }
        for patch in patches {
            self.validate_patch(patch)?;
        }
        Ok(self.dirty_ids.len())
    }

    fn validate_patch(&mut self, patch: &HostPatch) -> Result<(), IncrementalHostError> {
        match patch {
            HostPatch::Insert {
                id,
                parent,
                index,
                node,
            } => self.validate_insert(*id, *parent, *index, node),
            HostPatch::UpdateProps { id, node } => self.validate_update_props(*id, node),
            HostPatch::UpdateText { id, text } => self.validate_update_text(*id, text),
            HostPatch::Remove { id } => self.validate_remove(*id),
            HostPatch::Move {
                id,
                new_parent,
                new_index,
            } => self.validate_move(*id, *new_parent, *new_index),
            HostPatch::SetBackground { color } => validate_color("background", *color),
        }
    }

    fn node_exists(&self, id: NodeId) -> bool {
        self.staged_nodes
            .get(&id)
            .map_or_else(|| self.committed_nodes.contains_key(&id), Option::is_some)
    }

    fn node_kind(&self, id: NodeId) -> Option<NodeKindTag> {
        self.staged_nodes.get(&id).map_or_else(
            || self.committed_nodes.get(&id).map(|meta| meta.kind),
            |entry| entry.as_ref().map(|node| node.kind),
        )
    }

    fn node_parent(&self, id: NodeId) -> ParentLookup {
        self.staged_nodes.get(&id).map_or_else(
            || {
                self.committed_nodes
                    .get(&id)
                    .map_or(ParentLookup::Missing, |meta| {
                        ParentLookup::from_parent(meta.parent)
                    })
            },
            |entry| {
                entry.as_ref().map_or(ParentLookup::Missing, |node| {
                    ParentLookup::from_parent(node.parent)
                })
            },
        )
    }

    fn node_text_bytes(&self, id: NodeId) -> Option<usize> {
        self.staged_nodes.get(&id).map_or_else(
            || self.committed_nodes.get(&id).map(|meta| meta.text_bytes),
            |entry| entry.as_ref().map(|node| node.text_bytes),
        )
    }

    fn children_slice(&self, parent: Option<NodeId>) -> Option<&[NodeId]> {
        parent.map_or_else(
            || Some(self.staged_roots.as_deref().unwrap_or(self.committed_roots)),
            |parent_id| {
                self.staged_nodes.get(&parent_id).map_or_else(
                    || {
                        self.committed_nodes
                            .get(&parent_id)
                            .map(|meta| meta.children.as_slice())
                    },
                    |entry| entry.as_ref().map(|node| node.children.as_slice()),
                )
            },
        )
    }

    fn ensure_staged_mut(&mut self, id: NodeId) -> Option<&mut StagedNode> {
        if !self.staged_nodes.contains_key(&id) {
            let meta = self.committed_nodes.get(&id)?;
            self.staged_nodes.insert(id, Some(StagedNode::from(meta)));
        }
        self.staged_nodes.get_mut(&id).and_then(Option::as_mut)
    }

    fn children_vec_mut(&mut self, parent: Option<NodeId>) -> Option<&mut Vec<NodeId>> {
        match parent {
            None => {
                if self.staged_roots.is_none() {
                    self.staged_roots = Some(self.committed_roots.to_vec());
                }
                self.staged_roots.as_mut()
            }
            Some(parent_id) => self
                .ensure_staged_mut(parent_id)
                .map(|node| &mut node.children),
        }
    }

    fn node_depth(&self, parent: Option<NodeId>) -> Result<usize, IncrementalHostError> {
        let mut depth = 1_usize;
        let mut cursor = parent;
        while let Some(ancestor) = cursor {
            depth = depth
                .checked_add(1)
                .ok_or(IncrementalHostError::DepthLimitExceeded {
                    depth: usize::MAX,
                    max: self.limits.max_depth,
                })?;
            if depth > self.limits.max_depth {
                return Err(IncrementalHostError::DepthLimitExceeded {
                    depth,
                    max: self.limits.max_depth,
                });
            }
            cursor = self.node_parent(ancestor).into_option_parent();
        }
        Ok(depth)
    }

    fn subtree_height(&self, id: NodeId) -> Result<usize, IncrementalHostError> {
        let mut max_child_height = 0_usize;
        let mut stack = vec![(id, 1_usize)];
        while let Some((current, height)) = stack.pop() {
            if height > max_child_height {
                max_child_height = height;
            }
            if let Some(children) = self.children_slice(Some(current)) {
                let next_height =
                    height
                        .checked_add(1)
                        .ok_or(IncrementalHostError::DepthLimitExceeded {
                            depth: usize::MAX,
                            max: self.limits.max_depth,
                        })?;
                for &child in children {
                    stack.push((child, next_height));
                }
            }
        }
        Ok(max_child_height)
    }

    fn update_text_budget(
        &mut self,
        old_bytes: usize,
        new_bytes: usize,
    ) -> Result<(), IncrementalHostError> {
        let reduced = self.text_bytes.saturating_sub(old_bytes);
        let updated =
            reduced
                .checked_add(new_bytes)
                .ok_or(IncrementalHostError::TextLimitExceeded {
                    bytes: usize::MAX,
                    max: self.limits.max_text_bytes,
                })?;
        if updated > self.limits.max_text_bytes {
            return Err(IncrementalHostError::TextLimitExceeded {
                bytes: updated,
                max: self.limits.max_text_bytes,
            });
        }
        self.text_bytes = updated;
        Ok(())
    }

    fn validate_insert(
        &mut self,
        id: NodeId,
        parent: Option<NodeId>,
        index: Option<usize>,
        spec: &IncrementalNodeSpec,
    ) -> Result<(), IncrementalHostError> {
        if self.node_exists(id) {
            return Err(IncrementalHostError::DuplicateNodeId { id });
        }
        if let Some(parent_id) = parent
            && !self.node_exists(parent_id)
        {
            return Err(IncrementalHostError::MissingParent { parent: parent_id });
        }
        let next_count =
            self.node_count
                .checked_add(1)
                .ok_or(IncrementalHostError::NodeLimitExceeded {
                    count: usize::MAX,
                    max: self.limits.max_nodes,
                })?;
        if next_count > self.limits.max_nodes {
            return Err(IncrementalHostError::NodeLimitExceeded {
                count: next_count,
                max: self.limits.max_nodes,
            });
        }
        let _depth = self.node_depth(parent)?;
        let sibling_len = self.children_slice(parent).map_or(0, <[NodeId]>::len);
        let insert_at = match index {
            Some(pos) if pos > sibling_len => {
                return Err(IncrementalHostError::IndexOutOfBounds {
                    parent,
                    index: pos,
                    len: sibling_len,
                });
            }
            Some(pos) => pos,
            None => sibling_len,
        };

        validate_node_spec(spec, self.limits)?;
        let added_text = spec.text_byte_len();
        self.update_text_budget(0, added_text)?;

        if let Some(children) = self.children_vec_mut(parent) {
            children.insert(insert_at, id);
        }
        self.staged_nodes.insert(
            id,
            Some(StagedNode {
                parent,
                children: Vec::new(),
                kind: spec.kind_tag(),
                text_bytes: added_text,
            }),
        );
        self.node_count = next_count;
        self.dirty_ids.insert(id);
        Ok(())
    }

    fn validate_update_props(
        &mut self,
        id: NodeId,
        spec: &IncrementalNodeSpec,
    ) -> Result<(), IncrementalHostError> {
        let Some(existing_kind) = self.node_kind(id) else {
            return Err(IncrementalHostError::MissingNode { id });
        };
        let actual_kind = spec.kind_tag();
        if existing_kind != actual_kind {
            return Err(IncrementalHostError::NodeKindMismatch {
                id,
                expected: existing_kind.as_str(),
                actual: actual_kind.as_str(),
            });
        }
        validate_node_spec(spec, self.limits)?;
        let old_bytes = self.node_text_bytes(id).unwrap_or(0);
        let new_bytes = spec.text_byte_len();
        self.update_text_budget(old_bytes, new_bytes)?;
        if let Some(staged) = self.ensure_staged_mut(id) {
            staged.text_bytes = new_bytes;
        }
        self.dirty_ids.insert(id);
        Ok(())
    }

    fn validate_update_text(&mut self, id: NodeId, text: &str) -> Result<(), IncrementalHostError> {
        let Some(existing_kind) = self.node_kind(id) else {
            return Err(IncrementalHostError::MissingNode { id });
        };
        if !existing_kind.supports_text_update() {
            return Err(IncrementalHostError::UnsupportedTextUpdate {
                id,
                kind: existing_kind.as_str(),
            });
        }
        if existing_kind == NodeKindTag::Markdown {
            validate_markdown_spec(text)?;
        } else {
            validate_safe_text("text", text, true)?;
        }
        let old_bytes = self.node_text_bytes(id).unwrap_or(0);
        let new_bytes = text.len();
        self.update_text_budget(old_bytes, new_bytes)?;
        if let Some(staged) = self.ensure_staged_mut(id) {
            staged.text_bytes = new_bytes;
        }
        self.dirty_ids.insert(id);
        Ok(())
    }

    fn validate_remove(&mut self, id: NodeId) -> Result<(), IncrementalHostError> {
        let parent = match self.node_parent(id) {
            ParentLookup::Missing => return Err(IncrementalHostError::MissingNode { id }),
            ParentLookup::Root => None,
            ParentLookup::ChildOf(parent_id) => Some(parent_id),
        };
        if let Some(children) = self.children_vec_mut(parent) {
            children.retain(|child| *child != id);
        }
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if let Some(children) = self.children_slice(Some(current)) {
                stack.extend_from_slice(children);
            }
            let bytes = self.node_text_bytes(current).unwrap_or(0);
            self.text_bytes = self.text_bytes.saturating_sub(bytes);
            self.node_count = self.node_count.saturating_sub(1);
            self.staged_nodes.insert(current, None);
            self.dirty_ids.insert(current);
        }
        Ok(())
    }

    fn validate_move(
        &mut self,
        id: NodeId,
        new_parent: Option<NodeId>,
        new_index: Option<usize>,
    ) -> Result<(), IncrementalHostError> {
        let old_parent = match self.node_parent(id) {
            ParentLookup::Missing => return Err(IncrementalHostError::MissingNode { id }),
            ParentLookup::Root => None,
            ParentLookup::ChildOf(parent_id) => Some(parent_id),
        };
        if let Some(target_parent) = new_parent {
            if !self.node_exists(target_parent) {
                return Err(IncrementalHostError::MissingParent {
                    parent: target_parent,
                });
            }
            let mut cursor = Some(target_parent);
            while let Some(ancestor) = cursor {
                if ancestor == id {
                    return Err(IncrementalHostError::CycleDetected {
                        id,
                        new_parent: target_parent,
                    });
                }
                cursor = self.node_parent(ancestor).into_option_parent();
            }
        }

        let target_base_depth = match new_parent {
            None => 0_usize,
            Some(parent_id) => self.node_depth(Some(parent_id))?.saturating_sub(1),
        };
        let height = self.subtree_height(id)?;
        let total_depth = target_base_depth.checked_add(height).ok_or(
            IncrementalHostError::DepthLimitExceeded {
                depth: usize::MAX,
                max: self.limits.max_depth,
            },
        )?;
        if total_depth > self.limits.max_depth {
            return Err(IncrementalHostError::DepthLimitExceeded {
                depth: total_depth,
                max: self.limits.max_depth,
            });
        }

        let raw_len = self.children_slice(new_parent).map_or(0, <[NodeId]>::len);
        let len_after_detach = if old_parent == new_parent {
            raw_len.saturating_sub(1)
        } else {
            raw_len
        };
        let insert_at = match new_index {
            Some(pos) if pos > len_after_detach => {
                return Err(IncrementalHostError::IndexOutOfBounds {
                    parent: new_parent,
                    index: pos,
                    len: len_after_detach,
                });
            }
            Some(pos) => pos,
            None => len_after_detach,
        };

        if let Some(old_children) = self.children_vec_mut(old_parent) {
            old_children.retain(|child| *child != id);
        }
        if let Some(new_children) = self.children_vec_mut(new_parent) {
            new_children.insert(insert_at, id);
        }
        if let Some(staged) = self.ensure_staged_mut(id) {
            staged.parent = new_parent;
        }
        self.dirty_ids.insert(id);
        Ok(())
    }
}

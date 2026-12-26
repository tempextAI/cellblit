use std::fmt;

use crate::color::Rgba;
use crate::retained::{
    BoxWidgetOptions, DiffView, InputOptions, ProgressBarColors, ProgressBarStyle,
    ProgressBarThresholds, RenderableOptions, ScrollBoxOptions, SelectOption, TabSelectOption,
    TextareaOptions,
};
use crate::unicode::WidthProfileError;

pub(super) const DEFAULT_MAX_NODES: usize = 16_384;
pub(super) const DEFAULT_MAX_DEPTH: usize = 64;
pub(super) const DEFAULT_MAX_PATCHES_PER_BATCH: usize = 8_192;
pub(super) const DEFAULT_MAX_TEXT_BYTES: usize = 4_194_304;
pub(super) const DEFAULT_MAX_COORDINATE: u32 = 65_535;
pub(super) const DEFAULT_MAX_EXTENT: u32 = 16_384;
pub(super) const DEFAULT_MAX_IMAGE_BYTES: usize = 16_777_216;

pub(super) const HARD_MAX_NODES: usize = 65_536;
pub(super) const HARD_MAX_DEPTH: usize = 256;
pub(super) const HARD_MAX_PATCHES_PER_BATCH: usize = 65_536;
pub(super) const HARD_MAX_TEXT_BYTES: usize = 16_777_216;
pub(super) const HARD_MAX_COORDINATE: u32 = 1_048_575;
pub(super) const HARD_MAX_EXTENT: u32 = 65_536;
pub(super) const HARD_MAX_IMAGE_BYTES: usize = 67_108_864;

/// Stable caller-assigned node identifier for [`IncrementalHost`](super::IncrementalHost).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u64);

impl NodeId {
    /// Create a node identifier from a raw `u64` key.
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Return the underlying numeric key.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Configurable bounds enforced atomically by [`IncrementalHost`](super::IncrementalHost).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IncrementalHostLimits {
    /// Maximum total live nodes across the tree. Default 16,384; ceiling 65,536.
    pub max_nodes: usize,
    /// Maximum tree nesting depth where a top-level node is depth 1. Default 64; ceiling 256.
    pub max_depth: usize,
    /// Maximum patches accepted in a single [`apply_patches`](super::IncrementalHost::apply_patches) call.
    pub max_patches_per_batch: usize,
    /// Maximum combined UTF-8 text bytes across text-bearing nodes.
    pub max_text_bytes: usize,
    /// Largest accepted `left` or `top` coordinate in cells.
    pub max_coordinate: u32,
    /// Largest accepted explicit `width` or `height` extent in cells.
    pub max_extent: u32,
    /// Maximum RGBA pixel byte size for a single image node.
    pub max_image_bytes: usize,
}

impl Default for IncrementalHostLimits {
    fn default() -> Self {
        Self {
            max_nodes: DEFAULT_MAX_NODES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_patches_per_batch: DEFAULT_MAX_PATCHES_PER_BATCH,
            max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
            max_coordinate: DEFAULT_MAX_COORDINATE,
            max_extent: DEFAULT_MAX_EXTENT,
            max_image_bytes: DEFAULT_MAX_IMAGE_BYTES,
        }
    }
}

/// Proof that an incremental patch batch was validated and committed atomically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IncrementalCommit {
    pub(super) revision: u64,
    pub(super) node_count: usize,
    pub(super) applied_patches: usize,
    pub(super) dirty_node_count: usize,
}

impl IncrementalCommit {
    /// Monotonically increasing host revision after commit.
    #[must_use]
    pub const fn revision(self) -> u64 {
        self.revision
    }

    /// Total live node count after commit.
    #[must_use]
    pub const fn node_count(self) -> usize {
        self.node_count
    }

    /// Number of patch operations applied in this batch.
    #[must_use]
    pub const fn applied_patches(self) -> usize {
        self.applied_patches
    }

    /// Number of nodes mutated by this batch.
    #[must_use]
    pub const fn dirty_node_count(self) -> usize {
        self.dirty_node_count
    }
}

/// Atomic validation and commit failures produced by [`IncrementalHost`](super::IncrementalHost).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IncrementalHostError {
    /// Process-global width settings could not form a valid [`WidthProfile`](crate::unicode::WidthProfile).
    WidthProfile(WidthProfileError),
    /// A configured limit is zero or exceeds its hard ceiling.
    InvalidLimits {
        /// Rejected limit field name.
        field: &'static str,
        /// Rejected value.
        value: u64,
        /// Hard ceiling for the field.
        hard_max: u64,
    },
    /// A box border glyph does not measure exactly 1 cell under the active width profile.
    InvalidBorderGlyphWidth {
        /// Border glyph that failed width validation.
        glyph: char,
        /// Measured cell width.
        width: usize,
    },
    /// Batch exceeded `max_patches_per_batch`.
    PatchBatchLimitExceeded {
        /// Number of patches supplied.
        patches: usize,
        /// Configured batch limit.
        max: usize,
    },
    /// Attempted to insert a node whose [`NodeId`] is already live.
    DuplicateNodeId {
        /// Conflicting node identifier.
        id: NodeId,
    },
    /// Target [`NodeId`] does not exist in the host tree.
    MissingNode {
        /// Missing node identifier.
        id: NodeId,
    },
    /// Target parent [`NodeId`] does not exist in the host tree.
    MissingParent {
        /// Missing parent identifier.
        parent: NodeId,
    },
    /// Explicit child insertion or move index exceeds the parent's child count.
    IndexOutOfBounds {
        /// Target parent (`None` for root).
        parent: Option<NodeId>,
        /// Requested index.
        index: usize,
        /// Current child count.
        len: usize,
    },
    /// Moving `id` under `new_parent` would introduce a cycle.
    CycleDetected {
        /// Node being moved.
        id: NodeId,
        /// Proposed parent inside `id`'s subtree.
        new_parent: NodeId,
    },
    /// `UpdateProps` supplied a different node variant than the existing node.
    NodeKindMismatch {
        /// Existing node identifier.
        id: NodeId,
        /// Existing node kind name.
        expected: &'static str,
        /// Supplied node kind name.
        actual: &'static str,
    },
    /// `UpdateText` targeted a node kind that does not carry plain text content.
    UnsupportedTextUpdate {
        /// Target node identifier.
        id: NodeId,
        /// Target node kind name.
        kind: &'static str,
    },
    /// Node kind requires an optional Cargo feature that is not enabled in this build.
    FeatureDisabled {
        /// Cargo feature name (such as `"markdown"` or `"image"`).
        feature: &'static str,
    },
    /// Tree node count exceeded `max_nodes`.
    NodeLimitExceeded {
        /// Attempted node count.
        count: usize,
        /// Configured limit.
        max: usize,
    },
    /// Tree depth exceeded `max_depth`.
    DepthLimitExceeded {
        /// Attempted node depth.
        depth: usize,
        /// Configured limit.
        max: usize,
    },
    /// Combined UTF-8 text bytes exceeded `max_text_bytes`.
    TextLimitExceeded {
        /// Attempted combined byte count.
        bytes: usize,
        /// Configured limit.
        max: usize,
    },
    /// Image RGBA byte slice does not match `width_px * height_px * 4`.
    ImageBufferMismatch {
        /// Declared pixel width.
        width: u32,
        /// Declared pixel height.
        height: u32,
        /// Expected byte length.
        expected_bytes: usize,
        /// Actual byte length.
        actual_bytes: usize,
    },
    /// Image RGBA payload exceeds `max_image_bytes`.
    ImageLimitExceeded {
        /// Supplied RGBA byte length.
        bytes: usize,
        /// Configured limit.
        max: usize,
    },
    /// Node opacity is not finite or lies outside `0.0..=1.0`.
    InvalidOpacity {
        /// Raw IEEE-754 bit pattern of the rejected opacity.
        value_bits: u32,
    },
    /// Progress bar fraction or threshold is not finite or outside `0.0..=1.0`.
    InvalidProgressFraction {
        /// Rejected progress field name.
        field: &'static str,
    },
    /// Coordinate or extent exceeds configured limits.
    InvalidGeometry {
        /// Checked geometry field name.
        field: &'static str,
        /// Rejected value.
        value: i64,
        /// Configured upper bound.
        max: u64,
    },
    /// Checked geometry arithmetic overflowed.
    GeometryOverflow,
    /// Color channel is non-finite or outside `0.0..=1.0`.
    InvalidColor {
        /// Checked color field name.
        field: &'static str,
    },
    /// Text contains a disallowed control or bidirectional control character.
    UnsafeText {
        /// Checked text field name.
        field: &'static str,
        /// Zero-based character index of the offending character.
        char_index: usize,
    },
    /// Host revision reached `u64::MAX`.
    RevisionOverflow,
}

impl fmt::Display for IncrementalHostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WidthProfile(error) => write!(formatter, "invalid width profile: {error}"),
            Self::InvalidLimits {
                field,
                value,
                hard_max,
            } => write!(
                formatter,
                "invalid host limit {field}: {value}; expected 1..={hard_max}"
            ),
            Self::InvalidBorderGlyphWidth { glyph, width } => write!(
                formatter,
                "border glyph {glyph:?} has width {width}; required width is 1"
            ),
            Self::PatchBatchLimitExceeded { patches, max } => write!(
                formatter,
                "patch batch has {patches} operations; maximum is {max}"
            ),
            Self::DuplicateNodeId { id } => write!(formatter, "duplicate node id {id}"),
            Self::MissingNode { id } => write!(formatter, "node id {id} does not exist"),
            Self::MissingParent { parent } => {
                write!(formatter, "parent node id {parent} does not exist")
            }
            Self::IndexOutOfBounds { parent, index, len } => write!(
                formatter,
                "child index {index} out of bounds for parent {parent:?} with {len} children"
            ),
            Self::CycleDetected { id, new_parent } => write!(
                formatter,
                "moving node {id} under {new_parent} would create a cycle"
            ),
            Self::NodeKindMismatch {
                id,
                expected,
                actual,
            } => write!(
                formatter,
                "node {id} has kind {expected}; cannot update with {actual}"
            ),
            Self::UnsupportedTextUpdate { id, kind } => write!(
                formatter,
                "node {id} of kind {kind} does not support UpdateText"
            ),
            Self::FeatureDisabled { feature } => {
                write!(
                    formatter,
                    "node kind requires disabled Cargo feature {feature:?}"
                )
            }
            Self::NodeLimitExceeded { count, max } => {
                write!(formatter, "tree has {count} nodes; maximum is {max}")
            }
            Self::DepthLimitExceeded { depth, max } => {
                write!(formatter, "tree depth is {depth}; maximum is {max}")
            }
            Self::TextLimitExceeded { bytes, max } => {
                write!(
                    formatter,
                    "combined text has {bytes} bytes; maximum is {max}"
                )
            }
            Self::ImageBufferMismatch {
                width,
                height,
                expected_bytes,
                actual_bytes,
            } => write!(
                formatter,
                "image {width}x{height} requires {expected_bytes} RGBA bytes; got {actual_bytes}"
            ),
            Self::ImageLimitExceeded { bytes, max } => {
                write!(
                    formatter,
                    "image payload has {bytes} bytes; maximum is {max}"
                )
            }
            Self::InvalidOpacity { value_bits } => write!(
                formatter,
                "opacity {} must be finite and within 0.0..=1.0",
                f32::from_bits(*value_bits)
            ),
            Self::InvalidProgressFraction { field } => write!(
                formatter,
                "progress bar field {field} must be finite and within 0.0..=1.0"
            ),
            Self::InvalidGeometry { field, value, max } => {
                write!(formatter, "geometry {field} is {value}; maximum is {max}")
            }
            Self::GeometryOverflow => formatter.write_str("geometry arithmetic overflowed"),
            Self::InvalidColor { field } => {
                write!(formatter, "color {field} contains an invalid channel")
            }
            Self::UnsafeText { field, char_index } => write!(
                formatter,
                "unsafe character in {field} at character index {char_index}"
            ),
            Self::RevisionOverflow => formatter.write_str("host revision overflowed"),
        }
    }
}

impl std::error::Error for IncrementalHostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::WidthProfile(error) => Some(error),
            _ => None,
        }
    }
}

impl From<WidthProfileError> for IncrementalHostError {
    fn from(error: WidthProfileError) -> Self {
        Self::WidthProfile(error)
    }
}

/// Finite V2 retained node catalogue for [`IncrementalHost`](super::IncrementalHost).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum IncrementalNodeSpec {
    /// Retained box container.
    Box {
        /// Shared retained geometry, z-index, visibility, and opacity.
        options: RenderableOptions,
        /// Box border, title, and fill options.
        box_options: BoxWidgetOptions,
        /// Composite this subtree via an offscreen cached layer.
        buffered: bool,
    },
    /// Retained text node.
    Text {
        /// Plain text content.
        content: String,
        /// Shared retained geometry, color, style, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Boxless sibling container; children participate directly in the parent.
    Fragment,
    /// Scrollable viewport container.
    ScrollBox {
        /// Shared retained viewport geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Scroll content extent, scrollbar visibility, and colors.
        scroll_options: ScrollBoxOptions,
        /// Vertical scroll offset in content rows.
        scroll_top: u32,
        /// Horizontal scroll offset in content columns.
        scroll_left: u32,
        /// Composite this subtree via an offscreen cached layer.
        buffered: bool,
    },
    /// Single-line editable text input.
    Input {
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Input value, placeholder, colors, and limits.
        input_options: InputOptions,
        /// Whether the input paints its focused caret/colors.
        focused: bool,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Multi-line editable text area.
    Textarea {
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Textarea value, wrap mode, line numbers, and colors.
        textarea_options: TextareaOptions,
        /// Whether the textarea paints its focused caret/colors.
        focused: bool,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Vertical selectable list.
    Select {
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Selectable entries in display order.
        items: Vec<SelectOption>,
        /// Currently selected index.
        selected_index: usize,
        /// Show entry description row below each name.
        show_description: bool,
        /// Show selection indicator prefix.
        show_selection_indicator: bool,
        /// Wrap navigation across list boundaries.
        wrap_selection: bool,
        /// Unfocused background fill.
        background_color: Rgba,
        /// Unfocused entry foreground color.
        text_color: Rgba,
        /// Selected row background color.
        selected_background_color: Rgba,
        /// Selected row foreground color.
        selected_text_color: Rgba,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Horizontal selectable tab bar.
    TabSelect {
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Tab definitions in display order.
        tabs: Vec<TabSelectOption>,
        /// Currently selected tab index.
        selected_index: usize,
        /// Column width allocated per tab (0 uses default 20).
        tab_width: u32,
        /// Show selected tab description row.
        show_description: bool,
        /// Draw underline under the selected tab.
        show_underline: bool,
        /// Wrap navigation across tab boundaries.
        wrap_selection: bool,
        /// Optional background fill.
        background_color: Option<Rgba>,
        /// Optional tab label foreground color.
        text_color: Option<Rgba>,
        /// Optional selected tab background color.
        selected_background_color: Option<Rgba>,
        /// Optional selected tab label foreground color.
        selected_text_color: Option<Rgba>,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Syntax-highlighted source code viewer.
    Code {
        /// Source code text.
        content: String,
        /// Optional language name or extension for syntax tokenization.
        filetype: Option<String>,
        /// Whether to draw gutter line numbers.
        show_line_numbers: bool,
        /// Starting 1-based line number shown in the gutter.
        first_line_number: usize,
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Unified or side-by-side diff viewer.
    Diff {
        /// Unified diff text.
        diff: String,
        /// Unified or split layout mode.
        view: DiffView,
        /// Optional language name or extension for syntax tokenization.
        filetype: Option<String>,
        /// Whether to draw gutter line numbers.
        show_line_numbers: bool,
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Rendered Markdown block (requires Cargo feature `markdown`).
    Markdown {
        /// CommonMark source text.
        content: String,
        /// Enable incremental streaming mode.
        streaming: bool,
        /// Conceal markdown syntax markers where supported.
        conceal: bool,
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Decoded RGBA image rendered via quadrant blocks or native graphics (requires Cargo feature `image`).
    Image {
        /// Source pixel width.
        width_px: u32,
        /// Source pixel height.
        height_px: u32,
        /// Tightly packed RGBA8 pixel bytes (`width_px * height_px * 4`).
        rgba: Vec<u8>,
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Structured table of wrapped text cells.
    TextTable {
        /// Row-major cell strings.
        rows: Vec<Vec<String>>,
        /// Draw inner row/column borders.
        border: bool,
        /// Draw visible border glyphs.
        show_borders: bool,
        /// Uniform cell padding in cells.
        cell_padding: u32,
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
    /// Threshold-colored progress bar with optional pace marker.
    ProgressBar {
        /// Fill fraction in `0.0..=1.0`.
        fraction: f64,
        /// Optional pace marker fraction in `0.0..=1.0`.
        pace_fraction: Option<f64>,
        /// Glyph style (solid or thin).
        style: ProgressBarStyle,
        /// Warning and critical threshold boundaries.
        thresholds: ProgressBarThresholds,
        /// Invert thresholds for remaining-capacity semantics.
        invert_thresholds: bool,
        /// Role, track, and pace colors.
        colors: ProgressBarColors,
        /// Shared retained geometry, visibility, and opacity.
        options: RenderableOptions,
        /// Composite this node via an offscreen cached layer.
        buffered: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NodeKindTag {
    Box,
    Text,
    Fragment,
    ScrollBox,
    Input,
    Textarea,
    Select,
    TabSelect,
    Code,
    Diff,
    Markdown,
    Image,
    TextTable,
    ProgressBar,
}

impl NodeKindTag {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Box => "Box",
            Self::Text => "Text",
            Self::Fragment => "Fragment",
            Self::ScrollBox => "ScrollBox",
            Self::Input => "Input",
            Self::Textarea => "Textarea",
            Self::Select => "Select",
            Self::TabSelect => "TabSelect",
            Self::Code => "Code",
            Self::Diff => "Diff",
            Self::Markdown => "Markdown",
            Self::Image => "Image",
            Self::TextTable => "TextTable",
            Self::ProgressBar => "ProgressBar",
        }
    }

    pub(super) const fn supports_text_update(self) -> bool {
        matches!(
            self,
            Self::Text | Self::Input | Self::Textarea | Self::Code | Self::Diff | Self::Markdown
        )
    }
}

impl IncrementalNodeSpec {
    pub(super) const fn kind_tag(&self) -> NodeKindTag {
        match self {
            Self::Box { .. } => NodeKindTag::Box,
            Self::Text { .. } => NodeKindTag::Text,
            Self::Fragment => NodeKindTag::Fragment,
            Self::ScrollBox { .. } => NodeKindTag::ScrollBox,
            Self::Input { .. } => NodeKindTag::Input,
            Self::Textarea { .. } => NodeKindTag::Textarea,
            Self::Select { .. } => NodeKindTag::Select,
            Self::TabSelect { .. } => NodeKindTag::TabSelect,
            Self::Code { .. } => NodeKindTag::Code,
            Self::Diff { .. } => NodeKindTag::Diff,
            Self::Markdown { .. } => NodeKindTag::Markdown,
            Self::Image { .. } => NodeKindTag::Image,
            Self::TextTable { .. } => NodeKindTag::TextTable,
            Self::ProgressBar { .. } => NodeKindTag::ProgressBar,
        }
    }

    pub(super) fn text_byte_len(&self) -> usize {
        match self {
            Self::Text { content, .. }
            | Self::Code { content, .. }
            | Self::Markdown { content, .. } => content.len(),
            Self::Input { input_options, .. } => input_options.value.len(),
            Self::Textarea {
                textarea_options, ..
            } => textarea_options.common.value.len(),
            Self::Diff { diff, .. } => diff.len(),
            Self::TextTable { rows, .. } => rows
                .iter()
                .flat_map(|row| row.iter())
                .map(String::len)
                .fold(0_usize, usize::saturating_add),
            Self::Box { .. }
            | Self::Fragment
            | Self::ScrollBox { .. }
            | Self::Select { .. }
            | Self::TabSelect { .. }
            | Self::Image { .. }
            | Self::ProgressBar { .. } => 0,
        }
    }
}

/// Incremental mutation operation applied atomically by [`IncrementalHost`](super::IncrementalHost).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum HostPatch {
    /// Insert a new node under `parent` (`None` for root) at optional child `index` (`None` appends).
    Insert {
        /// Caller-assigned unique node identifier.
        id: NodeId,
        /// Parent node (`None` attaches at root).
        parent: Option<NodeId>,
        /// Insertion index within parent's children (`None` appends).
        index: Option<usize>,
        /// Node specification.
        node: IncrementalNodeSpec,
    },
    /// Update an existing node's properties in place (node kind must match).
    UpdateProps {
        /// Target live node identifier.
        id: NodeId,
        /// Updated node specification.
        node: IncrementalNodeSpec,
    },
    /// Fast in-place text replacement for text-bearing nodes (`Text`, `Input`, `Textarea`, `Code`, `Diff`, `Markdown`).
    UpdateText {
        /// Target live node identifier.
        id: NodeId,
        /// New text content.
        text: String,
    },
    /// Remove a live node and all of its descendants.
    Remove {
        /// Root of the subtree to remove.
        id: NodeId,
    },
    /// Move a live node (and its descendants) to a new parent and optional child index.
    Move {
        /// Node to relocate.
        id: NodeId,
        /// Destination parent (`None` moves to root).
        new_parent: Option<NodeId>,
        /// Destination child index after detaching (`None` appends).
        new_index: Option<usize>,
    },
    /// Update the host's canvas clear color.
    SetBackground {
        /// New canvas background color.
        color: Rgba,
    },
}

/// Mouse button carried by [`HostEventKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostMouseButton {
    /// Primary / left mouse button.
    Left,
    /// Middle mouse button.
    Middle,
    /// Secondary / right mouse button.
    Right,
    /// No button held.
    None,
}

/// Scroll wheel direction carried by [`HostEventKind::Scroll`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostScrollDirection {
    /// Wheel scrolled up.
    Up,
    /// Wheel scrolled down.
    Down,
    /// Wheel scrolled left.
    Left,
    /// Wheel scrolled right.
    Right,
}

/// Modifier key flags carried by [`HostEventKind`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HostEventModifiers {
    /// Shift modifier held.
    pub shift: bool,
    /// Alt / Option modifier held.
    pub alt: bool,
    /// Control modifier held.
    pub ctrl: bool,
}

/// Pointer or wheel event routed against the host's last rendered hit grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HostEventKind {
    /// Pointer button press at cell `(x, y)`.
    PointerDown {
        /// Cell column.
        x: u32,
        /// Cell row.
        y: u32,
        /// Pressed button.
        button: HostMouseButton,
        /// Active modifier keys.
        modifiers: HostEventModifiers,
    },
    /// Pointer button release at cell `(x, y)`.
    PointerUp {
        /// Cell column.
        x: u32,
        /// Cell row.
        y: u32,
        /// Released button.
        button: HostMouseButton,
        /// Active modifier keys.
        modifiers: HostEventModifiers,
    },
    /// Pointer motion at cell `(x, y)`.
    PointerMove {
        /// Cell column.
        x: u32,
        /// Cell row.
        y: u32,
        /// Active modifier keys.
        modifiers: HostEventModifiers,
    },
    /// Mouse wheel step at cell `(x, y)`.
    Scroll {
        /// Cell column.
        x: u32,
        /// Cell row.
        y: u32,
        /// Scroll direction.
        direction: HostScrollDirection,
        /// Step count in cells.
        delta: u32,
        /// Active modifier keys.
        modifiers: HostEventModifiers,
    },
}

impl HostEventKind {
    /// Return the screen cell `(x, y)` associated with this event.
    #[must_use]
    pub const fn position(self) -> (u32, u32) {
        match self {
            Self::PointerDown { x, y, .. }
            | Self::PointerUp { x, y, .. }
            | Self::PointerMove { x, y, .. }
            | Self::Scroll { x, y, .. } => (x, y),
        }
    }
}

/// Hit-tested event resolved to a live [`NodeId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostEvent {
    /// Topmost visible node under the event coordinates.
    pub target_id: NodeId,
    /// Original routed pointer or scroll event.
    pub event: HostEventKind,
}

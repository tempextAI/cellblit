use std::fmt;

use crate::color::Rgba;
use crate::retained::{BoxWidgetOptions, RenderableOptions, RootRenderable};
use crate::unicode::{WidthProfile, WidthProfileError};

pub(super) const DEFAULT_MAX_NODES: usize = 4_096;
pub(super) const DEFAULT_MAX_DEPTH: usize = 64;
pub(super) const DEFAULT_MAX_TEXT_BYTES: usize = 1_048_576;
pub(super) const DEFAULT_MAX_ID_BYTES: usize = 256;
pub(super) const DEFAULT_MAX_TOTAL_ID_BYTES: usize = 1_048_576;
pub(super) const DEFAULT_MAX_TITLE_BYTES: usize = 4_096;
pub(super) const DEFAULT_MAX_TOTAL_TITLE_BYTES: usize = 1_048_576;
pub(super) const DEFAULT_MAX_COORDINATE: u32 = 65_535;
pub(super) const DEFAULT_MAX_EXTENT: u32 = 16_384;
pub(super) const DEFAULT_MAX_RENDER_WORK: u64 = 8_388_608;

pub(super) const HARD_MAX_NODES: usize = 65_536;
pub(super) const HARD_MAX_DEPTH: usize = 256;
pub(super) const HARD_MAX_TEXT_BYTES: usize = 16_777_216;
pub(super) const HARD_MAX_ID_BYTES: usize = 4_096;
pub(super) const HARD_MAX_TOTAL_ID_BYTES: usize = 16_777_216;
pub(super) const HARD_MAX_TITLE_BYTES: usize = 65_536;
pub(super) const HARD_MAX_TOTAL_TITLE_BYTES: usize = 16_777_216;
pub(super) const HARD_MAX_COORDINATE: u32 = 1_048_575;
pub(super) const HARD_MAX_EXTENT: u32 = 65_536;
pub(super) const HARD_MAX_RENDER_WORK: u64 = 67_108_864;

/// A complete immutable candidate document for [`TerminalHost`].
#[derive(Clone, Debug)]
pub struct TerminalDocument {
    /// Top-level retained nodes in insertion order.
    pub roots: Vec<TerminalNode>,
    /// Color used to clear the complete target buffer before rendering.
    pub background: Rgba,
}

/// The finite library-owned V1 retained element catalogue.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum TerminalNode {
    /// A retained box and its structural children.
    Box {
        /// Document-wide element identity.
        id: String,
        /// Shared retained options.
        options: RenderableOptions,
        /// Box-specific retained options.
        box_options: BoxWidgetOptions,
        /// Child nodes, rendered using canvas-absolute coordinates.
        children: Vec<TerminalNode>,
    },
    /// A retained text node.
    Text {
        /// Document-wide element identity.
        id: String,
        /// Text content.
        content: String,
        /// Shared retained options.
        options: RenderableOptions,
    },
}

/// Configurable document limits. Values must be non-zero and within hard ceilings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalHostLimits {
    /// Maximum number of nodes in a document, counting boxes and text nodes at
    /// every depth. Default 4,096; hard ceiling 65,536.
    pub max_nodes: usize,
    /// Maximum nesting depth, where a root node is depth 1. Default 64; hard
    /// ceiling 256.
    pub max_depth: usize,
    /// Maximum combined UTF-8 bytes of all text node content, counted before
    /// CRLF normalization. Default 1,048,576; hard ceiling 16,777,216.
    pub max_text_bytes: usize,
    /// Maximum UTF-8 bytes of one element ID. Default 256; hard ceiling 4,096.
    pub max_id_bytes: usize,
    /// Maximum combined UTF-8 bytes of all element IDs in a document. Default
    /// 1,048,576; hard ceiling 16,777,216.
    pub max_total_id_bytes: usize,
    /// Maximum UTF-8 bytes of one box title. Default 4,096; hard ceiling 65,536.
    pub max_title_bytes: usize,
    /// Maximum combined UTF-8 bytes of all box titles in a document. Default
    /// 1,048,576; hard ceiling 16,777,216.
    pub max_total_title_bytes: usize,
    /// Largest cell coordinate for a `left` or `top` start, with negative
    /// starts clamped to 0; an element's far edge may reach this value plus
    /// one. Default 65,535; hard ceiling 1,048,575.
    pub max_coordinate: u32,
    /// Largest box width or height in cells. Default 16,384; hard ceiling
    /// 65,536.
    pub max_extent: u32,
    /// Maximum aggregate render-work units for a document, default 8,388,608
    /// and hard ceiling 67,108,864. A box costs
    /// `2 * width * height + 2 * width + 2 * height` units, where an unset size
    /// counts as 1. Text and titles cost the larger of their UTF-8 byte count
    /// and their cell count, where each grapheme other than a line feed or
    /// carriage return counts at least one cell.
    pub max_render_work: u64,
}

impl Default for TerminalHostLimits {
    fn default() -> Self {
        Self {
            max_nodes: DEFAULT_MAX_NODES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
            max_id_bytes: DEFAULT_MAX_ID_BYTES,
            max_total_id_bytes: DEFAULT_MAX_TOTAL_ID_BYTES,
            max_title_bytes: DEFAULT_MAX_TITLE_BYTES,
            max_total_title_bytes: DEFAULT_MAX_TOTAL_TITLE_BYTES,
            max_coordinate: DEFAULT_MAX_COORDINATE,
            max_extent: DEFAULT_MAX_EXTENT,
            max_render_work: DEFAULT_MAX_RENDER_WORK,
        }
    }
}

/// Proof that a complete candidate document was validated and committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalHostCommit {
    pub(super) revision: u64,
    pub(super) node_count: usize,
}

impl TerminalHostCommit {
    /// Committed host revision.
    #[must_use]
    pub const fn revision(self) -> u64 {
        self.revision
    }

    /// Number of document nodes in the committed tree.
    #[must_use]
    pub const fn node_count(self) -> usize {
        self.node_count
    }
}

/// Validation and commit failures produced by [`TerminalHost`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TerminalHostError {
    /// The process-global width settings cannot form a width profile, or a
    /// text or title grapheme is wider than [`GraphemeId::MAX_WIDTH`](crate::cell::GraphemeId::MAX_WIDTH) cells.
    WidthProfile(WidthProfileError),
    /// A glyph of an enabled box border style does not measure exactly one cell
    /// under the active width profile.
    InvalidBorderGlyphWidth {
        /// Border glyph that failed the check.
        glyph: char,
        /// Measured width of the glyph in cells.
        width: usize,
    },
    /// A [`TerminalHostLimits`] value is zero or above its hard ceiling.
    InvalidLimits {
        /// Name of the rejected limit field, such as `"max_nodes"`.
        field: &'static str,
        /// Rejected value; `u64::MAX` if it does not fit in a `u64`.
        value: u64,
        /// Hard ceiling for the field.
        hard_max: u64,
    },
    /// An element ID is the empty string.
    EmptyId,
    /// Two or more nodes in the document use the same element ID.
    DuplicateId {
        /// The repeated element ID.
        id: String,
    },
    /// One element ID is longer than `max_id_bytes`.
    IdTooLong {
        /// Length of the rejected ID in bytes.
        id_bytes: usize,
        /// Configured `max_id_bytes`.
        max: usize,
    },
    /// The combined element IDs are longer than `max_total_id_bytes`.
    TotalIdLimitExceeded {
        /// Combined ID bytes when the limit was crossed; `usize::MAX` on
        /// arithmetic overflow.
        bytes: usize,
        /// Configured `max_total_id_bytes`.
        max: usize,
    },
    /// One box title is longer than `max_title_bytes`.
    TitleTooLong {
        /// Length of the rejected title in bytes.
        title_bytes: usize,
        /// Configured `max_title_bytes`.
        max: usize,
    },
    /// The combined box titles are longer than `max_total_title_bytes`.
    TotalTitleLimitExceeded {
        /// Combined title bytes when the limit was crossed; `usize::MAX` on
        /// arithmetic overflow.
        bytes: usize,
        /// Configured `max_total_title_bytes`.
        max: usize,
    },
    /// The document has more nodes than `max_nodes`.
    NodeLimitExceeded {
        /// Node count when the limit was crossed; `usize::MAX` on arithmetic
        /// overflow.
        count: usize,
        /// Configured `max_nodes`.
        max: usize,
    },
    /// A node is nested deeper than `max_depth`.
    DepthLimitExceeded {
        /// Depth of the rejected node, where a root is depth 1; `usize::MAX` on
        /// arithmetic overflow.
        depth: usize,
        /// Configured `max_depth`.
        max: usize,
    },
    /// The combined text node content is longer than `max_text_bytes`.
    TextLimitExceeded {
        /// Combined text bytes when the limit was crossed; `usize::MAX` on
        /// arithmetic overflow.
        bytes: usize,
        /// Configured `max_text_bytes`.
        max: usize,
    },
    /// A node's `position` is not [`PositionMode::Absolute`](crate::retained::PositionMode::Absolute).
    UnsupportedPositionMode,
    /// A node sets an inset that the host does not support.
    UnsupportedInset {
        /// Name of the inset: `"right"` or `"bottom"`.
        field: &'static str,
    },
    /// A node sets a retained option that its node type does not support.
    UnsupportedOption {
        /// Name of the option, such as `"id"`, `"width"`, `"fg"`, `"bold"`, or
        /// `"title_color"`.
        field: &'static str,
    },
    /// A box sets two options that must agree to different values.
    ConflictingOption {
        /// Name of the first option, `"bg"`.
        first: &'static str,
        /// Name of the second option, `"background_color"`.
        second: &'static str,
    },
    /// A node's opacity is not exactly `1.0`.
    UnsupportedOpacity,
    /// A start coordinate, a box extent, or an element edge is outside the
    /// configured limits.
    InvalidGeometry {
        /// Name of the checked value, such as `"left"`, `"width"`, or
        /// `"horizontal_edge"`.
        field: &'static str,
        /// Rejected value in cells; a negative start is reported as 0.
        value: i64,
        /// Largest accepted value: `max_coordinate` for a start, `max_extent`
        /// for an extent, and `max_coordinate + 1` for an edge.
        max: u64,
    },
    /// Checked arithmetic for a coordinate, edge, cell width, or line count
    /// overflowed.
    GeometryOverflow,
    /// A color has a channel that is not finite or is outside `0.0..=1.0`.
    InvalidColor {
        /// Name of the color, such as `"background"`, `"fg"`, `"bg"`,
        /// `"background_color"`, or `"border_color"`.
        field: &'static str,
    },
    /// An ID, title, or text contains a control or bidirectional control
    /// character. Text content may contain line feed and carriage return.
    UnsafeText {
        /// Name of the checked value: `"id"`, `"title"`, or `"text"`.
        field: &'static str,
        /// Zero-based index, in characters, of the first rejected character.
        char_index: usize,
    },
    /// The document's aggregate render work is above `max_render_work`.
    RenderWorkLimitExceeded {
        /// Aggregate render-work units when the limit was crossed.
        work: u64,
        /// Configured `max_render_work`.
        max: u64,
    },
    /// Checked arithmetic for render work overflowed.
    RenderWorkOverflow,
    /// The host revision is `u64::MAX` and cannot increase; the committed state
    /// does not change.
    RevisionOverflow,
}

impl fmt::Display for TerminalHostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WidthProfile(error) => write!(formatter, "invalid width profile: {error}"),
            Self::InvalidBorderGlyphWidth { glyph, width } => write!(
                formatter,
                "border glyph {glyph:?} has width {width}; required width is 1"
            ),
            Self::InvalidLimits {
                field,
                value,
                hard_max,
            } => write!(
                formatter,
                "invalid host limit {field}: {value}; expected 1..={hard_max}"
            ),
            Self::EmptyId => formatter.write_str("element id must not be empty"),
            Self::DuplicateId { id } => write!(formatter, "duplicate element id {id:?}"),
            Self::IdTooLong { id_bytes, max } => {
                write!(
                    formatter,
                    "element id has {id_bytes} bytes; maximum is {max}"
                )
            }
            Self::TotalIdLimitExceeded { bytes, max } => write!(
                formatter,
                "combined element ids have {bytes} bytes; maximum is {max}"
            ),
            Self::TitleTooLong { title_bytes, max } => {
                write!(
                    formatter,
                    "box title has {title_bytes} bytes; maximum is {max}"
                )
            }
            Self::TotalTitleLimitExceeded { bytes, max } => write!(
                formatter,
                "combined box titles have {bytes} bytes; maximum is {max}"
            ),
            Self::NodeLimitExceeded { count, max } => {
                write!(formatter, "document has {count} nodes; maximum is {max}")
            }
            Self::DepthLimitExceeded { depth, max } => {
                write!(formatter, "document depth is {depth}; maximum is {max}")
            }
            Self::TextLimitExceeded { bytes, max } => write!(
                formatter,
                "combined text has {bytes} bytes; maximum is {max}"
            ),
            Self::UnsupportedPositionMode => {
                formatter.write_str("only absolute positioning is supported")
            }
            Self::UnsupportedInset { field } => {
                write!(formatter, "retained inset {field} is unsupported")
            }
            Self::UnsupportedOption { field } => {
                write!(formatter, "retained option {field} is unsupported")
            }
            Self::ConflictingOption { first, second } => {
                write!(formatter, "retained options {first} and {second} conflict")
            }
            Self::UnsupportedOpacity => formatter.write_str("retained opacity must be exactly 1"),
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
            Self::RenderWorkLimitExceeded { work, max } => {
                write!(formatter, "render work is {work}; maximum is {max}")
            }
            Self::RenderWorkOverflow => formatter.write_str("render-work arithmetic overflowed"),
            Self::RevisionOverflow => formatter.write_str("host revision overflowed"),
        }
    }
}

impl std::error::Error for TerminalHostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::WidthProfile(error) => Some(error),
            _ => None,
        }
    }
}

impl From<WidthProfileError> for TerminalHostError {
    fn from(error: WidthProfileError) -> Self {
        Self::WidthProfile(error)
    }
}

/// Validates and atomically owns one committed retained document tree.
#[derive(Debug)]
pub struct TerminalHost {
    pub(super) limits: TerminalHostLimits,
    pub(super) root: RootRenderable,
    pub(super) background: Rgba,
    pub(super) revision: u64,
    pub(super) node_count: usize,
    pub(super) width_profile: WidthProfile,
}

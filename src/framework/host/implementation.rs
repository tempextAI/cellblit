use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::retained::{BoxRenderable, Renderable, RootRenderable, TextRenderable};
use crate::unicode::WidthProfile;

use super::types::{
    HARD_MAX_COORDINATE, HARD_MAX_DEPTH, HARD_MAX_EXTENT, HARD_MAX_ID_BYTES, HARD_MAX_NODES,
    HARD_MAX_RENDER_WORK, HARD_MAX_TEXT_BYTES, HARD_MAX_TITLE_BYTES, HARD_MAX_TOTAL_ID_BYTES,
    HARD_MAX_TOTAL_TITLE_BYTES, TerminalDocument, TerminalHost, TerminalHostCommit,
    TerminalHostError, TerminalHostLimits, TerminalNode,
};
use super::validation::{ValidationState, is_bidi_control, validate_color};
impl TerminalHost {
    /// Create an empty host with the default limits and black background.
    #[must_use]
    pub fn new() -> Self {
        Self::empty(TerminalHostLimits::default())
    }

    /// Create an empty host after validating every configured limit.
    pub fn try_with_limits(limits: TerminalHostLimits) -> Result<Self, TerminalHostError> {
        validate_limits(limits)?;
        Ok(Self::empty(limits))
    }

    /// Validate, compile, and atomically install a complete candidate document.
    ///
    /// Returns [`TerminalHostError::WidthProfile`] before validation if current
    /// process-global width overrides cannot be represented in cached cells.
    pub fn replace_document(
        &mut self,
        document: TerminalDocument,
    ) -> Result<TerminalHostCommit, TerminalHostError> {
        let width_profile = WidthProfile::current()?;
        self.replace_document_with_profile(document, width_profile)
    }

    /// Validate and atomically install a document under an explicit width profile.
    pub fn replace_document_with_profile(
        &mut self,
        mut document: TerminalDocument,
        width_profile: WidthProfile,
    ) -> Result<TerminalHostCommit, TerminalHostError> {
        // The raw candidate is bounded before normalization can reduce either
        // byte count or work. The normalized candidate is then checked again
        // because it is the exact tree that will be compiled and committed.
        prevalidate_document(&document, self.limits)?;
        crate::unicode::with_width_profile(&width_profile, || {
            validate_document(&document, self.limits)
        })?;
        normalize_crlf_nodes(&mut document.roots);
        let node_count = crate::unicode::with_width_profile(&width_profile, || {
            validate_document(&document, self.limits)
        })?;
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(TerminalHostError::RevisionOverflow)?;
        let background = document.background;
        let root = compile_document(document);

        self.root = root;
        self.background = background;
        self.revision = revision;
        self.node_count = node_count;
        self.width_profile = width_profile;

        Ok(TerminalHostCommit {
            revision,
            node_count,
        })
    }

    /// Clear the complete buffer and render under the committed width profile.
    ///
    /// `pool` must own any non-global grapheme IDs already present in `buffer`.
    /// It is used for buffer cleanup and managed grapheme lifetime handling;
    /// process-global IDs continue to be routed to the process-global pool.
    pub fn render_to_buffer(
        &self,
        buffer: &mut OptimizedBuffer,
        pool: &mut GraphemePool,
        delta_time: f64,
    ) {
        crate::unicode::with_width_profile(&self.width_profile, || {
            buffer.clear_with_pool(pool, self.background);
            self.root.render_recursive(buffer, delta_time);
            buffer.drain_orphaned_graphemes(pool);
        });
    }

    /// Return the monotonically increasing committed revision.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Return whether the committed document has no nodes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.node_count == 0
    }

    /// Return the immutable width profile committed with the current document.
    #[must_use]
    pub const fn width_profile(&self) -> &WidthProfile {
        &self.width_profile
    }

    /// Atomically install the initial empty tree and black background.
    pub fn clear(&mut self) -> Result<TerminalHostCommit, TerminalHostError> {
        let revision = self
            .revision
            .checked_add(1)
            .ok_or(TerminalHostError::RevisionOverflow)?;
        let root = empty_root();
        let width_profile = WidthProfile::current()?;

        self.root = root;
        self.background = Rgba::BLACK;
        self.revision = revision;
        self.node_count = 0;
        self.width_profile = width_profile;

        Ok(TerminalHostCommit {
            revision,
            node_count: 0,
        })
    }

    fn empty(limits: TerminalHostLimits) -> Self {
        Self {
            limits,
            root: empty_root(),
            background: Rgba::BLACK,
            revision: 0,
            node_count: 0,
            width_profile: WidthProfile::new(crate::unicode::width_method()),
        }
    }
}

impl Default for TerminalHost {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) fn empty_root() -> RootRenderable {
    RootRenderable::new("terminal-host-root")
}

pub(super) fn compile_document(document: TerminalDocument) -> RootRenderable {
    let mut root = empty_root();
    for node in document.roots {
        root.add(compile_node(node));
    }
    root
}

pub(super) fn compile_node(node: TerminalNode) -> Box<dyn Renderable> {
    match node {
        TerminalNode::Box {
            id,
            mut options,
            mut box_options,
            children,
        } => {
            let effective_background = options.bg.or(box_options.background_color);
            options.bg = effective_background;
            box_options.background_color = effective_background;

            let mut renderable = BoxRenderable::new(id, options, box_options);
            for child in children {
                renderable.add(compile_node(child));
            }
            Box::new(renderable)
        }
        TerminalNode::Text {
            id,
            content,
            options,
        } => Box::new(TextRenderable::new(id, content, options)),
    }
}

pub(super) fn prevalidate_document(
    document: &TerminalDocument,
    limits: TerminalHostLimits,
) -> Result<(), TerminalHostError> {
    let mut node_count = 0;
    validate_untrusted_nodes(&document.roots, 1, limits, &mut node_count)
}

pub(super) fn normalize_crlf_nodes(nodes: &mut [TerminalNode]) {
    for node in nodes {
        match node {
            TerminalNode::Box { children, .. } => normalize_crlf_nodes(children),
            TerminalNode::Text { content, .. } => {
                if content.contains("\r\n") {
                    *content = content.replace("\r\n", "\n");
                }
            }
        }
    }
}

pub(super) fn validate_limits(limits: TerminalHostLimits) -> Result<(), TerminalHostError> {
    validate_usize_limit("max_nodes", limits.max_nodes, HARD_MAX_NODES)?;
    validate_usize_limit("max_depth", limits.max_depth, HARD_MAX_DEPTH)?;
    validate_usize_limit("max_text_bytes", limits.max_text_bytes, HARD_MAX_TEXT_BYTES)?;
    validate_usize_limit("max_id_bytes", limits.max_id_bytes, HARD_MAX_ID_BYTES)?;
    validate_usize_limit(
        "max_total_id_bytes",
        limits.max_total_id_bytes,
        HARD_MAX_TOTAL_ID_BYTES,
    )?;
    validate_usize_limit(
        "max_title_bytes",
        limits.max_title_bytes,
        HARD_MAX_TITLE_BYTES,
    )?;
    validate_usize_limit(
        "max_total_title_bytes",
        limits.max_total_title_bytes,
        HARD_MAX_TOTAL_TITLE_BYTES,
    )?;
    validate_u32_limit("max_coordinate", limits.max_coordinate, HARD_MAX_COORDINATE)?;
    validate_u32_limit("max_extent", limits.max_extent, HARD_MAX_EXTENT)?;
    validate_u64_limit(
        "max_render_work",
        limits.max_render_work,
        HARD_MAX_RENDER_WORK,
    )
}

pub(super) fn validate_usize_limit(
    field: &'static str,
    value: usize,
    hard_max: usize,
) -> Result<(), TerminalHostError> {
    let hard_max = u64::try_from(hard_max).map_err(|_| TerminalHostError::InvalidLimits {
        field,
        value: u64::MAX,
        hard_max: u64::MAX,
    })?;
    let value = u64::try_from(value).map_err(|_| TerminalHostError::InvalidLimits {
        field,
        value: u64::MAX,
        hard_max,
    })?;
    validate_u64_limit(field, value, hard_max)
}

pub(super) fn validate_u32_limit(
    field: &'static str,
    value: u32,
    hard_max: u32,
) -> Result<(), TerminalHostError> {
    validate_u64_limit(field, u64::from(value), u64::from(hard_max))
}

pub(super) fn validate_u64_limit(
    field: &'static str,
    value: u64,
    hard_max: u64,
) -> Result<(), TerminalHostError> {
    if value == 0 || value > hard_max {
        return Err(TerminalHostError::InvalidLimits {
            field,
            value,
            hard_max,
        });
    }
    Ok(())
}

pub(super) fn validate_document(
    document: &TerminalDocument,
    limits: TerminalHostLimits,
) -> Result<usize, TerminalHostError> {
    validate_color("background", document.background)?;

    let mut state = ValidationState::new(limits);
    for node in &document.roots {
        state.validate_node(node, 1)?;
    }
    Ok(state.node_count)
}

pub(super) fn validate_untrusted_nodes(
    nodes: &[TerminalNode],
    depth: usize,
    limits: TerminalHostLimits,
    node_count: &mut usize,
) -> Result<(), TerminalHostError> {
    if !nodes.is_empty() && depth > limits.max_depth {
        return Err(TerminalHostError::DepthLimitExceeded {
            depth,
            max: limits.max_depth,
        });
    }
    for node in nodes {
        *node_count = node_count
            .checked_add(1)
            .ok_or(TerminalHostError::NodeLimitExceeded {
                count: usize::MAX,
                max: limits.max_nodes,
            })?;
        if *node_count > limits.max_nodes {
            return Err(TerminalHostError::NodeLimitExceeded {
                count: *node_count,
                max: limits.max_nodes,
            });
        }

        match node {
            TerminalNode::Box {
                id,
                box_options,
                children,
                ..
            } => {
                validate_safe_text("id", id, false)?;
                if let Some(title) = &box_options.title {
                    validate_safe_text("title", title, false)?;
                }
                let child_depth =
                    depth
                        .checked_add(1)
                        .ok_or(TerminalHostError::DepthLimitExceeded {
                            depth: usize::MAX,
                            max: limits.max_depth,
                        })?;
                validate_untrusted_nodes(children, child_depth, limits, node_count)?;
            }
            TerminalNode::Text { id, content, .. } => {
                validate_safe_text("id", id, false)?;
                validate_safe_text("text", content, true)?;
            }
        }
    }
    Ok(())
}

pub(super) fn validate_safe_text(
    field: &'static str,
    value: &str,
    allow_line_controls: bool,
) -> Result<(), TerminalHostError> {
    for (char_index, character) in value.chars().enumerate() {
        let allowed_line_control = allow_line_controls && matches!(character, '\n' | '\r');
        if (character.is_control() && !allowed_line_control) || is_bidi_control(character) {
            return Err(TerminalHostError::UnsafeText { field, char_index });
        }
    }
    Ok(())
}

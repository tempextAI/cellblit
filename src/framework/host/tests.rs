use std::collections::HashSet;

use super::implementation::{
    prevalidate_document, validate_document, validate_limits, validate_safe_text,
    validate_u32_limit, validate_u64_limit, validate_untrusted_nodes, validate_usize_limit,
};
use super::validation::{
    ValidationState, box_render_work, checked_rendered_cluster_width, checked_text_cluster_width,
    checked_unicode_width, profiled_text_work, validate_border_glyph_widths, validate_box_geometry,
    validate_box_options, validate_color, validate_common_options, validate_edge, validate_extent,
    validate_start, validate_text_geometry, validate_text_options,
};
use super::*;

use crate::buffer::OptimizedBuffer;
use crate::cell::{CellContent, GraphemeId};
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::retained::{BoxBorderStyle, BoxWidgetOptions, PositionMode, RenderableOptions};
use crate::style::Style;
use crate::unicode::{WidthProfile, WidthProfileError};

const HOST_PROFILE_CHILD: &str = "GENESIS_HOST_PROFILE_CAPTURE_CHILD";
const HOST_PROFILE_MARKER: &str = "GENESIS_HOST_PROFILE_CAPTURE_MARKER";

/// The libtest path of the test `name` in `module`, for a child process that
/// reruns one test with `--exact`. Pass `module_path!()`, so the path follows
/// the test when its module moves.
fn test_path(module: &str, name: &str) -> String {
    let module = module.split_once("::").map_or(module, |(_, rest)| rest);
    format!("{module}::{name}")
}

fn document(roots: Vec<TerminalNode>, background: Rgba) -> TerminalDocument {
    TerminalDocument { roots, background }
}

fn text(id: impl Into<String>, content: impl Into<String>) -> TerminalNode {
    TerminalNode::Text {
        id: id.into(),
        content: content.into(),
        options: RenderableOptions::default(),
    }
}

fn text_with_options(
    id: impl Into<String>,
    content: impl Into<String>,
    options: RenderableOptions,
) -> TerminalNode {
    TerminalNode::Text {
        id: id.into(),
        content: content.into(),
        options,
    }
}

fn box_node(
    id: impl Into<String>,
    options: RenderableOptions,
    box_options: BoxWidgetOptions,
    children: Vec<TerminalNode>,
) -> TerminalNode {
    TerminalNode::Box {
        id: id.into(),
        options,
        box_options,
        children,
    }
}

fn test_profile() -> WidthProfile {
    WidthProfile::new(crate::unicode::WidthMethod::WcWidth)
}

fn replace(
    host: &mut TerminalHost,
    candidate: TerminalDocument,
) -> Result<TerminalHostCommit, TerminalHostError> {
    host.replace_document_with_profile(candidate, test_profile())
}

fn replace_with_limits(
    limits: TerminalHostLimits,
    candidate: TerminalDocument,
) -> Result<TerminalHostCommit, TerminalHostError> {
    match TerminalHost::try_with_limits(limits) {
        Ok(mut host) => host.replace_document_with_profile(candidate, test_profile()),
        Err(error) => Err(error),
    }
}

fn replace_with_limits_and_profile(
    limits: TerminalHostLimits,
    candidate: TerminalDocument,
    profile: WidthProfile,
) -> Result<TerminalHostCommit, TerminalHostError> {
    match TerminalHost::try_with_limits(limits) {
        Ok(mut host) => host.replace_document_with_profile(candidate, profile),
        Err(error) => Err(error),
    }
}

fn content_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<CellContent> {
    buffer.get(x, y).map(|cell| cell.content)
}

fn resolved_grapheme_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<String> {
    let CellContent::Grapheme(id) = content_at(buffer, x, y)? else {
        return None;
    };
    let pool = GraphemePool::new();
    crate::grapheme_pool::resolve_managed(&pool, id).map(std::borrow::Cow::into_owned)
}

fn render(host: &TerminalHost, buffer: &mut OptimizedBuffer) {
    let mut pool = GraphemePool::new();
    host.render_to_buffer(buffer, &mut pool, 0.0);
}

mod document;
mod grapheme_lifetime;
mod options_validation;
mod rendering;
mod text_validation;
mod width_profiles;

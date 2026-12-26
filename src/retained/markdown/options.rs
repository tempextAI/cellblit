#![allow(clippy::too_long_first_doc_paragraph)]
use super::{MarkdownRenderNode, MarkdownStyle, MarkdownTableOptions, RenderableOptions};

/// Mirrors upstream `MarkdownOptions`. Upstream's `syntaxStyle` is a
/// tree-sitter theme; this crate styles markdown with [`MarkdownStyle`] and
/// highlights fenced code with its own tokenizers, so [`style`](Self::style)
/// stands in for both.
#[derive(Clone, Debug, Default)]
pub struct MarkdownOptions {
    /// The document.
    pub content: String,
    /// Colors, the list bullet, the rule character, and the body margin.
    pub style: MarkdownStyle,
    /// Whether more content is still expected. See
    /// [`MarkdownRenderable::append_content`](super::MarkdownRenderable::append_content).
    pub streaming: bool,
    /// Whether markdown syntax markers are hidden.
    ///
    /// When `true`, task-list items draw concealed task boxes (`☐` / `☑` by
    /// default, or custom [`TaskMarkers`](crate::markdown::TaskMarkers) set
    /// via [`MarkdownRenderable::set_task_markers`](super::MarkdownRenderable::set_task_markers)).
    /// When `false`, task items show source `[ ]` / `[x]` text and
    /// `task_markers` has no effect. Default: `false`.
    pub conceal: bool,
    /// Whether code-block syntax markers are concealed (upstream `concealCode`).
    /// Carried on the renderable and exposed to render-node hooks via
    /// [`RenderNodeContext::conceal_code`](crate::retained::RenderNodeContext::conceal_code).
    /// Default: `false`.
    pub conceal_code: bool,
    /// Optional callback that can replace top-level markdown blocks with
    /// retained renderables.
    ///
    /// The hook runs only in a retained render pass:
    /// [`CliRenderer`](crate::retained::CliRenderer) calls
    /// [`Renderable::on_lifecycle_pass_with_context`](crate::retained::Renderable::on_lifecycle_pass_with_context) before it draws, and that
    /// is where blocks are offered to the hook and hosted. A widget drawn some
    /// other way, such as `render_recursive` straight into a buffer, never
    /// calls the hook and shows every block in its default form.
    pub render_node: Option<MarkdownRenderNode>,
    /// Layout options passed to the flat renderer, such as `block_spacing`.
    /// The default keeps the compact layout of earlier versions; upstream
    /// separates blocks with one blank row, which `block_spacing: true`
    /// gives.
    pub layout: crate::markdown::MarkdownOptions,
    /// Options for tables drawn inside the document (upstream `tableOptions`).
    /// Unset fields keep the renderer's default table behavior.
    pub table_options: MarkdownTableOptions,
    /// Whether every top-level block is hosted as its own child when no
    /// [`render_node`](Self::render_node) hook is set (upstream
    /// `internalBlockMode`). Default: `false`.
    pub block_children: bool,
    /// Position, size, and visibility in the tree.
    pub renderable: RenderableOptions,
}

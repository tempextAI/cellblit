//! Caller-supplied rendering of top-level markdown blocks.

use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::rc::Rc;

use crate::retained::markdown_table_options::MarkdownTableOptions;
use crate::retained::{RenderContext, Renderable, RenderableHandle};

/// The top-level markdown block represented by a [`MarkdownToken`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkdownTokenKind {
    /// A paragraph, or a run of adjacent ordinary blocks when the renderer merges them into one token.
    Paragraph,
    /// An ATX or setext heading.
    Heading,
    /// A block quote.
    BlockQuote,
    /// A fenced or indented code block; `lang` holds a fenced block's info string.
    Code,
    /// An ordered or unordered list.
    List,
    /// A table.
    Table,
    /// A thematic break such as `---`.
    HorizontalRule,
    /// A raw HTML block.
    Html,
    /// Any other top-level block kind.
    Other,
    /// A paragraph whose only content is display math. `text` holds the math
    /// source. Produced only when `layout.math` is on.
    Math,
}

/// One math span found in a top-level markdown block.
///
/// Math reaches render-node hooks only when `layout.math` is on.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkdownMath {
    /// `true` for display math (`$$...$$`), `false` for inline math (`$...$`).
    pub display: bool,
    /// The math source without its `$` delimiters.
    pub source: String,
}

/// An owned top-level markdown block offered to a render-node hook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownToken {
    /// Kind of top-level block this token holds.
    pub kind: MarkdownTokenKind,
    /// Source text for the whole block, including fences for code blocks.
    pub raw: String,
    /// A fenced code block's info string. `None` for other blocks and
    /// indented code.
    pub lang: Option<String>,
    /// Code without fences or a trailing newline. Empty for other blocks.
    pub text: String,
    /// Math spans in this block, in source order. Empty unless `layout.math`
    /// is on.
    pub math: Vec<MarkdownMath>,
    pub(crate) source: Range<usize>,
}

type DefaultRender<'a> = dyn FnMut() -> Box<dyn Renderable> + 'a;

/// State available while a markdown hook renders one block.
pub struct RenderNodeContext<'a> {
    conceal: bool,
    conceal_code: bool,
    table_options: MarkdownTableOptions,
    render_context: &'a mut RenderContext,
    block_id: String,
    default_render: Box<DefaultRender<'a>>,
    default_handle: Option<RenderableHandle>,
}

impl<'a> RenderNodeContext<'a> {
    pub(crate) fn new(
        conceal: bool,
        render_context: &'a mut RenderContext,
        block_id: String,
        default_render: impl FnMut() -> Box<dyn Renderable> + 'a,
    ) -> Self {
        Self {
            conceal,
            conceal_code: false,
            table_options: MarkdownTableOptions::default(),
            render_context,
            block_id,
            default_render: Box::new(default_render),
            default_handle: None,
        }
    }

    /// Whether markdown syntax markers are concealed.
    #[must_use]
    pub const fn conceal(&self) -> bool {
        self.conceal
    }

    /// Fill the values the hook reads from the markdown renderable:
    /// [`conceal_code`](Self::conceal_code) and
    /// [`table_options`](Self::table_options).
    pub(crate) fn with_renderable_values(
        mut self,
        conceal_code: bool,
        table_options: MarkdownTableOptions,
    ) -> Self {
        self.conceal_code = conceal_code;
        self.table_options = table_options;
        self
    }

    /// Whether the markdown renderable asks for code-block syntax markers to
    /// be concealed: its
    /// [`conceal_code`](super::MarkdownRenderable::conceal_code) flag
    /// (upstream `RenderNodeContext.concealCode`). Carried, not applied.
    #[must_use]
    pub const fn conceal_code(&self) -> bool {
        self.conceal_code
    }

    /// The markdown renderable's table options: its
    /// [`table_options`](super::MarkdownRenderable::table_options)
    /// (upstream `RenderNodeContext.tableOptions`).
    #[must_use]
    pub const fn table_options(&self) -> &MarkdownTableOptions {
        &self.table_options
    }

    /// The retained renderer context for this pass.
    pub const fn render_context(&mut self) -> &mut RenderContext {
        self.render_context
    }

    /// Stable ID assigned to this block position.
    #[must_use]
    pub fn block_id(&self) -> &str {
        &self.block_id
    }

    /// Build the normal renderable for this token.
    ///
    /// Returning this same renderable from the hook asks the markdown widget to
    /// keep its ordinary flat rendering for the block.
    pub fn default_render(&mut self) -> Option<Box<dyn Renderable>> {
        let renderable = (self.default_render)();
        self.default_handle = Some(renderable.handle());
        Some(renderable)
    }

    pub(crate) const fn default_handle(&self) -> Option<RenderableHandle> {
        self.default_handle
    }
}

impl fmt::Debug for RenderNodeContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderNodeContext")
            .field("conceal", &self.conceal)
            .field("conceal_code", &self.conceal_code)
            .field("table_options", &self.table_options)
            .field("block_id", &self.block_id)
            .field("default_handle", &self.default_handle)
            .finish_non_exhaustive()
    }
}

type RenderNodeFn =
    dyn for<'a> Fn(&MarkdownToken, &mut RenderNodeContext<'a>) -> Option<Box<dyn Renderable>>;

/// Cloneable callback used by [`MarkdownRenderable`](super::MarkdownRenderable).
///
/// One node can hold several hooks joined with [`chain`](Self::chain).
#[derive(Clone)]
pub struct MarkdownRenderNode {
    /// The hooks in call order. Never empty; a node that is not a chain has
    /// one.
    members: Rc<[RenderNodeMember]>,
}

/// One hook in a [`MarkdownRenderNode`] and the blocks it is offered.
#[derive(Clone)]
struct RenderNodeMember {
    callback: Rc<RenderNodeFn>,
    scope: RenderNodeScope,
}

/// The blocks a render-node hook is offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenderNodeScope {
    All,
    CodeBlocks,
    Math,
}

impl RenderNodeScope {
    /// Whether a hook with this scope is offered `token`.
    fn accepts(self, token: &MarkdownToken) -> bool {
        match self {
            Self::All => true,
            Self::CodeBlocks => token.kind == MarkdownTokenKind::Code,
            Self::Math => token.kind == MarkdownTokenKind::Math,
        }
    }
}

impl MarkdownRenderNode {
    /// Create a hook that receives every non-space top-level block.
    #[must_use]
    pub fn new(
        callback: impl for<'a> Fn(
            &MarkdownToken,
            &mut RenderNodeContext<'a>,
        ) -> Option<Box<dyn Renderable>>
        + 'static,
    ) -> Self {
        Self::single(Rc::new(callback), RenderNodeScope::All)
    }

    fn single(callback: Rc<RenderNodeFn>, scope: RenderNodeScope) -> Self {
        Self {
            members: Rc::new([RenderNodeMember { callback, scope }]),
        }
    }

    pub(crate) fn code_block_only(callback: Rc<RenderNodeFn>) -> Self {
        Self::single(callback, RenderNodeScope::CodeBlocks)
    }

    pub(crate) fn math_only(callback: Rc<RenderNodeFn>) -> Self {
        Self::single(callback, RenderNodeScope::Math)
    }

    /// Join `next` after this node, so one
    /// [`render_node`](super::MarkdownOptions::render_node) slot holds both,
    /// for example a math hook and a code-block hook.
    ///
    /// Each hook is offered only the blocks it would be offered alone. The
    /// hooks are called in chain order and the first one that returns a
    /// renderable wins; a renderable from
    /// [`default_render`](RenderNodeContext::default_render) counts, and keeps
    /// the block flat. A hook that returns `None` passes the block to the
    /// next one. A chain of code-block and math hooks still merges ordinary
    /// blocks into runs, as each of those hooks does alone; a chain that holds
    /// a [`new`](Self::new) hook is offered every block.
    ///
    /// Two chains are the same hook when their members are the same hooks in
    /// the same order, so a chain rebuilt from clones of the same members
    /// keeps the blocks it already hosts.
    #[must_use]
    pub fn chain(self, next: Self) -> Self {
        let nodes = [self, next];
        let members = nodes.iter().flat_map(|node| node.members.iter());
        Self {
            members: members.cloned().collect(),
        }
    }

    pub(crate) fn call(
        &self,
        token: &MarkdownToken,
        context: &mut RenderNodeContext<'_>,
    ) -> Option<Box<dyn Renderable>> {
        self.members
            .iter()
            .filter(|member| member.scope.accepts(token))
            .find_map(|member| (member.callback)(token, context))
    }

    /// Whether every hook is offered only code blocks or display math, so the
    /// widget merges ordinary blocks into runs.
    pub(crate) fn is_scoped(&self) -> bool {
        self.members
            .iter()
            .all(|member| member.scope != RenderNodeScope::All)
    }

    /// Whether any hook in this node is offered `token`.
    pub(crate) fn accepts(&self, token: &MarkdownToken) -> bool {
        self.members
            .iter()
            .any(|member| member.scope.accepts(token))
    }

    pub(crate) fn same_callback(&self, other: &Self) -> bool {
        self.members.len() == other.members.len()
            && (self.members.iter().zip(other.members.iter())).all(|(this, that)| {
                this.scope == that.scope && Rc::ptr_eq(&this.callback, &that.callback)
            })
    }
}

impl fmt::Debug for MarkdownRenderNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scopes: Vec<_> = self.members.iter().map(|member| member.scope).collect();
        f.debug_struct("MarkdownRenderNode")
            .field("scopes", &scopes)
            .finish_non_exhaustive()
    }
}

/// Code-block callback implementation.
pub type MarkdownCodeBlockCallback =
    dyn for<'a> Fn(&MarkdownToken, &mut RenderNodeContext<'a>) -> Option<Box<dyn Renderable>>;

/// Callback for one normalized fenced-code language.
pub type MarkdownCodeBlockRenderer = Rc<MarkdownCodeBlockCallback>;

/// Build a code-only markdown hook keyed by normalized fence language.
#[must_use]
pub fn create_markdown_code_block_renderer<I, K>(renderers: I) -> MarkdownRenderNode
where
    I: IntoIterator<Item = (K, MarkdownCodeBlockRenderer)>,
    K: Into<String>,
{
    let renderers: HashMap<String, MarkdownCodeBlockRenderer> = renderers
        .into_iter()
        .filter_map(|(language, renderer)| {
            info_string_to_filetype(&language.into()).map(|language| (language, renderer))
        })
        .collect();
    let callback: Rc<RenderNodeFn> = Rc::new(move |token, context| {
        if token.kind != MarkdownTokenKind::Code {
            return None;
        }
        let language = info_string_to_filetype(token.lang.as_deref().unwrap_or_default())?;
        renderers
            .get(&language)
            .and_then(|renderer| renderer(token, context))
    });
    MarkdownRenderNode::code_block_only(callback)
}

/// Display-math callback implementation.
pub type MarkdownMathCallback =
    dyn for<'a> Fn(&MarkdownMath, &mut RenderNodeContext<'a>) -> Option<Box<dyn Renderable>>;

/// Callback for one display-math block.
pub type MarkdownMathRenderer = Rc<MarkdownMathCallback>;

/// Build a markdown hook that replaces display-math blocks only.
///
/// Math reaches the hook only when `layout.math` is on. Returning `None`
/// keeps the ordinary rendering for that block.
#[must_use]
pub fn create_markdown_math_renderer(renderer: MarkdownMathRenderer) -> MarkdownRenderNode {
    let callback: Rc<RenderNodeFn> = Rc::new(move |token, context| {
        if token.kind != MarkdownTokenKind::Math {
            return None;
        }
        let math = token.math.iter().find(|math| math.display)?;
        renderer(math, context)
    });
    MarkdownRenderNode::math_only(callback)
}

/// Normalize the common fence labels used by Genesis consumers.
fn info_string_to_filetype(info: &str) -> Option<String> {
    let token = info.split_whitespace().next()?.trim_start_matches('.');
    if token.is_empty() {
        return None;
    }
    let token = token.to_ascii_lowercase();
    let normalized = match token.as_str() {
        "rs" => "rust",
        "js" | "cjs" | "mjs" => "javascript",
        "jsx" => "javascriptreact",
        "ts" | "cts" | "mts" => "typescript",
        "tsx" | "ctsx" | "mtsx" => "typescriptreact",
        "py" | "pyi" => "python",
        "sh" | "bash" | "zsh" | "ksh" => "bash",
        "md" | "mdown" | "mkd" => "markdown",
        "yml" => "yaml",
        other => other,
    };
    Some(normalized.to_owned())
}

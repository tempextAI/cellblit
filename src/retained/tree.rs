//! Plain-text outline of a retained renderable tree, for debugging.

use std::collections::VecDeque;

use super::base::Renderable;

/// The depth bound upstream `visualizeRenderableTree` uses when the caller
/// passes none.
pub const DEFAULT_TREE_MAX_DEPTH: usize = 10;

/// Describe `renderable` and its descendants as an indented outline of IDs.
///
/// The text is the text upstream `visualizeRenderableTree` (`utils.ts:55`)
/// passes to `console.log`: a `Renderable Tree:` heading, then one line per
/// node in depth-first order, joined by `\n` with no newline at the end. As
/// upstream does, the root's children are indented by four spaces:
///
/// ```text
/// Renderable Tree:
/// top
///     ├── a
///     │   ├── a1
///     │   └── a2
///     │       └── a2x
///     ├── b
///     │   └── b1
///     └── c
/// ```
///
/// A node at depth `max_depth` (the root is at depth 0) is written with
/// ` ... (max depth reached)` after its ID, and its children are not
/// visited. Pass [`DEFAULT_TREE_MAX_DEPTH`] for upstream's default. IDs are
/// written as they are, without escaping.
///
/// Upstream prints the text; this returns it, because a library must not
/// write to a terminal that a renderer may own.
#[must_use]
pub fn visualize_renderable_tree(renderable: &dyn Renderable, max_depth: usize) -> String {
    let mut text = String::from("Renderable Tree:");
    // Each entry is a node still to write, the indent its own children
    // extend, whether it is the last child of its parent, and its depth.
    // Siblings are pushed in reverse so they come off the stack in order.
    let mut pending: VecDeque<(&dyn Renderable, String, bool, usize)> =
        VecDeque::from([(renderable, String::new(), true, 0)]);
    while let Some((node, indent, is_last, depth)) = pending.pop_back() {
        text.push('\n');
        if depth > 0 {
            text.push_str(&indent);
            text.push_str(if is_last { "└── " } else { "├── " });
        }
        text.push_str(node.id());
        if depth >= max_depth {
            text.push_str(" ... (max depth reached)");
            continue;
        }
        let child_indent = format!("{indent}{}", if is_last { "    " } else { "│   " });
        let children = node.children();
        for (index, child) in children.iter().enumerate().rev() {
            let child_is_last = index + 1 == children.len();
            pending.push_back((
                child.as_ref(),
                child_indent.clone(),
                child_is_last,
                depth + 1,
            ));
        }
    }
    text
}

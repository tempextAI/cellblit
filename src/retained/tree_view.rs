//! Virtualized collapsible `TreeViewRenderable` with branch connectors and width-elided breadcrumbs.

use std::collections::{HashSet, VecDeque};

use unicode_width::UnicodeWidthStr;

use crate::buffer::{
    OptimizedBuffer, VerticalScrollbarState, VerticalScrollbarStyle, draw_vertical_scrollbar,
};
use crate::color::Rgba;
use crate::input::{KeyCode, KeyEvent};
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::style::Style;

/// Branch connector glyph set for [`TreeViewRenderable`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TreeGuideCharset {
    /// Box-drawing UTF-8 guides (`├──`, `└──`, `│  `).
    #[default]
    Utf8,
    /// Pure ASCII guides (`|--`, `\--`, `|  `).
    Ascii,
}

/// One node in a [`TreeViewRenderable`] arena.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    /// Stable node identifier.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Parent arena index, or `None` for roots.
    pub parent: Option<usize>,
    /// Ordered child arena indices.
    pub children: Vec<usize>,
}

impl TreeNode {
    /// Create a node with no children.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, parent: Option<usize>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            parent,
            children: Vec::new(),
        }
    }
}

/// One flattened visible row of a [`TreeViewRenderable`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleTreeRow {
    /// Index into the node arena.
    pub node_index: usize,
    /// Nesting depth (`0` for roots).
    pub depth: u32,
    /// Whether this node is the last child of its parent.
    pub is_last_sibling: bool,
}

/// Configuration options for [`TreeViewRenderable`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct TreeViewOptions {
    /// Shared retained geometry and visibility options.
    pub renderable: RenderableOptions,
    /// Arena of tree nodes.
    pub nodes: Vec<TreeNode>,
    /// Top-level root indices into `nodes`.
    pub roots: Vec<usize>,
    /// UTF-8 or ASCII branch guide glyphs.
    pub charset: TreeGuideCharset,
    /// Whether row 0 displays the width-elided ancestor breadcrumb path.
    pub show_breadcrumb: bool,
    /// Background color.
    pub background_color: Rgba,
    /// Normal label foreground color.
    pub text_color: Rgba,
    /// Branch guide foreground color.
    pub guide_color: Rgba,
    /// Breadcrumb foreground color.
    pub breadcrumb_color: Rgba,
    /// Selected row foreground color.
    pub selected_color: Rgba,
    /// Selected row background color.
    pub selected_background_color: Rgba,
}

impl Default for TreeViewOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            nodes: Vec::new(),
            roots: Vec::new(),
            charset: TreeGuideCharset::Utf8,
            show_breadcrumb: true,
            background_color: Rgba::from_rgb_hex(0x161822),
            text_color: Rgba::from_rgb_hex(0xD8DEF6),
            guide_color: Rgba::from_rgb_hex(0x3B4261),
            breadcrumb_color: Rgba::from_rgb_hex(0x7F88AE),
            selected_color: Rgba::from_rgb_hex(0x7AA2F7),
            selected_background_color: Rgba::from_rgb_hex(0x2B314A),
        }
    }
}

impl TreeViewOptions {
    /// Create tree view options from an arena and root indices.
    #[must_use]
    pub fn new(nodes: Vec<TreeNode>, roots: Vec<usize>) -> Self {
        Self {
            nodes,
            roots,
            ..Self::default()
        }
    }

    /// Set the guide charset.
    #[must_use]
    pub const fn with_charset(mut self, charset: TreeGuideCharset) -> Self {
        self.charset = charset;
        self
    }

    /// Set whether to display the breadcrumb header row.
    #[must_use]
    pub const fn with_show_breadcrumb(mut self, show: bool) -> Self {
        self.show_breadcrumb = show;
        self
    }
}

/// Virtualized collapsible tree widget with branch connectors and width-elided breadcrumbs.
#[derive(Debug)]
pub struct TreeViewRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: TreeViewOptions,
    collapsed: HashSet<usize>,
    selected_row: usize,
    scroll_offset: usize,
}

impl TreeViewRenderable {
    /// Create a new [`TreeViewRenderable`].
    #[must_use]
    pub fn new(options: TreeViewOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        Self {
            state,
            options,
            collapsed: HashSet::new(),
            selected_row: 0,
            scroll_offset: 0,
        }
    }

    /// Return flattened visible rows honoring collapsed subtrees.
    #[must_use]
    pub fn visible_rows(&self) -> Vec<VisibleTreeRow> {
        let mut out = Vec::new();
        let mut stack: VecDeque<(usize, u32, bool)> = VecDeque::new();
        let root_count = self.options.roots.len();
        for (i, &root) in self.options.roots.iter().enumerate().rev() {
            stack.push_back((root, 0, i + 1 == root_count));
        }

        let max_nodes = self.options.nodes.len().saturating_add(1);
        while let Some((node_idx, depth, is_last)) = stack.pop_back() {
            if out.len() >= max_nodes {
                break;
            }
            let Some(node) = self.options.nodes.get(node_idx) else {
                continue;
            };
            out.push(VisibleTreeRow {
                node_index: node_idx,
                depth,
                is_last_sibling: is_last,
            });
            if !self.collapsed.contains(&node_idx) {
                let child_count = node.children.len();
                for (i, &child) in node.children.iter().enumerate().rev() {
                    stack.push_back((child, depth.saturating_add(1), i + 1 == child_count));
                }
            }
        }
        out
    }

    /// Return the currently selected visible row index.
    #[must_use]
    pub const fn selected_row(&self) -> usize {
        self.selected_row
    }

    /// Return the arena index of the currently selected node, if any.
    #[must_use]
    pub fn selected_node(&self) -> Option<usize> {
        self.visible_rows()
            .get(self.selected_row)
            .map(|r| r.node_index)
    }

    /// Return whether `node_index` is currently collapsed.
    #[must_use]
    pub fn is_collapsed(&self, node_index: usize) -> bool {
        self.collapsed.contains(&node_index)
    }

    /// Collapse the selected node (or jump to its parent if already collapsed/leaf).
    pub fn collapse_selected(&mut self) -> bool {
        let Some(node_idx) = self.selected_node() else {
            return false;
        };
        let Some(node) = self.options.nodes.get(node_idx) else {
            return false;
        };
        if !node.children.is_empty() && !self.collapsed.contains(&node_idx) {
            self.collapsed.insert(node_idx);
            self.clamp_selection();
            self.mark_dirty();
            return true;
        }
        if let Some(parent_idx) = node.parent {
            let rows = self.visible_rows();
            if let Some(pos) = rows.iter().position(|r| r.node_index == parent_idx) {
                self.selected_row = pos;
                self.mark_dirty();
                return true;
            }
        }
        false
    }

    /// Expand the selected node if collapsed.
    pub fn expand_selected(&mut self) -> bool {
        let Some(node_idx) = self.selected_node() else {
            return false;
        };
        if self.collapsed.remove(&node_idx) {
            self.mark_dirty();
            true
        } else {
            false
        }
    }

    /// Toggle collapse state of the selected node. Returns `false` if selected node has no children.
    pub fn toggle_selected(&mut self) -> bool {
        let Some(node_idx) = self.selected_node() else {
            return false;
        };
        let has_children = self
            .options
            .nodes
            .get(node_idx)
            .is_some_and(|n| !n.children.is_empty());
        if !has_children {
            return false;
        }
        if self.collapsed.contains(&node_idx) {
            self.collapsed.remove(&node_idx);
        } else {
            self.collapsed.insert(node_idx);
            self.clamp_selection();
        }
        self.mark_dirty();
        true
    }

    /// Move selection up by one visible row.
    pub fn move_up(&mut self) -> bool {
        if self.selected_row == 0 {
            return false;
        }
        self.selected_row -= 1;
        if self.selected_row < self.scroll_offset {
            self.scroll_offset = self.selected_row;
        }
        self.mark_dirty();
        true
    }

    /// Move selection down by one visible row.
    pub fn move_down(&mut self) -> bool {
        let count = self.visible_rows().len();
        if count == 0 || self.selected_row + 1 >= count {
            return false;
        }
        self.selected_row += 1;
        self.mark_dirty();
        true
    }

    /// Format the ancestor breadcrumb path for the selected node, eliding leading segments to fit `max_width`.
    #[must_use]
    pub fn breadcrumb_path(&self, max_width: u32) -> String {
        if max_width == 0 {
            return String::new();
        }
        let Some(mut cur) = self.selected_node() else {
            return String::new();
        };
        let max_hops = self.options.nodes.len();
        let mut chain = Vec::with_capacity(max_hops.min(32));
        for _ in 0..max_hops {
            let Some(node) = self.options.nodes.get(cur) else {
                break;
            };
            chain.push(node.label.as_str());
            match node.parent {
                Some(p) => cur = p,
                None => break,
            }
        }
        chain.reverse();
        let full = chain.join(" > ");
        let full_w = u32::try_from(UnicodeWidthStr::width(full.as_str())).unwrap_or(u32::MAX);
        if full_w <= max_width {
            return full;
        }

        // Keep as many trailing segments as fit with leading `… > `.
        let mut kept: Vec<&str> = Vec::new();
        for &seg in chain.iter().rev() {
            let mut candidate = String::from("… > ");
            for (i, item) in std::iter::once(&seg).chain(kept.iter().rev()).enumerate() {
                if i > 0 {
                    candidate.push_str(" > ");
                }
                candidate.push_str(item);
            }
            let w = u32::try_from(UnicodeWidthStr::width(candidate.as_str())).unwrap_or(u32::MAX);
            if w <= max_width {
                kept.push(seg);
            } else {
                break;
            }
        }
        if !kept.is_empty() {
            kept.reverse();
            return format!("… > {}", kept.join(" > "));
        }
        let tail = chain.last().copied().unwrap_or("");
        let avail = max_width.saturating_sub(1) as usize;
        let clipped: String = tail.chars().take(avail).collect();
        format!("…{clipped}")
    }

    /// Handle tree keyboard navigation (`Up`/`Down`/`j`/`k`/`Left`/`Right`/`h`/`l`/`Enter`/`Space`).
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_up(),
            KeyCode::Down | KeyCode::Char('j') => self.move_down(),
            KeyCode::Left | KeyCode::Char('h') => self.collapse_selected(),
            KeyCode::Right | KeyCode::Char('l') => self.expand_selected(),
            KeyCode::Enter | KeyCode::Char(' ') => self.toggle_selected(),
            _ => false,
        }
    }

    /// Render the tree and optional breadcrumb inside `area`.
    pub fn render_at(&self, buffer: &mut OptimizedBuffer, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        buffer.fill_rect(
            area.x,
            area.y,
            area.width,
            area.height,
            self.options.background_color,
        );

        let (list_y, list_h) = if self.options.show_breadcrumb {
            let bc = self.breadcrumb_path(area.width);
            buffer.draw_text(
                area.x,
                area.y,
                &bc,
                Style::fg(self.options.breadcrumb_color).with_bg(self.options.background_color),
            );
            (area.y.saturating_add(1), area.height.saturating_sub(1))
        } else {
            (area.y, area.height)
        };
        if list_h == 0 {
            return;
        }

        let rows = self.visible_rows();
        let viewport_rows = list_h as usize;
        let scroll = if self.selected_row >= self.scroll_offset.saturating_add(viewport_rows) {
            self.selected_row + 1 - viewport_rows
        } else {
            self.scroll_offset.min(self.selected_row)
        };
        let needs_scrollbar = rows.len() > viewport_rows && area.width > 2;
        let row_w = if needs_scrollbar {
            area.width.saturating_sub(1)
        } else {
            area.width
        };

        let (branch, last_branch, pipe, space) = match self.options.charset {
            TreeGuideCharset::Utf8 => ("├── ", "└── ", "│   ", "    "),
            TreeGuideCharset::Ascii => ("|-- ", "\\-- ", "|   ", "    "),
        };

        for (vis_idx, row) in rows.iter().skip(scroll).take(viewport_rows).enumerate() {
            let Some(node) = self.options.nodes.get(row.node_index) else {
                continue;
            };
            let abs_idx = scroll + vis_idx;
            let y = list_y.saturating_add(u32::try_from(vis_idx).unwrap_or(u32::MAX));
            let selected = abs_idx == self.selected_row;
            let bg = if selected {
                self.options.selected_background_color
            } else {
                self.options.background_color
            };
            let fg = if selected {
                self.options.selected_color
            } else {
                self.options.text_color
            };
            buffer.fill_rect(area.x, y, row_w, 1, bg);

            let mut prefix = String::new();
            if row.depth > 0 {
                for _ in 0..row.depth.saturating_sub(1) {
                    prefix.push_str(if row.is_last_sibling { space } else { pipe });
                }
                prefix.push_str(if row.is_last_sibling {
                    last_branch
                } else {
                    branch
                });
            }
            let marker = if node.children.is_empty() {
                ""
            } else if self.collapsed.contains(&row.node_index) {
                "[+] "
            } else {
                "[-] "
            };

            let clipped_prefix: String = prefix.chars().take(row_w as usize).collect();
            let prefix_w =
                u32::try_from(UnicodeWidthStr::width(clipped_prefix.as_str())).unwrap_or(0);
            buffer.draw_text(
                area.x,
                y,
                &clipped_prefix,
                Style::fg(self.options.guide_color).with_bg(bg),
            );

            let label_budget = row_w.saturating_sub(prefix_w) as usize;
            let label_text: String = format!("{marker}{}", node.label)
                .chars()
                .take(label_budget)
                .collect();
            let label_style = if selected {
                Style::fg(fg).with_bg(bg).with_bold()
            } else {
                Style::fg(fg).with_bg(bg)
            };
            buffer.draw_text(area.x.saturating_add(prefix_w), y, &label_text, label_style);
        }

        if needs_scrollbar {
            let _drawn = draw_vertical_scrollbar(
                buffer,
                area.x.saturating_add(area.width).saturating_sub(1),
                list_y,
                list_h,
                VerticalScrollbarState::new(rows.len(), viewport_rows, scroll),
                &VerticalScrollbarStyle::default(),
            );
        }
    }

    fn clamp_selection(&mut self) {
        let count = self.visible_rows().len();
        if count == 0 {
            self.selected_row = 0;
            self.scroll_offset = 0;
        } else {
            self.selected_row = self.selected_row.min(count - 1);
            self.scroll_offset = self.scroll_offset.min(self.selected_row);
        }
    }
}

impl Renderable for TreeViewRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.state.left < 0 || self.state.top < 0 {
            return;
        }
        let rect = Rect::new(
            self.state.left as u32,
            self.state.top as u32,
            self.state.width.unwrap_or(0),
            self.state.height.unwrap_or(0),
        );
        self.render_at(buffer, rect);
    }
}

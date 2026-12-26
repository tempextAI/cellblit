//! Renderer-level text selection state.

use crate::renderer::Rect;
use crate::retained::RenderableHandle;
use crate::text::SelectionBehavior;

/// Selection coordinates converted to one renderable's local cell space.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalSelectionBounds {
    /// Anchor column in cells from the renderable's left edge; negative when the anchor lies to its left.
    pub anchor_x: i32,
    /// Anchor row in cells from the renderable's top edge; negative when the anchor lies above it.
    pub anchor_y: i32,
    /// Focus column in cells from the renderable's left edge; negative when the focus lies to its left.
    pub focus_x: i32,
    /// Focus row in cells from the renderable's top edge; negative when the focus lies above it.
    pub focus_y: i32,
    /// `true` only for the notification sent when the press starts the selection; `false` once the focus moves or the selection finishes.
    pub is_start: bool,
    /// Whether the pointer button is still held; `false` after the release that finishes the selection.
    pub is_dragging: bool,
    /// How the selection grows from its endpoints: by cell, word or line.
    pub behavior: SelectionBehavior,
}

/// A selection spanning one or more retained renderables.
#[derive(Clone, Debug)]
pub struct Selection {
    pub(crate) anchor_handle: RenderableHandle,
    pub(crate) anchor_offset: (i32, i32),
    pub(crate) anchor_screen: (i32, i32),
    pub(crate) focus: (i32, i32),
    pub(crate) behavior: SelectionBehavior,
    pub(crate) is_start: bool,
    pub(crate) is_dragging: bool,
    pub(crate) selected: Vec<RenderableHandle>,
    pub(crate) touched: Vec<RenderableHandle>,
}

impl Selection {
    pub(crate) fn new(
        anchor_handle: RenderableHandle,
        anchor_offset: (i32, i32),
        anchor_screen: (i32, i32),
        behavior: SelectionBehavior,
    ) -> Self {
        Self {
            anchor_handle,
            anchor_offset,
            anchor_screen,
            focus: anchor_screen,
            behavior,
            is_start: true,
            is_dragging: true,
            selected: Vec::new(),
            touched: Vec::new(),
        }
    }

    /// Anchor renderable and the anchor's offset from its origin.
    #[must_use]
    pub const fn anchor(&self) -> (RenderableHandle, (i32, i32)) {
        (self.anchor_handle, self.anchor_offset)
    }

    /// Current focus in screen cells.
    #[must_use]
    pub const fn focus(&self) -> (i32, i32) {
        self.focus
    }

    /// Inclusive screen rectangle between the anchor and focus.
    #[must_use]
    pub fn bounds(&self) -> Rect {
        let x = self.anchor_screen.0.min(self.focus.0).max(0) as u32;
        let y = self.anchor_screen.1.min(self.focus.1).max(0) as u32;
        let max_x = self.anchor_screen.0.max(self.focus.0).max(0) as u32;
        let max_y = self.anchor_screen.1.max(self.focus.1).max(0) as u32;
        Rect::new(
            x,
            y,
            max_x.saturating_sub(x).saturating_add(1),
            max_y.saturating_sub(y).saturating_add(1),
        )
    }

    /// Inclusive signed screen bounds `(min_x, min_y, max_x, max_y)` preserving
    /// off-screen scrolled anchor coordinates (upstream issue #1930).
    #[must_use]
    pub(crate) fn signed_bounds(&self) -> (i64, i64, i64, i64) {
        let ax = i64::from(self.anchor_screen.0);
        let ay = i64::from(self.anchor_screen.1);
        let fx = i64::from(self.focus.0);
        let fy = i64::from(self.focus.1);
        (ax.min(fx), ay.min(fy), ax.max(fx), ay.max(fy))
    }

    /// How the selection grows from its endpoints, chosen by the click count that started it: by cell, word or line.
    #[must_use]
    pub const fn behavior(&self) -> SelectionBehavior {
        self.behavior
    }

    /// Whether the pointer button is still held; `false` once the release finishes the selection.
    #[must_use]
    pub const fn is_dragging(&self) -> bool {
        self.is_dragging
    }

    /// Renderables that reported a selected part at the last selection update, sorted by top row and then left column on screen.
    #[must_use]
    pub fn selected_renderables(&self) -> &[RenderableHandle] {
        &self.selected
    }
}

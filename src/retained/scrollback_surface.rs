//! Scrollback surface: an off-screen tree rendered and committed as rows.
//!
//! Split out of `scrollback.rs`, which re-exports every item here.

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::retained::base::{Renderable, RootRenderable};
use crate::retained::scrollback::{ScrollbackCommit, ScrollbackError, ScrollbackRenderContext};
use crate::unicode::WidthMethod;

/// Options for [`CliRenderer::create_scrollback_surface`].
///
/// Mirrors upstream `ScrollbackSurfaceOptions`. Build it with
/// [`ScrollbackSurfaceOptions::new`] and the `with_*` methods: the struct is
/// `#[non_exhaustive]`, so code outside this crate cannot write it as a
/// struct literal.
///
/// [`CliRenderer::create_scrollback_surface`]: crate::retained::CliRenderer::create_scrollback_surface
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScrollbackSurfaceOptions {
    /// Open a fresh row before the surface's first commit if the previous
    /// append ended mid-row. Upstream `startOnNewLine`. Defaults to `true`.
    pub start_on_new_line: bool,
}

impl ScrollbackSurfaceOptions {
    /// The default options: the first commit starts on a new row.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            start_on_new_line: true,
        }
    }

    /// Set whether the first commit opens a fresh row.
    #[must_use]
    pub const fn with_start_on_new_line(mut self, start_on_new_line: bool) -> Self {
        self.start_on_new_line = start_on_new_line;
        self
    }
}

impl Default for ScrollbackSurfaceOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Options for one commit of rows from a [`ScrollbackSurface`].
///
/// Mirrors upstream `ScrollbackSurfaceCommitOptions`. Build it with
/// [`ScrollbackSurfaceCommitOptions::new`] and the `with_*` methods, for the
/// same `#[non_exhaustive]` reason as [`ScrollbackSurfaceOptions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScrollbackSurfaceCommitOptions {
    /// How many columns of each committed row carry payload. Upstream
    /// `rowColumns`. `None`, the default, means the surface width.
    pub row_columns: Option<u32>,
    /// Close the row after the commit's last row. Upstream `trailingNewline`.
    /// Defaults to `true`.
    pub trailing_newline: bool,
}

impl ScrollbackSurfaceCommitOptions {
    /// The default options: full-width rows and a trailing newline.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            row_columns: None,
            trailing_newline: true,
        }
    }

    /// Set how many columns of each committed row carry payload.
    #[must_use]
    pub const fn with_row_columns(mut self, row_columns: u32) -> Self {
        self.row_columns = Some(row_columns);
        self
    }

    /// Set whether the commit closes its last row.
    #[must_use]
    pub const fn with_trailing_newline(mut self, trailing_newline: bool) -> Self {
        self.trailing_newline = trailing_newline;
        self
    }
}

impl Default for ScrollbackSurfaceCommitOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Why a [`ScrollbackSurface`] operation was refused.
///
/// Upstream throws for each of these. This is a separate type from
/// [`ScrollbackError`] because that enum is exhaustive: adding variants to it
/// would break callers that match on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScrollbackSurfaceError {
    /// The renderer refused the scrollback operation.
    Scrollback(ScrollbackError),
    /// The surface has been destroyed.
    Destroyed,
    /// The surface has not been rendered yet, so it has no rows to commit.
    NotRendered,
    /// The terminal width changed since the surface was last rendered, so the
    /// rendered rows no longer match the terminal.
    GeometryChanged,
    /// The requested rows `start..end` are not inside the rendered height.
    RowRange {
        /// First requested row.
        start: u32,
        /// One past the last requested row.
        end: u32,
        /// The rendered height of the surface.
        height: u32,
    },
}

impl fmt::Display for ScrollbackSurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scrollback(error) => error.fmt(f),
            Self::Destroyed => write!(f, "scrollback surface has been destroyed"),
            Self::NotRendered => write!(f, "scrollback surface has not been rendered"),
            Self::GeometryChanged => write!(
                f,
                "scrollback surface geometry changed since it was rendered"
            ),
            Self::RowRange { start, end, height } => write!(
                f,
                "scrollback surface row range {start}..{end} is outside the rendered height {height}"
            ),
        }
    }
}

impl std::error::Error for ScrollbackSurfaceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Scrollback(error) => Some(error),
            _ => None,
        }
    }
}

impl From<ScrollbackError> for ScrollbackSurfaceError {
    fn from(error: ScrollbackError) -> Self {
        Self::Scrollback(error)
    }
}

/// A long-lived tree whose rendered rows can be committed to scrollback.
///
/// Mirrors upstream `ScrollbackSurface`. Create it with
/// [`CliRenderer::create_scrollback_surface`], build the tree under
/// [`root_mut`](Self::root_mut), and call [`render`](Self::render). The
/// renderer is passed into each call rather than held, so the surface does
/// not borrow it. Commit rendered rows with
/// [`commit_rows`](Self::commit_rows), and release the tree with
/// [`destroy`](Self::destroy), which also runs when the surface is dropped.
///
/// Upstream also destroys a surface when its renderer is destroyed. This
/// crate has no event for that, so a surface outlives its renderer; its
/// [`commit_rows`](Self::commit_rows) then returns the renderer's
/// [`ScrollbackError::Destroyed`].
///
/// [`CliRenderer::create_scrollback_surface`]: crate::retained::CliRenderer::create_scrollback_surface
#[derive(Debug)]
pub struct ScrollbackSurface {
    root: RootRenderable,
    buffer: Option<OptimizedBuffer>,
    width: u32,
    height: u32,
    width_method: WidthMethod,
    options: ScrollbackSurfaceOptions,
    destroyed: bool,
    has_committed: bool,
    first_line_claimed: bool,
}

impl ScrollbackSurface {
    pub(crate) fn new(options: ScrollbackSurfaceOptions) -> Self {
        Self {
            root: RootRenderable::new("scrollback-surface"),
            buffer: None,
            width: 0,
            height: 0,
            width_method: WidthMethod::default(),
            options,
            destroyed: false,
            has_committed: false,
            first_line_claimed: false,
        }
    }

    /// The root of the surface's tree. Add children here before rendering.
    pub fn root_mut(&mut self) -> &mut RootRenderable {
        &mut self.root
    }

    /// The width of the last render in cells, or 0 before the first render.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// The height of the last render in cells, or 0 before the first render.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The display-width method used by the last render, or
    /// [`WidthMethod::default()`] before the first render.
    #[must_use]
    pub const fn width_method(&self) -> WidthMethod {
        self.width_method
    }

    /// Build a [`ScrollbackRenderContext`] describing this surface against
    /// `renderer`, including the active [`WidthMethod`].
    ///
    /// After [`render`](Self::render), `width`, `height`, and `width_method`
    /// reflect the last rendered frame; before the first render they come
    /// from `renderer`.
    #[must_use]
    pub fn render_context(
        &self,
        renderer: &crate::retained::CliRenderer,
    ) -> ScrollbackRenderContext {
        if self.buffer.is_some() {
            ScrollbackRenderContext {
                width: self.width,
                height: self.height,
                tail_column: renderer.pending_scrollback_tail_column(),
                width_method: self.width_method,
            }
        } else {
            ScrollbackRenderContext {
                width: renderer.terminal_width(),
                height: renderer.terminal_height(),
                tail_column: renderer.pending_scrollback_tail_column(),
                width_method: renderer.capabilities().width_method,
            }
        }
    }

    /// The options the surface was created with.
    #[must_use]
    pub const fn options(&self) -> ScrollbackSurfaceOptions {
        self.options
    }

    /// Whether the surface has been destroyed.
    #[must_use]
    pub const fn is_destroyed(&self) -> bool {
        self.destroyed
    }

    /// The buffer from the last render, or `None` before the first render.
    #[must_use]
    pub const fn buffer(&self) -> Option<&OptimizedBuffer> {
        self.buffer.as_ref()
    }

    /// Render the tree into a fresh buffer at the renderer's terminal width.
    ///
    /// The width is the renderer's current terminal width, at least 1.
    ///
    /// The height is the root's explicit height when it has one. Otherwise
    /// the height follows the children: the largest `top + height` among the
    /// root's direct children, at least 1 and not capped. This approximates
    /// upstream's automatic height. This crate has no layout pass for the
    /// surface, so the rule uses each child's declared `top` and `height`; a
    /// child with no declared height counts as 0 rows, and a negative `top`
    /// counts as 0.
    ///
    /// Unlike a snapshot, the tree is kept after rendering, so the surface can
    /// render again.
    ///
    /// # Errors
    ///
    /// [`ScrollbackSurfaceError::Destroyed`] when the surface has been
    /// destroyed.
    pub fn render(
        &mut self,
        renderer: &crate::retained::CliRenderer,
    ) -> Result<(), ScrollbackSurfaceError> {
        if self.destroyed {
            return Err(ScrollbackSurfaceError::Destroyed);
        }
        let width = renderer.terminal_width().max(1);
        let height = self
            .root
            .height()
            .unwrap_or_else(|| children_extent(&self.root))
            .max(1);
        let width_method = renderer.capabilities().width_method;
        propagate_width_method_recursive(&mut self.root, width_method);
        let mut buffer = OptimizedBuffer::new(width, height).with_id("scrollback-surface");
        crate::unicode::with_width_method(width_method, || {
            self.root.render_recursive(&mut buffer, 0.0);
        });
        self.buffer = Some(buffer);
        self.width = width;
        self.height = height;
        self.width_method = width_method;
        Ok(())
    }

    /// Queue rows `start..end_exclusive` of the last render as one scrollback
    /// commit.
    ///
    /// Mirrors upstream `commitRows`. The rows are copied into a new buffer
    /// and queued the same way
    /// [`CliRenderer::write_to_scrollback`] queues a snapshot. The first
    /// commit of a surface opens a fresh row when the surface option
    /// `start_on_new_line` is set; every later commit continues without one.
    /// `row_columns` and `trailing_newline` come from `options`. An empty
    /// range succeeds and queues nothing.
    ///
    /// # Errors
    ///
    /// Checked in this order, as upstream does:
    /// [`ScrollbackSurfaceError::Destroyed`] when the surface has been
    /// destroyed; [`ScrollbackSurfaceError::Scrollback`] with the renderer's
    /// error when the renderer has been destroyed or no longer captures
    /// stdout; [`ScrollbackSurfaceError::NotRendered`] before the first
    /// render; [`ScrollbackSurfaceError::GeometryChanged`] when the
    /// renderer's terminal width differs from the width of the last render;
    /// [`ScrollbackSurfaceError::RowRange`] when `end_exclusive` is less than
    /// `start` or greater than the rendered height.
    ///
    /// [`CliRenderer::write_to_scrollback`]: crate::retained::CliRenderer::write_to_scrollback
    pub fn commit_rows(
        &mut self,
        renderer: &mut crate::retained::CliRenderer,
        start: u32,
        end_exclusive: u32,
        options: ScrollbackSurfaceCommitOptions,
    ) -> Result<(), ScrollbackSurfaceError> {
        if self.destroyed {
            return Err(ScrollbackSurfaceError::Destroyed);
        }
        renderer.check_scrollback_ready()?;
        let Some(rendered) = self.buffer.as_ref() else {
            return Err(ScrollbackSurfaceError::NotRendered);
        };
        if renderer.terminal_width().max(1) != self.width {
            return Err(ScrollbackSurfaceError::GeometryChanged);
        }
        if end_exclusive < start || end_exclusive > self.height {
            return Err(ScrollbackSurfaceError::RowRange {
                start,
                end: end_exclusive,
                height: self.height,
            });
        }
        if start == end_exclusive {
            return Ok(());
        }

        let rows = end_exclusive - start;
        let mut snapshot =
            OptimizedBuffer::new(self.width, rows).with_id("scrollback-surface-commit");
        snapshot.draw_buffer_region(0, 0, rendered, 0, start, self.width, rows, false);
        let start_on_new_line = !self.has_committed && self.options.start_on_new_line;
        self.has_committed = true;
        renderer.queue_scrollback_commits([ScrollbackCommit::new(
            snapshot,
            options.row_columns,
            Some(start_on_new_line),
            Some(options.trailing_newline),
        )]);
        Ok(())
    }

    /// Render the surface so its rows are ready to commit.
    ///
    /// Mirrors upstream `settle(timeoutMs)`. Upstream renders and then waits
    /// for asynchronous syntax highlighting to finish. Highlighting in this
    /// crate is synchronous, so there is nothing to wait for and this is one
    /// call to [`render`](Self::render). `timeout` is accepted for parity
    /// with upstream and is not used.
    ///
    /// # Errors
    ///
    /// [`ScrollbackSurfaceError::Destroyed`] when the surface has been
    /// destroyed.
    pub fn settle(
        &mut self,
        renderer: &crate::retained::CliRenderer,
        _timeout: std::time::Duration,
    ) -> Result<(), ScrollbackSurfaceError> {
        self.render(renderer)
    }

    /// Claim the column at which the surface's first line starts.
    ///
    /// Mirrors upstream `claimFirstLineOffset`. The tail column comes from
    /// the renderer's
    /// [`pending_scrollback_tail_column`](crate::retained::CliRenderer::pending_scrollback_tail_column),
    /// the column the next commit starts at once the queue ahead of it is
    /// written, so the caller does not pass it in. When the surface option
    /// `start_on_new_line` is false and that column is greater than 0 and
    /// less than the terminal width, the first call returns the column and
    /// every later call returns 0. In every other case the result is 0.
    pub fn first_line_offset(&mut self, renderer: &crate::retained::CliRenderer) -> u32 {
        if self.first_line_claimed {
            return 0;
        }
        self.first_line_claimed = true;
        let tail_column = renderer.pending_scrollback_tail_column();
        let width = renderer.terminal_width().max(1);
        if !self.options.start_on_new_line && tail_column > 0 && tail_column < width {
            tail_column
        } else {
            0
        }
    }

    /// Destroy the surface's tree and drop its rendered rows.
    ///
    /// Mirrors upstream `destroy`. The root's children are destroyed the way
    /// [`CliRenderer::destroy`](crate::retained::CliRenderer::destroy)
    /// destroys its tree, so each child's destroy listeners run once. After
    /// this, [`render`](Self::render), [`settle`](Self::settle) and
    /// [`commit_rows`](Self::commit_rows) return
    /// [`ScrollbackSurfaceError::Destroyed`]. Calling it again does nothing.
    pub fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        self.root.destroy_recursive();
        self.buffer = None;
    }
}

impl Drop for ScrollbackSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// The largest `top + height` among the direct children of `root`, from the
/// declared values. A missing height counts as 0 and a negative `top` as 0.
fn children_extent(root: &RootRenderable) -> u32 {
    root.children()
        .iter()
        .map(|child| {
            let top = u32::try_from(child.top()).unwrap_or(0);
            top.saturating_add(child.height().unwrap_or(0))
        })
        .max()
        .unwrap_or(0)
}

/// Propagate the renderer's active display-width method through the surface
/// tree before rendering.
fn propagate_width_method_recursive(renderable: &mut dyn Renderable, method: WidthMethod) {
    renderable.on_width_method_changed(method);
    for child in &mut renderable.state_mut().children {
        propagate_width_method_recursive(child.as_mut(), method);
    }
}

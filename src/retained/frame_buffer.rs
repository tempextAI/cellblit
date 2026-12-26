//! `FrameBufferRenderable` — a retained node that owns one offscreen cell
//! buffer and draws it at its position each frame.
//!
//! This is the counterpart of upstream `renderables/FrameBuffer.ts`. The
//! application draws into [`FrameBufferRenderable::frame_buffer_mut`] with the
//! ordinary [`OptimizedBuffer`] primitives; the node copies the whole buffer
//! into the frame at `left`/`top` on every render pass. The copy goes through
//! the target buffer's scissor and opacity stacks, so a container that renders
//! its children into a [`ChildRenderBuffer`](crate::retained::ChildRenderBuffer)
//! clips this node like any other child.
//!
//! The node's own opacity is pushed before the copy, as upstream pushes it
//! before it draws the node. At opacity 0 the node draws nothing, as
//! upstream's `drawFrameBuffer` returns early at opacity 0.
//!
//! # Differences from upstream
//!
//! - Construction and [`FrameBufferRenderable::resize`] return
//!   [`FrameBufferError`] where upstream throws.
//! - The retained tree has no layout engine, so a size change is the explicit
//!   [`FrameBufferRenderable::resize`] call rather than a layout callback.
//! - Without alpha blending, upstream copies the buffer with a raw memory copy
//!   that ignores an opacity between 0 and 1. This node applies that opacity,
//!   the node's own and the target's, as every other retained draw does.
//! - Upstream also blends the unblended copy after all when either buffer
//!   holds a pooled grapheme or a hyperlink. This node copies it unblended in
//!   every case.
//! - A blended copy needs `respect_alpha` on the target buffer too, because
//!   [`OptimizedBuffer::draw_buffer_region`] blends only when both buffers
//!   have it set. Upstream reads the framebuffer's flag alone. The renderer's
//!   frame and [`ChildRenderBuffer`](crate::retained::ChildRenderBuffer) have
//!   it set by default.
//! - Inside a [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable),
//!   the node draws into the scroll box's content buffer, and the scroll box
//!   alpha-blends that buffer into the frame. So an unblended node's fully
//!   transparent cells show the frame below, and its partly transparent cells
//!   are blended over it. Upstream draws a scroll box's children straight into
//!   the frame, so its raw copy replaces those cells.
//! - After [`Renderable::destroy`] the node holds a one-cell placeholder buffer
//!   and draws nothing, where upstream frees the buffer and throws on access.

use std::error::Error;
use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::retained::base::{
    Renderable, RenderableEvent, RenderableOptions, RenderableState,
    options_to_state_with_default_id,
};
use crate::style::Style;

/// Options for creating a [`FrameBufferRenderable`]. Mirrors upstream
/// `FrameBufferOptions`.
///
/// `#[non_exhaustive]`: construct with [`FrameBufferOptions::new`] and the
/// `with_*` methods, so a later field addition is not a breaking change.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FrameBufferOptions {
    /// Shared renderable options: id, position, z-index, and visibility.
    /// Its `width` and `height` are replaced by the framebuffer size below,
    /// because upstream has one size for both the layout box and the buffer.
    pub renderable: RenderableOptions,
    /// Buffer width in cells. Must be greater than zero.
    pub width: u32,
    /// Buffer height in cells. Must be greater than zero.
    pub height: u32,
    /// Alpha-blend the buffer over what is already in the frame. When
    /// `false`, the default as upstream, every cell is copied unblended,
    /// fully transparent cells included.
    pub respect_alpha: bool,
}

impl FrameBufferOptions {
    /// Options for a `width` by `height` buffer with default renderable
    /// options and alpha blending off.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            width,
            height,
            respect_alpha: false,
        }
    }

    /// Set the shared renderable options (id, position, visibility).
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Turn alpha blending of the buffer over the frame on or off.
    #[must_use]
    pub fn with_respect_alpha(mut self, respect_alpha: bool) -> Self {
        self.respect_alpha = respect_alpha;
        self
    }
}

/// A [`FrameBufferRenderable`] refused a size or an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameBufferError {
    /// A framebuffer needs at least one row and one column.
    InvalidDimensions {
        /// Requested width in cells.
        width: u32,
        /// Requested height in cells.
        height: u32,
    },
    /// The renderable was destroyed and no longer owns a buffer.
    Destroyed,
}

impl fmt::Display for FrameBufferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions { width, height } => write!(
                f,
                "invalid framebuffer dimensions {width}x{height}: width and height must be greater than zero"
            ),
            Self::Destroyed => f.write_str("the framebuffer renderable was destroyed"),
        }
    }
}

impl Error for FrameBufferError {}

/// A retained node that owns one [`OptimizedBuffer`] and draws it at its
/// position. Mirrors upstream `FrameBufferRenderable`.
///
/// The node owns the buffer for its whole life: it creates it, resizes it in
/// [`FrameBufferRenderable::resize`], and releases its cells in
/// [`Renderable::destroy`]. The buffer is drawn again on every render pass,
/// so what the application last drew into it stays on screen until it is
/// changed. [`FrameBufferRenderable::frame_buffer_mut`] marks the node dirty
/// for applications that skip frames when nothing changed.
#[derive(Debug)]
pub struct FrameBufferRenderable {
    state: RenderableState,
    frame_buffer: OptimizedBuffer,
}

impl FrameBufferRenderable {
    /// Create a framebuffer node.
    ///
    /// The buffer starts fully transparent, as upstream. A node with no id,
    /// or an empty one, gets the default id `renderable-<handle>`, and its
    /// buffer gets `framebufferrenderable-renderable-<handle>`, as upstream's
    /// `framebufferrenderable-${this.id}`. Otherwise the buffer takes the
    /// node's id. A size larger than [`OptimizedBuffer::new`] allows is reduced to
    /// what it allocates, and the node's width and height report that size.
    ///
    /// # Errors
    ///
    /// [`FrameBufferError::InvalidDimensions`] when `width` or `height` is
    /// zero.
    pub fn new(options: FrameBufferOptions) -> Result<Self, FrameBufferError> {
        let FrameBufferOptions {
            renderable,
            width,
            height,
            respect_alpha,
        } = options;
        check_dimensions(width, height)?;
        Ok(Self::build(renderable, width, height, respect_alpha))
    }

    /// Builds the node for dimensions already known to be non-zero.
    pub(crate) fn with_nonzero_size(
        options: FrameBufferOptions,
        width: std::num::NonZeroU32,
        height: std::num::NonZeroU32,
    ) -> Self {
        let FrameBufferOptions {
            renderable,
            respect_alpha,
            ..
        } = options;
        Self::build(renderable, width.get(), height.get(), respect_alpha)
    }

    fn build(
        mut renderable: RenderableOptions,
        width: u32,
        height: u32,
        respect_alpha: bool,
    ) -> Self {
        renderable.id = renderable.id.filter(|id| !id.is_empty());
        let explicit_id = renderable.id.is_some();
        let mut state = options_to_state_with_default_id(renderable);
        let buffer_id = if explicit_id {
            state.id.clone()
        } else {
            format!("framebufferrenderable-{}", state.id)
        };
        let mut frame_buffer = OptimizedBuffer::new(width, height).with_id(buffer_id);
        frame_buffer.cells_mut().fill(Cell::transparent());
        frame_buffer.set_respect_alpha(respect_alpha);
        state.width = Some(frame_buffer.width());
        state.height = Some(frame_buffer.height());
        Self {
            state,
            frame_buffer,
        }
    }

    /// The owned buffer, for reading.
    #[must_use]
    pub fn frame_buffer(&self) -> &OptimizedBuffer {
        &self.frame_buffer
    }

    /// The owned buffer, for drawing. Marks the node dirty.
    pub fn frame_buffer_mut(&mut self) -> &mut OptimizedBuffer {
        self.state.dirty = true;
        &mut self.frame_buffer
    }

    /// Whether the buffer is alpha-blended over the frame.
    #[must_use]
    pub fn respect_alpha(&self) -> bool {
        self.frame_buffer.respect_alpha()
    }

    /// Turn alpha blending of the buffer over the frame on or off.
    pub fn set_respect_alpha(&mut self, respect_alpha: bool) {
        if self.frame_buffer.respect_alpha() != respect_alpha {
            self.frame_buffer.set_respect_alpha(respect_alpha);
            self.mark_dirty();
        }
    }

    /// Resize the buffer and the node.
    ///
    /// The same size keeps the buffer contents. A new size clears every cell
    /// to a space in white on opaque black, as the upstream buffer resize
    /// does, and keeps the alpha-blending setting. The node is marked dirty.
    ///
    /// # Errors
    ///
    /// [`FrameBufferError::InvalidDimensions`] when `width` or `height` is
    /// zero, and [`FrameBufferError::Destroyed`] after
    /// [`Renderable::destroy`]. The size is checked first, so a zero size on
    /// a destroyed node returns `InvalidDimensions`. The buffer is unchanged
    /// in both cases.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), FrameBufferError> {
        check_dimensions(width, height)?;
        if self.state.destroyed {
            return Err(FrameBufferError::Destroyed);
        }
        if self.frame_buffer.size() == (width, height) {
            return Ok(());
        }
        let respect_alpha = self.frame_buffer.respect_alpha();
        self.frame_buffer.resize(width, height);
        self.frame_buffer.set_respect_alpha(respect_alpha);
        let cleared = Cell::new(' ', Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK));
        self.frame_buffer.cells_mut().fill(cleared);
        self.state.width = Some(self.frame_buffer.width());
        self.state.height = Some(self.frame_buffer.height());
        self.mark_dirty();
        Ok(())
    }
}

fn check_dimensions(width: u32, height: u32) -> Result<(), FrameBufferError> {
    if width == 0 || height == 0 {
        return Err(FrameBufferError::InvalidDimensions { width, height });
    }
    Ok(())
}

impl Renderable for FrameBufferRenderable {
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
        if !self.visible() || self.is_destroyed() {
            return;
        }
        // Upstream pushes the node's opacity before it draws the node, and
        // its framebuffer copy draws nothing at opacity 0.
        let opacity = self.state.opacity;
        if opacity < 1.0 {
            buffer.push_opacity(opacity);
        }
        let source = &self.frame_buffer;
        let respect_alpha = source.respect_alpha();
        buffer.draw_buffer_region(
            self.state.left,
            self.state.top,
            source,
            0,
            0,
            source.width(),
            source.height(),
            respect_alpha,
        );
        if opacity < 1.0 {
            buffer.pop_opacity();
        }
    }

    /// `render` applies the opacity itself, so the render commands push none
    /// and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }

    fn destroy(&mut self) {
        let Some(mut listeners) = self.state.begin_destroy() else {
            return;
        };
        listeners.emit(RenderableEvent::Destroyed);
        let id = self.frame_buffer.id().to_owned();
        let respect_alpha = self.frame_buffer.respect_alpha();
        self.frame_buffer = OptimizedBuffer::new(1, 1).with_id(id);
        self.frame_buffer.set_respect_alpha(respect_alpha);
        for child in &mut self.state.children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state.children.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rejects_zero_dimensions() {
        assert_eq!(
            FrameBufferRenderable::new(FrameBufferOptions::new(0, 1)).map(|_| ()),
            Err(FrameBufferError::InvalidDimensions {
                width: 0,
                height: 1,
            })
        );
    }

    #[test]
    fn check_dimensions_rejects_zero_dimensions() {
        assert_eq!(
            check_dimensions(1, 0),
            Err(FrameBufferError::InvalidDimensions {
                width: 1,
                height: 0,
            })
        );
    }
}

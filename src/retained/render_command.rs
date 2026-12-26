//! Render commands: the draw list a retained frame runs.
//!
//! Upstream OpenTUI builds a list of [`RenderCommand`]s on each frame and then
//! runs it against the frame buffer (`RootRenderable.render`,
//! `Renderable.ts:1733-1838` at `da5507e1`). This module gives the same
//! command collection order and execution, plus buffered offscreen subtree
//! compositing ([`Renderable::set_buffered`]).
//!
//! [`CliRenderer`](crate::retained::CliRenderer) and
//! [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable) draw through
//! render commands so opacity stacks, scissor clips, buffered layers, and
//! destroyed-node skipping apply consistently across the retained tree.
//!
//! - The command list applies each renderable's
//!   [`render_command_opacity`](Renderable::render_command_opacity) to the
//!   renderable and its descendants, as upstream applies its opacity.
//!   `render_recursive` does not.
//!   `ImageRenderable` (feature `image`), `SliderRenderable`,
//!   `FrameBufferRenderable`, `AsciiFontRenderable`, and `TextTableRenderable`
//!   apply their own opacity in `render` in both walks, and the command list
//!   pushes none for them.
//! - The command list skips a destroyed renderable and its descendants, as
//!   upstream does. `render_recursive` draws a destroyed renderable that is
//!   still in the tree.
//! - A renderable with [`Renderable::is_buffered`] enabled and explicit
//!   non-zero dimensions renders its subtree at full opacity into a cached
//!   offscreen [`OptimizedBuffer`] and composites the flattened layer onto the
//!   target buffer in one pass.

use std::cell::Cell;

use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::color::Rgba;
use crate::retained::base::{BufferedLayerCache, Renderable, RootRenderable};

thread_local! {
    static REDACT_SECURE_INPUTS: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` with secure-input redaction active on the current thread so every
/// secure [`InputRenderable`](crate::retained::InputRenderable) paints masked
/// bullets even while revealed on screen.
pub(crate) fn with_secure_input_redaction<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            REDACT_SECURE_INPUTS.with(|flag| flag.set(self.0));
        }
    }
    let prev = REDACT_SECURE_INPUTS.with(|flag| {
        let old = flag.get();
        flag.set(true);
        old
    });
    let _guard = Reset(prev);
    f()
}

/// Whether secure-input redaction is currently active on this thread.
#[must_use]
pub(crate) fn is_secure_input_redaction_active() -> bool {
    REDACT_SECURE_INPUTS.with(Cell::get)
}

/// Stop raw capture for any mounted secure input, even if it is not visible.
/// One read can both reveal the field and supply its value.
#[must_use]
pub(crate) fn tree_has_secure_redacted(node: &dyn Renderable) -> bool {
    if node.is_destroyed() {
        return false;
    }
    if node.is_secure_redacted() {
        return true;
    }
    node.state()
        .children
        .iter()
        .any(|child| tree_has_secure_redacted(child.as_ref()))
}

/// One command of a retained frame's draw list.
///
/// This is upstream's `RenderCommand` union. Each variant is one upstream
/// `action`, and the fields keep upstream's names in Rust case.
/// [`collect_render_commands`] builds a list, and [`execute_render_commands`]
/// runs one.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum RenderCommand<'a> {
    /// Clip later drawing to a rectangle, intersected with the current clip.
    PushScissorRect {
        /// Left column of the clip rectangle.
        x: i32,
        /// Top row of the clip rectangle.
        y: i32,
        /// Width of the clip rectangle in cells.
        width: u32,
        /// Height of the clip rectangle in cells.
        height: u32,
        /// Left column of the hit-grid clip: the clip's own `x`.
        ///
        /// Upstream places its hit-grid clip at `screenX`. At `da5507e1`
        /// that is the renderable's frame column. Upstream fix `010c07df`
        /// (#1441) makes it the clip's `x` for a renderable that is not
        /// buffered. This field always equals `x`; the hit walk also applies
        /// buffered layer bounds separately. Like `x`,
        /// it is in the coordinates the renderable's parent draws in. That is
        /// a frame column for every renderable outside a
        /// [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable), and
        /// a content column inside one. Here the hit grid is built by a
        /// separate walk, [`Renderable::register_hits`], with the same clip,
        /// so execution does not read this field.
        screen_x: i32,
        /// Top row of the hit-grid clip: the clip's own `y`, as for
        /// `screen_x`.
        ///
        /// Execution does not read this field; see `screen_x`.
        screen_y: i32,
    },
    /// Restore the clip that was current before the matching push.
    PopScissorRect,
    /// Draw one renderable: [`Renderable::render_before`],
    /// [`Renderable::render`], then [`Renderable::render_after`].
    Render {
        /// The renderable to draw. It is skipped if it is destroyed.
        renderable: &'a dyn Renderable,
    },
    /// Render a buffered renderable and its subtree into its cached offscreen
    /// buffer (reused while clean) and composite the flattened layer onto the
    /// target buffer in one pass.
    RenderBuffered {
        /// The buffered root renderable to draw and composite.
        renderable: &'a dyn Renderable,
    },
    /// Multiply the opacity of later drawing by `opacity`.
    PushOpacity {
        /// Opacity from 0.0 (transparent) to 1.0 (opaque).
        opacity: f32,
    },
    /// Restore the opacity that was current before the matching push.
    PopOpacity,
}

/// Append the draw list for `renderable` and its descendants to `commands`.
///
/// The order is upstream's `Renderable.updateLayout` order:
///
/// 1. Nothing, if `renderable` is hidden or destroyed.
/// 2. [`RenderCommand::PushOpacity`], if
///    [`Renderable::render_command_opacity`] is below 1.0.
/// 3. [`RenderCommand::Render`] for `renderable`.
/// 4. [`RenderCommand::PushScissorRect`], if [`Renderable::scissor_rect`]
///    returns a rectangle. A rectangle with a zero width or height is pushed
///    too, and hides the children, as upstream. The renderable is drawn before
///    its own clip is pushed, so the clip applies only to its children.
/// 5. The children's commands, from [`Renderable::collect_child_render_commands`].
/// 6. The matching pops, in reverse order.
pub fn collect_render_commands<'a>(
    renderable: &'a dyn Renderable,
    commands: &mut Vec<RenderCommand<'a>>,
) {
    if !renderable.visible() || renderable.is_destroyed() {
        return;
    }
    if renderable.is_fragment() {
        renderable.collect_child_render_commands(commands);
        return;
    }
    let opacity = renderable.render_command_opacity();
    let pushes_opacity = opacity < 1.0;
    if pushes_opacity {
        commands.push(RenderCommand::PushOpacity {
            opacity: opacity.max(0.0),
        });
    }
    if renderable.is_buffered() && buffered_layer_bounds(renderable).is_some() {
        commands.push(RenderCommand::RenderBuffered { renderable });
        if pushes_opacity {
            commands.push(RenderCommand::PopOpacity);
        }
        return;
    }
    if renderable.width() != Some(0) && renderable.height() != Some(0) {
        commands.push(RenderCommand::Render { renderable });
    }
    let scissor = renderable.scissor_rect();
    if let Some(clip) = scissor {
        commands.push(RenderCommand::PushScissorRect {
            x: clip.x,
            y: clip.y,
            width: clip.width,
            height: clip.height,
            screen_x: clip.x,
            screen_y: clip.y,
        });
    }
    renderable.collect_child_render_commands(commands);
    if scissor.is_some() {
        commands.push(RenderCommand::PopScissorRect);
    }
    if pushes_opacity {
        commands.push(RenderCommand::PopOpacity);
    }
}

/// Run a draw list against `buffer`.
///
/// This is the command loop of upstream `RootRenderable.render`. A
/// [`RenderCommand::Render`] whose renderable is destroyed is skipped. A pop
/// with no matching push earlier in `commands` is ignored, as upstream ignores
/// a pop on an empty stack. Such a pop never removes a clip or an opacity that
/// the caller pushed before this call.
pub fn execute_render_commands(
    commands: &[RenderCommand<'_>],
    buffer: &mut OptimizedBuffer,
    delta_time: f64,
) {
    let mut open_scissors = 0_usize;
    let mut open_opacities = 0_usize;
    for command in commands {
        match *command {
            RenderCommand::Render { renderable } => {
                if !renderable.is_destroyed()
                    && renderable.width() != Some(0)
                    && renderable.height() != Some(0)
                {
                    renderable.render_before(buffer, delta_time);
                    renderable.render(buffer, delta_time);
                    renderable.render_after(buffer, delta_time);
                }
            }
            RenderCommand::RenderBuffered { renderable } => {
                render_buffered_subtree(renderable, buffer, delta_time);
            }
            RenderCommand::PushScissorRect {
                x,
                y,
                width,
                height,
                ..
            } => {
                buffer.push_scissor(ClipRect::new(x, y, width, height));
                open_scissors = open_scissors.saturating_add(1);
            }
            RenderCommand::PopScissorRect => {
                if let Some(remaining) = open_scissors.checked_sub(1) {
                    buffer.pop_scissor();
                    open_scissors = remaining;
                }
            }
            RenderCommand::PushOpacity { opacity } => {
                buffer.push_opacity(opacity);
                open_opacities = open_opacities.saturating_add(1);
            }
            RenderCommand::PopOpacity => {
                if let Some(remaining) = open_opacities.checked_sub(1) {
                    buffer.pop_opacity();
                    open_opacities = remaining;
                }
            }
        }
    }
}

/// Extent of an offscreen layer before clamping to its parent target.
pub(super) fn buffered_layer_bounds(renderable: &(impl Renderable + ?Sized)) -> Option<ClipRect> {
    let (width, height) = (renderable.width()?, renderable.height()?);
    (width > 0 && height > 0)
        .then(|| ClipRect::new(renderable.left(), renderable.top(), width, height))
}

fn buffered_subtree_needs_repaint(renderable: &dyn Renderable) -> bool {
    let state = renderable.state();
    if state.dirty || state.has_invalid_buffered_cache() {
        return true;
    }
    state
        .children
        .iter()
        .any(|child| buffered_subtree_needs_repaint(child.as_ref()))
}

fn render_buffered_subtree(
    renderable: &dyn Renderable,
    target: &mut OptimizedBuffer,
    delta_time: f64,
) {
    if renderable.is_destroyed() || !renderable.visible() {
        return;
    }
    let Some(ClipRect {
        x: left,
        y: top,
        width,
        height,
    }) = buffered_layer_bounds(renderable)
    else {
        return;
    };
    let (target_width, target_height) = target.size();
    let Some(rect) = crate::retained::base::rect_from_box(left, top, width, height) else {
        return;
    };
    let src_x = rect.x.min(target_width);
    let src_y = rect.y.min(target_height);
    let copy_w = rect.width.min(target_width.saturating_sub(src_x));
    let copy_h = rect.height.min(target_height.saturating_sub(src_y));
    if copy_w == 0 || copy_h == 0 {
        return;
    }
    let off_w = src_x.saturating_add(copy_w).max(1);
    let off_h = src_y.saturating_add(copy_h).max(1);
    // During redacted export, bypass and do not mutate the cached offscreen
    // buffer so revealed secrets cannot leak from cache and redacted draws
    // never poison the live screen cache.
    if is_secure_input_redaction_active() {
        let mut temp = OptimizedBuffer::new(off_w, off_h);
        temp.set_respect_alpha(true);
        temp.clear_rect(src_x, src_y, copy_w, copy_h, Rgba::TRANSPARENT);
        temp.push_scissor(ClipRect::new(src_x as i32, src_y as i32, copy_w, copy_h));
        let mut inner = Vec::new();
        inner.push(RenderCommand::Render { renderable });
        let scissor = renderable.scissor_rect();
        if let Some(clip) = scissor {
            inner.push(RenderCommand::PushScissorRect {
                x: clip.x,
                y: clip.y,
                width: clip.width,
                height: clip.height,
                screen_x: clip.x,
                screen_y: clip.y,
            });
        }
        renderable.collect_child_render_commands(&mut inner);
        if scissor.is_some() {
            inner.push(RenderCommand::PopScissorRect);
        }
        execute_render_commands(&inner, &mut temp, delta_time);
        temp.pop_scissor();
        target.draw_buffer_region(
            src_x as i32,
            src_y as i32,
            &temp,
            src_x,
            src_y,
            copy_w,
            copy_h,
            true,
        );
        return;
    }
    let dirty = buffered_subtree_needs_repaint(renderable);

    renderable.state().with_buffered_cache(|slot| {
        let needs_rerender = dirty
            || slot.as_ref().is_none_or(|cache| {
                !cache.valid
                    || cache.left != left
                    || cache.top != top
                    || cache.width != width
                    || cache.height != height
                    || cache.target_width != target_width
                    || cache.target_height != target_height
                    || cache.buffer.width() != off_w
                    || cache.buffer.height() != off_h
            });

        if needs_rerender {
            let cache = slot.get_or_insert_with(|| {
                let mut off = OptimizedBuffer::new(off_w, off_h);
                off.set_respect_alpha(true);
                BufferedLayerCache {
                    buffer: off,
                    left,
                    top,
                    width,
                    height,
                    target_width,
                    target_height,
                    valid: false,
                }
            });
            if cache.buffer.size() != (off_w, off_h) {
                cache.buffer.resize(off_w, off_h);
            }
            cache.buffer.set_respect_alpha(true);
            cache
                .buffer
                .clear_rect(src_x, src_y, copy_w, copy_h, Rgba::TRANSPARENT);
            cache
                .buffer
                .push_scissor(ClipRect::new(src_x as i32, src_y as i32, copy_w, copy_h));

            // Collect inner commands for this node and its descendants at full
            // opacity inside the isolated offscreen buffer; the outer target
            // already holds this node's PushOpacity so the flattened layer
            // blends onto the target once.
            let mut inner = Vec::new();
            inner.push(RenderCommand::Render { renderable });
            let scissor = renderable.scissor_rect();
            if let Some(clip) = scissor {
                inner.push(RenderCommand::PushScissorRect {
                    x: clip.x,
                    y: clip.y,
                    width: clip.width,
                    height: clip.height,
                    screen_x: clip.x,
                    screen_y: clip.y,
                });
            }
            renderable.collect_child_render_commands(&mut inner);
            if scissor.is_some() {
                inner.push(RenderCommand::PopScissorRect);
            }
            execute_render_commands(&inner, &mut cache.buffer, delta_time);
            cache.buffer.pop_scissor();

            cache.left = left;
            cache.top = top;
            cache.width = width;
            cache.height = height;
            cache.target_width = target_width;
            cache.target_height = target_height;
            cache.valid = true;
        }

        if let Some(cache) = slot.as_ref() {
            target.draw_buffer_region(
                src_x as i32,
                src_y as i32,
                &cache.buffer,
                src_x,
                src_y,
                copy_w,
                copy_h,
                true,
            );
        }
    });
}

impl RootRenderable {
    /// The draw list for this tree, as upstream `RootRenderable.render` builds
    /// it.
    ///
    /// The first command draws the root itself, unless the root's opacity is
    /// below 1.0. The list borrows the tree, so the tree cannot change while
    /// the list exists. Upstream reuses its list across frames when nothing
    /// changed. This method builds a new list on each call, so the list always
    /// matches the live tree.
    #[must_use]
    pub fn render_commands(&self) -> Vec<RenderCommand<'_>> {
        let mut commands = Vec::new();
        collect_render_commands(self, &mut commands);
        commands
    }

    /// Draw this tree into `buffer` through its draw list.
    ///
    /// This is the drawing half of upstream `RootRenderable.render`. As
    /// upstream does, it skips the first command, which draws the root. The
    /// root draws nothing, so this changes nothing unless the root's opacity
    /// is below 1.0. In that case the skipped command is the root's opacity
    /// push, so the root's opacity does not apply, as upstream.
    ///
    /// The lifecycle pass and the hit grid are not part of this call.
    /// [`CliRenderer`](crate::retained::CliRenderer) runs the lifecycle pass
    /// before drawing and builds the hit grid with
    /// [`Renderable::register_hits`] after drawing.
    pub fn render_with_commands(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        let commands = self.render_commands();
        execute_render_commands(commands.get(1..).unwrap_or_default(), buffer, delta_time);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::cell::CellContent;
    use crate::color::Rgba;
    use crate::renderer::HitGrid;
    use crate::retained::base::{RenderableOptions, RootRenderable};
    use crate::retained::mouse::HitRegistration;
    use crate::retained::{RenderableState, TextRenderable};

    /// GH #49 (upstream PR #1869): a node with explicit zero width or height
    /// draws nothing and gets no mouse events, while its unclipped children
    /// still draw and receive mouse hits.
    #[test]
    fn zero_sized_node_draws_nothing_and_takes_no_hits_while_unclipped_children_remain() {
        #[derive(Debug)]
        struct AlwaysHitZeroNode {
            state: RenderableState,
        }
        impl Renderable for AlwaysHitZeroNode {
            fn state(&self) -> &RenderableState {
                &self.state
            }
            fn state_mut(&mut self) -> &mut RenderableState {
                &mut self.state
            }
            fn hit_rect(&self, _w: u32, _h: u32) -> Option<crate::renderer::Rect> {
                Some(crate::renderer::Rect::new(0, 0, 5, 1))
            }
            fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
        }

        let mut root = RootRenderable::new("root");
        // Header shrunk to height 0 above row 0.
        let mut zero_header = TextRenderable::new(
            "zero-header",
            "HEADER",
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(10),
                height: Some(0),
                fg: Some(Rgba::RED),
                ..Default::default()
            },
        );
        // Unclipped child inside the zero-sized node must still paint and hit-test.
        let child = TextRenderable::new(
            "child-row",
            "CHILD",
            RenderableOptions {
                left: 0,
                top: 1,
                width: Some(5),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        );
        let child_handle = child.handle();
        zero_header.add(Box::new(child));
        root.add(Box::new(zero_header));

        let custom_zero = AlwaysHitZeroNode {
            state: RenderableState {
                id: "custom-zero".to_owned(),
                width: Some(0),
                height: Some(1),
                ..Default::default()
            },
        };
        let custom_handle = custom_zero.handle();
        root.add(Box::new(custom_zero));

        // 1. Direct render_recursive skips zero-sized self, draws unclipped child.
        let mut direct = OptimizedBuffer::new(10, 2);
        root.render_recursive(&mut direct, 0.0);
        assert_eq!(
            direct.get(0, 0).map(|c| c.content),
            Some(CellContent::Empty),
            "zero-height header must not paint row 0"
        );
        assert_eq!(
            direct.get(0, 1).map(|c| c.content),
            Some(CellContent::Char('C')),
            "unclipped child of zero-sized node must still paint"
        );

        // 2. Command list render (`collect_render_commands`/`execute_render_commands`
        //    and `render_commands`/`render_with_commands`) matches direct render.
        let mut via_cmds = OptimizedBuffer::new(10, 2);
        let mut collected = Vec::new();
        collect_render_commands(&root, &mut collected);
        execute_render_commands(&collected, &mut via_cmds, 0.0);
        assert_eq!(
            via_cmds.get(0, 0).map(|c| c.content),
            Some(CellContent::Empty),
            "collect_render_commands must skip zero-sized node itself"
        );
        assert_eq!(
            via_cmds.get(0, 1).map(|c| c.content),
            Some(CellContent::Char('C'))
        );

        let mut via_root = OptimizedBuffer::new(10, 2);
        assert_eq!(root.render_commands().len(), collected.len());
        root.render_with_commands(&mut via_root, 0.0);
        assert_eq!(
            via_root.get(0, 0).map(|c| c.content),
            Some(CellContent::Empty)
        );
        assert_eq!(
            via_root.get(0, 1).map(|c| c.content),
            Some(CellContent::Char('C'))
        );

        // 3. Hit registration skips zero-sized node (even with custom hit_rect),
        //    while still registering its unclipped child.
        let mut grid = HitGrid::new(10, 2);
        let mut handles = Vec::new();
        let mut rects = HashMap::new();
        let mut reg = HitRegistration::new(&mut grid, &mut handles, &mut rects, 10, 2, None);
        root.register_hits(&mut reg, 10, 2);
        assert!(
            !rects.contains_key(&custom_handle),
            "zero-sized node must not register hits"
        );
        assert!(rects.contains_key(&child_handle));
        assert!(grid.test(0, 1).is_some());
    }
}

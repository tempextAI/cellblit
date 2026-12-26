//! Cycle 12 behavioral parity tests (upstream PRs #1798, #1805, #1810, #1811, #1812; GH #28, #31, #32).

use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::renderer::Rect;
use cellblit::retained::{
    LifecyclePass, Renderable, RenderableState, ScrollBoxRenderable, TextRenderable,
};

mod repaint_and_regressions;
mod scrollbox;

pub(crate) fn row_string(buf: &OptimizedBuffer, y: u32, width: u32) -> String {
    (0..width)
        .map(|x| match buf.get(x, y).map(|c| c.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect()
}

pub(crate) type ScrollBoxOp = Box<dyn FnOnce(&mut ScrollBoxRenderable) + Send>;
pub(crate) type TextOp = Box<dyn FnOnce(&mut TextRenderable) + Send>;

pub(crate) fn push_op<T>(ops: &Arc<Mutex<Vec<T>>>, op: T) {
    if let Ok(mut guard) = ops.lock() {
        guard.push(op);
    }
}

pub(crate) fn drain_ops<T>(ops: &Arc<Mutex<Vec<T>>>) -> Vec<T> {
    ops.lock()
        .map_or_default(|mut guard| guard.drain(..).collect())
}

/// Test wrapper that applies queued mutations to a `ScrollBoxRenderable` at the
/// start of each lifecycle pass (before `ScrollBox` resolves post-layout work).
pub(crate) struct DrivenScrollBox {
    pub(crate) inner: ScrollBoxRenderable,
    pub(crate) ops: Arc<Mutex<Vec<ScrollBoxOp>>>,
}

impl std::fmt::Debug for DrivenScrollBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrivenScrollBox")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl Renderable for DrivenScrollBox {
    fn state(&self) -> &RenderableState {
        self.inner.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.inner.state_mut()
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.inner.hit_rect(frame_width, frame_height)
    }

    fn paint_bounds(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.inner.paint_bounds(frame_width, frame_height)
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.inner.render(buffer, delta_time);
    }

    fn render_recursive(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.inner.render_recursive(buffer, delta_time);
    }

    fn collect_child_render_commands<'a>(
        &'a self,
        commands: &mut Vec<cellblit::retained::RenderCommand<'a>>,
    ) {
        self.inner.collect_child_render_commands(commands);
    }

    fn on_lifecycle_pass(&mut self, pass: LifecyclePass) {
        for op in drain_ops(&self.ops) {
            op(&mut self.inner);
        }
        self.inner.on_lifecycle_pass(pass);
    }
}

/// Test wrapper for driving a `TextRenderable` inside a `CliRenderer` tree.
pub(crate) struct DrivenText {
    pub(crate) inner: TextRenderable,
    pub(crate) ops: Arc<Mutex<Vec<TextOp>>>,
}

impl std::fmt::Debug for DrivenText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrivenText")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl Renderable for DrivenText {
    fn state(&self) -> &RenderableState {
        self.inner.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.inner.state_mut()
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.inner.hit_rect(frame_width, frame_height)
    }

    fn paint_bounds(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.inner.paint_bounds(frame_width, frame_height)
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.inner.render(buffer, delta_time);
    }

    fn on_lifecycle_pass(&mut self, pass: LifecyclePass) {
        for op in drain_ops(&self.ops) {
            op(&mut self.inner);
        }
        self.inner.on_lifecycle_pass(pass);
    }
}

// ---------------------------------------------------------------------------
// 1. GH #31 (#1811): ScrollBox anchor() -> zero shifted frames on backfill
// ---------------------------------------------------------------------------

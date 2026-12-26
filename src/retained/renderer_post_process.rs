//! Post-process functions of [`CliRenderer`]: caller code that changes the
//! finished frame buffer before it goes to the terminal.
//!
//! Upstream parity: `CliRenderer.addPostProcessFn`, `removePostProcessFn`
//! and `clearPostProcessFns` (`renderer.ts:4186-4196` at reviewed head
//! `32d67005`), and the frame loop that runs the functions after
//! `root.render` (`renderer.ts:4726-4730`). Each function gets the frame
//! buffer and the frame delta in milliseconds, as upstream's do; this
//! crate's frame callbacks get seconds. With these functions the post
//! effects of [`crate::post`] can run on every frame.
//!
//! Rust-form differences:
//!
//! - [`CliRenderer::remove_post_process_fn`] takes the id that
//!   [`CliRenderer::add_post_process_fn`] returned. Upstream compares
//!   functions by identity; Rust closures have none.
//! - Upstream's config field `postProcessFns` waits for the breaking batch:
//!   [`CliRendererConfig`](super::CliRendererConfig) is exhaustive, so a new
//!   field breaks struct literals.
//! - This crate has no console overlay, so nothing draws after the
//!   functions.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use super::CliRenderer;
use crate::buffer::OptimizedBuffer;
use crate::post::{CellEffect, EffectContext, MotionPreference};

/// A post-process function: the frame buffer and the frame delta in
/// milliseconds.
type PostProcessFn = Box<dyn FnMut(&mut OptimizedBuffer, f64)>;

/// The registered functions, in the order they were added, with their ids.
#[derive(Default)]
pub(super) struct PostProcessFns {
    fns: Vec<(usize, PostProcessFn)>,
    next_id: usize,
    motion_preference: Rc<Cell<MotionPreference>>,
}

impl PostProcessFns {
    /// Whether no function is registered.
    pub(super) const fn is_empty(&self) -> bool {
        self.fns.is_empty()
    }

    /// Run every function on `buffer`, in order, with `delta_seconds` in
    /// milliseconds.
    pub(super) fn run(&mut self, buffer: &mut OptimizedBuffer, delta_seconds: f64) {
        let delta_ms = delta_seconds * 1000.0;
        for (_, function) in &mut self.fns {
            function(buffer, delta_ms);
        }
    }

    /// Drop every function.
    pub(super) fn clear(&mut self) {
        self.fns.clear();
    }
}

impl CliRenderer {
    /// Register a function that changes each finished frame, and return its
    /// id for [`remove_post_process_fn`](Self::remove_post_process_fn).
    ///
    /// The functions run in the order they were added, after the tree draws
    /// into the frame buffer and before the frame goes to the terminal, on
    /// both [`render_frame`](Self::render_frame) and
    /// [`render_frame_headless`](Self::render_frame_headless). Each gets the
    /// buffer and the frame delta in milliseconds. While any function is
    /// registered, [`reuse_clean_frames`](Self::reuse_clean_frames) reuses no
    /// frame, because a function can change the buffer on every frame. A
    /// renderer never gives the same id twice. Upstream parity:
    /// `addPostProcessFn` (`renderer.ts:4186-4188`).
    pub fn add_post_process_fn(
        &mut self,
        function: impl FnMut(&mut OptimizedBuffer, f64) + 'static,
    ) -> usize {
        let id = self.post_process.next_id;
        self.post_process.next_id += 1;
        self.post_process.fns.push((id, Box::new(function)));
        id
    }

    /// Remove the function with `id`; returns whether one was registered.
    ///
    /// Upstream parity: `removePostProcessFn` (`renderer.ts:4190-4192`),
    /// which compares functions by identity.
    pub fn remove_post_process_fn(&mut self, id: usize) -> bool {
        let before = self.post_process.fns.len();
        self.post_process.fns.retain(|(fn_id, _)| *fn_id != id);
        self.post_process.fns.len() != before
    }

    /// Remove every post-process function.
    ///
    /// Upstream parity: `clearPostProcessFns` (`renderer.ts:4194-4196`).
    /// [`destroy`](Self::destroy) clears them too.
    pub fn clear_post_process_fns(&mut self) {
        self.post_process.clear();
    }

    /// Enable or disable reduced-motion mode (`prefers_reduced_motion`) for
    /// composable [`CellEffect`] passes registered via [`Self::add_cell_effect`].
    pub fn set_prefers_reduced_motion(&mut self, reduced: bool) {
        self.post_process
            .motion_preference
            .set(MotionPreference::from_reduced(reduced));
    }

    /// Return whether reduced-motion mode is active on this renderer.
    #[must_use]
    pub fn prefers_reduced_motion(&self) -> bool {
        self.post_process.motion_preference.get().is_reduced()
    }

    /// Register a composable, scissor-aware [`CellEffect`] that runs on every
    /// rendered frame using normalized [`Duration`] deltas and the renderer's
    /// [`Self::prefers_reduced_motion`] setting.
    ///
    /// Returns the post-process ID that can be removed with
    /// [`Self::remove_post_process_fn`].
    pub fn add_cell_effect(&mut self, mut effect: impl CellEffect + 'static) -> usize {
        let motion = Rc::clone(&self.post_process.motion_preference);
        self.add_post_process_fn(move |buffer, delta_ms| {
            let secs = if delta_ms.is_finite() && delta_ms > 0.0 {
                delta_ms / 1000.0
            } else {
                0.0
            };
            let ctx = EffectContext::new(Duration::from_secs_f64(secs)).with_motion(motion.get());
            effect.apply_effect(buffer, &ctx);
        })
    }
}

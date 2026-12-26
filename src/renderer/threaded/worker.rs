//! Render-thread implementation for the threaded renderer.

mod frame;
mod loop_;

#[cfg(test)]
pub(super) use frame::{render_diff, render_full};
pub(super) use loop_::render_thread_main;
#[cfg(test)]
pub(super) use loop_::{arm_terminal, filter_terminal_input, finish_shutdown};

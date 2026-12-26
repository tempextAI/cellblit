//! E2E tests for full render cycle with frame validation.
//!
//! Tests complete render cycle from initialization through multiple frames to cleanup.
//! Verifies diff rendering, ANSI output correctness, and frame sequence behavior.

#![allow(clippy::uninlined_format_args)] // Clarity over style in test code

mod common;

use common::harness::E2EHarness;
use common::mock_terminal::MockTerminal;
use cellblit as opentui;
use opentui::ansi::AnsiWriter;
use opentui::buffer::{BoxStyle, OptimizedBuffer};
use opentui::grapheme_pool::GraphemePool;
use opentui::renderer::{BufferDiff, Renderer, RendererOptions};
use opentui::style::TextAttributes;
use opentui::{Cell, Rgba, Style};
use std::io::Write;

#[path = "e2e_render_cycle/ansi.rs"]
mod ansi;
#[path = "e2e_render_cycle/render_cycle.rs"]
mod render_cycle;

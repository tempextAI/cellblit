//! E2E tests for input injection and output verification.

mod common;

use common::harness::E2EHarness;
use common::mock_terminal::MockTerminal;
use cellblit as opentui;
use opentui::buffer::OptimizedBuffer;
use opentui::error::Error;
use opentui::input::{Event, KeyCode, MouseEventKind};
use opentui::renderer::BufferDiff;
use opentui::terminal::Terminal;
use opentui::{EditBuffer, EditorView, Style};
use opentui::{Renderer, Rgba};

#[path = "e2e_input_output/tests_1.rs"]
mod e2e_input_output_tests_1;
#[path = "e2e_input_output/tests_2.rs"]
mod e2e_input_output_tests_2;

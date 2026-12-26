//! Shared test writers and renderer builders.

use super::super::{RenderCommand, RenderReply, ThreadedRenderStats, ThreadedRenderer};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::RendererOptions;
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Instant;

#[derive(Clone)]
pub(super) struct CapturingWriter(pub(super) Rc<RefCell<Vec<u8>>>);

impl Write for CapturingWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Build a threaded renderer with every terminal feature disabled, so the
/// render thread starts without needing a real terminal.
pub(super) fn test_threaded_renderer(width: u32, height: u32) -> ThreadedRenderer {
    ThreadedRenderer::new_with_options(
        width,
        height,
        RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
    )
    .expect("test renderer creation should succeed with disabled options")
}

/// Build a renderer around caller-owned channel ends for command tests.
pub(super) fn disconnected_test_renderer(
    tx: SyncSender<RenderCommand>,
    rx: Receiver<RenderReply>,
) -> ThreadedRenderer {
    ThreadedRenderer {
        tx,
        rx,
        handle: None,
        back_buffer: Some(OptimizedBuffer::new(1, 1)),
        grapheme_pool: GraphemePool::new(),
        link_pool: LinkPool::new(),
        width: 1,
        height: 1,
        background: Rgba::BLACK,
        stats: ThreadedRenderStats::default(),
        throughput: crate::renderer::RenderThroughputStats::default(),
        last_present_at: Instant::now(),
        sync_output_override: None,
        remote_override: None,
        scroll_optimization: false,
    }
}

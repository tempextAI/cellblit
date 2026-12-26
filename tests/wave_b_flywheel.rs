//! Behavioral tests for Wave B flywheel enhancements:
//! - `CliRenderer::with_terminal_config_and_writer` and `with_terminal_unmanaged_writer`
//! - `Renderer::front_hit_grid` exposure

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::color::Rgba;
use cellblit::renderer::Renderer;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, Renderable, RenderableOptions, TextRenderable,
};

#[derive(Clone, Default)]
struct SharedSink {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl SharedSink {
    fn snapshot(&self) -> Vec<u8> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Write for SharedSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn cli_renderer_full_screen_writer_constructors_emit_retained_tree_to_writer() -> io::Result<()> {
    let unmanaged_sink = SharedSink::default();
    let config = CliRendererConfig {
        width: 24,
        height: 4,
        use_mouse: false,
        ..CliRendererConfig::default()
    };
    let mut unmanaged = CliRenderer::with_terminal_unmanaged_writer(
        config.clone(),
        Box::new(unmanaged_sink.clone()),
    )?;
    assert!(
        unmanaged_sink.snapshot().is_empty(),
        "unmanaged writer CliRenderer must write zero startup escape bytes"
    );
    unmanaged.root().add(Box::new(TextRenderable::new(
        "greeting",
        "Retained writer",
        RenderableOptions {
            left: 1,
            top: 1,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));
    unmanaged.render_frame()?;
    let bytes_before_drop = unmanaged_sink.snapshot();
    drop(unmanaged);
    let bytes_after_drop = unmanaged_sink.snapshot();
    assert_eq!(
        bytes_before_drop.len(),
        bytes_after_drop.len(),
        "unmanaged writer CliRenderer must write zero teardown bytes on drop"
    );
    let mut vt = vt100::Parser::new(
        std::num::NonZeroU16::new(4).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(24).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    vt.process(&bytes_after_drop);
    assert!(
        vt.screen().contents().contains("Retained writer"),
        "vt100 parsed output must render retained text: {:?}",
        vt.screen().contents()
    );

    // Managed writer constructor emits alt-screen startup and teardown bytes to the writer.
    let managed_sink = SharedSink::default();
    let mut managed =
        CliRenderer::with_terminal_config_and_writer(config, Box::new(managed_sink.clone()))?;
    let startup_len = managed_sink.snapshot().len();
    assert!(
        startup_len > 0,
        "managed writer CliRenderer must write startup terminal sequences to writer"
    );
    managed.root().add(Box::new(TextRenderable::new(
        "managed-label",
        "Managed frame",
        RenderableOptions {
            left: 0,
            top: 0,
            fg: Some(Rgba::GREEN),
            ..Default::default()
        },
    )));
    managed.render_frame()?;
    let before_drop = managed_sink.snapshot().len();
    drop(managed);
    let after_drop = managed_sink.snapshot();
    assert!(
        after_drop.len() > before_drop,
        "managed writer CliRenderer must write teardown sequences on drop"
    );
    assert!(
        String::from_utf8_lossy(&after_drop).contains("Managed frame"),
        "managed writer output must include rendered text"
    );
    Ok(())
}

#[test]
fn renderer_front_hit_grid_reflects_presented_hit_areas() -> io::Result<()> {
    let mut renderer = Renderer::new_unmanaged_with_writer(16, 4, Box::new(io::sink()))?;
    renderer.register_hit_area(2, 1, 5, 2, 77);
    assert_eq!(
        renderer.front_hit_grid().test(3, 1),
        None,
        "hit area must stay in back grid until present()"
    );
    renderer.present()?;
    assert_eq!(renderer.front_hit_grid().test(3, 1), Some(77));
    assert_eq!(renderer.front_hit_grid().test(0, 0), None);
    Ok(())
}

//! Cycle 18 upstream parity tests for `anomalyco/opentui` `v0.9.11`–`v0.9.12`
//! (`#2228` `on_layout_changed`, crop, and pixel resolution; `#2229`–`#2230`
//! Kitty file transport Windows refusal).

use std::io;
use std::sync::{Arc, Mutex, mpsc};

use cellblit::input::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::renderer::ScreenMode;
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, KittyFileTransportPlatform,
    KittyFileTransportState, KittyImageTransport, PixelResolution, Renderable, RenderableOptions,
    ScrollBoxOptions, ScrollBoxRenderable, TextRenderable, kitty_file_transport_eligible,
    kitty_file_transport_platform_supported,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn take_bytes(&self) -> Vec<u8> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    }
}

impl io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn drain_events<T>(rx: &mpsc::Receiver<T>) -> Vec<T> {
    rx.try_iter().collect()
}

#[test]
fn t1_on_layout_changed_fires_on_tree_and_size_changes_not_scroll_or_unchanged() -> TestResult {
    let mut renderer = CliRenderer::new(10, 2);
    let (tx, rx) = mpsc::channel::<(u32, u32)>();
    let id = renderer.on_layout_changed(move |width, height| {
        let _ = tx.send((width, height));
    });

    // Adding a widget changes layout -> fires root size on render.
    let text = TextRenderable::new(
        "headline",
        "a fairly long line",
        RenderableOptions {
            width: Some(10),
            height: Some(2),
            ..RenderableOptions::default()
        },
    );
    renderer.root().add(Box::new(text));
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), vec![(10, 2)]);

    // Resizing the renderer fires the new root size.
    renderer.resize(20, 1);
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), vec![(20, 1)]);

    // Negative control 1: identical frame with unchanged layout must not fire.
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), Vec::<(u32, u32)>::new());

    // Replacing tree with a ScrollBox changes layout -> fires once.
    renderer.root().clear_children();
    let mut scroll = ScrollBoxRenderable::new(
        "scroller",
        RenderableOptions {
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        ScrollBoxOptions {
            content_height: 3,
            ..ScrollBoxOptions::default()
        },
    );
    scroll.add(Box::new(TextRenderable::new(
        "lines",
        "1\n2\n3",
        RenderableOptions {
            width: Some(20),
            height: Some(3),
            ..RenderableOptions::default()
        },
    )));
    let scroll_handle = scroll.handle();
    renderer.root().add(Box::new(scroll));
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), vec![(20, 1)]);

    // Negative control 2: mouse-wheel scrolling dirties the ScrollBox but does
    // not change layout geometry, so on_layout_changed must stay silent.
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        0,
        0,
        MouseButton::None,
        MouseEventKind::ScrollDown,
    ));
    assert!(renderer.root().is_subtree_dirty());
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), Vec::<(u32, u32)>::new());

    // Resizing a child without resizing the renderer fires the root size.
    let Some(scroll_node) = renderer.root().get_renderable_by_handle_mut(scroll_handle) else {
        return Err("scroll box handle missing before resize".into());
    };
    scroll_node.set_width(Some(10));
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), vec![(20, 1)]);

    // Negative control 3: removing the callback suppresses further delivery
    // and duplicate removal returns false.
    assert!(renderer.remove_layout_changed_callback(id));
    assert!(!renderer.remove_layout_changed_callback(id));
    renderer.resize(30, 4);
    renderer.render_frame_headless();
    assert_eq!(drain_events(&rx), Vec::<(u32, u32)>::new());

    Ok(())
}

#[test]
fn t2_on_layout_changed_runs_before_draw_on_terminal_render_frame_and_clears() -> TestResult {
    let writer = SharedWriter::default();
    let config = CliRendererConfig {
        width: 16,
        height: 4,
        screen_mode: ScreenMode::AlternateScreen,
        testing: true,
        ..CliRendererConfig::default()
    };
    let mut renderer = CliRenderer::with_terminal_config_and_writer(config, Box::new(writer))?;
    renderer.set_reuse_clean_frames(true);

    let (order_tx, order_rx) = mpsc::channel::<&'static str>();
    let layout_tx = order_tx.clone();
    let _id = renderer.on_layout_changed(move |w, h| {
        if (w, h) == (16, 4) {
            let _ = layout_tx.send("layout");
        }
    });
    renderer.add_post_process_fn(move |_buf, _dt| {
        let _ = order_tx.send("draw");
    });

    let panel = BoxRenderable::new(
        "panel",
        RenderableOptions {
            left: 1,
            top: 1,
            width: Some(8),
            height: Some(2),
            ..RenderableOptions::default()
        },
        BoxWidgetOptions::default(),
    );
    let panel_handle = panel.handle();
    renderer.root().add(Box::new(panel));

    // Layout callback must fire before post-process draw on first frame.
    renderer.render_frame()?;
    assert_eq!(drain_events(&order_rx), vec!["layout", "draw"]);

    // Identical frame skips layout callback while post-process still draws.
    renderer.render_frame()?;
    assert_eq!(drain_events(&order_rx), vec!["draw"]);

    // Toggling child visibility changes layout -> fires before draw again.
    let Some(node) = renderer.root().get_renderable_by_handle_mut(panel_handle) else {
        return Err("panel handle missing".into());
    };
    node.set_visible(false);
    renderer.render_frame()?;
    assert_eq!(drain_events(&order_rx), vec!["layout", "draw"]);

    // Clearing callbacks stops further layout notifications.
    renderer.clear_layout_changed_callbacks();
    let Some(node) = renderer.root().get_renderable_by_handle_mut(panel_handle) else {
        return Err("panel handle missing before restore".into());
    };
    node.set_visible(true);
    renderer.render_frame()?;
    assert_eq!(drain_events(&order_rx), vec!["draw"]);

    Ok(())
}

#[test]
fn t3_pixel_resolution_reports_csi14t_and_clears_on_resize() -> TestResult {
    let writer = SharedWriter::default();
    let config = CliRendererConfig {
        width: 80,
        height: 24,
        screen_mode: ScreenMode::AlternateScreen,
        testing: true,
        ..CliRendererConfig::default()
    };
    let mut renderer = CliRenderer::with_terminal_config_and_writer(config, Box::new(writer))?;
    assert_eq!(renderer.resolution(), None);

    // Send CSI 14 t query, then feed terminal reply (480px high x 800px wide).
    assert!(renderer.query_cell_pixel_size()?);
    let _ = renderer.filter_input(b"\x1b[4;480;800t");
    assert_eq!(renderer.resolution(), Some(PixelResolution::new(800, 480)));

    // Negative control: resize clears pixel resolution until terminal answers again.
    renderer.try_resize(100, 24)?;
    assert_eq!(renderer.resolution(), None);

    Ok(())
}

#[test]
fn t4_kitty_file_transport_eligibility_and_windows_refusal_contract() -> TestResult {
    // Platform refusal contract (#2230): Windows refuses file transport before
    // writing any probe; Unix allows local non-tmux Kitty panes only.
    assert_eq!(kitty_file_transport_platform_supported(), !cfg!(windows));
    assert!(kitty_file_transport_eligible(
        KittyFileTransportPlatform::Unix,
        false,
        false,
        true,
    ));
    assert!(!kitty_file_transport_eligible(
        KittyFileTransportPlatform::Windows,
        false,
        false,
        true,
    ));
    assert!(!kitty_file_transport_eligible(
        KittyFileTransportPlatform::Unix,
        true,
        false,
        true,
    ));
    assert!(!kitty_file_transport_eligible(
        KittyFileTransportPlatform::Unix,
        false,
        true,
        true,
    ));
    assert!(!kitty_file_transport_eligible(
        KittyFileTransportPlatform::Unix,
        false,
        false,
        false,
    ));

    // End-to-end terminal-backed negative control: remote pane refuses file
    // transport with Unsupported and writes zero Kitty probe sequences.
    let sink = SharedWriter::default();
    let config = CliRendererConfig {
        width: 40,
        height: 12,
        screen_mode: ScreenMode::MainScreen,
        use_kitty_keyboard: None,
        use_mouse: false,
        testing: true,
        remote: Some(true),
        ..CliRendererConfig::default()
    };
    let mut renderer =
        CliRenderer::with_terminal_config_and_writer(config, Box::new(sink.clone()))?;
    renderer.capabilities_mut().kitty_graphics = true;
    renderer.capabilities_mut().tmux = false;
    let _ = sink.take_bytes();

    renderer.set_kitty_image_transport(KittyImageTransport::File);
    renderer.render_frame()?;
    assert_eq!(
        renderer.kitty_image_transport_status().file_state,
        KittyFileTransportState::Unsupported
    );
    let emitted = String::from_utf8_lossy(&sink.take_bytes()).into_owned();
    assert!(!emitted.contains("\x1b_G"));

    Ok(())
}

use super::*;
use crate::cell::CellContent;
use crate::retained::{BoxRenderable, BoxWidgetOptions, RenderableOptions, TextRenderable};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_cli_renderer_headless_basic() {
    let mut renderer = create_headless_renderer(80, 24);
    assert!(!renderer.reuse_clean_frames());
    assert!(renderer.needs_redraw());
    renderer.set_reuse_clean_frames(true);
    assert!(renderer.reuse_clean_frames());
    renderer.set_background_color(Rgba::TRANSPARENT);

    renderer.root().add(Box::new(TextRenderable::new(
        "title",
        "Hello",
        RenderableOptions {
            left: 10,
            top: 5,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    let buffer = renderer.render_frame_headless();
    assert_eq!(
        buffer.get(10, 5).map(|cell| cell.content),
        Some(CellContent::Char('H'))
    );
    assert!(!renderer.needs_redraw());

    // Clean frame keeps the existing buffer and hit grid.
    let buffer = renderer.render_frame_headless();
    assert_eq!(
        buffer.get(10, 5).map(|cell| cell.content),
        Some(CellContent::Char('H'))
    );
    assert!(!renderer.needs_redraw());

    // Moving the node marks it dirty and triggers a redraw.
    if let Some(title) = renderer.root().find_descendant_mut("title") {
        title.set_position(12, 6);
    }
    assert!(renderer.needs_redraw());
    let buffer = renderer.render_frame_headless();
    assert_eq!(
        buffer.get(10, 5).map(|cell| cell.content),
        Some(CellContent::Empty)
    );
    assert_eq!(
        buffer.get(12, 6).map(|cell| cell.content),
        Some(CellContent::Char('H'))
    );
    assert!(!renderer.needs_redraw());

    // Background color change invalidates the cached clean frame.
    renderer.set_background_color(Rgba::BLUE);
    assert!(renderer.needs_redraw());
    let buffer = renderer.render_frame_headless();
    assert_eq!(buffer.get(0, 0).map(|cell| cell.bg), Some(Rgba::BLUE));
    assert!(!renderer.needs_redraw());

    // Explicit request_render and resize invalidate the cached clean frame.
    renderer.request_render();
    assert!(renderer.needs_redraw());
    assert!(renderer.take_render_request());
    renderer.render_frame_headless();
    assert!(!renderer.needs_redraw());

    renderer.resize(40, 12);
    assert!(renderer.needs_redraw());
    let buffer = renderer.render_frame_headless();
    assert_eq!((buffer.width(), buffer.height()), (40, 12));
    assert!(!renderer.needs_redraw());
}

#[test]
fn test_cli_renderer_config_and_frame_callbacks() {
    let mut renderer = create_headless_renderer_with_config(CliRendererConfig {
        width: 12,
        height: 4,
        background_color: Rgba::from_rgba_u8(1, 2, 3, 4),
        ..CliRendererConfig::default()
    });
    assert_eq!(renderer.terminal_width(), 12);
    assert_eq!(renderer.terminal_height(), 4);

    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let callback_calls = std::rc::Rc::clone(&calls);
    renderer.set_frame_callback(move |_| callback_calls.set(callback_calls.get() + 1));
    renderer.render_frame_headless();
    assert_eq!(calls.get(), 1);

    renderer.clear_frame_callbacks();
    renderer.render_frame_headless();
    assert_eq!(calls.get(), 1);
}

/// Every option set to something other than its default, so a field that
/// is dropped on the way through a constructor shows up as a mismatch.
fn non_default_options() -> CliRendererConfig {
    CliRendererConfig {
        width: 80,
        height: 24,
        background_color: Rgba::TRANSPARENT,
        external_output_mode: ExternalOutputMode::CaptureStdout,
        target_fps: 60,
        max_fps: 120,
        use_thread: false,
        debounce_delay: 25,
        memory_snapshot_interval: 5_000,
        max_stat_samples: 64,
        gather_stats: true,
        exit_on_ctrl_c: false,
        exit_signals: Some(vec!["SIGTERM".to_owned(), "SIGINT".to_owned()]),
        screen_mode: ScreenMode::MainScreen,
        footer_height: Some(6),
        experimental_split_height: Some(5),
        use_alternate_screen: false,
        use_kitty_keyboard: None,
        auto_focus: false,
        use_console: false,
        console_mode: ConsoleMode::Disabled,
        open_console_on_error: false,
        use_mouse: false,
        enable_mouse_movement: false,
        kitty_image_transport: KittyImageTransport::Zlib,
        testing: true,
        remote: Some(true),
        console_options: ConsoleOptions {
            key_bindings: vec![
                ConsoleKeyBinding::new("y", ConsoleAction::CopySelection).with_ctrl(),
            ],
        },
    }
}

#[test]
fn test_renderer_options_defaults_match_upstream() {
    let options = CliRendererConfig::default();
    assert_eq!(
        options.external_output_mode,
        ExternalOutputMode::Passthrough
    );
    assert_eq!(options.target_fps, 30);
    assert_eq!(options.max_fps, 60);
    assert!(options.use_thread);
    assert_eq!(options.debounce_delay, 100);
    assert_eq!(options.memory_snapshot_interval, 0);
    assert_eq!(options.max_stat_samples, 300);
    assert!(!options.gather_stats);
    assert!(options.exit_on_ctrl_c);
    assert_eq!(options.exit_signals, None);
    assert_eq!(options.screen_mode, ScreenMode::AlternateScreen);
    assert_eq!(options.footer_height, None);
    assert_eq!(options.experimental_split_height, None);
    assert!(options.use_alternate_screen);
    assert_eq!(
        options.use_kitty_keyboard,
        Some(KittyKeyboardOptions::default())
    );
    assert!(options.auto_focus);
    assert!(options.use_console);
    assert_eq!(options.console_mode, ConsoleMode::ConsoleOverlay);
    assert!(options.open_console_on_error);
    assert!(options.use_mouse);
    assert!(options.enable_mouse_movement);
    assert_eq!(options.kitty_image_transport, KittyImageTransport::Raw);
    assert!(!options.testing);
    assert_eq!(options.remote, None);
    assert!(
        options.console_options.key_bindings.is_empty(),
        "expected empty, got {:?}",
        options.console_options.key_bindings
    );
}

#[test]
fn test_renderer_without_options_gets_the_defaults() {
    // The compatibility guarantee: a caller that never mentions options is
    // unaffected by their existence.
    let renderer = create_headless_renderer(80, 24);
    assert_eq!(renderer.config(), &CliRendererConfig::default());

    let from_config = create_headless_renderer_with_config(CliRendererConfig::default());
    assert_eq!(from_config.config(), &CliRendererConfig::default());
}

#[test]
fn test_renderer_options_round_trip_headless() {
    let renderer = create_headless_renderer_with_config(CliRendererConfig {
        width: 100,
        height: 30,
        ..non_default_options()
    });

    assert_eq!(renderer.terminal_width(), 100);
    assert_eq!(renderer.terminal_height(), 30);

    let carried = renderer.config();
    assert_eq!(
        carried.external_output_mode,
        ExternalOutputMode::CaptureStdout
    );
    assert_eq!(carried.target_fps, 60);
    assert_eq!(carried.max_fps, 120);
    assert!(!carried.use_thread);
    assert_eq!(carried.debounce_delay, 25);
    assert_eq!(carried.memory_snapshot_interval, 5_000);
    assert_eq!(carried.max_stat_samples, 64);
    assert!(carried.gather_stats);
    assert!(!carried.exit_on_ctrl_c);
    assert_eq!(
        carried.exit_signals,
        Some(vec!["SIGTERM".to_owned(), "SIGINT".to_owned()])
    );
    assert_eq!(carried.screen_mode, ScreenMode::MainScreen);
    assert_eq!(carried.footer_height, Some(6));
    assert_eq!(carried.experimental_split_height, Some(5));
    assert!(!carried.use_alternate_screen);
    assert_eq!(carried.use_kitty_keyboard, None);
    assert!(!carried.auto_focus);
    assert!(!carried.use_console);
    assert_eq!(carried.console_mode, ConsoleMode::Disabled);
    assert!(!carried.open_console_on_error);
    assert!(!carried.use_mouse);
    assert!(!carried.enable_mouse_movement);
    assert_eq!(carried.kitty_image_transport, KittyImageTransport::Zlib);
    assert!(carried.testing);
    assert_eq!(carried.remote, Some(true));
    assert_eq!(carried.console_options.key_bindings.len(), 1);
    assert_eq!(carried.console_options.key_bindings[0].name, "y");
    assert!(carried.console_options.key_bindings[0].ctrl);
    assert_eq!(
        carried.console_options.key_bindings[0].action,
        ConsoleAction::CopySelection
    );
}

#[test]
fn test_renderer_options_are_mutable_after_construction() {
    let mut renderer = create_headless_renderer(80, 24);
    renderer.config_mut().use_mouse = false;
    assert!(!renderer.config().use_mouse);

    renderer.set_config(non_default_options());
    assert_eq!(renderer.config(), &non_default_options());
}

#[test]
#[expect(deprecated, reason = "the forwarders are what this test covers")]
fn test_deprecated_option_entry_points_still_carry() {
    // The 0.9.0 fold-in breaks exhaustive struct literals and nothing else:
    // the old two-argument entry points keep their original meaning, taking
    // size and background from the first argument and the nine carried
    // options from the second.
    let renderer = create_headless_renderer_with_options(
        CliRendererConfig {
            width: 100,
            height: 30,
            ..CliRendererConfig::default()
        },
        non_default_options(),
    );
    assert_eq!(renderer.terminal_width(), 100);
    assert_eq!(renderer.terminal_height(), 30);
    assert_eq!(renderer.options().target_fps, 60);
    assert!(!renderer.options().use_mouse);

    // set_options leaves the applied size alone, as it always did.
    let mut renderer = create_headless_renderer(80, 24);
    renderer.set_options(CliRendererConfig {
        width: 999,
        height: 999,
        ..non_default_options()
    });
    assert_eq!(renderer.terminal_width(), 80);
    assert_eq!(renderer.terminal_height(), 24);
    assert_eq!(renderer.options().target_fps, 60);
}

#[test]
fn test_kitty_keyboard_flags() {
    // Bit values are the Kitty protocol's own.
    assert_eq!(KittyKeyboardOptions::default().flags(), 0b101);
    assert_eq!(
        KittyKeyboardOptions {
            disambiguate: false,
            alternate_keys: false,
            events: false,
            all_keys_as_escapes: false,
            report_text: false,
        }
        .flags(),
        0
    );
    assert_eq!(
        KittyKeyboardOptions {
            disambiguate: true,
            alternate_keys: true,
            events: true,
            all_keys_as_escapes: true,
            report_text: true,
        }
        .flags(),
        0b1_1111
    );
}

#[test]
fn test_console_key_binding_builders() {
    let binding = ConsoleKeyBinding::new("down", ConsoleAction::ScrollToBottom).with_shift();
    assert_eq!(binding.name, "down");
    assert!(binding.shift);
    assert!(!binding.ctrl);
    assert_eq!(binding.action, ConsoleAction::ScrollToBottom);
}

#[test]
fn test_headless_set_title_is_a_silent_success() {
    let mut renderer = create_headless_renderer(80, 24);
    assert!(renderer.set_title("genesis").is_ok());
    // Repeated and empty titles are fine; there is nothing to write to.
    assert!(renderer.set_title("").is_ok());
}

#[test]
fn test_headless_color_scheme_is_unknown() {
    let renderer = create_headless_renderer(80, 24);
    assert_eq!(renderer.color_scheme(), ColorScheme::Unknown);
}

/// A renderable that records every lifecycle pass it is told about, so
/// hook ordering and the frame counter are observable from a test.
#[derive(Debug)]
struct PassRecorder {
    state: crate::retained::RenderableState,
    label: &'static str,
    seen: std::rc::Rc<std::cell::RefCell<Vec<(&'static str, u64)>>>,
    own_passes: u64,
}

impl PassRecorder {
    fn new(
        label: &'static str,
        seen: &std::rc::Rc<std::cell::RefCell<Vec<(&'static str, u64)>>>,
    ) -> Self {
        Self {
            state: crate::retained::RenderableState {
                id: label.to_string(),
                ..Default::default()
            },
            label,
            seen: std::rc::Rc::clone(seen),
            own_passes: 0,
        }
    }
}

impl Renderable for PassRecorder {
    fn state(&self) -> &crate::retained::RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut crate::retained::RenderableState {
        &mut self.state
    }

    fn on_lifecycle_pass(&mut self, pass: LifecyclePass) {
        // The hook reaches this renderable's own mutable state.
        self.own_passes += 1;
        self.seen.borrow_mut().push((self.label, pass.frame_id));
    }

    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
}

#[test]
fn test_frame_id_starts_at_zero_and_advances_once_per_pass() {
    let mut renderer = create_headless_renderer(20, 5);
    assert_eq!(renderer.frame_id(), 0);

    renderer.render_frame_headless();
    assert_eq!(renderer.frame_id(), 1);
    renderer.render_frame_headless();
    renderer.render_frame_headless();
    assert_eq!(renderer.frame_id(), 3);
}

#[test]
fn test_lifecycle_hook_runs_once_per_pass_with_the_frame_id() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut renderer = create_headless_renderer(20, 5);
    renderer
        .root()
        .add(Box::new(PassRecorder::new("only", &seen)));

    renderer.render_frame_headless();
    renderer.render_frame_headless();

    assert_eq!(&*seen.borrow(), &[("only", 1), ("only", 2)]);
}

#[test]
fn test_lifecycle_hook_visits_parents_before_children() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut parent = PassRecorder::new("parent", &seen);
    parent.add(Box::new(PassRecorder::new("first-child", &seen)));
    parent.add(Box::new(PassRecorder::new("second-child", &seen)));

    let mut renderer = create_headless_renderer(20, 5);
    renderer.root().add(Box::new(parent));
    renderer.render_frame_headless();

    assert_eq!(
        &*seen.borrow(),
        &[("parent", 1), ("first-child", 1), ("second-child", 1)]
    );
}

#[test]
fn test_lifecycle_hook_runs_on_hidden_renderables_too() {
    // A hidden renderable is not drawn but still ages.
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut hidden = PassRecorder::new("hidden", &seen);
    hidden.set_visible(false);

    let mut renderer = create_headless_renderer(20, 5);
    renderer.root().add(Box::new(hidden));
    renderer.render_frame_headless();

    assert_eq!(&*seen.borrow(), &[("hidden", 1)]);
}

#[test]
fn test_renderables_report_destroyed_once() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut node = PassRecorder::new("node", &seen);
    assert!(!node.is_destroyed());

    node.destroy();
    assert!(node.is_destroyed());
    // Destroying again does not un-destroy it.
    node.destroy();
    assert!(node.is_destroyed());
}

#[test]
fn test_destroy_recursive_marks_the_whole_subtree() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut parent = PassRecorder::new("parent", &seen);
    parent.add(Box::new(PassRecorder::new("child", &seen)));

    // destroy_recursive destroys children first, then the parent. The
    // parent then releases them, so check the parent and the depth.
    parent.destroy_recursive();
    assert!(parent.is_destroyed());
    assert_eq!(parent.children_count(), 0);
}

#[test]
fn test_renderer_reports_destroyed() {
    let mut renderer = create_headless_renderer(20, 5);
    assert!(!renderer.is_destroyed());
    renderer.destroy();
    assert!(renderer.is_destroyed());
    renderer.destroy();
    assert!(renderer.is_destroyed());
}

#[test]
fn test_cli_renderer_tree() {
    let mut renderer = create_headless_renderer(80, 24);

    // Add a box with a text child
    let mut box_widget = BoxRenderable::new(
        "container",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(40),
            height: Some(10),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            title: Some("Container".into()),
            ..Default::default()
        },
    );

    box_widget.add(Box::new(TextRenderable::new(
        "inner",
        "Inside the box",
        RenderableOptions {
            left: 2,
            top: 2,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    renderer.root().add(Box::new(box_widget));

    let buffer = renderer.render_frame_headless();

    // Box border should be rendered
    assert_ne!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );

    // Inner text should be rendered
    assert_eq!(
        buffer.get(2, 2).map(|cell| cell.content),
        Some(CellContent::Char('I'))
    );
}

#[test]
fn test_cli_renderer_dirty_tracking() -> Result<(), &'static str> {
    let mut renderer = create_headless_renderer(80, 24);
    assert!(
        !renderer.root().is_dirty(),
        "freshly constructed root starts clean"
    );
    assert!(
        renderer.needs_redraw(),
        "initial frame still needs redraw before frame 1"
    );
    renderer.root().add(Box::new(TextRenderable::new(
        "t1",
        "text",
        RenderableOptions::default(),
    )));

    // First frame: adding the child dirtied root, and frame 0 always paints.
    assert!(renderer.root().is_dirty());
    assert!(renderer.needs_redraw());
    assert_eq!(renderer.frame_id(), 0);
    let buffer = renderer.render_frame_headless();
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('t'))
    );
    assert_eq!(renderer.frame_id(), 1);
    // After render: clean
    assert!(!renderer.root().is_dirty());
    assert!(!renderer.needs_redraw());

    // Mutating a descendant marks it dirty and schedules a redraw.
    let child = renderer
        .root()
        .find_descendant_mut("t1")
        .ok_or("missing child t1")?;
    assert!(!child.is_dirty());
    child.set_position(5, 1);
    assert!(child.is_dirty());
    assert!(renderer.needs_redraw());

    let buffer = renderer.render_frame_headless();
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );
    assert_eq!(
        buffer.get(5, 1).map(|cell| cell.content),
        Some(CellContent::Char('t'))
    );
    assert_eq!(renderer.frame_id(), 2);
    assert!(!renderer.needs_redraw());
    let child = renderer
        .root()
        .find_descendant("t1")
        .ok_or("missing child t1 after redraw")?;
    assert!(!child.is_dirty());
    Ok(())
}

/// Upstream #1147 / PR #1173: text mutated while its node was detached
/// froze on screen, because the render request was forwarded up a parent
/// chain that was momentarily broken and silently dropped.
///
/// A frame here redraws the whole tree from live state, so a change made
/// while the subtree was detached is on the very next frame after it is
/// re-attached — there is no request to lose.
#[test]
fn a_change_made_while_detached_reaches_the_next_frame() -> Result<(), &'static str> {
    let mut renderer = create_headless_renderer(20, 4);
    let mut container = RootRenderable::new("container");
    container.add(Box::new(TextRenderable::new(
        "leaf",
        "old",
        RenderableOptions {
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));
    let container_handle = container.handle();
    renderer.root().add(Box::new(container));
    let initial = renderer.render_frame_headless();
    assert_eq!(
        initial.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('o'))
    );

    let mut detached = renderer
        .root()
        .detach_handle(container_handle)
        .ok_or("the container is a direct child")?;
    // Mutated while nothing links it to the renderer.
    let leaf = detached
        .find_descendant_mut("leaf")
        .ok_or("the leaf is still in the detached subtree")?;
    leaf.state_mut().left = 4;
    leaf.mark_dirty();
    renderer.root().add(detached);

    let buffer = renderer.render_frame_headless();
    assert_eq!(
        buffer.get(4, 0).map(|cell| cell.content),
        Some(CellContent::Char('o')),
        "the detached-time change must be drawn once the subtree is back"
    );
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty),
        "the old position must not persist"
    );
    Ok(())
}

#[test]
fn test_cli_renderer_remove_child() {
    let mut renderer = create_headless_renderer(80, 24);
    renderer.root().add(Box::new(TextRenderable::new(
        "t1",
        "first",
        RenderableOptions::default(),
    )));

    assert_eq!(renderer.root().children_count(), 1);
    renderer.root().remove("t1");
    assert_eq!(renderer.root().children_count(), 0);
    assert!(renderer.root().is_dirty());
}

#[test]
fn test_cli_renderer_find_descendant() {
    let mut renderer = create_headless_renderer(80, 24);

    let mut container = BoxRenderable::new(
        "box",
        RenderableOptions {
            width: Some(20),
            height: Some(5),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            ..Default::default()
        },
    );

    container.add(Box::new(TextRenderable::new(
        "nested",
        "deep",
        RenderableOptions {
            left: 1,
            top: 1,
            ..Default::default()
        },
    )));

    renderer.root().add(Box::new(container));

    assert!(renderer.root().find_descendant("nested").is_some());
    assert!(renderer.root().find_descendant("nonexistent").is_none());
}

#[test]
fn replay_reset_with_options_refuses_a_headless_renderer_without_a_render() {
    let mut renderer = create_headless_renderer(20, 5);
    let error = renderer
        .reset_split_footer_for_replay_with(
            crate::renderer::SplitFooterReplayResetOptions::new().with_clear_saved_lines(true),
        )
        .expect_err("a headless renderer has no footer to reset");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        error.to_string(),
        "resetting the footer for replay needs split-footer mode"
    );
    assert!(!renderer.take_render_request());
    renderer.destroy();
    assert!(
        renderer
            .reset_split_footer_for_replay_with(
                crate::renderer::SplitFooterReplayResetOptions::default()
            )
            .is_ok()
    );
    assert!(!renderer.take_render_request());
}

#[test]
fn cancelling_a_file_transport_reports_cancelled_and_requests_a_render() -> TestResult {
    let mut renderer = create_headless_renderer(20, 5);
    renderer.set_kitty_image_transport(KittyImageTransport::File);
    assert!(renderer.take_render_request());
    renderer.cancel_kitty_image_transport();
    assert!(renderer.take_render_request());
    let status = renderer.kitty_image_transport_status();
    assert_eq!(status.requested, KittyImageTransport::File);
    assert_eq!(status.file_state, KittyFileTransportState::Cancelled);
    assert_eq!(status.pending_files, 0);
    assert_eq!(status.pending_bytes, 0);
    renderer.render_frame()?;
    assert_eq!(
        renderer.kitty_image_transport_status().file_state,
        KittyFileTransportState::Cancelled
    );
    Ok(())
}

/// Changed row C1 for requirement R014
/// (`kitty-transport-status-tests-2026-10-30.md`): a transport change
/// keeps the file state, as upstream's does.
#[test]
fn a_new_transport_request_keeps_the_cancelled_file_state() {
    let mut renderer = create_headless_renderer(20, 5);
    renderer.set_kitty_image_transport(KittyImageTransport::File);
    renderer.cancel_kitty_image_transport();
    renderer.set_kitty_image_transport(KittyImageTransport::Raw);
    let raw = renderer.kitty_image_transport_status();
    assert_eq!(raw.file_state, KittyFileTransportState::Cancelled);
    assert_eq!(raw.fallback, KittyImageTransportFallback::None);
    renderer.set_kitty_image_transport(KittyImageTransport::File);
    let file = renderer.kitty_image_transport_status();
    assert_eq!(file.file_state, KittyFileTransportState::Cancelled);
    assert_eq!(file.fallback, KittyImageTransportFallback::None);
}

#[test]
fn cancelling_after_destroy_does_nothing() {
    let mut renderer = create_headless_renderer(20, 5);
    renderer.set_kitty_image_transport(KittyImageTransport::File);
    assert!(renderer.take_render_request());
    renderer.destroy();
    renderer.cancel_kitty_image_transport();
    assert!(!renderer.take_render_request());
    let status = renderer.kitty_image_transport_status();
    assert_eq!(status.requested, KittyImageTransport::File);
    // Changed row C2 for requirement R014: a headless
    // renderer reports `Disabled` for a file request.
    assert_eq!(status.file_state, KittyFileTransportState::Disabled);
}

#[test]
fn cli_renderer_root_uses_upstream_default_id() -> io::Result<()> {
    let mut headless = create_headless_renderer(20, 5);
    assert_eq!(
        headless.root().id(),
        "__root__",
        "headless CliRenderer root ID must match upstream __root__"
    );
    assert_ne!(
        headless.root().id(),
        "root",
        "negative control: legacy \"root\" ID must no longer be used"
    );

    let mut terminal_backed = CliRenderer::with_terminal_unmanaged_writer(
        CliRendererConfig {
            width: 20,
            height: 5,
            ..CliRendererConfig::default()
        },
        Box::new(Vec::<u8>::new()),
    )?;
    assert_eq!(
        terminal_backed.root().id(),
        "__root__",
        "terminal-backed CliRenderer root ID must match upstream __root__"
    );
    Ok(())
}

#[test]
fn cli_renderer_first_frame_paints_clean_nodes_and_reuses_unchanged_frames()
-> Result<(), &'static str> {
    let mut renderer = create_headless_renderer(20, 4);
    renderer.set_reuse_clean_frames(true);
    let label = TextRenderable::new(
        "greeting",
        "Hi",
        RenderableOptions {
            left: 2,
            top: 1,
            width: Some(2),
            height: Some(1),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    );
    assert!(!label.is_dirty(), "fresh child must start clean");
    renderer.root().add(Box::new(label));
    // Force even the root clean before frame 1 to prove frame 0 paints
    // regardless of initial node dirty flags.
    renderer.root().mark_clean();
    assert!(
        !renderer.root().is_subtree_dirty(),
        "entire tree is clean before frame 1"
    );
    assert!(
        renderer.needs_redraw(),
        "CliRenderer must still require initial frame 1 paint"
    );

    let frame1 = renderer.render_frame_headless();
    assert_eq!(
        frame1.get(2, 1).map(|cell| cell.content),
        Some(CellContent::Char('H')),
        "frame 1 must paint clean initial nodes"
    );
    assert!(!renderer.needs_redraw(), "after frame 1 renderer is clean");

    // Frame 2 with reuse_clean_frames enabled keeps the painted buffer.
    let frame2 = renderer.render_frame_headless();
    assert_eq!(
        frame2.get(2, 1).map(|cell| cell.content),
        Some(CellContent::Char('H')),
        "clean frame reuse must preserve painted cells"
    );

    // Negative control: mutating the child dirties the tree and updates frame 3.
    let child = renderer
        .root()
        .find_descendant_mut("greeting")
        .ok_or("greeting child missing")?;
    child.set_position(5, 2);
    assert!(
        renderer.needs_redraw(),
        "negative control: moving a child must invalidate clean-frame reuse"
    );
    let frame3 = renderer.render_frame_headless();
    assert_eq!(
        frame3.get(2, 1).map(|cell| cell.content),
        Some(CellContent::Empty),
        "old position must clear on dirty redraw"
    );
    assert_eq!(
        frame3.get(5, 2).map(|cell| cell.content),
        Some(CellContent::Char('H')),
        "new position must paint on dirty redraw"
    );
    Ok(())
}

#[test]
fn cli_renderer_present_pass_applies_opacity_scissors_z_order_fragments_and_hooks()
-> Result<(), &'static str> {
    use crate::buffer::ClipRect;
    use crate::cell::Cell;
    use crate::retained::{FragmentRenderable, RenderableState};
    use crate::style::Style;

    #[derive(Debug)]
    struct ClipContainer {
        state: RenderableState,
        clip: ClipRect,
    }

    impl Renderable for ClipContainer {
        fn state(&self) -> &RenderableState {
            &self.state
        }

        fn state_mut(&mut self) -> &mut RenderableState {
            &mut self.state
        }

        fn scissor_rect(&self) -> Option<ClipRect> {
            Some(self.clip)
        }

        fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
    }

    let mut renderer = create_headless_renderer_with_config(CliRendererConfig {
        width: 24,
        height: 8,
        background_color: Rgba::BLACK,
        ..CliRendererConfig::default()
    });
    renderer.set_verify_frame_diff(true);

    // 1. Opaque control box vs 0.5 opacity box vs nested 0.5 * 0.5 box.
    let solid = BoxRenderable::new(
        "solid",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(2),
            height: Some(1),
            opacity: 1.0,
            ..RenderableOptions::default()
        },
        BoxWidgetOptions {
            background_color: Some(Rgba::from_rgb_u8(200, 0, 0)),
            should_fill: true,
            ..BoxWidgetOptions::default()
        },
    );
    let mut half = BoxRenderable::new(
        "half",
        RenderableOptions {
            left: 3,
            top: 0,
            width: Some(4),
            height: Some(1),
            opacity: 0.5,
            ..RenderableOptions::default()
        },
        BoxWidgetOptions {
            background_color: Some(Rgba::from_rgb_u8(200, 0, 0)),
            should_fill: true,
            ..BoxWidgetOptions::default()
        },
    );
    let nested_half = BoxRenderable::new(
        "nested-half",
        RenderableOptions {
            left: 5,
            top: 1,
            width: Some(2),
            height: Some(1),
            opacity: 0.5,
            ..RenderableOptions::default()
        },
        BoxWidgetOptions {
            background_color: Some(Rgba::from_rgb_u8(200, 0, 0)),
            should_fill: true,
            ..BoxWidgetOptions::default()
        },
    );
    half.add(Box::new(nested_half));
    renderer.root().add(Box::new(solid));
    renderer.root().add(Box::new(half));

    // 2. Scissor clip container cuts child text at column 10.
    let mut clip_box = ClipContainer {
        state: RenderableState {
            id: "clip".to_owned(),
            left: 8,
            top: 0,
            width: Some(2),
            height: Some(1),
            ..RenderableState::default()
        },
        clip: ClipRect::new(8, 0, 2, 1),
    };
    clip_box.add(Box::new(TextRenderable::new(
        "clipped-text",
        "ABCD",
        RenderableOptions {
            left: 8,
            top: 0,
            width: Some(4),
            height: Some(1),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    )));
    renderer.root().add(Box::new(clip_box));

    // 3. Z-index ordering: higher z paints over lower z regardless of insertion order.
    renderer.root().add(Box::new(TextRenderable::new(
        "z-top",
        "T",
        RenderableOptions {
            left: 0,
            top: 2,
            width: Some(1),
            height: Some(1),
            z_index: 10,
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    )));
    renderer.root().add(Box::new(TextRenderable::new(
        "z-low",
        "L",
        RenderableOptions {
            left: 0,
            top: 2,
            width: Some(1),
            height: Some(1),
            z_index: 1,
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    )));

    // 4. FragmentRenderable paints its children and preserves hit testing.
    let frag_child = TextRenderable::new(
        "frag-child",
        "F",
        RenderableOptions {
            left: 4,
            top: 2,
            width: Some(1),
            height: Some(1),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    );
    let frag_child_handle = frag_child.handle();
    let frag = FragmentRenderable::new("frag").with_child(Box::new(frag_child));
    renderer.root().add(Box::new(frag));

    // 5. Destroyed node still in tree is skipped by render_with_commands (negative control).
    let mut destroyed_node = TextRenderable::new(
        "dead",
        "D",
        RenderableOptions {
            left: 8,
            top: 2,
            width: Some(1),
            height: Some(1),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    );
    destroyed_node.destroy();
    renderer.root().add(Box::new(destroyed_node));

    // 6. Closure draw hooks on a built-in node run during CliRenderer present pass.
    let mut hooked = TextRenderable::new(
        "hooked",
        "M",
        RenderableOptions {
            left: 1,
            top: 4,
            width: Some(1),
            height: Some(1),
            fg: Some(Rgba::WHITE),
            ..RenderableOptions::default()
        },
    );
    hooked.on_render_before(|buf, _| {
        buf.set(0, 4, Cell::new('<', Style::default()));
    });
    hooked.on_render_after(|buf, _| {
        buf.set(2, 4, Cell::new('>', Style::default()));
    });
    renderer.root().add(Box::new(hooked));

    let buf = renderer.render_frame_headless();
    let solid_r = buf.get(0, 0).ok_or("missing solid cell")?.bg.r;
    let half_r = buf.get(3, 0).ok_or("missing half cell")?.bg.r;
    let nested_r = buf.get(5, 1).ok_or("missing nested cell")?.bg.r;
    assert!(
        solid_r > 0.75,
        "negative control: opaque box must keep full red channel, got {solid_r}"
    );
    assert!(
        half_r < solid_r && half_r > 0.1,
        "0.5 opacity box must blend red over black background, got solid={solid_r}, half={half_r}"
    );
    assert!(
        nested_r < half_r && nested_r > 0.05,
        "nested opacity must compound over parent opacity, got half={half_r}, nested={nested_r}"
    );

    assert_eq!(
        buf.get(8, 0).map(|c| c.content),
        Some(CellContent::Char('A'))
    );
    assert_eq!(
        buf.get(9, 0).map(|c| c.content),
        Some(CellContent::Char('B'))
    );
    assert_eq!(
        buf.get(10, 0).map(|c| c.content),
        Some(CellContent::Empty),
        "scissor clip must block cells outside clip width"
    );

    assert_eq!(
        buf.get(0, 2).map(|c| c.content),
        Some(CellContent::Char('T')),
        "higher z-index must render on top"
    );
    assert_eq!(
        buf.get(4, 2).map(|c| c.content),
        Some(CellContent::Char('F')),
        "fragment child must render through command list"
    );
    assert_eq!(
        buf.get(8, 2).map(|c| c.content),
        Some(CellContent::Empty),
        "negative control: destroyed node must be skipped by render_with_commands"
    );
    assert_eq!(
        buf.get(0, 4).map(|c| c.content),
        Some(CellContent::Char('<')),
        "render_before closure hook must draw in CliRenderer pass"
    );
    assert_eq!(
        buf.get(1, 4).map(|c| c.content),
        Some(CellContent::Char('M'))
    );
    assert_eq!(
        buf.get(2, 4).map(|c| c.content),
        Some(CellContent::Char('>')),
        "render_after closure hook must draw in CliRenderer pass"
    );

    assert_eq!(
        renderer.hit_test(4, 2),
        Some(frag_child_handle),
        "fragment child hit testing must remain intact"
    );

    // Frame 2 band-repaint parity check: remove hooked node so band repaint
    // runs, mutate half opacity, and verify opacity still applies on band repaint.
    renderer.root().remove("hooked");
    renderer.render_frame_headless();
    if let Some(half_node) = renderer.root().find_descendant_mut("half") {
        half_node.set_opacity(0.25);
    }
    let buf2 = renderer.render_frame_headless();
    let quarter_r = buf2.get(3, 0).ok_or("missing quarter cell")?.bg.r;
    assert!(
        quarter_r < half_r,
        "band repaint must preserve opacity commands, got half={half_r}, quarter={quarter_r}"
    );
    Ok(())
}

#[test]
fn cli_renderer_config_wires_r015_fields_into_construction() -> TestResult {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Sink {
        fn snapshot(&self) -> Vec<u8> {
            let guard = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let out = guard.clone();
            drop(guard);
            out
        }
    }

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut guard = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.extend_from_slice(buf);
            drop(guard);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    // 1. Headless wiring: console_mode, kitty_image_transport, remote, max_stat_samples.
    let mut headless = create_headless_renderer_with_config(CliRendererConfig {
        width: 30,
        height: 8,
        console_mode: ConsoleMode::Disabled,
        kitty_image_transport: KittyImageTransport::Zlib,
        remote: Some(true),
        gather_stats: true,
        max_stat_samples: 3,
        ..CliRendererConfig::default()
    });
    assert_eq!(headless.console_mode(), ConsoleMode::Disabled);
    assert_eq!(headless.kitty_image_transport(), KittyImageTransport::Zlib);
    assert!(headless.is_remote(), "remote: Some(true) must apply");
    for _ in 0..5 {
        headless.render_frame_headless();
    }
    assert_eq!(
        headless.stats().frame_times.len(),
        3,
        "max_stat_samples must bound retained frame time samples"
    );

    // Negative control: max_stat_samples == 0 keeps zero samples even with gather_stats.
    headless.config_mut().max_stat_samples = 0;
    headless.render_frame_headless();
    assert!(
        headless.stats().frame_times.is_empty(),
        "negative control: max_stat_samples == 0 must retain no frame times"
    );

    // 2. Terminal-backed wiring: screen_mode MainScreen + testing skips capability probes.
    let main_sink = Sink::default();
    let main_renderer = CliRenderer::with_terminal_config_and_writer(
        CliRendererConfig {
            width: 40,
            height: 10,
            screen_mode: ScreenMode::MainScreen,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            remote: Some(true),
            kitty_image_transport: KittyImageTransport::File,
            ..CliRendererConfig::default()
        },
        Box::new(main_sink.clone()),
    )?;
    assert_eq!(main_renderer.screen_mode(), Some(ScreenMode::MainScreen));
    assert!(main_renderer.is_remote());
    assert_eq!(
        main_renderer.kitty_image_transport_status().file_state,
        KittyFileTransportState::Unsupported,
        "terminal-backed File transport must report Unsupported file_state"
    );
    let main_bytes = main_sink.snapshot();
    assert!(
        !main_bytes.windows(8).any(|w| w == b"\x1b[?1049h"),
        "MainScreen must not enter the alternate screen"
    );
    assert!(
        !main_bytes.windows(5).any(|w| w == b"\x1b[14t"),
        "testing: true must skip startup pixel-size capability queries"
    );

    // 3. Terminal-backed wiring: screen_mode SplitFooter opens split-footer mode.
    let split_renderer = CliRenderer::with_terminal_config_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            screen_mode: ScreenMode::SplitFooter { footer_height: 4 },
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        Box::new(Vec::<u8>::new()),
    )?;
    assert_eq!(
        split_renderer.screen_mode(),
        Some(ScreenMode::SplitFooter { footer_height: 4 })
    );
    assert_eq!(split_renderer.footer_height(), Some(4));

    // Negative control: SplitFooter with footer_height 0 must return InvalidInput.
    let Err(err) = CliRenderer::with_terminal_config_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            screen_mode: ScreenMode::SplitFooter { footer_height: 0 },
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        Box::new(Vec::<u8>::new()),
    ) else {
        return Err("negative control: zero split-footer height must fail".into());
    };
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    Ok(())
}

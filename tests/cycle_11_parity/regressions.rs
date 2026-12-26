use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cellblit::clock::{AnimationClock, AnimationTickOptions, ManualClock};
use cellblit::renderer::Renderer;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, Renderable, RenderableOptions, ScrollBoxOptions,
    ScrollBoxRenderable, ScrollbarVisibility, StickyStart,
};

use crate::{SharedWriter, contains_bytes};

#[test]
fn t6_verifier_edge_case_regressions() -> io::Result<()> {
    // 1. ScrollBox: deferred scroll_to applied via on_resize (set_height) and
    //    on_lifecycle_pass, horizontal deferred scroll under StickyStart::Right,
    //    initially-empty sticky_start=None sticking on first growth, and
    //    max_scroll_top()==1 sticky toggle.
    let mut resize_box = ScrollBoxRenderable::new(
        "resize-box",
        RenderableOptions {
            width: Some(10),
            height: Some(0),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 0,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: false,
            ..Default::default()
        },
    );
    resize_box.scroll_to(0, 4);
    assert_eq!(resize_box.scroll_top(), 0);
    // Content grows while viewport height is still 0: target stays deferred.
    resize_box.set_content_size(10, 30);
    assert_eq!(resize_box.scroll_top(), 0);
    // Now viewport grows via set_height -> on_resize applies the deferred target.
    resize_box.set_height(Some(10));
    assert_eq!(
        resize_box.scroll_top(),
        4,
        "deferred scroll_to must apply when viewport grows via set_height/on_resize"
    );

    let mut horiz_box = ScrollBoxRenderable::new(
        "horiz-box",
        RenderableOptions {
            width: Some(0),
            height: Some(10),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 0,
            content_height: 10,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: true,
            ..Default::default()
        },
    );
    horiz_box.set_sticky_start(Some(StickyStart::Right));
    horiz_box.scroll_to(5, 0);
    horiz_box.state.width = Some(10);
    horiz_box.set_content_size(30, 10);
    assert_eq!(
        horiz_box.scroll_left(),
        5,
        "deferred horizontal scroll_to must not be overwritten by StickyStart::Right"
    );

    let mut empty_sticky = ScrollBoxRenderable::new(
        "empty-sticky",
        RenderableOptions {
            width: Some(10),
            height: Some(10),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 0,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: true,
            ..Default::default()
        },
    );
    empty_sticky.set_content_size(10, 30);
    assert_eq!(
        empty_sticky.scroll_top(),
        20,
        "initially empty sticky_scroll box with sticky_start=None must stick on first growth"
    );

    let mut one_row_sticky = ScrollBoxRenderable::new(
        "one-row",
        RenderableOptions {
            width: Some(10),
            height: Some(4),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 5, // max_scroll_top == 1
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: false,
            ..Default::default()
        },
    );
    one_row_sticky.set_sticky_start(Some(StickyStart::Bottom));
    one_row_sticky.set_sticky_scroll(true);
    one_row_sticky.set_content_size(10, 10);
    assert_eq!(
        one_row_sticky.scroll_top(),
        6,
        "max_scroll_top==1 must not be treated as manual scroll when enabling sticky_scroll"
    );

    // 2. Sync output Auto respects detected caps.remote without explicit set_remote,
    //    and negative DECRPM 2026 reply (status 4) beats a later XTVERSION.
    let sink = SharedWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 4, Box::new(sink))?;
    renderer.capabilities_mut().sync_output = true;
    renderer.capabilities_mut().sync_output_confirmed = false;
    renderer.capabilities_mut().remote = true;
    renderer.capabilities_mut().tmux = false;
    renderer.capabilities_mut().screen = false;
    renderer.capabilities_mut().zellij = false;
    assert!(
        !renderer.synchronized_output(),
        "Auto mode must respect detected caps.remote without calling set_remote"
    );

    // Negative DECRPM 2026 reply (status 4 = permanently reset) followed by XTVERSION kitty.
    renderer.set_remote(false);
    let _ = renderer.filter_input(b"\x1b[?2026;4$y");
    assert!(!renderer.synchronized_output());
    let _ = renderer.filter_input(b"\x1bP>|kitty(0.35.0)\x1b\\");
    assert!(
        !renderer.synchronized_output(),
        "XTVERSION must not re-enable sync_output after DECRPM 2026 explicitly denied it"
    );

    // Terminal::query_capabilities emits DECRPM 2026 query on the wire.
    let probe_sink = SharedWriter::default();
    let mut probe_term = cellblit::terminal::Terminal::new(probe_sink.clone());
    probe_term.query_capabilities()?;
    let probe_bytes = probe_sink.take();
    assert!(
        contains_bytes(&probe_bytes, b"\x1b[?2026$p"),
        "Terminal::query_capabilities must send DECRPM 2026 query"
    );

    // 3. AnimationClock extreme fps / non-finite times never panic or poison,
    //    and CliRenderer::set_clock rebases existing subscribers.
    let mut ac = AnimationClock::new();
    assert!(
        ac.subscribe(10.0, f64::NAN, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    assert!(
        ac.subscribe(10.0, f64::INFINITY, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    let _slow = ac
        .subscribe(1e-20, 0.0, |_| {}, AnimationTickOptions::default())
        .expect("ultra-slow fps");
    assert_eq!(ac.delay_until_next_due(0.0), Some(Duration::MAX));
    assert_eq!(ac.delay_until_next_due(f64::NAN), None);
    assert_eq!(ac.run_due(f64::NAN), 0);

    let mut fast_clock = AnimationClock::new();
    let fast_hits = Arc::new(Mutex::new(0_usize));
    let fast_hits_cb = Arc::clone(&fast_hits);
    let _fast = fast_clock
        .subscribe(
            2000.0,
            0.0,
            move |_| *fast_hits_cb.lock().expect("fast") += 1,
            AnimationTickOptions::default(),
        )
        .expect("2000 fps");
    assert_eq!(
        fast_clock.run_due(0.0),
        0,
        "high fps must not fire at mount"
    );
    assert_eq!(fast_clock.run_due(0.5), 1, "2000 fps fires at 0.5 ms");
    assert_eq!(*fast_hits.lock().expect("fast"), 1);

    let manual1 = ManualClock::new();
    let mut cli = CliRenderer::from_config_headless(CliRendererConfig {
        width: 10,
        height: 4,
        ..Default::default()
    });
    cli.set_clock(manual1.clone());
    let rebased_hits = Arc::new(Mutex::new(0_usize));
    let rebased_cb = Arc::clone(&rebased_hits);
    let _ = cli
        .on_animation_tick(
            20.0,
            move |_| *rebased_cb.lock().expect("rebased") += 1,
            AnimationTickOptions::default(),
        )
        .expect("sub before set_clock");
    manual1.advance(Duration::from_secs(10));
    cli.render_frame_headless();
    assert_eq!(*rebased_hits.lock().expect("rebased"), 1);

    // Replacing the clock rebases the active subscriber to t=0 on the new clock.
    let manual2 = ManualClock::new();
    cli.set_clock(manual2.clone());
    assert_eq!(
        cli.next_animation_tick_delay(),
        Some(Duration::from_millis(50))
    );
    manual2.advance(Duration::from_millis(50));
    cli.render_frame_headless();
    assert_eq!(
        *rebased_hits.lock().expect("rebased"),
        2,
        "set_clock must rebase active animation subscribers instead of stranding them"
    );

    Ok(())
}

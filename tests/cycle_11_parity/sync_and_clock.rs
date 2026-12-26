use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cellblit::clock::{AnimationClock, AnimationTick, AnimationTickOptions, ManualClock};
use cellblit::color::Rgba;
use cellblit::renderer::{Renderer, SynchronizedOutputMode};
use cellblit::retained::{CliRenderer, CliRendererConfig};
use cellblit::style::Style;

use crate::{SYNC_BEGIN, SYNC_END, SharedWriter, contains_bytes};

#[test]
fn t4_synchronized_output_mode_auto_on_off_and_remote_detection() -> io::Result<()> {
    let sink = SharedWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 4, Box::new(sink.clone()))?;

    // Start local with sync_output capability enabled.
    renderer.capabilities_mut().sync_output = true;
    renderer.capabilities_mut().tmux = false;
    renderer.capabilities_mut().screen = false;
    renderer.capabilities_mut().zellij = false;
    renderer.set_remote(false);
    renderer.set_synchronized_output_mode(SynchronizedOutputMode::Auto);
    assert!(renderer.synchronized_output());
    renderer
        .buffer()
        .draw_text(0, 0, "local", Style::fg(Rgba::WHITE));
    renderer.present()?;
    let local_bytes = sink.take();
    assert!(
        contains_bytes(&local_bytes, SYNC_BEGIN) && contains_bytes(&local_bytes, SYNC_END),
        "local supported Auto mode must emit mode 2026 brackets"
    );

    // Remote session without DECRPM 2026 confirmation: Auto drops mode 2026!
    renderer.set_remote(true);
    assert!(
        !renderer.synchronized_output(),
        "remote Auto mode without DECRPM 2026 confirmation must drop mode 2026"
    );
    renderer
        .buffer()
        .draw_text(0, 0, "rem01", Style::fg(Rgba::WHITE));
    renderer.present()?;
    let remote_unconfirmed = sink.take();
    assert!(
        !contains_bytes(&remote_unconfirmed, SYNC_BEGIN),
        "remote unconfirmed frame must not emit mode 2026"
    );

    // Remote session AFTER positive DECRPM 2026 reply (CSI ? 2026 ; 2 $ y): Auto enables mode 2026.
    let _ = renderer.filter_input(b"\x1b[?2026;2$y");
    assert!(
        renderer.synchronized_output(),
        "remote Auto mode must enable mode 2026 after positive DECRPM 2026 reply"
    );
    renderer
        .buffer()
        .draw_text(0, 0, "rem02", Style::fg(Rgba::WHITE));
    renderer.present()?;
    let remote_confirmed = sink.take();
    assert!(contains_bytes(&remote_confirmed, SYNC_BEGIN));

    // Inside a multiplexer (tmux/screen/zellij), Auto drops mode 2026 even after DECRPM 2026.
    renderer.capabilities_mut().tmux = true;
    assert!(
        !renderer.synchronized_output(),
        "Auto mode must drop mode 2026 inside tmux"
    );
    renderer.capabilities_mut().tmux = false;
    renderer.capabilities_mut().zellij = true;
    assert!(
        !renderer.synchronized_output(),
        "Auto mode must drop mode 2026 inside zellij"
    );

    // Explicit On overrides remote + multiplexer.
    renderer.set_synchronized_output_mode(SynchronizedOutputMode::On);
    assert!(renderer.synchronized_output());
    renderer
        .buffer()
        .draw_text(0, 0, "force", Style::fg(Rgba::WHITE));
    renderer.present()?;
    assert!(contains_bytes(&sink.take(), SYNC_BEGIN));

    // Explicit Off suppresses mode 2026 even when local & confirmed.
    renderer.capabilities_mut().zellij = false;
    renderer.set_remote(false);
    renderer.set_synchronized_output_mode(SynchronizedOutputMode::Off);
    assert!(!renderer.synchronized_output());
    renderer
        .buffer()
        .draw_text(0, 0, "off00", Style::fg(Rgba::WHITE));
    renderer.present()?;
    assert!(!contains_bytes(&sink.take(), SYNC_BEGIN));

    Ok(())
}

// ---------------------------------------------------------------------------
// 5. GH #29 (#1803): Shared animation clock on_animation_tick conformance
// ---------------------------------------------------------------------------

#[test]
fn t5_animation_tick_conformance_vectors_and_bound() {
    struct Row {
        name: &'static str,
        rates: &'static [f64],
        offsets: &'static [u64],
        tolerance_ms: Option<f64>,
        early: bool,
        live: bool,
        expected_frames: f64,
        expected_ticks: &'static [f64],
    }

    // Negative controls: reject invalid fps or out-of-range tolerance.
    let mut clock = AnimationClock::new();
    assert!(
        clock
            .subscribe(0.0, 0.0, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    assert!(
        clock
            .subscribe(-10.0, 0.0, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    assert!(
        clock
            .subscribe(f64::NAN, 0.0, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    assert!(
        clock
            .subscribe(f64::INFINITY, 0.0, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    assert!(
        clock
            .subscribe(
                20.0,
                0.0,
                |_| {},
                AnimationTickOptions {
                    tolerance_ms: Some(-1.0)
                }
            )
            .is_err()
    );
    assert!(
        clock
            .subscribe(
                20.0,
                0.0,
                |_| {},
                AnimationTickOptions {
                    tolerance_ms: Some(50.0) // == interval (1000/20)
                }
            )
            .is_err()
    );

    // Upstream animation-tick.conformance.json vectors (60 fps frame cap, 1ms steps,
    // 5 seconds measured after the first 1 second warm-up).
    let rows = [
        Row {
            name: "idle",
            rates: &[],
            offsets: &[],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 0.0,
            expected_ticks: &[],
        },
        Row {
            name: "one at 20 fps",
            rates: &[20.0],
            offsets: &[0],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 20.0,
            expected_ticks: &[20.0],
        },
        Row {
            name: "one at 12.5 fps",
            rates: &[12.5],
            offsets: &[0],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 12.6,
            expected_ticks: &[12.6],
        },
        Row {
            name: "issue 350: 20, 12.5 and 10 fps share the 20 fps frames",
            rates: &[20.0, 12.5, 10.0],
            offsets: &[0, 17, 31],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 20.0,
            expected_ticks: &[20.0, 12.4, 10.0],
        },
        Row {
            name: "10 and 12.5 fps",
            rates: &[10.0, 12.5],
            offsets: &[0, 23],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 12.6,
            expected_ticks: &[10.0, 12.6],
        },
        Row {
            name: "25 and 20 fps",
            rates: &[25.0, 20.0],
            offsets: &[0, 9],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 25.0,
            expected_ticks: &[25.0, 20.0],
        },
        Row {
            name: "equal rates mounted apart tick together",
            rates: &[12.5, 12.5],
            offsets: &[0, 30],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 12.6,
            expected_ticks: &[12.6, 12.6],
        },
        Row {
            name: "OpenCode spinners",
            rates: &[25.0, 12.5, 12.5],
            offsets: &[0, 13, 57],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 25.0,
            expected_ticks: &[25.0, 12.4, 12.4],
        },
        Row {
            name: "tolerance 0 keeps exact due times",
            rates: &[20.0, 12.5, 10.0],
            offsets: &[0, 17, 31],
            tolerance_ms: Some(0.0),
            early: false,
            live: false,
            expected_frames: 30.0,
            expected_ticks: &[20.0, 12.6, 10.0],
        },
        Row {
            name: "tolerance 0 with timers that fire 1 ms early",
            rates: &[20.0],
            offsets: &[0],
            tolerance_ms: Some(0.0),
            early: true,
            live: false,
            expected_frames: 20.0,
            expected_ticks: &[20.0],
        },
        Row {
            name: "close rates 20, 19 and 18 fps",
            rates: &[20.0, 19.0, 18.0],
            offsets: &[0, 7, 13],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 20.0,
            expected_ticks: &[20.0, 19.0, 18.0],
        },
        Row {
            name: "close rates 25, 24 and 23 fps",
            rates: &[25.0, 24.0, 23.0],
            offsets: &[0, 7, 13],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 25.0,
            expected_ticks: &[25.0, 24.0, 23.0],
        },
        Row {
            name: "above maxFps, ticks arrive as counts",
            rates: &[100.0],
            offsets: &[0],
            tolerance_ms: None,
            early: false,
            live: false,
            expected_frames: 60.0,
            expected_ticks: &[100.0],
        },
        Row {
            name: "a live loop adds no frames for ticks",
            rates: &[20.0],
            offsets: &[0],
            tolerance_ms: None,
            early: false,
            live: true,
            expected_frames: 60.0,
            expected_ticks: &[20.0],
        },
    ];

    for row in &rows {
        let mut sched = AnimationClock::new();
        let ticks = Arc::new(Mutex::new(vec![0_u64; row.rates.len()]));
        let mut frames = 0_u64;
        let mut next_live_ms = 0.0_f64;
        let mut next_frame_allowed_ms = 0.0_f64;
        let min_frame_gap_ms = 1000.0 / 60.0;
        let mut pending_render = false;

        for ms in 0_u64..6000 {
            let now = ms as f64;
            for (idx, (&rate, &offset)) in row.rates.iter().zip(row.offsets.iter()).enumerate() {
                if offset == ms {
                    let counts = Arc::clone(&ticks);
                    sched
                        .subscribe(
                            rate,
                            now,
                            move |tick: AnimationTick| {
                                if tick.frame_time_ms >= 1000.0 {
                                    counts.lock().expect("counts")[idx] += tick.ticks;
                                }
                            },
                            AnimationTickOptions {
                                tolerance_ms: row.tolerance_ms,
                            },
                        )
                        .expect("valid subscription");
                }
            }

            if row.live && now + 1e-9 >= next_live_ms {
                pending_render = true;
                next_live_ms += min_frame_gap_ms;
            }

            if let Some(due) = sched.next_due_ms() {
                let fire_at = if row.early { (due - 1.0).max(0.0) } else { due };
                if now + 1e-9 >= fire_at {
                    pending_render = true;
                }
            }

            if pending_render && now + 1e-9 >= next_frame_allowed_ms {
                pending_render = false;
                next_frame_allowed_ms = if next_frame_allowed_ms + min_frame_gap_ms > now {
                    next_frame_allowed_ms + min_frame_gap_ms
                } else {
                    now + min_frame_gap_ms
                };
                if ms >= 1000 {
                    frames += 1;
                }
                sched.run_due(now);
            }
        }

        let got_frames = frames as f64 / 5.0;
        let got_ticks: Vec<f64> = ticks
            .lock()
            .expect("counts")
            .iter()
            .map(|&n| n as f64 / 5.0)
            .collect();
        assert!(
            (got_frames - row.expected_frames).abs() <= 0.4,
            "{}: frames/s got {got_frames}, expected {}",
            row.name,
            row.expected_frames
        );
        for (i, (&got, &exp)) in got_ticks.iter().zip(row.expected_ticks.iter()).enumerate() {
            assert!(
                (got - exp).abs() <= 0.4,
                "{}: sub {i} ticks/s got {got}, expected {exp}",
                row.name
            );
        }
    }

    // Upstream animation-tick.conformance.json Park-Miller PRNG bound trials:
    // frames/s must never exceed fastest_rate (capped at 60) + content_frames/s,
    // and every subscriber must receive its rate within 1 tick/s.
    let mut seed: u64 = 350;
    let mut next_rand = || -> u64 {
        seed = (seed * 48_271) % 2_147_483_647;
        seed
    };
    let mixed = [
        60.0_f64, 33.0, 25.0, 24.0, 23.0, 20.0, 19.0, 18.0, 15.0, 13.3, 12.0, 11.5, 10.0, 4.0,
    ];
    for trial in 0..12_usize {
        let count = (next_rand() % 4 + 2) as usize;
        let mut rates = Vec::with_capacity(count);
        let mut offsets = Vec::with_capacity(count);
        for _ in 0..count {
            rates.push(mixed[(next_rand() as usize) % mixed.len()]);
            offsets.push(next_rand() % 100);
        }
        let content_every = next_rand() % 150 + 50;
        let fastest = rates.iter().copied().fold(0.0_f64, f64::max).min(60.0);

        let mut sched = AnimationClock::new();
        let ticks = Arc::new(Mutex::new(vec![0_u64; count]));
        let mut frames = 0_u64;
        let mut content_frames = 0_u64;
        let mut next_frame_allowed_ms = 0.0_f64;
        let min_frame_gap_ms = 1000.0 / 60.0;
        let mut pending_render = false;

        for ms in 0_u64..3000 {
            let now = ms as f64;
            for (idx, (&rate, &offset)) in rates.iter().zip(offsets.iter()).enumerate() {
                if offset == ms {
                    let counts = Arc::clone(&ticks);
                    sched
                        .subscribe(
                            rate,
                            now,
                            move |tick| {
                                if tick.frame_time_ms >= 1000.0 {
                                    counts.lock().expect("counts")[idx] += tick.ticks;
                                }
                            },
                            AnimationTickOptions::default(),
                        )
                        .expect("valid trial sub");
                }
            }
            if ms > 0 && ms % content_every == 0 {
                pending_render = true;
                if ms >= 1000 {
                    content_frames += 1;
                }
            }
            if let Some(due) = sched.next_due_ms()
                && now + 1e-9 >= due
            {
                pending_render = true;
            }
            if pending_render && now + 1e-9 >= next_frame_allowed_ms {
                pending_render = false;
                next_frame_allowed_ms = if next_frame_allowed_ms + min_frame_gap_ms > now {
                    next_frame_allowed_ms + min_frame_gap_ms
                } else {
                    now + min_frame_gap_ms
                };
                if ms >= 1000 {
                    frames += 1;
                }
                sched.run_due(now);
            }
        }

        let fps = frames as f64 / 2.0;
        let content_fps = content_frames as f64 / 2.0;
        assert!(
            fps <= fastest + content_fps + 1.0,
            "trial {trial}: fps {fps} exceeded fastest {fastest} + content {content_fps}"
        );
        for (idx, (&rate, &got)) in rates
            .iter()
            .zip(ticks.lock().expect("counts").iter())
            .enumerate()
        {
            let tps = got as f64 / 2.0;
            assert!(
                (tps - rate).abs() <= 1.0,
                "trial {trial} sub {idx}: ticks/s {tps} drifted from rate {rate}"
            );
        }
    }

    // CliRenderer integration with ManualClock + unsubscribe + destroy teardown.
    let manual = ManualClock::new();
    let mut renderer = CliRenderer::from_config_headless(CliRendererConfig {
        width: 20,
        height: 4,
        ..Default::default()
    });
    renderer.set_clock(manual.clone());

    let seen = Arc::new(Mutex::new(Vec::<AnimationTick>::new()));
    let seen_cb = Arc::clone(&seen);
    let id = renderer
        .on_animation_tick(
            20.0,
            move |tick| seen_cb.lock().expect("seen").push(tick),
            AnimationTickOptions::default(),
        )
        .expect("register tick");
    assert_eq!(
        renderer.next_animation_tick_delay(),
        Some(Duration::from_millis(50))
    );

    // Frame at t=0 must NOT fire a freshly mounted subscriber.
    renderer.render_frame_headless();
    assert!(seen.lock().expect("seen").is_empty());

    // Advance 50ms -> fires once with ticks=1, elapsed=50ms.
    manual.advance(Duration::from_millis(50));
    renderer.render_frame_headless();
    let log = seen.lock().expect("seen").clone();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].ticks, 1);
    assert!((log[0].elapsed_ms - 50.0).abs() < 1e-6);

    // Removing the subscription stops further ticks and makes next delay None.
    assert!(renderer.remove_animation_tick(id));
    assert!(!renderer.remove_animation_tick(id));
    assert_eq!(renderer.next_animation_tick_delay(), None);

    // destroy() clears all remaining ticks, and subscribing after destroy is a
    // validated no-op that does not re-arm the wake timer.
    let _id2 = renderer
        .on_animation_tick(10.0, |_| {}, AnimationTickOptions::default())
        .expect("register tick 2");
    assert!(renderer.next_animation_tick_delay().is_some());
    renderer.destroy();
    assert_eq!(renderer.next_animation_tick_delay(), None);
    assert!(
        renderer
            .on_animation_tick(0.0, |_| {}, AnimationTickOptions::default())
            .is_err()
    );
    let noop_id = renderer
        .on_animation_tick(10.0, |_| {}, AnimationTickOptions::default())
        .expect("destroyed subscribe returns noop id");
    assert!(!renderer.remove_animation_tick(noop_id));
    assert_eq!(renderer.next_animation_tick_delay(), None);
}

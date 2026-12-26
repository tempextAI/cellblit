//! End-to-end complete-frame `160x50` benchmark and backpressure verification.
//!
//! Measures from the first diff operation through completed ANSI `write_all` +
//! `flush` observed in a real sink writer (never enqueue alone). Reports p50,
//! p95, p99, maximum, bytes written, drops, coalescing, queue delay,
//! input-to-present latency, and every single missed `> 8.33 ms` deadline.

use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cellblit::media_budget::{MediaAssetKey, MediaKind, ViewportMediaBudget};
use cellblit::renderer::{
    FrameBudgetCollector, FrameDeadlineMiss, FrameSideband, FrameTimingSummary, Renderer,
    RendererOptions, TES_OS_03_FRAME_BUDGET, TES_OS_03_VIEWPORT, ThreadedRenderer,
};
use cellblit::{Rgba, Style};

#[derive(Default)]
struct SinkState {
    bytes_written: u64,
    writes: u64,
    flushes: u64,
    blocked: bool,
    in_blocked_write: bool,
}

#[derive(Clone, Default)]
struct CountingSyncSink {
    inner: Arc<(Mutex<SinkState>, Condvar)>,
}

impl CountingSyncSink {
    fn new() -> Self {
        Self::default()
    }

    fn bytes_written(&self) -> u64 {
        self.inner
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes_written
    }

    fn flushes(&self) -> u64 {
        self.inner
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flushes
    }

    fn set_blocked(&self, blocked: bool) {
        let mut state = self.inner.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.blocked = blocked;
        drop(state);
        self.inner.1.notify_all();
    }

    fn wait_until_blocked_in_write(&self, timeout: Duration) -> bool {
        let (guard, _) = self
            .inner
            .1
            .wait_timeout_while(
                self.inner.0.lock().unwrap_or_else(PoisonError::into_inner),
                timeout,
                |s| !s.in_blocked_write,
            )
            .unwrap_or_else(PoisonError::into_inner);
        guard.in_blocked_write
    }
}

impl Write for CountingSyncSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.inner.0.lock().unwrap_or_else(PoisonError::into_inner);
        while state.blocked {
            state.in_blocked_write = true;
            self.inner.1.notify_all();
            state = self
                .inner
                .1
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.in_blocked_write = false;
        state.bytes_written = state.bytes_written.saturating_add(buf.len() as u64);
        state.writes = state.writes.saturating_add(1);
        drop(state);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self.inner.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.flushes = state.flushes.saturating_add(1);
        drop(state);
        Ok(())
    }
}

fn enforce_strict_deadlines() -> bool {
    std::env::var("OPENTUI_ENFORCE_COMPLETE_FRAME_BUDGET")
        .is_ok_and(|v| matches!(v.as_str(), "1" | "true" | "TRUE"))
}

fn build_profile_name() -> &'static str {
    if cfg!(debug_assertions) {
        "dev(opt-level=1)"
    } else {
        "release(opt-level=3)"
    }
}

fn draw_baseline_scene(buf: &mut cellblit::OptimizedBuffer, height: u32, frame: u64) {
    let fg = Style::fg(Rgba::WHITE);
    let accent = Style::fg(Rgba::from_rgb_u8(120, 210, 255));
    for y in 0..height {
        let line = format!(
            "row {y:02} | Personal OS stage viewport | workspace=alpha | tick={frame:06} | status=ok"
        );
        buf.draw_text(0, y, &line, if y == 0 { accent } else { fg });
    }
}

fn run_direct_workload(
    name: &str,
    warmup: usize,
    samples: usize,
) -> Result<FrameTimingSummary, Box<dyn std::error::Error>> {
    let (w, h) = TES_OS_03_VIEWPORT;
    let sink = CountingSyncSink::new();
    let mut renderer = if name == "split_replay" {
        Renderer::new_split_footer_with_writer(
            w,
            h,
            6,
            RendererOptions {
                use_alt_screen: false,
                hide_cursor: false,
                enable_mouse: false,
                query_capabilities: false,
            },
            Box::new(sink.clone()),
        )?
    } else {
        let mut r = Renderer::new_unmanaged_with_writer(w, h, Box::new(sink.clone()))?;
        r.set_scroll_optimization(true);
        r
    };

    let mut media_budget = ViewportMediaBudget::new();
    let mut collector = FrameBudgetCollector::new(
        name,
        "direct",
        warmup,
        TES_OS_03_FRAME_BUDGET,
        build_profile_name(),
    );

    // Seed initial frame so subsequent samples measure steady state.
    let (cur_w, cur_h) = renderer.size();
    draw_baseline_scene(renderer.buffer(), cur_h, 0);
    renderer.present()?;

    let total_iters = warmup + samples;
    for iter in 0..total_iters {
        let input_at = Instant::now();
        let bytes_before = sink.bytes_written();
        let flushes_before = sink.flushes();
        let mut expect_bytes = true;

        let present_started = match name {
            "idle" => {
                // Re-draw identical cells so diff finds zero changes.
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, 0);
                expect_bytes = false;
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "cursor_only" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, 0);
                let cx = (iter as u32) % w;
                let cy = (iter as u32) % rh;
                renderer.buffer().draw_text(
                    cx,
                    cy,
                    "█",
                    Style::fg(Rgba::BLACK).with_bg(Rgba::WHITE),
                );
                let t0 = Instant::now();
                renderer.set_cursor(cx, cy, true)?;
                renderer.present()?;
                t0
            }
            "unicode_editing" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, 0);
                let text = format!("編集🚀 café e\u{0301} line={iter:04} 日本語テスト");
                let (buf, pool) = renderer.buffer_with_pool();
                buf.draw_text_with_pool(pool, 2, (iter as u32) % rh, &text, Style::fg(Rgba::GREEN));
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "document_scroll" => {
                let (_, rh) = renderer.size();
                for y in 0..rh {
                    let row_num = iter as u64 + u64::from(y);
                    let line = format!(
                        "scroll_doc_row_{row_num:08} :: content payload for 160x50 steady scroll"
                    );
                    renderer
                        .buffer()
                        .draw_text(0, y, &line, Style::fg(Rgba::WHITE));
                }
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "split_replay" => {
                let (_, rh) = renderer.size();
                let mut row_buf = cellblit::OptimizedBuffer::new(w, 1);
                let line = format!("committed split log line #{iter:05}");
                row_buf.draw_text(0, 0, &line, Style::fg(Rgba::WHITE));
                renderer.append_above_footer(row_buf, vec![line.len() as u32], true, true)?;
                draw_baseline_scene(renderer.buffer(), rh, iter as u64);
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "full_damage" => {
                let (_, rh) = renderer.size();
                let color = if iter % 2 == 0 {
                    Rgba::from_rgb_u8(230, 230, 240)
                } else {
                    Rgba::from_rgb_u8(180, 220, 200)
                };
                let style = Style::fg(color);
                for y in 0..rh {
                    let line = format!(
                        "F{iter:04}R{y:02} 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    );
                    renderer.buffer().draw_text(0, y, &line, style);
                }
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "image_churn" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, iter as u64);
                let key = MediaAssetKey::new(MediaKind::Kitty, (iter % 128) as u64);
                let _ = media_budget.reserve(key, 1024 * 1024)?;
                let fake_apc = format!("\x1b_Ga=t,i={},q=2;AAAA\x1b\\", (iter % 128) + 1);
                let sideband = FrameSideband::new(Vec::new(), fake_apc.into_bytes());
                let t0 = Instant::now();
                renderer.present_with_sideband(sideband)?;
                t0
            }
            "resize" => {
                let (tw, th) = if iter % 2 == 0 { (120, 40) } else { (w, h) };
                renderer.resize(tw, th)?;
                draw_baseline_scene(renderer.buffer(), th, iter as u64);
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            other => {
                return Err(format!("unknown workload: {other}").into());
            }
        };

        let frame_elapsed = present_started.elapsed();
        let input_to_present = input_at.elapsed();
        let delta_bytes = sink.bytes_written().saturating_sub(bytes_before) as usize;
        let delta_flushes = sink.flushes().saturating_sub(flushes_before);

        if expect_bytes {
            assert!(
                delta_bytes > 0,
                "workload {name} (direct) must write ANSI bytes to the sink (got 0 on iter {iter})"
            );
            assert!(
                delta_flushes > 0,
                "workload {name} (direct) must flush completed ANSI writes (got 0 on iter {iter})"
            );
        }

        if iter >= warmup {
            collector.record_sample(
                frame_elapsed,
                Duration::ZERO,
                input_to_present,
                delta_bytes,
                renderer.dropped_frames(),
                renderer.coalesced_frames(),
            );
        }
    }

    assert!(media_budget.resident_bytes() <= media_budget.budget_bytes());
    let _ = media_budget.detach_viewport();
    Ok(collector.finish(cur_w, cur_h))
}

fn run_threaded_workload(
    name: &str,
    warmup: usize,
    samples: usize,
) -> Result<FrameTimingSummary, Box<dyn std::error::Error>> {
    let (w, h) = TES_OS_03_VIEWPORT;
    let sink = CountingSyncSink::new();
    let mut renderer = if name == "split_replay" {
        ThreadedRenderer::new_split_footer_with_writer(
            w,
            h,
            6,
            RendererOptions {
                use_alt_screen: false,
                hide_cursor: false,
                enable_mouse: false,
                query_capabilities: false,
            },
            Box::new(sink.clone()),
        )?
    } else {
        let mut r = ThreadedRenderer::new_unmanaged_with_writer(w, h, Box::new(sink.clone()))?;
        r.set_scroll_optimization(true);
        r
    };

    let mut media_budget = ViewportMediaBudget::new();
    let mut collector = FrameBudgetCollector::new(
        name,
        "threaded",
        warmup,
        TES_OS_03_FRAME_BUDGET,
        build_profile_name(),
    );

    let (cur_w, cur_h) = renderer.size();
    draw_baseline_scene(renderer.buffer(), cur_h, 0);
    renderer.present()?;

    let total_iters = warmup + samples;
    for iter in 0..total_iters {
        let input_at = Instant::now();
        let bytes_before = sink.bytes_written();
        let mut expect_bytes = true;

        let present_started = match name {
            "idle" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, 0);
                expect_bytes = false;
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "cursor_only" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, 0);
                let cx = (iter as u32) % w;
                let cy = (iter as u32) % rh;
                renderer.buffer().draw_text(
                    cx,
                    cy,
                    "█",
                    Style::fg(Rgba::BLACK).with_bg(Rgba::WHITE),
                );
                let t0 = Instant::now();
                renderer.set_cursor(cx, cy, true)?;
                renderer.present()?;
                t0
            }
            "unicode_editing" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, 0);
                let text = format!("編集🚀 café e\u{0301} line={iter:04} 日本語テスト");
                renderer
                    .buffer()
                    .draw_text(2, (iter as u32) % rh, &text, Style::fg(Rgba::GREEN));
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "document_scroll" => {
                let (_, rh) = renderer.size();
                for y in 0..rh {
                    let row_num = iter as u64 + u64::from(y);
                    let line = format!(
                        "scroll_doc_row_{row_num:08} :: content payload for 160x50 steady scroll"
                    );
                    renderer
                        .buffer()
                        .draw_text(0, y, &line, Style::fg(Rgba::WHITE));
                }
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "split_replay" => {
                let (_, rh) = renderer.size();
                let mut row_buf = cellblit::OptimizedBuffer::new(w, 1);
                let line = format!("committed split log line #{iter:05}");
                row_buf.draw_text(0, 0, &line, Style::fg(Rgba::WHITE));
                renderer.append_above_footer(row_buf, vec![line.len() as u32], true, true)?;
                draw_baseline_scene(renderer.buffer(), rh, iter as u64);
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "full_damage" => {
                let (_, rh) = renderer.size();
                let color = if iter % 2 == 0 {
                    Rgba::from_rgb_u8(230, 230, 240)
                } else {
                    Rgba::from_rgb_u8(180, 220, 200)
                };
                let style = Style::fg(color);
                for y in 0..rh {
                    let line = format!(
                        "F{iter:04}R{y:02} 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    );
                    renderer.buffer().draw_text(0, y, &line, style);
                }
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            "image_churn" => {
                let (_, rh) = renderer.size();
                draw_baseline_scene(renderer.buffer(), rh, iter as u64);
                let key = MediaAssetKey::new(MediaKind::Sixel, (iter % 128) as u64);
                let _ = media_budget.reserve(key, 1024 * 1024)?;
                let fake_dcs = "\x1bPq#0;2;0;0;0#0!4~\x1b\\";
                let sideband = FrameSideband::new(Vec::new(), fake_dcs.as_bytes().to_vec());
                let t0 = Instant::now();
                renderer.present_with_sideband(sideband)?;
                t0
            }
            "resize" => {
                let (tw, th) = if iter % 2 == 0 { (120, 40) } else { (w, h) };
                renderer.resize(tw, th)?;
                draw_baseline_scene(renderer.buffer(), th, iter as u64);
                let t0 = Instant::now();
                renderer.present()?;
                t0
            }
            other => {
                return Err(format!("unknown workload: {other}").into());
            }
        };

        let frame_elapsed = present_started.elapsed();
        let input_to_present = input_at.elapsed();
        let delta_bytes = sink.bytes_written().saturating_sub(bytes_before) as usize;

        if expect_bytes {
            assert!(
                delta_bytes > 0,
                "workload {name} (threaded) must deliver ANSI bytes to the sink (got 0 on iter {iter})"
            );
        }

        if iter >= warmup {
            let worker_time = renderer.stats().last_frame_time;
            let queue_delay = frame_elapsed.saturating_sub(worker_time);
            collector.record_sample(
                frame_elapsed,
                queue_delay,
                input_to_present,
                delta_bytes,
                0,
                0,
            );
        }
    }

    renderer.shutdown()?;
    let _ = media_budget.detach_viewport();
    Ok(collector.finish(cur_w, cur_h))
}

#[test]
fn negative_control_single_deadline_miss_fails_even_with_fast_min_and_p99() {
    let mut collector = FrameBudgetCollector::new(
        "synthetic_spike",
        "direct",
        0,
        TES_OS_03_FRAME_BUDGET,
        build_profile_name(),
    );
    for _ in 0..99 {
        collector.record_sample(
            Duration::from_micros(500),
            Duration::ZERO,
            Duration::from_micros(600),
            128,
            0,
            0,
        );
    }
    // Single 9.00 ms spike exceeds the 8.33 ms budget.
    collector.record_sample(
        Duration::from_micros(9_000),
        Duration::ZERO,
        Duration::from_micros(9_100),
        4096,
        0,
        0,
    );

    let summary = collector.finish(160, 50);
    assert_eq!(summary.sample_count, 100);
    assert_eq!(summary.min_us, 500);
    assert_eq!(summary.p50_us, 500);
    assert_eq!(summary.p95_us, 500);
    assert_eq!(summary.p99_us, 500);
    assert_eq!(summary.max_us, 9_000);
    assert_eq!(
        summary.misses,
        vec![FrameDeadlineMiss {
            sample_index: 99,
            duration_us: 9_000,
            bytes_written: 4096,
        }]
    );
    assert!(
        !summary.passed(),
        "a fast min and p99 must NEVER mask a missed > 8.33 ms deadline"
    );
}

#[test]
fn blocked_writer_triggers_bounded_backpressure_not_false_fast_frame()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. Direct Renderer with background stdout thread: coalesces into 1 slot
    //    while blocked and completes only after writer unblocks.
    let sink = CountingSyncSink::new();
    let mut renderer = Renderer::new_unmanaged_with_writer(160, 50, Box::new(sink.clone()))?;
    renderer.set_stdout_thread_enabled(true)?;
    draw_baseline_scene(renderer.buffer(), 50, 0);
    renderer.present()?;
    renderer.flush_stdout_thread()?;
    let baseline_bytes = sink.bytes_written();

    sink.set_blocked(true);
    draw_baseline_scene(renderer.buffer(), 50, 1);
    renderer.present()?;
    assert!(
        sink.wait_until_blocked_in_write(Duration::from_secs(2)),
        "stdout thread must block inside the slow writer"
    );
    assert_eq!(
        sink.bytes_written(),
        baseline_bytes,
        "blocked writer must not report completed bytes prematurely"
    );

    for tick in 2_u64..22 {
        draw_baseline_scene(renderer.buffer(), 50, tick);
        renderer.present()?;
    }
    assert!(
        renderer.coalesced_frames() >= 20,
        "blocked writer must coalesce frames into a bounded slot instead of growing unbounded"
    );
    assert_eq!(
        sink.bytes_written(),
        baseline_bytes,
        "no fake fast write completion may occur while the writer is blocked"
    );

    sink.set_blocked(false);
    renderer.flush_stdout_thread()?;
    assert!(
        sink.bytes_written() > baseline_bytes,
        "after unblocking, writer must receive the completed ANSI frame bytes"
    );
    renderer.set_stdout_thread_enabled(false)?;

    // 2. ThreadedRenderer: capacity-1 sync_channel enforces backpressure so
    //    complete-frame present() cannot return faster than the blocked writer.
    let threaded_sink = CountingSyncSink::new();
    let mut threaded =
        ThreadedRenderer::new_unmanaged_with_writer(160, 50, Box::new(threaded_sink.clone()))?;
    draw_baseline_scene(threaded.buffer(), 50, 0);
    threaded.present()?;
    let threaded_base_bytes = threaded_sink.bytes_written();

    threaded_sink.set_blocked(true);
    let release_sink = threaded_sink.clone();
    let releaser = std::thread::spawn(move || {
        let _ = release_sink.wait_until_blocked_in_write(Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(30));
        release_sink.set_blocked(false);
    });

    draw_baseline_scene(threaded.buffer(), 50, 1);
    let t0 = Instant::now();
    threaded.present()?;
    let blocked_elapsed = t0.elapsed();
    let _ = releaser.join();

    assert!(
        blocked_elapsed >= Duration::from_millis(25),
        "threaded present must reflect actual blocked writer latency ({blocked_elapsed:?}), never a false fast enqueue"
    );
    assert!(
        threaded_sink.bytes_written() > threaded_base_bytes,
        "threaded writer must accept completed ANSI bytes after unblock"
    );
    threaded.shutdown()?;
    Ok(())
}

#[test]
fn steady_state_160x50_complete_frame_matrix_direct_and_threaded()
-> Result<(), Box<dyn std::error::Error>> {
    const WORKLOADS: [&str; 8] = [
        "idle",
        "cursor_only",
        "unicode_editing",
        "document_scroll",
        "split_replay",
        "full_damage",
        "image_churn",
        "resize",
    ];
    const WARMUP: usize = 5;
    const SAMPLES: usize = 25;

    let mut summaries = Vec::new();
    for workload in WORKLOADS {
        summaries.push(run_direct_workload(workload, WARMUP, SAMPLES)?);
        summaries.push(run_threaded_workload(workload, WARMUP, SAMPLES)?);
    }

    println!(
        "\n=== Complete-Frame 160x50 Matrix (profile={}, os={}, arch={}, budget={}us) ===",
        build_profile_name(),
        std::env::consts::OS,
        std::env::consts::ARCH,
        TES_OS_03_FRAME_BUDGET.as_micros()
    );
    for s in &summaries {
        println!("{}", s.format_report_line());
        for miss in &s.misses {
            println!(
                "  MISS workload={} transport={} sample={} duration_us={} bytes={}",
                s.workload, s.transport, miss.sample_index, miss.duration_us, miss.bytes_written
            );
        }
    }

    assert_eq!(
        summaries.len(),
        WORKLOADS.len() * 2,
        "every workload must produce direct and threaded timing summaries"
    );
    assert!(
        summaries.iter().all(|s| s.sample_count == SAMPLES),
        "every workload summary must record all {SAMPLES} measured samples"
    );

    if enforce_strict_deadlines() {
        let failed: Vec<String> = summaries
            .iter()
            .filter(|s| !s.passed())
            .map(FrameTimingSummary::format_report_line)
            .collect();
        assert!(
            failed.is_empty(),
            "8.33 ms complete-frame deadline missed:\n{}",
            failed.join("\n")
        );
    }
    Ok(())
}

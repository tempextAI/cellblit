use super::scroll_present::{
    ScrollPresentScenario, checkerboard_layer, diff_frame_pair, intern_corpus,
};

use cellblit as opentui;
use opentui::renderer::BufferDiff;
use opentui::terminal::OutputCapture;
use opentui::{Cell, GraphemePool, OptimizedBuffer, Rgba, Style, SurfaceStack};
use std::io;
use std::time::{Duration, Instant};

/// Performance budget configuration.
///
/// Each budget is a hard ceiling on the median measurement scaled to the
/// scenario's canonical operation count.
///
/// # How these numbers were chosen
///
/// Every budget is **five times the slowest minimum observed** over four runs
/// on the reference machine (M3 Max) while it was busy — load average 20 to
/// 30, with other builds running. Enforcement uses the minimum for the reason
/// given at the comparison itself: across those runs the minimum moved by
/// about 1.4x and the median by 2.5 to 3x, so a budget on the median cannot
/// be tight without being flaky.
///
/// Five times the worst minimum means a **ten times regression fails**, which
/// is the property these budgets are for. Most of the previous values did not
/// have it: `set_cell_10k` allowed a thousand times its measurement and
/// `draw_text_100x` far more, so a hundredfold regression passed unremarked.
/// Loose enough to never flake is also loose enough to never fire.
///
/// Enforcement is opt-in through `OPENTUI_ENFORCE_BENCHMARK_BUDGETS=1`, set by
/// the local benchmark gate. Standard test runs use the same
/// test without the flag, so it reports numbers from a machine these budgets
/// were not calibrated on and never fails on them.
///
/// Re-measure before changing a budget, and say what the machine was doing.
mod budgets {
    use super::Duration;

    /// 100 pool-aware buffer clears (200x50 = 10,000 cells). Slowest min 2.30 ms.
    pub const CLEAR_WITH_POOL_100X: Duration = Duration::from_millis(12);

    /// 100 pool-aware text draws including a wide grapheme. Slowest min 0.28 ms.
    pub const DRAW_TEXT_WITH_POOL_100X: Duration = Duration::from_micros(1_400);

    /// 10,000 cell set operations. Slowest min 0.134 ms.
    pub const SET_CELL_10K: Duration = Duration::from_micros(700);

    /// 1,000 buffer-to-buffer copies. Slowest min 81 ms.
    pub const BUFFER_COPY_1K: Duration = Duration::from_millis(400);

    /// 100 `fill_rect` operations (50x20 region). Slowest min 0.184 ms.
    pub const FILL_RECT_100X: Duration = Duration::from_millis(1);

    /// 200 composites written into a target buffer (120x40 stack).
    /// Slowest min 17.1 ms, against 1.7 ms for `composite()` alone in the same
    /// run — eight times the cost of what this scenario used to measure.
    pub const SURFACE_COMPOSITE_TO_BUFFER_200X: Duration = Duration::from_millis(85);

    /// 100 diffs of a 200x50 frame pair against a reused diff.
    /// Slowest min 3.61 ms.
    pub const DIFF_COMPUTE_INTO_100X: Duration = Duration::from_millis(18);

    /// Interning 8,000 distinct multi-codepoint graphemes. Slowest min 2.30 ms.
    ///
    /// This budget is not theoretical: before `active_count()` became O(1) the
    /// same corpus measured a 29.7 ms minimum on this machine, so this ceiling
    /// fails on the code as it shipped in 0.7.0.
    pub const GRAPHEME_INTERN_8K: Duration = Duration::from_millis(12);

    /// 100 log frames appended at the bottom through `Renderer::present`.
    /// Slowest min 292.906 ms.
    pub const LOG_APPEND_PRESENT_100X: Duration = Duration::from_millis(1_600);

    /// 100 editor frames with a row inserted in the middle through
    /// `Renderer::present`. Slowest min 116.450 ms.
    pub const EDITOR_INSERT_PRESENT_100X: Duration = Duration::from_millis(600);
}

/// Number of interleaved sampling rounds. Odd so the median is one sample.
pub const SAMPLE_ROUNDS: usize = 9;

/// Target duration for one calibrated sample. Long enough to swamp timer
/// resolution, short enough to keep the mandatory gate fast.
pub const SAMPLE_TARGET: Duration = Duration::from_millis(2);

/// Minimum time spent warming up each scenario before calibration settles.
const WARMUP_TARGET: Duration = Duration::from_millis(5);

/// Iteration bounds keep calibration finite on any machine.
const MIN_ITERATIONS: u64 = 1;
const MAX_ITERATIONS: u64 = 10_000_000;

/// Multiplier that converts a median absolute deviation into an estimate of
/// one standard deviation for normally distributed noise. Used only for the
/// reported upper noise bound; pass/fail always compares the median.
pub const MAD_SIGMA_SCALE: f64 = 1.4826;

/// One budget-checked scenario: a repeatable operation plus the operation
/// count its absolute budget was originally defined for.
pub struct BudgetScenario {
    pub name: &'static str,
    pub canonical_ops: u64,
    pub budget: Duration,
    pub run: Box<dyn FnMut()>,
}

pub struct BudgetMeasurement {
    pub name: &'static str,
    pub median_ms: f64,
    pub min_ms: f64,
    pub mad_ms: f64,
    pub upper_ms: f64,
    pub budget_ms: f64,
    pub pass: bool,
}

pub fn time_batch(run: &mut dyn FnMut(), iterations: u64) -> Duration {
    let start = Instant::now();
    for _ in 0..iterations {
        run();
    }
    start.elapsed()
}

fn clamp_iterations(value: u64) -> u64 {
    value.clamp(MIN_ITERATIONS, MAX_ITERATIONS)
}

/// Size the per-sample iteration count so one sample lands near
/// `SAMPLE_TARGET`. Ported from the upstream calibration plan: run growing
/// batches until the warmup time is spent, extrapolate an iteration count
/// from the last warmup batch, then refine with up to five bounded pilot
/// runs that stop once a pilot lands within 10% of the target.
pub fn calibrate(run: &mut dyn FnMut()) -> u64 {
    let target_ns = SAMPLE_TARGET.as_nanos() as f64;
    let warmup_ns = WARMUP_TARGET.as_nanos();
    let mut batch: u64 = 64;
    let mut warmed: u128 = 0;
    let mut last_elapsed_ns = 1.0_f64;
    let mut last_batch = batch;

    while warmed < warmup_ns {
        let elapsed = time_batch(run, batch);
        warmed += elapsed.as_nanos();
        last_elapsed_ns = elapsed.as_nanos().max(1) as f64;
        last_batch = batch;
        let scale = (target_ns / last_elapsed_ns).clamp(0.25, 64.0);
        batch = clamp_iterations((batch as f64 * scale).round() as u64);
    }

    let mut iterations =
        clamp_iterations((last_batch as f64 * target_ns / last_elapsed_ns).round() as u64);
    for _ in 0..5 {
        let pilot_ns = time_batch(run, iterations).as_nanos().max(1) as f64;
        if pilot_ns >= target_ns * 0.9 && pilot_ns <= target_ns * 1.1 {
            break;
        }
        let scale = (target_ns / pilot_ns).clamp(0.125, 16.0);
        iterations = clamp_iterations((iterations as f64 * scale).round() as u64);
    }
    iterations
}

pub fn median_of(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        f64::midpoint(sorted[middle - 1], sorted[middle])
    } else {
        sorted[middle]
    }
}

pub fn median_abs_deviation(values: &[f64], center: f64) -> f64 {
    let deviations: Vec<f64> = values.iter().map(|value| (value - center).abs()).collect();
    median_of(&deviations)
}

pub fn duration_ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

pub fn drain_capture(capture: &mut OutputCapture) -> io::Result<()> {
    loop {
        let chunk = capture.read_new()?;
        if chunk.is_empty() {
            return Ok(());
        }
        std::hint::black_box(chunk);
    }
}

/// Build the budget-checked scenarios in their fixed reporting order.
/// Each scenario owns its state so the interleaved sampler can call them
/// back to back.
///
/// Every scenario must name a function the renderer or an application really
/// calls. Three of these used to name the convenience variant beside the real
/// one — `clear()` for `clear_with_pool()`, `draw_text()` for
/// `draw_text_with_pool()`, `composite()` for `composite_to_buffer()` — so the
/// gate measured code no frame ran and reported it as coverage. Before adding
/// a scenario, find the call site.
///
/// Repointing those three left the non-pool `clear()` and `draw_text()`
/// without a budget. They are still public and applications drawing plain
/// ASCII do call them, so that is a real gap — just a smaller one than
/// measuring them in place of the paths every frame goes through.
pub fn build_budget_scenarios() -> io::Result<Vec<BudgetScenario>> {
    // The renderer calls clear_with_pool() twice per frame (renderer/mod.rs:701
    // and :764), never clear(). It walks the cells to release graphemes rather
    // than filling in one memset, and that walk is the cost worth watching.
    //
    // The buffer holds no graphemes, so the release branch inside the walk
    // never runs. That is close to a real frame, where a few dozen
    // multi-codepoint graphemes sit among ten thousand cells, and it keeps the
    // scenario measuring one thing.
    let mut clear_buffer = OptimizedBuffer::new(200, 50);
    let mut clear_pool = GraphemePool::new();
    // Text with a skin-tone modifier and wide characters: the pool path exists
    // for exactly this, and ASCII-only text would not enter it.
    let mut text_buffer = OptimizedBuffer::new(200, 50);
    let mut text_pool = GraphemePool::new();
    let text_style = Style::fg(Rgba::WHITE);
    let mut set_buffer = OptimizedBuffer::new(200, 50);
    let set_cell = Cell::new('X', Style::fg(Rgba::RED));
    let copy_src = OptimizedBuffer::new(100, 40);
    let mut copy_dst = OptimizedBuffer::new(200, 50);
    let mut fill_buffer = OptimizedBuffer::new(200, 50);
    let base_stack = SurfaceStack::new(checkerboard_layer(120, 40));
    let mut composite_target = OptimizedBuffer::new(120, 40);
    let (diff_old, diff_new) = diff_frame_pair(200, 50);
    // Reused across samples, as the renderer reuses one diff across frames.
    let mut diff = BufferDiff::with_capacity(1_024);
    let intern_corpus = intern_corpus(8_000);

    let mut log_append = ScrollPresentScenario::new()?;
    log_append.present_current()?;
    let mut editor_insert = ScrollPresentScenario::new()?;
    editor_insert.present_current()?;

    Ok(vec![
        BudgetScenario {
            name: "clear_with_pool_100x",
            canonical_ops: 100,
            budget: budgets::CLEAR_WITH_POOL_100X,
            run: Box::new(move || clear_buffer.clear_with_pool(&mut clear_pool, Rgba::BLACK)),
        },
        BudgetScenario {
            name: "draw_text_with_pool_100x",
            canonical_ops: 100,
            budget: budgets::DRAW_TEXT_WITH_POOL_100X,
            run: Box::new(move || {
                text_buffer.draw_text_with_pool(
                    &mut text_pool,
                    0,
                    0,
                    "Hello, OpenTUI! 👋🏽 日本",
                    text_style,
                );
            }),
        },
        BudgetScenario {
            name: "set_cell_10k",
            canonical_ops: 10_000,
            budget: budgets::SET_CELL_10K,
            run: Box::new(move || set_buffer.set(10, 10, set_cell)),
        },
        BudgetScenario {
            name: "buffer_copy_1k",
            canonical_ops: 1_000,
            budget: budgets::BUFFER_COPY_1K,
            run: Box::new(move || copy_dst.draw_buffer(0, 0, &copy_src)),
        },
        BudgetScenario {
            name: "fill_rect_100x",
            canonical_ops: 100,
            budget: budgets::FILL_RECT_100X,
            run: Box::new(move || fill_buffer.fill_rect(10, 10, 50, 20, Rgba::BLUE)),
        },
        BudgetScenario {
            // composite() returns a fresh Vec that the renderer never uses on
            // its own; composite_to_buffer() is the integration point, and it
            // writes every cell of the stack into the target. Compare it
            // against `composite_reference_200x` below, the same stack's
            // composite() alone, which is what the budget was written
            // against.
            name: "surface_composite_to_buffer_200x",
            canonical_ops: 200,
            budget: budgets::SURFACE_COMPOSITE_TO_BUFFER_200X,
            run: Box::new(move || base_stack.composite_to_buffer(&mut composite_target)),
        },
        BudgetScenario {
            // The frame-emission decision: what present() spends before it
            // writes a byte. Nothing covered this, which is how a diff
            // regression could reach a release unmeasured.
            //
            // This case isolates the diff decision. The public-path scroll
            // cases below cover emission through `Renderer::present` while
            // `OutputCapture` diverts its stdout bytes from the terminal.
            name: "diff_compute_into_100x",
            canonical_ops: 100,
            budget: budgets::DIFF_COMPUTE_INTO_100X,
            run: Box::new(move || {
                diff.compute_into(&diff_old, &diff_new)
                    .expect("the pair is built at one size");
            }),
        },
        BudgetScenario {
            // Interning is quadratic the moment alloc() walks the slots, and
            // it sits under every multi-codepoint grapheme drawn
            // (buffer/drawing.rs:77). One sample is a whole pool, built and
            // dropped, so the cost of the last insertion is inside the number.
            name: "grapheme_intern_8k",
            canonical_ops: 1,
            budget: budgets::GRAPHEME_INTERN_8K,
            run: Box::new(move || {
                let mut pool = GraphemePool::new();
                for grapheme in &intern_corpus {
                    std::hint::black_box(pool.intern(grapheme));
                }
            }),
        },
        BudgetScenario {
            // Public end-to-end scroll path. Each frame removes the top row,
            // appends a unique row at the bottom, draws through `buffer()`, and
            // presents through `Renderer::present` with scroll optimization on.
            name: "log_append_present_100x",
            canonical_ops: 100,
            budget: budgets::LOG_APPEND_PRESENT_100X,
            run: Box::new(move || {
                log_append.append_at_bottom();
                assert!(
                    log_append.present_current().is_ok(),
                    "log append frame should present"
                );
            }),
        },
        BudgetScenario {
            // Public end-to-end editor path. Each frame inserts a unique row at
            // the middle, drops the bottom row, and presents the shifted frame.
            name: "editor_insert_present_100x",
            canonical_ops: 100,
            budget: budgets::EDITOR_INSERT_PRESENT_100X,
            run: Box::new(move || {
                editor_insert.insert_at_middle();
                assert!(
                    editor_insert.present_current().is_ok(),
                    "editor insert frame should present"
                );
            }),
        },
    ])
}

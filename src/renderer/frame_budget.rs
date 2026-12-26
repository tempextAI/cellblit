//! Complete-frame `160x50` timing collector and 120 Hz deadline evaluator.
//!
//! Measures end-to-end steady-state frame delivery from the first diff
//! operation through completed ANSI write, recording percentiles (`p50`,
//! `p95`, `p99`, `max`, `min`), queue delay, input-to-present latency, bytes
//! written, drops, coalesced frames, and every single missed deadline.

#![forbid(unsafe_code)]

use std::time::Duration;

/// Steady-state complete-frame deadline: `<= 8.33 ms` (120 Hz).
pub const TES_OS_03_FRAME_BUDGET: Duration = Duration::from_micros(8_330);

/// Reference viewport dimensions (`160x50`) for steady-state frame budgets.
pub const TES_OS_03_VIEWPORT: (u32, u32) = (160, 50);

/// One recorded sample whose complete diff + ANSI write duration exceeded the
/// configured deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameDeadlineMiss {
    /// Zero-based post-warmup sample index.
    pub sample_index: usize,
    /// Measured duration in microseconds.
    pub duration_us: u64,
    /// Bytes delivered to the terminal writer for this frame.
    pub bytes_written: usize,
}

/// Complete-frame timing and backpressure report for one workload and transport.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameTimingSummary {
    /// Workload label (e.g., `idle`, `document_scroll`, `full_damage`).
    pub workload: String,
    /// Delivery path (`direct` or `threaded`).
    pub transport: String,
    /// Build profile description.
    pub profile: String,
    /// Viewport width in cells.
    pub viewport_width: u32,
    /// Viewport height in cells.
    pub viewport_height: u32,
    /// Number of unrecorded warmup frames executed before sampling.
    pub warmup_samples: usize,
    /// Number of measured samples.
    pub sample_count: usize,
    /// Enforced deadline in microseconds.
    pub budget_us: u64,
    /// Fastest measured sample in microseconds.
    pub min_us: u64,
    /// 50th percentile (median) in microseconds.
    pub p50_us: u64,
    /// 95th percentile in microseconds.
    pub p95_us: u64,
    /// 99th percentile in microseconds.
    pub p99_us: u64,
    /// Slowest measured sample in microseconds.
    pub max_us: u64,
    /// Total ANSI bytes accepted by the writer across measured samples.
    pub total_bytes_written: u64,
    /// Cumulative dropped frames reported by the renderer.
    pub dropped_frames: u64,
    /// Cumulative coalesced frames reported by the renderer.
    pub coalesced_frames: u64,
    /// Maximum observed queue/handoff delay in microseconds.
    pub queue_delay_max_us: u64,
    /// 99th percentile input-to-present latency in microseconds.
    pub input_to_present_p99_us: u64,
    /// Every measured sample that exceeded `budget_us`.
    pub misses: Vec<FrameDeadlineMiss>,
}

impl FrameTimingSummary {
    /// True only when at least one sample ran and **zero** samples missed the
    /// deadline. A fast minimum or p99 never masks a deadline miss.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.sample_count > 0 && self.misses.is_empty()
    }

    /// Format a single human- and machine-readable summary line.
    #[must_use]
    pub fn format_report_line(&self) -> String {
        format!(
            "{:<16} {:<8} {}x{} n={} (warmup={}) | min={}us p50={}us p95={}us p99={}us max={}us budget={}us | queue_max={}us i2p_p99={}us bytes={} drops={} coalesced={} misses={} status={}",
            self.workload,
            self.transport,
            self.viewport_width,
            self.viewport_height,
            self.sample_count,
            self.warmup_samples,
            self.min_us,
            self.p50_us,
            self.p95_us,
            self.p99_us,
            self.max_us,
            self.budget_us,
            self.queue_delay_max_us,
            self.input_to_present_p99_us,
            self.total_bytes_written,
            self.dropped_frames,
            self.coalesced_frames,
            self.misses.len(),
            if self.passed() { "PASS" } else { "FAIL" }
        )
    }
}

/// Accumulates post-warmup complete-frame samples and produces a
/// [`FrameTimingSummary`].
#[derive(Clone, Debug)]
pub struct FrameBudgetCollector {
    workload: String,
    transport: String,
    profile: String,
    warmup_samples: usize,
    budget_us: u64,
    frame_durations_us: Vec<u64>,
    input_to_present_us: Vec<u64>,
    queue_delay_max_us: u64,
    total_bytes_written: u64,
    dropped_frames: u64,
    coalesced_frames: u64,
    misses: Vec<FrameDeadlineMiss>,
}

impl FrameBudgetCollector {
    /// Start collecting samples for one workload/transport combination.
    #[must_use]
    pub fn new(
        workload: impl Into<String>,
        transport: impl Into<String>,
        warmup_samples: usize,
        budget: Duration,
        profile: impl Into<String>,
    ) -> Self {
        Self {
            workload: workload.into(),
            transport: transport.into(),
            profile: profile.into(),
            warmup_samples,
            budget_us: duration_to_micros_ceil(budget),
            frame_durations_us: Vec::new(),
            input_to_present_us: Vec::new(),
            queue_delay_max_us: 0,
            total_bytes_written: 0,
            dropped_frames: 0,
            coalesced_frames: 0,
            misses: Vec::new(),
        }
    }

    /// Record one completed post-warmup frame sample.
    pub fn record_sample(
        &mut self,
        frame_duration: Duration,
        queue_delay: Duration,
        input_to_present: Duration,
        bytes_written: usize,
        dropped_frames: u64,
        coalesced_frames: u64,
    ) {
        let sample_index = self.frame_durations_us.len();
        let duration_us = duration_to_micros_ceil(frame_duration);
        let queue_us = duration_to_micros_ceil(queue_delay);
        let i2p_us = duration_to_micros_ceil(input_to_present);

        self.frame_durations_us.push(duration_us);
        self.input_to_present_us.push(i2p_us);
        if queue_us > self.queue_delay_max_us {
            self.queue_delay_max_us = queue_us;
        }
        self.total_bytes_written = self
            .total_bytes_written
            .saturating_add(bytes_written as u64);
        self.dropped_frames = dropped_frames;
        self.coalesced_frames = coalesced_frames;

        if duration_us > self.budget_us {
            self.misses.push(FrameDeadlineMiss {
                sample_index,
                duration_us,
                bytes_written,
            });
        }
    }

    /// Compute nearest-rank percentiles and finalize the report.
    #[must_use]
    pub fn finish(mut self, viewport_width: u32, viewport_height: u32) -> FrameTimingSummary {
        self.frame_durations_us.sort_unstable();
        self.input_to_present_us.sort_unstable();

        let sample_count = self.frame_durations_us.len();
        let min_us = self.frame_durations_us.first().copied().unwrap_or(0);
        let max_us = self.frame_durations_us.last().copied().unwrap_or(0);
        let p50_us = nearest_rank_percentile(&self.frame_durations_us, 50);
        let p95_us = nearest_rank_percentile(&self.frame_durations_us, 95);
        let p99_us = nearest_rank_percentile(&self.frame_durations_us, 99);
        let input_to_present_p99_us = nearest_rank_percentile(&self.input_to_present_us, 99);

        FrameTimingSummary {
            workload: self.workload,
            transport: self.transport,
            profile: self.profile,
            viewport_width,
            viewport_height,
            warmup_samples: self.warmup_samples,
            sample_count,
            budget_us: self.budget_us,
            min_us,
            p50_us,
            p95_us,
            p99_us,
            max_us,
            total_bytes_written: self.total_bytes_written,
            dropped_frames: self.dropped_frames,
            coalesced_frames: self.coalesced_frames,
            queue_delay_max_us: self.queue_delay_max_us,
            input_to_present_p99_us,
            misses: self.misses,
        }
    }
}

fn duration_to_micros_ceil(duration: Duration) -> u64 {
    let nanos = duration.as_nanos();
    let micros = nanos.div_ceil(1_000);
    u64::try_from(micros).unwrap_or(u64::MAX)
}

fn nearest_rank_percentile(sorted: &[u64], percentile: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let rank = (sorted.len().saturating_mul(percentile)).div_ceil(100);
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

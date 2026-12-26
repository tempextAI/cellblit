//! Frame statistics of [`CliRenderer`], read with [`CliRenderer::stats`].
//!
//! A frame time is the renderer's clock time from the start of
//! [`CliRenderer::render_frame`] or [`CliRenderer::render_frame_headless`] to
//! its end. Frame times are kept only while
//! [`CliRendererConfig::gather_stats`](super::CliRendererConfig::gather_stats)
//! is true. Upstream parity: `CliRenderer.getStats` and `gatherStats`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::CliRenderer;

/// The default maximum number of frame times a renderer keeps.
/// Upstream's `maxStatSamples` default.
pub(super) const DEFAULT_MAX_STAT_SAMPLES: usize = 300;

/// The length of the window that [`CliRendererStats::fps`] counts frames in.
const FPS_WINDOW: Duration = Duration::from_secs(1);

/// Frame statistics that [`CliRenderer::stats`] reports.
///
/// Upstream parity: `CliRendererStats`, without the native renderer fields
/// and `frameCallbackTime`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CliRendererStats {
    /// Frames rendered so far. It is the same count as
    /// [`CliRenderer::frame_id`].
    pub frame_count: u64,
    /// Frames rendered in the last whole second of clock time, as upstream's
    /// `fps`. The first second starts at the end of the first frame. Zero
    /// until that second has passed.
    pub fps: u32,
    /// The last frame times, oldest first, at most 300. Empty while
    /// `gather_stats` is false.
    pub frame_times: Vec<Duration>,
    /// The mean of `frame_times`. Zero when there are none.
    pub average_frame_time: Duration,
    /// The shortest of `frame_times`. Zero when there are none.
    pub min_frame_time: Duration,
    /// The longest of `frame_times`. Zero when there are none.
    pub max_frame_time: Duration,
}

/// The state a renderer keeps between frames for its statistics.
#[derive(Debug, Default)]
pub(super) struct FrameStats {
    samples: VecDeque<Duration>,
    window_start: Option<Instant>,
    window_frames: u32,
    fps: u32,
}

impl CliRenderer {
    /// Return the frame statistics.
    ///
    /// The frame count and `fps` are always kept. The frame times and their
    /// average, minimum and maximum need
    /// [`CliRendererConfig::gather_stats`](super::CliRendererConfig::gather_stats).
    /// Upstream parity: `CliRenderer.getStats`.
    #[must_use]
    pub fn stats(&self) -> CliRendererStats {
        let samples = &self.frame_stats.samples;
        let total = samples
            .iter()
            .fold(Duration::ZERO, |sum, time| sum.saturating_add(*time));
        let count = u32::try_from(samples.len()).unwrap_or(u32::MAX);
        CliRendererStats {
            frame_count: self.frame_id,
            fps: self.frame_stats.fps,
            frame_times: samples.iter().copied().collect(),
            average_frame_time: total.checked_div(count).unwrap_or_default(),
            min_frame_time: samples.iter().min().copied().unwrap_or_default(),
            max_frame_time: samples.iter().max().copied().unwrap_or_default(),
        }
    }

    /// Record the end of a frame that started at `started`.
    pub(super) fn record_frame_stats(&mut self, started: Instant) {
        let now = self.clock.now();
        let stats = &mut self.frame_stats;
        if self.config.gather_stats {
            let cap = self.config.max_stat_samples;
            if cap == 0 {
                stats.samples.clear();
            } else {
                while stats.samples.len() >= cap {
                    stats.samples.pop_front();
                }
                stats
                    .samples
                    .push_back(now.saturating_duration_since(started));
            }
        } else {
            stats.samples.clear();
        }

        let window_start = *stats.window_start.get_or_insert(now);
        stats.window_frames = stats.window_frames.saturating_add(1);
        if now.saturating_duration_since(window_start) >= FPS_WINDOW {
            stats.fps = stats.window_frames;
            stats.window_frames = 0;
            stats.window_start = Some(now);
        }
    }
}

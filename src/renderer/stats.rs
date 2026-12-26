//! Native render, allocator, and build diagnostic statistics records.
//!
//! Covers upstream `zig.ts:29-37` compatibility records (`NativeRenderStats`,
//! `AllocatorStats`, and `BuildOptions`) (rows R165 and R166)
//! while keeping [`super::RenderStats`] and [`super::RenderThroughputStats`]
//! unchanged for existing callers.

use super::{RenderStats, RenderThroughputStats};

/// Compatibility render statistics record combining [`RenderStats`] and
/// [`RenderThroughputStats`] with millisecond timing units.
///
/// Mirrors upstream `NativeRenderStats` (`zig.ts:29-37`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct NativeRenderStats {
    /// Total frames presented so far, including unchanged frames.
    pub frames: u64,
    /// Duration of the last presented frame, in milliseconds.
    pub last_frame_time_ms: f64,
    /// Cells updated in the most recent presented frame.
    pub last_frame_cells: usize,
    /// Cumulative cells updated across all presented frames.
    pub cells_changed: u64,
    /// Encoded output bytes written in the most recent presented frame.
    pub last_frame_bytes: usize,
    /// Cumulative encoded output bytes written across all presented frames.
    pub bytes_written: u64,
    /// Effective frame rate implied by `last_frame_time_ms`, in frames per second.
    pub fps: f32,
    /// Bytes held by the front and back cell buffers.
    pub buffer_bytes: usize,
    /// Bytes held by the front and back hit grids.
    pub hitgrid_bytes: usize,
    /// Total memory bytes held by the renderer (`buffer_bytes + hitgrid_bytes`).
    pub total_bytes: usize,
}

impl NativeRenderStats {
    /// Build a compatibility record from [`RenderStats`] alone.
    ///
    /// Cumulative throughput counters default to zero; use
    /// [`from_stats`](Self::from_stats) when [`RenderThroughputStats`] is
    /// available.
    #[must_use]
    pub fn from_render_stats(stats: &RenderStats) -> Self {
        Self {
            frames: stats.frames,
            last_frame_time_ms: stats.last_frame_time.as_secs_f64() * 1000.0,
            last_frame_cells: stats.last_frame_cells,
            cells_changed: 0,
            last_frame_bytes: 0,
            bytes_written: 0,
            fps: stats.fps,
            buffer_bytes: stats.buffer_bytes,
            hitgrid_bytes: stats.hitgrid_bytes,
            total_bytes: stats.total_bytes,
        }
    }

    /// Build a compatibility record from both [`RenderStats`] and
    /// [`RenderThroughputStats`].
    #[must_use]
    pub fn from_stats(stats: &RenderStats, throughput: RenderThroughputStats) -> Self {
        Self {
            frames: stats.frames.max(throughput.frames),
            last_frame_time_ms: stats.last_frame_time.as_secs_f64() * 1000.0,
            last_frame_cells: throughput.last_frame_cells,
            cells_changed: throughput.cells_changed,
            last_frame_bytes: throughput.last_frame_bytes,
            bytes_written: throughput.bytes_written,
            fps: stats.fps,
            buffer_bytes: stats.buffer_bytes,
            hitgrid_bytes: stats.hitgrid_bytes,
            total_bytes: stats.total_bytes,
        }
    }
}

impl From<&RenderStats> for NativeRenderStats {
    fn from(stats: &RenderStats) -> Self {
        Self::from_render_stats(stats)
    }
}

impl From<(&RenderStats, RenderThroughputStats)> for NativeRenderStats {
    fn from((stats, throughput): (&RenderStats, RenderThroughputStats)) -> Self {
        Self::from_stats(stats, throughput)
    }
}

/// Compatibility allocator diagnostics record mirroring upstream
/// `AllocatorStats` (`zig.ts:29-37`, row R165).
///
/// Rust manages memory through the global allocator rather than a Zig arena, so
/// [`from_render_stats`](Self::from_render_stats) reports the renderer's known
/// buffer and hit-grid allocations cleanly without unsafe allocator hooks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AllocatorStats {
    /// Total renderer-accounted bytes currently allocated.
    pub total_allocated_bytes: usize,
    /// Number of active renderer buffer groups (cell buffers and hit grids).
    pub active_allocations: usize,
    /// Peak renderer-accounted bytes observed for this snapshot.
    pub peak_allocated_bytes: usize,
    /// Bytes held by the front and back cell buffers.
    pub buffer_bytes: usize,
    /// Bytes held by the front and back hit grids.
    pub hitgrid_bytes: usize,
}

impl AllocatorStats {
    /// Derive renderer allocation diagnostics from [`RenderStats`].
    #[must_use]
    pub const fn from_render_stats(stats: &RenderStats) -> Self {
        let buffer_group = if stats.buffer_bytes > 0 { 1 } else { 0 };
        let hitgrid_group = if stats.hitgrid_bytes > 0 { 1 } else { 0 };
        Self {
            total_allocated_bytes: stats.total_bytes,
            active_allocations: buffer_group + hitgrid_group,
            peak_allocated_bytes: stats.total_bytes,
            buffer_bytes: stats.buffer_bytes,
            hitgrid_bytes: stats.hitgrid_bytes,
        }
    }
}

impl From<&RenderStats> for AllocatorStats {
    fn from(stats: &RenderStats) -> Self {
        Self::from_render_stats(stats)
    }
}

/// Compatibility build diagnostics record mirroring upstream `BuildOptions`
/// (`zig.ts:29-37`, row R165).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BuildOptions {
    /// Static backend identifier for this Rust renderer build.
    pub backend: &'static str,
    /// Whether this binary was built with debug assertions enabled.
    pub debug: bool,
    /// Package version from `Cargo.toml`.
    pub version: &'static str,
}

impl BuildOptions {
    /// Return build diagnostics for the current compiled crate.
    #[must_use]
    pub const fn current() -> Self {
        Self {
            backend: "cellblit-rust",
            debug: cfg!(debug_assertions),
            version: env!("CARGO_PKG_VERSION"),
        }
    }
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self::current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn native_render_stats_converts_units_and_merges_throughput() {
        let stats = RenderStats {
            frames: 12,
            last_frame_time: Duration::from_micros(16_500),
            last_frame_cells: 40,
            fps: 60.0,
            buffer_bytes: 8_192,
            hitgrid_bytes: 2_048,
            total_bytes: 10_240,
        };

        let basic = NativeRenderStats::from(&stats);
        assert_eq!(basic.frames, 12);
        assert!((basic.last_frame_time_ms - 16.5).abs() < 1e-9);
        assert_eq!(basic.last_frame_cells, 40);
        assert!((basic.fps - 60.0).abs() < 1e-6);
        assert_eq!(basic.total_bytes, 10_240);
        // Negative control: from_render_stats leaves cumulative byte counters at 0.
        assert_eq!(basic.bytes_written, 0);
        assert_eq!(basic.cells_changed, 0);

        let throughput = RenderThroughputStats {
            frames: 12,
            last_frame_cells: 40,
            cells_changed: 480,
            last_frame_bytes: 1_200,
            bytes_written: 14_400,
        };
        let combined = NativeRenderStats::from((&stats, throughput));
        assert_eq!(combined.cells_changed, 480);
        assert_eq!(combined.last_frame_bytes, 1_200);
        assert_eq!(combined.bytes_written, 14_400);
        assert_eq!(combined.buffer_bytes, 8_192);
        assert_eq!(combined.hitgrid_bytes, 2_048);
    }

    #[test]
    fn allocator_stats_and_build_options_report_zero_and_populated_states() {
        // Negative control: empty RenderStats reports zero active allocations.
        let empty = AllocatorStats::from(&RenderStats::default());
        assert_eq!(empty.active_allocations, 0);
        assert_eq!(empty.total_allocated_bytes, 0);
        assert_eq!(empty.peak_allocated_bytes, 0);

        let populated = AllocatorStats::from(&RenderStats {
            buffer_bytes: 4_096,
            hitgrid_bytes: 1_024,
            total_bytes: 5_120,
            ..RenderStats::default()
        });
        assert_eq!(populated.active_allocations, 2);
        assert_eq!(populated.total_allocated_bytes, 5_120);
        assert_eq!(populated.buffer_bytes, 4_096);
        assert_eq!(populated.hitgrid_bytes, 1_024);

        let build = BuildOptions::default();
        assert_eq!(build, BuildOptions::current());
        assert_eq!(build.backend, "cellblit-rust");
        assert!(
            !build.version.is_empty(),
            "package version must be non-empty"
        );
    }
}

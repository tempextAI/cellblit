//! Deterministic capture core: a bounded ring of captured PCM frames with
//! drop accounting, level metering, and drain-after-stop semantics.
//!
//! The device side (cpal) only pushes frames in through
//! [`CaptureBuffer::push_frames`]; everything here is pure `std` code so
//! the same paths run under a synthetic signal in tests and headless
//! demos.

use super::engine::LevelMeter;
use super::stream::PcmRing;

/// Capture buffer configuration.
#[derive(Debug, Clone, Copy)]
pub struct CaptureConfig {
    /// Interleaved channel count.
    pub channels: u16,
    /// Sample rate in frames per second.
    pub sample_rate: u32,
    /// Ring capacity in frames; reads are bounded by this.
    pub capacity_frames: usize,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            channels: 1,
            sample_rate: 48_000,
            capacity_frames: 48_000,
        }
    }
}

/// Capture counters, mirroring the upstream capture stats surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureStats {
    /// Frames accepted into the ring.
    pub frames_captured: u64,
    /// Frames handed to readers.
    pub frames_read: u64,
    /// Frames discarded because the ring was full.
    pub frames_dropped: u64,
    /// Overflow episodes; counted once per overflowing push.
    pub overruns: u32,
}

/// Bounded buffer between a capture source and its consumer.
#[derive(Debug, Clone)]
pub struct CaptureBuffer {
    config: CaptureConfig,
    ring: PcmRing,
    meter: LevelMeter,
    stats: CaptureStats,
    stopped: bool,
}

impl CaptureBuffer {
    /// Create an empty capture buffer.
    #[must_use]
    pub fn new(config: CaptureConfig) -> Self {
        Self {
            ring: PcmRing::new(config.capacity_frames, config.channels),
            config,
            meter: LevelMeter::new(),
            stats: CaptureStats::default(),
            stopped: false,
        }
    }

    /// Configured channel count.
    #[must_use]
    pub fn channels(&self) -> u16 {
        self.config.channels
    }

    /// Configured sample rate.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.config.sample_rate
    }

    /// Offer captured frames. Returns the frames accepted; frames beyond
    /// the ring capacity are dropped and counted, and an overflowing push
    /// counts one overrun. After [`Self::stop`], pushes are rejected.
    pub fn push_frames(&mut self, interleaved: &[f32]) -> usize {
        if self.stopped {
            return 0;
        }
        let offered = interleaved.len() / usize::from(self.config.channels.max(1));
        // The input meter reflects the signal as offered, before drops.
        self.meter.process_block(interleaved);
        let accepted = self.ring.push_frames(interleaved);
        self.stats.frames_captured += accepted as u64;
        let dropped = offered - accepted;
        if dropped > 0 {
            self.stats.frames_dropped += dropped as u64;
            self.stats.overruns += 1;
        }
        accepted
    }

    /// Read up to `frame_count` frames into a fresh interleaved buffer.
    /// The request is bounded by the initialized ring capacity, mirroring
    /// the upstream contract; the returned count is the frames actually
    /// delivered. Reads keep draining after [`Self::stop`].
    pub fn read_frames(&mut self, frame_count: usize) -> (Vec<f32>, usize) {
        let bounded = frame_count.min(self.ring.capacity_frames());
        let mut out = vec![0.0f32; bounded * usize::from(self.config.channels.max(1))];
        let frames_read = self.ring.pop_frames(&mut out);
        self.stats.frames_read += frames_read as u64;
        (out, frames_read)
    }

    /// Frames currently buffered.
    #[must_use]
    pub fn buffered_frames(&self) -> usize {
        self.ring.buffered_frames()
    }

    /// Stop accepting new frames. Buffered frames remain readable.
    /// Idempotent.
    pub fn stop(&mut self) {
        self.stopped = true;
    }

    /// Whether the buffer has been stopped.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Input level meter over the most recently offered block.
    #[must_use]
    pub fn meter(&self) -> LevelMeter {
        self.meter
    }

    /// Counter snapshot.
    #[must_use]
    pub fn stats(&self) -> CaptureStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer_with(capacity_frames: usize, channels: u16) -> CaptureBuffer {
        CaptureBuffer::new(CaptureConfig {
            channels,
            sample_rate: 48_000,
            capacity_frames,
        })
    }

    // Upstream: "Audio capture bounds reads to initialized buffer
    // capacity" — an oversized read request is clamped to capacity.
    #[test]
    fn reads_bounded_by_capacity() {
        let mut capture = buffer_with(8, 1);
        capture.push_frames(&[0.5; 8]);
        let (out, frames_read) = capture.read_frames(1_000);
        assert_eq!(out.len(), 8);
        assert_eq!(frames_read, 8);
    }

    // Overflow drops frames with accounting, one overrun per episode, and
    // the buffered count never exceeds capacity.
    #[test]
    fn overflow_drops_and_counts() {
        let mut capture = buffer_with(8, 1);
        assert_eq!(capture.push_frames(&[0.5; 12]), 8);
        let stats = capture.stats();
        assert_eq!(stats.frames_captured, 8);
        assert_eq!(stats.frames_dropped, 4);
        assert_eq!(stats.overruns, 1);
        assert_eq!(capture.buffered_frames(), 8);

        // A second overflowing push is a second episode.
        assert_eq!(capture.push_frames(&[0.5; 2]), 0);
        assert_eq!(capture.stats().overruns, 2);
    }

    // Upstream: "AudioCaptureStream preserves multichannel interleaving
    // and channel count".
    #[test]
    fn multichannel_interleaving_preserved() {
        let mut capture = buffer_with(4, 2);
        let pattern = [0.1, -0.1, 0.2, -0.2, 0.3, -0.3];
        assert_eq!(capture.push_frames(&pattern), 3);
        let (out, frames_read) = capture.read_frames(3);
        assert_eq!(frames_read, 3);
        for (actual, expected) in out.iter().zip(pattern.iter()) {
            assert!((actual - expected).abs() < f32::EPSILON);
        }
    }

    // Upstream: "Audio capture reads interleaved frames, drains after
    // stop" — stop rejects new frames but buffered PCM stays readable.
    #[test]
    fn drains_after_stop() {
        let mut capture = buffer_with(8, 1);
        capture.push_frames(&[0.25; 6]);
        capture.stop();
        assert!(capture.is_stopped());
        assert_eq!(capture.push_frames(&[0.5; 4]), 0);
        assert_eq!(capture.stats().frames_captured, 6);
        let (_, first) = capture.read_frames(4);
        assert_eq!(first, 4);
        let (_, rest) = capture.read_frames(4);
        assert_eq!(rest, 2);
        // Stop is idempotent.
        capture.stop();
    }

    // The input meter reflects the offered block.
    #[test]
    fn meter_tracks_input_block() {
        let mut capture = buffer_with(8, 1);
        capture.push_frames(&[0.5, -0.5, 0.5, -0.5]);
        assert!((capture.meter().peak() - 0.5).abs() < 0.0001);
        assert!((capture.meter().rms() - 0.5).abs() < 0.0001);
    }
}

//! Bounded PCM ring buffer and the streaming state machine.
//!
//! The state machine is the bounded adaptation of the upstream
//! `AudioStream`: buffering with startup/resume thresholds, underrun
//! accounting (once per starvation), draining a clean end of stream, and
//! reconnect handling with bounded exponential backoff. It consumes PCM
//! frames from any caller-supplied source — there is no network code and
//! no compressed-audio decoding here.

use super::bound_frames;

/// Fixed-capacity ring buffer of interleaved `f32` PCM frames.
#[derive(Debug, Clone)]
pub struct PcmRing {
    samples: Vec<f32>,
    channels: usize,
    /// Read position in samples.
    head: usize,
    /// Number of buffered samples.
    len: usize,
}

impl PcmRing {
    /// Create a ring holding at most `capacity_frames` frames of
    /// `channels`-channel audio. Zero values are clamped to one, and the
    /// request is bounded by the sample budget: `capacity_frames` reaches
    /// this from public configuration, and the ring indexes by the sample
    /// length it reports, so a wrapped product would hand out frames it never
    /// allocated.
    #[must_use]
    pub fn new(capacity_frames: usize, channels: u16) -> Self {
        let channels = usize::from(channels.max(1));
        let capacity_frames = bound_frames(capacity_frames.max(1), channels);
        Self {
            samples: vec![0.0; capacity_frames * channels],
            channels,
            head: 0,
            len: 0,
        }
    }

    /// Capacity in frames.
    #[must_use]
    pub fn capacity_frames(&self) -> usize {
        self.samples.len() / self.channels
    }

    /// Buffered whole frames.
    #[must_use]
    pub fn buffered_frames(&self) -> usize {
        self.len / self.channels
    }

    /// Free space in frames.
    #[must_use]
    pub fn free_frames(&self) -> usize {
        self.capacity_frames() - self.buffered_frames()
    }

    /// Append whole frames from `interleaved`, stopping when full.
    /// Returns the number of frames accepted (backpressure contract).
    pub fn push_frames(&mut self, interleaved: &[f32]) -> usize {
        let offered = interleaved.len() / self.channels;
        let accepted = offered.min(self.free_frames());
        for &sample in &interleaved[..accepted * self.channels] {
            let index = (self.head + self.len) % self.samples.len();
            self.samples[index] = sample;
            self.len += 1;
        }
        accepted
    }

    /// Append whole frames, overwriting the oldest data when full (the
    /// mix-tap contract: the tap mirrors recent output, never blocks it).
    pub fn push_frames_overwrite(&mut self, interleaved: &[f32]) {
        let offered = interleaved.len() / self.channels;
        for frame in 0..offered {
            if self.free_frames() == 0 {
                // Drop the oldest frame.
                self.head = (self.head + self.channels) % self.samples.len();
                self.len -= self.channels;
            }
            for channel in 0..self.channels {
                let index = (self.head + self.len) % self.samples.len();
                self.samples[index] = interleaved[frame * self.channels + channel];
                self.len += 1;
            }
        }
    }

    /// Pop whole frames into `out`, returning the number of frames
    /// written. `out` receives silence past the returned count.
    pub fn pop_frames(&mut self, out: &mut [f32]) -> usize {
        out.fill(0.0);
        let wanted = out.len() / self.channels;
        let taken = wanted.min(self.buffered_frames());
        for sample in out.iter_mut().take(taken * self.channels) {
            *sample = self.samples[self.head];
            self.head = (self.head + 1) % self.samples.len();
            self.len -= 1;
        }
        taken
    }

    /// Copy up to `out.len() / channels` of the newest buffered frames in
    /// chronological order into `out` without draining the ring. `out`
    /// receives silence past the copied frames. Returns the number of whole
    /// frames copied.
    #[must_use]
    pub fn peek_latest_frames(&self, out: &mut [f32]) -> usize {
        out.fill(0.0);
        let wanted = out.len() / self.channels;
        let buffered = self.buffered_frames();
        let taken = wanted.min(buffered);
        if taken == 0 {
            return 0;
        }
        let skip_samples = (buffered - taken) * self.channels;
        let start = (self.head + skip_samples) % self.samples.len();
        let sample_count = taken * self.channels;
        for (offset_index, sample) in out.iter_mut().take(sample_count).enumerate() {
            let index = (start + offset_index) % self.samples.len();
            *sample = self.samples[index];
        }
        taken
    }

    /// Copy the newest whole frames that fit into `out` without draining the
    /// ring, returning the number of interleaved samples written. `out`
    /// receives silence past the written samples.
    #[must_use]
    pub fn peek_samples(&self, out: &mut [f32]) -> usize {
        self.peek_latest_frames(out) * self.channels
    }

    /// Discard all buffered frames.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
}

/// Stream lifecycle states, mirroring the upstream `AudioStreamState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamState {
    /// Waiting for the first data before buffering begins.
    Initializing,
    /// Holding output until the current threshold is buffered.
    Buffering,
    /// Producing buffered frames.
    Playing,
    /// The source dropped; a retry is scheduled. Buffered frames keep
    /// playing.
    Reconnecting,
    /// The source ended cleanly and the buffer drained.
    Ended,
    /// Reconnect attempts were exhausted.
    Errored,
    /// Explicitly disposed; terminal.
    Disposed,
}

impl StreamState {
    /// Short lowercase name, matching the upstream state strings.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Initializing => "initializing",
            Self::Buffering => "buffering",
            Self::Playing => "playing",
            Self::Reconnecting => "reconnecting",
            Self::Ended => "ended",
            Self::Errored => "errored",
            Self::Disposed => "disposed",
        }
    }
}

/// Bounded exponential backoff policy for reconnects.
#[derive(Debug, Clone, Copy)]
pub struct ReconnectPolicy {
    /// Maximum consecutive retry attempts before the stream errors.
    pub max_retries: u32,
    /// Delay before the first retry, in milliseconds.
    pub initial_delay_ms: u64,
    /// Upper bound on any retry delay, in milliseconds.
    pub max_delay_ms: u64,
    /// Multiplier applied per consecutive attempt.
    pub backoff_factor: u32,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            max_retries: 5,
            initial_delay_ms: 1_000,
            max_delay_ms: 30_000,
            backoff_factor: 2,
        }
    }
}

impl ReconnectPolicy {
    /// Delay for 1-based `attempt`: `initial * factor^(attempt-1)`,
    /// saturating, capped at `max_delay_ms`.
    #[must_use]
    pub fn delay_for_attempt(&self, attempt: u32) -> u64 {
        let exponent = attempt.saturating_sub(1);
        let factor = u64::from(self.backoff_factor.max(1)).saturating_pow(exponent.min(63));
        self.initial_delay_ms
            .saturating_mul(factor)
            .min(self.max_delay_ms)
    }
}

/// The decision returned by [`AudioStreamMachine::source_error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconnectDecision {
    /// Retry attempt `attempt` after waiting `delay_ms`.
    RetryAfter {
        /// 1-based consecutive attempt number.
        attempt: u32,
        /// Backoff delay in milliseconds.
        delay_ms: u64,
    },
    /// The retry budget is exhausted (or the stream is terminal); the
    /// stream is now errored.
    GiveUp,
}

/// Stream configuration: channel count, buffer capacity, and thresholds.
#[derive(Debug, Clone, Copy)]
pub struct StreamConfig {
    /// Interleaved channel count.
    pub channels: u16,
    /// Decoded-buffer capacity in frames.
    pub capacity_frames: usize,
    /// Frames required before playback first starts.
    pub startup_frames: usize,
    /// Frames required to resume after an underrun.
    pub resume_frames: usize,
    /// Reconnect backoff policy.
    pub reconnect: ReconnectPolicy,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            channels: 2,
            capacity_frames: 48_000,
            startup_frames: 12_000,
            resume_frames: 4_800,
            reconnect: ReconnectPolicy::default(),
        }
    }
}

/// Counter snapshot for a stream machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamStats {
    /// Current lifecycle state.
    pub state: StreamState,
    /// Frames currently buffered.
    pub buffered_frames: usize,
    /// Buffer capacity in frames.
    pub capacity_frames: usize,
    /// Total frames accepted from the source.
    pub frames_pushed: u64,
    /// Total frames delivered to the mix.
    pub frames_played: u64,
    /// Starvation events; counted once per starvation.
    pub underruns: u32,
    /// Consecutive reconnect attempts (reset after recovery).
    pub reconnect_attempts: u32,
}

/// Deterministic streaming state machine over a bounded PCM buffer.
#[derive(Debug, Clone)]
pub struct AudioStreamMachine {
    config: StreamConfig,
    ring: PcmRing,
    state: StreamState,
    /// Frames required before (re)entering `Playing`.
    threshold_frames: usize,
    ever_played: bool,
    source_ended: bool,
    frames_pushed: u64,
    frames_played: u64,
    underruns: u32,
    reconnect_attempts: u32,
}

impl AudioStreamMachine {
    /// Create a machine in the `Initializing` state.
    #[must_use]
    pub fn new(config: StreamConfig) -> Self {
        let ring = PcmRing::new(config.capacity_frames, config.channels);
        Self {
            // Clamp against the ring's real capacity, not the requested
            // `config.capacity_frames`: the ring bounds itself against the
            // sample budget (see `bound_frames`), so for large channel
            // counts its actual capacity can be smaller than requested. A
            // threshold left above the real capacity can never be reached,
            // leaving the machine stuck `Buffering` forever.
            threshold_frames: config.startup_frames.min(ring.capacity_frames()),
            config,
            ring,
            state: StreamState::Initializing,
            ever_played: false,
            source_ended: false,
            frames_pushed: 0,
            frames_played: 0,
            underruns: 0,
            reconnect_attempts: 0,
        }
    }

    /// Current lifecycle state.
    #[must_use]
    pub fn state(&self) -> StreamState {
        self.state
    }

    /// Counter snapshot.
    #[must_use]
    pub fn stats(&self) -> StreamStats {
        StreamStats {
            state: self.state,
            buffered_frames: self.ring.buffered_frames(),
            capacity_frames: self.ring.capacity_frames(),
            frames_pushed: self.frames_pushed,
            frames_played: self.frames_played,
            underruns: self.underruns,
            reconnect_attempts: self.reconnect_attempts,
        }
    }

    /// Offer decoded frames from the source. Returns the number of frames
    /// accepted; a full buffer accepts fewer than offered (backpressure).
    /// Terminal and reconnecting states accept nothing — a recovering
    /// source must call [`Self::source_recovered`] first.
    pub fn push_frames(&mut self, interleaved: &[f32]) -> usize {
        match self.state {
            StreamState::Initializing => {
                self.state = StreamState::Buffering;
            }
            StreamState::Buffering | StreamState::Playing => {}
            StreamState::Reconnecting
            | StreamState::Ended
            | StreamState::Errored
            | StreamState::Disposed => return 0,
        }
        let accepted = self.ring.push_frames(interleaved);
        self.frames_pushed += accepted as u64;
        self.maybe_start_playing();
        accepted
    }

    /// Pull frames for the mix into `out` (interleaved at the configured
    /// channel count). Returns the frames actually delivered; the rest of
    /// `out` is silence. While buffering, nothing is delivered and
    /// `frames_played` does not advance. While reconnecting, buffered
    /// frames keep playing.
    pub fn read_frames(&mut self, out: &mut [f32]) -> usize {
        out.fill(0.0);
        match self.state {
            StreamState::Initializing
            | StreamState::Ended
            | StreamState::Errored
            | StreamState::Disposed => 0,
            StreamState::Buffering => {
                self.maybe_start_playing();
                if self.state == StreamState::Playing {
                    self.deliver(out)
                } else {
                    0
                }
            }
            StreamState::Playing | StreamState::Reconnecting => self.deliver(out),
        }
    }

    /// Report a source failure (connection drop or failed retry).
    ///
    /// The first failure and each failed retry consume one attempt from
    /// the budget; when attempts exceed `max_retries` the stream becomes
    /// `Errored` and `GiveUp` is returned. Terminal states also return
    /// `GiveUp`.
    pub fn source_error(&mut self) -> ReconnectDecision {
        match self.state {
            StreamState::Ended | StreamState::Errored | StreamState::Disposed => {
                ReconnectDecision::GiveUp
            }
            _ => {
                if self.reconnect_attempts >= self.config.reconnect.max_retries {
                    self.state = StreamState::Errored;
                    return ReconnectDecision::GiveUp;
                }
                self.reconnect_attempts += 1;
                self.state = StreamState::Reconnecting;
                ReconnectDecision::RetryAfter {
                    attempt: self.reconnect_attempts,
                    delay_ms: self
                        .config
                        .reconnect
                        .delay_for_attempt(self.reconnect_attempts),
                }
            }
        }
    }

    /// Report that the source reconnected and will push again. Moves the
    /// machine back to `Buffering`. The startup threshold is preserved
    /// when playback never began; otherwise the resume threshold applies.
    /// Consecutive attempt counting resets once playback resumes.
    pub fn source_recovered(&mut self) {
        if self.state != StreamState::Reconnecting {
            return;
        }
        self.threshold_frames = if self.ever_played {
            self.config.resume_frames.min(self.ring.capacity_frames())
        } else {
            self.config.startup_frames.min(self.ring.capacity_frames())
        };
        self.state = StreamState::Buffering;
        self.maybe_start_playing();
    }

    /// Report a clean end of stream. Buffered frames drain; the machine
    /// becomes `Ended` when the buffer empties.
    pub fn source_ended(&mut self) {
        if matches!(
            self.state,
            StreamState::Ended | StreamState::Errored | StreamState::Disposed
        ) {
            return;
        }
        self.source_ended = true;
        if self.ring.buffered_frames() == 0 {
            self.state = StreamState::Ended;
        } else if self.state != StreamState::Playing {
            // Whatever is buffered is all there will ever be; play it out.
            self.state = StreamState::Playing;
            self.ever_played = true;
        }
    }

    /// Dispose the stream. Terminal and idempotent; the buffer is
    /// discarded and no further frames flow in either direction.
    pub fn dispose(&mut self) {
        self.state = StreamState::Disposed;
        self.ring.clear();
    }

    fn maybe_start_playing(&mut self) {
        if matches!(
            self.state,
            StreamState::Buffering | StreamState::Initializing
        ) && self.ring.buffered_frames() >= self.threshold_frames
        {
            self.state = StreamState::Playing;
            self.ever_played = true;
            // Recovery is complete once playback resumes.
            self.reconnect_attempts = 0;
        }
    }

    fn deliver(&mut self, out: &mut [f32]) -> usize {
        let delivered = self.ring.pop_frames(out);
        self.frames_played += delivered as u64;
        if self.ring.buffered_frames() == 0 {
            if self.source_ended {
                self.state = StreamState::Ended;
            } else if self.state == StreamState::Playing {
                // Starved: count one underrun per starvation and hold
                // output until the resume threshold refills.
                self.underruns += 1;
                self.threshold_frames = self.config.resume_frames.min(self.ring.capacity_frames());
                self.state = StreamState::Buffering;
            }
            // While reconnecting, an empty buffer stays silent without
            // extra underrun accounting; the reconnect already covers it.
        }
        delivered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> StreamConfig {
        StreamConfig {
            channels: 1,
            capacity_frames: 64,
            startup_frames: 16,
            resume_frames: 8,
            reconnect: ReconnectPolicy {
                max_retries: 3,
                initial_delay_ms: 10,
                max_delay_ms: 25,
                backoff_factor: 2,
            },
        }
    }

    fn push_count(machine: &mut AudioStreamMachine, frames: usize) -> usize {
        machine.push_frames(&vec![0.5f32; frames])
    }

    // Capacity requests reach this constructor from public configuration
    // (`StreamConfig::capacity_frames`, `CaptureConfig::capacity_frames`), so a
    // garbage value must be bounded rather than multiplied out: release builds
    // do not check multiplication overflow, and the ring both reports and
    // indexes its capacity through the sample length, so a wrapped product
    // would hand out frames that were never allocated.
    #[test]
    fn ring_bounds_a_pathological_capacity_request() {
        for (frames, channels) in [(usize::MAX, 2u16), (usize::MAX / 4 + 1, 8), (0, 1)] {
            let ring = PcmRing::new(frames, channels);
            let channels = usize::from(channels);
            assert!(
                ring.capacity_frames() >= 1,
                "capacity bounded to >= 1 for {frames} frames"
            );
            assert!(
                ring.capacity_frames() * channels <= crate::audio::MAX_PCM_SAMPLES,
                "backing samples exceed the budget for {frames} frames"
            );
            assert_eq!(
                ring.samples.len(),
                ring.capacity_frames() * channels,
                "reported capacity must match the allocation for {frames} frames"
            );
        }

        // A realistic buffer — one second of 48 kHz stereo — is untouched.
        assert_eq!(PcmRing::new(48_000, 2).capacity_frames(), 48_000);
    }

    // PcmRing preserves order across the wrap boundary.
    #[test]
    fn ring_wraparound_preserves_order() {
        let mut ring = PcmRing::new(4, 1);
        assert_eq!(ring.push_frames(&[1.0, 2.0, 3.0]), 3);
        let mut out = [0.0f32; 2];
        assert_eq!(ring.pop_frames(&mut out), 2);
        assert!((out[0] - 1.0).abs() < f32::EPSILON);
        assert!((out[1] - 2.0).abs() < f32::EPSILON);
        // Wrap: two free slots at the front.
        assert_eq!(ring.push_frames(&[4.0, 5.0, 6.0]), 3);
        let mut rest = [0.0f32; 4];
        assert_eq!(ring.pop_frames(&mut rest), 4);
        for (actual, expected) in rest.iter().zip([3.0f32, 4.0, 5.0, 6.0].iter()) {
            assert!((actual - expected).abs() < f32::EPSILON);
        }
    }

    // The overwrite path (mix tap) keeps the newest frames.
    #[test]
    fn ring_overwrite_keeps_newest() {
        let mut ring = PcmRing::new(3, 1);
        ring.push_frames_overwrite(&[1.0, 2.0, 3.0, 4.0, 5.0]);
        let mut out = [0.0f32; 3];
        assert_eq!(ring.pop_frames(&mut out), 3);
        for (actual, expected) in out.iter().zip([3.0f32, 4.0, 5.0].iter()) {
            assert!((actual - expected).abs() < f32::EPSILON);
        }
    }

    // Non-draining peek returns the newest frames across wraparound without
    // consuming buffered data, and returns zero on an empty ring.
    #[test]
    fn ring_peek_is_non_draining_and_returns_newest_frames() {
        let mut ring = PcmRing::new(4, 2);
        let mut empty_out = [1.0f32; 4];
        assert_eq!(ring.peek_latest_frames(&mut empty_out), 0);
        assert_eq!(ring.peek_samples(&mut empty_out), 0);
        assert!(
            empty_out.iter().all(|s| s.abs() < f32::EPSILON),
            "empty peek must zero-fill output"
        );

        // Push 5 stereo frames into a 4-frame ring so head wraps around.
        ring.push_frames_overwrite(&[1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0, 5.0, -5.0]);
        assert_eq!(ring.buffered_frames(), 4);

        let mut latest_two = [0.0f32; 4];
        assert_eq!(ring.peek_latest_frames(&mut latest_two), 2);
        assert_eq!(ring.buffered_frames(), 4);
        for (actual, expected) in latest_two.iter().zip([4.0f32, -4.0, 5.0, -5.0].iter()) {
            assert!((actual - expected).abs() < f32::EPSILON);
        }

        // Second peek returns the exact same samples without draining.
        let mut second = [0.0f32; 4];
        assert_eq!(ring.peek_samples(&mut second), 4);
        assert_eq!(ring.buffered_frames(), 4);
        for (actual, expected) in second.iter().zip(latest_two.iter()) {
            assert!((actual - expected).abs() < f32::EPSILON);
        }
    }

    // Upstream: "Audio honors startup and resume thresholds and counts
    // underruns once per starvation".

    // Upstream: "Audio applies source backpressure" — a full buffer
    // accepts fewer frames than offered and never exceeds capacity.
    #[test]
    fn backpressure_bounds_accepted_frames() {
        let mut machine = AudioStreamMachine::new(config());
        let accepted = push_count(&mut machine, 100);
        assert_eq!(accepted, 64);
        assert_eq!(machine.stats().buffered_frames, 64);
        assert_eq!(push_count(&mut machine, 10), 0);

        // Mixer progress frees space and acceptance resumes.
        let mut out = [0.0f32; 16];
        assert_eq!(machine.read_frames(&mut out), 16);
        assert_eq!(push_count(&mut machine, 100), 16);
        assert!(machine.stats().buffered_frames <= machine.stats().capacity_frames);
    }

    // Upstream: "Audio applies exponential reconnect backoff and caps it
    // at maxDelayMs" — delays 10, 20, 25 for attempts 1..=3, then errored
    // with the attempt counter preserved.
    #[test]
    fn reconnect_backoff_caps_and_exhausts() {
        let mut machine = AudioStreamMachine::new(config());
        push_count(&mut machine, 16);

        let mut delays = Vec::new();
        let mut attempts = Vec::new();
        for _ in 0..3 {
            match machine.source_error() {
                ReconnectDecision::RetryAfter { attempt, delay_ms } => {
                    attempts.push(attempt);
                    delays.push(delay_ms);
                }
                ReconnectDecision::GiveUp => panic!("budget not yet exhausted"),
            }
            assert_eq!(machine.state(), StreamState::Reconnecting);
        }
        assert_eq!(attempts, vec![1, 2, 3]);
        assert_eq!(delays, vec![10, 20, 25]);

        // The fourth consecutive failure exhausts the budget.
        assert_eq!(machine.source_error(), ReconnectDecision::GiveUp);
        assert_eq!(machine.state(), StreamState::Errored);
        assert_eq!(machine.stats().reconnect_attempts, 3);
        // Terminal: further failures stay GiveUp, pushes are rejected.
        assert_eq!(machine.source_error(), ReconnectDecision::GiveUp);
        assert_eq!(push_count(&mut machine, 8), 0);
    }

    // Upstream: "Audio resets consecutive reconnect attempts after
    // decoder recovery".
    #[test]
    fn attempts_reset_after_recovery() {
        let mut machine = AudioStreamMachine::new(config());
        push_count(&mut machine, 16);
        assert_eq!(machine.state(), StreamState::Playing);

        assert!(matches!(
            machine.source_error(),
            ReconnectDecision::RetryAfter { attempt: 1, .. }
        ));
        machine.source_recovered();
        // Drain what was left, then refill past the resume threshold.
        let mut out = [0.0f32; 64];
        machine.read_frames(&mut out);
        push_count(&mut machine, 8);
        assert_eq!(machine.state(), StreamState::Playing);
        assert_eq!(machine.stats().reconnect_attempts, 0);

        // A later failure starts the ladder over at attempt 1.
        assert!(matches!(
            machine.source_error(),
            ReconnectDecision::RetryAfter {
                attempt: 1,
                delay_ms: 10
            }
        ));
    }

    // Upstream: "Audio keeps playing decoded buffered frames while
    // reconnecting an interrupted response".
    #[test]
    fn buffered_frames_play_while_reconnecting() {
        let mut machine = AudioStreamMachine::new(config());
        push_count(&mut machine, 32);
        assert_eq!(machine.state(), StreamState::Playing);
        machine.source_error();
        assert_eq!(machine.state(), StreamState::Reconnecting);

        let mut out = [0.0f32; 16];
        assert_eq!(machine.read_frames(&mut out), 16);
        assert!(out.iter().any(|s| s.abs() > 0.001));
        // Draining while reconnecting adds no underruns.
        assert_eq!(machine.read_frames(&mut out), 16);
        assert_eq!(machine.read_frames(&mut out), 0);
        assert_eq!(machine.stats().underruns, 0);
        assert_eq!(machine.state(), StreamState::Reconnecting);
    }

    // Upstream: "Audio drains clean EOF" / "ends cleanly when retryOnEnd
    // has no retry budget" — a clean end drains the buffer then ends.
    #[test]
    fn clean_end_drains_then_ends() {
        let mut machine = AudioStreamMachine::new(config());
        push_count(&mut machine, 12);
        machine.source_ended();
        // Even below the startup threshold the remnant plays out.
        let mut out = [0.0f32; 8];
        assert_eq!(machine.read_frames(&mut out), 8);
        assert_eq!(machine.state(), StreamState::Playing);
        assert_eq!(machine.read_frames(&mut out), 4);
        assert_eq!(machine.state(), StreamState::Ended);
        // No underrun is charged for a clean end.
        assert_eq!(machine.stats().underruns, 0);
        assert_eq!(push_count(&mut machine, 4), 0);
    }

    // Upstream: "Audio preserves the initial startup threshold when
    // reconnecting before playback".
    #[test]
    fn startup_threshold_preserved_before_playback() {
        let mut machine = AudioStreamMachine::new(config());
        push_count(&mut machine, 4);
        machine.source_error();
        machine.source_recovered();
        // The resume threshold (8) must NOT apply: playback never began.
        push_count(&mut machine, 6);
        assert_eq!(machine.state(), StreamState::Buffering);
        push_count(&mut machine, 6);
        assert_eq!(machine.state(), StreamState::Playing);
    }

    // Regression for the 2026-08-05 audit: a startup threshold clamped
    // against the requested `capacity_frames` instead of the ring's real,
    // budget-bounded capacity (`bound_frames`) can sit above what the ring
    // can ever hold, leaving the machine stuck `Buffering` forever. A wide
    // channel count makes the budget clamp bite well below the requested
    // capacity.
    #[test]
    fn startup_threshold_clamped_to_ring_capacity_not_stuck_buffering() {
        let channels = u16::MAX;
        let cfg = StreamConfig {
            channels,
            capacity_frames: 1_000_000, // far above the budget-clamped ring capacity
            startup_frames: 50_000,     // above the real ring capacity, below the request
            resume_frames: 8,
            reconnect: ReconnectPolicy {
                max_retries: 3,
                initial_delay_ms: 10,
                max_delay_ms: 25,
                backoff_factor: 2,
            },
        };
        let mut machine = AudioStreamMachine::new(cfg);
        let real_capacity = machine.stats().capacity_frames;
        assert!(
            real_capacity < cfg.startup_frames,
            "test setup must actually exercise the requested-vs-real capacity mismatch"
        );

        // Fill the ring completely in small chunks so the test does not
        // need a second multi-hundred-megabyte allocation on top of the
        // ring's own backing storage.
        const CHUNK_FRAMES: usize = 100;
        const MAX_FILL_CHUNKS: usize = 1_000;
        let chunk = vec![0.5f32; CHUNK_FRAMES * usize::from(channels)];
        for _ in 0..=MAX_FILL_CHUNKS {
            if machine.stats().buffered_frames >= real_capacity {
                break;
            }
            machine.push_frames(&chunk);
        }

        assert_eq!(machine.stats().buffered_frames, real_capacity);
        assert_eq!(
            machine.state(),
            StreamState::Playing,
            "the machine must leave Buffering once the ring is genuinely full"
        );
    }

    // Disposal is terminal and idempotent.
    #[test]
    fn dispose_is_terminal_and_idempotent() {
        let mut machine = AudioStreamMachine::new(config());
        push_count(&mut machine, 32);
        machine.dispose();
        assert_eq!(machine.state(), StreamState::Disposed);
        let mut out = [0.0f32; 8];
        assert_eq!(machine.read_frames(&mut out), 0);
        assert_eq!(push_count(&mut machine, 8), 0);
        assert_eq!(machine.source_error(), ReconnectDecision::GiveUp);
        machine.dispose();
        assert_eq!(machine.state(), StreamState::Disposed);
    }

    // Backoff arithmetic saturates instead of overflowing.
    #[test]
    fn backoff_delay_saturates() {
        let policy = ReconnectPolicy {
            max_retries: u32::MAX,
            initial_delay_ms: u64::MAX / 2,
            max_delay_ms: u64::MAX,
            backoff_factor: u32::MAX,
        };
        assert_eq!(policy.delay_for_attempt(80), u64::MAX);
        let zero_factor = ReconnectPolicy {
            backoff_factor: 0,
            ..ReconnectPolicy::default()
        };
        // A zero factor clamps to one: constant delay.
        assert_eq!(zero_factor.delay_for_attempt(3), 1_000);
    }
}

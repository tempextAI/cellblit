//! Bounded capture stream with single-owner active capture enforcement.
//!
//! [`AudioCaptureStream`] wraps a bounded [`CaptureBuffer`] with lifecycle
//! states, chunked reads, cancellation support, and an atomic single-owner
//! guard so two concurrent capture sessions on the same owner return an
//! explicit error instead of racing.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::audio::capture::{CaptureBuffer, CaptureConfig, CaptureStats};
use crate::audio::device::AudioStartOptions;
use crate::audio::recorder::AudioFrameSource;
use crate::audio::recorder_types::AudioRecordToFileOptions;
use crate::audio::{AudioCaptureReadResult, AudioError, MAX_PCM_SAMPLES};

/// Default chunk size in frames for [`AudioCaptureStream`].
const DEFAULT_STREAM_CHUNK_FRAMES: usize = 2048;

/// Lifecycle state of an [`AudioCaptureStream`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioCaptureStreamState {
    /// The stream is being initialized.
    Initializing,
    /// The stream is active and accepting or serving captured frames.
    Running,
    /// Stop was requested; buffered frames can still be drained.
    Stopping,
    /// The stream has stopped and all buffered frames were drained.
    Stopped,
    /// The stream encountered an error.
    Errored,
    /// The stream was disposed and its capture ownership released.
    Disposed,
}

impl AudioCaptureStreamState {
    /// Lowercase name matching upstream state strings.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Initializing => "initializing",
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Errored => "errored",
            Self::Disposed => "disposed",
        }
    }
}

impl fmt::Display for AudioCaptureStreamState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Configuration for opening an [`AudioCaptureStream`].
///
/// Mirrors upstream's `AudioCaptureStreamOptions`.
#[derive(Clone, Debug)]
pub struct AudioCaptureStreamOptions {
    /// Interleaved channel count. Default `1`.
    pub channels: u16,
    /// Ring capacity in frames. `None` defaults to one second (`sample_rate` frames).
    pub capacity_frames: Option<usize>,
    /// Maximum frames returned per chunk read. Default `2048`.
    pub chunk_frames: usize,
    /// Optional device start options forwarded when opening hardware capture.
    pub start_options: Option<AudioStartOptions>,
    /// Optional cancellation flag; setting it to `true` stops the stream.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for AudioCaptureStreamOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioCaptureStreamOptions {
    /// Options with every default value.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            channels: 1,
            capacity_frames: None,
            chunk_frames: DEFAULT_STREAM_CHUNK_FRAMES,
            start_options: None,
            cancel: None,
        }
    }

    /// Set the interleaved channel count.
    #[must_use]
    pub const fn with_channels(mut self, channels: u16) -> Self {
        self.channels = channels;
        self
    }

    /// Set the bounded ring capacity in frames.
    #[must_use]
    pub const fn with_capacity_frames(mut self, capacity_frames: usize) -> Self {
        self.capacity_frames = Some(capacity_frames);
        self
    }

    /// Set the chunk size in frames for [`AudioCaptureStream::read_chunk`].
    #[must_use]
    pub const fn with_chunk_frames(mut self, chunk_frames: usize) -> Self {
        self.chunk_frames = chunk_frames;
        self
    }

    /// Set device start options.
    #[must_use]
    pub const fn with_start_options(mut self, start_options: AudioStartOptions) -> Self {
        self.start_options = Some(start_options);
        self
    }

    /// Set a cancellation flag.
    #[must_use]
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

impl From<&AudioRecordToFileOptions> for AudioCaptureStreamOptions {
    fn from(options: &AudioRecordToFileOptions) -> Self {
        Self {
            channels: options.channels,
            capacity_frames: options.capacity_frames,
            chunk_frames: options.chunk_frames,
            start_options: options.start_options,
            cancel: options.cancel.clone(),
        }
    }
}

/// Snapshot of an [`AudioCaptureStream`]'s counters and lifecycle state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioCaptureStreamStats {
    /// Stream sample rate in frames per second.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// Bounded ring capacity in frames.
    pub capacity_frames: usize,
    /// Frames currently buffered and awaiting reads.
    pub buffered_frames: usize,
    /// Buffered audio duration in milliseconds; `0.0` when `sample_rate` is `0`.
    pub buffered_duration_ms: f64,
    /// Total frames accepted into the ring.
    pub frames_received: u64,
    /// Total frames handed to readers.
    pub frames_read: u64,
    /// Total frames dropped because the ring was full.
    pub frames_dropped: u64,
    /// Current lifecycle state of the stream.
    pub state: AudioCaptureStreamState,
}

/// Bounded PCM capture stream with single-owner active capture enforcement.
///
/// Only one active stream can hold a given owner guard at a time. Trying to
/// open a second concurrent stream against the same guard returns an explicit
/// [`AudioError::Backend`] error. Stopping and draining, disposing, or
/// dropping the stream releases the guard automatically.
#[derive(Debug)]
pub struct AudioCaptureStream {
    buffer: CaptureBuffer,
    sample_rate: u32,
    channels: u16,
    capacity_frames: usize,
    chunk_frames: usize,
    start_options: Option<AudioStartOptions>,
    cancel: Option<Arc<AtomicBool>>,
    active_guard: Arc<AtomicBool>,
    owns_guard: bool,
    state: AudioCaptureStreamState,
}

impl AudioCaptureStream {
    /// Open a standalone capture stream with its own single-owner guard.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Backend`] when `sample_rate` is zero, `channels`
    /// is zero, `capacity_frames` or `chunk_frames` is zero or exceeds the
    /// sample budget, `chunk_frames` exceeds `capacity_frames`, or the
    /// cancellation flag is already set.
    pub fn new(sample_rate: u32, options: AudioCaptureStreamOptions) -> Result<Self, AudioError> {
        Self::open(sample_rate, options, Arc::new(AtomicBool::new(false)))
    }

    /// Open a capture stream protected by a shared single-owner `active_guard`.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Backend`] when another capture already holds
    /// `active_guard`, when any option is out of bounds, or when the
    /// cancellation flag is already set.
    pub fn open(
        sample_rate: u32,
        options: AudioCaptureStreamOptions,
        active_guard: Arc<AtomicBool>,
    ) -> Result<Self, AudioError> {
        if sample_rate == 0 {
            return Err(AudioError::Backend(
                "sample_rate must be a positive integer".to_string(),
            ));
        }
        if options.channels == 0 {
            return Err(AudioError::Backend(
                "channels must be a positive integer".to_string(),
            ));
        }
        let default_capacity = usize::try_from(sample_rate).unwrap_or(usize::MAX);
        let capacity_frames = options.capacity_frames.unwrap_or(default_capacity);
        let max_frames = MAX_PCM_SAMPLES / usize::from(options.channels);
        if capacity_frames == 0 || capacity_frames > max_frames {
            return Err(AudioError::Backend(
                "capacity_frames must be positive and within the sample budget".to_string(),
            ));
        }
        if options.chunk_frames == 0 || options.chunk_frames > capacity_frames {
            return Err(AudioError::Backend(
                "chunk_frames must be positive and not exceed capacity_frames".to_string(),
            ));
        }
        if options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(AudioError::Backend(
                "Audio capture stream was cancelled".to_string(),
            ));
        }
        if active_guard
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(AudioError::Backend(
                "Audio capture is already active: single-owner capture guard is held".to_string(),
            ));
        }

        let buffer = CaptureBuffer::new(CaptureConfig {
            channels: options.channels,
            sample_rate,
            capacity_frames,
        });

        Ok(Self {
            buffer,
            sample_rate,
            channels: options.channels,
            capacity_frames,
            chunk_frames: options.chunk_frames,
            start_options: options.start_options,
            cancel: options.cancel,
            active_guard,
            owns_guard: true,
            state: AudioCaptureStreamState::Running,
        })
    }

    /// Current stream lifecycle state.
    #[must_use]
    pub const fn state(&self) -> AudioCaptureStreamState {
        self.state
    }

    /// Stream sample rate in frames per second.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Interleaved channel count.
    #[must_use]
    pub const fn channels(&self) -> u16 {
        self.channels
    }

    /// Bounded ring capacity in frames.
    #[must_use]
    pub const fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    /// Configured chunk size in frames.
    #[must_use]
    pub const fn chunk_frames(&self) -> usize {
        self.chunk_frames
    }

    /// Device start options configured for this stream, if any.
    #[must_use]
    pub const fn start_options(&self) -> Option<AudioStartOptions> {
        self.start_options
    }

    /// Whether the stream's cancellation flag has been raised.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    /// Offer interleaved PCM frames into the bounded ring.
    ///
    /// Returns the number of frames accepted. Returns `0` once stopped,
    /// errored, disposed, or cancelled.
    pub fn push_frames(&mut self, interleaved: &[f32]) -> usize {
        if self.state != AudioCaptureStreamState::Running {
            return 0;
        }
        if self.is_cancelled() {
            self.fail_cancelled();
            return 0;
        }
        self.buffer.push_frames(interleaved)
    }

    /// Read up to `chunk_frames` frames from the stream.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Backend`] when the stream is disposed, errored,
    /// or cancelled.
    pub fn read_chunk(&mut self) -> Result<AudioCaptureReadResult, AudioError> {
        self.read_frames(self.chunk_frames)
    }

    /// Read up to `frame_count` frames from the stream.
    ///
    /// Buffered frames stay readable while [`AudioCaptureStreamState::Stopping`].
    /// Once the ring empties in the stopping state, the stream transitions to
    /// [`AudioCaptureStreamState::Stopped`] and releases its single-owner guard.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Backend`] when `frame_count` is zero or exceeds
    /// the ring capacity, or when the stream is disposed, errored, or
    /// cancelled.
    pub fn read_frames(
        &mut self,
        frame_count: usize,
    ) -> Result<AudioCaptureReadResult, AudioError> {
        if frame_count == 0 || frame_count > self.capacity_frames {
            return Err(AudioError::Backend(
                "frame_count must be positive and not exceed capacity_frames".to_string(),
            ));
        }
        if self.is_cancelled() {
            self.fail_cancelled();
            return Err(AudioError::Backend(
                "Audio capture stream was cancelled".to_string(),
            ));
        }
        if matches!(
            self.state,
            AudioCaptureStreamState::Disposed | AudioCaptureStreamState::Errored
        ) {
            return Err(AudioError::Backend(format!(
                "Audio capture stream is not readable in state {}",
                self.state
            )));
        }

        let (frames, frames_read) = self.buffer.read_frames(frame_count);
        if self.state == AudioCaptureStreamState::Stopping && self.buffer.buffered_frames() == 0 {
            self.state = AudioCaptureStreamState::Stopped;
            self.release_guard();
        }
        Ok(AudioCaptureReadResult {
            frames,
            frames_read,
        })
    }

    /// Request the end of capture. Buffered frames remain readable until
    /// drained. If no frames are buffered, the stream transitions directly to
    /// [`AudioCaptureStreamState::Stopped`] and releases its guard.
    pub fn stop(&mut self) {
        if self.state != AudioCaptureStreamState::Running {
            return;
        }
        self.buffer.stop();
        if self.buffer.buffered_frames() == 0 {
            self.state = AudioCaptureStreamState::Stopped;
            self.release_guard();
        } else {
            self.state = AudioCaptureStreamState::Stopping;
        }
    }

    /// Dispose the stream, discard ownership, and release the single-owner
    /// capture guard. Idempotent.
    pub fn dispose(&mut self) {
        self.buffer.stop();
        self.release_guard();
        if self.state != AudioCaptureStreamState::Disposed {
            self.state = AudioCaptureStreamState::Disposed;
        }
    }

    /// Snapshot of the stream's counters and state.
    #[must_use]
    pub fn stats(&self) -> AudioCaptureStreamStats {
        let capture = self.buffer.stats();
        let buffered_frames = self.buffer.buffered_frames();
        AudioCaptureStreamStats {
            sample_rate: self.sample_rate,
            channels: self.channels,
            capacity_frames: self.capacity_frames,
            buffered_frames,
            buffered_duration_ms: duration_ms(buffered_frames as u64, self.sample_rate),
            frames_received: capture.frames_captured,
            frames_read: capture.frames_read,
            frames_dropped: capture.frames_dropped,
            state: self.state,
        }
    }

    fn fail_cancelled(&mut self) {
        self.buffer.stop();
        self.release_guard();
        if !matches!(
            self.state,
            AudioCaptureStreamState::Stopped | AudioCaptureStreamState::Disposed
        ) {
            self.state = AudioCaptureStreamState::Errored;
        }
    }

    fn release_guard(&mut self) {
        if self.owns_guard {
            self.owns_guard = false;
            self.active_guard.store(false, Ordering::Release);
        }
    }
}

impl AudioFrameSource for AudioCaptureStream {
    fn read_frames(&mut self, max_frames: usize) -> Vec<f32> {
        if self.is_cancelled() {
            self.fail_cancelled();
            return Vec::new();
        }
        if matches!(
            self.state,
            AudioCaptureStreamState::Disposed | AudioCaptureStreamState::Errored
        ) {
            return Vec::new();
        }
        let samples = AudioFrameSource::read_frames(&mut self.buffer, max_frames);
        if self.state == AudioCaptureStreamState::Stopping && self.buffer.buffered_frames() == 0 {
            self.state = AudioCaptureStreamState::Stopped;
            self.release_guard();
        }
        samples
    }

    fn stats(&self) -> CaptureStats {
        self.buffer.stats()
    }

    fn buffered_frames(&self) -> usize {
        self.buffer.buffered_frames()
    }

    fn stop(&mut self) {
        Self::stop(self);
    }

    fn is_stopped(&self) -> bool {
        self.buffer.is_stopped()
    }
}

impl Drop for AudioCaptureStream {
    fn drop(&mut self) {
        self.release_guard();
    }
}

const fn duration_ms(frames: u64, sample_rate: u32) -> f64 {
    if sample_rate == 0 {
        0.0
    } else {
        frames as f64 * 1000.0 / sample_rate as f64
    }
}

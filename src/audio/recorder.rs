//! An audio recorder that writes captured frames to a 16-bit PCM WAV file.
//!
//! Upstream parity: `AudioRecorder` at `audio.ts:2249-2700` and the checks
//! of `Audio.recordToFile` at `audio.ts:3310-3319` (`@opentui/core` 0.5.14).
//! The recorder opens a temporary file beside the destination, writes a
//! blank 44-byte header, and then writes each chunk of frames from its
//! source as 16-bit little-endian samples. After [`AudioRecorder::stop`] and
//! a drained source, it writes the final header, syncs and closes the file,
//! and renames it to the destination. A failure or a dispose deletes the
//! temporary file, so the destination appears only when it is complete.
//!
//! Written differences:
//!
//! - Upstream's recorder reads its capture on a 5 ms timer and emits events
//!   on the next tick. Here the caller drives [`AudioRecorder::poll`], and
//!   the terminal event is its return value. This follows the
//!   asynchronous-boundary audio recording contract
//!   section 5.1.
//! - The recorder takes its frames from an [`AudioFrameSource`] that the
//!   caller owns and passes to each call, not from a capture device that it
//!   opens. `Audio.recordToFile`, `startOptions`, `signal`, the capture
//!   stream class and single-owner capture wait for the second batch.
//! - The temporary name is hex made from the process id, a counter and the
//!   clock; upstream uses random bytes. The name length follows upstream's
//!   rule, counted in UTF-16 code units of the destination name, as
//!   JavaScript's `length` counts them.
//! - Counters are `u64`; upstream's are `bigint`. `status` is always `None`,
//!   because no native call is made.
//! - [`AudioRecorder::create`] checks the channel count and the byte rate
//!   before the frame counts. Upstream resolves the frame counts first, so
//!   an input with more than one fault can report a different message.
//! - [`AudioRecorder::stats`] cannot fail the recording, because it does not
//!   change the recorder. Upstream's `getStats` starts a failure when it
//!   sees dropped frames; here the next [`AudioRecorder::poll`] fails.
//! - Chunks are written in order from the current file position, and the
//!   final header is written after a seek to byte 0. Upstream writes at
//!   explicit positions. The bytes on disk are the same.
//! - A temporary file that is already gone counts as deleted. Upstream
//!   reports a failed unlink of a missing file.
//! - The implementation of [`AudioFrameSource`] for [`CaptureBuffer`]
//!   returns only the frames read. [`CaptureBuffer::read_frames`] returns a
//!   buffer padded with zeros to the requested length, and the recorder
//!   would write that padding as silence.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::audio::capture::{CaptureBuffer, CaptureStats};
use crate::audio::recorder_types::{
    AudioRecordToFileOptions, AudioRecorderAction, AudioRecorderError, AudioRecorderEvent,
    AudioRecorderState, AudioRecorderStats,
};
use crate::audio::wav::encode_pcm16_wav;

/// Bytes in the canonical WAV header. Upstream: `WAV_HEADER_BYTES`
/// (`audio.ts:408`).
const WAV_HEADER_BYTES: usize = 44;

/// The most sample bytes a classic RIFF file can hold. Upstream:
/// `MAX_WAV_DATA_BYTES` (`audio.ts:409`).
const MAX_WAV_DATA_BYTES: u64 = u32::MAX as u64 - 36;

/// The longest temporary file name. Upstream: `openTemporaryFile`
/// (`audio.ts:2680`).
const MAX_TEMP_NAME_LENGTH: usize = 24;

/// Upstream's names for a one-character temporary file, tried in order; their
/// count is also the number of attempts for any name length
/// (`audio.ts:2681-2682`).
const SINGLE_CHARACTER_NAMES: &[u8; 64] =
    b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_-";

/// Attempts to delete the temporary file. Upstream: `cleanupOwnedResources`
/// (`audio.ts:2615`).
const CLEANUP_ATTEMPTS: usize = 3;

/// The wait between two delete attempts. Upstream: `STREAM_POLL_INTERVAL_MS`
/// (`audio.ts:403`).
const CLEANUP_RETRY_DELAY: Duration = Duration::from_millis(5);

/// Counts temporary names made by this process, so two names made in the
/// same clock tick still differ.
static TEMP_NAME_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Where an [`AudioRecorder`] takes its frames from.
///
/// The caller owns the source and passes it to each recorder call that needs
/// it. [`CaptureBuffer`] implements this trait.
pub trait AudioFrameSource {
    /// Up to `max_frames` frames, interleaved; empty when none are buffered.
    fn read_frames(&mut self, max_frames: usize) -> Vec<f32>;

    /// The source's counters.
    fn stats(&self) -> CaptureStats;

    /// Frames the source holds now.
    fn buffered_frames(&self) -> usize;

    /// Stop accepting new frames. Frames already held stay readable.
    fn stop(&mut self);

    /// Whether the source has stopped.
    fn is_stopped(&self) -> bool;
}

impl AudioFrameSource for CaptureBuffer {
    fn read_frames(&mut self, max_frames: usize) -> Vec<f32> {
        // The inherent method pads its buffer with zeros to `max_frames`.
        let (mut samples, frames_read) = CaptureBuffer::read_frames(self, max_frames);
        let channels = usize::from(self.channels().max(1));
        samples.truncate(frames_read.saturating_mul(channels));
        samples
    }

    fn stats(&self) -> CaptureStats {
        CaptureBuffer::stats(self)
    }

    fn buffered_frames(&self) -> usize {
        CaptureBuffer::buffered_frames(self)
    }

    fn stop(&mut self) {
        CaptureBuffer::stop(self);
    }

    fn is_stopped(&self) -> bool {
        CaptureBuffer::is_stopped(self)
    }
}

/// Records frames from an [`AudioFrameSource`] to a 16-bit PCM WAV file.
///
/// Upstream parity: `AudioRecorder` (`audio.ts:2249`). Each
/// [`Self::poll`] writes at most one chunk, so only one chunk is held in
/// memory at a time. A recorder dropped before it reaches
/// [`AudioRecorderState::Stopped`] deletes its temporary file.
#[derive(Debug)]
pub struct AudioRecorder {
    file_path: PathBuf,
    temp_path: Option<PathBuf>,
    file: Option<File>,
    sample_rate: u32,
    channels: u16,
    capacity_frames: usize,
    chunk_frames: usize,
    cancel: Option<Arc<AtomicBool>>,
    state: AudioRecorderState,
    frames_written: u64,
    data_bytes_written: u64,
}

impl AudioRecorder {
    /// Check the options, open a temporary file beside `path`, and start
    /// recording.
    ///
    /// Upstream parity: the checks of `recordToFile` (`audio.ts:3310-3319`)
    /// and `resolveAudioCaptureStreamOptions` (`audio.ts:526-545`), then
    /// `open` (`audio.ts:2312-2316`). The returned recorder is
    /// [`AudioRecorderState::Recording`].
    ///
    /// # Errors
    ///
    /// Returns an error with action [`AudioRecorderAction::Open`] for an
    /// empty path or a path with a NUL byte, a channel count other than 1 or
    /// 2, a byte rate above `u32::MAX`, a frame count of 0 or above
    /// `u32::MAX`, `chunk_frames` above `capacity_frames`, a cancellation
    /// flag that is already set, or a temporary file that cannot be opened.
    /// A failed write of the blank header returns an error with action
    /// [`AudioRecorderAction::Write`], as upstream's does. No file remains
    /// after an error.
    pub fn create(
        path: impl Into<PathBuf>,
        sample_rate: u32,
        options: AudioRecordToFileOptions,
    ) -> Result<Self, AudioRecorderError> {
        let file_path = path.into();
        check_path(&file_path)?;
        let (capacity_frames, chunk_frames) = check_options(sample_rate, &options)?;
        if options
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(open_error("Audio recording was cancelled"));
        }
        let (file, temp_path) = open_temporary_file(&file_path)?;
        let mut recorder = Self {
            file_path,
            temp_path: Some(temp_path),
            file: Some(file),
            sample_rate,
            channels: options.channels,
            capacity_frames,
            chunk_frames,
            cancel: options.cancel,
            state: AudioRecorderState::Initializing,
            frames_written: 0,
            data_bytes_written: 0,
        };
        if let Err(error) = recorder.write_chunk(&[0u8; WAV_HEADER_BYTES]) {
            recorder.state = AudioRecorderState::Errored;
            return Err(recorder.release_resources().err().unwrap_or(error));
        }
        recorder.state = AudioRecorderState::Recording;
        Ok(recorder)
    }

    /// Whether the recorder's cancellation flag has been set.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    /// The destination path.
    #[must_use]
    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// The file format: always `"wav"`, as upstream's `format` is.
    #[must_use]
    #[allow(clippy::unused_self)] // upstream's readonly `format` property
    pub const fn format(&self) -> &'static str {
        "wav"
    }

    /// Sample rate in frames per second.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Interleaved channel count.
    #[must_use]
    pub const fn channels(&self) -> u16 {
        self.channels
    }

    /// The recorder's state.
    #[must_use]
    pub const fn state(&self) -> AudioRecorderState {
        self.state
    }

    /// A snapshot of the recorder and of `source`.
    ///
    /// Upstream parity: `getStats` (`audio.ts:2371-2392`). The capture
    /// fields come from `source`, with `frames_received` equal to its
    /// `frames_captured`; `capacity_frames` comes from the options.
    #[must_use]
    pub fn stats(&self, source: &impl AudioFrameSource) -> AudioRecorderStats {
        let capture = source.stats();
        let buffered_frames = source.buffered_frames();
        AudioRecorderStats {
            sample_rate: self.sample_rate,
            channels: self.channels,
            capacity_frames: self.capacity_frames,
            buffered_frames,
            buffered_duration_ms: duration_ms(buffered_frames as u64, self.sample_rate),
            frames_received: capture.frames_captured,
            frames_read: capture.frames_read,
            frames_dropped: capture.frames_dropped,
            state: self.state,
            frames_written: self.frames_written,
            data_bytes_written: self.data_bytes_written,
            duration_ms: duration_ms(self.frames_written, self.sample_rate),
        }
    }

    /// Move the recording one step: write one chunk from `source`, or finish
    /// when `source` is stopped and empty.
    ///
    /// Upstream parity: `consume`, `writeSamples` and `complete`
    /// (`audio.ts:2414-2561`). Returns [`AudioRecorderEvent::Stopped`] or
    /// [`AudioRecorderEvent::Error`] the one time the recorder reaches
    /// [`AudioRecorderState::Stopped`] or [`AudioRecorderState::Errored`],
    /// and `None` otherwise. Does nothing after a terminal state.
    ///
    /// A dropped frame in `source` fails with action
    /// [`AudioRecorderAction::Stats`]; a partial frame with
    /// [`AudioRecorderAction::Read`]; more data than a classic RIFF file
    /// holds with [`AudioRecorderAction::Write`]; a source that stops without
    /// [`Self::stop`] with [`AudioRecorderAction::Stop`].
    pub fn poll(&mut self, source: &mut impl AudioFrameSource) -> Option<AudioRecorderEvent> {
        if !matches!(
            self.state,
            AudioRecorderState::Recording | AudioRecorderState::Stopping
        ) {
            return None;
        }
        if self.is_cancelled() {
            source.stop();
            return Some(self.fail(AudioRecorderError::new(
                AudioRecorderAction::Stop,
                "Audio recording was cancelled",
            )));
        }
        if source.stats().frames_dropped > 0 {
            return Some(self.fail(AudioRecorderError::new(
                AudioRecorderAction::Stats,
                "Audio recorder capture dropped frames",
            )));
        }
        let samples = source.read_frames(self.chunk_frames);
        if !samples.is_empty() {
            let written = self.write_samples(&samples);
            return written.err().map(|error| self.fail(error));
        }
        if !source.is_stopped() {
            return None;
        }
        if self.state == AudioRecorderState::Stopping {
            return Some(self.complete());
        }
        Some(self.fail(AudioRecorderError::new(
            AudioRecorderAction::Stop,
            "Audio capture stopped unexpectedly",
        )))
    }

    /// Request the end of the recording and stop `source`.
    ///
    /// Upstream parity: `stop` (`audio.ts:2394-2403`). Acts once, and only
    /// while [`AudioRecorderState::Recording`]: the state becomes
    /// [`AudioRecorderState::Stopping`]. Frames `source` already holds still
    /// reach the file on later polls.
    pub fn stop(&mut self, source: &mut impl AudioFrameSource) {
        if self.state != AudioRecorderState::Recording {
            return;
        }
        self.state = AudioRecorderState::Stopping;
        source.stop();
    }

    /// Abandon the recording: close and delete the temporary file.
    ///
    /// Upstream parity: `dispose` (`audio.ts:2405-2412`). Returns
    /// [`AudioRecorderEvent::Disposed`] the one time it disposes. After
    /// [`AudioRecorderState::Stopped`], [`AudioRecorderState::Errored`] or
    /// [`AudioRecorderState::Disposed`] it returns `None`, and it only
    /// retries the delete of a temporary file that an earlier cleanup could
    /// not delete. When the delete fails three times, the state is
    /// [`AudioRecorderState::Errored`] and the event is an error with action
    /// [`AudioRecorderAction::Destroy`], as upstream's is. The caller owns the
    /// source.
    pub fn dispose(&mut self) -> Option<AudioRecorderEvent> {
        if matches!(
            self.state,
            AudioRecorderState::Stopped
                | AudioRecorderState::Errored
                | AudioRecorderState::Disposed
        ) {
            // Upstream's `retryRetainedCleanup` (`audio.ts:2653`): a second
            // chance for a file an earlier cleanup kept, with no event. A
            // failure is logged; the path stays recorded for the next call.
            if let Err(error) = self.release_resources() {
                tracing::warn!(%error, "audio recorder cleanup retry failed");
            }
            return None;
        }
        self.state = AudioRecorderState::Disposed;
        Some(self.release_resources().map_or_else(
            |error| {
                self.state = AudioRecorderState::Errored;
                AudioRecorderEvent::Error(error)
            },
            |()| AudioRecorderEvent::Disposed,
        ))
    }

    /// Convert one chunk to 16-bit samples and append it to the file.
    ///
    /// Upstream parity: `writeSamples` (`audio.ts:2457-2474`).
    fn write_samples(&mut self, samples: &[f32]) -> Result<(), AudioRecorderError> {
        let channels = usize::from(self.channels.max(1));
        if !samples.len().is_multiple_of(channels) {
            return Err(AudioRecorderError::new(
                AudioRecorderAction::Read,
                "Audio recorder received a partial frame",
            ));
        }
        let mut bytes = Vec::with_capacity(samples.len().saturating_mul(2));
        for &sample in samples {
            bytes.extend_from_slice(&pcm16_sample(sample).to_le_bytes());
        }
        let next_data_bytes = self.data_bytes_written.saturating_add(bytes.len() as u64);
        if next_data_bytes > MAX_WAV_DATA_BYTES {
            return Err(AudioRecorderError::new(
                AudioRecorderAction::Write,
                "Audio recorder exceeded the classic RIFF size limit",
            ));
        }
        self.write_chunk(&bytes)?;
        self.data_bytes_written = next_data_bytes;
        self.frames_written = self
            .frames_written
            .saturating_add((samples.len() / channels) as u64);
        Ok(())
    }

    /// Append `bytes` at the current file position.
    ///
    /// Upstream parity: `writeFully` with action `write`
    /// (`audio.ts:2700-2714`).
    fn write_chunk(&mut self, bytes: &[u8]) -> Result<(), AudioRecorderError> {
        let written = self.file.as_mut().map_or_else(
            || Err(io::ErrorKind::NotFound.into()),
            |file| file.write_all(bytes),
        );
        written.map_err(|error| {
            AudioRecorderError::caused_by(
                AudioRecorderAction::Write,
                "Audio recorder write write failed",
                error,
            )
        })
    }

    /// Write the final header, sync, close, and publish the file.
    ///
    /// Upstream parity: `complete` and `publish` (`audio.ts:2509-2561`).
    fn complete(&mut self) -> AudioRecorderEvent {
        if let Err(error) = self.finalize() {
            return self.fail(error);
        }
        let renamed = self.temp_path.as_ref().map_or_else(
            || Err(io::ErrorKind::NotFound.into()),
            |temp| fs::rename(temp, &self.file_path),
        );
        match renamed {
            Ok(()) => {
                self.temp_path = None;
                self.state = AudioRecorderState::Stopped;
                AudioRecorderEvent::Stopped
            }
            Err(error) => self.fail(AudioRecorderError::caused_by(
                AudioRecorderAction::Publish,
                "Audio recorder publish failed",
                error,
            )),
        }
    }

    /// Write the final header at byte 0, sync, and close the file.
    fn finalize(&mut self) -> Result<(), AudioRecorderError> {
        let failed = || {
            AudioRecorderError::new(
                AudioRecorderAction::Finalize,
                "Audio recorder finalize failed",
            )
        };
        let header = final_header(self.data_bytes_written, self.channels, self.sample_rate)
            .ok_or_else(failed)?;
        // Taking the file closes it when this function returns, whatever the
        // outcome; a failure then deletes the temporary file.
        let mut file = self.file.take().ok_or_else(failed)?;
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(&header))
            .map_err(|error| finalize_error("Audio recorder finalize write failed", error))?;
        file.sync_all()
            .map_err(|error| finalize_error("Audio recorder finalize failed", error))?;
        drop(file);
        Ok(())
    }

    /// Enter [`AudioRecorderState::Errored`], delete the temporary file, and
    /// report the error.
    ///
    /// Upstream parity: `fail` and `finishCleanup` (`audio.ts:2563-2608`).
    /// When the delete fails, the event carries the cleanup error instead,
    /// as upstream's `cleanupError ?? error` does.
    fn fail(&mut self, error: AudioRecorderError) -> AudioRecorderEvent {
        self.state = AudioRecorderState::Errored;
        AudioRecorderEvent::Error(self.release_resources().err().unwrap_or(error))
    }

    /// Close the file and delete the temporary file, with up to three
    /// attempts.
    ///
    /// Upstream parity: `cleanupOwnedResources` (`audio.ts:2610-2651`).
    fn release_resources(&mut self) -> Result<(), AudioRecorderError> {
        drop(self.file.take());
        let Some(temp_path) = self.temp_path.take() else {
            return Ok(());
        };
        let mut last_error = None;
        for attempt in 0..CLEANUP_ATTEMPTS {
            match fs::remove_file(&temp_path) {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => {
                    let transient = matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::PermissionDenied
                    );
                    last_error = Some(error);
                    if !transient {
                        break;
                    }
                }
            }
            if attempt + 1 < CLEANUP_ATTEMPTS {
                std::thread::sleep(CLEANUP_RETRY_DELAY);
            }
        }
        self.temp_path = Some(temp_path);
        let message = "Audio recorder temp file cleanup failed";
        Err(last_error.map_or_else(
            || AudioRecorderError::new(AudioRecorderAction::Destroy, message),
            |error| AudioRecorderError::caused_by(AudioRecorderAction::Destroy, message, error),
        ))
    }
}

impl Drop for AudioRecorder {
    /// A recorder dropped before [`AudioRecorderState::Stopped`] deletes its
    /// temporary file. After publication there is no temporary file.
    fn drop(&mut self) {
        // Drop cannot return an error, so a file that resists three deletes
        // stays on disk and the failure is logged.
        if let Err(error) = self.release_resources() {
            tracing::warn!(%error, "audio recorder cleanup on drop failed");
        }
    }
}

/// Check the destination path as `recordToFile` does (`audio.ts:3311-3312`).
fn check_path(file_path: &Path) -> Result<(), AudioRecorderError> {
    let bytes = file_path.as_os_str().as_encoded_bytes();
    if bytes.is_empty() {
        return Err(open_error("filePath must be a nonempty string"));
    }
    if bytes.contains(&0) {
        return Err(open_error("filePath must not contain NUL bytes"));
    }
    Ok(())
}

/// Check the options and return the capacity and chunk in frames.
///
/// Upstream parity: `recordToFile` (`audio.ts:3313-3319`) and
/// `resolveAudioCaptureStreamOptions` with `resolvePositiveU32`
/// (`audio.ts:517-545`), in the order the module documentation states.
fn check_options(
    sample_rate: u32,
    options: &AudioRecordToFileOptions,
) -> Result<(usize, usize), AudioRecorderError> {
    let channels = options.channels;
    if channels != 1 && channels != 2 {
        return Err(open_error("WAV recording supports only 1 or 2 channels"));
    }
    if u64::from(sample_rate) * u64::from(channels) * 2 > u64::from(u32::MAX) {
        return Err(open_error("WAV byte rate exceeds the supported limit"));
    }
    let capacity_frames = options.capacity_frames.unwrap_or(sample_rate as usize);
    check_frame_count(capacity_frames, "capacityFrames")?;
    let chunk_frames = options.chunk_frames;
    check_frame_count(chunk_frames, "chunkFrames")?;
    if chunk_frames > capacity_frames {
        return Err(open_error("chunkFrames must not exceed capacityFrames"));
    }
    if chunk_frames as u64 > u64::from(u32::MAX) / u64::from(channels) {
        return Err(open_error(
            "chunkFrames * channels exceeds the supported limit",
        ));
    }
    Ok((capacity_frames, chunk_frames))
}

/// Upstream's `resolvePositiveU32` for a frame count (`audio.ts:517-524`).
fn check_frame_count(value: usize, name: &str) -> Result<(), AudioRecorderError> {
    if value == 0 {
        return Err(open_error(&format!(
            "{name} must be a finite positive integer"
        )));
    }
    if value as u64 > u64::from(u32::MAX) {
        return Err(open_error(&format!("{name} exceeds the supported limit")));
    }
    Ok(())
}

/// An error with action [`AudioRecorderAction::Finalize`], caused by `error`.
fn finalize_error(message: &str, error: io::Error) -> AudioRecorderError {
    AudioRecorderError::caused_by(AudioRecorderAction::Finalize, message, error)
}

/// An error with action [`AudioRecorderAction::Open`].
fn open_error(message: &str) -> AudioRecorderError {
    AudioRecorderError::new(AudioRecorderAction::Open, message)
}

/// Open a new temporary file in the destination's folder.
///
/// Upstream parity: `openTemporaryFile` (`audio.ts:2677-2698`): a name of
/// `min(24, max(1, destination name length))` characters, never the
/// destination's own name, opened only when it does not exist yet, with 64
/// attempts at most.
fn open_temporary_file(file_path: &Path) -> Result<(File, PathBuf), AudioRecorderError> {
    let directory = file_path.parent().unwrap_or(file_path);
    let destination_name = file_path.file_name().unwrap_or_default();
    let name_length = destination_name
        .to_string_lossy()
        .encode_utf16()
        .count()
        .clamp(1, MAX_TEMP_NAME_LENGTH);
    for &single in SINGLE_CHARACTER_NAMES {
        let temp_name = if name_length == 1 {
            char::from(single).to_string()
        } else {
            hex_name(name_length)
        };
        if OsStr::new(&temp_name) == destination_name {
            continue;
        }
        let temp_path = directory.join(&temp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => return Ok((file, temp_path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(AudioRecorderError::caused_by(
                    AudioRecorderAction::Open,
                    "Audio recorder temp file open failed",
                    error,
                ));
            }
        }
    }
    Err(open_error(
        "Audio recorder could not allocate a temporary file",
    ))
}

/// A hex name of `length` characters, at most 32, from the process id, a
/// counter and the clock.
fn hex_name(length: usize) -> String {
    let counter = TEMP_NAME_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let process = std::process::id();
    let part = |index: u8| {
        let mut hasher = DefaultHasher::new();
        (process, counter, nanos, index).hash(&mut hasher);
        hasher.finish()
    };
    let mut name = format!("{:016x}{:016x}", part(0), part(1));
    name.truncate(length);
    name
}

/// The final 44-byte header for `data_bytes` of samples, or `None` when the
/// size does not fit a classic RIFF file.
///
/// Upstream parity: `createWavHeader` (`audio.ts:2230-2247`).
fn final_header(data_bytes: u64, channels: u16, sample_rate: u32) -> Option<Vec<u8>> {
    let data = u32::try_from(data_bytes).ok()?;
    let riff = data.checked_add(36)?;
    let mut header = encode_pcm16_wav(&[], channels, sample_rate);
    header.get_mut(4..8)?.copy_from_slice(&riff.to_le_bytes());
    header.get_mut(40..44)?.copy_from_slice(&data.to_le_bytes());
    (header.len() == WAV_HEADER_BYTES).then_some(header)
}

/// One sample as upstream stores it: clamped to -1..1, multiplied by 32767,
/// and rounded as JavaScript's `Math.round` rounds. NaN gives 0, as
/// upstream's `setInt16` stores NaN.
fn pcm16_sample(sample: f32) -> i16 {
    let value = f64::from(sample);
    if value.is_nan() {
        return 0;
    }
    js_round(value.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// JavaScript `Math.round`: the nearest integer, with ties toward positive
/// infinity.
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// `frames` in milliseconds at `sample_rate`; 0 when the rate is 0.
const fn duration_ms(frames: u64, sample_rate: u32) -> f64 {
    if sample_rate == 0 {
        0.0
    } else {
        frames as f64 * 1000.0 / sample_rate as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::capture::CaptureConfig;
    use crate::audio::capture_stream::{
        AudioCaptureStream, AudioCaptureStreamOptions, AudioCaptureStreamState,
    };
    use crate::audio::device::AudioStartOptions;
    use crate::audio::wav::decode_wav;

    type RecorderTestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn options_carry_start_options_and_pre_cancel_rejects_before_creating_file()
    -> RecorderTestResult {
        let dir = tempfile::TempDir::new()?;
        let path = dir.path().join("aborted.wav");
        let cancel = Arc::new(AtomicBool::new(true));
        let start_options = AudioStartOptions::new().with_period_size_in_frames(512);
        let options = AudioRecordToFileOptions {
            channels: 2,
            capacity_frames: Some(4_096),
            chunk_frames: 256,
            start_options: Some(start_options),
            cancel: Some(cancel),
        };
        assert_eq!(options.start_options, Some(start_options));

        let result = AudioRecorder::create(&path, 48_000, options);
        let Err(error) = result else {
            return Err("pre-cancelled create must fail".into());
        };
        assert_eq!(error.context().action, AudioRecorderAction::Open);
        assert!(
            error.message().contains("cancelled"),
            "unexpected message: {}",
            error.message()
        );
        let entries: Vec<_> = fs::read_dir(dir.path())?.collect::<Result<_, _>>()?;
        assert!(
            entries.is_empty(),
            "pre-cancelled create must not leave any file behind"
        );
        Ok(())
    }

    #[test]
    fn mid_recording_cancel_stops_source_and_deletes_temp_file() -> RecorderTestResult {
        let dir = tempfile::TempDir::new()?;
        let path = dir.path().join("cancelled.wav");
        let cancel = Arc::new(AtomicBool::new(false));
        let options = AudioRecordToFileOptions {
            channels: 1,
            capacity_frames: Some(1_024),
            chunk_frames: 64,
            start_options: None,
            cancel: Some(Arc::clone(&cancel)),
        };
        let mut source = CaptureBuffer::new(CaptureConfig {
            channels: 1,
            sample_rate: 48_000,
            capacity_frames: 1_024,
        });
        assert_eq!(source.push_frames(&[0.25; 128]), 128);

        let mut recorder = AudioRecorder::create(&path, 48_000, options)?;
        assert!(!recorder.is_cancelled());
        assert!(recorder.poll(&mut source).is_none());
        assert_eq!(recorder.stats(&source).frames_written, 64);

        cancel.store(true, Ordering::Release);
        assert!(recorder.is_cancelled());
        let event = recorder.poll(&mut source);
        let Some(AudioRecorderEvent::Error(error)) = event else {
            return Err("cancelled poll must return an Error event".into());
        };
        assert_eq!(error.context().action, AudioRecorderAction::Stop);
        assert_eq!(recorder.state(), AudioRecorderState::Errored);
        assert!(source.is_stopped(), "cancelling must stop the frame source");
        assert!(
            !path.exists(),
            "cancelled recording must not publish destination WAV"
        );
        let entries: Vec<_> = fs::read_dir(dir.path())?.collect::<Result<_, _>>()?;
        assert!(
            entries.is_empty(),
            "cancelled recording must delete temporary file"
        );
        Ok(())
    }

    #[test]
    fn capture_stream_feeds_recorder_and_enforces_single_owner_guard() -> RecorderTestResult {
        let dir = tempfile::TempDir::new()?;
        let path = dir.path().join("streamed.wav");
        let guard = Arc::new(AtomicBool::new(false));

        let stream_options = AudioCaptureStreamOptions::new()
            .with_channels(2)
            .with_capacity_frames(256)
            .with_chunk_frames(32);
        let mut stream =
            AudioCaptureStream::open(48_000, stream_options.clone(), Arc::clone(&guard))?;
        assert_eq!(stream.state(), AudioCaptureStreamState::Running);

        // Negative control: a second concurrent stream against the same guard fails.
        let conflict = AudioCaptureStream::open(48_000, stream_options.clone(), Arc::clone(&guard));
        assert!(
            conflict.is_err(),
            "second concurrent capture stream must be rejected by single-owner guard"
        );

        let mut recorder = AudioRecorder::create(
            &path,
            48_000,
            AudioRecordToFileOptions {
                channels: 2,
                capacity_frames: Some(256),
                chunk_frames: 32,
                ..AudioRecordToFileOptions::default()
            },
        )?;

        let samples: Vec<f32> = (0..48).flat_map(|_| [0.5_f32, -0.5_f32]).collect();
        assert_eq!(stream.push_frames(&samples), 48);
        assert!(recorder.poll(&mut stream).is_none());
        recorder.stop(&mut stream);
        assert_eq!(stream.state(), AudioCaptureStreamState::Stopping);

        let mut finished = None;
        for _ in 0..16 {
            if let Some(event) = recorder.poll(&mut stream) {
                finished = Some(event);
                break;
            }
        }
        assert!(
            matches!(finished, Some(AudioRecorderEvent::Stopped)),
            "expected Stopped event, got {finished:?}"
        );
        assert_eq!(stream.state(), AudioCaptureStreamState::Stopped);

        // Guard is released once stream reaches Stopped; a new stream now succeeds.
        let second = AudioCaptureStream::open(48_000, stream_options, Arc::clone(&guard))?;
        assert_eq!(second.state(), AudioCaptureStreamState::Running);
        drop(second);

        let decoded = decode_wav(&fs::read(&path)?)?;
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.sample_rate, 48_000);
        assert_eq!(decoded.frames(), 48);
        Ok(())
    }
}

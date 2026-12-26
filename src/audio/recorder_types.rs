//! States, actions, errors, events, statistics and options of the audio
//! recorder, named after upstream OpenTUI's `audio.ts` exports.
//!
//! Upstream parity: `AudioRecordToFileOptions`, `AudioRecorderState`,
//! `AudioRecorderAction`, `AudioRecorderErrorContext`, `AudioRecorderEvents`
//! and `AudioRecorderStats` at `audio.ts:278-310`, and `AudioRecorderError`
//! at `audio.ts:382-391` (`@opentui/core` 0.5.14). The recorder that uses
//! them is [`crate::audio::recorder::AudioRecorder`].

use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::audio::device::AudioStartOptions;

/// The default number of frames the recorder reads in one chunk.
///
/// Upstream parity: `DEFAULT_CAPTURE_CHUNK_FRAMES` (`audio.ts:406`).
const DEFAULT_CHUNK_FRAMES: usize = 2048;

/// Where a recorder is in its life.
///
/// Upstream parity: `AudioRecorderState` (`audio.ts:280`). A recorder that
/// [`crate::audio::recorder::AudioRecorder::create`] returns is already
/// `Recording`; `Initializing` is the state while `create` runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioRecorderState {
    /// The temporary file is being opened.
    Initializing,
    /// Frames are written to the temporary file.
    Recording,
    /// Stop was requested; buffered frames still reach the file.
    Stopping,
    /// The file is complete and published at its destination.
    Stopped,
    /// The recording failed; the temporary file is deleted.
    Errored,
    /// The recording was abandoned; the temporary file is deleted.
    Disposed,
}

/// The operation an [`AudioRecorderError`] came from.
///
/// Upstream parity: `AudioRecorderAction` (`audio.ts:282-291`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioRecorderAction {
    /// Checking the options and opening the temporary file.
    Open,
    /// Starting capture. Upstream reports a capture device that fails to
    /// start under this action.
    Start,
    /// Reading a chunk of frames from the source.
    Read,
    /// Writing a chunk of samples to the temporary file.
    Write,
    /// Stopping capture, or capture that ended without a stop.
    Stop,
    /// Writing the final header and syncing the temporary file.
    Finalize,
    /// Renaming the temporary file to its destination.
    Publish,
    /// Reading capture statistics, which report dropped frames.
    Stats,
    /// Closing and deleting the temporary file.
    Destroy,
}

/// What a recorder was doing when an error happened.
///
/// Upstream parity: `AudioRecorderErrorContext` (`audio.ts:293-296`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioRecorderErrorContext {
    /// The operation that failed.
    pub action: AudioRecorderAction,
    /// Upstream's native status code. Always `None` here, because the
    /// recorder makes no native call.
    pub status: Option<i32>,
}

/// A failure of the audio recorder.
///
/// Upstream parity: `AudioRecorderError` (`audio.ts:382-391`). The message
/// is upstream's message, and the input or output error that caused the
/// failure, when there is one, is the [`std::error::Error::source`], as
/// upstream's `cause` is.
#[derive(Debug)]
pub struct AudioRecorderError {
    message: String,
    context: AudioRecorderErrorContext,
    source: Option<io::Error>,
}

impl AudioRecorderError {
    /// An error with no underlying input or output error.
    pub(crate) fn new(action: AudioRecorderAction, message: &str) -> Self {
        Self {
            message: message.to_owned(),
            context: AudioRecorderErrorContext {
                action,
                status: None,
            },
            source: None,
        }
    }

    /// An error caused by an input or output error.
    pub(crate) fn caused_by(action: AudioRecorderAction, message: &str, source: io::Error) -> Self {
        Self {
            source: Some(source),
            ..Self::new(action, message)
        }
    }

    /// The message, as upstream words it.
    #[must_use]
    pub const fn message(&self) -> &str {
        self.message.as_str()
    }

    /// The operation that failed.
    #[must_use]
    pub const fn context(&self) -> AudioRecorderErrorContext {
        self.context
    }
}

impl fmt::Display for AudioRecorderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AudioRecorderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|error| error as &(dyn std::error::Error + 'static))
    }
}

/// A terminal event of a recorder.
///
/// Upstream parity: `AudioRecorderEvents` (`audio.ts:298-302`). Upstream
/// emits these to listeners; here
/// [`crate::audio::recorder::AudioRecorder::poll`] and
/// [`crate::audio::recorder::AudioRecorder::dispose`] return them, each one
/// time at most. Upstream has no start event, and neither does this type.
#[derive(Debug)]
pub enum AudioRecorderEvent {
    /// The file is complete and published at its destination.
    Stopped,
    /// The recording failed. The error carries its context, as upstream's
    /// second event argument does.
    Error(AudioRecorderError),
    /// The recording was abandoned before publication.
    Disposed,
}

/// A snapshot of a recorder and its source.
///
/// Upstream parity: `AudioRecorderStats` (`audio.ts:304-310`) and
/// `getStats` (`audio.ts:2371-2392`). Upstream's counters are `bigint`;
/// these are `u64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioRecorderStats {
    /// Sample rate in frames per second.
    pub sample_rate: u32,
    /// Interleaved channel count.
    pub channels: u16,
    /// The capacity in frames that the options name.
    pub capacity_frames: usize,
    /// Frames the source holds now.
    pub buffered_frames: usize,
    /// `buffered_frames` in milliseconds at `sample_rate`; 0 when the rate
    /// is 0.
    pub buffered_duration_ms: f64,
    /// Frames the source accepted (its `frames_captured`).
    pub frames_received: u64,
    /// Frames the source handed to readers.
    pub frames_read: u64,
    /// Frames the source discarded because it was full.
    pub frames_dropped: u64,
    /// The recorder's state.
    pub state: AudioRecorderState,
    /// Whole frames written to the file.
    pub frames_written: u64,
    /// Sample bytes written after the 44-byte header.
    pub data_bytes_written: u64,
    /// `frames_written` in milliseconds at `sample_rate`; 0 when the rate is
    /// 0.
    pub duration_ms: f64,
}

/// Options of a recording.
///
/// Upstream parity: `AudioRecordToFileOptions`, which is
/// `AudioCaptureStreamOptions` (`audio.ts:278`), with its defaults from
/// `resolveAudioCaptureStreamOptions` (`audio.ts:530-532`). `start_options`
/// forwards period-size configuration to capture, and `cancel` provides the
/// Rust equivalent of upstream's `AbortSignal`.
#[derive(Clone, Debug)]
pub struct AudioRecordToFileOptions {
    /// Interleaved channel count: 1 or 2. Default 1.
    pub channels: u16,
    /// Capacity in frames. Default `None`: one second, `sample_rate` frames.
    pub capacity_frames: Option<usize>,
    /// The most frames read and written in one chunk. Default 2048.
    pub chunk_frames: usize,
    /// Optional device start options forwarded when opening hardware capture.
    pub start_options: Option<AudioStartOptions>,
    /// Optional cancellation flag (Rust equivalent of upstream's `AbortSignal`).
    /// Setting this flag to `true` aborts the recording, stops the source, and
    /// deletes the temporary file.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for AudioRecordToFileOptions {
    fn default() -> Self {
        Self {
            channels: 1,
            capacity_frames: None,
            chunk_frames: DEFAULT_CHUNK_FRAMES,
            start_options: None,
            cancel: None,
        }
    }
}

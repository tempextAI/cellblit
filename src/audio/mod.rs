//! Bounded audio subsystem (engine, mixer, WAV/MP3 decode, FFT, capture, and streaming).
//!
//! This is a bounded port of the upstream `packages/core/src/audio.ts`
//! engine at pin `da5507e`. The scope decisions are deliberate:
//!
//! - `cpal` is the only external dependency, and it appears only in the
//!   thin device adapters in [`device`]. Every other part of the module —
//!   the mixer, sound groups, level meters, WAV decoding, the FFT, ring
//!   buffers, and the streaming state machine — is pure `std` code with no
//!   device types, so it is deterministic and unit-testable.
//! - WAV parsing and the radix-2 FFT are implemented in this crate.
//! - There is no network access and no FLAC decoding. The streaming state
//!   machine consumes PCM frames from any caller-supplied source.
//! - MP3 decoding lives in [`mp3`] behind the non-default `audio` feature,
//!   through one pure-Rust permissively licensed decoder with no C or FFI,
//!   and it does not change default builds. Decoding still ends at
//!   [`DecodedSound`], so a decoded MP3 is indistinguishable from a decoded
//!   WAV downstream. FLAC remains out of scope.
//!   scope, and so does resampling: a sound plays at the engine's rate
//!   whatever rate it was encoded at.
//! - [`api::Audio`] is a handle over [`AudioEngine`] adding construction
//!   options, an error channel, lifecycle events, a format-sniffing loader,
//!   upstream's mixer, group, volume, tap and statistics operations, device
//!   listing and selection, a capture ring fed by a cpal input device, and a
//!   teardown distinct from stopping. It opens no output device: the engine
//!   it owns is driven by [`AudioEngine::mix_frames`] or by
//!   [`device::start_playback_with`] on an engine the caller shares.
//!
//! # Engine lifecycle
//!
//! The lifecycle rules mirror the upstream engine documentation
//! (clarified upstream in commit `8432b92`):
//!
//! - Creating an engine never starts it. Playback and mixing begin only
//!   after an explicit [`engine::AudioEngine::start`] or
//!   [`engine::AudioEngine::start_mixer`] call.
//! - `start_mixer` enables headless mixing without any playback device;
//!   `start` additionally marks playback as running.
//! - [`engine::AudioEngine::stop`] stops both, is idempotent, and reports
//!   success when there is nothing to stop. After `stop`, the engine
//!   produces no output: `mix_frames` returns `None` until restarted.
//! - Sound handles are invalidated by unload; replaying or re-unloading a
//!   stale handle fails without touching other sounds.
//!
//! # Error handling
//!
//! Nothing in this module panics on bad input. Device absence, unsupported
//! formats, and malformed WAV data are reported through [`AudioError`].

#[cfg(feature = "audio")]
pub mod api;
/// The old name of [`api`], kept so code that imports through it still
/// builds; it goes with the next breaking release.
#[cfg(feature = "audio")]
#[doc(hidden)]
#[deprecated(since = "0.25.1", note = "renamed to `audio::api`")]
pub use self::api as facade;
pub mod capture;
#[cfg(feature = "audio")]
pub mod capture_stream;
#[cfg(feature = "audio")]
pub mod device;
pub mod engine;
#[cfg(any(feature = "audio", feature = "audio-core"))]
pub mod mp3;
#[cfg(feature = "audio")]
pub mod recorder;
#[cfg(feature = "audio")]
pub mod recorder_types;
pub mod spectrum;
pub mod stream;
pub mod wav;

#[cfg(feature = "audio")]
pub use api::{
    Audio, AudioAction, AudioCaptureOptions, AudioCaptureReadResult, AudioCaptureStats,
    AudioErrorContext, AudioEvent, AudioInitializationAction, AudioInitializationError,
    AudioSetupOptions, AudioStats, setup_audio, try_setup_audio,
};
pub use capture::{CaptureBuffer, CaptureConfig, CaptureStats};
#[cfg(feature = "audio")]
pub use capture_stream::{
    AudioCaptureStream, AudioCaptureStreamOptions, AudioCaptureStreamState, AudioCaptureStreamStats,
};
#[cfg(feature = "audio")]
pub use device::{
    AudioCaptureDevice, AudioPlaybackDevice, AudioStartOptions, CaptureSession, DeviceOpenOptions,
};
pub use engine::{AudioEngine, EngineStats, LevelMeter, MAX_VOICES, PlayOptions};
#[cfg(any(feature = "audio", feature = "audio-core"))]
pub use mp3::decode_mp3;
#[cfg(feature = "audio")]
pub use recorder::{AudioFrameSource, AudioRecorder};
#[cfg(feature = "audio")]
pub use recorder_types::{
    AudioRecordToFileOptions, AudioRecorderAction, AudioRecorderError, AudioRecorderErrorContext,
    AudioRecorderEvent, AudioRecorderState, AudioRecorderStats,
};
pub use spectrum::{BAND_CENTERS, FFT_SIZE, SpectrumAnalyzer, SpectrumUpdate};
pub use stream::{
    AudioStreamMachine, PcmRing, ReconnectDecision, ReconnectPolicy, StreamConfig, StreamState,
    StreamStats,
};
pub use wav::{DecodedSound, decode_wav, encode_pcm16_wav};

use std::fmt;

/// Maximum interleaved samples in one PCM allocation: the same ~1 GiB memory
/// budget the renderer applies in `buffer::bound_allocation`.
pub(crate) const MAX_PCM_SAMPLES: usize = (1 << 30) / std::mem::size_of::<f32>();

/// Bound a caller-supplied frame count so `frame_count * channels` samples fit
/// the budget.
///
/// Frame counts get their own bound instead of reusing
/// `buffer::bound_allocation`, which caps each edge at `u16::MAX`: that is the
/// right limit for a terminal grid addressed through a `u16` winsize, but one
/// second of 96 kHz audio already exceeds it, so the renderer's clamp would
/// truncate ordinary buffers. Only the total sample count is capped here.
///
/// The returned count also makes `frame_count * channels` overflow-free.
/// Release builds do not check multiplication overflow, so an unclamped
/// product can wrap to a small length while the caller still believes it
/// allocated the frames it asked for.
pub(crate) fn bound_frames(frame_count: usize, channels: usize) -> usize {
    frame_count.min(MAX_PCM_SAMPLES / channels.max(1))
}

/// Errors reported by the audio subsystem.
///
/// Every failure in the audio path is typed; the module never panics on
/// malformed input or missing devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioError {
    /// The WAV payload is structurally invalid (bad magic, truncated
    /// chunk, missing `fmt `/`data`, inconsistent sizes).
    MalformedWav(String),
    /// The WAV payload is well-formed but uses a format outside the
    /// bounded scope (compression codes other than PCM/float, unsupported
    /// bit depths, zero channels).
    UnsupportedWav(String),
    /// No usable playback or capture device is available.
    DeviceUnavailable(String),
    /// The device backend reported a runtime failure.
    Backend(String),
    /// The MP3 payload holds no decodable MPEG audio frame.
    MalformedMp3(String),
    /// The MP3 payload decodes but says something this crate's single-format
    /// [`DecodedSound`] cannot represent, such as a sample rate or channel
    /// count that changes part way through the stream.
    UnsupportedMp3(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedWav(detail) => write!(f, "malformed WAV data: {detail}"),
            Self::UnsupportedWav(detail) => write!(f, "unsupported WAV format: {detail}"),
            Self::DeviceUnavailable(detail) => write!(f, "audio device unavailable: {detail}"),
            Self::Backend(detail) => write!(f, "audio backend error: {detail}"),
            Self::MalformedMp3(detail) => write!(f, "malformed MP3 data: {detail}"),
            Self::UnsupportedMp3(detail) => write!(f, "unsupported MP3 format: {detail}"),
        }
    }
}

impl std::error::Error for AudioError {}

//! Actions, events, options, and statistics records of the [`super::Audio`]
//! handle, named after upstream OpenTUI's `audio.ts` exports.

use std::fmt;

use super::{STATUS_INVALID, STATUS_NOT_FOUND};
use crate::audio::AudioError;
use crate::audio::device::AudioStartOptions;

/// Upstream's status for an unknown sound or voice id: `-1` for id 0, which
/// upstream rejects before it looks the id up, and `-4` for any other id.
pub(super) const fn unknown_id_status(id: u32) -> i32 {
    if id == 0 {
        STATUS_INVALID
    } else {
        STATUS_NOT_FOUND
    }
}

/// The operation an [`crate::audio::AudioError`] came from.
///
/// The variants after [`AudioAction::Dispose`] complete upstream's
/// `AudioAction` union, so every upstream action has a variant and its
/// [`fmt::Display`] form is upstream's string. `Dispose` is Rust-only: this
/// handle never reports it, because disposal cannot fail here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AudioAction {
    /// Building the engine.
    CreateAudioEngine,
    /// Starting playback.
    Start,
    /// Stopping playback.
    Stop,
    /// Decoding and registering a sound.
    LoadSound,
    /// Removing a sound.
    UnloadSound,
    /// Starting a voice.
    Play,
    /// Stopping a voice.
    StopVoice,
    /// Tearing the handle down.
    Dispose,
    /// Starting the mixer without playback.
    StartMixer,
    /// Reading a sound file and registering it.
    LoadSoundFile,
    /// Creating or finding a named group.
    Group,
    /// Moving a voice into a group.
    SetVoiceGroup,
    /// Setting a group's gain.
    SetGroupVolume,
    /// Setting the master gain.
    SetMasterVolume,
    /// Mixing frames into a caller buffer.
    MixFrames,
    /// Enabling or disabling the mix tap. Upstream reports both directions
    /// under this one action.
    EnableTap,
    /// Reading frames from the mix tap.
    ReadTapFrames,
    /// Listing output devices.
    ListPlaybackDevices,
    /// Selecting an output device.
    SelectPlaybackDevice,
    /// Clearing the output device selection.
    ClearPlaybackDeviceSelection,
    /// Listing input devices.
    ListCaptureDevices,
    /// Selecting an input device.
    SelectCaptureDevice,
    /// Clearing the input device selection.
    ClearCaptureDeviceSelection,
    /// Starting capture.
    StartCapture,
    /// Reading captured frames.
    ReadCaptureFrames,
    /// Reading capture statistics.
    GetCaptureStats,
    /// Stopping capture.
    StopCapture,
    /// Reading engine statistics.
    GetStats,
}

impl fmt::Display for AudioAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::CreateAudioEngine => "createAudioEngine",
            Self::Start => "start",
            Self::Stop => "stop",
            Self::LoadSound => "loadSound",
            Self::UnloadSound => "unloadSound",
            Self::Play => "play",
            Self::StopVoice => "stopVoice",
            Self::Dispose => "dispose",
            Self::StartMixer => "startMixer",
            Self::LoadSoundFile => "loadSoundFile",
            Self::Group => "group",
            Self::SetVoiceGroup => "setVoiceGroup",
            Self::SetGroupVolume => "setGroupVolume",
            Self::SetMasterVolume => "setMasterVolume",
            Self::MixFrames => "mixFrames",
            Self::EnableTap => "enableTap",
            Self::ReadTapFrames => "readTapFrames",
            Self::ListPlaybackDevices => "listPlaybackDevices",
            Self::SelectPlaybackDevice => "selectPlaybackDevice",
            Self::ClearPlaybackDeviceSelection => "clearPlaybackDeviceSelection",
            Self::ListCaptureDevices => "listCaptureDevices",
            Self::SelectCaptureDevice => "selectCaptureDevice",
            Self::ClearCaptureDeviceSelection => "clearCaptureDeviceSelection",
            Self::StartCapture => "startCapture",
            Self::ReadCaptureFrames => "readCaptureFrames",
            Self::GetCaptureStats => "getCaptureStats",
            Self::StopCapture => "stopCapture",
            Self::GetStats => "getStats",
        };
        f.write_str(name)
    }
}

/// What an error was doing when it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioErrorContext {
    /// The operation that failed.
    pub action: AudioAction,
    /// Upstream's native status code for this failure, when it has exactly
    /// one: `-1` invalid argument, `-2` no space, `-3` decode failure, `-4`
    /// unknown handle or no capture ring, `-5` device failure. `None` when the
    /// handle is disposed, as upstream reports no status then either, and for
    /// failures the engine does not attribute to one cause.
    pub status: Option<i32>,
}

impl AudioErrorContext {
    /// A context for an action, with no status code.
    #[must_use]
    pub const fn new(action: AudioAction) -> Self {
        Self {
            action,
            status: None,
        }
    }
}

/// The initialization step that failed when building an [`super::Audio`] handle.
///
/// Mirrors upstream's `AudioInitializationAction` (`audio.ts:346-356`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AudioInitializationAction {
    /// Creating the underlying audio engine.
    CreateAudioEngine,
    /// Starting playback during auto-start initialization.
    Start,
    /// Starting the mixer during headless initialization.
    StartMixer,
}

impl fmt::Display for AudioInitializationAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::CreateAudioEngine => "createAudioEngine",
            Self::Start => "start",
            Self::StartMixer => "startMixer",
        };
        f.write_str(name)
    }
}

impl From<AudioInitializationAction> for AudioAction {
    fn from(action: AudioInitializationAction) -> Self {
        match action {
            AudioInitializationAction::CreateAudioEngine => Self::CreateAudioEngine,
            AudioInitializationAction::Start => Self::Start,
            AudioInitializationAction::StartMixer => Self::StartMixer,
        }
    }
}

/// A typed failure reported when initializing an [`super::Audio`] handle.
///
/// Mirrors upstream's `AudioInitializationError` (`audio.ts:358-380`),
/// carrying the failing [`AudioInitializationAction`], optional native
/// status code, and underlying [`AudioError`] cause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioInitializationError {
    message: String,
    action: AudioInitializationAction,
    status: Option<i32>,
    cause: Option<AudioError>,
}

impl AudioInitializationError {
    /// Construct an initialization error for `action` with `message`.
    #[must_use]
    pub fn new(action: AudioInitializationAction, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            action,
            status: None,
            cause: None,
        }
    }

    /// Attach a native status code to this initialization error.
    #[must_use]
    pub const fn with_status(mut self, status: Option<i32>) -> Self {
        self.status = status;
        self
    }

    /// Attach an underlying [`AudioError`] cause.
    #[must_use]
    pub fn with_cause(mut self, cause: AudioError) -> Self {
        self.cause = Some(cause);
        self
    }

    /// The human-readable error message.
    #[must_use]
    pub const fn message(&self) -> &str {
        self.message.as_str()
    }

    /// The initialization step that failed.
    #[must_use]
    pub const fn action(&self) -> AudioInitializationAction {
        self.action
    }

    /// Upstream native status code, when available.
    #[must_use]
    pub const fn status(&self) -> Option<i32> {
        self.status
    }

    /// Underlying [`AudioError`] cause, when present.
    #[must_use]
    pub const fn cause(&self) -> Option<&AudioError> {
        self.cause.as_ref()
    }

    /// Convert this error's action and status into an [`AudioErrorContext`].
    #[must_use]
    pub const fn context(&self) -> AudioErrorContext {
        let action = match self.action {
            AudioInitializationAction::CreateAudioEngine => AudioAction::CreateAudioEngine,
            AudioInitializationAction::Start => AudioAction::Start,
            AudioInitializationAction::StartMixer => AudioAction::StartMixer,
        };
        AudioErrorContext {
            action,
            status: self.status,
        }
    }
}

impl fmt::Display for AudioInitializationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AudioInitializationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.cause
            .as_ref()
            .map(|error| error as &(dyn std::error::Error + 'static))
    }
}

/// How to build an [`super::Audio`] handle.
///
/// `Default` gives a started handle at the engine's own default sample rate,
/// which is what a caller that just wants to play a sound needs. Upstream's
/// `autoStart` defaults to `false`; pass [`AudioSetupOptions::without_auto_start`]
/// for that behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSetupOptions {
    /// Start playback as part of construction. Defaults to `true`.
    pub auto_start: bool,
    /// Engine sample rate in Hz. `None` uses the engine default.
    pub sample_rate: Option<u32>,
    /// Preferred playback channel count. `None` uses the backend default.
    pub playback_channels: Option<u16>,
    /// Device start options for playback initialization. `None` uses defaults.
    pub start_options: Option<AudioStartOptions>,
}

impl Default for AudioSetupOptions {
    fn default() -> Self {
        Self {
            auto_start: true,
            sample_rate: None,
            playback_channels: None,
            start_options: None,
        }
    }
}

impl AudioSetupOptions {
    /// Options that build the handle without starting playback.
    #[must_use]
    pub const fn without_auto_start() -> Self {
        Self {
            auto_start: false,
            sample_rate: None,
            playback_channels: None,
            start_options: None,
        }
    }

    /// Set the preferred playback channel count.
    #[must_use]
    pub const fn with_playback_channels(mut self, playback_channels: u16) -> Self {
        self.playback_channels = Some(playback_channels);
        self
    }

    /// Set the playback device start options.
    #[must_use]
    pub const fn with_start_options(mut self, start_options: AudioStartOptions) -> Self {
        self.start_options = Some(start_options);
        self
    }
}

/// A listener notified when an operation on an [`super::Audio`] handle fails.
pub type AudioErrorListener = Box<dyn Fn(&AudioError, &AudioErrorContext) + Send + Sync>;

/// A listener notified of every [`AudioEvent`] on an [`super::Audio`] handle.
pub type AudioEventListener = Box<dyn Fn(AudioEvent) + Send + Sync>;

/// A lifecycle event of an [`super::Audio`] handle.
///
/// These are the non-error keys of upstream's `AudioEvents` map. Upstream's
/// `error` event is the handle's error listener
/// ([`super::Audio::on_error`]). Each event fires on a state change only:
/// starting a started handle or stopping a stopped one fires nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AudioEvent {
    /// Playback started.
    Started,
    /// The mixer started without playback.
    MixerStarted,
    /// A capture device started.
    CaptureStarted,
    /// A started capture device stopped, by request or because it went away.
    CaptureStopped,
    /// Playback and mixing stopped.
    Stopped,
    /// The handle was torn down.
    Disposed,
}

impl fmt::Display for AudioEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Started => "started",
            Self::MixerStarted => "mixerStarted",
            Self::CaptureStarted => "captureStarted",
            Self::CaptureStopped => "captureStopped",
            Self::Stopped => "stopped",
            Self::Disposed => "disposed",
        };
        f.write_str(name)
    }
}

/// Engine counters, as upstream's `AudioStats` reports them.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct AudioStats {
    /// Sounds currently loaded.
    pub sounds_loaded: usize,
    /// Voices currently playing.
    pub voices_active: usize,
    /// Frames produced by the running mixer since creation.
    pub frames_mixed: u64,
    /// Device callbacks that found the engine busy. Always zero: the handle
    /// owns its engine, and no device callback competes for it.
    pub lock_misses: u32,
    /// Peak absolute sample of the most recent mixed block.
    pub last_peak: f32,
    /// Root-mean-square level of the most recent mixed block.
    pub last_rms: f32,
}

/// How to start capture, as upstream's `AudioCaptureOptions` describes it.
///
/// An absent field takes upstream's default: one channel, and a ring that
/// holds one second at the handle's sample rate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AudioCaptureOptions {
    /// Interleaved channel count of the capture ring.
    pub channels: Option<u16>,
    /// Ring capacity in frames; reads are bounded by it.
    pub capacity_frames: Option<usize>,
    /// Device start options.
    pub start_options: Option<AudioStartOptions>,
}

impl AudioCaptureOptions {
    /// Options that take every default.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            channels: None,
            capacity_frames: None,
            start_options: None,
        }
    }

    /// Set the ring channel count.
    #[must_use]
    pub const fn with_channels(mut self, channels: u16) -> Self {
        self.channels = Some(channels);
        self
    }

    /// Set the ring capacity in frames.
    #[must_use]
    pub const fn with_capacity_frames(mut self, capacity_frames: usize) -> Self {
        self.capacity_frames = Some(capacity_frames);
        self
    }

    /// Set the device start options.
    #[must_use]
    pub const fn with_start_options(mut self, start_options: AudioStartOptions) -> Self {
        self.start_options = Some(start_options);
        self
    }
}

/// Capture ring counters, as upstream's `AudioCaptureStats` reports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AudioCaptureStats {
    /// Sample rate the device delivers, in frames per second.
    pub sample_rate: u32,
    /// Interleaved channel count of the ring.
    pub channels: u16,
    /// Ring capacity in frames.
    pub capacity_frames: usize,
    /// Frames waiting to be read.
    pub buffered_frames: usize,
    /// Frames the device delivered, kept or dropped.
    pub frames_received: u64,
    /// Frames handed to readers.
    pub frames_read: u64,
    /// Frames dropped because the ring was full.
    pub frames_dropped: u64,
}

/// Frames read from the capture ring or the mix tap, as upstream's
/// `AudioCaptureReadResult` describes it. Upstream's `readTapFrames` returns
/// the same shape.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AudioCaptureReadResult {
    /// Interleaved samples: the requested frames times the channel count, as
    /// upstream's `Float32Array` is. A capture read past the ring capacity
    /// fails instead. A tap read is bounded by the sample budget only.
    /// Samples past [`Self::frames_read`] frames are silence.
    pub frames: Vec<f32>,
    /// Frames actually delivered.
    pub frames_read: usize,
}

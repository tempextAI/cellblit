//! A handle-shaped API over [`AudioEngine`].
//!
//! [`AudioEngine`] is a mixer: it is constructed with a sample rate, every
//! failure comes back as a returned [`AudioError`], and stopping it is
//! idempotent rather than final. That is the right shape for a mixer and the
//! wrong shape for an application that wants to hand audio around as one
//! object, hear about failures that happen where it is not looking, and tear
//! the thing down when it is finished.
//!
//! [`Audio`] adds exactly that and nothing else:
//!
//! - construction from an options record instead of a bare sample rate, so a
//!   caller that wants the defaults says so once;
//! - an error channel, so a failure reaches a listener as well as the caller,
//!   carrying which operation failed;
//! - lifecycle events ([`AudioEvent`]) on every state change;
//! - one loader that accepts either WAV or MP3 and decides from the bytes;
//! - the mixer, group, volume, tap, and statistics operations of upstream
//!   OpenTUI's `Audio` class, each reporting its failures under upstream's
//!   action name;
//! - device listing and selection, and a capture ring fed by a cpal input
//!   device on a thread of its own;
//! - teardown that is distinct from stopping, and is observable.
//!
//! It is a thin handle, not a rewrite. Every playback decision still belongs to the
//! engine underneath, reachable through [`Audio::engine`].
//!
//! # Differences from upstream
//!
//! - [`Audio`] owns its engine by value, so [`Audio::start`] marks playback
//!   as running without opening an output device. A caller that wants sound
//!   opens the device with [`crate::audio::device::start_playback_with`],
//!   which takes the selection from [`Audio::playback_device_selection`].
//! - Methods are synchronous. Upstream's promise-returning methods and
//!   `EventEmitter` delivery belong to a TypeScript compatibility layer.
//! - Invalid arguments that upstream rejects with a thrown `TypeError` or
//!   `RangeError` are reported to the error listeners instead.
//! - [`AudioErrorContext::status`] carries upstream's native status code where
//!   the failure has exactly one. `play` failures carry `None`, because the
//!   engine does not say whether the sound, the group, or the voice pool
//!   failed. `set_voice_group` reports `-1` for an unknown voice or group;
//!   upstream reports `-4` for any inactive voice slot, an id up to 32 that
//!   is not playing, including one that was never played.
//! - Error messages that [`Audio`] builds use upstream's text, inside the
//!   `audio backend error: ` prefix of [`AudioError`]'s `Display` form. Decoder
//!   and device failures carry the decoder's or the device layer's own text,
//!   not upstream's `Audio <action> failed: <status>`.
//! - [`Audio::read_tap_frames`] drains the oldest frames from the tap.
//!   Upstream's `readTapFrames` copies the newest frames and leaves them in
//!   the tap, so a second read returns them again.
//! - Buffers and the tap are bounded by the sample budget. A request past it
//!   returns a shorter buffer, and [`Audio::enable_tap`] past it fails with
//!   status `-2`. Upstream has no fixed bound of this kind.

mod capture;
mod contracts;

pub use crate::audio::capture_stream::{
    AudioCaptureStream, AudioCaptureStreamOptions, AudioCaptureStreamState, AudioCaptureStreamStats,
};
pub use contracts::{
    AudioAction, AudioCaptureOptions, AudioCaptureReadResult, AudioCaptureStats, AudioErrorContext,
    AudioErrorListener, AudioEvent, AudioEventListener, AudioInitializationAction,
    AudioInitializationError, AudioSetupOptions, AudioStats,
};

use crate::audio::device::{AudioStartOptions, DeviceOpenOptions};
use crate::audio::engine::{AudioEngine, GroupId, PlayOptions, SoundId, VoiceId};
use crate::audio::{AudioError, MAX_PCM_SAMPLES, bound_frames};
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Upstream's native status for an invalid argument or unknown group.
const STATUS_INVALID: i32 = -1;
/// Upstream's native status for an allocation that does not fit.
const STATUS_NO_SPACE: i32 = -2;
/// Upstream's native status for undecodable sound data.
const STATUS_DECODE: i32 = -3;
/// Upstream's native status for an unknown handle or absent capture ring.
const STATUS_NOT_FOUND: i32 = -4;
/// Upstream's native status for a device failure.
const STATUS_DEVICE: i32 = -5;

/// Upstream's default mix tap capacity in frames.
pub const DEFAULT_TAP_CAPACITY_FRAMES: usize = 8192;

/// An audio handle: an [`AudioEngine`] plus construction options, an error
/// channel, lifecycle events, device selection, capture, and a teardown that
/// is distinct from stopping.
pub struct Audio {
    engine: Option<AudioEngine>,
    sample_rate: u32,
    playback_channels: Option<u16>,
    start_options: Option<AudioStartOptions>,
    listeners: Vec<AudioErrorListener>,
    event_listeners: Vec<AudioEventListener>,
    playback_device: Option<u32>,
    capture_device: Option<u32>,
    capture: Option<capture::CaptureState>,
    capture_owner: Arc<AtomicBool>,
}

impl fmt::Debug for Audio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Audio")
            .field("disposed", &self.is_disposed())
            .field("started", &self.is_started())
            .field("mixer_started", &self.is_mixer_started())
            .field("sample_rate", &self.sample_rate)
            .field("playback_channels", &self.playback_channels)
            .field("start_options", &self.start_options)
            .field("error_listeners", &self.listeners.len())
            .field("event_listeners", &self.event_listeners.len())
            .finish_non_exhaustive()
    }
}

impl Audio {
    /// Build a handle.
    ///
    /// Construction emits no event, even when it starts playback.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Backend`] when `options.playback_channels` is
    /// `Some(0)`.
    pub fn create(options: AudioSetupOptions) -> Result<Self, AudioError> {
        if options.playback_channels == Some(0) {
            return Err(AudioError::Backend(
                "playbackChannels must be a positive integer".to_string(),
            ));
        }
        Ok(Self::from_validated_options(options))
    }

    fn from_validated_options(options: AudioSetupOptions) -> Self {
        let mut engine = AudioEngine::new(options.sample_rate.unwrap_or(0));
        if options.auto_start {
            engine.start();
        }
        Self {
            sample_rate: engine.sample_rate(),
            playback_channels: options.playback_channels,
            start_options: options.start_options,
            engine: Some(engine),
            listeners: Vec::new(),
            event_listeners: Vec::new(),
            playback_device: None,
            capture_device: None,
            capture: None,
            capture_owner: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Preferred playback channel count configured at creation, if any.
    #[must_use]
    pub const fn playback_channels(&self) -> Option<u16> {
        self.playback_channels
    }

    /// Playback device start options configured at creation, if any.
    #[must_use]
    pub const fn start_options(&self) -> Option<AudioStartOptions> {
        self.start_options
    }

    /// Build [`DeviceOpenOptions`] from this handle's playback selection,
    /// sample rate, preferred channel count, and start options.
    #[must_use]
    pub fn playback_open_options(&self) -> DeviceOpenOptions {
        let mut open = DeviceOpenOptions::new()
            .with_device_index(self.playback_device)
            .with_sample_rate(self.sample_rate)
            .with_start_options(self.start_options.unwrap_or_default());
        if let Some(channels) = self.playback_channels {
            open = open.with_channels(channels);
        }
        open
    }

    /// Whether stereo and multichannel mixes skip clamping to `[-1.0, 1.0]`.
    /// Returns `false` once disposed.
    #[must_use]
    pub fn mix_unclamped(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(super::engine::AudioEngine::mix_unclamped)
    }

    /// Configure whether stereo and multichannel mixes skip clamping to
    /// `[-1.0, 1.0]`. Mono fold-down (`channels == 1`) always clamps.
    /// Returns `false` and reports an error if the handle is disposed.
    pub fn set_mix_unclamped(&mut self, unclamped: bool) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::MixFrames);
            return false;
        };
        engine.set_mix_unclamped(unclamped);
        true
    }

    /// Register a listener for failures on this handle.
    ///
    /// Listeners are appended, never replaced, so registering a second one
    /// does not silently disconnect the first. Every listener sees every
    /// failure, in registration order.
    pub fn on_error(&mut self, listener: AudioErrorListener) {
        self.listeners.push(listener);
    }

    /// How many error listeners are registered.
    #[must_use]
    pub fn error_listener_count(&self) -> usize {
        self.listeners.len()
    }

    /// Register a listener for lifecycle events. Listeners are appended and
    /// see every event in registration order.
    pub fn on_event(&mut self, listener: AudioEventListener) {
        self.event_listeners.push(listener);
    }

    /// How many event listeners are registered.
    #[must_use]
    pub fn event_listener_count(&self) -> usize {
        self.event_listeners.len()
    }

    /// Whether [`Audio::dispose`] has been called.
    #[must_use]
    pub const fn is_disposed(&self) -> bool {
        self.engine.is_none()
    }

    /// The engine sample rate in Hz. It stays readable after disposal.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The engine underneath, or `None` after disposal.
    #[must_use]
    pub const fn engine(&self) -> Option<&AudioEngine> {
        self.engine.as_ref()
    }

    /// Mutable access to the engine underneath, or `None` after disposal.
    pub const fn engine_mut(&mut self) -> Option<&mut AudioEngine> {
        self.engine.as_mut()
    }

    /// Whether playback is running. `false` once disposed.
    #[must_use]
    pub fn is_started(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(super::engine::AudioEngine::is_started)
    }

    /// Whether the mixer is running, with or without playback. `false` once
    /// disposed.
    #[must_use]
    pub fn is_mixer_started(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(super::engine::AudioEngine::is_mixer_started)
    }

    /// Start playback and mixing, and emit [`AudioEvent::Started`].
    ///
    /// Returns `true` without an event when playback is already running, and
    /// `false` if the handle is disposed. No output device opens here; see the
    /// module documentation.
    pub fn start(&mut self) -> bool {
        if self.is_started() {
            return true;
        }
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::Start);
            return false;
        };
        engine.start();
        self.emit(AudioEvent::Started);
        true
    }

    /// Start mixing without playback, and emit [`AudioEvent::MixerStarted`].
    ///
    /// Returns `true` without an event when the mixer is already running, and
    /// `false` if the handle is disposed.
    pub fn start_mixer(&mut self) -> bool {
        if self.is_mixer_started() {
            return true;
        }
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::StartMixer);
            return false;
        };
        engine.start_mixer();
        self.emit(AudioEvent::MixerStarted);
        true
    }

    /// Stop playback and mixing, and emit [`AudioEvent::Stopped`].
    ///
    /// This is the engine's stop, not teardown, and it leaves capture running.
    /// When the mixer is not running there is nothing to stop: the call
    /// returns `true` and emits nothing, including after disposal.
    pub fn stop(&mut self) -> bool {
        if !self.is_mixer_started() {
            return true;
        }
        if let Some(engine) = self.engine.as_mut() {
            engine.stop();
        }
        self.emit(AudioEvent::Stopped);
        true
    }

    /// Decode a sound and register it, choosing the decoder from the bytes.
    ///
    /// The caller passes a file's contents and does not say what is in it,
    /// which is what an application loading assets actually has. WAV is
    /// recognized by its `RIFF`/`WAVE` header; anything else is offered to the
    /// MP3 decoder, which skips ID3 tags and leading junk of its own accord.
    ///
    /// # Errors
    ///
    /// Returns the decoder's [`AudioError`], and reports it to every
    /// registered listener first.
    pub fn load_sound(&mut self, bytes: &[u8]) -> Result<SoundId, AudioError> {
        let Some(engine) = self.engine.as_mut() else {
            return Err(self.report_unavailable(AudioAction::LoadSound));
        };

        let result = if is_wav(bytes) {
            engine.load_sound_wav(bytes)
        } else {
            Self::load_encoded(engine, bytes)
        };

        result.inspect_err(|error| {
            let status = if bytes.is_empty() {
                STATUS_INVALID
            } else {
                STATUS_DECODE
            };
            self.report(error, AudioAction::LoadSound, Some(status));
        })
    }

    #[cfg(feature = "audio")]
    fn load_encoded(engine: &mut AudioEngine, bytes: &[u8]) -> Result<SoundId, AudioError> {
        engine.load_sound_mp3(bytes)
    }

    #[cfg(not(feature = "audio"))]
    fn load_encoded(_engine: &mut AudioEngine, _bytes: &[u8]) -> Result<SoundId, AudioError> {
        Err(AudioError::UnsupportedMp3(
            "MP3 decoding requires the `audio` feature".to_string(),
        ))
    }

    /// Read a sound file and register it, as [`Audio::load_sound`] does for
    /// bytes. Upstream's `loadSoundFile` is asynchronous; this reads the file
    /// on the calling thread.
    ///
    /// # Errors
    ///
    /// Returns an [`AudioError::Backend`] reported under
    /// [`AudioAction::LoadSoundFile`] when the file cannot be read, and
    /// otherwise whatever [`Audio::load_sound`] returns.
    pub fn load_sound_file(&mut self, path: impl AsRef<Path>) -> Result<SoundId, AudioError> {
        let path = path.as_ref();
        match std::fs::read(path) {
            Ok(bytes) => self.load_sound(&bytes),
            Err(error) => {
                let error = AudioError::Backend(format!(
                    "Failed to read file '{}': {error}",
                    path.display()
                ));
                self.report(&error, AudioAction::LoadSoundFile, None);
                Err(error)
            }
        }
    }

    /// Remove a sound and stop every voice playing it. An unknown sound is a
    /// reported failure, with upstream's status: `-1` for id 0, else `-4`.
    pub fn unload_sound(&mut self, sound: SoundId) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::UnloadSound);
            return false;
        };
        if engine.unload_sound(sound) {
            return true;
        }
        let status = contracts::unknown_id_status(sound);
        self.report_status(AudioAction::UnloadSound, Some(status));
        false
    }

    /// The group named `name`, created at unity gain on first use. The name
    /// `"default"` gives the default group 0. `None` if the handle is disposed.
    pub fn group(&mut self, name: &str) -> Option<GroupId> {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::Group);
            return None;
        };
        Some(engine.group(name))
    }

    /// Start a voice.
    ///
    /// `options` is optional, and absent is kept distinct from present-with-
    /// defaults so a caller that passes nothing cannot be told it passed an
    /// empty record. No group, or group 0, means the default group. A stale
    /// sound, an unknown group, or a full voice pool is a reported failure.
    pub fn play(&mut self, sound: SoundId, options: Option<&PlayOptions>) -> Option<VoiceId> {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::Play);
            return None;
        };
        let defaults = PlayOptions::default();
        let voice = engine.play(sound, options.unwrap_or(&defaults));
        if voice.is_none() {
            self.report_status(AudioAction::Play, None);
        }
        voice
    }

    /// Stop one voice. An unknown or finished voice is a reported failure,
    /// with upstream's status: `-1` for id 0, else `-4`.
    pub fn stop_voice(&mut self, voice: VoiceId) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::StopVoice);
            return false;
        };
        if engine.stop_voice(voice) {
            return true;
        }
        let status = contracts::unknown_id_status(voice);
        self.report_status(AudioAction::StopVoice, Some(status));
        false
    }

    /// Move a voice into a group; group 0 is the default group. An unknown
    /// voice or group is a reported failure with status `-1`.
    pub fn set_voice_group(&mut self, voice: VoiceId, group: GroupId) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::SetVoiceGroup);
            return false;
        };
        if engine.set_voice_group(voice, group) {
            return true;
        }
        self.report_status(AudioAction::SetVoiceGroup, Some(STATUS_INVALID));
        false
    }

    /// Set a group's gain, clamped to `[0.0, 4.0]`. Group 0 is the default
    /// group, which every voice joins unless it names another. An unknown
    /// group is a reported failure.
    pub fn set_group_volume(&mut self, group: GroupId, volume: f32) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::SetGroupVolume);
            return false;
        };
        if engine.set_group_volume(group, volume) {
            return true;
        }
        self.report_status(AudioAction::SetGroupVolume, Some(STATUS_INVALID));
        false
    }

    /// Set the master gain, clamped to `[0.0, 4.0]`. `false` only if the
    /// handle is disposed.
    pub fn set_master_volume(&mut self, volume: f32) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            self.report_unavailable(AudioAction::SetMasterVolume);
            return false;
        };
        engine.set_master_volume(volume);
        true
    }

    /// Mix `frame_count` frames into a fresh interleaved buffer with
    /// `channels` channels.
    ///
    /// A stopped mixer yields silence, as upstream's does; unlike upstream,
    /// silent frames from a stopped mixer are not counted in
    /// [`AudioStats::frames_mixed`]. Zero channels is a reported failure. The
    /// request is bounded by the sample budget, so the buffer may be shorter
    /// than asked for.
    pub fn mix_frames(&mut self, frame_count: usize, channels: u16) -> Option<Vec<f32>> {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::MixFrames);
            return None;
        }
        if channels == 0 {
            self.report_status(AudioAction::MixFrames, Some(STATUS_INVALID));
            return None;
        }
        let engine = self.engine.as_mut()?;
        if engine.is_mixer_started() {
            return engine.mix_frames(frame_count, channels);
        }
        let frames = bound_frames(frame_count, usize::from(channels));
        Some(vec![0.0; frames * usize::from(channels)])
    }

    /// Enable the stereo mix tap with room for `capacity_frames` frames;
    /// upstream's default is [`DEFAULT_TAP_CAPACITY_FRAMES`]. Zero capacity
    /// is a reported failure with status `-1`, as upstream's is. A capacity
    /// past the sample budget is a reported failure with status `-2`. That
    /// bound is Rust-only: upstream accepts any capacity it can allocate.
    pub fn enable_tap(&mut self, capacity_frames: usize) -> bool {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::EnableTap);
            return false;
        }
        if capacity_frames == 0 {
            self.report_status(AudioAction::EnableTap, Some(STATUS_INVALID));
            return false;
        }
        if capacity_frames > MAX_PCM_SAMPLES / 2 {
            self.report_status(AudioAction::EnableTap, Some(STATUS_NO_SPACE));
            return false;
        }
        self.engine
            .as_mut()
            .is_some_and(|engine| engine.enable_tap(capacity_frames))
    }

    /// Disable the mix tap. Succeeds whether or not a tap was enabled.
    /// Failures are reported under [`AudioAction::EnableTap`], as upstream
    /// reports them.
    pub fn disable_tap(&mut self) -> bool {
        let Some(engine) = self.engine.as_mut() else {
            let error =
                AudioError::Backend("Audio engine unavailable during disableTap".to_string());
            self.report(&error, AudioAction::EnableTap, None);
            return false;
        };
        engine.disable_tap();
        true
    }

    /// Read up to `frame_count` tap frames into a buffer of `channels`
    /// channels.
    ///
    /// The buffer holds `frame_count * channels` samples, bounded by the
    /// sample budget, and samples past [`AudioCaptureReadResult::frames_read`]
    /// frames are silence. A disabled tap yields silence and zero frames read.
    /// Zero channels is a reported failure. Frames read are bounded by the tap
    /// capacity and by the frames buffered. Unlike upstream, a read drains the
    /// oldest buffered frames; see the module documentation.
    pub fn read_tap_frames(
        &mut self,
        frame_count: usize,
        channels: u16,
    ) -> Option<AudioCaptureReadResult> {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::ReadTapFrames);
            return None;
        }
        if channels == 0 {
            self.report_status(AudioAction::ReadTapFrames, Some(STATUS_INVALID));
            return None;
        }
        let engine = self.engine.as_mut()?;
        let (mut frames, frames_read) = engine
            .read_tap_frames(frame_count, channels)
            .unwrap_or_default();
        // The engine sizes its buffer by the tap capacity; upstream sizes it
        // by the request.
        let samples = bound_frames(frame_count, usize::from(channels)) * usize::from(channels);
        frames.resize(samples, 0.0);
        Some(AudioCaptureReadResult {
            frames,
            frames_read,
        })
    }

    /// Copy up to `frame_count` of the newest tap frames into a buffer of
    /// `channels` channels without draining the tap.
    ///
    /// Matches upstream's non-consuming `readTapFrames` semantics: repeated
    /// reads return the same newest frames until new mixed output overwrites
    /// them. A disabled tap yields silence and zero frames read. Zero
    /// channels or a disposed handle is a reported failure returning `None`.
    #[must_use]
    pub fn read_tap_non_draining(
        &self,
        frame_count: usize,
        channels: u16,
    ) -> Option<AudioCaptureReadResult> {
        let Some(engine) = self.engine.as_ref() else {
            self.report_unavailable(AudioAction::ReadTapFrames);
            return None;
        };
        if channels == 0 {
            self.report_status(AudioAction::ReadTapFrames, Some(STATUS_INVALID));
            return None;
        }
        let (mut frames, frames_read) = engine
            .read_tap_non_draining(frame_count, channels)
            .unwrap_or_default();
        let samples = bound_frames(frame_count, usize::from(channels)) * usize::from(channels);
        frames.resize(samples, 0.0);
        Some(AudioCaptureReadResult {
            frames,
            frames_read,
        })
    }

    /// Copy up to `frame_count` of the newest tap frames without draining
    /// the tap, returning the interleaved samples.
    ///
    /// Returns `None` and reports an error when the handle is disposed or
    /// `channels` is zero.
    #[must_use]
    pub fn peek_samples(&self, frame_count: usize, channels: u16) -> Option<Vec<f32>> {
        self.read_tap_non_draining(frame_count, channels)
            .map(|result| result.frames)
    }

    /// Engine counters and the level of the most recent mixed block. `None`
    /// if the handle is disposed.
    #[must_use]
    pub fn stats(&self) -> Option<AudioStats> {
        let Some(engine) = self.engine.as_ref() else {
            self.report_unavailable(AudioAction::GetStats);
            return None;
        };
        let stats = engine.stats();
        let meter = engine.meter();
        Some(AudioStats {
            sounds_loaded: stats.sounds_loaded,
            voices_active: stats.voices_active,
            frames_mixed: stats.frames_mixed,
            lock_misses: 0,
            last_peak: meter.peak(),
            last_rms: meter.rms(),
        })
    }

    /// Tear the handle down.
    ///
    /// This is not [`Audio::stop`]. Stopping halts playback and leaves the
    /// handle ready to start again; disposing stops capture, stops the mixer,
    /// releases the engine, and emits [`AudioEvent::Disposed`] last. Every
    /// later operation fails and is reported to the error listeners. It is
    /// idempotent: disposing twice is not an error and emits nothing.
    pub fn dispose(&mut self) {
        if self.engine.is_none() {
            return;
        }
        self.stop_capture();
        self.stop();
        self.engine = None;
        self.capture = None;
        self.playback_device = None;
        self.capture_device = None;
        self.emit(AudioEvent::Disposed);
    }

    fn emit(&self, event: AudioEvent) {
        for listener in &self.event_listeners {
            listener(event);
        }
    }

    fn report(&self, error: &AudioError, action: AudioAction, status: Option<i32>) {
        let context = AudioErrorContext { action, status };
        for listener in &self.listeners {
            listener(error, &context);
        }
    }

    /// Report a failed operation in upstream's message form and return the
    /// error.
    fn report_status(&self, action: AudioAction, status: Option<i32>) -> AudioError {
        let message = status.map_or_else(
            || format!("Audio {action} failed"),
            |status| format!("Audio {action} failed: {status}"),
        );
        let error = AudioError::Backend(message);
        self.report(&error, action, status);
        error
    }

    /// Report an operation on a disposed handle and return the error.
    fn report_unavailable(&self, action: AudioAction) -> AudioError {
        let error = AudioError::Backend(format!("Audio engine unavailable during {action}"));
        self.report(&error, action, None);
        error
    }
}

/// Dropping a handle disposes it, so its listeners run during the drop. A
/// listener must not lock a mutex that holds the handle being dropped.
impl Drop for Audio {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Build a handle, returning a typed [`AudioInitializationError`] if setup
/// options are invalid.
///
/// # Errors
///
/// Returns [`AudioInitializationError`] with action
/// [`AudioInitializationAction::CreateAudioEngine`] when `options` fails
/// validation (for example, `playback_channels: Some(0)`).
pub fn try_setup_audio(options: AudioSetupOptions) -> Result<Audio, AudioInitializationError> {
    Audio::create(options).map_err(|error| {
        let message = error.to_string();
        AudioInitializationError::new(AudioInitializationAction::CreateAudioEngine, message)
            .with_status(Some(STATUS_INVALID))
            .with_cause(error)
    })
}

/// Build a handle. This is upstream's `setupAudio`, and it is
/// [`Audio::create`] under another name.
///
/// If `options.playback_channels` is `Some(0)`, it falls back to `None`
/// (backend default) rather than panicking.
#[must_use]
pub fn setup_audio(mut options: AudioSetupOptions) -> Audio {
    if options.playback_channels == Some(0) {
        options.playback_channels = None;
    }
    Audio::from_validated_options(options)
}

/// Whether a payload carries a RIFF/WAVE header.
fn is_wav(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

#[cfg(test)]
mod tests;

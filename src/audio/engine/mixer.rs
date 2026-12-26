use std::collections::BTreeMap;

use super::super::stream::PcmRing;
use super::super::wav::{DecodedSound, decode_wav};
use super::super::{AudioError, bound_frames};

/// Handle for a loaded sound. Invalidated by unload.
pub type SoundId = u32;
/// Handle for a sound group.
pub type GroupId = u32;
/// Upstream's default group 0, named `"default"`, which every engine has.
const DEFAULT_GROUP: GroupId = 0;
/// Handle for a playing voice.
pub type VoiceId = u32;

/// Maximum simultaneously active voices, mirroring the upstream engine's
/// 32 voice slots.
pub const MAX_VOICES: usize = 32;

/// Default engine sample rate in frames per second.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Per-voice playback options.
#[derive(Debug, Clone, Copy)]
pub struct PlayOptions {
    /// Voice gain, clamped to `[0.0, 4.0]`.
    pub volume: f32,
    /// Stereo pan in `[-1.0, 1.0]`; `-1.0` is hard left.
    pub pan: f32,
    /// Restart from the first frame when the sound ends.
    pub looped: bool,
    /// Sound group. `None` joins the default group 0, as in upstream.
    pub group: Option<GroupId>,
}

impl Default for PlayOptions {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            looped: false,
            group: None,
        }
    }
}

/// Snapshot of engine counters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EngineStats {
    /// Total frames produced by `mix_frames` since creation.
    pub frames_mixed: u64,
    /// Voices currently playing.
    pub voices_active: usize,
    /// Sounds currently loaded.
    pub sounds_loaded: usize,
    /// Named groups created, not counting the default group 0.
    pub groups: usize,
    /// Current master gain.
    pub master_volume: f32,
}

/// Peak and RMS level meter over the most recent block of samples.
#[derive(Debug, Clone, Copy, Default)]
pub struct LevelMeter {
    peak: f32,
    rms: f32,
}

impl LevelMeter {
    /// Create a meter at silence.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the meter state with the levels of `samples`.
    pub fn process_block(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            self.peak = 0.0;
            self.rms = 0.0;
            return;
        }
        let mut peak = 0.0f32;
        let mut sum_squares = 0.0f64;
        for &sample in samples {
            peak = peak.max(sample.abs());
            sum_squares += f64::from(sample) * f64::from(sample);
        }
        self.peak = peak;
        self.rms = (sum_squares / samples.len() as f64).sqrt() as f32;
    }

    /// Peak absolute sample value of the last block.
    #[must_use]
    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// Root-mean-square level of the last block.
    #[must_use]
    pub fn rms(&self) -> f32 {
        self.rms
    }
}

#[derive(Debug, Clone)]
struct Voice {
    id: VoiceId,
    sound: SoundId,
    /// Next frame to read from the sound.
    position: usize,
    volume: f32,
    pan: f32,
    looped: bool,
    group: Option<GroupId>,
}

/// The deterministic mixer core.
///
/// See the module docs in [`crate::audio`] for the lifecycle rules.
#[derive(Debug)]
pub struct AudioEngine {
    sample_rate: u32,
    sounds: BTreeMap<SoundId, DecodedSound>,
    groups: BTreeMap<String, GroupId>,
    group_gains: BTreeMap<GroupId, f32>,
    voices: Vec<Voice>,
    next_sound: SoundId,
    next_group: GroupId,
    next_voice: VoiceId,
    master_volume: f32,
    playback_started: bool,
    mixer_started: bool,
    frames_mixed: u64,
    /// Stereo mirror of the mixed output, when enabled.
    tap: Option<PcmRing>,
    meter: LevelMeter,
    /// When `true`, stereo and multichannel mixes keep samples outside
    /// `[-1.0, 1.0]` while mono fold-down still clamps, matching upstream.
    mix_unclamped: bool,
}

impl AudioEngine {
    /// Create a stopped engine at `sample_rate`. The sample rate is fixed
    /// for the engine's lifetime.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: if sample_rate == 0 {
                DEFAULT_SAMPLE_RATE
            } else {
                sample_rate
            },
            sounds: BTreeMap::new(),
            groups: BTreeMap::from([(String::from("default"), DEFAULT_GROUP)]),
            group_gains: BTreeMap::from([(DEFAULT_GROUP, 1.0)]),
            voices: Vec::new(),
            next_sound: 1,
            next_group: 1,
            next_voice: 1,
            master_volume: 1.0,
            playback_started: false,
            mixer_started: false,
            frames_mixed: 0,
            tap: None,
            meter: LevelMeter::new(),
            mix_unclamped: false,
        }
    }

    /// Whether stereo and multichannel mixes skip output clamping to
    /// `[-1.0, 1.0]`. Defaults to `false`.
    #[must_use]
    pub const fn mix_unclamped(&self) -> bool {
        self.mix_unclamped
    }

    /// Configure whether stereo and multichannel mixes skip output clamping
    /// to `[-1.0, 1.0]`. Mono fold-down (`channels == 1`) always clamps to
    /// `[-1.0, 1.0]`, matching upstream behavior.
    pub const fn set_mix_unclamped(&mut self, unclamped: bool) {
        self.mix_unclamped = unclamped;
    }

    /// Engine sample rate in frames per second.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Start playback and mixing. Idempotent; returns `true` when the
    /// engine is (already) started.
    pub fn start(&mut self) -> bool {
        self.playback_started = true;
        self.mixer_started = true;
        true
    }

    /// Start headless mixing without marking playback as running.
    /// Idempotent.
    pub fn start_mixer(&mut self) -> bool {
        self.mixer_started = true;
        true
    }

    /// Stop playback and mixing. Idempotent: stopping a stopped engine
    /// succeeds. After `stop`, `mix_frames` returns `None`.
    pub fn stop(&mut self) -> bool {
        self.playback_started = false;
        self.mixer_started = false;
        true
    }

    /// Whether playback has been started.
    #[must_use]
    pub fn is_started(&self) -> bool {
        self.playback_started
    }

    /// Whether the mixer has been started.
    #[must_use]
    pub fn is_mixer_started(&self) -> bool {
        self.mixer_started
    }

    /// Decode a WAV payload and register it as a sound.
    ///
    /// # Errors
    ///
    /// Propagates [`AudioError`] from [`decode_wav`] for malformed or
    /// unsupported payloads.
    pub fn load_sound_wav(&mut self, bytes: &[u8]) -> Result<SoundId, AudioError> {
        let decoded = decode_wav(bytes)?;
        Ok(self.load_sound(decoded))
    }

    /// Decode an MP3 payload and register it as a sound.
    ///
    /// The counterpart of [`AudioEngine::load_sound_wav`]. Both end at
    /// [`AudioEngine::load_sound`], so a decoded MP3 is indistinguishable from
    /// a decoded WAV once it is registered.
    ///
    /// # Errors
    ///
    /// Propagates [`AudioError`] from [`crate::audio::decode_mp3`] for input
    /// that holds no decodable frame or that changes format part way through.
    #[cfg(any(feature = "audio", feature = "audio-core"))]
    pub fn load_sound_mp3(&mut self, bytes: &[u8]) -> Result<SoundId, AudioError> {
        let decoded = crate::audio::mp3::decode_mp3(bytes)?;
        Ok(self.load_sound(decoded))
    }

    /// Register already-decoded PCM as a sound and return its handle.
    pub fn load_sound(&mut self, sound: DecodedSound) -> SoundId {
        let id = self.next_sound;
        self.next_sound += 1;
        self.sounds.insert(id, sound);
        id
    }

    /// Total decoded PCM bytes currently resident across all loaded sounds.
    #[must_use]
    pub fn decoded_bytes(&self) -> usize {
        self.sounds
            .values()
            .fold(0_usize, |acc, sound| acc.saturating_add(sound.byte_len()))
    }

    /// Reserve decoded PCM bytes in `budget` before registering `sound`.
    ///
    /// Evicts older unpinned viewport media in LRU order when needed and
    /// returns the assigned [`SoundId`] plus any evicted keys.
    pub fn load_sound_within_budget(
        &mut self,
        sound: DecodedSound,
        budget: &mut crate::media_budget::ViewportMediaBudget,
    ) -> Result<
        (SoundId, Vec<crate::media_budget::MediaEviction>),
        crate::media_budget::MediaBudgetReject,
    > {
        let id = self.next_sound;
        let key = crate::media_budget::MediaAssetKey::new(
            crate::media_budget::MediaKind::Audio,
            u64::from(id),
        );
        let outcome = budget.reserve(key, sound.byte_len())?;
        self.next_sound += 1;
        self.sounds.insert(id, sound);
        Ok((id, outcome.evicted))
    }

    /// Unload a sound, stopping its voices and releasing its bytes from `budget`.
    pub fn unload_sound_with_budget(
        &mut self,
        sound: SoundId,
        budget: &mut crate::media_budget::ViewportMediaBudget,
    ) -> bool {
        if !self.unload_sound(sound) {
            return false;
        }
        let key = crate::media_budget::MediaAssetKey::new(
            crate::media_budget::MediaKind::Audio,
            u64::from(sound),
        );
        budget.release(key);
        true
    }

    /// Unload a sound, stopping any voices playing it. Returns `false`
    /// for stale or unknown handles.
    pub fn unload_sound(&mut self, sound: SoundId) -> bool {
        if self.sounds.remove(&sound).is_none() {
            return false;
        }
        self.voices.retain(|voice| voice.sound != sound);
        true
    }

    /// Return the group id for `name`, creating the group at unity gain on
    /// first use. `"default"` names the default group 0.
    pub fn group(&mut self, name: &str) -> GroupId {
        if let Some(&id) = self.groups.get(name) {
            return id;
        }
        let id = self.next_group;
        self.next_group += 1;
        self.groups.insert(name.to_string(), id);
        self.group_gains.insert(id, 1.0);
        id
    }

    /// Set a group's gain. Returns `false` for unknown groups.
    pub fn set_group_volume(&mut self, group: GroupId, volume: f32) -> bool {
        self.group_gains.get_mut(&group).is_some_and(|gain| {
            *gain = volume.clamp(0.0, 4.0);
            true
        })
    }

    /// Set the master gain, clamped to `[0.0, 4.0]`.
    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 4.0);
    }

    /// Start a voice for `sound`. Returns `None` for stale sound handles,
    /// unknown groups, or when all [`MAX_VOICES`] slots are busy.
    pub fn play(&mut self, sound: SoundId, options: &PlayOptions) -> Option<VoiceId> {
        if !self.sounds.contains_key(&sound) {
            return None;
        }
        if let Some(group) = options.group {
            if !self.group_gains.contains_key(&group) {
                return None;
            }
        }
        if self.voices.len() >= MAX_VOICES {
            return None;
        }
        let id = self.next_voice;
        self.next_voice += 1;
        self.voices.push(Voice {
            id,
            sound,
            position: 0,
            volume: options.volume.clamp(0.0, 4.0),
            pan: options.pan.clamp(-1.0, 1.0),
            looped: options.looped,
            group: options.group,
        });
        Some(id)
    }

    /// Stop a voice. Returns `false` when the voice is not active.
    pub fn stop_voice(&mut self, voice: VoiceId) -> bool {
        let before = self.voices.len();
        self.voices.retain(|v| v.id != voice);
        self.voices.len() != before
    }

    /// Move a voice into `group`. Returns `false` for unknown voices or
    /// groups.
    pub fn set_voice_group(&mut self, voice: VoiceId, group: GroupId) -> bool {
        if !self.group_gains.contains_key(&group) {
            return false;
        }
        self.voices
            .iter_mut()
            .find(|v| v.id == voice)
            .is_some_and(|v| {
                v.group = Some(group);
                true
            })
    }

    /// Mix `frame_count` frames into a fresh interleaved buffer with
    /// `channels` channels. Returns `None` when the mixer is stopped or
    /// `channels` is zero — a stopped engine produces no output. The request
    /// is bounded by the sample budget, so the returned buffer may be shorter
    /// than asked for.
    pub fn mix_frames(&mut self, frame_count: usize, channels: u16) -> Option<Vec<f32>> {
        if channels == 0 {
            return None;
        }
        let frame_count = bound_frames(frame_count, usize::from(channels));
        let mut out = vec![0.0f32; frame_count * usize::from(channels)];
        if self.mix_into(&mut out, channels) {
            Some(out)
        } else {
            None
        }
    }

    /// Mix directly into `out` (interleaved, `channels` channels).
    /// Returns `false` and leaves `out` silent when the mixer is stopped.
    ///
    /// Mono sounds spread across the first two output channels through the
    /// pan law; output channels beyond the first two stay silent, matching
    /// the upstream multichannel contract.
    pub fn mix_into(&mut self, out: &mut [f32], channels: u16) -> bool {
        out.fill(0.0);
        if !self.mixer_started || channels == 0 {
            return false;
        }
        let channels = usize::from(channels);
        let frame_count = out.len() / channels;

        let mut finished: Vec<VoiceId> = Vec::new();
        for voice in &mut self.voices {
            let Some(sound) = self.sounds.get(&voice.sound) else {
                finished.push(voice.id);
                continue;
            };
            let sound_channels = usize::from(sound.channels.max(1));
            let total_frames = sound.samples.len() / sound_channels;
            if total_frames == 0 {
                finished.push(voice.id);
                continue;
            }
            let group = voice.group.unwrap_or(DEFAULT_GROUP);
            let group_gain = self.group_gains.get(&group).copied().unwrap_or(1.0);
            let gain = voice.volume * group_gain * self.master_volume;
            // Linear pan: full gain on the near side, attenuated far side.
            let left_gain = gain * (1.0 - voice.pan.max(0.0));
            let right_gain = gain * (1.0 + voice.pan.min(0.0));

            let mut ended = false;
            for frame in 0..frame_count {
                if voice.position >= total_frames {
                    if voice.looped {
                        voice.position = 0;
                    } else {
                        ended = true;
                        break;
                    }
                }
                let base = voice.position * sound_channels;
                // Fold the source down to a left/right pair.
                let (left, right) = if sound_channels == 1 {
                    let s = sound.samples[base];
                    (s, s)
                } else {
                    (sound.samples[base], sound.samples[base + 1])
                };
                let out_base = frame * channels;
                if channels == 1 {
                    // Mono output folds both sides together.
                    out[out_base] += f32::midpoint(left * left_gain, right * right_gain);
                } else {
                    out[out_base] += left * left_gain;
                    out[out_base + 1] += right * right_gain;
                }
                voice.position += 1;
            }
            if ended {
                finished.push(voice.id);
            }
        }
        self.voices.retain(|voice| !finished.contains(&voice.id));

        if !self.mix_unclamped || channels == 1 {
            for sample in out.iter_mut() {
                *sample = sample.clamp(-1.0, 1.0);
            }
        }
        self.frames_mixed += frame_count as u64;
        self.meter.process_block(out);
        if let Some(tap) = self.tap.as_mut() {
            mirror_to_tap(tap, out, channels);
        }
        true
    }

    /// Enable the stereo mix tap with room for `capacity_frames` frames.
    /// The tap mirrors mixed output without consuming it.
    pub fn enable_tap(&mut self, capacity_frames: usize) -> bool {
        if capacity_frames == 0 {
            return false;
        }
        self.tap = Some(PcmRing::new(capacity_frames, 2));
        true
    }

    /// Disable the mix tap. Returns `false` when no tap was enabled.
    pub fn disable_tap(&mut self) -> bool {
        self.tap.take().is_some()
    }

    /// Read up to `frame_count` frames from the tap, returning the buffer and
    /// the frames actually read. Returns `None` when the tap is disabled or
    /// `channels` is zero. As in [`crate::audio::CaptureBuffer::read_frames`],
    /// the request is bounded by the tap capacity — there is nothing more to
    /// read — and by the sample budget. The buffer holds the bounded frame
    /// count times `channels` samples, which can be less than requested.
    pub fn read_tap_frames(
        &mut self,
        frame_count: usize,
        channels: u16,
    ) -> Option<(Vec<f32>, usize)> {
        if channels == 0 {
            return None;
        }
        let tap = self.tap.as_mut()?;
        let channels = usize::from(channels);
        // Bound against the wider of the two layouts so neither the stereo
        // staging buffer nor the output buffer can wrap its sample count.
        let frame_count = bound_frames(frame_count.min(tap.capacity_frames()), channels.max(2));
        let mut stereo = vec![0.0f32; frame_count * 2];
        let frames_read = tap.pop_frames(&mut stereo);
        let out = convert_stereo_tap_frames(&stereo, frames_read, frame_count, channels);
        Some((out, frames_read))
    }

    /// Copy up to `frame_count` of the newest frames from the tap without
    /// draining them, returning the interleaved buffer and the number of
    /// frames copied.
    ///
    /// Returns `None` when the tap is disabled or `channels` is zero. Repeated
    /// calls return the same newest frames until new mixed output overwrites
    /// them, matching upstream's non-consuming `readTapFrames` semantics.
    #[must_use]
    pub fn read_tap_non_draining(
        &self,
        frame_count: usize,
        channels: u16,
    ) -> Option<(Vec<f32>, usize)> {
        if channels == 0 {
            return None;
        }
        let tap = self.tap.as_ref()?;
        let channels = usize::from(channels);
        let frame_count = bound_frames(frame_count.min(tap.capacity_frames()), channels.max(2));
        let mut stereo = vec![0.0f32; frame_count * 2];
        let frames_read = tap.peek_latest_frames(&mut stereo);
        let out = convert_stereo_tap_frames(&stereo, frames_read, frame_count, channels);
        Some((out, frames_read))
    }

    /// Copy up to `frame_count` of the newest frames from the tap without
    /// draining them, returning only the interleaved samples (or an empty
    /// buffer when the tap is disabled or `channels` is zero).
    #[must_use]
    pub fn peek_samples(&self, frame_count: usize, channels: u16) -> Vec<f32> {
        self.read_tap_non_draining(frame_count, channels)
            .map_or_else(Vec::new, |(samples, _)| samples)
    }

    /// Peak/RMS meter over the most recent mixed block.
    #[must_use]
    pub fn meter(&self) -> LevelMeter {
        self.meter
    }

    /// Current engine counters.
    #[must_use]
    pub fn stats(&self) -> EngineStats {
        EngineStats {
            frames_mixed: self.frames_mixed,
            voices_active: self.voices.len(),
            sounds_loaded: self.sounds.len(),
            groups: self.groups.len().saturating_sub(1),
            master_volume: self.master_volume,
        }
    }
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLE_RATE)
    }
}

/// Copy a mixed block into the stereo tap ring, widening or narrowing the
/// channel count as needed.
fn mirror_to_tap(tap: &mut PcmRing, mixed: &[f32], channels: usize) {
    let frame_count = mixed.len() / channels;
    let mut stereo = Vec::with_capacity(frame_count * 2);
    for frame in 0..frame_count {
        let base = frame * channels;
        let left = mixed[base];
        let right = if channels >= 2 { mixed[base + 1] } else { left };
        stereo.push(left);
        stereo.push(right);
    }
    tap.push_frames_overwrite(&stereo);
}

/// Convert `frames_read` interleaved stereo samples into an output buffer
/// holding `frame_count` frames of `channels` interleaved samples.
fn convert_stereo_tap_frames(
    stereo: &[f32],
    frames_read: usize,
    frame_count: usize,
    channels: usize,
) -> Vec<f32> {
    let mut out = vec![0.0f32; frame_count * channels];
    for frame in 0..frames_read {
        let left = stereo[frame * 2];
        let right = stereo[frame * 2 + 1];
        if channels == 1 {
            out[frame] = f32::midpoint(left, right);
        } else {
            out[frame * channels] = left;
            out[frame * channels + 1] = right;
        }
    }
    out
}

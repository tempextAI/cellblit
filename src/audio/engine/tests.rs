use super::super::{
    AudioError,
    wav::{DecodedSound, encode_pcm16_wav},
};
use super::{AudioEngine, LevelMeter, MAX_VOICES, PlayOptions};

#[derive(Debug)]
struct EngineTestError(String);

impl std::fmt::Display for EngineTestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<AudioError> for EngineTestError {
    fn from(err: AudioError) -> Self {
        Self(err.to_string())
    }
}

impl From<&str> for EngineTestError {
    fn from(msg: &str) -> Self {
        Self(msg.to_owned())
    }
}

type EngineTestResult = Result<(), EngineTestError>;

fn has_signal(samples: &[f32]) -> bool {
    samples.iter().any(|sample| sample.abs() > 0.001)
}

fn fixture_wav() -> Vec<u8> {
    encode_pcm16_wav(&[0.0, 0.25, -0.25, 0.5, -0.5, 0.0], 1, 48_000)
}

// Upstream: "Audio loads wav and mixes frames".
#[test]
fn loads_wav_and_mixes_frames() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound_wav(&fixture_wav())?;
    let sfx = engine.group("sfx");
    assert!(engine.start_mixer());
    let voice = engine.play(
        sound,
        &PlayOptions {
            group: Some(sfx),
            ..PlayOptions::default()
        },
    );
    assert!(voice.is_some());
    let mixed = engine.mix_frames(6, 2).ok_or("mixer started")?;
    assert_eq!(mixed.len(), 12);
    assert!(has_signal(&mixed));
    assert_eq!(engine.stats().sounds_loaded, 1);
    Ok(())
}

// Upstream: "Audio does not auto-start by default" — creation never
// starts the engine, and a stopped mixer produces no output.
#[test]
fn does_not_auto_start_by_default() {
    let mut engine = AudioEngine::default();
    assert!(!engine.is_started());
    assert!(!engine.is_mixer_started());
    assert!(engine.mix_frames(16, 2).is_none());
}

// Upstream: "Audio startMixer enables headless mixing without
// playback" plus the stop lifecycle: idempotent stop, no output after
// stop.
#[test]
fn start_mixer_is_headless_and_stop_silences() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound_wav(&fixture_wav())?;
    assert!(engine.start_mixer());
    assert!(!engine.is_started());
    assert!(engine.is_mixer_started());
    let voice = engine
        .play(
            sound,
            &PlayOptions {
                looped: true,
                ..PlayOptions::default()
            },
        )
        .ok_or("play failed")?;
    assert_eq!(engine.stats().voices_active, 1);
    let mixed = engine.mix_frames(6, 2).ok_or("mixer started")?;
    assert_eq!(mixed.len(), 12);
    assert!(has_signal(&mixed));

    assert!(engine.stop());
    assert!(!engine.is_started());
    assert!(!engine.is_mixer_started());
    assert_eq!(engine.mix_frames(6, 2), None);
    assert!(engine.stop_voice(voice));
    assert_eq!(engine.stats().voices_active, 0);
    assert!(!engine.stop_voice(voice));
    // Stop is idempotent.
    assert!(engine.stop());
    Ok(())
}

// Upstream: "Audio explicit start" state reporting.
#[test]
fn explicit_start_reports_playback() {
    let mut engine = AudioEngine::default();
    assert!(engine.start());
    assert!(engine.is_started());
    assert!(engine.is_mixer_started());
}

// Upstream: "Audio unloads sounds and invalidates old handles".
#[test]
fn unload_invalidates_handles() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let first = engine.load_sound_wav(&fixture_wav())?;
    assert!(engine.start_mixer());
    let voice = engine.play(
        first,
        &PlayOptions {
            looped: true,
            ..PlayOptions::default()
        },
    );
    assert!(voice.is_some());
    assert!(engine.stats().voices_active > 0);

    assert!(engine.unload_sound(first));
    assert_eq!(engine.stats().sounds_loaded, 0);
    assert_eq!(engine.stats().voices_active, 0);
    assert!(engine.play(first, &PlayOptions::default()).is_none());
    assert!(!engine.unload_sound(first));

    let second = engine.load_sound_wav(&encode_pcm16_wav(
        &[0.6, -0.2, 0.4, -0.4, 0.3, -0.1],
        1,
        48_000,
    ))?;
    assert_ne!(second, first);
    assert!(engine.play(second, &PlayOptions::default()).is_some());
    Ok(())
}

// Upstream: "Audio mixes into mono and multichannel output buffers" —
// channels beyond the first two stay silent.
#[test]
fn mixes_mono_and_multichannel() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound_wav(&encode_pcm16_wav(
        &[0.6, -0.2, 0.4, -0.4, 0.3, -0.1],
        1,
        48_000,
    ))?;
    assert!(engine.start_mixer());
    engine.play(
        sound,
        &PlayOptions {
            looped: true,
            ..PlayOptions::default()
        },
    );

    let mono = engine.mix_frames(6, 1).ok_or("mixer started")?;
    assert_eq!(mono.len(), 6);
    assert!(has_signal(&mono));

    let quad = engine.mix_frames(6, 4).ok_or("mixer started")?;
    assert_eq!(quad.len(), 24);
    assert!(
        quad.iter()
            .enumerate()
            .any(|(index, sample)| index % 4 < 2 && sample.abs() > 0.001)
    );
    for frame in 0..6 {
        assert!((quad[frame * 4 + 2]).abs() < f32::EPSILON);
        assert!((quad[frame * 4 + 3]).abs() < f32::EPSILON);
    }
    Ok(())
}

// Upstream: "Audio updates mix stats".
#[test]
fn updates_mix_stats() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let wave: Vec<f32> = (0..2048)
        .map(|index| (std::f32::consts::TAU * index as f32 / 32.0).sin() * 0.8)
        .collect();
    let sound = engine.load_sound_wav(&encode_pcm16_wav(&wave, 1, 48_000))?;
    assert!(engine.start_mixer());
    engine.play(
        sound,
        &PlayOptions {
            looped: true,
            ..PlayOptions::default()
        },
    );
    let initial = engine.stats().frames_mixed;
    assert_eq!(initial, 0);
    let mixed = engine.mix_frames(512, 2).ok_or("mixer started")?;
    assert_eq!(mixed.len(), 1024);
    let stats = engine.stats();
    assert_eq!(stats.frames_mixed, 512);
    assert_eq!(stats.voices_active, 1);
    assert_eq!(stats.sounds_loaded, 1);
    assert_ne!(stats.frames_mixed, initial);
    assert!(has_signal(&mixed));
    Ok(())
}

// Upstream: "Audio tap mirrors mixed frames without consuming stream".
#[test]
fn tap_mirrors_mixed_frames() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound_wav(&encode_pcm16_wav(
        &[0.0, 0.5, -0.5, 0.25, -0.25, 0.0],
        1,
        48_000,
    ))?;
    assert!(engine.start_mixer());
    assert!(engine.enable_tap(2048));
    engine.play(
        sound,
        &PlayOptions {
            looped: true,
            ..PlayOptions::default()
        },
    );
    let mixed = engine.mix_frames(256, 2).ok_or("mixer started")?;
    assert!(has_signal(&mixed));

    let (frames, frames_read) = engine.read_tap_frames(128, 2).ok_or("tap enabled")?;
    assert!(frames_read > 0);
    assert_eq!(frames.len(), 256);
    assert!(has_signal(&frames));
    assert!(engine.disable_tap());
    assert!(!engine.disable_tap());
    Ok(())
}

// `frame_count` is caller input, so it must be bounded rather than
// multiplied out: `frame_count * channels` wraps in release builds, where
// overflow is unchecked, and the caller would then treat a short buffer as
// the frame count it asked for. The buffer must stay whole frames so
// `mix_into` recovers the same frame count from its length.
#[test]
fn mix_frames_bounds_a_pathological_request() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    assert!(engine.start_mixer());
    let mixed = engine.mix_frames(usize::MAX, 2).ok_or("mixer started")?;
    assert!(!mixed.is_empty(), "a bounded request still yields frames");
    assert_eq!(mixed.len() % 2, 0, "buffer holds whole frames");
    assert!(
        mixed.len() <= crate::audio::MAX_PCM_SAMPLES,
        "mixed buffer exceeds the sample budget"
    );

    // A realistic request is untouched.
    let normal = engine.mix_frames(512, 2).ok_or("mixer started")?;
    assert_eq!(normal.len(), 1024);
    Ok(())
}

// The tap read follows `AudioCapture::read_frames`: the request is bounded
// by what the ring can hold, so an oversized ask allocates the tap's worth
// instead of a buffer sized by caller input (which wraps in release).
#[test]
fn read_tap_frames_bounds_the_request_to_tap_capacity() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    assert!(engine.start_mixer());
    assert!(engine.enable_tap(64));
    let (out, frames_read) = engine
        .read_tap_frames(usize::MAX, 2)
        .ok_or("tap enabled with non-zero channels")?;
    assert_eq!(out.len(), 64 * 2, "output sized by the tap capacity");
    assert_eq!(frames_read, 0, "an empty tap delivers no frames");
    assert!(out.iter().all(|sample| sample.abs() < f32::EPSILON));
    assert!(engine.disable_tap());
    Ok(())
}

// Upstream mixer math: voice, group, and master gains compose by
// multiplication.
#[test]
fn gain_composition_multiplies() -> EngineTestResult {
    let make_engine = || {
        let mut engine = AudioEngine::new(48_000);
        let sound = engine.load_sound(DecodedSound {
            samples: vec![0.5; 8],
            channels: 1,
            sample_rate: 48_000,
        });
        engine.start_mixer();
        (engine, sound)
    };

    let (mut unity, sound) = make_engine();
    unity.play(sound, &PlayOptions::default());
    let reference = unity.mix_frames(4, 2).ok_or("mixer started")?[0];
    assert!((reference - 0.5).abs() < 0.0001);

    let (mut scaled, sound) = make_engine();
    let group = scaled.group("music");
    assert!(scaled.set_group_volume(group, 0.5));
    scaled.set_master_volume(0.5);
    scaled.play(
        sound,
        &PlayOptions {
            volume: 0.5,
            group: Some(group),
            ..PlayOptions::default()
        },
    );
    let attenuated = scaled.mix_frames(4, 2).ok_or("mixer started")?[0];
    assert!((attenuated - reference * 0.125).abs() < 0.0001);
    assert_ne!(attenuated, reference);
    Ok(())
}

// Upstream: "Audio streams share the existing 32 active voice slots" —
// the voice pool is capped at MAX_VOICES.
#[test]
fn voice_pool_is_capped() {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound(DecodedSound {
        samples: vec![0.1; 4],
        channels: 1,
        sample_rate: 48_000,
    });
    engine.start_mixer();
    let options = PlayOptions {
        looped: true,
        ..PlayOptions::default()
    };
    for _ in 0..MAX_VOICES {
        assert!(engine.play(sound, &options).is_some());
    }
    assert!(engine.play(sound, &options).is_none());
}

// A non-looping voice retires once its sound is exhausted.
#[test]
fn non_looping_voice_retires() {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound(DecodedSound {
        samples: vec![0.5; 4],
        channels: 1,
        sample_rate: 48_000,
    });
    engine.start_mixer();
    engine.play(sound, &PlayOptions::default());
    assert_eq!(engine.stats().voices_active, 1);
    engine.mix_frames(8, 2);
    assert_eq!(engine.stats().voices_active, 0);
}

// Level meter math on known blocks.
#[test]
fn level_meter_known_blocks() {
    let mut meter = LevelMeter::new();
    meter.process_block(&[0.5, -0.5, 0.5, -0.5]);
    assert!((meter.peak() - 0.5).abs() < 0.0001);
    assert!((meter.rms() - 0.5).abs() < 0.0001);
    meter.process_block(&[]);
    assert!(meter.peak().abs() < f32::EPSILON);
    assert!(meter.rms().abs() < f32::EPSILON);
}

// Stereo sounds keep channel identity: left stays left.
#[test]
fn stereo_sound_keeps_channels() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    let sound = engine.load_sound(DecodedSound {
        samples: vec![0.5, -0.25, 0.5, -0.25],
        channels: 2,
        sample_rate: 48_000,
    });
    engine.start_mixer();
    engine.play(sound, &PlayOptions::default());
    let mixed = engine.mix_frames(2, 2).ok_or("mixer started")?;
    assert!((mixed[0] - 0.5).abs() < 0.0001);
    assert!((mixed[1] + 0.25).abs() < 0.0001);
    Ok(())
}

#[test]
fn load_sound_wav_rejects_malformed_data() {
    let mut engine = AudioEngine::default();
    assert!(matches!(
        engine.load_sound_wav(b"not a WAV"),
        Err(AudioError::MalformedWav(_))
    ));
}

#[cfg(any(feature = "audio", feature = "audio-core"))]
#[test]
fn load_sound_mp3_rejects_malformed_data() {
    let mut engine = AudioEngine::default();
    assert!(matches!(
        engine.load_sound_mp3(b"not an MP3"),
        Err(AudioError::MalformedMp3(_))
    ));
}

#[test]
fn mix_unclamped_preserves_stereo_headroom_while_clamping_mono() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    assert!(!engine.mix_unclamped());
    let sound = engine.load_sound(DecodedSound {
        samples: vec![0.8; 16],
        channels: 1,
        sample_rate: 48_000,
    });
    engine.start_mixer();
    let opts = PlayOptions {
        looped: true,
        ..PlayOptions::default()
    };
    assert!(engine.play(sound, &opts).is_some());
    assert!(engine.play(sound, &opts).is_some());

    // Default clamped mode clips the 1.6 sum down to 1.0.
    let clamped = engine.mix_frames(4, 2).ok_or("mixer started")?;
    assert!((clamped[0] - 1.0).abs() < 1e-5);
    assert!((clamped[1] - 1.0).abs() < 1e-5);

    // Unclamped mode keeps stereo headroom (> 1.0) in output and level meter.
    engine.set_mix_unclamped(true);
    assert!(engine.mix_unclamped());
    let unclamped_stereo = engine.mix_frames(4, 2).ok_or("mixer started")?;
    assert!(
        unclamped_stereo[0] > 1.5,
        "unclamped stereo sample expected ~1.6, got {}",
        unclamped_stereo[0]
    );
    assert!(
        engine.meter().peak() > 1.5,
        "meter peak should reflect unclamped mix"
    );

    // Mono fold-down still clamps to [-1.0, 1.0], matching upstream.
    let mono = engine.mix_frames(4, 1).ok_or("mixer started")?;
    assert!((mono[0] - 1.0).abs() < 1e-5);
    Ok(())
}

#[test]
fn read_tap_non_draining_and_peek_samples_preserve_buffered_frames() -> EngineTestResult {
    let mut engine = AudioEngine::new(48_000);
    // Negative controls: disabled tap and zero channels.
    assert!(engine.read_tap_non_draining(4, 2).is_none());
    assert!(
        engine.peek_samples(4, 2).is_empty(),
        "disabled tap peek must be empty"
    );

    assert!(engine.enable_tap(8));
    assert!(engine.read_tap_non_draining(4, 0).is_none());
    assert!(
        engine.peek_samples(4, 0).is_empty(),
        "zero-channel peek must be empty"
    );

    let sound = engine.load_sound(DecodedSound {
        samples: vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
        channels: 1,
        sample_rate: 48_000,
    });
    engine.start_mixer();
    assert!(engine.play(sound, &PlayOptions::default()).is_some());
    let _ = engine.mix_frames(6, 2).ok_or("mixer started")?;

    let (first, first_read) = engine.read_tap_non_draining(3, 2).ok_or("tap enabled")?;
    assert_eq!(first_read, 3);
    assert_eq!(first.len(), 6);
    // Newest 3 frames are 0.4, 0.5, 0.6 on both channels.
    assert!((first[0] - 0.4).abs() < 1e-5);
    assert!((first[2] - 0.5).abs() < 1e-5);
    assert!((first[4] - 0.6).abs() < 1e-5);

    // A second non-draining read returns the exact same samples.
    let peeked = engine.peek_samples(3, 2);
    assert_eq!(peeked.len(), first.len());
    for (actual, expected) in peeked.iter().zip(first.iter()) {
        assert!((actual - expected).abs() < f32::EPSILON);
    }

    // Draining read still sees all 6 frames buffered in the tap.
    let (_, drained) = engine.read_tap_frames(6, 2).ok_or("tap enabled")?;
    assert_eq!(drained, 6);
    Ok(())
}

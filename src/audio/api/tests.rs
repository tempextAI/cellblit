use super::*;
use crate::audio::wav::encode_pcm16_wav;
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct AudioTestError(String);

impl std::fmt::Display for AudioTestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<AudioError> for AudioTestError {
    fn from(err: AudioError) -> Self {
        Self(err.to_string())
    }
}

impl From<&str> for AudioTestError {
    fn from(msg: &str) -> Self {
        Self(msg.to_owned())
    }
}

impl From<String> for AudioTestError {
    fn from(msg: String) -> Self {
        Self(msg)
    }
}

type AudioTestResult = Result<(), AudioTestError>;

fn wav_bytes() -> Vec<u8> {
    encode_pcm16_wav(&[0.0, 0.25, -0.25, 0.5], 1, 44_100)
}

#[test]
fn test_create_honors_the_sample_rate() -> AudioTestResult {
    let audio = Audio::create(AudioSetupOptions {
        auto_start: false,
        sample_rate: Some(22_050),
        ..AudioSetupOptions::default()
    })?;
    let engine = audio.engine().ok_or("missing audio engine")?;
    assert_eq!(engine.sample_rate(), 22_050);
    assert!(!audio.is_started());
    assert!(!audio.is_disposed());
    Ok(())
}

#[test]
fn test_start_after_create_without_auto_start() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::without_auto_start())?;
    assert!(!audio.is_started());
    assert!(!audio.is_disposed());
    assert!(audio.start());
    assert!(audio.is_started());
    let stats = audio.stats().ok_or("missing audio stats")?;
    assert_eq!(stats.sounds_loaded, 0);
    assert_eq!(stats.voices_active, 0);
    Ok(())
}

#[test]
fn test_load_wav_and_play() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    let sound = audio.load_sound(&wav_bytes())?;
    assert_eq!(audio.stats().ok_or("missing stats")?.sounds_loaded, 1);

    let voice = audio.play(sound, None).ok_or("play must start a voice")?;
    assert_eq!(audio.stats().ok_or("missing stats")?.voices_active, 1);
    assert!(audio.stop_voice(voice));
    assert_eq!(audio.stats().ok_or("missing stats")?.voices_active, 0);
    // The voice is gone, so stopping it again reports nothing stopped.
    assert!(!audio.stop_voice(voice));
    Ok(())
}

#[test]
fn test_play_options_absent_and_present_are_both_accepted() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    let sound = audio.load_sound(&wav_bytes())?;

    let default_voice = audio
        .play(sound, None)
        .ok_or("play with default options failed")?;
    let options = PlayOptions {
        volume: 0.5,
        ..PlayOptions::default()
    };
    let custom_voice = audio
        .play(sound, Some(&options))
        .ok_or("play with explicit options failed")?;
    assert_ne!(default_voice, custom_voice);
    assert_eq!(audio.stats().ok_or("missing stats")?.voices_active, 2);
    assert!(audio.stop_voice(default_voice));
    assert!(audio.stop_voice(custom_voice));
    assert_eq!(audio.stats().ok_or("missing stats")?.voices_active, 0);
    Ok(())
}

#[test]
fn test_error_listener_sees_a_failed_load_with_its_action() -> AudioTestResult {
    let seen: Arc<Mutex<Vec<(String, AudioAction)>>> = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&seen);

    let mut audio = Audio::create(AudioSetupOptions::default())?;
    audio.on_error(Box::new(move |error, context| {
        if let Ok(mut guard) = recorder.lock() {
            guard.push((error.to_string(), context.action));
        }
    }));

    let result = audio.load_sound(b"not audio at all");
    assert!(result.is_err());

    let recorded = seen.lock().map_err(|err| err.to_string())?.clone();
    assert_eq!(recorded.len(), 1, "listener should have been called once");
    assert_eq!(recorded[0].1, AudioAction::LoadSound);
    assert!(!recorded[0].0.is_empty(), "expected a non-empty value");
    Ok(())
}

#[test]
fn test_listeners_are_appended_not_replaced() -> AudioTestResult {
    let count = Arc::new(Mutex::new(0usize));
    let mut audio = Audio::create(AudioSetupOptions::default())?;

    for _ in 0..3 {
        let counter = Arc::clone(&count);
        audio.on_error(Box::new(move |_, _| {
            if let Ok(mut guard) = counter.lock() {
                *guard += 1;
            }
        }));
    }
    assert_eq!(audio.error_listener_count(), 3);

    let _ = audio.load_sound(b"not audio at all");
    assert_eq!(*count.lock().map_err(|err| err.to_string())?, 3);
    Ok(())
}

#[test]
fn test_dispose_is_distinct_from_stop() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    assert!(audio.is_started());
    assert!(audio.engine().is_some());

    // Stopping leaves the handle usable.
    assert!(audio.stop());
    assert!(!audio.is_started());
    assert!(!audio.is_disposed());
    assert!(audio.engine().is_some());
    assert!(audio.start());
    assert!(audio.is_started());

    // Disposing does not.
    audio.dispose();
    assert!(audio.is_disposed());
    assert!(!audio.is_started());
    assert!(audio.engine().is_none());
    assert!(audio.stats().is_none());
    Ok(())
}

#[test]
fn test_use_after_dispose_fails_and_is_reported() -> AudioTestResult {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorder = Arc::clone(&seen);

    let mut audio = Audio::create(AudioSetupOptions::default())?;
    audio.on_error(Box::new(move |_, context| {
        if let Ok(mut guard) = recorder.lock() {
            guard.push(context.action);
        }
    }));
    let sound = audio.load_sound(&wav_bytes())?;

    audio.dispose();

    assert!(!audio.start());
    // Nothing runs after disposal, so there is nothing to stop: upstream
    // returns true without an error, and so does `Audio`.
    assert!(audio.stop());
    assert!(audio.load_sound(&wav_bytes()).is_err());
    assert!(audio.play(sound, None).is_none());
    assert!(!audio.stop_voice(1));
    assert!(!audio.unload_sound(sound));

    // Upstream reports every failed operation on a disposed handle.
    let recorded = seen.lock().map_err(|err| err.to_string())?.clone();
    assert_eq!(
        recorded,
        [
            AudioAction::Start,
            AudioAction::LoadSound,
            AudioAction::Play,
            AudioAction::StopVoice,
            AudioAction::UnloadSound,
        ]
    );
    Ok(())
}

#[test]
fn test_dispose_is_idempotent() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    assert!(!audio.is_disposed());
    assert_eq!(audio.stats().ok_or("missing stats")?.sounds_loaded, 0);
    audio.dispose();
    audio.dispose();
    assert!(audio.is_disposed());
    assert!(!audio.is_started());
    assert!(audio.engine().is_none());
    assert!(audio.stats().is_none());
    Ok(())
}

#[test]
fn test_wav_sniffing() {
    assert!(is_wav(&wav_bytes()));
    assert!(!is_wav(b"ID3\x04\x00\x00\x00\x00\x00\x00\x00\x00"));
    assert!(!is_wav(b"RIFF"));
    assert!(!is_wav(&[]));
}

#[test]
fn test_debug_reports_the_handle_state() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    let active_text = format!("{audio:?}");
    assert!(active_text.contains("disposed: false"));
    assert!(active_text.contains("started: true"));

    assert!(audio.stop());
    let stopped_text = format!("{audio:?}");
    assert!(stopped_text.contains("disposed: false"));
    assert!(stopped_text.contains("started: false"));
    assert_ne!(active_text, stopped_text);

    audio.dispose();
    let disposed_text = format!("{audio:?}");
    assert!(disposed_text.contains("disposed: true"));
    assert!(disposed_text.contains("started: false"));
    assert_ne!(stopped_text, disposed_text);
    Ok(())
}

#[test]
fn load_encoded_rejects_malformed_mp3() {
    let mut engine = AudioEngine::default();
    assert!(matches!(
        Audio::load_encoded(&mut engine, b"not an MP3"),
        Err(AudioError::MalformedMp3(_))
    ));
}

#[test]
fn load_sound_file_reports_a_missing_file() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    let path = std::env::temp_dir().join(format!(
        "cellblit-audio-missing-file-{}",
        std::process::id()
    ));
    assert!(matches!(
        audio.load_sound_file(path),
        Err(AudioError::Backend(_))
    ));
    Ok(())
}

#[test]
fn setup_options_support_playback_channels_start_options_and_init_errors() -> AudioTestResult {
    let start_opts = AudioStartOptions::new().with_period_size_in_frames(256);
    let options = AudioSetupOptions::without_auto_start()
        .with_playback_channels(2)
        .with_start_options(start_opts);
    assert_eq!(options.playback_channels, Some(2));
    assert_eq!(options.start_options, Some(start_opts));
    assert_eq!(AudioSetupOptions::default().playback_channels, None);
    assert_eq!(AudioSetupOptions::default().start_options, None);

    let audio = try_setup_audio(options).map_err(|err| err.to_string())?;
    assert_eq!(audio.playback_channels(), Some(2));
    assert_eq!(audio.start_options(), Some(start_opts));
    let open = audio.playback_open_options();
    assert_eq!(open.channels, Some(2));
    assert_eq!(open.start, start_opts);

    // Negative control: playback_channels == Some(0) fails Audio::create and try_setup_audio.
    let invalid = AudioSetupOptions::default().with_playback_channels(0);
    assert!(
        Audio::create(invalid).is_err(),
        "zero playback channels must fail Audio::create"
    );
    let Err(err) = try_setup_audio(invalid) else {
        return Err("zero playback channels must fail try_setup_audio".into());
    };
    assert_eq!(err.action(), AudioInitializationAction::CreateAudioEngine);
    assert_eq!(err.action().to_string(), "createAudioEngine");
    assert_eq!(err.status(), Some(STATUS_INVALID));
    assert!(err.cause().is_some());
    assert_eq!(
        err.context(),
        AudioErrorContext {
            action: AudioAction::CreateAudioEngine,
            status: Some(STATUS_INVALID),
        }
    );
    assert!(
        !err.to_string().is_empty(),
        "initialization error Display must be non-empty"
    );
    assert!(std::error::Error::source(&err).is_some());

    // setup_audio falls back safely without panicking.
    let fallback = setup_audio(invalid);
    assert_eq!(fallback.playback_channels(), None);
    Ok(())
}

#[test]
fn audio_non_draining_tap_and_mix_unclamped_contracts() -> AudioTestResult {
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    assert!(!audio.mix_unclamped());
    assert!(audio.enable_tap(32));

    let sound = audio.load_sound(&encode_pcm16_wav(&[0.75; 8], 1, 48_000))?;
    let opts = PlayOptions {
        looped: true,
        ..PlayOptions::default()
    };
    let _ = audio.play(sound, Some(&opts)).ok_or("first voice")?;
    let _ = audio.play(sound, Some(&opts)).ok_or("second voice")?;

    // Default clamped stereo mix clips 1.5 down to 1.0.
    let clamped = audio.mix_frames(4, 2).ok_or("clamped mix")?;
    assert!((clamped[0] - 1.0).abs() < 1e-4);

    // Enable unclamped mode: stereo exceeds 1.0 while mono still clamps.
    assert!(audio.set_mix_unclamped(true));
    assert!(audio.mix_unclamped());
    let unclamped = audio.mix_frames(4, 2).ok_or("unclamped mix")?;
    assert!(
        unclamped[0] > 1.4,
        "unclamped stereo sample should exceed 1.4, got {}",
        unclamped[0]
    );
    let mono = audio.mix_frames(4, 1).ok_or("mono mix")?;
    assert!((mono[0] - 1.0).abs() < 1e-4);

    // Non-draining tap reads can be repeated and return the newest frames.
    let first = audio
        .read_tap_non_draining(4, 2)
        .ok_or("first non-draining tap read")?;
    assert_eq!(first.frames_read, 4);
    assert_eq!(first.frames.len(), 8);

    let peeked = audio.peek_samples(4, 2).ok_or("peek samples")?;
    assert_eq!(peeked.len(), first.frames.len());
    for (a, b) in peeked.iter().zip(first.frames.iter()) {
        assert!((a - b).abs() < f32::EPSILON);
    }

    // Negative controls: zero channels and disposed handle return None.
    assert!(audio.read_tap_non_draining(4, 0).is_none());
    assert!(audio.peek_samples(4, 0).is_none());
    audio.dispose();
    assert!(!audio.mix_unclamped());
    assert!(!audio.set_mix_unclamped(true));
    assert!(audio.read_tap_non_draining(4, 2).is_none());
    assert!(audio.peek_samples(4, 2).is_none());
    Ok(())
}

#[test]
fn capture_stream_enforces_bounds_single_owner_and_cancellation() -> AudioTestResult {
    use std::sync::atomic::Ordering;

    // Negative controls on AudioCaptureStream::new.
    assert!(
        AudioCaptureStream::new(0, AudioCaptureStreamOptions::new()).is_err(),
        "zero sample rate must be rejected"
    );
    assert!(
        AudioCaptureStream::new(48_000, AudioCaptureStreamOptions::new().with_channels(0)).is_err(),
        "zero channels must be rejected"
    );
    assert!(
        AudioCaptureStream::new(
            48_000,
            AudioCaptureStreamOptions::new()
                .with_capacity_frames(16)
                .with_chunk_frames(32),
        )
        .is_err(),
        "chunk_frames exceeding capacity_frames must be rejected"
    );

    let pre_cancel = Arc::new(AtomicBool::new(true));
    assert!(
        AudioCaptureStream::new(
            48_000,
            AudioCaptureStreamOptions::new().with_cancel(pre_cancel),
        )
        .is_err(),
        "pre-cancelled stream must fail"
    );

    // Valid open on Audio with single-owner enforcement.
    let mut audio = Audio::create(AudioSetupOptions::default())?;
    let opts = AudioCaptureStreamOptions::new()
        .with_channels(2)
        .with_capacity_frames(64)
        .with_chunk_frames(16)
        .with_start_options(AudioStartOptions::new().with_period_size_in_frames(128));
    let mut stream = audio.open_capture_stream(opts.clone())?;
    assert_eq!(stream.state(), AudioCaptureStreamState::Running);
    assert_eq!(stream.channels(), 2);
    assert_eq!(stream.capacity_frames(), 64);
    assert_eq!(stream.chunk_frames(), 16);

    // Negative control: concurrent stream and start_capture are rejected while active.
    assert!(
        audio.open_capture_stream(opts.clone()).is_err(),
        "second concurrent capture stream on same Audio must fail"
    );
    assert!(
        !audio.start_capture(&AudioCaptureOptions::new()),
        "start_capture must fail while capture stream holds single-owner guard"
    );

    // Push, read_chunk, read_frames negative controls, stop & drain.
    let frames: Vec<f32> = (0..20).flat_map(|_| [0.25_f32, -0.25_f32]).collect();
    assert_eq!(stream.push_frames(&frames), 20);
    let chunk = stream.read_chunk()?;
    assert_eq!(chunk.frames_read, 16);
    assert_eq!(chunk.frames.len(), 32);

    assert!(
        stream.read_frames(0).is_err(),
        "zero frame_count read must fail"
    );
    assert!(
        stream.read_frames(65).is_err(),
        "read past capacity must fail"
    );

    stream.stop();
    assert_eq!(stream.state(), AudioCaptureStreamState::Stopping);
    let tail = stream.read_frames(4)?;
    assert_eq!(tail.frames_read, 4);
    assert_eq!(stream.state(), AudioCaptureStreamState::Stopped);
    let stats = stream.stats();
    assert_eq!(stats.frames_received, 20);
    assert_eq!(stats.frames_read, 20);
    assert_eq!(stats.buffered_frames, 0);

    // Guard released after reaching Stopped; a new stream with cancellation now opens.
    let cancel = Arc::new(AtomicBool::new(false));
    let mut second = audio.open_capture_stream(opts.with_cancel(Arc::clone(&cancel)))?;
    cancel.store(true, Ordering::Release);
    assert!(
        second.read_chunk().is_err(),
        "cancelled stream read_chunk must fail"
    );
    assert_eq!(second.state(), AudioCaptureStreamState::Errored);
    second.dispose();
    assert_eq!(second.state(), AudioCaptureStreamState::Disposed);
    assert!(
        second.read_frames(1).is_err(),
        "disposed stream read_frames must fail"
    );

    // Disposed Audio rejects open_capture_stream.
    audio.dispose();
    assert!(
        audio
            .open_capture_stream(AudioCaptureStreamOptions::new())
            .is_err(),
        "disposed Audio must reject open_capture_stream"
    );
    Ok(())
}

#[test]
fn record_to_file_from_source_round_trips_and_enforces_errors() -> AudioTestResult {
    use crate::audio::capture::{CaptureBuffer, CaptureConfig, CaptureStats};
    use crate::audio::device::AudioHost;
    use crate::audio::recorder::AudioFrameSource;
    use crate::audio::recorder_types::{
        AudioRecordToFileOptions, AudioRecorderAction, AudioRecorderState,
    };
    use crate::audio::wav::decode_wav;
    use std::sync::atomic::Ordering;

    struct CancelAfterFirstChunk {
        served: bool,
        stopped: bool,
        cancel: Arc<AtomicBool>,
    }

    impl AudioFrameSource for CancelAfterFirstChunk {
        fn read_frames(&mut self, _max_frames: usize) -> Vec<f32> {
            if self.served {
                return Vec::new();
            }
            self.served = true;
            self.cancel.store(true, Ordering::Release);
            vec![0.5, -0.5, 0.25, -0.25]
        }

        fn stats(&self) -> CaptureStats {
            CaptureStats::default()
        }

        fn buffered_frames(&self) -> usize {
            usize::from(!self.served) * 2
        }

        fn stop(&mut self) {
            self.stopped = true;
        }

        fn is_stopped(&self) -> bool {
            self.stopped
        }
    }

    struct FailingMockHost;

    impl AudioHost for FailingMockHost {
        fn input_devices(&self) -> Result<Vec<cpal::Device>, AudioError> {
            Err(AudioError::DeviceUnavailable(
                "mock host has no input devices".to_string(),
            ))
        }

        fn output_devices(&self) -> Result<Vec<cpal::Device>, AudioError> {
            Err(AudioError::DeviceUnavailable(
                "mock host has no output devices".to_string(),
            ))
        }

        fn default_input_device(&self) -> Result<Option<cpal::Device>, AudioError> {
            Ok(None)
        }

        fn default_output_device(&self) -> Result<Option<cpal::Device>, AudioError> {
            Ok(None)
        }
    }

    let dir = tempfile::TempDir::new().map_err(|err| err.to_string())?;
    let wav_path = dir.path().join("recorded.wav");
    let mut audio = Audio::create(AudioSetupOptions::default())?;

    // Positive round-trip with bounded chunking.
    let mut source = CaptureBuffer::new(CaptureConfig {
        channels: 2,
        sample_rate: 48_000,
        capacity_frames: 256,
    });
    let samples: Vec<f32> = (0..64).flat_map(|_| [0.5_f32, -0.25_f32]).collect();
    assert_eq!(source.push_frames(&samples), 64);

    let options = AudioRecordToFileOptions {
        channels: 2,
        capacity_frames: Some(256),
        chunk_frames: 16,
        ..AudioRecordToFileOptions::default()
    };
    let stats = audio
        .record_to_file_from_source(&wav_path, options.clone(), &mut source)
        .map_err(|err| err.to_string())?;
    assert_eq!(stats.state, AudioRecorderState::Stopped);
    assert_eq!(stats.frames_written, 64);
    let decoded = decode_wav(&std::fs::read(&wav_path).map_err(|err| err.to_string())?)?;
    assert_eq!(decoded.channels, 2);
    assert_eq!(decoded.sample_rate, 48_000);
    assert_eq!(decoded.frames(), 64);

    // Negative control 1: single-owner capture conflict rejects record_to_file_from_source
    // and record_to_file before touching hardware or filesystem.
    let held_stream = audio.open_capture_stream(
        AudioCaptureStreamOptions::new()
            .with_channels(2)
            .with_capacity_frames(64)
            .with_chunk_frames(16),
    )?;
    let busy_path = dir.path().join("busy.wav");
    let mut dummy_source = CaptureBuffer::new(CaptureConfig {
        channels: 2,
        sample_rate: 48_000,
        capacity_frames: 64,
    });
    let Err(busy_err) =
        audio.record_to_file_from_source(&busy_path, options.clone(), &mut dummy_source)
    else {
        return Err("recording while capture stream is active must fail".into());
    };
    assert_eq!(busy_err.context().action, AudioRecorderAction::Start);

    let Err(busy_hw_err) = audio.record_to_file(&busy_path, options.clone()) else {
        return Err("record_to_file while capture stream is active must fail".into());
    };
    assert_eq!(busy_hw_err.context().action, AudioRecorderAction::Start);
    assert!(
        !busy_path.exists(),
        "rejected recording must not create file"
    );
    drop(held_stream);

    // Negative control 2: invalid path rejected by both record_to_file and record_to_file_from_source.
    let Err(invalid_err) = audio.record_to_file("", options.clone()) else {
        return Err("empty path must fail record_to_file".into());
    };
    assert_eq!(invalid_err.context().action, AudioRecorderAction::Open);

    let Err(invalid_src_err) =
        audio.record_to_file_from_source("", options.clone(), &mut dummy_source)
    else {
        return Err("empty path must fail record_to_file_from_source".into());
    };
    assert_eq!(invalid_src_err.context().action, AudioRecorderAction::Open);

    // Negative control 3: mid-recording cancellation aborts and leaves no destination file.
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_path = dir.path().join("cancelled_mid.wav");
    let mut cancelling_source = CancelAfterFirstChunk {
        served: false,
        stopped: false,
        cancel: Arc::clone(&cancel_flag),
    };
    let cancel_opts = AudioRecordToFileOptions {
        channels: 2,
        capacity_frames: Some(64),
        chunk_frames: 16,
        start_options: None,
        cancel: Some(cancel_flag),
    };
    let converted = AudioCaptureStreamOptions::from(&cancel_opts);
    assert_eq!(converted.channels, 2);
    assert_eq!(converted.chunk_frames, 16);
    assert!(converted.cancel.is_some());

    let Err(cancel_err) =
        audio.record_to_file_from_source(&cancel_path, cancel_opts, &mut cancelling_source)
    else {
        return Err("cancelled recording must fail".into());
    };
    assert_eq!(cancel_err.context().action, AudioRecorderAction::Stop);
    assert!(
        cancelling_source.is_stopped(),
        "cancellation must stop the source"
    );
    assert!(
        !cancel_path.exists(),
        "cancelled recording must not publish destination file"
    );

    // Negative control 4: mock FailingHost fails cleanly in record_to_file_with_host
    // and deletes its temporary file without leaking the single-owner guard.
    let host_dir = tempfile::TempDir::new().map_err(|err| err.to_string())?;
    let host_path = host_dir.path().join("no_device.wav");
    let Err(host_err) =
        audio.record_to_file_with_host(FailingMockHost, &host_path, options.clone())
    else {
        return Err("FailingMockHost must fail record_to_file_with_host".into());
    };
    assert_eq!(host_err.context().action, AudioRecorderAction::Start);
    let host_entries: Vec<_> = std::fs::read_dir(host_dir.path())
        .map_err(|err| err.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|err| err.to_string())?;
    assert!(
        host_entries.is_empty(),
        "failed device open must clean up temporary file"
    );

    // Single-owner guard was released after host failure.
    let reopened = audio.open_capture_stream(AudioCaptureStreamOptions::new())?;
    drop(reopened);

    // Negative control 5: disposed Audio rejects record_to_file and record_to_file_from_source.
    audio.dispose();
    assert!(
        audio.record_to_file(&busy_path, options.clone()).is_err(),
        "disposed Audio must reject record_to_file"
    );
    assert!(
        audio
            .record_to_file_from_source(&busy_path, options, &mut dummy_source)
            .is_err(),
        "disposed Audio must reject record_to_file_from_source"
    );
    Ok(())
}

//! Behaviour tests for the audio recorder.
//!
//! `AudioRecorder` writes the frames of an `AudioFrameSource` to a 16-bit
//! WAV file, mirroring upstream `AudioRecorder`. It writes into a temporary
//! file beside the destination and renames that file to the destination only
//! when a stopped recording is complete.
//!
//! Each test records into its own temporary folder. The source is a
//! 2-channel, 48,000 Hz `CaptureBuffer`, except in A5, which uses a source
//! that returns a partial frame. No test opens a sound device.
#![cfg(feature = "audio")]

use std::ffi::OsString;
use std::path::Path;

use cellblit::audio::{
    AudioFrameSource, AudioRecordToFileOptions, AudioRecorder, AudioRecorderAction,
    AudioRecorderEvent, AudioRecorderState, CaptureBuffer, CaptureConfig, CaptureStats, decode_wav,
};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

/// A 2-channel, 48,000 Hz capture buffer that holds up to `capacity_frames`
/// frames.
fn stereo_capture(capacity_frames: usize) -> CaptureBuffer {
    CaptureBuffer::new(CaptureConfig {
        channels: CHANNELS,
        sample_rate: SAMPLE_RATE,
        capacity_frames,
    })
}

/// Recorder options for 2 channels, with the default capacity and chunk size.
fn stereo_options() -> AudioRecordToFileOptions {
    AudioRecordToFileOptions {
        channels: CHANNELS,
        ..AudioRecordToFileOptions::default()
    }
}

/// Poll until the recorder returns an event, at most 100 times.
fn poll_until_event(
    recorder: &mut AudioRecorder,
    source: &mut CaptureBuffer,
) -> Option<AudioRecorderEvent> {
    for _ in 0..100 {
        if let Some(event) = recorder.poll(source) {
            return Some(event);
        }
    }
    None
}

/// The names of the entries in `dir`, sorted.
fn folder_names(dir: &Path) -> std::io::Result<Vec<OsString>> {
    let mut names = std::fs::read_dir(dir)?
        .map(|entry| entry.map(|found| found.file_name()))
        .collect::<std::io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

/// A source that returns 3 samples once: one and a half frames for a
/// 2-channel recorder. After that it returns no samples.
#[derive(Default)]
struct PartialFrameSource {
    served: bool,
    stopped: bool,
}

impl AudioFrameSource for PartialFrameSource {
    fn read_frames(&mut self, _max_frames: usize) -> Vec<f32> {
        if self.served {
            return Vec::new();
        }
        self.served = true;
        vec![0.25, -0.25, 0.5]
    }

    fn stats(&self) -> CaptureStats {
        CaptureStats::default()
    }

    fn buffered_frames(&self) -> usize {
        // One whole frame is buffered until the samples are served.
        usize::from(!self.served)
    }

    fn stop(&mut self) {
        self.stopped = true;
    }

    fn is_stopped(&self) -> bool {
        self.stopped
    }
}

/// A1: the samples reach the file as upstream rounds them, and the header
/// describes the data.
#[test]
fn a_recording_round_trips_through_wav() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    let mut recorder = AudioRecorder::create(&path, SAMPLE_RATE, stereo_options())?;

    let pushed = source.push_frames(&[0.5, -0.5, 1.5, -1.0, 0.0, 0.25]);
    assert_eq!(pushed, 3);
    assert!(recorder.poll(&mut source).is_none());
    recorder.stop(&mut source);
    let event = poll_until_event(&mut recorder, &mut source);
    assert!(
        matches!(event, Some(AudioRecorderEvent::Stopped)),
        "the recording ended with {event:?}"
    );

    let bytes = std::fs::read(path)?;
    let sound = decode_wav(&bytes)?;
    assert_eq!(sound.channels, 2);
    assert_eq!(sound.sample_rate, 48_000);
    assert_eq!(sound.frames(), 3);

    let data = bytes.get(44..).ok_or("no data after the header")?;
    let pcm: Vec<i16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    assert_eq!(pcm, [16_384, -16_383, 32_767, -32_767, 0, 8_192]);

    let riff_size: [u8; 4] = bytes.get(4..8).ok_or("no RIFF size field")?.try_into()?;
    let data_size = u32::try_from(data.len())?;
    assert_eq!(data_size, 12);
    assert_eq!(u32::from_le_bytes(riff_size), data_size + 36);
    Ok(())
}

/// A2: the recorder reaches `Stopped` once; a second stop and a dispose
/// change nothing.
#[test]
fn the_recorder_moves_through_its_states_once() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    let mut recorder = AudioRecorder::create(path, SAMPLE_RATE, stereo_options())?;
    assert_eq!(recorder.state(), AudioRecorderState::Recording);

    recorder.stop(&mut source);
    assert_eq!(recorder.state(), AudioRecorderState::Stopping);
    let event = poll_until_event(&mut recorder, &mut source);
    assert!(
        matches!(event, Some(AudioRecorderEvent::Stopped)),
        "the recording ended with {event:?}"
    );
    assert_eq!(recorder.state(), AudioRecorderState::Stopped);

    recorder.stop(&mut source);
    let late_event = recorder.poll(&mut source);
    assert!(late_event.is_none(), "a second event: {late_event:?}");
    let disposed = recorder.dispose();
    assert!(disposed.is_none(), "dispose after stop gave {disposed:?}");
    assert_eq!(recorder.state(), AudioRecorderState::Stopped);
    Ok(())
}

/// A3: the recorder's stats count the written frames and repeat the
/// source's capture counters.
#[test]
fn recorder_stats_follow_the_written_frames() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    let mut recorder = AudioRecorder::create(path, SAMPLE_RATE, stereo_options())?;

    // 480 frames of 2 samples each.
    assert_eq!(source.push_frames(&[0.125; 960]), 480);
    assert!(recorder.poll(&mut source).is_none());

    let stats = recorder.stats(&source);
    let capture = source.stats();
    assert_eq!(capture.frames_read, 480);
    assert_eq!(stats.frames_written, 480);
    assert_eq!(stats.data_bytes_written, 1_920);
    assert!((stats.duration_ms - 10.0).abs() < 1e-9);
    assert_eq!(stats.frames_received, capture.frames_captured);
    assert_eq!(stats.frames_read, capture.frames_read);
    assert_eq!(stats.frames_dropped, capture.frames_dropped);
    assert_eq!(stats.buffered_frames, source.buffered_frames());
    assert!(stats.buffered_duration_ms.abs() < f64::EPSILON);
    assert_eq!(stats.sample_rate, SAMPLE_RATE);
    assert_eq!(stats.channels, CHANNELS);
    assert_eq!(stats.state, AudioRecorderState::Recording);
    Ok(())
}

/// A4: a frame the capture dropped fails the recording and leaves no file.
#[test]
fn a_dropped_frame_fails_the_recording() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(4);
    let mut recorder = AudioRecorder::create(path, SAMPLE_RATE, stereo_options())?;

    // 6 frames offered to a 4-frame capture: 2 are dropped.
    assert_eq!(source.push_frames(&[0.25; 12]), 4);
    assert_eq!(source.stats().frames_dropped, 2);

    let Some(AudioRecorderEvent::Error(error)) = recorder.poll(&mut source) else {
        return Err("a dropped frame gave no error event".into());
    };
    assert_eq!(error.context().action, AudioRecorderAction::Stats);
    assert_eq!(error.message(), "Audio recorder capture dropped frames");
    assert_eq!(recorder.state(), AudioRecorderState::Errored);
    let names = folder_names(dir.path())?;
    assert!(names.is_empty(), "the folder still holds {names:?}");
    Ok(())
}

/// A5: a read that ends inside a frame fails the recording and leaves no
/// file.
#[test]
fn a_partial_frame_fails_the_recording() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = PartialFrameSource::default();
    let mut recorder = AudioRecorder::create(path, SAMPLE_RATE, stereo_options())?;

    let Some(AudioRecorderEvent::Error(error)) = recorder.poll(&mut source) else {
        return Err("the poll of a partial frame gave no error event".into());
    };
    assert_eq!(error.context().action, AudioRecorderAction::Read);
    assert_eq!(recorder.state(), AudioRecorderState::Errored);
    let names = folder_names(dir.path())?;
    assert!(names.is_empty(), "the folder still holds {names:?}");
    Ok(())
}

/// A6: dispose during a recording deletes the temporary file, once.
#[test]
fn dispose_while_recording_removes_the_file() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    let mut recorder = AudioRecorder::create(path, SAMPLE_RATE, stereo_options())?;

    assert_eq!(source.push_frames(&[0.25; 20]), 10);
    assert!(recorder.poll(&mut source).is_none());
    // The temporary file exists before the dispose.
    assert_eq!(folder_names(dir.path())?.len(), 1);

    let first = recorder.dispose();
    assert!(
        matches!(first, Some(AudioRecorderEvent::Disposed)),
        "the first dispose gave {first:?}"
    );
    let second = recorder.dispose();
    assert!(second.is_none(), "the second dispose gave {second:?}");
    assert_eq!(recorder.state(), AudioRecorderState::Disposed);
    let names = folder_names(dir.path())?;
    assert!(names.is_empty(), "the folder still holds {names:?}");
    Ok(())
}

/// A7: while recording, the folder holds only the temporary file; after the
/// stop, only the destination.
#[test]
fn the_file_appears_only_when_published() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    let mut recorder = AudioRecorder::create(&path, SAMPLE_RATE, stereo_options())?;

    assert_eq!(source.push_frames(&[0.25; 20]), 10);
    assert!(recorder.poll(&mut source).is_none());
    let while_recording = folder_names(dir.path())?;
    assert_eq!(while_recording.len(), 1, "{while_recording:?}");
    assert!(!while_recording.contains(&OsString::from("take.wav")));
    assert!(!path.exists());

    recorder.stop(&mut source);
    let event = poll_until_event(&mut recorder, &mut source);
    assert!(
        matches!(event, Some(AudioRecorderEvent::Stopped)),
        "the recording ended with {event:?}"
    );
    let published = folder_names(dir.path())?;
    assert_eq!(published, [OsString::from("take.wav")]);
    Ok(())
}

/// A8: a source that stops without a recorder stop fails the recording.
#[test]
fn capture_that_ends_without_stop_fails() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    let mut recorder = AudioRecorder::create(path, SAMPLE_RATE, stereo_options())?;

    source.stop();
    let Some(AudioRecorderEvent::Error(error)) = recorder.poll(&mut source) else {
        return Err("the poll of a stopped source gave no error event".into());
    };
    assert_eq!(error.context().action, AudioRecorderAction::Stop);
    assert_eq!(error.message(), "Audio capture stopped unexpectedly");
    let names = folder_names(dir.path())?;
    assert!(names.is_empty(), "the folder still holds {names:?}");
    Ok(())
}

/// A9: bad options and an unusable path fail `create`, and no file is made.
#[test]
fn bad_options_are_rejected_before_any_file() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let nul_path = dir.path().join("ta\0ke.wav");
    let three_path = dir.path().join("three.wav");
    let chunk_path = dir.path().join("chunk.wav");
    let missing_path = dir.path().join("missing").join("take.wav");
    let three_channels = AudioRecordToFileOptions {
        channels: 3,
        ..AudioRecordToFileOptions::default()
    };
    let chunk_above_capacity = AudioRecordToFileOptions {
        capacity_frames: Some(1_024),
        chunk_frames: 2_048,
        ..stereo_options()
    };

    // Every result stays alive until the folder is listed, so a recorder
    // that was wrongly created still holds its temporary file there.
    let empty = AudioRecorder::create("", SAMPLE_RATE, stereo_options());
    let nul = AudioRecorder::create(nul_path, SAMPLE_RATE, stereo_options());
    let three = AudioRecorder::create(three_path, SAMPLE_RATE, three_channels);
    let chunk = AudioRecorder::create(chunk_path, SAMPLE_RATE, chunk_above_capacity);
    let missing = AudioRecorder::create(missing_path, SAMPLE_RATE, stereo_options());

    let names = folder_names(dir.path())?;
    assert!(names.is_empty(), "rejected options left {names:?}");
    assert!(empty.is_err(), "an empty path was accepted");
    assert!(nul.is_err(), "a path with a NUL byte was accepted");
    assert!(three.is_err(), "3 channels were accepted");
    assert!(chunk.is_err(), "a chunk above capacity was accepted");
    let Err(missing_error) = &missing else {
        return Err("a path in a missing folder was accepted".into());
    };
    assert_eq!(missing_error.context().action, AudioRecorderAction::Open);
    Ok(())
}

/// A10: frames buffered when the recorder stops still reach the file.
#[test]
fn frames_buffered_at_stop_reach_the_file() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let path = dir.path().join("take.wav");
    let mut source = stereo_capture(48_000);
    // Chunks of 32 frames: the 100 frames take four polls to drain.
    let options = AudioRecordToFileOptions {
        chunk_frames: 32,
        ..stereo_options()
    };
    let mut recorder = AudioRecorder::create(&path, SAMPLE_RATE, options)?;

    assert_eq!(source.push_frames(&[0.25; 200]), 100);
    recorder.stop(&mut source);
    let event = poll_until_event(&mut recorder, &mut source);
    assert!(
        matches!(event, Some(AudioRecorderEvent::Stopped)),
        "the recording ended with {event:?}"
    );

    let sound = decode_wav(&std::fs::read(path)?)?;
    assert_eq!(sound.channels, 2);
    assert_eq!(sound.frames(), 100);
    assert_eq!(recorder.stats(&source).frames_written, 100);
    Ok(())
}

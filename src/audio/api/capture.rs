//! Device listing, device selection, and capture on the [`Audio`] handle.
//!
//! The capture ring is a [`CaptureBuffer`] that [`Audio`] owns. A cpal input
//! device feeds it from a [`CaptureSession`] thread, so the handle stays
//! `Send` and `Sync`. Upstream resamples capture to the engine rate; nothing
//! here resamples, so the device runs at the engine rate when it supports it
//! and at its default rate otherwise, and [`AudioCaptureStats::sample_rate`]
//! reports the rate the device delivers.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::contracts::{AudioCaptureOptions, AudioCaptureReadResult, AudioCaptureStats};
use super::{Audio, AudioAction, AudioEvent, STATUS_DEVICE, STATUS_INVALID, STATUS_NOT_FOUND};
use crate::audio::capture::{CaptureBuffer, CaptureConfig};
use crate::audio::capture_stream::{AudioCaptureStream, AudioCaptureStreamOptions};
use crate::audio::device::{
    self, AudioCaptureDevice, AudioHost, AudioPlaybackDevice, CaptureSession, DeviceOpenOptions,
};
use crate::audio::recorder::{AudioFrameSource, AudioRecorder};
use crate::audio::recorder_types::{
    AudioRecordToFileOptions, AudioRecorderAction, AudioRecorderError, AudioRecorderEvent,
    AudioRecorderState, AudioRecorderStats,
};
use crate::audio::{AudioError, MAX_PCM_SAMPLES};

/// Poll interval while driving a hardware capture session in
/// [`Audio::record_to_file_with_host`].
const RECORD_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// RAII lease over [`Audio::capture_owner`] ensuring single-owner capture is
/// always released when an operation finishes or fails.
struct CaptureOwnerLease {
    guard: Arc<AtomicBool>,
}

impl CaptureOwnerLease {
    fn try_acquire(guard: &Arc<AtomicBool>) -> Option<Self> {
        guard
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self {
                guard: Arc::clone(guard),
            })
    }
}

impl Drop for CaptureOwnerLease {
    fn drop(&mut self) {
        self.guard.store(false, Ordering::Release);
    }
}

/// The capture ring and the device feeding it.
///
/// The ring outlives the device, so frames captured before a stop stay
/// readable until the next start replaces the ring.
pub(super) struct CaptureState {
    buffer: Arc<Mutex<CaptureBuffer>>,
    /// The running device, or `None` once stopped.
    session: Option<CaptureSession>,
    channels: u16,
    capacity_frames: usize,
    sample_rate: u32,
    /// Whether `CaptureStarted` fired without a matching `CaptureStopped`.
    started: bool,
    /// Whether this state currently holds [`Audio::capture_owner`].
    owns_guard: bool,
}

impl Audio {
    /// List the host's output devices. `None` if the handle is disposed or
    /// the host cannot enumerate devices; both are reported.
    pub fn list_playback_devices(&mut self) -> Option<Vec<AudioPlaybackDevice>> {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::ListPlaybackDevices);
            return None;
        }
        match device::list_playback_devices(&device::CpalHost) {
            Ok(devices) => Some(devices),
            Err(error) => {
                self.report(
                    &error,
                    AudioAction::ListPlaybackDevices,
                    Some(STATUS_DEVICE),
                );
                None
            }
        }
    }

    /// Select the output device at `index` in [`Audio::list_playback_devices`].
    ///
    /// Selection fails while the mixer runs, and for an index past the end of
    /// a fresh device list. [`Audio`] opens no output device itself; pass
    /// [`Audio::playback_device_selection`] to
    /// [`crate::audio::device::start_playback_with`].
    pub fn select_playback_device(&mut self, index: u32) -> bool {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::SelectPlaybackDevice);
            return false;
        }
        if self.is_mixer_started() {
            self.report_status(AudioAction::SelectPlaybackDevice, Some(STATUS_INVALID));
            return false;
        }
        match device::list_playback_devices(&device::CpalHost) {
            Ok(devices) if devices.iter().any(|device| device.index == index) => {
                self.playback_device = Some(index);
                true
            }
            Ok(_) => {
                self.report_status(AudioAction::SelectPlaybackDevice, Some(STATUS_NOT_FOUND));
                false
            }
            Err(error) => {
                self.report(
                    &error,
                    AudioAction::SelectPlaybackDevice,
                    Some(STATUS_DEVICE),
                );
                false
            }
        }
    }

    /// Return to the host's default output device.
    pub fn clear_playback_device_selection(&mut self) {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::ClearPlaybackDeviceSelection);
            return;
        }
        self.playback_device = None;
    }

    /// The selected output device index, or `None` for the host default.
    #[must_use]
    pub const fn playback_device_selection(&self) -> Option<u32> {
        self.playback_device
    }

    /// List the host's input devices. `None` if the handle is disposed or
    /// the host cannot enumerate devices; both are reported.
    pub fn list_capture_devices(&mut self) -> Option<Vec<AudioCaptureDevice>> {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::ListCaptureDevices);
            return None;
        }
        match device::list_capture_devices(&device::CpalHost) {
            Ok(devices) => Some(devices),
            Err(error) => {
                self.report(&error, AudioAction::ListCaptureDevices, Some(STATUS_DEVICE));
                None
            }
        }
    }

    /// Select the input device at `index` in [`Audio::list_capture_devices`]
    /// for the next [`Audio::start_capture`].
    ///
    /// Selection fails while a capture device is open, and for an index past
    /// the end of a fresh device list. The index is resolved against the
    /// host's list when capture starts.
    pub fn select_capture_device(&mut self, index: u32) -> bool {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::SelectCaptureDevice);
            return false;
        }
        if self.capture_device_open() {
            self.report_status(AudioAction::SelectCaptureDevice, Some(STATUS_INVALID));
            return false;
        }
        match device::list_capture_devices(&device::CpalHost) {
            Ok(devices) if devices.iter().any(|device| device.index == index) => {
                self.capture_device = Some(index);
                true
            }
            Ok(_) => {
                self.report_status(AudioAction::SelectCaptureDevice, Some(STATUS_NOT_FOUND));
                false
            }
            Err(error) => {
                self.report(
                    &error,
                    AudioAction::SelectCaptureDevice,
                    Some(STATUS_DEVICE),
                );
                false
            }
        }
    }

    /// Return to the host's default input device.
    pub fn clear_capture_device_selection(&mut self) {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::ClearCaptureDeviceSelection);
            return;
        }
        self.capture_device = None;
    }

    /// The selected input device index, or `None` for the host default.
    #[must_use]
    pub const fn capture_device_selection(&self) -> Option<u32> {
        self.capture_device
    }

    /// Open the selected input device into a fresh capture ring, and emit
    /// [`AudioEvent::CaptureStarted`].
    ///
    /// While capture runs, a call whose given fields match the running
    /// configuration returns `true` and changes nothing; any other call is a
    /// reported failure. Zero channels, zero capacity, a ring past the sample
    /// budget, and a device that cannot open are reported failures. The
    /// previous ring stays readable when a start fails.
    pub fn start_capture(&mut self, options: &AudioCaptureOptions) -> bool {
        let channels = options.channels.unwrap_or(1);
        let default_capacity = usize::try_from(self.sample_rate).unwrap_or(usize::MAX);
        let capacity_frames = options.capacity_frames.unwrap_or(default_capacity);
        if channels == 0
            || capacity_frames == 0
            || capacity_frames > MAX_PCM_SAMPLES / usize::from(channels)
        {
            self.report_status(AudioAction::StartCapture, Some(STATUS_INVALID));
            return false;
        }
        if self.poll_capture_active() {
            let matches = self.capture.as_ref().is_some_and(|state| {
                options
                    .channels
                    .is_none_or(|wanted| wanted == state.channels)
                    && options
                        .capacity_frames
                        .is_none_or(|wanted| wanted == state.capacity_frames)
                    && options.start_options.is_none()
            });
            if !matches {
                let error = crate::audio::AudioError::Backend(
                    "Audio capture is already running with a different configuration".to_string(),
                );
                self.report(&error, AudioAction::StartCapture, None);
            }
            return matches;
        }
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::StartCapture);
            return false;
        }
        if self
            .capture_owner
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            let error = AudioError::Backend(
                "Audio capture is already active: single-owner capture guard is held".to_string(),
            );
            self.report(&error, AudioAction::StartCapture, None);
            return false;
        }

        // A device that stopped on its own is still open; release it first.
        if let Some(mut session) = self.capture.as_mut().and_then(|state| state.session.take()) {
            session.stop();
        }
        let buffer = Arc::new(Mutex::new(CaptureBuffer::new(CaptureConfig {
            channels,
            sample_rate: self.sample_rate,
            capacity_frames,
        })));
        let open = DeviceOpenOptions::new()
            .with_device_index(self.capture_device)
            .with_sample_rate(self.sample_rate)
            .with_channels(channels)
            .with_start_options(options.start_options.unwrap_or_default());
        match device::spawn_capture(device::CpalHost, Arc::clone(&buffer), &open) {
            Ok(session) => {
                self.capture = Some(CaptureState {
                    buffer,
                    sample_rate: session.sample_rate(),
                    session: Some(session),
                    channels,
                    capacity_frames,
                    started: true,
                    owns_guard: true,
                });
                self.emit(AudioEvent::CaptureStarted);
                true
            }
            Err(error) => {
                self.capture_owner.store(false, Ordering::Release);
                self.report(&error, AudioAction::StartCapture, Some(STATUS_DEVICE));
                false
            }
        }
    }

    /// Whether capture is currently running.
    ///
    /// Pure read-only check. Call [`poll_capture_active`](Self::poll_capture_active)
    /// to reconcile a capture device that stopped on its own and emit
    /// [`AudioEvent::CaptureStopped`].
    #[must_use]
    pub fn is_capturing(&self) -> bool {
        self.capture.as_ref().is_some_and(|state| {
            state.started
                && state
                    .session
                    .as_ref()
                    .is_some_and(CaptureSession::is_running)
        })
    }

    /// Poll whether capture is running, reconciling a device that went away
    /// since the last check by releasing the capture owner guard and emitting
    /// [`AudioEvent::CaptureStopped`] once.
    pub fn poll_capture_active(&mut self) -> bool {
        let Some(state) = self.capture.as_mut() else {
            return false;
        };
        if !state.started {
            return false;
        }
        if state
            .session
            .as_ref()
            .is_some_and(CaptureSession::is_running)
        {
            return true;
        }
        state.started = false;
        if state.owns_guard {
            state.owns_guard = false;
            self.capture_owner.store(false, Ordering::Release);
        }
        self.emit(AudioEvent::CaptureStopped);
        false
    }

    /// Read up to `frame_count` captured frames. Reads keep draining after
    /// [`Audio::stop_capture`].
    ///
    /// No capture ring, zero frames, and a request past the ring capacity are
    /// reported failures.
    pub fn read_capture_frames(&mut self, frame_count: usize) -> Option<AudioCaptureReadResult> {
        if frame_count == 0 {
            self.report_status(AudioAction::ReadCaptureFrames, Some(STATUS_INVALID));
            return None;
        }
        let Some(state) = self.capture.as_ref() else {
            self.report_status(AudioAction::ReadCaptureFrames, Some(STATUS_NOT_FOUND));
            return None;
        };
        if frame_count > state.capacity_frames {
            self.report_status(AudioAction::ReadCaptureFrames, Some(STATUS_INVALID));
            return None;
        }
        let (frames, frames_read) = state
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .read_frames(frame_count);
        Some(AudioCaptureReadResult {
            frames,
            frames_read,
        })
    }

    /// Capture ring counters. `None`, reported, if the handle is disposed or
    /// capture never started.
    #[must_use]
    pub fn capture_stats(&self) -> Option<AudioCaptureStats> {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::GetCaptureStats);
            return None;
        }
        let Some(state) = self.capture.as_ref() else {
            self.report_status(AudioAction::GetCaptureStats, Some(STATUS_NOT_FOUND));
            return None;
        };
        let (stats, buffered_frames) = {
            let buffer = state.buffer.lock().unwrap_or_else(PoisonError::into_inner);
            (buffer.stats(), buffer.buffered_frames())
        };
        Some(AudioCaptureStats {
            sample_rate: state.sample_rate,
            channels: state.channels,
            capacity_frames: state.capacity_frames,
            buffered_frames,
            frames_received: stats.frames_captured + stats.frames_dropped,
            frames_read: stats.frames_read,
            frames_dropped: stats.frames_dropped,
        })
    }

    /// Close the capture device and emit [`AudioEvent::CaptureStopped`] if
    /// capture had started. Buffered frames stay readable. Stopping with no
    /// open device succeeds and emits nothing.
    pub fn stop_capture(&mut self) -> bool {
        let Some(state) = self.capture.as_mut() else {
            return true;
        };
        let Some(mut session) = state.session.take() else {
            return true;
        };
        session.stop();
        let mut guard = state.buffer.lock().unwrap_or_else(PoisonError::into_inner);
        guard.stop();
        drop(guard);
        if state.owns_guard {
            state.owns_guard = false;
            self.capture_owner.store(false, Ordering::Release);
        }
        let was_started = std::mem::replace(&mut state.started, false);
        if was_started {
            self.emit(AudioEvent::CaptureStopped);
        }
        true
    }

    /// Open a bounded [`AudioCaptureStream`] guarded by this handle's
    /// single-owner active capture lock.
    ///
    /// Only one capture stream or recording can be active on an [`Audio`]
    /// handle at a time. Stopping and draining, disposing, or dropping the
    /// returned stream releases ownership so a subsequent capture can start.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Backend`] when the handle is disposed, when
    /// another capture is already active on this handle, or when `options`
    /// fails validation or is already cancelled.
    pub fn open_capture_stream(
        &mut self,
        options: AudioCaptureStreamOptions,
    ) -> Result<AudioCaptureStream, AudioError> {
        if self.engine.is_none() {
            return Err(self.report_unavailable(AudioAction::StartCapture));
        }
        if self.poll_capture_active() {
            let error = AudioError::Backend(
                "Audio capture is already active: single-owner capture guard is held".to_string(),
            );
            self.report(&error, AudioAction::StartCapture, None);
            return Err(error);
        }
        AudioCaptureStream::open(self.sample_rate, options, Arc::clone(&self.capture_owner))
            .inspect_err(|error| self.report(error, AudioAction::StartCapture, None))
    }

    /// Record captured audio from the host input device to a 16-bit PCM WAV
    /// file at `path`, driving [`AudioRecorder`] with bounded buffering and
    /// cancellation support.
    ///
    /// # Errors
    ///
    /// Returns [`AudioRecorderError`] when the handle is disposed, when
    /// another capture is already active, when `path` or `options` is invalid,
    /// when `options.cancel` is raised, when the input device cannot open, or
    /// when writing, finalizing, or publishing the WAV file fails.
    pub fn record_to_file(
        &mut self,
        path: impl Into<PathBuf>,
        options: AudioRecordToFileOptions,
    ) -> Result<AudioRecorderStats, AudioRecorderError> {
        self.record_to_file_with_host(device::CpalHost, path, options)
    }

    /// Record captured audio using a caller-supplied [`AudioHost`]
    /// implementation, driving [`AudioRecorder`] to `path` with bounded
    /// buffering and cancellation support.
    ///
    /// Passing a mock [`AudioHost`] tests device-open failures and cleanup
    /// deterministically without opening real hardware.
    ///
    /// # Errors
    ///
    /// Returns [`AudioRecorderError`] when the handle is disposed, when
    /// another capture is already active, when `path` or `options` is invalid,
    /// when `options.cancel` is raised, when `host` fails to open capture, or
    /// when writing, finalizing, or publishing the WAV file fails.
    pub fn record_to_file_with_host<H>(
        &mut self,
        host: H,
        path: impl Into<PathBuf>,
        options: AudioRecordToFileOptions,
    ) -> Result<AudioRecorderStats, AudioRecorderError>
    where
        H: AudioHost + Send + 'static,
    {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::StartCapture);
            return Err(AudioRecorderError::new(
                AudioRecorderAction::Open,
                "Audio engine unavailable during recordToFile",
            ));
        }
        let active = self.poll_capture_active();
        let Some(lease) = (!active)
            .then(|| CaptureOwnerLease::try_acquire(&self.capture_owner))
            .flatten()
        else {
            let error = AudioError::Backend(
                "Audio capture is already active: single-owner capture guard is held".to_string(),
            );
            self.report(&error, AudioAction::StartCapture, None);
            return Err(AudioRecorderError::new(
                AudioRecorderAction::Start,
                "Audio capture is already active",
            ));
        };

        let channels = options.channels;
        let default_capacity = usize::try_from(self.sample_rate).unwrap_or(usize::MAX);
        let capacity_frames = options.capacity_frames.unwrap_or(default_capacity);
        let start_options = options.start_options.unwrap_or_default();

        let mut recorder = AudioRecorder::create(path, self.sample_rate, options)?;
        let buffer = Arc::new(Mutex::new(CaptureBuffer::new(CaptureConfig {
            channels,
            sample_rate: self.sample_rate,
            capacity_frames,
        })));
        let open = DeviceOpenOptions::new()
            .with_device_index(self.capture_device)
            .with_sample_rate(self.sample_rate)
            .with_channels(channels)
            .with_start_options(start_options);

        let mut session = match device::spawn_capture(host, Arc::clone(&buffer), &open) {
            Ok(session) => session,
            Err(error) => {
                if let Some(_disposed) = recorder.dispose() {}
                self.report(&error, AudioAction::StartCapture, Some(STATUS_DEVICE));
                drop(lease);
                return Err(AudioRecorderError::new(
                    AudioRecorderAction::Start,
                    &error.to_string(),
                ));
            }
        };

        loop {
            if !session.is_running() {
                let mut guard = buffer.lock().unwrap_or_else(PoisonError::into_inner);
                guard.stop();
                drop(guard);
            }
            let mut guard = buffer.lock().unwrap_or_else(PoisonError::into_inner);
            let outcome = recorder.poll(&mut *guard).map(|event| match event {
                AudioRecorderEvent::Stopped => Ok(recorder.stats(&*guard)),
                AudioRecorderEvent::Error(error) => Err(error),
                AudioRecorderEvent::Disposed => Err(AudioRecorderError::new(
                    AudioRecorderAction::Destroy,
                    "Audio recorder was disposed before completion",
                )),
            });
            drop(guard);

            if let Some(done) = outcome {
                session.stop();
                drop(lease);
                return done;
            }
            std::thread::sleep(RECORD_POLL_INTERVAL);
        }
    }

    /// Record frames from a caller-provided [`AudioFrameSource`] into a
    /// 16-bit PCM WAV file at `path`, driving [`AudioRecorder`] with bounded
    /// buffering, cancellation, and single-owner capture protection.
    ///
    /// Drains all frames from `source` in chunks of `options.chunk_frames`,
    /// stops the recorder cleanly once the source empties, and publishes the
    /// WAV file atomically. Intended for deterministic headless recording and
    /// in-memory testing without hardware audio devices.
    ///
    /// # Errors
    ///
    /// Returns [`AudioRecorderError`] when the handle is disposed, when
    /// another capture is already active on this handle, when `path` or
    /// `options` is invalid, when `options.cancel` is raised, when `source`
    /// drops frames or stops unexpectedly, or when file output fails.
    pub fn record_to_file_from_source<S: AudioFrameSource>(
        &mut self,
        path: impl Into<PathBuf>,
        options: AudioRecordToFileOptions,
        source: &mut S,
    ) -> Result<AudioRecorderStats, AudioRecorderError> {
        if self.engine.is_none() {
            self.report_unavailable(AudioAction::StartCapture);
            return Err(AudioRecorderError::new(
                AudioRecorderAction::Open,
                "Audio engine unavailable during recordToFile",
            ));
        }
        let active = self.poll_capture_active();
        let Some(lease) = (!active)
            .then(|| CaptureOwnerLease::try_acquire(&self.capture_owner))
            .flatten()
        else {
            let error = AudioError::Backend(
                "Audio capture is already active: single-owner capture guard is held".to_string(),
            );
            self.report(&error, AudioAction::StartCapture, None);
            return Err(AudioRecorderError::new(
                AudioRecorderAction::Start,
                "Audio capture is already active",
            ));
        };
        let mut recorder = AudioRecorder::create(path, self.sample_rate, options)?;
        let result = drive_recorder_to_completion(&mut recorder, source);
        drop(lease);
        result
    }

    fn capture_device_open(&self) -> bool {
        self.capture
            .as_ref()
            .is_some_and(|state| state.session.is_some())
    }
}

fn drive_recorder_to_completion<S: AudioFrameSource>(
    recorder: &mut AudioRecorder,
    source: &mut S,
) -> Result<AudioRecorderStats, AudioRecorderError> {
    loop {
        let before_written = recorder.stats(source).frames_written;
        if let Some(event) = recorder.poll(source) {
            return finish_recorder_event(event, recorder, source);
        }
        let after_written = recorder.stats(source).frames_written;
        if after_written == before_written {
            match recorder.state() {
                AudioRecorderState::Recording => {
                    recorder.stop(source);
                }
                AudioRecorderState::Stopping if !source.is_stopped() => {
                    if let Some(_disposed) = recorder.dispose() {}
                    return Err(AudioRecorderError::new(
                        AudioRecorderAction::Stop,
                        "Audio capture source did not stop when requested",
                    ));
                }
                _ => {}
            }
        }
    }
}

fn finish_recorder_event<S: AudioFrameSource>(
    event: AudioRecorderEvent,
    recorder: &AudioRecorder,
    source: &S,
) -> Result<AudioRecorderStats, AudioRecorderError> {
    match event {
        AudioRecorderEvent::Stopped => Ok(recorder.stats(source)),
        AudioRecorderEvent::Error(error) => Err(error),
        AudioRecorderEvent::Disposed => Err(AudioRecorderError::new(
            AudioRecorderAction::Destroy,
            "Audio recorder was disposed before completion",
        )),
    }
}

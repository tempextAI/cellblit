//! Thin cpal adapters between real devices and the pure audio core.
//!
//! This is the only file in the audio module that touches cpal. The
//! playback adapter pulls mixed frames out of a shared
//! [`AudioEngine`]; the capture adapter pushes device frames into a
//! shared [`CaptureBuffer`]. Both report failures as typed
//! [`AudioError`] values — no panics for missing devices or unsupported
//! configurations.
//!
//! Device enumeration mirrors upstream's `listPlaybackDevices` and
//! `listCaptureDevices`: each record carries the device's position in the
//! host's list, its name, and whether it is the host default. cpal 0.16 has
//! no stable device identifier, so a device is selected by that position and
//! the position is resolved against the host's list when the stream opens.
//!
//! A `cpal::Stream` is not `Send` on every platform. [`spawn_capture`] keeps
//! the stream on a thread of its own, so the [`CaptureSession`] it returns is
//! `Send` and `Sync` and can live inside a handle that is shared across
//! threads.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::AudioError;
use super::capture::CaptureBuffer;
use super::engine::AudioEngine;

/// A running playback stream. Playback stops when this is dropped.
pub struct PlaybackDevice {
    _stream: cpal::Stream,
    sample_rate: u32,
    channels: u16,
}

impl PlaybackDevice {
    /// Device sample rate in frames per second.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Device channel count.
    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels
    }
}

/// A running capture stream. Capture stops when this is dropped.
pub struct CaptureDevice {
    _stream: cpal::Stream,
    sample_rate: u32,
    channels: u16,
}

impl CaptureDevice {
    /// Device sample rate in frames per second.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Device channel count.
    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels
    }
}

/// One playback device, as upstream's `AudioPlaybackDevice` describes it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AudioPlaybackDevice {
    /// Position in the host's output device list; pass it to a selection.
    pub index: u32,
    /// Device name as the host reports it; empty when the host cannot name it.
    pub name: String,
    /// Whether this is the host's default output device.
    pub is_default: bool,
}

/// One capture device, as upstream's `AudioCaptureDevice` describes it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AudioCaptureDevice {
    /// Position in the host's input device list; pass it to a selection.
    pub index: u32,
    /// Device name as the host reports it; empty when the host cannot name it.
    pub name: String,
    /// Whether this is the host's default input device.
    pub is_default: bool,
}

/// The device start options that cpal can honor.
///
/// Upstream's `AudioStartOptions` also carries miniaudio device flags
/// (`periods`, `performanceProfile`, `shareMode`, the `no*` switches, and the
/// `wasapi*` and `alsa*` switches). cpal exposes none of them, so this record
/// keeps only the period size. A zero field means "use the backend default",
/// as it does in upstream's native options record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AudioStartOptions {
    /// Requested callback period in frames. Takes precedence over
    /// [`Self::period_size_in_milliseconds`].
    pub period_size_in_frames: u32,
    /// Requested callback period in milliseconds at the stream's sample rate.
    pub period_size_in_milliseconds: u32,
}

impl AudioStartOptions {
    /// Options that leave every choice to the backend.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            period_size_in_frames: 0,
            period_size_in_milliseconds: 0,
        }
    }

    /// Request a callback period in frames.
    #[must_use]
    pub const fn with_period_size_in_frames(mut self, frames: u32) -> Self {
        self.period_size_in_frames = frames;
        self
    }

    /// Request a callback period in milliseconds.
    #[must_use]
    pub const fn with_period_size_in_milliseconds(mut self, milliseconds: u32) -> Self {
        self.period_size_in_milliseconds = milliseconds;
        self
    }

    /// The cpal buffer size for these options at `sample_rate`, clamped to the
    /// range the device reports.
    fn buffer_size(
        self,
        sample_rate: u32,
        supported: &cpal::SupportedBufferSize,
    ) -> cpal::BufferSize {
        let frames = if self.period_size_in_frames > 0 {
            self.period_size_in_frames
        } else if self.period_size_in_milliseconds > 0 {
            // Round up, as upstream's millisecond-to-frame conversion does.
            let frames = (u64::from(self.period_size_in_milliseconds) * u64::from(sample_rate))
                .div_ceil(1_000);
            u32::try_from(frames).unwrap_or(u32::MAX)
        } else {
            return cpal::BufferSize::Default;
        };
        match supported {
            cpal::SupportedBufferSize::Range { min, max } => {
                cpal::BufferSize::Fixed(frames.max(*min).min(*max))
            }
            cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Fixed(frames),
        }
    }
}

/// Which device to open, and how.
///
/// `Default` opens the host's default device in its default configuration,
/// which is what [`start_playback`] and [`start_capture`] do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DeviceOpenOptions {
    /// Position in the host's device list; `None` opens the host default.
    pub device_index: Option<u32>,
    /// Preferred stream sample rate. Nothing resamples, so when the device
    /// cannot run at this rate the stream runs at the device default rate,
    /// which the returned device reports.
    pub sample_rate: Option<u32>,
    /// Preferred device channel count; the nearest supported count is used.
    pub channels: Option<u16>,
    /// Period-size options.
    pub start: AudioStartOptions,
}

/// The host operations used by the device adapters.
///
/// [`CpalHost`] implements this trait. Implement it in tests to report host
/// failures without opening a device.
pub trait AudioHost {
    /// Enumerate input devices in host order.
    fn input_devices(&self) -> Result<Vec<cpal::Device>, AudioError>;
    /// Enumerate output devices in host order.
    fn output_devices(&self) -> Result<Vec<cpal::Device>, AudioError>;
    /// Return the default input device, if the host has one.
    fn default_input_device(&self) -> Result<Option<cpal::Device>, AudioError>;
    /// Return the default output device, if the host has one.
    fn default_output_device(&self) -> Result<Option<cpal::Device>, AudioError>;
}

/// The real cpal host.
///
/// Constructing this value does not open or query the system host.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpalHost;

/// On Linux, install a process-wide no-op ALSA (`libasound`) error handler
/// before `cpal` probes audio devices so hosts without working audio hardware
/// do not write `ALSA lib ...` lines to stderr (upstream PR #2301 / `53434d05`).
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn silence_linux_alsa_errors() {
    use std::ffi::c_char;
    use std::sync::Once;

    type SndLibErrorHandler =
        unsafe extern "C" fn(*const c_char, libc::c_int, *const c_char, libc::c_int, *const c_char);
    type SndLibErrorSetHandler = unsafe extern "C" fn(Option<SndLibErrorHandler>) -> libc::c_int;

    unsafe extern "C" fn noop_alsa_error_handler(
        _file: *const c_char,
        _line: libc::c_int,
        _function: *const c_char,
        _err: libc::c_int,
        _fmt: *const c_char,
    ) {
    }

    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: `libasound.so.2` is opened with `RTLD_LAZY | RTLD_LOCAL` and
        // kept loaded (`RTLD_NODELETE` fallback: intentionally never closed so
        // the handler pointer stays valid if libasound was already linked).
        // `snd_lib_error_set_handler` takes a C function pointer with the exact
        // ALSA ABI signature; `noop_alsa_error_handler` ignores all arguments
        // and touches no memory.
        unsafe {
            let handle = libc::dlopen(
                c"libasound.so.2".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_LOCAL,
            );
            if handle.is_null() {
                return;
            }
            let sym = libc::dlsym(handle, c"snd_lib_error_set_handler".as_ptr());
            if !sym.is_null() {
                let set_handler: SndLibErrorSetHandler = std::mem::transmute(sym);
                let _ = set_handler(Some(noop_alsa_error_handler));
            }
        }
    });
}

#[cfg(not(target_os = "linux"))]
const fn silence_linux_alsa_errors() {}

impl AudioHost for CpalHost {
    fn input_devices(&self) -> Result<Vec<cpal::Device>, AudioError> {
        silence_linux_alsa_errors();
        cpal::default_host()
            .input_devices()
            .map(Iterator::collect)
            .map_err(|error| AudioError::Backend(format!("enumerate input devices: {error}")))
    }

    fn output_devices(&self) -> Result<Vec<cpal::Device>, AudioError> {
        silence_linux_alsa_errors();
        cpal::default_host()
            .output_devices()
            .map(Iterator::collect)
            .map_err(|error| AudioError::Backend(format!("enumerate output devices: {error}")))
    }

    fn default_input_device(&self) -> Result<Option<cpal::Device>, AudioError> {
        silence_linux_alsa_errors();
        Ok(cpal::default_host().default_input_device())
    }

    fn default_output_device(&self) -> Result<Option<cpal::Device>, AudioError> {
        silence_linux_alsa_errors();
        Ok(cpal::default_host().default_output_device())
    }
}

impl DeviceOpenOptions {
    /// Open the default device in its default configuration.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            device_index: None,
            sample_rate: None,
            channels: None,
            start: AudioStartOptions::new(),
        }
    }

    /// Open the device at `index` in the host's list, or the default for `None`.
    #[must_use]
    pub const fn with_device_index(mut self, index: Option<u32>) -> Self {
        self.device_index = index;
        self
    }

    /// Prefer a stream sample rate.
    #[must_use]
    pub const fn with_sample_rate(mut self, sample_rate: u32) -> Self {
        self.sample_rate = Some(sample_rate);
        self
    }

    /// Prefer a device channel count.
    #[must_use]
    pub const fn with_channels(mut self, channels: u16) -> Self {
        self.channels = Some(channels);
        self
    }

    /// Use these period-size options.
    #[must_use]
    pub const fn with_start_options(mut self, start: AudioStartOptions) -> Self {
        self.start = start;
        self
    }
}

/// List the host's output devices in host order.
///
/// # Errors
///
/// Returns [`AudioError::Backend`] when the host cannot enumerate devices.
pub fn list_playback_devices(
    host: &impl AudioHost,
) -> Result<Vec<AudioPlaybackDevice>, AudioError> {
    Ok(list_devices(host, Direction::Output)?
        .into_iter()
        .map(|(index, name, is_default)| AudioPlaybackDevice {
            index,
            name,
            is_default,
        })
        .collect())
}

/// List the host's input devices in host order.
///
/// # Errors
///
/// Returns [`AudioError::Backend`] when the host cannot enumerate devices.
pub fn list_capture_devices(host: &impl AudioHost) -> Result<Vec<AudioCaptureDevice>, AudioError> {
    Ok(list_devices(host, Direction::Input)?
        .into_iter()
        .map(|(index, name, is_default)| AudioCaptureDevice {
            index,
            name,
            is_default,
        })
        .collect())
}

/// Start playback on the default output device, pulling mixed frames
/// from `engine` in the device callback.
///
/// # Errors
///
/// Returns [`AudioError::DeviceUnavailable`] when there is no default
/// output device, and [`AudioError::Backend`] when the device rejects
/// its configuration or the stream cannot start.
pub fn start_playback(
    host: &impl AudioHost,
    engine: Arc<Mutex<AudioEngine>>,
) -> Result<PlaybackDevice, AudioError> {
    start_playback_with(host, engine, &DeviceOpenOptions::new())
}

/// Start playback on the device `options` selects, pulling mixed frames from
/// `engine` in the device callback.
///
/// # Errors
///
/// Returns [`AudioError::DeviceUnavailable`] when the selected device does
/// not exist, and [`AudioError::Backend`] when the device rejects its
/// configuration or the stream cannot start.
pub fn start_playback_with(
    host: &impl AudioHost,
    engine: Arc<Mutex<AudioEngine>>,
    options: &DeviceOpenOptions,
) -> Result<PlaybackDevice, AudioError> {
    let device = find_device(host, Direction::Output, options.device_index)?;
    let config = choose_config(host, Some(device.clone()), Direction::Output, options)?;
    let mut stream_config = config.config();
    stream_config.buffer_size = options
        .start
        .buffer_size(stream_config.sample_rate, config.buffer_size());
    let channels = stream_config.channels;
    let sample_rate = stream_config.sample_rate;

    let stream = device
        .build_output_stream(
            stream_config,
            move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                // A poisoned lock must not crash the audio thread; emit
                // silence instead.
                match engine.lock() {
                    Ok(mut engine) => {
                        engine.mix_into(data, channels);
                    }
                    Err(_) => data.fill(0.0),
                }
            },
            |_error| {
                // Device errors surface through the stream ending; the
                // interactive demos poll device state, not callbacks.
            },
            None,
        )
        .map_err(|error| AudioError::Backend(format!("build output stream: {error}")))?;
    stream
        .play()
        .map_err(|error| AudioError::Backend(format!("start output stream: {error}")))?;

    Ok(PlaybackDevice {
        _stream: stream,
        sample_rate,
        channels,
    })
}

/// Start capture on the default input device, pushing frames into
/// `buffer` from the device callback.
///
/// # Errors
///
/// Returns [`AudioError::DeviceUnavailable`] when there is no default
/// input device, and [`AudioError::Backend`] when the device rejects its
/// configuration or the stream cannot start.
pub fn start_capture(
    host: &impl AudioHost,
    buffer: Arc<Mutex<CaptureBuffer>>,
) -> Result<CaptureDevice, AudioError> {
    start_capture_with(host, buffer, &DeviceOpenOptions::new())
}

/// Start capture on the device `options` selects, pushing frames into
/// `buffer` from the device callback.
///
/// When the device channel count differs from the buffer's, each device
/// frame is averaged to mono and copied to every buffer channel.
///
/// # Errors
///
/// Returns [`AudioError::DeviceUnavailable`] when the selected device does
/// not exist, and [`AudioError::Backend`] when the device rejects its
/// configuration or the stream cannot start.
pub fn start_capture_with(
    host: &impl AudioHost,
    buffer: Arc<Mutex<CaptureBuffer>>,
    options: &DeviceOpenOptions,
) -> Result<CaptureDevice, AudioError> {
    open_capture(host, buffer, options, Arc::new(AtomicBool::new(false)))
}

/// A capture stream that runs on a thread of its own.
///
/// The thread owns the `cpal::Stream`, so this handle is `Send` and `Sync`
/// on every platform. Capture stops when [`CaptureSession::stop`] is called
/// or the session is dropped.
pub struct CaptureSession {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
}

impl fmt::Debug for CaptureSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaptureSession")
            .field("running", &self.is_running())
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

impl CaptureSession {
    /// Device sample rate in frames per second.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Device channel count.
    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Whether the device is still delivering frames. A device that the host
    /// reports as gone stops the session without a call to `stop`.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.thread.is_some() && self.running.load(Ordering::Acquire)
    }

    /// Stop the device and wait for its thread to finish. Idempotent.
    pub fn stop(&mut self) {
        // Dropping the sender wakes the thread, which then drops the stream.
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            // A panicked capture thread has already dropped its stream.
            if thread.join().is_err() {
                tracing::error!("audio capture thread panicked while stopping");
            }
        }
        self.running.store(false, Ordering::Release);
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start capture on a dedicated thread and return once the device is
/// running or has failed to open.
///
/// # Errors
///
/// Returns [`AudioError::DeviceUnavailable`] when the selected device does
/// not exist, and [`AudioError::Backend`] when the thread cannot start, the
/// device rejects its configuration, or the stream cannot start.
pub fn spawn_capture<H>(
    host: H,
    buffer: Arc<Mutex<CaptureBuffer>>,
    options: &DeviceOpenOptions,
) -> Result<CaptureSession, AudioError>
where
    H: AudioHost + Send + 'static,
{
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(u32, u16), AudioError>>(1);
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let running = Arc::new(AtomicBool::new(false));
    let thread_running = Arc::clone(&running);
    let thread_options = *options;

    let thread = std::thread::Builder::new()
        .name("opentui-audio-capture".to_string())
        .spawn(move || {
            match open_capture(&host, buffer, &thread_options, thread_running) {
                Ok(device) => {
                    if ready_tx
                        .send(Ok((device.sample_rate, device.channels)))
                        .is_err()
                    {
                        // The caller gave up before the device became ready.
                        return;
                    }
                    // Dropping the sender requests shutdown.
                    match stop_rx.recv() {
                        Ok(()) | Err(_) => {}
                    }
                    drop(device);
                }
                Err(error) => {
                    if ready_tx.send(Err(error)).is_err() {
                        // The caller gave up before the open failure could be reported.
                    }
                }
            }
        })
        .map_err(|error| AudioError::Backend(format!("start capture thread: {error}")))?;

    match ready_rx.recv() {
        Ok(Ok((sample_rate, channels))) => Ok(CaptureSession {
            stop: Some(stop_tx),
            thread: Some(thread),
            running,
            sample_rate,
            channels,
        }),
        Ok(Err(error)) => {
            if thread.join().is_err() {
                tracing::error!("audio capture thread panicked after open failure");
            }
            Err(error)
        }
        Err(_) => {
            if thread.join().is_err() {
                tracing::error!("audio capture thread panicked before it opened");
            }
            Err(AudioError::Backend(
                "capture thread ended before the device opened".to_string(),
            ))
        }
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Input,
    Output,
}

impl Direction {
    const fn name(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
        }
    }
}

fn host_devices(
    host: &impl AudioHost,
    direction: Direction,
) -> Result<Vec<cpal::Device>, AudioError> {
    match direction {
        Direction::Input => host.input_devices(),
        Direction::Output => host.output_devices(),
    }
}

fn default_device(
    host: &impl AudioHost,
    direction: Direction,
) -> Result<Option<cpal::Device>, AudioError> {
    match direction {
        Direction::Input => host.default_input_device(),
        Direction::Output => host.default_output_device(),
    }
}

/// `(index, name, is_default)` for every device in host order. cpal has no
/// device equality, so the default is the first device whose name matches
/// the default device's name.
fn list_devices(
    host: &impl AudioHost,
    direction: Direction,
) -> Result<Vec<(u32, String, bool)>, AudioError> {
    let default_name = default_device(host, direction)?
        .and_then(|device| device.description().ok().map(|desc| desc.name().to_owned()));
    let devices = host_devices(host, direction)?;
    let mut default_seen = false;
    let mut listed = Vec::with_capacity(devices.len());
    for (position, device) in devices.into_iter().enumerate() {
        let Ok(index) = u32::try_from(position) else {
            break;
        };
        let name = device
            .description()
            .map_or_default(|desc| desc.name().to_owned());
        let is_default = !default_seen && default_name.as_deref() == Some(name.as_str());
        default_seen |= is_default;
        listed.push((index, name, is_default));
    }
    Ok(listed)
}

fn find_device(
    host: &impl AudioHost,
    direction: Direction,
    index: Option<u32>,
) -> Result<cpal::Device, AudioError> {
    let Some(index) = index else {
        return default_device(host, direction)?.ok_or_else(|| {
            AudioError::DeviceUnavailable(format!("no default {} device", direction.name()))
        });
    };
    let position = usize::try_from(index).unwrap_or(usize::MAX);
    host_devices(host, direction)?
        .into_iter()
        .nth(position)
        .ok_or_else(|| {
            AudioError::DeviceUnavailable(format!(
                "no {} device at index {index}",
                direction.name()
            ))
        })
}

/// Pick an `f32` stream configuration.
///
/// With no preferred rate or channel count this is the device default, as
/// [`start_playback`] and [`start_capture`] have always used. Otherwise the
/// supported `f32` configuration at the preferred rate with the nearest
/// channel count wins, and the device default is the fallback.
fn choose_config(
    host: &impl AudioHost,
    device: Option<cpal::Device>,
    direction: Direction,
    options: &DeviceOpenOptions,
) -> Result<cpal::SupportedStreamConfig, AudioError> {
    let device = device.ok_or_else(|| {
        match direction {
            Direction::Input => host.default_input_device(),
            Direction::Output => host.default_output_device(),
        }
        .err()
        .unwrap_or_else(|| AudioError::DeviceUnavailable(format!("no {} device", direction.name())))
    })?;
    let default = match direction {
        Direction::Input => device.default_input_config(),
        Direction::Output => device.default_output_config(),
    }
    .map_err(|error| AudioError::Backend(format!("{} config: {error}", direction.name())))?;

    let chosen = if options.sample_rate.is_none() && options.channels.is_none() {
        default
    } else {
        let rate = options.sample_rate.unwrap_or_else(|| default.sample_rate());
        let channels = options.channels.unwrap_or_else(|| default.channels());
        let ranges: Vec<cpal::SupportedStreamConfigRange> = match direction {
            Direction::Input => device.supported_input_configs().map(Iterator::collect),
            Direction::Output => device.supported_output_configs().map(Iterator::collect),
        }
        .unwrap_or_default();
        ranges
            .into_iter()
            .filter(|range| range.sample_format() == cpal::SampleFormat::F32)
            .filter_map(|range| {
                let distance = range.channels().abs_diff(channels);
                range
                    .try_with_sample_rate(rate)
                    .map(|config| (distance, config))
            })
            .min_by_key(|(distance, _)| *distance)
            .map_or(default, |(_, config)| config)
    };

    if chosen.sample_format() != cpal::SampleFormat::F32 {
        return Err(AudioError::Backend(format!(
            "unsupported {} sample format {:?}",
            direction.name(),
            chosen.sample_format()
        )));
    }
    Ok(chosen)
}

/// Open and start a capture stream. `running` is set before the stream
/// starts and cleared when the host reports the device gone.
fn open_capture(
    host: &impl AudioHost,
    buffer: Arc<Mutex<CaptureBuffer>>,
    options: &DeviceOpenOptions,
    running: Arc<AtomicBool>,
) -> Result<CaptureDevice, AudioError> {
    let device = find_device(host, Direction::Input, options.device_index)?;
    let config = choose_config(host, Some(device.clone()), Direction::Input, options)?;
    let mut stream_config = config.config();
    stream_config.buffer_size = options
        .start
        .buffer_size(stream_config.sample_rate, config.buffer_size());
    let channels = stream_config.channels;
    let sample_rate = stream_config.sample_rate;
    let buffer_channels = buffer.lock().map_or(channels, |capture| capture.channels());
    let error_running = Arc::clone(&running);

    let stream = device
        .build_input_stream(
            stream_config,
            move |data: &[f32], _info: &cpal::InputCallbackInfo| {
                let Ok(mut capture) = buffer.lock() else {
                    return;
                };
                if buffer_channels == channels {
                    capture.push_frames(data);
                } else {
                    // Fold the device layout down to the buffer layout by
                    // averaging each device frame to mono per target
                    // channel.
                    let device_channels = usize::from(channels.max(1));
                    let target_channels = usize::from(buffer_channels.max(1));
                    let mut folded =
                        Vec::with_capacity(data.len() / device_channels * target_channels);
                    for frame in data.chunks_exact(device_channels) {
                        let mono = frame.iter().sum::<f32>() / device_channels as f32;
                        for _ in 0..target_channels {
                            folded.push(mono);
                        }
                    }
                    capture.push_frames(&folded);
                }
            },
            move |error| {
                // Only a vanished device ends capture; other backend errors
                // are transient.
                if error.kind() == cpal::ErrorKind::DeviceNotAvailable {
                    error_running.store(false, Ordering::Release);
                }
            },
            None,
        )
        .map_err(|error| AudioError::Backend(format!("build input stream: {error}")))?;
    running.store(true, Ordering::Release);
    if let Err(error) = stream.play() {
        running.store(false, Ordering::Release);
        return Err(AudioError::Backend(format!("start input stream: {error}")));
    }

    Ok(CaptureDevice {
        _stream: stream,
        sample_rate,
        channels,
    })
}

#[cfg(test)]
mod tests;

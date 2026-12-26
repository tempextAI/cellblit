//! Local MOV/MP4 H.264 decoding through application-supplied `FFmpeg` tools.
//!
//! The optional `video` feature never links, downloads, bundles, or builds a
//! decoder. An application supplies both executable paths and this module runs
//! them with fixed argument lists and no shell. Input accepts only an existing
//! local regular file after canonical path resolution.

use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

const MAX_PROBE_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_DIAGNOSTIC_BYTES: usize = 16 * 1024;
const MAX_PROCESS_DURATION: Duration = Duration::from_secs(30);
const VIDEO_TAIL_WINDOW: Duration = Duration::from_secs(2);
const MAX_VIDEO_SIDE: u32 = 16_384;
const MAX_VIDEO_PIXELS: u64 = 25_000_000;
const MAX_VIDEO_RGBA_BYTES: usize = 100 * 1024 * 1024;
#[cfg(feature = "audio")]
const MAX_AUDIO_OUTPUT_BYTES: usize = 48_000 * 2 * std::mem::size_of::<f32>();

/// Executable paths supplied by the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoBackendConfig {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl VideoBackendConfig {
    /// Create a backend configuration from explicit executable paths.
    #[must_use]
    pub fn new(ffmpeg: impl Into<PathBuf>, ffprobe: impl Into<PathBuf>) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
            ffprobe: ffprobe.into(),
        }
    }

    /// The configured `FFmpeg` executable.
    #[must_use]
    pub fn ffmpeg_path(&self) -> &Path {
        &self.ffmpeg
    }

    /// The configured `FFprobe` executable.
    #[must_use]
    pub fn ffprobe_path(&self) -> &Path {
        &self.ffprobe
    }
}

/// Metadata for the supported MOV/MP4 H.264/AAC media profile.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoMetadata {
    /// Visible frame width in pixels.
    pub width: u32,
    /// Visible frame height in pixels.
    pub height: u32,
    /// Source presentation rate.
    pub frames_per_second: f64,
    /// Media duration when `FFprobe` reports it.
    pub duration: Duration,
    /// Whether the source has an AAC audio stream.
    pub has_audio: bool,
}

/// One decoded, top-row-first RGBA frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Straight RGBA8 pixels.
    pub rgba: Vec<u8>,
}

/// PCM decoded from an optional AAC stream.
#[cfg(feature = "audio")]
#[derive(Clone, Debug, PartialEq)]
pub struct VideoAudioPacket {
    /// Interleaved stereo f32 PCM at 48 kHz.
    pub samples: Vec<f32>,
    /// Decoder output rate. It is always 48,000 Hz.
    pub sample_rate: u32,
    /// Decoder output channel count. It is always two.
    pub channels: u16,
}

/// Typed errors for local video validation, probing, and decoding.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum VideoError {
    /// The configured decoder executable is missing, not a regular file, or cannot start.
    DecoderUnavailable(String),
    /// The source names a URL, standard input, device, pipe, directory, or another unsupported input.
    UnsupportedInput(String),
    /// The requested source does not exist.
    InputNotFound(PathBuf),
    /// The local source could not be read or canonicalized.
    InputRead { path: PathBuf, message: String },
    /// `FFprobe` rejected the source or did not produce usable metadata.
    ProbeFailed(String),
    /// The container is not MOV or MP4.
    UnsupportedContainer(String),
    /// The source has no H.264 video stream.
    UnsupportedVideoCodec(String),
    /// The source has a non-AAC audio stream.
    UnsupportedAudioCodec(String),
    /// `FFmpeg` could not decode a requested video frame.
    DecodeFailed(String),
    /// A subprocess wrote beyond the bounded output contract.
    OutputLimit { stream: &'static str, limit: usize },
    /// `FFmpeg` did not produce one valid RGBA frame.
    FrameData(String),
    /// The decoder did not exit within the bounded subprocess duration.
    DecodeTimedOut(Duration),
    /// Audio was requested without an audio stream or backend.
    AudioUnavailable(String),
}

impl fmt::Display for VideoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DecoderUnavailable(detail) => write!(f, "video decoder unavailable: {detail}"),
            Self::UnsupportedInput(detail) => write!(f, "unsupported video input: {detail}"),
            Self::InputNotFound(path) => {
                write!(f, "video input does not exist: {}", path.display())
            }
            Self::InputRead { path, message } => {
                write!(f, "cannot read video input {}: {message}", path.display())
            }
            Self::ProbeFailed(detail) => write!(f, "video probe failed: {detail}"),
            Self::UnsupportedContainer(detail) => {
                write!(f, "unsupported video container: {detail}")
            }
            Self::UnsupportedVideoCodec(detail) => write!(f, "unsupported video codec: {detail}"),
            Self::UnsupportedAudioCodec(detail) => write!(f, "unsupported audio codec: {detail}"),
            Self::DecodeFailed(detail) => write!(f, "video decode failed: {detail}"),
            Self::OutputLimit { stream, limit } => {
                write!(f, "video decoder {stream} exceeded {limit} bytes")
            }
            Self::FrameData(detail) => write!(f, "invalid decoded video frame: {detail}"),
            Self::DecodeTimedOut(limit) => {
                write!(
                    f,
                    "video decoder did not exit within {} seconds",
                    limit.as_secs()
                )
            }
            Self::AudioUnavailable(detail) => write!(f, "video audio unavailable: {detail}"),
        }
    }
}

impl std::error::Error for VideoError {}

/// Open media that can supply RGBA frames at an explicit presentation time.
pub trait VideoDecoder: fmt::Debug + Send {
    /// Metadata captured while the source opened.
    fn metadata(&self) -> &VideoMetadata;

    /// Decode one frame near `position`.
    fn decode_frame(&mut self, position: Duration) -> Result<VideoFrame, VideoError>;

    /// Decode a bounded AAC PCM segment for the existing audio stream machine.
    #[cfg(feature = "audio")]
    fn decode_audio(
        &mut self,
        _position: Duration,
        _duration: Duration,
    ) -> Result<VideoAudioPacket, VideoError> {
        Err(VideoError::AudioUnavailable(
            "this decoder does not supply an audio stream".to_string(),
        ))
    }
}

/// `FFmpeg` subprocess decoder for the promised local MOV/MP4 H.264/AAC profile.
#[derive(Debug)]
pub struct FfmpegDecoder {
    config: VideoBackendConfig,
    source: PathBuf,
    media: ProbedVideo,
    last_frame_pts: Option<i64>,
}

#[derive(Debug)]
struct ProbedVideo {
    metadata: VideoMetadata,
    stream_index: u32,
    tail_start: Option<Duration>,
}

#[derive(Clone, Copy)]
enum FrameSeek {
    Position(Duration),
    Last(i64),
}

impl FfmpegDecoder {
    /// Validate, probe, and open one local media source.
    pub fn open(config: VideoBackendConfig, source: impl AsRef<Path>) -> Result<Self, VideoError> {
        let source = canonical_local_file(source.as_ref())?;
        ensure_executable(config.ffprobe_path())?;
        ensure_executable(config.ffmpeg_path())?;
        let media = probe(&config, &source)?;
        Ok(Self {
            config,
            source,
            media,
            last_frame_pts: None,
        })
    }

    /// Canonical source path used for every subprocess invocation.
    #[must_use]
    pub fn source(&self) -> &Path {
        &self.source
    }

    fn decode_frame_with_seek(&self, seek: FrameSeek) -> Result<Option<VideoFrame>, VideoError> {
        let mut command = Command::new(self.config.ffmpeg_path());
        command.args(["-nostdin", "-v", "error", "-protocol_whitelist", "file"]);
        match seek {
            FrameSeek::Position(position) => {
                command.arg("-ss").arg(format_timestamp(position));
            }
            FrameSeek::Last(_) => {
                command.arg("-copyts");
                if let Some(start) = self.media.tail_start {
                    // Keep frames before the seek target until the PTS filter runs.
                    command
                        .args(["-seek_timestamp", "1", "-noaccurate_seek", "-ss"])
                        .arg(format_timestamp(start));
                }
            }
        }
        command
            .arg("-i")
            .arg(&self.source)
            .arg("-map")
            .arg(format!("0:{}", self.media.stream_index))
            .arg("-an");
        if let FrameSeek::Last(pts) = seek {
            command.arg("-vf").arg(format!("trim=start_pts={pts}"));
        }
        command
            .arg("-frames:v")
            .arg("1")
            .arg("-f")
            .arg("rawvideo")
            .arg("-pix_fmt")
            .arg("rgba")
            .arg("pipe:1");
        let metadata = &self.media.metadata;
        let expected = rgba_len(metadata.width, metadata.height)?;
        let output = run_bounded(command, expected, MAX_DIAGNOSTIC_BYTES)?;
        if !output.status.success() {
            return Err(VideoError::DecodeFailed(diagnostic(&output.stderr)));
        }
        match output.stdout.len() {
            0 if output.stderr.is_empty() => Ok(None),
            len if len == expected => Ok(Some(VideoFrame {
                width: metadata.width,
                height: metadata.height,
                rgba: output.stdout,
            })),
            len => Err(frame_data_error(len, expected)),
        }
    }

    fn probe_last_frame_pts(&self) -> Result<Option<i64>, VideoError> {
        let mut command = Command::new(self.config.ffprobe_path());
        command
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-select_streams",
            ])
            .arg(self.media.stream_index.to_string());
        if let Some(start) = self.media.tail_start {
            // Seek to a keyframe at or before the tail, then read through EOF.
            command
                .arg("-read_intervals")
                .arg(format!("{}%", format_timestamp(start)));
        }
        command
            .args([
                "-show_entries",
                "frame=best_effort_timestamp",
                "-of",
                "compact=p=0:nk=0",
            ])
            .arg(&self.source);
        let output = run_bounded(command, MAX_PROBE_OUTPUT_BYTES, MAX_DIAGNOSTIC_BYTES)?;
        if !output.status.success() || !output.stderr.is_empty() {
            return Err(VideoError::ProbeFailed(diagnostic(&output.stderr)));
        }
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .flat_map(|line| line.split('|'))
            .filter_map(|field| field.strip_prefix("best_effort_timestamp="))
            .try_fold(None, |last, value| {
                let pts = value.parse::<i64>().map_err(|_| {
                    VideoError::ProbeFailed("FFprobe returned an invalid frame timestamp".into())
                })?;
                Ok(last.max(Some(pts)))
            })
    }
}

fn frame_data_error(actual: usize, expected: usize) -> VideoError {
    VideoError::FrameData(format!(
        "FFmpeg returned {actual} bytes, expected {expected}"
    ))
}

/// Compute a timestamp just before EOF so decoders that hit EOF at exact
/// `duration` still yield the final frame (upstream PR #2252).
pub(crate) fn last_frame_timestamp(metadata: &VideoMetadata) -> Option<Duration> {
    if metadata.duration.is_zero() {
        return None;
    }
    let step = if metadata.frames_per_second.is_finite() && metadata.frames_per_second > 0.0 {
        Duration::from_secs_f64((1.0 / metadata.frames_per_second).clamp(0.001, 1.0))
    } else {
        Duration::from_millis(1)
    };
    Some(metadata.duration.saturating_sub(step))
}

impl VideoDecoder for FfmpegDecoder {
    fn metadata(&self) -> &VideoMetadata {
        &self.media.metadata
    }

    fn decode_frame(&mut self, position: Duration) -> Result<VideoFrame, VideoError> {
        let metadata = &self.media.metadata;
        let clamped = if metadata.duration.is_zero() {
            position
        } else {
            position.min(metadata.duration)
        };
        if let Some(frame) = self.decode_frame_with_seek(FrameSeek::Position(clamped))? {
            return Ok(frame);
        }
        if !clamped.is_zero() {
            let pts = match self.last_frame_pts {
                Some(pts) => Some(pts),
                None => self.probe_last_frame_pts()?,
            };
            if let Some(pts) = pts
                && let Some(frame) = self.decode_frame_with_seek(FrameSeek::Last(pts))?
            {
                self.last_frame_pts = Some(pts);
                return Ok(frame);
            }
        }
        let metadata = &self.media.metadata;
        Err(frame_data_error(
            0,
            rgba_len(metadata.width, metadata.height)?,
        ))
    }

    #[cfg(feature = "audio")]
    fn decode_audio(
        &mut self,
        position: Duration,
        duration: Duration,
    ) -> Result<VideoAudioPacket, VideoError> {
        if !self.media.metadata.has_audio {
            return Err(VideoError::AudioUnavailable(
                "the source has no AAC audio stream".to_string(),
            ));
        }
        let duration = duration.min(Duration::from_secs(1));
        let mut command = Command::new(self.config.ffmpeg_path());
        command
            .arg("-nostdin")
            .arg("-v")
            .arg("error")
            .arg("-protocol_whitelist")
            .arg("file")
            .arg("-ss")
            .arg(format_timestamp(position))
            .arg("-i")
            .arg(&self.source)
            .arg("-vn")
            .arg("-t")
            .arg(format_timestamp(duration))
            .arg("-ac")
            .arg("2")
            .arg("-ar")
            .arg("48000")
            .arg("-f")
            .arg("f32le")
            .arg("pipe:1");
        let output = run_bounded(command, MAX_AUDIO_OUTPUT_BYTES, MAX_DIAGNOSTIC_BYTES)?;
        if !output.status.success() {
            return Err(VideoError::DecodeFailed(diagnostic(&output.stderr)));
        }
        if output.stdout.len() % std::mem::size_of::<f32>() != 0 {
            return Err(VideoError::FrameData(
                "FFmpeg audio output ended within an f32 sample".to_string(),
            ));
        }
        let samples = output
            .stdout
            .as_chunks::<{ std::mem::size_of::<f32>() }>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect();
        Ok(VideoAudioPacket {
            samples,
            sample_rate: 48_000,
            channels: 2,
        })
    }
}

fn canonical_local_file(source: &Path) -> Result<PathBuf, VideoError> {
    let raw = source.as_os_str().to_string_lossy();
    let lowered = raw.to_ascii_lowercase();
    if raw == "-"
        || lowered.starts_with("pipe:")
        || lowered.starts_with("file:")
        || is_url_like(&raw)
    {
        return Err(VideoError::UnsupportedInput(raw.into_owned()));
    }
    let canonical = fs::canonicalize(source).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            VideoError::InputNotFound(source.to_path_buf())
        } else {
            VideoError::InputRead {
                path: source.to_path_buf(),
                message: error.to_string(),
            }
        }
    })?;
    let file_type = fs::metadata(&canonical)
        .map_err(|error| VideoError::InputRead {
            path: canonical.clone(),
            message: error.to_string(),
        })?
        .file_type();
    if !file_type.is_file() {
        return Err(VideoError::UnsupportedInput(format!(
            "{} is not a regular file",
            canonical.display()
        )));
    }
    Ok(canonical)
}

fn is_url_like(value: &str) -> bool {
    let Some((scheme, remainder)) = value.split_once(':') else {
        return false;
    };
    if scheme.len() == 1
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && matches!(remainder.as_bytes().first(), Some(b'/' | b'\\'))
    {
        return false;
    }
    !scheme.is_empty()
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'))
}

fn ensure_executable(path: &Path) -> Result<(), VideoError> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && is_executable(&metadata) => Ok(()),
        Ok(metadata) if metadata.file_type().is_file() => Err(VideoError::DecoderUnavailable(
            format!("{} is not executable", path.display()),
        )),
        Ok(_) => Err(VideoError::DecoderUnavailable(format!(
            "{} is not a regular file",
            path.display()
        ))),
        Err(error) => Err(VideoError::DecoderUnavailable(format!(
            "{}: {error}",
            path.display()
        ))),
    }
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &fs::Metadata) -> bool {
    true
}

fn probe(config: &VideoBackendConfig, source: &Path) -> Result<ProbedVideo, VideoError> {
    let mut command = Command::new(config.ffprobe_path());
    command
        .arg("-v")
        .arg("error")
        .arg("-protocol_whitelist")
        .arg("file")
        .arg("-show_entries")
        .arg("format=format_name,duration:stream=index,codec_type,codec_name,width,height,r_frame_rate,start_time,duration")
        .arg("-of")
        .arg("compact=p=0:nk=0")
        .arg(source);
    let output = run_bounded(command, MAX_PROBE_OUTPUT_BYTES, MAX_DIAGNOSTIC_BYTES)?;
    if !output.status.success() {
        return Err(VideoError::ProbeFailed(diagnostic(&output.stderr)));
    }
    parse_probe_output(&String::from_utf8_lossy(&output.stdout))
}

fn parse_probe_output(output: &str) -> Result<ProbedVideo, VideoError> {
    let mut container = None;
    let mut duration = None;
    let mut video_codec = None;
    let mut stream_index = None;
    let mut tail_start = None;
    let mut audio_codec = None;
    let mut width = None;
    let mut height = None;
    let mut frames_per_second = None;

    for line in output.lines() {
        let fields = line
            .split('|')
            .filter_map(|field| field.split_once('='))
            .collect::<std::collections::BTreeMap<_, _>>();
        match fields.get("codec_type").copied() {
            Some("video") => {
                let candidate_codec = fields.get("codec_name").copied();
                // Keep the first H.264 stream when trailing attached cover-art
                // streams (such as MJPEG or PNG) appear later in the container.
                if video_codec != Some("h264")
                    && (video_codec.is_none() || candidate_codec == Some("h264"))
                {
                    video_codec = candidate_codec;
                    stream_index = fields.get("index").and_then(|value| value.parse().ok());
                    // Stream timing sets the scan start, not the final frame's PTS.
                    tail_start = fields
                        .get("start_time")
                        .and_then(|value| value.parse::<f64>().ok())
                        .zip(
                            fields
                                .get("duration")
                                .and_then(|value| value.parse::<f64>().ok()),
                        )
                        .filter(|&(_, length)| length > 0.0)
                        .and_then(|(start, length)| {
                            Duration::try_from_secs_f64(
                                start + length - VIDEO_TAIL_WINDOW.as_secs_f64(),
                            )
                            .ok()
                        })
                        .filter(|start| !start.is_zero());
                    width = fields.get("width").and_then(|value| value.parse().ok());
                    height = fields.get("height").and_then(|value| value.parse().ok());
                    frames_per_second = fields
                        .get("r_frame_rate")
                        .and_then(|value| parse_rate(value));
                }
            }
            Some("audio") => audio_codec = fields.get("codec_name").copied(),
            _ => {
                container = fields.get("format_name").copied().or(container);
                duration = fields
                    .get("duration")
                    .and_then(|value| value.parse::<f64>().ok())
                    .or(duration);
            }
        }
    }

    let container = container.unwrap_or_default();
    if !container.split(',').any(|name| name == "mov") {
        return Err(VideoError::UnsupportedContainer(container.to_string()));
    }
    if video_codec != Some("h264") {
        return Err(VideoError::UnsupportedVideoCodec(
            video_codec.unwrap_or("no video stream").to_string(),
        ));
    }
    if let Some(codec) = audio_codec
        && codec != "aac"
    {
        return Err(VideoError::UnsupportedAudioCodec(codec.to_string()));
    }
    let (width, height) = match (width, height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => (width, height),
        _ => {
            return Err(VideoError::ProbeFailed(
                "the H.264 stream did not report a positive size".to_string(),
            ));
        }
    };
    rgba_len(width, height)?;
    let duration = duration
        .and_then(|value| Duration::try_from_secs_f64(value).ok())
        .unwrap_or_default();
    Ok(ProbedVideo {
        metadata: VideoMetadata {
            width,
            height,
            frames_per_second: frames_per_second.unwrap_or(0.0),
            duration,
            has_audio: audio_codec.is_some(),
        },
        stream_index: stream_index.ok_or_else(|| {
            VideoError::ProbeFailed("the H.264 stream did not report an index".to_string())
        })?,
        tail_start,
    })
}

fn parse_rate(value: &str) -> Option<f64> {
    let (numerator, denominator) = value.split_once('/')?;
    let numerator = numerator.parse::<f64>().ok()?;
    let denominator = denominator.parse::<f64>().ok()?;
    (numerator.is_finite() && denominator.is_finite() && denominator > 0.0)
        .then_some(numerator / denominator)
}

fn format_timestamp(value: Duration) -> String {
    format!("{:.6}", value.as_secs_f64())
}

fn rgba_len(width: u32, height: u32) -> Result<usize, VideoError> {
    if width > MAX_VIDEO_SIDE || height > MAX_VIDEO_SIDE {
        return Err(VideoError::FrameData(format!(
            "{width} by {height} pixels exceeds maximum side {MAX_VIDEO_SIDE}"
        )));
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or_else(|| {
            VideoError::FrameData(format!("{width} by {height} pixels cannot fit in memory"))
        })?;
    if pixels > MAX_VIDEO_PIXELS {
        return Err(VideoError::FrameData(format!(
            "{width} by {height} ({pixels} pixels) exceeds maximum pixel count {MAX_VIDEO_PIXELS}"
        )));
    }
    let bytes = pixels
        .checked_mul(4)
        .and_then(|bytes| usize::try_from(bytes).ok())
        .filter(|&bytes| bytes <= MAX_VIDEO_RGBA_BYTES);
    bytes.ok_or_else(|| {
        VideoError::FrameData(format!(
            "{width} by {height} pixels exceeds maximum RGBA frame size {MAX_VIDEO_RGBA_BYTES} bytes"
        ))
    })
}

struct ProcessOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

struct ChildReapGuard(Option<std::process::Child>);

impl ChildReapGuard {
    fn child_mut(&mut self) -> Option<&mut std::process::Child> {
        self.0.as_mut()
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for ChildReapGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn run_bounded(
    mut command: Command,
    stdout_limit: usize,
    stderr_limit: usize,
) -> Result<ProcessOutput, VideoError> {
    let mut child_guard = ChildReapGuard(Some(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| VideoError::DecoderUnavailable(error.to_string()))?,
    ));
    let stdout = child_guard
        .child_mut()
        .and_then(|child| child.stdout.take())
        .ok_or_else(|| {
            VideoError::DecoderUnavailable("FFmpeg stdout pipe was unavailable".to_string())
        })?;
    let stderr = child_guard
        .child_mut()
        .and_then(|child| child.stderr.take())
        .ok_or_else(|| {
            VideoError::DecoderUnavailable("FFmpeg stderr pipe was unavailable".to_string())
        })?;
    let stdout_limited = Arc::new(AtomicBool::new(false));
    let stderr_limited = Arc::new(AtomicBool::new(false));
    let stdout_reader = thread::spawn({
        let limited = Arc::clone(&stdout_limited);
        move || bounded_read(stdout, stdout_limit, limited)
    });
    let stderr_reader = thread::spawn({
        let limited = Arc::clone(&stderr_limited);
        move || bounded_read(stderr, stderr_limit, limited)
    });

    let start = Instant::now();
    let mut terminated = false;
    let mut timed_out = false;
    let status = loop {
        let Some(child) = child_guard.child_mut() else {
            return Err(VideoError::DecodeFailed(
                "decoder process handle was unexpectedly absent".to_string(),
            ));
        };
        if let Some(status) = child
            .try_wait()
            .map_err(|error| VideoError::DecodeFailed(error.to_string()))?
        {
            child_guard.disarm();
            break status;
        }
        let output_limited =
            stdout_limited.load(Ordering::Acquire) || stderr_limited.load(Ordering::Acquire);
        if !terminated && (output_limited || start.elapsed() >= MAX_PROCESS_DURATION) {
            timed_out = !output_limited;
            if let Err(error) = child.kill()
                && child
                    .try_wait()
                    .map_err(|wait_error| VideoError::DecodeFailed(wait_error.to_string()))?
                    .is_none()
            {
                return Err(VideoError::DecodeFailed(error.to_string()));
            }
            terminated = true;
        }
        thread::sleep(Duration::from_millis(1));
    };
    let stdout = stdout_reader.join().map_err(|payload| {
        VideoError::DecodeFailed(format!(
            "video stdout reader stopped unexpectedly: {}",
            panic_payload_message(payload.as_ref())
        ))
    })??;
    let stderr = stderr_reader.join().map_err(|payload| {
        VideoError::DecodeFailed(format!(
            "video stderr reader stopped unexpectedly: {}",
            panic_payload_message(payload.as_ref())
        ))
    })??;
    if stdout_limited.load(Ordering::Acquire) {
        return Err(VideoError::OutputLimit {
            stream: "stdout",
            limit: stdout_limit,
        });
    }
    if stderr_limited.load(Ordering::Acquire) {
        return Err(VideoError::OutputLimit {
            stream: "stderr",
            limit: stderr_limit,
        });
    }
    if timed_out {
        return Err(VideoError::DecodeTimedOut(MAX_PROCESS_DURATION));
    }
    Ok(ProcessOutput {
        status,
        stdout,
        stderr,
    })
}

fn bounded_read(
    mut reader: impl Read,
    limit: usize,
    limited: Arc<AtomicBool>,
) -> Result<Vec<u8>, VideoError> {
    let mut output = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| VideoError::DecodeFailed(error.to_string()))?;
        if count == 0 {
            return Ok(output);
        }
        if output.len().saturating_add(count) > limit {
            limited.store(true, Ordering::Release);
            continue;
        }
        output.extend_from_slice(&buffer[..count]);
    }
}

fn diagnostic(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).trim().to_string();
    if text.is_empty() {
        "the decoder returned a failure status without diagnostics".to_string()
    } else {
        text
    }
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailingReader;

    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("synthetic read failure"))
        }
    }

    #[test]
    fn canonical_local_file_rejects_non_local_missing_and_directory_inputs() {
        for bad in [
            "https://example.invalid/a.mp4",
            "-",
            "pipe:0",
            "file:///a.mp4",
        ] {
            assert!(matches!(
                canonical_local_file(Path::new(bad)),
                Err(VideoError::UnsupportedInput(_))
            ));
        }
        assert!(matches!(
            canonical_local_file(Path::new("/definitely-not-present/missing-video.mp4")),
            Err(VideoError::InputNotFound(_))
        ));
        assert!(matches!(
            canonical_local_file(&std::env::temp_dir()),
            Err(VideoError::UnsupportedInput(_))
        ));
    }

    #[test]
    fn ensure_executable_rejects_missing_directory_and_non_executable_files() {
        assert!(matches!(
            ensure_executable(Path::new("/definitely-not-present/ffmpeg")),
            Err(VideoError::DecoderUnavailable(_))
        ));
        assert!(matches!(
            ensure_executable(&std::env::temp_dir()),
            Err(VideoError::DecoderUnavailable(_))
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let path = std::env::temp_dir().join(format!(
                "cellblit-nonexec-{}.tmp",
                std::process::id()
            ));
            let wrote = fs::write(&path, b"not-executable");
            assert!(wrote.is_ok());
            let chmod = fs::set_permissions(&path, fs::Permissions::from_mode(0o644));
            assert!(chmod.is_ok());
            assert!(matches!(
                ensure_executable(&path),
                Err(VideoError::DecoderUnavailable(_))
            ));
            assert!(fs::remove_file(&path).is_ok());
        }
    }

    #[test]
    fn parse_probe_output_validates_container_codecs_dimensions_and_duration() {
        assert!(matches!(
            parse_probe_output("format_name=matroska"),
            Err(VideoError::UnsupportedContainer(_))
        ));
        assert!(matches!(
            parse_probe_output(
                "format_name=mov,mp4\ncodec_type=video|codec_name=vp9|width=4|height=2"
            ),
            Err(VideoError::UnsupportedVideoCodec(_))
        ));
        assert!(matches!(
            parse_probe_output(
                "format_name=mov,mp4\ncodec_type=video|codec_name=h264|width=4|height=2\ncodec_type=audio|codec_name=opus"
            ),
            Err(VideoError::UnsupportedAudioCodec(_))
        ));
        assert!(matches!(
            parse_probe_output(
                "format_name=mov,mp4\ncodec_type=video|codec_name=h264|width=0|height=2"
            ),
            Err(VideoError::ProbeFailed(_))
        ));

        let parsed = parse_probe_output(
            "format_name=mov,mp4|duration=-1.0\nindex=0|codec_type=video|codec_name=h264|width=16|height=8|r_frame_rate=24000/1001\ncodec_type=audio|codec_name=aac",
        );
        assert!(matches!(
            parsed,
            Ok(ProbedVideo {
                metadata: VideoMetadata {
                    width: 16,
                    height: 8,
                    duration: Duration::ZERO,
                    has_audio: true,
                    ..
                },
                stream_index: 0,
                tail_start: None,
            })
        ));
    }

    #[test]
    fn rgba_len_and_bounded_read_enforce_limits_and_report_errors() {
        assert_eq!(rgba_len(4, 2), Ok(32));
        assert!(matches!(
            rgba_len(u32::MAX, u32::MAX),
            Err(VideoError::FrameData(_))
        ));

        let limited = Arc::new(AtomicBool::new(false));
        assert!(matches!(
            bounded_read(FailingReader, 64, Arc::clone(&limited)),
            Err(VideoError::DecodeFailed(_))
        ));

        let payload = b"0123456789";
        let capped = bounded_read(&payload[..], 4, Arc::clone(&limited));
        assert!(capped.is_ok());
        assert!(limited.load(Ordering::Acquire));

        let uncapped_flag = Arc::new(AtomicBool::new(false));
        assert_eq!(
            bounded_read(&payload[..], 16, Arc::clone(&uncapped_flag)),
            Ok(payload.to_vec())
        );
        assert!(!uncapped_flag.load(Ordering::Acquire));
    }

    #[test]
    fn ffmpeg_decoder_surfaces_config_source_and_decode_errors() {
        let config = VideoBackendConfig::new("/missing/ffmpeg", "/missing/ffprobe");
        assert_eq!(config.ffmpeg_path(), Path::new("/missing/ffmpeg"));
        assert_eq!(config.ffprobe_path(), Path::new("/missing/ffprobe"));
        assert!(matches!(
            FfmpegDecoder::open(config.clone(), "https://example.invalid/clip.mp4"),
            Err(VideoError::UnsupportedInput(_))
        ));

        let mut decoder = FfmpegDecoder {
            config,
            source: PathBuf::from("/missing/clip.mp4"),
            media: ProbedVideo {
                metadata: VideoMetadata {
                    width: 4,
                    height: 2,
                    frames_per_second: 24.0,
                    duration: Duration::from_secs(1),
                    has_audio: false,
                },
                stream_index: 0,
                tail_start: None,
            },
            last_frame_pts: None,
        };
        assert_eq!(decoder.source(), Path::new("/missing/clip.mp4"));
        assert_eq!(decoder.metadata().width, 4);
        assert!(matches!(
            decoder.decode_frame(Duration::ZERO),
            Err(VideoError::DecoderUnavailable(_))
        ));
        #[cfg(feature = "audio")]
        assert!(matches!(
            decoder.decode_audio(Duration::ZERO, Duration::from_millis(100)),
            Err(VideoError::AudioUnavailable(_))
        ));
    }

    #[test]
    fn parse_probe_output_keeps_h264_stream_with_trailing_cover_art() {
        let probe_with_cover = "\
format_name=mov,mp4,m4a,3gp,3g2,mj2|duration=10.0
codec_type=video|codec_name=h264|index=0|width=320|height=240|r_frame_rate=30/1|duration=10.0|start_time=0.0
codec_type=video|codec_name=mjpeg|index=1|width=600|height=600|r_frame_rate=90000/1|duration=N/A|start_time=0.0
codec_type=audio|codec_name=aac|index=2
";
        let probed = parse_probe_output(probe_with_cover);
        assert!(
            matches!(
                probed,
                Ok(ProbedVideo {
                    stream_index: 0,
                    metadata: VideoMetadata {
                        width: 320,
                        height: 240,
                        has_audio: true,
                        ..
                    },
                    ..
                })
            ),
            "expected H.264 stream 0 to be preserved when trailing MJPEG cover art follows, got: {probed:?}"
        );

        // Negative control: a stream with only MJPEG still fails closed.
        let mjpeg_only = "format_name=mov,mp4,m4a,3gp,3g2,mj2|duration=1.0\ncodec_type=video|codec_name=mjpeg|index=0|width=600|height=600|r_frame_rate=1/1|duration=1.0\n";
        assert!(matches!(
            parse_probe_output(mjpeg_only),
            Err(VideoError::UnsupportedVideoCodec(_))
        ));
    }
}

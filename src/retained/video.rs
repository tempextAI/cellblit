//! Retained video rendering through the existing image placement path.

use std::fmt;
use std::time::Duration;

use crate::image::NativeImage;
use crate::renderer::FrameSideband;
use crate::retained::base::{Renderable, RenderableOptions, RenderableState, SidebandPass};
use crate::retained::image::{ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions};
use crate::terminal::graphics::Transport;
use crate::video::{
    FfmpegDecoder, VideoBackendConfig, VideoDecoder, VideoError, VideoFrame, VideoMetadata,
};

#[cfg(feature = "audio")]
use crate::audio::{AudioStreamMachine, StreamConfig};

/// A source-pixel rectangle to show from a decoded video frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoCrop {
    /// Left source-pixel coordinate.
    pub left: u32,
    /// Top source-pixel coordinate.
    pub top: u32,
    /// Visible source-pixel width.
    pub width: u32,
    /// Visible source-pixel height.
    pub height: u32,
}

/// Options for [`VideoRenderable`].
pub struct VideoRenderableOptions {
    /// Shared retained position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// Frame fitting policy. Default: [`ImageFit::Fit`].
    pub fit: ImageFit,
    /// Source-pixel region to show. Default: the complete decoded frame.
    pub crop: Option<VideoCrop>,
    /// Terminal image protocol selection. Default: [`ImageProtocol::Auto`].
    pub protocol: ImageProtocol,
    /// Terminal graphics transport. Default: direct transfer.
    pub transport: Transport,
    /// Request PCM delivery into an [`AudioStreamMachine`] when the `audio`
    /// feature is also enabled. Default: false.
    pub audio: bool,
}

impl Default for VideoRenderableOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            fit: ImageFit::Fit,
            crop: None,
            protocol: ImageProtocol::Auto,
            transport: Transport::Direct,
            audio: false,
        }
    }
}

impl fmt::Debug for VideoRenderableOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoRenderableOptions")
            .field("renderable", &self.renderable)
            .field("fit", &self.fit)
            .field("crop", &self.crop)
            .field("protocol", &self.protocol)
            .field("transport", &self.transport)
            .field("audio", &self.audio)
            .finish()
    }
}

/// A retained local-video player whose RGBA frames use [`ImageRenderable`]'s
/// terminal protocol and quadrant-block drawing paths.
#[derive(Debug)]
pub struct VideoRenderable {
    image: ImageRenderable,
    decoder: Box<dyn VideoDecoder>,
    metadata: VideoMetadata,
    crop: Option<VideoCrop>,
    current_time: Duration,
    playing: bool,
    looping: bool,
    ended: bool,
    pending_ended_event: bool,
    #[cfg(feature = "audio")]
    audio_stream: Option<AudioStreamMachine>,
}

impl VideoRenderable {
    /// Open a configured local `FFmpeg` decoder and create a retained player.
    pub fn open(
        config: VideoBackendConfig,
        source: impl AsRef<std::path::Path>,
        options: VideoRenderableOptions,
    ) -> Result<Self, VideoError> {
        let decoder = FfmpegDecoder::open(config, source)?;
        Self::from_decoder(Box::new(decoder), options)
    }

    /// Build a player from an already-open decoder.
    pub fn from_decoder(
        decoder: Box<dyn VideoDecoder>,
        options: VideoRenderableOptions,
    ) -> Result<Self, VideoError> {
        let metadata = decoder.metadata().clone();
        validate_crop(&metadata, options.crop)?;
        #[cfg(feature = "audio")]
        let decode_audio = options.audio && metadata.has_audio;
        let image = ImageRenderable::new(ImageRenderableOptions {
            renderable: options.renderable,
            fit: options.fit,
            protocol: options.protocol,
            transport: options.transport,
            ..ImageRenderableOptions::default()
        });
        let mut video = Self {
            image,
            decoder,
            metadata,
            crop: options.crop,
            current_time: Duration::ZERO,
            playing: false,
            looping: false,
            ended: false,
            pending_ended_event: false,
            #[cfg(feature = "audio")]
            audio_stream: decode_audio.then(|| AudioStreamMachine::new(StreamConfig::default())),
        };
        video.refresh_frame()?;
        Ok(video)
    }

    /// Metadata recorded when the media source opened.
    #[must_use]
    pub fn metadata(&self) -> &VideoMetadata {
        &self.metadata
    }

    /// Decoded image currently used by the retained image path.
    #[must_use]
    pub fn frame(&self) -> Option<&NativeImage> {
        self.image.image()
    }

    /// Source-pixel region shown by the current decoded frame.
    #[must_use]
    pub const fn crop(&self) -> Option<VideoCrop> {
        self.crop
    }

    /// Set the source-pixel region shown by the player and refresh the frame.
    pub fn set_crop(&mut self, crop: Option<VideoCrop>) -> Result<(), VideoError> {
        validate_crop(&self.metadata, crop)?;
        self.crop = crop;
        self.refresh_frame()
    }

    /// Current presentation position.
    #[must_use]
    pub const fn current_time(&self) -> Duration {
        self.current_time
    }

    /// Whether calls to [`Self::advance`] move the presentation position.
    #[must_use]
    pub const fn playing(&self) -> bool {
        self.playing
    }

    /// Whether the player starts over after its reported duration.
    #[must_use]
    pub const fn looping(&self) -> bool {
        self.looping
    }

    /// Set looping behavior.
    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Whether non-looping playback has reached the end of the source
    /// (upstream PR #2259).
    #[must_use]
    pub const fn ended(&self) -> bool {
        self.ended
    }

    /// Consume the one-shot playback-ended notification, returning `true` once
    /// after non-looping playback ends via [`Self::advance`] or a playing
    /// [`Self::seek`] to or past the duration (upstream PR #2259).
    pub fn take_ended(&mut self) -> bool {
        std::mem::take(&mut self.pending_ended_event)
    }

    /// Start advancing frames.
    pub fn play(&mut self) {
        self.playing = true;
        self.ended = false;
        self.pending_ended_event = false;
    }

    /// Stop advancing frames without changing the current frame.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Seek and decode the frame at `position`.
    ///
    /// Seeking a playing, non-looping video to or past its duration clamps to
    /// the duration, decodes the final frame, stops playback, and queues a
    /// one-shot end report for [`Self::take_ended`] (upstream PR #2259). A
    /// decode error stops playback without marking the video ended.
    pub fn seek(&mut self, position: Duration) -> Result<(), VideoError> {
        self.current_time = position.min(self.metadata.duration);
        let at_end_while_playing = self.playing
            && !self.looping
            && !self.metadata.duration.is_zero()
            && self.current_time >= self.metadata.duration;
        if let Err(error) = self.refresh_frame() {
            if self.playing {
                self.playing = false;
                self.ended = false;
                self.pending_ended_event = false;
            }
            return Err(error);
        }
        if at_end_while_playing {
            self.playing = false;
            self.ended = true;
            self.pending_ended_event = true;
        } else {
            self.ended = false;
            self.pending_ended_event = false;
        }
        Ok(())
    }

    /// Advance a playing video and decode its resulting frame.
    ///
    /// A decode error stops playback without reporting that the video ended.
    pub fn advance(&mut self, elapsed: Duration) -> Result<(), VideoError> {
        if !self.playing {
            return Ok(());
        }
        let duration = self.metadata.duration;
        self.current_time = self.current_time.saturating_add(elapsed);
        let mut reached_end = false;
        if duration > Duration::ZERO && self.current_time >= duration {
            if self.looping {
                self.current_time = wrapped_duration(self.current_time, duration);
            } else {
                self.current_time = duration;
                reached_end = true;
            }
        }
        if let Err(error) = self.refresh_frame() {
            self.playing = false;
            self.ended = false;
            self.pending_ended_event = false;
            return Err(error);
        }
        if reached_end {
            self.playing = false;
            self.ended = true;
            self.pending_ended_event = true;
        }
        Ok(())
    }

    /// Set the fitting policy used by the delegated image renderable.
    pub fn set_fit(&mut self, fit: ImageFit) {
        self.image.set_fit(fit);
    }

    /// Set the protocol selection used by the delegated image renderable.
    pub fn set_protocol(&mut self, protocol: ImageProtocol) {
        self.image.set_protocol(protocol);
    }

    /// The concrete terminal protocol selected during the latest sideband pass.
    #[must_use]
    pub fn effective_protocol(&self) -> ImageProtocol {
        self.image.effective_protocol()
    }

    /// Stream decoded AAC PCM into the existing bounded audio state machine.
    /// This method exists only with the `audio` feature; video-only builds do
    /// not decode audio or open an audio device.
    #[cfg(feature = "audio")]
    pub fn fill_audio(&mut self, duration: Duration) -> Result<usize, VideoError> {
        let Some(stream) = &mut self.audio_stream else {
            return Err(VideoError::AudioUnavailable(
                "enable VideoRenderableOptions::audio with the audio feature".to_string(),
            ));
        };
        let packet = self.decoder.decode_audio(self.current_time, duration)?;
        if packet.sample_rate != 48_000 || packet.channels != 2 {
            return Err(VideoError::AudioUnavailable(
                "the decoder returned audio outside 48 kHz stereo f32 PCM".to_string(),
            ));
        }
        Ok(stream.push_frames(&packet.samples))
    }

    /// The optional existing audio stream machine.
    #[cfg(feature = "audio")]
    #[must_use]
    pub fn audio_stream(&self) -> Option<&AudioStreamMachine> {
        self.audio_stream.as_ref()
    }

    fn refresh_frame(&mut self) -> Result<(), VideoError> {
        let frame = match self.decoder.decode_frame(self.current_time) {
            Ok(frame) => frame,
            Err(VideoError::FrameData(detail))
                if !self.metadata.duration.is_zero()
                    && self.current_time >= self.metadata.duration =>
            {
                if let Some(last_ts) = crate::video::last_frame_timestamp(&self.metadata)
                    && last_ts < self.current_time
                {
                    self.decoder.decode_frame(last_ts)?
                } else {
                    return Err(VideoError::FrameData(detail));
                }
            }
            Err(error) => return Err(error),
        };
        if frame.width != self.metadata.width || frame.height != self.metadata.height {
            return Err(VideoError::FrameData(format!(
                "decoder returned {}x{} for {}x{} metadata",
                frame.width, frame.height, self.metadata.width, self.metadata.height
            )));
        }
        let frame = crop_frame(frame, self.crop)?;
        let image = NativeImage::from_rgba(frame.rgba, frame.width, frame.height)
            .map_err(|error| VideoError::FrameData(error.to_string()))?;
        self.image.set_source(Some(image.into()));
        Ok(())
    }
}

fn validate_crop(metadata: &VideoMetadata, crop: Option<VideoCrop>) -> Result<(), VideoError> {
    let Some(crop) = crop else {
        return Ok(());
    };
    let right = crop.left.checked_add(crop.width);
    let bottom = crop.top.checked_add(crop.height);
    if crop.width == 0
        || crop.height == 0
        || right.is_none_or(|value| value > metadata.width)
        || bottom.is_none_or(|value| value > metadata.height)
    {
        return Err(VideoError::FrameData(format!(
            "crop {}x{} at {},{} is outside {}x{}",
            crop.width, crop.height, crop.left, crop.top, metadata.width, metadata.height
        )));
    }
    Ok(())
}

fn crop_frame(frame: VideoFrame, crop: Option<VideoCrop>) -> Result<VideoFrame, VideoError> {
    let Some(crop) = crop else {
        return Ok(frame);
    };
    validate_crop(
        &VideoMetadata {
            width: frame.width,
            height: frame.height,
            frames_per_second: 0.0,
            duration: Duration::ZERO,
            has_audio: false,
        },
        Some(crop),
    )?;
    let expected = u64::from(frame.width)
        .checked_mul(u64::from(frame.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or_else(|| VideoError::FrameData("video frame does not fit in memory".to_string()))?;
    if frame.rgba.len() != expected {
        return Err(VideoError::FrameData(format!(
            "decoder returned {} bytes, expected {expected}",
            frame.rgba.len()
        )));
    }
    let crop_bytes = u64::from(crop.width)
        .checked_mul(u64::from(crop.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or_else(|| VideoError::FrameData("video crop does not fit in memory".to_string()))?;
    let mut rgba = Vec::with_capacity(crop_bytes);
    let source_stride = frame.width as usize * 4;
    let row_bytes = crop.width as usize * 4;
    for row in crop.top..crop.top + crop.height {
        let start = row as usize * source_stride + crop.left as usize * 4;
        rgba.extend_from_slice(&frame.rgba[start..start + row_bytes]);
    }
    Ok(VideoFrame {
        width: crop.width,
        height: crop.height,
        rgba,
    })
}

fn wrapped_duration(value: Duration, duration: Duration) -> Duration {
    const NANOS_PER_SECOND: u128 = 1_000_000_000;

    let nanos = value.as_nanos() % duration.as_nanos();
    Duration::new(
        (nanos / NANOS_PER_SECOND) as u64,
        (nanos % NANOS_PER_SECOND) as u32,
    )
}

impl Renderable for VideoRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        self.image.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.image.state_mut()
    }

    fn emit_sideband(&mut self, pass: SidebandPass<'_>, out: &mut FrameSideband) {
        self.image.emit_sideband(pass, out);
    }

    fn teardown_sideband(&self) -> Option<FrameSideband> {
        self.image.teardown_sideband()
    }

    fn render(&self, buffer: &mut crate::buffer::OptimizedBuffer, delta_time: f64) {
        self.image.render(buffer, delta_time);
    }

    fn render_command_opacity(&self) -> f32 {
        self.image.render_command_opacity()
    }

    fn on_remove(&mut self) {
        self.image.on_remove();
    }

    fn destroy(&mut self) {
        self.image.destroy();
        #[cfg(feature = "audio")]
        if let Some(stream) = &mut self.audio_stream {
            stream.dispose();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[derive(Debug)]
    struct FaultyDecoder {
        metadata: VideoMetadata,
        fail_frame: Arc<AtomicBool>,
        wrong_size: Arc<AtomicBool>,
        #[cfg(feature = "audio")]
        bad_audio_rate: Arc<AtomicBool>,
    }

    impl VideoDecoder for FaultyDecoder {
        fn metadata(&self) -> &VideoMetadata {
            &self.metadata
        }

        fn decode_frame(&mut self, _position: Duration) -> Result<VideoFrame, VideoError> {
            if self.fail_frame.load(Ordering::Acquire) {
                return Err(VideoError::DecodeFailed("injected failure".to_string()));
            }
            let width = if self.wrong_size.load(Ordering::Acquire) {
                self.metadata.width + 1
            } else {
                self.metadata.width
            };
            Ok(VideoFrame {
                width,
                height: self.metadata.height,
                rgba: vec![255; width as usize * self.metadata.height as usize * 4],
            })
        }

        #[cfg(feature = "audio")]
        fn decode_audio(
            &mut self,
            _position: Duration,
            _duration: Duration,
        ) -> Result<crate::video::VideoAudioPacket, VideoError> {
            let sample_rate = if self.bad_audio_rate.load(Ordering::Acquire) {
                44_100
            } else {
                48_000
            };
            Ok(crate::video::VideoAudioPacket {
                samples: vec![0.25, -0.25, 0.5, -0.5],
                sample_rate,
                channels: 2,
            })
        }
    }

    fn base_metadata(has_audio: bool) -> VideoMetadata {
        VideoMetadata {
            width: 2,
            height: 2,
            frames_per_second: 24.0,
            duration: Duration::from_secs(2),
            has_audio,
        }
    }

    #[test]
    fn validate_crop_and_crop_frame_reject_invalid_regions_and_buffers() {
        let meta = base_metadata(false);
        assert!(validate_crop(&meta, None).is_ok());
        assert!(matches!(
            validate_crop(
                &meta,
                Some(VideoCrop {
                    left: 0,
                    top: 0,
                    width: 0,
                    height: 1,
                })
            ),
            Err(VideoError::FrameData(_))
        ));
        assert!(matches!(
            validate_crop(
                &meta,
                Some(VideoCrop {
                    left: u32::MAX,
                    top: 0,
                    width: 2,
                    height: 1,
                })
            ),
            Err(VideoError::FrameData(_))
        ));

        let bad_len = VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 4],
        };
        assert!(matches!(
            crop_frame(
                bad_len,
                Some(VideoCrop {
                    left: 0,
                    top: 0,
                    width: 1,
                    height: 1,
                })
            ),
            Err(VideoError::FrameData(_))
        ));

        let overflow_frame = VideoFrame {
            width: u32::MAX,
            height: u32::MAX,
            rgba: Vec::new(),
        };
        assert!(matches!(
            crop_frame(
                overflow_frame,
                Some(VideoCrop {
                    left: 0,
                    top: 0,
                    width: 1,
                    height: 1,
                })
            ),
            Err(VideoError::FrameData(_))
        ));

        let valid = VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![
                1, 2, 3, 255, 4, 5, 6, 255, // row 0
                7, 8, 9, 255, 10, 11, 12, 255, // row 1
            ],
        };
        assert_eq!(
            crop_frame(
                valid,
                Some(VideoCrop {
                    left: 1,
                    top: 1,
                    width: 1,
                    height: 1,
                })
            ),
            Ok(VideoFrame {
                width: 1,
                height: 1,
                rgba: vec![10, 11, 12, 255],
            })
        );
    }

    #[test]
    fn video_renderable_open_crop_seek_refresh_and_controls_report_errors() -> Result<(), VideoError>
    {
        let missing = VideoBackendConfig::new("/missing/ffmpeg", "/missing/ffprobe");
        assert!(matches!(
            VideoRenderable::open(
                missing,
                "https://example.invalid/clip.mp4",
                VideoRenderableOptions::default(),
            ),
            Err(VideoError::UnsupportedInput(_))
        ));

        let fail_frame = Arc::new(AtomicBool::new(false));
        let wrong_size = Arc::new(AtomicBool::new(false));
        let decoder = FaultyDecoder {
            metadata: base_metadata(false),
            fail_frame: Arc::clone(&fail_frame),
            wrong_size: Arc::clone(&wrong_size),
            #[cfg(feature = "audio")]
            bad_audio_rate: Arc::new(AtomicBool::new(false)),
        };
        let mut video = VideoRenderable::from_decoder(
            Box::new(decoder),
            VideoRenderableOptions {
                protocol: ImageProtocol::Blocks,
                ..VideoRenderableOptions::default()
            },
        )?;

        assert_eq!(video.metadata().width, 2);
        assert!(video.frame().is_some());
        assert_eq!(video.crop(), None);
        assert_eq!(video.current_time(), Duration::ZERO);
        assert!(!video.playing());
        assert!(!video.looping());

        video.set_looping(true);
        assert!(video.looping());
        video.set_fit(ImageFit::Fill);
        video.set_protocol(ImageProtocol::Blocks);
        assert_eq!(video.effective_protocol(), ImageProtocol::Blocks);
        video.play();
        assert!(video.playing());
        video.pause();
        assert!(!video.playing());

        assert!(matches!(
            video.set_crop(Some(VideoCrop {
                left: 0,
                top: 0,
                width: 3,
                height: 2,
            })),
            Err(VideoError::FrameData(_))
        ));
        assert_eq!(video.crop(), None);

        fail_frame.store(true, Ordering::Release);
        assert!(matches!(
            video.seek(Duration::from_millis(500)),
            Err(VideoError::DecodeFailed(_))
        ));
        assert!(matches!(
            video.refresh_frame(),
            Err(VideoError::DecodeFailed(_))
        ));

        video.play();
        assert!(matches!(
            video.advance(Duration::from_millis(100)),
            Err(VideoError::DecodeFailed(_))
        ));

        fail_frame.store(false, Ordering::Release);
        wrong_size.store(true, Ordering::Release);
        assert!(matches!(
            video.refresh_frame(),
            Err(VideoError::FrameData(_))
        ));
        Ok(())
    }

    #[cfg(feature = "audio")]
    #[test]
    fn video_renderable_fill_audio_validates_enablement_and_pcm_format() -> Result<(), VideoError> {
        let bad_audio_rate = Arc::new(AtomicBool::new(false));
        let disabled_decoder = FaultyDecoder {
            metadata: base_metadata(true),
            fail_frame: Arc::new(AtomicBool::new(false)),
            wrong_size: Arc::new(AtomicBool::new(false)),
            bad_audio_rate: Arc::clone(&bad_audio_rate),
        };
        let mut without_audio = VideoRenderable::from_decoder(
            Box::new(disabled_decoder),
            VideoRenderableOptions::default(),
        )?;
        assert!(without_audio.audio_stream().is_none());
        assert!(matches!(
            without_audio.fill_audio(Duration::from_millis(100)),
            Err(VideoError::AudioUnavailable(_))
        ));

        let enabled_decoder = FaultyDecoder {
            metadata: base_metadata(true),
            fail_frame: Arc::new(AtomicBool::new(false)),
            wrong_size: Arc::new(AtomicBool::new(false)),
            bad_audio_rate: Arc::clone(&bad_audio_rate),
        };
        let mut with_audio = VideoRenderable::from_decoder(
            Box::new(enabled_decoder),
            VideoRenderableOptions {
                audio: true,
                ..VideoRenderableOptions::default()
            },
        )?;
        assert!(with_audio.audio_stream().is_some());
        bad_audio_rate.store(true, Ordering::Release);
        assert!(matches!(
            with_audio.fill_audio(Duration::from_millis(100)),
            Err(VideoError::AudioUnavailable(_))
        ));
        bad_audio_rate.store(false, Ordering::Release);
        assert_eq!(with_audio.fill_audio(Duration::from_millis(100)), Ok(2));
        Ok(())
    }
}

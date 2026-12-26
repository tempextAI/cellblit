//! Cycle 21 upstream parity tests for `anomalyco/opentui` `81983f30..7a04471b`.
//!
//! `#2262`: Existing palette methods wait for default-color replies.
//! `#2259`: A playing video reports its end once after seeking to its duration.
//! Late-close behavior (`#2261`) is tested inside the renderer, where the
//! writer can wait for the queue to be discarded without a timing race.
//! `#2260` does not apply: this crate has no in-process video frame scheduler.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use cellblit::renderer::ThreadedRenderer;
use cellblit::terminal::{Terminal, query_constants};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn defaults() -> String {
    format!(
        "{}{}",
        query_constants::DEFAULT_FOREGROUND_COLOR,
        query_constants::DEFAULT_BACKGROUND_COLOR
    )
}

fn palette(size: u8) -> String {
    let mut out: String = (0..size).map(query_constants::palette_color).collect();
    out.push_str(query_constants::CURSOR_COLOR);
    out
}

fn terminal(tmux: bool) -> (Terminal<Capture>, Capture) {
    let sink = Capture::default();
    let mut terminal = Terminal::new(sink.clone());
    terminal.capabilities_mut().tmux = tmux;
    (terminal, sink)
}

#[test]
fn palette_waits_for_default_colors_on_direct_and_threaded_renderers() -> TestResult {
    let da1 = query_constants::DA1;
    let (mut term, sink) = terminal(false);
    assert!(term.request_palette_with_sentinel(2)?);
    assert_eq!(sink.text(), format!("{}{da1}", defaults()));
    let scanned = term.scan_capability_input(b"\x1b[?62;22c\x1b[>0;136;0c");
    assert_eq!(scanned.passthrough.as_slice(), b"");
    assert!(!term.default_colors_reported());
    assert_eq!(sink.text(), format!("{}{da1}", defaults()));

    // A DA1 or DA2 reply is not proof that the default-color round failed.
    // The first default color must release the pending palette without a retry.
    let _ = term.scan_capability_input(b"\x1b]11;rgb:ff/ff/ff\x07");
    assert!(term.default_colors_reported());
    assert_eq!(
        sink.text(),
        format!("{}{da1}{}{da1}", defaults(), palette(2))
    );
    let _ = term.scan_capability_input(b"\x1b]10;rgb:00/00/00\x07");
    assert_eq!(sink.text().matches(&palette(2)).count(), 1);
    term.request_palette_with_sentinel(2)?;
    assert!(
        sink.text()
            .ends_with(&format!("{}{}{da1}", defaults(), palette(2)))
    );

    let (mut term, sink) = terminal(false);
    term.request_palette(0)?;
    let _ = term.scan_capability_input(b"\x1b]11;rgb:00/00/00\x07");
    assert_eq!(sink.text(), defaults());

    let (mut term, sink) = terminal(true);
    assert!(!term.request_palette_with_sentinel(u16::MAX)?);
    let _ = term.scan_capability_input(b"\x1b[>0;136;0c\x1b]10;rgb:ff/ff/ff\x1b\\");
    assert!(!sink.text().contains(da1));
    assert_eq!(sink.text().matches("\x1b]4;").count(), 256);

    let sink = Capture::default();
    let mut threaded = ThreadedRenderer::new_unmanaged_with_writer(20, 5, Box::new(sink.clone()))?;
    let before = sink.text().len();
    threaded.request_terminal_palette(2)?;
    assert_eq!(&sink.text()[before..], defaults());
    let passthrough = threaded.filter_input(b"\x1b]10;rgb:ff/ff/ff\x07typed")?;
    assert_eq!(passthrough, b"typed");
    assert_eq!(
        &sink.text()[before..],
        format!("{}{}", defaults(), palette(2))
    );
    Ok(())
}

#[cfg(feature = "video")]
mod video_parity {
    use super::TestResult;
    use cellblit::retained::{VideoRenderable, VideoRenderableOptions};
    use cellblit::video::{VideoDecoder, VideoError, VideoFrame, VideoMetadata};
    use std::time::Duration;

    #[derive(Debug)]
    struct ScriptedDecoder {
        metadata: VideoMetadata,
        fail_at_or_after: Option<Duration>,
    }

    impl ScriptedDecoder {
        fn new(duration: Duration, fail_at_or_after: Option<Duration>) -> Self {
            Self {
                metadata: VideoMetadata {
                    width: 2,
                    height: 2,
                    frames_per_second: 24.0,
                    duration,
                    has_audio: false,
                },
                fail_at_or_after,
            }
        }
    }

    impl VideoDecoder for ScriptedDecoder {
        fn metadata(&self) -> &VideoMetadata {
            &self.metadata
        }

        fn decode_frame(&mut self, position: Duration) -> Result<VideoFrame, VideoError> {
            if self.fail_at_or_after.is_some_and(|limit| position >= limit) {
                return Err(VideoError::DecodeFailed(
                    "video frame exceeds image limits".into(),
                ));
            }
            if position >= self.metadata.duration {
                return Err(VideoError::FrameData(
                    "FFmpeg returned 0 bytes, expected 16".into(),
                ));
            }
            Ok(VideoFrame {
                width: 2,
                height: 2,
                rgba: [40, 20, 30, 255].repeat(4),
            })
        }
    }

    #[test]
    fn playing_seek_to_end_stops_and_reports_end_once() -> TestResult {
        let duration = Duration::from_secs(2);
        let mut video = VideoRenderable::from_decoder(
            Box::new(ScriptedDecoder::new(duration, None)),
            VideoRenderableOptions::default(),
        )?;
        assert!(!video.ended());
        assert!(!video.take_ended());

        for position in [duration, Duration::from_secs(5)] {
            video.play();
            assert!(!video.ended());
            video.seek(position)?;
            assert_eq!(video.current_time(), duration);
            assert!(
                !video.playing(),
                "seeking to end while playing must stop playback"
            );
            assert!(video.ended());
            video.pause();
            assert!(
                video.take_ended(),
                "pause must not discard the pending end report"
            );
            assert!(!video.take_ended());
        }

        video.seek(Duration::from_millis(500))?;
        video.seek(duration)?;
        assert!(!video.playing());
        assert!(!video.ended());
        assert!(!video.take_ended());

        video.set_looping(true);
        video.play();
        video.seek(duration)?;
        assert!(video.playing());
        assert!(!video.ended());
        assert!(!video.take_ended());

        let mut failing = VideoRenderable::from_decoder(
            Box::new(ScriptedDecoder::new(
                duration,
                Some(Duration::from_millis(1900)),
            )),
            VideoRenderableOptions::default(),
        )?;
        failing.play();
        assert!(matches!(
            failing.seek(duration),
            Err(VideoError::DecodeFailed(_))
        ));
        assert!(!failing.playing());
        assert!(!failing.ended());
        assert!(!failing.take_ended());
        Ok(())
    }
}

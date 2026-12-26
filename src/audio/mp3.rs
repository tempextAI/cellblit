//! Pure-Rust MP3 decoding behind the non-default `audio` feature.
//!
//! The rest of this module tree decodes WAV in-crate. MP3 is not a format a
//! renderer should hand-roll, so this is the one place the audio subsystem
//! leans on an external decoder: `nanomp3`, a pure-Rust translation of
//! minimp3 with no C, no FFI and no transitive dependencies.
//!
//! The output is an ordinary [`DecodedSound`], the same interleaved `f32`
//! representation WAV decoding produces, so a decoded MP3 is indistinguishable
//! downstream.

use crate::audio::wav::DecodedSound;
use crate::audio::{AudioError, MAX_PCM_SAMPLES};
use nanomp3::{Decoder, MAX_SAMPLES_PER_FRAME};

/// Decode an MP3 payload into interleaved `f32` samples.
///
/// Leading ID3v2 tags and arbitrary junk before the first frame are skipped,
/// which is what a real file needs: an MP3 that came from a tagger does not
/// start with a frame header.
///
/// # Errors
///
/// Returns [`AudioError::MalformedMp3`] when no frame can be decoded at all,
/// and [`AudioError::UnsupportedMp3`] when the stream changes sample rate or
/// channel count part way through, which this crate's single-format
/// [`DecodedSound`] cannot represent.
pub fn decode_mp3(bytes: &[u8]) -> Result<DecodedSound, AudioError> {
    let body = skip_id3v2(bytes);

    let mut decoder = Decoder::new();
    let mut pcm = [0.0_f32; MAX_SAMPLES_PER_FRAME];
    let mut samples: Vec<f32> = Vec::new();
    let mut format: Option<(u16, u32)> = None;

    let mut offset = 0usize;
    while offset < body.len() {
        let (consumed, frame) = decoder.decode(&body[offset..], &mut pcm);

        if let Ok(info) = frame {
            let channels = info.channels.num().into();
            let rate = info.sample_rate;
            let sample_count = info.samples_produced.saturating_mul(usize::from(channels));

            match format {
                None => format = Some((channels, rate)),
                Some((known_channels, known_rate)) => {
                    if known_channels != channels || known_rate != rate {
                        return Err(AudioError::UnsupportedMp3(format!(
                            "stream changes format part way through: {known_channels} channels at \
                             {known_rate} Hz became {channels} channels at {rate} Hz"
                        )));
                    }
                }
            }

            if samples.len() + sample_count > MAX_PCM_SAMPLES {
                return Err(AudioError::UnsupportedMp3(format!(
                    "decoded audio exceeds the {MAX_PCM_SAMPLES} sample bound"
                )));
            }
            samples.extend_from_slice(&pcm[..sample_count]);
        }

        if consumed == 0 {
            // The decoder found no frame and consumed nothing. There is no
            // more usable audio in what remains, so stop rather than spin.
            break;
        }
        offset += consumed;
    }

    let Some((channels, sample_rate)) = format else {
        return Err(AudioError::MalformedMp3(
            "no decodable MPEG audio frame found".to_string(),
        ));
    };

    Ok(DecodedSound {
        samples,
        channels,
        sample_rate,
    })
}

/// Skip a leading ID3v2 tag, if there is one.
///
/// The tag header is `"ID3"`, two version bytes, one flag byte, and a
/// four-byte synchsafe length that counts the bytes after the header. A
/// truncated or nonsensical tag is left alone so the decoder can report on the
/// payload rather than this function silently eating all of it.
fn skip_id3v2(bytes: &[u8]) -> &[u8] {
    if bytes.len() < 10 || &bytes[..3] != b"ID3" {
        return bytes;
    }
    // Synchsafe: seven bits per byte, high bit always clear.
    if bytes[6..10].iter().any(|byte| byte & 0x80 != 0) {
        return bytes;
    }
    let size = bytes[6..10]
        .iter()
        .fold(0usize, |acc, byte| (acc << 7) | usize::from(*byte));
    let end = 10usize.saturating_add(size);
    bytes.get(end..).unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build one MPEG-1 Layer III frame to spec: 128 kbit/s, 44100 Hz, mono,
    /// no CRC. Zeroed side information means every granule has no main data,
    /// which is a legal encoding of silence, so this is a real bitstream a
    /// conforming decoder must accept rather than a handful of magic bytes.
    ///
    /// This hand-built stream covers the spec-level cases precisely because
    /// every field in it is chosen. Encoder-produced fixture coverage is
    /// deferred until redistribution rights are verified.
    fn silent_frame() -> Vec<u8> {
        // 144 * bitrate / sample_rate, no padding.
        let frame_len = 144 * 128_000 / 44_100;
        let mut frame = vec![0u8; frame_len];
        frame[0] = 0xFF; // sync
        frame[1] = 0xFB; // sync, MPEG-1, Layer III, no CRC
        frame[2] = 0x90; // 128 kbit/s, 44100 Hz, no padding
        frame[3] = 0xC0; // mono
        // Bytes 4..21 are the mono side information; all zero is valid.
        frame
    }

    fn silent_stream(frames: usize) -> Vec<u8> {
        let mut stream = Vec::new();
        for _ in 0..frames {
            stream.extend_from_slice(&silent_frame());
        }
        stream
    }

    #[test]
    fn test_frame_length_is_the_spec_value() {
        assert_eq!(silent_frame().len(), 417);
    }

    #[test]
    fn test_decode_reports_the_encoded_format_and_duration() -> Result<(), AudioError> {
        // Ten frames of MPEG-1 Layer III is 10 * 1152 samples.
        let decoded = decode_mp3(&silent_stream(10))?;
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.frames(), 10 * 1152);

        // Known duration: 11520 frames at 44100 Hz is just over 261 ms.
        let millis = decoded.frames() as f64 / f64::from(decoded.sample_rate) * 1000.0;
        assert!(
            (261.0..262.0).contains(&millis),
            "unexpected duration {millis} ms"
        );
        Ok(())
    }

    #[test]
    fn test_leading_id3v2_tag_is_skipped() -> Result<(), AudioError> {
        let mut tagged = vec![b'I', b'D', b'3', 4, 0, 0];
        // Synchsafe length of 16 bytes of tag body.
        tagged.extend_from_slice(&[0, 0, 0, 16]);
        tagged.extend_from_slice(&[0u8; 16]);
        tagged.extend_from_slice(&silent_stream(2));

        let decoded = decode_mp3(&tagged)?;
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.frames(), 2 * 1152);
        Ok(())
    }

    #[test]
    fn test_junk_before_the_first_frame_is_skipped() -> Result<(), AudioError> {
        let clean = silent_stream(2);
        let expected = decode_mp3(&clean)?;

        let mut stream = vec![0x00, 0x11, 0x22, 0x33, 0x44];
        stream.extend_from_slice(&clean);
        let decoded = decode_mp3(&stream)?;
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.frames(), 2 * 1152);
        assert_eq!(decoded.samples.len(), 2 * 1152);
        assert_eq!(decoded, expected);
        Ok(())
    }

    #[test]
    fn test_empty_input_is_rejected_without_panic() {
        assert!(matches!(decode_mp3(&[]), Err(AudioError::MalformedMp3(_))));
    }

    #[test]
    fn test_non_audio_input_is_rejected_without_panic() {
        let not_audio = b"this is not an MPEG audio stream, not even a little";
        assert!(matches!(
            decode_mp3(not_audio),
            Err(AudioError::MalformedMp3(_))
        ));
    }

    #[test]
    fn test_truncated_frame_is_rejected_without_panic() {
        let frame = silent_frame();
        let truncated = &frame[..20];
        // Either it decodes nothing or it reports malformed input. It must not
        // panic and must not hang.
        assert!(decode_mp3(truncated).is_err());
    }

    #[test]
    fn test_a_wav_payload_is_rejected_rather_than_misread() {
        let wav = crate::audio::wav::encode_pcm16_wav(&[0.0, 0.1, -0.1], 1, 44_100);
        assert!(decode_mp3(&wav).is_err());
    }

    #[test]
    fn test_id3v2_header_with_a_bad_length_is_left_alone() -> Result<(), AudioError> {
        // High bit set in the length makes it not synchsafe, so the tag is not
        // trusted and the payload is decoded as-is.
        let clean = silent_stream(3);
        let mut bogus = vec![b'I', b'D', b'3', 4, 0, 0, 0x80, 0, 0, 0];
        bogus.extend_from_slice(&clean);
        assert_eq!(skip_id3v2(&bogus), bogus.as_slice());

        // The bogus header bytes are junk the decoder skips past.
        let decoded = decode_mp3(&bogus)?;
        let expected = decode_mp3(&clean)?;
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.frames(), 3 * 1152);
        assert_eq!(decoded.samples.len(), 3 * 1152);
        assert_eq!(decoded, expected);
        Ok(())
    }
}

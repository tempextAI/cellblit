//! Hand-rolled WAV decoding (and a small PCM16 encoder for fixtures).
//!
//! Bounded scope: uncompressed PCM at 16, 24, or 32 bits per sample and
//! IEEE float32, any channel count (mono and stereo are the tested
//! paths). Everything else is a typed [`AudioError`].

use super::AudioError;

/// PCM audio decoded to interleaved `f32` samples in `[-1.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedSound {
    /// Interleaved samples, `channels` values per frame.
    pub samples: Vec<f32>,
    /// Number of interleaved channels (1 = mono, 2 = stereo).
    pub channels: u16,
    /// Sample rate in frames per second.
    pub sample_rate: u32,
}

impl DecodedSound {
    /// Number of whole frames in the sound.
    #[must_use]
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    /// Resident decoded PCM buffer size in bytes (`samples.len() * size_of::<f32>()`).
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.samples
            .len()
            .saturating_mul(std::mem::size_of::<f32>())
    }
}

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

/// Decode a RIFF/WAVE payload into interleaved `f32` samples.
///
/// Supports PCM 16/24/32-bit integers and 32-bit IEEE float, with any
/// non-zero channel count.
///
/// # Errors
///
/// Returns [`AudioError::MalformedWav`] when the container structure is
/// invalid (bad magic, truncated chunks, missing `fmt ` or `data`), and
/// [`AudioError::UnsupportedWav`] for formats outside the bounded scope
/// (compressed audio, unsupported bit depths, zero channels).
pub fn decode_wav(bytes: &[u8]) -> Result<DecodedSound, AudioError> {
    if bytes.len() < 12 {
        return Err(AudioError::MalformedWav("shorter than RIFF header".into()));
    }
    if &bytes[0..4] != b"RIFF" {
        return Err(AudioError::MalformedWav("missing RIFF magic".into()));
    }
    if &bytes[8..12] != b"WAVE" {
        return Err(AudioError::MalformedWav("missing WAVE magic".into()));
    }

    let mut fmt: Option<FmtChunk> = None;
    let mut data: Option<&[u8]> = None;
    let mut offset = 12usize;

    // Walk the chunk list. Chunks are word-aligned: a chunk with an odd
    // byte count is followed by one pad byte.
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = read_u32(bytes, offset + 4) as usize;
        let body_start = offset + 8;
        let body_end = body_start
            .checked_add(size)
            .ok_or_else(|| AudioError::MalformedWav("chunk size overflows the payload".into()))?;
        if body_end > bytes.len() {
            return Err(AudioError::MalformedWav(format!(
                "chunk `{}` is truncated",
                String::from_utf8_lossy(id)
            )));
        }
        let body = &bytes[body_start..body_end];
        match id {
            b"fmt " => fmt = Some(parse_fmt(body)?),
            b"data" => data = Some(body),
            _ => {}
        }
        offset = body_end + (size & 1);
    }

    let fmt = fmt.ok_or_else(|| AudioError::MalformedWav("missing `fmt ` chunk".into()))?;
    let data = data.ok_or_else(|| AudioError::MalformedWav("missing `data` chunk".into()))?;

    let bytes_per_sample = usize::from(fmt.bits_per_sample / 8);
    let frame_bytes = bytes_per_sample * usize::from(fmt.channels);
    if frame_bytes == 0 {
        return Err(AudioError::UnsupportedWav("zero-sized frames".into()));
    }
    // Ignore a trailing partial frame instead of failing the whole file.
    let usable = data.len() - (data.len() % frame_bytes);
    let sample_count = usable / bytes_per_sample;
    let mut samples = Vec::with_capacity(sample_count);

    match (fmt.format, fmt.bits_per_sample) {
        (WAVE_FORMAT_PCM, 16) => {
            for chunk in data[..usable].as_chunks::<2>().0 {
                let value = i16::from_le_bytes([chunk[0], chunk[1]]);
                samples.push(f32::from(value) / 32768.0);
            }
        }
        (WAVE_FORMAT_PCM, 24) => {
            for chunk in data[..usable].as_chunks::<3>().0 {
                // Sign-extend the 24-bit value through the top of an i32.
                let value = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                samples.push(value as f32 / 8_388_608.0);
            }
        }
        (WAVE_FORMAT_PCM, 32) => {
            for chunk in data[..usable].as_chunks::<4>().0 {
                let value = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                samples.push(value as f32 / 2_147_483_648.0);
            }
        }
        (WAVE_FORMAT_IEEE_FLOAT, 32) => {
            for chunk in data[..usable].as_chunks::<4>().0 {
                let value = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                // Malformed float payloads must not poison the mixer.
                samples.push(if value.is_finite() {
                    value.clamp(-1.0, 1.0)
                } else {
                    0.0
                });
            }
        }
        (format, bits) => {
            return Err(AudioError::UnsupportedWav(format!(
                "format code {format} at {bits} bits per sample"
            )));
        }
    }

    Ok(DecodedSound {
        samples,
        channels: fmt.channels,
        sample_rate: fmt.sample_rate,
    })
}

/// Largest channel count the encoder accepts. No real device or fixture
/// needs more than a handful of channels; the cap exists only to keep
/// `block_align` (a `u16` WAV header field) from overflowing on malformed
/// or out-of-range input.
const MAX_ENCODE_CHANNELS: u16 = 1024;

/// Encode interleaved `f32` samples as a PCM16 WAV payload.
///
/// This is the fixture builder used by the unit tests and the bounded
/// demos; it mirrors the `buildMonoPcm16Wav` helper in the upstream test
/// suite. Samples are clamped to `[-1.0, 1.0]`. `channels` is clamped to
/// `1..=MAX_ENCODE_CHANNELS` so the header fields stay internally
/// consistent instead of overflowing on bad input.
#[must_use]
pub fn encode_pcm16_wav(samples: &[f32], channels: u16, sample_rate: u32) -> Vec<u8> {
    let channels = channels.clamp(1, MAX_ENCODE_CHANNELS);
    let data_len = samples.len() * 2;
    let byte_rate = sample_rate
        .saturating_mul(u32::from(channels))
        .saturating_mul(2);
    let block_align = channels * 2;

    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let value = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

struct FmtChunk {
    format: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
}

fn parse_fmt(body: &[u8]) -> Result<FmtChunk, AudioError> {
    if body.len() < 16 {
        return Err(AudioError::MalformedWav("`fmt ` chunk too short".into()));
    }
    let format = read_u16(body, 0);
    let channels = read_u16(body, 2);
    let sample_rate = read_u32(body, 4);
    let bits_per_sample = read_u16(body, 14);
    if channels == 0 {
        return Err(AudioError::UnsupportedWav("zero channels".into()));
    }
    if sample_rate == 0 {
        return Err(AudioError::UnsupportedWav("zero sample rate".into()));
    }
    Ok(FmtChunk {
        format,
        channels,
        sample_rate,
        bits_per_sample,
    })
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.001,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn decodes_pcm16_mono_round_trip() -> Result<(), AudioError> {
        let source = [0.0f32, 0.25, -0.25, 0.5, -0.5, 0.0];
        let wav = encode_pcm16_wav(&source, 1, 48_000);
        let decoded = decode_wav(&wav)?;
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.sample_rate, 48_000);
        assert_eq!(decoded.frames(), 6);
        assert_eq!(decoded.samples.len(), source.len());
        for (actual, expected) in decoded.samples.iter().zip(source.iter()) {
            assert_close(*actual, *expected);
        }
        Ok(())
    }

    #[test]
    fn decodes_pcm16_stereo_interleaving() -> Result<(), AudioError> {
        let source = [0.5f32, -0.5, 0.25, -0.25];
        let wav = encode_pcm16_wav(&source, 2, 44_100);
        let decoded = decode_wav(&wav)?;
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.sample_rate, 44_100);
        assert_eq!(decoded.frames(), 2);
        assert_eq!(decoded.samples.len(), 4);
        assert_close(decoded.samples[0], 0.5);
        assert_close(decoded.samples[1], -0.5);
        assert_close(decoded.samples[2], 0.25);
        assert_close(decoded.samples[3], -0.25);
        Ok(())
    }

    #[test]
    fn encode_pcm16_wav_clamps_out_of_range_channels() {
        // Reproducer: an absurd channel count must not panic and must not
        // produce a header whose block_align wrapped past its u16 field.
        let wav = encode_pcm16_wav(&[0.5], 40_000, 48_000);
        let channels = u16::from_le_bytes([wav[22], wav[23]]);
        let block_align = u16::from_le_bytes([wav[32], wav[33]]);
        assert_eq!(channels, MAX_ENCODE_CHANNELS);
        assert_eq!(block_align, MAX_ENCODE_CHANNELS * 2);
        // Header stays internally consistent: block_align divides evenly
        // by channels and matches the bytes-per-frame the header claims.
        assert_eq!(block_align % channels, 0);
    }

    #[test]
    fn decodes_pcm24() -> Result<(), AudioError> {
        // One mono frame at exactly half scale: 0x400000 = 4194304.
        let mut wav = header_for(1, 8_000, 24, WAVE_FORMAT_PCM, 3);
        wav.extend_from_slice(&[0x00, 0x00, 0x40]);
        // Word alignment pad for the odd-sized data chunk.
        wav.push(0);
        let decoded = decode_wav(&wav)?;
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.sample_rate, 8_000);
        assert_eq!(decoded.frames(), 1);
        assert_eq!(decoded.samples.len(), 1);
        assert!((decoded.samples[0] - 0.5).abs() < 0.001);
        assert_close(decoded.samples[0], 0.5);
        Ok(())
    }

    #[test]
    fn decodes_pcm32_and_float32() -> Result<(), AudioError> {
        let mut int_wav = header_for(1, 8_000, 32, WAVE_FORMAT_PCM, 4);
        int_wav.extend_from_slice(&i32::MIN.to_le_bytes());
        let int_decoded = decode_wav(&int_wav)?;
        let expected_min = -1.0_f32;
        assert_eq!(int_decoded.channels, 1);
        assert_eq!(int_decoded.sample_rate, 8_000);
        assert_eq!(int_decoded.frames(), 1);
        assert!((int_decoded.samples[0] - expected_min).abs() < 0.001);
        assert_close(int_decoded.samples[0], -1.0);

        let mut float_wav = header_for(1, 8_000, 32, WAVE_FORMAT_IEEE_FLOAT, 8);
        float_wav.extend_from_slice(&0.75f32.to_le_bytes());
        // Non-finite input must decode to silence, not poison the mixer.
        float_wav.extend_from_slice(&f32::NAN.to_le_bytes());
        let float_decoded = decode_wav(&float_wav)?;
        assert_eq!(float_decoded.channels, 1);
        assert_eq!(float_decoded.sample_rate, 8_000);
        assert_eq!(float_decoded.frames(), 2);
        assert!((float_decoded.samples[0] - 0.75).abs() < 0.001);
        assert!(float_decoded.samples[1].is_finite());
        assert!(float_decoded.samples[1].abs() < 0.001);
        assert_close(float_decoded.samples[0], 0.75);
        assert_close(float_decoded.samples[1], 0.0);
        Ok(())
    }

    #[test]
    fn rejects_malformed_payloads() {
        assert!(matches!(
            decode_wav(b"RIF"),
            Err(AudioError::MalformedWav(_))
        ));
        assert!(matches!(
            decode_wav(b"JUNKxxxxWAVE"),
            Err(AudioError::MalformedWav(_))
        ));
        // Valid magic but no chunks at all.
        assert!(matches!(
            decode_wav(b"RIFF\x04\x00\x00\x00WAVE"),
            Err(AudioError::MalformedWav(_))
        ));
        // A data chunk whose declared size runs past the payload.
        let mut truncated = header_for(1, 8_000, 16, WAVE_FORMAT_PCM, 100);
        truncated.extend_from_slice(&[0u8; 4]);
        assert!(matches!(
            decode_wav(&truncated),
            Err(AudioError::MalformedWav(_))
        ));
    }

    #[test]
    fn rejects_unsupported_formats() {
        // Compression code 2 (ADPCM) is out of the bounded scope.
        let mut adpcm = header_for(1, 8_000, 16, 2, 2);
        adpcm.extend_from_slice(&[0u8; 2]);
        assert!(matches!(
            decode_wav(&adpcm),
            Err(AudioError::UnsupportedWav(_))
        ));
        // 8-bit PCM is out of scope too.
        let mut eight = header_for(1, 8_000, 8, WAVE_FORMAT_PCM, 2);
        eight.extend_from_slice(&[0u8; 2]);
        assert!(matches!(
            decode_wav(&eight),
            Err(AudioError::UnsupportedWav(_))
        ));
    }

    #[test]
    fn parse_fmt_rejects_a_truncated_chunk() {
        assert!(matches!(
            parse_fmt(&[0; 15]),
            Err(AudioError::MalformedWav(_))
        ));
    }

    /// Build a WAV header advertising `data_len` bytes of sample data.
    fn header_for(
        channels: u16,
        sample_rate: u32,
        bits: u16,
        format: u16,
        data_len: u32,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&format.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(
            &(sample_rate * u32::from(channels) * u32::from(bits) / 8).to_le_bytes(),
        );
        out.extend_from_slice(&(channels * bits / 8).to_le_bytes());
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        out
    }
}

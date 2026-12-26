//! Hand-rolled radix-2 FFT and the spectrum band helper.
//!
//! This ports the analysis half of the upstream `AudioSpectrum` example
//! helper: a Hann-windowed 2048-point FFT reduced to eight frequency
//! bands on a fixed dBFS scale with attack/decay smoothing and falling
//! band peaks. Rendering stays in the demos; this module only produces
//! numbers.

/// FFT length used by the analyzer (power of two).
pub const FFT_SIZE: usize = 2048;

/// Band center frequencies in Hz, matching the upstream helper.
pub const BAND_CENTERS: [f32; 8] = [
    63.0, 160.0, 400.0, 1_000.0, 2_500.0, 6_000.0, 12_000.0, 16_000.0,
];

const PEAK_FALLOFF: f32 = 0.04;
const DECAY: f32 = 0.94;
const DB_FLOOR: f32 = -72.0;
const DB_CEILING: f32 = 0.0;

/// In-place iterative radix-2 FFT over split real/imaginary arrays.
///
/// The slices must share a power-of-two length; anything else leaves the
/// input untouched. Forward transform, no normalization.
pub fn fft_radix2(real: &mut [f32], imaginary: &mut [f32]) {
    let n = real.len();
    if n < 2 || !n.is_power_of_two() || imaginary.len() != n {
        return;
    }

    // Bit-reversal permutation.
    let bits = n.trailing_zeros();
    for index in 0..n {
        let swapped = index.reverse_bits() >> (usize::BITS - bits);
        if swapped > index {
            real.swap(index, swapped);
            imaginary.swap(index, swapped);
        }
    }

    // Butterfly passes. Twiddles come from f64 trigonometry to keep the
    // accumulated error small at 2048 points.
    let mut width = 2usize;
    while width <= n {
        let half = width / 2;
        let step = std::f64::consts::TAU / width as f64;
        for start in (0..n).step_by(width) {
            for offset in 0..half {
                let angle = step * offset as f64;
                let (twiddle_re, twiddle_im) = ((angle.cos()) as f32, (-angle.sin()) as f32);
                let even = start + offset;
                let odd = even + half;
                let odd_re = real[odd] * twiddle_re - imaginary[odd] * twiddle_im;
                let odd_im = real[odd] * twiddle_im + imaginary[odd] * twiddle_re;
                real[odd] = real[even] - odd_re;
                imaginary[odd] = imaginary[even] - odd_im;
                real[even] += odd_re;
                imaginary[even] += odd_im;
            }
        }
        width *= 2;
    }
}

/// How to advance the analyzer for one display frame.
#[derive(Debug, Clone, Copy)]
pub enum SpectrumUpdate<'a> {
    /// Analyze fresh interleaved PCM (needs at least
    /// `FFT_SIZE * channels` samples; shorter input is a hold, as is a
    /// channel count that overflows the product).
    Analyze {
        /// Interleaved PCM block.
        pcm: &'a [f32],
        /// Interleaved channel count (zero is treated as a hold).
        channels: usize,
    },
    /// Keep the current bands.
    Hold,
    /// Let the bands decay toward silence.
    Decay,
}

/// Eight-band spectrum analyzer over a Hann-windowed radix-2 FFT.
#[derive(Debug, Clone)]
pub struct SpectrumAnalyzer {
    sample_rate: f32,
    window: Vec<f32>,
    window_sum: f32,
    real: Vec<f32>,
    imaginary: Vec<f32>,
    bands: [f32; BAND_CENTERS.len()],
    band_peaks: [f32; BAND_CENTERS.len()],
}

impl SpectrumAnalyzer {
    /// Create an analyzer for signals at `sample_rate`.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let mut window = Vec::with_capacity(FFT_SIZE);
        let mut window_sum = 0.0f32;
        for index in 0..FFT_SIZE {
            let value = 0.5
                * (1.0 - (std::f32::consts::TAU * index as f32 / (FFT_SIZE as f32 - 1.0)).cos());
            window.push(value);
            window_sum += value;
        }
        Self {
            sample_rate: sample_rate.max(1) as f32,
            window,
            window_sum,
            real: vec![0.0; FFT_SIZE],
            imaginary: vec![0.0; FFT_SIZE],
            bands: [0.0; BAND_CENTERS.len()],
            band_peaks: [0.0; BAND_CENTERS.len()],
        }
    }

    /// Advance the analyzer by one display frame.
    pub fn update(&mut self, update: SpectrumUpdate<'_>) {
        match update {
            SpectrumUpdate::Analyze { pcm, channels } => {
                // `checked_mul`, not `*`: release builds do not check
                // multiplication overflow, and a wrapped product would let a
                // short `pcm` pass this guard and leave `analyze` indexing
                // past its end.
                let needed = FFT_SIZE.checked_mul(channels);
                if channels > 0 && needed.is_some_and(|needed| pcm.len() >= needed) {
                    self.analyze(pcm, channels);
                }
            }
            SpectrumUpdate::Hold => {}
            SpectrumUpdate::Decay => {
                for band in &mut self.bands {
                    *band *= DECAY;
                }
            }
        }
        for (peak, band) in self.band_peaks.iter_mut().zip(self.bands.iter()) {
            *peak = band.max(*peak - PEAK_FALLOFF);
        }
    }

    /// Current band levels in `[0.0, 1.0]`, low band first.
    #[must_use]
    pub fn bands(&self) -> &[f32; BAND_CENTERS.len()] {
        &self.bands
    }

    /// Falling per-band peak markers in `[0.0, 1.0]`.
    #[must_use]
    pub fn band_peaks(&self) -> &[f32; BAND_CENTERS.len()] {
        &self.band_peaks
    }

    /// Reset all bands and peaks to silence.
    pub fn reset(&mut self) {
        self.bands = [0.0; BAND_CENTERS.len()];
        self.band_peaks = [0.0; BAND_CENTERS.len()];
    }

    fn analyze(&mut self, pcm: &[f32], channels: usize) {
        // Mono-mix and window the first FFT_SIZE frames.
        for index in 0..FFT_SIZE {
            let base = index * channels;
            let mut sample = 0.0f32;
            for channel in 0..channels {
                sample += pcm[base + channel];
            }
            self.real[index] = (sample / channels as f32) * self.window[index];
            self.imaginary[index] = 0.0;
        }
        fft_radix2(&mut self.real, &mut self.imaginary);

        for (band, &center) in BAND_CENTERS.iter().enumerate() {
            let previous = band.checked_sub(1).map(|i| BAND_CENTERS[i]);
            let next = BAND_CENTERS.get(band + 1).copied();
            // Geometric-mean band edges, mirroring the upstream helper.
            let low = previous.map_or_else(
                || center / (next.unwrap_or(center * 2.0) / center).sqrt(),
                |value| (value * center).sqrt(),
            );
            let high = next.map_or_else(
                || center * (center / previous.unwrap_or(center / 2.0)).sqrt(),
                |value| (center * value).sqrt(),
            );
            let first_bin = (((low * FFT_SIZE as f32) / self.sample_rate).floor() as usize).max(1);
            let last_bin =
                ((((high * FFT_SIZE as f32) / self.sample_rate).ceil()) as usize).min(FFT_SIZE / 2);
            let mut magnitude = 0.0f32;
            for bin in first_bin..last_bin {
                let power =
                    self.real[bin] * self.real[bin] + self.imaginary[bin] * self.imaginary[bin];
                magnitude = magnitude.max(2.0 * power.sqrt() / self.window_sum);
            }

            // Fixed dBFS scale with asymmetric attack/decay smoothing.
            let decibels = 20.0 * magnitude.max(1e-8).log10();
            let incoming = ((decibels - DB_FLOOR) / (DB_CEILING - DB_FLOOR)).clamp(0.0, 1.0);
            let current = self.bands[band];
            self.bands[band] = if incoming > current {
                incoming
            } else {
                current * 0.8 + incoming * 0.2
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The analyze guard must reject a channel count whose `FFT_SIZE *
    // channels` product wraps. `analyze` indexes `pcm[index * channels +
    // channel]` with no further length check, so a guard defeated by its own
    // overflow reads past the end of the buffer.
    #[test]
    fn analyze_guard_rejects_an_overflowing_channel_count() {
        let mut analyzer = SpectrumAnalyzer::new(48_000);
        let pcm = vec![0.5f32; FFT_SIZE * 2];
        // FFT_SIZE * channels wraps to zero, which an unchecked guard reads as
        // "any buffer is long enough".
        let channels = usize::MAX / FFT_SIZE + 1;
        analyzer.update(SpectrumUpdate::Analyze {
            pcm: &pcm,
            channels,
        });
        assert!(
            analyzer
                .bands()
                .iter()
                .all(|band| band.abs() < f32::EPSILON),
            "the rejected update must leave the bands silent"
        );
    }

    // A pure sine at an exact bin frequency lands its energy in that bin.
    #[test]
    fn fft_pure_sine_lands_in_the_right_bin() {
        let target_bin = 64usize;
        let mut real: Vec<f32> = (0..FFT_SIZE)
            .map(|n| (std::f32::consts::TAU * target_bin as f32 * n as f32 / FFT_SIZE as f32).sin())
            .collect();
        let mut imaginary = vec![0.0f32; FFT_SIZE];
        fft_radix2(&mut real, &mut imaginary);

        let magnitudes: Vec<f32> = (0..FFT_SIZE / 2)
            .map(|bin| real[bin].hypot(imaginary[bin]))
            .collect();
        let loudest = magnitudes
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(bin, _)| bin);
        assert_eq!(loudest, target_bin);
        // A sine of amplitude 1 concentrates N/2 in the bin.
        assert!((magnitudes[target_bin] - FFT_SIZE as f32 / 2.0).abs() < 1.0);
    }

    // A constant (DC) signal concentrates in bin zero.
    #[test]
    fn fft_dc_concentrates_in_bin_zero() {
        let mut real = vec![0.5f32; FFT_SIZE];
        let mut imaginary = vec![0.0f32; FFT_SIZE];
        fft_radix2(&mut real, &mut imaginary);
        assert!((real[0] - 0.5 * FFT_SIZE as f32).abs() < 0.01);
        for bin in 1..8 {
            assert!(real[bin].abs() < 0.01);
        }
    }

    // Mismatched or non-power-of-two input is left untouched.
    #[test]
    fn fft_rejects_invalid_lengths() {
        let mut real = vec![1.0f32; 6];
        let mut imaginary = vec![0.0f32; 6];
        fft_radix2(&mut real, &mut imaginary);
        assert_eq!(real, vec![1.0f32; 6]);
    }

    // Upstream AudioSpectrum semantics: a 1 kHz tone drives the 1 kHz
    // band harder than every other band.
    #[test]
    fn analyzer_maps_tone_to_matching_band() {
        let sample_rate = 48_000u32;
        let pcm: Vec<f32> = (0..FFT_SIZE)
            .map(|n| 0.8 * (std::f32::consts::TAU * 1_000.0 * n as f32 / sample_rate as f32).sin())
            .collect();
        let mut analyzer = SpectrumAnalyzer::new(sample_rate);
        analyzer.update(SpectrumUpdate::Analyze {
            pcm: &pcm,
            channels: 1,
        });
        let bands = analyzer.bands();
        let loudest = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(band, _)| band);
        assert_eq!(loudest, 3, "1 kHz belongs to band 3, got {bands:?}");
        assert!(bands[3] > 0.5);
    }

    // Decay mode shrinks bands; peaks fall by the fixed falloff but never
    // below the band level.
    #[test]
    fn decay_and_peak_falloff() {
        let mut analyzer = SpectrumAnalyzer::new(48_000);
        let pcm: Vec<f32> = (0..FFT_SIZE)
            .map(|n| 0.8 * (std::f32::consts::TAU * 1_000.0 * n as f32 / 48_000.0).sin())
            .collect();
        analyzer.update(SpectrumUpdate::Analyze {
            pcm: &pcm,
            channels: 1,
        });
        let before = analyzer.bands()[3];
        let peak_before = analyzer.band_peaks()[3];
        analyzer.update(SpectrumUpdate::Decay);
        let after = analyzer.bands()[3];
        assert!(after < before);
        assert!((analyzer.band_peaks()[3] - (peak_before - PEAK_FALLOFF).max(after)).abs() < 1e-6);
        // Hold keeps bands unchanged.
        analyzer.update(SpectrumUpdate::Hold);
        assert!((analyzer.bands()[3] - after).abs() < 1e-6);
        // Reset returns to silence.
        analyzer.reset();
        assert!(
            analyzer
                .bands()
                .iter()
                .all(|band| band.abs() < f32::EPSILON)
        );
    }

    // Short or channel-less input is treated as a hold, never a panic.
    #[test]
    fn analyzer_ignores_short_input() {
        let mut analyzer = SpectrumAnalyzer::new(48_000);
        analyzer.update(SpectrumUpdate::Analyze {
            pcm: &[0.5; 16],
            channels: 1,
        });
        analyzer.update(SpectrumUpdate::Analyze {
            pcm: &[],
            channels: 0,
        });
        assert!(
            analyzer
                .bands()
                .iter()
                .all(|band| band.abs() < f32::EPSILON)
        );
    }
}

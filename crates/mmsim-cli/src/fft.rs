//! Pure-Rust radix-2 FFT and acoustic signal analysis for headless simulation telemetry.

use std::f64::consts::PI;

/// Dominant harmonic peak detected in the acoustic spectrum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HarmonicPeak {
    pub freq_hz: f64,
    pub rel_magnitude: f64,
}

/// Complete time-domain and spectral summary of simulated mono PCM audio.
#[derive(Clone, Debug, PartialEq)]
pub struct AcousticAnalysis {
    pub sample_count: usize,
    pub sample_rate_hz: u32,
    pub duration_s: f64,
    pub non_finite_samples: usize,
    pub clipping_samples: usize,
    pub peak_amplitude: f64,
    pub peak_dbfs: f64,
    pub rms: f64,
    pub rms_dbfs: f64,
    pub dc_offset: f64,
    pub estimated_fundamental_hz: f64,
    pub spectral_centroid_hz: f64,
    pub high_freq_ratio: f64,
    pub top_harmonics: Vec<HarmonicPeak>,
}

/// Iterative in-place radix-2 Cooley-Tukey FFT (`len` must be a power of two).
pub fn fft_in_place(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert_eq!(n, im.len(), "real and imaginary buffers must have equal length");
    assert!(n.is_power_of_two(), "FFT length must be a power of two");
    if n <= 1 {
        return;
    }

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    // Cooley-Tukey butterfly stages
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle = -2.0 * PI / (len as f64);
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();

        let mut i = 0usize;
        while i < n {
            let mut w_re = 1.0;
            let mut w_im = 0.0;
            for k in 0..half {
                let even = i + k;
                let odd = even + half;
                let t_re = re[odd] * w_re - im[odd] * w_im;
                let t_im = re[odd] * w_im + im[odd] * w_re;
                re[odd] = re[even] - t_re;
                im[odd] = im[even] - t_im;
                re[even] += t_re;
                im[even] += t_im;

                let next_re = w_re * wlen_re - w_im * wlen_im;
                let next_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
                w_im = next_im;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Analyzes time-domain bounds, DC offset, RMS, and spectral harmonics of mono PCM audio.
pub fn analyze_acoustics(samples: &[f32], sample_rate: u32) -> AcousticAnalysis {
    let sample_count = samples.len();
    let sr = f64::from(sample_rate.max(1));
    let duration_s = (sample_count as f64) / sr;

    let mut non_finite_samples = 0usize;
    let mut clipping_samples = 0usize;
    let mut finite_count = 0usize;
    let mut peak_amplitude = 0.0f64;
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;

    for &s in samples {
        if !s.is_finite() {
            non_finite_samples += 1;
            continue;
        }
        let v = f64::from(s);
        let abs_v = v.abs();
        if abs_v > 1.0 {
            clipping_samples += 1;
        }
        if abs_v > peak_amplitude {
            peak_amplitude = abs_v;
        }
        sum += v;
        sum_sq += v * v;
        finite_count += 1;
    }

    let inv_n = if finite_count > 0 { 1.0 / (finite_count as f64) } else { 0.0 };
    let dc_offset = sum * inv_n;
    let rms = (sum_sq * inv_n).sqrt();
    let peak_dbfs = 20.0 * peak_amplitude.max(1e-9).log10();
    let rms_dbfs = 20.0 * rms.max(1e-9).log10();

    if sample_count == 0 || finite_count == 0 || rms < 1e-9 {
        return AcousticAnalysis {
            sample_count,
            sample_rate_hz: sample_rate,
            duration_s,
            non_finite_samples,
            clipping_samples,
            peak_amplitude,
            peak_dbfs,
            rms,
            rms_dbfs,
            dc_offset,
            estimated_fundamental_hz: 0.0,
            spectral_centroid_hz: 0.0,
            high_freq_ratio: 0.0,
            top_harmonics: Vec::new(),
        };
    }

    // Skip initial transient up to 25 ms (or 1/8 of clip) when enough samples exist
    let skip = if sample_count >= 2048 {
        (sample_count / 8).min((sample_rate as usize) / 40)
    } else {
        0
    };
    let slice = &samples[skip..];
    let avail = slice.len().max(1);

    // Choose power-of-two FFT size in [2048, 16384] using largest power <= avail (zero-padded if avail < 2048)
    let mut n_fft = 2048usize;
    while (n_fft << 1) <= 16_384 && (n_fft << 1) <= avail {
        n_fft <<= 1;
    }
    let window_len = avail.min(n_fft);

    let mut re = vec![0.0f64; n_fft];
    let mut im = vec![0.0f64; n_fft];
    let win_denom = (window_len.saturating_sub(1)).max(1) as f64;
    for k in 0..window_len {
        let s = slice[k];
        let val = if s.is_finite() { f64::from(s) - dc_offset } else { 0.0 };
        let hann = 0.5 * (1.0 - (2.0 * PI * (k as f64) / win_denom).cos());
        re[k] = val * hann;
    }

    fft_in_place(&mut re, &mut im);

    let half_bins = n_fft / 2;
    let bin_hz = sr / (n_fft as f64);
    let mut mags = vec![0.0f64; half_bins];
    for i in 0..half_bins {
        mags[i] = (re[i] * re[i] + im[i] * im[i]).sqrt();
    }

    // Dominant peak in [40 Hz, 2000 Hz] with parabolic bin interpolation
    let bin_min = ((40.0 / bin_hz).ceil() as usize).max(1).min(half_bins - 1);
    let bin_max = ((2000.0 / bin_hz).floor() as usize).min(half_bins - 1);
    let mut best_bin = bin_min;
    let mut best_mag = -1.0f64;
    for (b, &m) in mags.iter().enumerate().take(bin_max + 1).skip(bin_min) {
        if m > best_mag {
            best_mag = m;
            best_bin = b;
        }
    }

    let estimated_fundamental_hz = if best_mag <= 1e-12 {
        0.0
    } else if best_bin > 0 && best_bin + 1 < half_bins {
        let m_prev = mags[best_bin - 1];
        let m_curr = mags[best_bin];
        let m_next = mags[best_bin + 1];
        let denom = m_prev - 2.0 * m_curr + m_next;
        let delta = if denom.abs() > 1e-18 {
            (0.5 * (m_prev - m_next) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        ((best_bin as f64) + delta) * bin_hz
    } else {
        (best_bin as f64) * bin_hz
    };

    // Spectral centroid across [40 Hz, 8000 Hz] and high-frequency energy ratio (>750 Hz vs [50..4000 Hz])
    let c_min = ((40.0 / bin_hz).ceil() as usize).max(1).min(half_bins - 1);
    let c_max = ((8000.0 / bin_hz).floor() as usize).min(half_bins - 1);
    let mut cent_num = 0.0f64;
    let mut cent_den = 0.0f64;
    for (b, &m) in mags.iter().enumerate().take(c_max + 1).skip(c_min) {
        let e = m * m;
        cent_num += ((b as f64) * bin_hz) * e;
        cent_den += e;
    }
    let spectral_centroid_hz = if cent_den > 1e-30 { cent_num / cent_den } else { 0.0 };

    let hf_min = ((50.0 / bin_hz).ceil() as usize).max(1).min(half_bins - 1);
    let hf_max = ((4000.0 / bin_hz).floor() as usize).min(half_bins - 1);
    let mut low_e = 0.0f64;
    let mut high_e = 0.0f64;
    for (b, &m) in mags.iter().enumerate().take(hf_max + 1).skip(hf_min) {
        let f = (b as f64) * bin_hz;
        let e = m * m;
        if f < 750.0 {
            low_e += e;
        } else {
            high_e += e;
        }
    }
    let high_freq_ratio = high_e / (low_e + high_e + 1e-30);

    // Top 3 local spectral peaks spaced by at least 30 Hz in [40 Hz, 6000 Hz]
    let p_min = ((40.0 / bin_hz).ceil() as usize).max(2).min(half_bins - 2);
    let p_max = ((6000.0 / bin_hz).floor() as usize).min(half_bins - 2);
    let mut local_peaks: Vec<(f64, f64)> = Vec::new();
    for b in p_min..=p_max {
        if mags[b] > mags[b - 1] && mags[b] >= mags[b + 1] && mags[b] > 1e-12 {
            let m_prev = mags[b - 1];
            let m_curr = mags[b];
            let m_next = mags[b + 1];
            let denom = m_prev - 2.0 * m_curr + m_next;
            let delta = if denom.abs() > 1e-18 {
                (0.5 * (m_prev - m_next) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            };
            local_peaks.push((((b as f64) + delta) * bin_hz, m_curr));
        }
    }
    local_peaks.sort_by(|a, b| b.1.total_cmp(&a.1));

    let norm_peak = local_peaks.first().map(|p| p.1).unwrap_or(1.0).max(1e-12);
    let mut top_harmonics: Vec<HarmonicPeak> = Vec::with_capacity(3);
    for (freq, mag) in local_peaks {
        if top_harmonics
            .iter()
            .all(|chosen| (chosen.freq_hz - freq).abs() >= 30.0)
        {
            top_harmonics.push(HarmonicPeak {
                freq_hz: freq,
                rel_magnitude: mag / norm_peak,
            });
            if top_harmonics.len() >= 3 {
                break;
            }
        }
    }

    AcousticAnalysis {
        sample_count,
        sample_rate_hz: sample_rate,
        duration_s,
        non_finite_samples,
        clipping_samples,
        peak_amplitude,
        peak_dbfs,
        rms,
        rms_dbfs,
        dc_offset,
        estimated_fundamental_hz,
        spectral_centroid_hz,
        high_freq_ratio,
        top_harmonics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_sine(freq_hz: f64, sr: u32, len: usize, amp: f32, dc: f32) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let phase = 2.0 * PI * freq_hz * (i as f64) / f64::from(sr);
                dc + amp * (phase.sin() as f32)
            })
            .collect()
    }

    #[test]
    fn recovers_fundamental_frequencies_accurately() {
        for &target_hz in &[185.0_f64, 330.0_f64] {
            let pcm = synth_sine(target_hz, 48_000, 12_000, 0.5, 0.0);
            let analysis = analyze_acoustics(&pcm, 48_000);
            assert!(
                (analysis.estimated_fundamental_hz - target_hz).abs() < 1.0,
                "expected ~{target_hz} Hz, got {} Hz",
                analysis.estimated_fundamental_hz
            );
            assert!((analysis.rms - 0.5 / std::f64::consts::SQRT_2).abs() < 0.01);
            assert_eq!(analysis.clipping_samples, 0);
            assert_eq!(analysis.non_finite_samples, 0);
        }
    }

    #[test]
    fn detects_dc_clipping_and_silence() {
        let mut clipped = synth_sine(220.0, 48_000, 4_096, 1.25, 0.05);
        clipped[10] = f32::NAN;
        let a = analyze_acoustics(&clipped, 48_000);
        assert!(a.clipping_samples > 0);
        assert_eq!(a.non_finite_samples, 1);
        assert!((a.dc_offset - 0.05).abs() < 0.01);

        let silent = vec![0.0_f32; 4_096];
        let s = analyze_acoustics(&silent, 48_000);
        assert_eq!(s.rms, 0.0);
        assert_eq!(s.estimated_fundamental_hz, 0.0);
        assert!(s.top_harmonics.is_empty());
    }
}

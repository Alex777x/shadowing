use serde::{Deserialize, Serialize};

/// Speaker-normalized pitch contour expressed in semitones relative to speaker median F0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitchContour {
    /// Step size between consecutive frames in milliseconds.
    pub frame_ms: f32,
    /// Speaker's median fundamental frequency in Hz across voiced frames.
    pub median_hz: Option<f32>,
    /// Raw F0 estimates in Hz (`None` for unvoiced / silence).
    pub raw_hz: Vec<Option<f32>>,
    /// Normalized pitch in semitones relative to `median_hz` (`None` for unvoiced / silence).
    pub semitones: Vec<Option<f32>>,
}

const MIN_F0_HZ: f32 = 65.0;
const MAX_F0_HZ: f32 = 500.0;
const YIN_THRESHOLD: f32 = 0.15;
const ABS_MIN_RMS_GATE: f32 = 0.0015;

/// Estimate fundamental frequency (F0) on a single frame using the YIN algorithm.
pub fn estimate_f0_yin(frame: &[f32], sample_rate: u32) -> Option<f32> {
    estimate_f0_yin_with_gate(frame, sample_rate, ABS_MIN_RMS_GATE)
}

fn estimate_f0_yin_with_gate(frame: &[f32], sample_rate: u32, rms_gate: f32) -> Option<f32> {
    if frame.is_empty() || sample_rate == 0 {
        return None;
    }

    let rms = (frame.iter().map(|&s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
    if rms < rms_gate {
        return None;
    }

    let min_tau = ((sample_rate as f32 / MAX_F0_HZ).floor() as usize).max(2);
    let max_tau = ((sample_rate as f32 / MIN_F0_HZ).ceil() as usize).min(frame.len() / 2);
    if max_tau <= min_tau + 2 {
        return None;
    }

    let window_len = frame.len() - max_tau;
    let mut diff = vec![0.0_f32; max_tau + 1];
    for (tau, slot) in diff.iter_mut().enumerate().skip(1) {
        let mut sum = 0.0_f32;
        for j in 0..window_len {
            let delta = frame[j] - frame[j + tau];
            sum += delta * delta;
        }
        *slot = sum;
    }

    // Cumulative mean normalized difference function (CMNDF).
    let mut cmndf = vec![1.0_f32; max_tau + 1];
    let mut running_sum = 0.0_f32;
    for tau in 1..=max_tau {
        running_sum += diff[tau];
        if running_sum > 1e-12 {
            cmndf[tau] = diff[tau] * (tau as f32) / running_sum;
        }
    }

    // Find first dip below threshold, then walk to its local minimum.
    let mut best_tau = None;
    let mut tau = min_tau;
    while tau < max_tau {
        if cmndf[tau] < YIN_THRESHOLD {
            while tau < max_tau && cmndf[tau + 1] < cmndf[tau] {
                tau += 1;
            }
            best_tau = Some(tau);
            break;
        }
        tau += 1;
    }

    let tau_idx = match best_tau {
        Some(t) => t,
        None => {
            // Fallback to global minimum inside valid pitch range if reasonably periodic.
            let mut min_val = f32::MAX;
            let mut min_idx = min_tau;
            for (t, &val) in cmndf.iter().enumerate().take(max_tau + 1).skip(min_tau) {
                if val < min_val {
                    min_val = val;
                    min_idx = t;
                }
            }
            if min_val < 0.35 {
                min_idx
            } else {
                return None;
            }
        }
    };

    // Parabolic interpolation around tau_idx for sub-sample accuracy.
    let better_tau = if tau_idx > min_tau && tau_idx < max_tau {
        let s0 = cmndf[tau_idx - 1];
        let s1 = cmndf[tau_idx];
        let s2 = cmndf[tau_idx + 1];
        let denom = 2.0 * (2.0 * s1 - s2 - s0);
        if denom.abs() > 1e-9 {
            tau_idx as f32 + (s2 - s0) / denom
        } else {
            tau_idx as f32
        }
    } else {
        tau_idx as f32
    };

    if better_tau <= 0.0 {
        return None;
    }

    let hz = sample_rate as f32 / better_tau;
    if (MIN_F0_HZ..=MAX_F0_HZ).contains(&hz) {
        Some(hz)
    } else {
        None
    }
}

/// Extract a median-smoothed, speaker-normalized semitone pitch contour.
pub fn extract_pitch_contour(samples: &[f32], sample_rate: u32) -> PitchContour {
    let frame_ms = 10.0_f32;
    if samples.is_empty() || sample_rate == 0 {
        return PitchContour {
            frame_ms,
            median_hz: None,
            raw_hz: Vec::new(),
            semitones: Vec::new(),
        };
    }

    let hop = ((sample_rate as f32 * 0.010).round() as usize).max(1);
    let win = ((sample_rate as f32 * 0.040).round() as usize).max(32);

    let mut frame_starts = Vec::new();
    let mut frame_rms = Vec::new();
    let mut pos = 0;
    while pos + win <= samples.len() {
        let slice = &samples[pos..pos + win];
        let rms = (slice.iter().map(|&s| s * s).sum::<f32>() / slice.len() as f32).sqrt();
        frame_starts.push(pos);
        frame_rms.push(rms);
        pos += hop;
    }

    if frame_rms.is_empty() {
        return PitchContour {
            frame_ms,
            median_hz: None,
            raw_hz: Vec::new(),
            semitones: Vec::new(),
        };
    }

    let mut sorted_rms = frame_rms.clone();
    sorted_rms.sort_by(f32::total_cmp);
    let p95_idx = ((sorted_rms.len() - 1) as f32 * 0.95).round() as usize;
    let p95_rms = sorted_rms[p95_idx.min(sorted_rms.len() - 1)];
    if p95_rms < ABS_MIN_RMS_GATE {
        return PitchContour {
            frame_ms,
            median_hz: None,
            raw_hz: vec![None; frame_starts.len()],
            semitones: vec![None; frame_starts.len()],
        };
    }

    let rms_gate = (p95_rms * 0.12).max(ABS_MIN_RMS_GATE);
    let raw: Vec<Option<f32>> = frame_starts
        .into_iter()
        .zip(frame_rms)
        .map(|(start, rms)| {
            if rms < rms_gate {
                None
            } else {
                estimate_f0_yin_with_gate(&samples[start..start + win], sample_rate, rms_gate)
            }
        })
        .collect();

    // 5-frame median filter over voiced neighbors to remove isolated octave jumps.
    let mut smoothed = median_smooth_voiced(&raw, 2);

    // Drop isolated 1-frame voiced spikes so unvoiced consonant/click glitches don't skew DTW.
    let snapshot = smoothed.clone();
    for (i, slot) in smoothed.iter_mut().enumerate() {
        if slot.is_some() {
            let prev_none = i == 0 || snapshot[i - 1].is_none();
            let next_none = i + 1 >= snapshot.len() || snapshot[i + 1].is_none();
            if prev_none && next_none {
                *slot = None;
            }
        }
    }

    let mut voiced_hz: Vec<f32> = smoothed.iter().flatten().copied().collect();
    let median_hz = if voiced_hz.is_empty() {
        None
    } else {
        voiced_hz.sort_by(f32::total_cmp);
        Some(voiced_hz[voiced_hz.len() / 2])
    };

    // Fold 1-octave doubling/halving glitches toward speaker median and drop extreme outliers.
    if let Some(med) = median_hz
        && med > 0.0
    {
        for slot in &mut smoothed {
            if let Some(hz) = *slot {
                let st = 12.0 * (hz / med).log2();
                if st > 9.5 && (12.0 * ((hz * 0.5) / med).log2()).abs() < 5.5 {
                    *slot = Some(hz * 0.5);
                } else if st < -9.5 && (12.0 * ((hz * 2.0) / med).log2()).abs() < 5.5 {
                    *slot = Some(hz * 2.0);
                }
            }
        }
        let cleaned_snapshot = smoothed.clone();
        for (i, slot) in smoothed.iter_mut().enumerate() {
            let Some(hz) = *slot else {
                continue;
            };
            let st = 12.0 * (hz / med).log2();
            let left = (1..=3)
                .filter_map(|d| i.checked_sub(d))
                .find_map(|idx| cleaned_snapshot[idx])
                .map(|lhz| 12.0 * (lhz / med).log2());
            let right = (1..=3)
                .filter_map(|d| cleaned_snapshot.get(i + d).copied().flatten())
                .next()
                .map(|rhz| 12.0 * (rhz / med).log2());
            if let (Some(l_st), Some(r_st)) = (left, right)
                && (st - l_st).abs() > 8.5
                && (st - r_st).abs() > 8.5
            {
                *slot = None;
            }
        }
    }

    let semitones = match median_hz {
        Some(med) if med > 0.0 => smoothed
            .iter()
            .map(|opt| opt.map(|hz| (12.0 * (hz / med).log2()).clamp(-18.0, 18.0)))
            .collect(),
        _ => vec![None; smoothed.len()],
    };

    PitchContour {
        frame_ms,
        median_hz,
        raw_hz: smoothed,
        semitones,
    }
}

fn median_smooth_voiced(raw: &[Option<f32>], radius: usize) -> Vec<Option<f32>> {
    let mut out = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        if raw[i].is_none() {
            out.push(None);
            continue;
        }
        let start = i.saturating_sub(radius);
        let end = (i + radius + 1).min(raw.len());
        let mut window: Vec<f32> = raw[start..end].iter().flatten().copied().collect();
        if window.is_empty() {
            out.push(None);
        } else {
            window.sort_by(f32::total_cmp);
            out.push(Some(window[window.len() / 2]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::f32::consts::PI;

    use super::*;

    fn synth_harmonic(freq: f32, sample_rate: u32, duration_s: f32) -> Vec<f32> {
        let count = (sample_rate as f32 * duration_s) as usize;
        (0..count)
            .map(|i| {
                let t = i as f32 / sample_rate as f32;
                0.5 * (2.0 * PI * freq * t).sin() + 0.25 * (2.0 * PI * 2.0 * freq * t).sin()
            })
            .collect()
    }

    #[test]
    fn yin_detects_220_hz_within_tolerance() {
        let samples = synth_harmonic(220.0, 48_000, 0.2);
        let contour = extract_pitch_contour(&samples, 48_000);
        let median = contour.median_hz.expect("voiced contour expected");
        assert!(
            (median - 220.0).abs() <= 3.0,
            "expected ~220 Hz, got {median}"
        );
    }

    #[test]
    fn yin_marks_silence_unvoiced() {
        let silence = vec![0.0005_f32; 8_000];
        let contour = extract_pitch_contour(&silence, 16_000);
        assert!(contour.median_hz.is_none());
        assert!(contour.semitones.iter().all(Option::is_none));
    }

    #[test]
    fn yin_detects_quiet_mic_level_pitch() {
        let quiet: Vec<f32> = synth_harmonic(165.0, 48_000, 0.35)
            .into_iter()
            .map(|s| s * 0.06) // ~0.045 peak, simulating quiet laptop mic
            .collect();
        let contour = extract_pitch_contour(&quiet, 48_000);
        let median = contour.median_hz.expect("quiet voiced contour expected");
        assert!(
            (median - 165.0).abs() <= 3.0,
            "expected ~165 Hz on quiet mic signal, got {median}"
        );
    }

    #[test]
    fn octave_doubling_glitch_is_folded_to_median() {
        // 0.6s at 120 Hz with a brief 0.1s 240 Hz octave-doubling burst in the middle.
        let sr = 48_000;
        let mut samples = synth_harmonic(120.0, sr, 0.25);
        samples.extend(synth_harmonic(240.0, sr, 0.10));
        samples.extend(synth_harmonic(120.0, sr, 0.25));

        let contour = extract_pitch_contour(&samples, sr);
        let median = contour.median_hz.expect("voiced contour expected");
        assert!(
            (median - 120.0).abs() <= 4.0,
            "expected median ~120 Hz, got {median}"
        );
        let max_st = contour
            .semitones
            .iter()
            .flatten()
            .copied()
            .fold(f32::MIN, f32::max);
        assert!(
            max_st < 6.0,
            "expected 1-octave spike folded near 0 st, got max {max_st:.2} st"
        );
    }
}

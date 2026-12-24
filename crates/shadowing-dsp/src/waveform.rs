use serde::{Deserialize, Serialize};

/// Downsampled amplitude bin for fast Canvas waveform rendering.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WaveformBin {
    /// Minimum sample amplitude in the bin (`-1.0..=1.0`).
    pub min: f32,
    /// Maximum sample amplitude in the bin (`-1.0..=1.0`).
    pub max: f32,
    /// Root-mean-square energy in the bin (`0.0..=1.0`).
    pub rms: f32,
}

/// Downsample PCM audio into `num_bins` display bins.
pub fn compute_waveform(samples: &[f32], num_bins: usize) -> Vec<WaveformBin> {
    if samples.is_empty() || num_bins == 0 {
        return Vec::new();
    }

    let bins = num_bins.min(samples.len());
    let mut out = Vec::with_capacity(bins);
    for idx in 0..bins {
        let start = idx * samples.len() / bins;
        let end = ((idx + 1) * samples.len() / bins)
            .max(start + 1)
            .min(samples.len());
        let slice = &samples[start..end];
        let mut min = f32::MAX;
        let mut max = f32::MIN;
        let mut sq_sum = 0.0_f32;
        for &s in slice {
            if s < min {
                min = s;
            }
            if s > max {
                max = s;
            }
            sq_sum += s * s;
        }
        let rms = (sq_sum / slice.len() as f32).sqrt();
        out.push(WaveformBin { min, max, rms });
    }
    out
}

/// Compute normalized RMS energy contour per `hop_ms` frame.
///
/// Normalizes by the 98th percentile of frame RMS (when there are at least 10 frames)
/// so isolated loud transients (e.g. keypress clicks) cannot compress speech energy.
pub fn compute_energy_envelope(samples: &[f32], sample_rate: u32, hop_ms: u32) -> Vec<f32> {
    if samples.is_empty() || sample_rate == 0 || hop_ms == 0 {
        return Vec::new();
    }
    let hop = ((u64::from(sample_rate) * u64::from(hop_ms)) / 1000).max(1) as usize;
    let win = (hop * 3).min(samples.len()).max(1);
    let mut raw = Vec::new();
    let mut pos = 0;
    while pos + win <= samples.len() {
        let slice = &samples[pos..pos + win];
        let sq = slice.iter().map(|&s| s * s).sum::<f32>() / slice.len() as f32;
        raw.push(sq.sqrt());
        pos += hop;
    }
    if raw.is_empty() {
        let sq = samples.iter().map(|&s| s * s).sum::<f32>() / samples.len() as f32;
        raw.push(sq.sqrt());
    }

    let ref_level = if raw.len() >= 10 {
        let mut sorted = raw.clone();
        sorted.sort_by(f32::total_cmp);
        let idx = ((sorted.len() - 1) as f32 * 0.98).round() as usize;
        sorted[idx.min(sorted.len() - 1)].max(1e-5)
    } else {
        raw.iter().copied().fold(0.0_f32, f32::max).max(1e-5)
    };

    raw.into_iter()
        .map(|v| (v / ref_level).clamp(0.0, 1.0))
        .collect()
}

/// Detect `[start_frame, end_frame]` inclusive bounds of actual speech in a normalized
/// 10 ms-hop energy envelope, filtering out leading/trailing silence and short click transients.
pub fn detect_speech_bounds(energy: &[f32]) -> Option<(usize, usize)> {
    if energy.is_empty() {
        return None;
    }

    let mut sorted = energy.to_vec();
    sorted.sort_by(f32::total_cmp);
    let p10_idx = ((sorted.len() - 1) as f32 * 0.10).round() as usize;
    let p85_idx = ((sorted.len() - 1) as f32 * 0.85).round() as usize;
    let p10 = sorted[p10_idx.min(sorted.len() - 1)];
    let p85 = sorted[p85_idx.min(sorted.len() - 1)];
    let thr = (p10 + (p85 - p10) * 0.22).clamp(0.10, 0.35);

    // Collect contiguous runs where energy >= thr.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut run_start: Option<usize> = None;
    for (i, &e) in energy.iter().enumerate() {
        if e >= thr {
            if run_start.is_none() {
                run_start = Some(i);
            }
        } else if let Some(s) = run_start.take() {
            runs.push((s, i - 1));
        }
    }
    if let Some(s) = run_start {
        runs.push((s, energy.len() - 1));
    }

    // Filter out transient clicks shorter than 8 frames (80 ms at 10 ms hop).
    let mut kept: Vec<(usize, usize)> = runs.into_iter().filter(|&(s, e)| e - s + 1 >= 8).collect();

    // Drop short edge runs (< 15 frames / 150 ms) separated by > 45 frames (450 ms) from main body.
    while kept.len() > 1 {
        let first = kept[0];
        let second = kept[1];
        if first.1 - first.0 + 1 < 15 && second.0.saturating_sub(first.1) > 45 {
            kept.remove(0);
        } else {
            break;
        }
    }
    while kept.len() > 1 {
        let last = kept[kept.len() - 1];
        let prev = kept[kept.len() - 2];
        if last.1 - last.0 + 1 < 15 && last.0.saturating_sub(prev.1) > 45 {
            kept.pop();
        } else {
            break;
        }
    }

    let (raw_start, raw_end) = if let (Some(first), Some(last)) = (kept.first(), kept.last()) {
        (first.0, last.1)
    } else {
        let first = energy.iter().position(|&e| e > 0.10);
        let last = energy.iter().rposition(|&e| e > 0.10);
        match (first, last) {
            (Some(f), Some(l)) if l >= f => (f, l),
            _ => (0, energy.len() - 1),
        }
    };

    // Pad 30 ms on each side to preserve onset/offset consonants.
    let padded_start = raw_start.saturating_sub(3);
    let padded_end = (raw_end + 3).min(energy.len() - 1);
    Some((padded_start, padded_end))
}

/// Peak-normalize audio samples for comfortable playback while leaving near-silence untouched.
pub fn normalize_peak(samples: &[f32], target_peak: f32, max_gain: f32) -> Vec<f32> {
    if samples.is_empty() || target_peak <= 0.0 || max_gain <= 0.0 {
        return samples.to_vec();
    }
    let peak = samples
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    if peak < 0.003 {
        return samples.to_vec();
    }
    let gain = (target_peak / peak).min(max_gain);
    samples
        .iter()
        .map(|&s| (s * gain).clamp(-1.0, 1.0))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn detect_speech_bounds_filters_edge_click_transients() {
        // 800ms silence + 40ms click + 600ms silence + 1200ms speech + 550ms silence + 40ms click + 200ms silence.
        let mut energy = Vec::new();
        energy.extend(std::iter::repeat_n(0.01_f32, 80));
        energy.extend(std::iter::repeat_n(0.95_f32, 4)); // start 'R' click
        energy.extend(std::iter::repeat_n(0.02_f32, 60));
        energy.extend(std::iter::repeat_n(0.65_f32, 120)); // actual speech
        energy.extend(std::iter::repeat_n(0.02_f32, 55));
        energy.extend(std::iter::repeat_n(0.90_f32, 4)); // stop 'R' click
        energy.extend(std::iter::repeat_n(0.01_f32, 20));

        let (s, e) = detect_speech_bounds(&energy).expect("bounds expected");
        // Speech starts at 144, ends at 263 -> padded [141, 266].
        assert!(
            (138..=145).contains(&s),
            "expected speech start near 141, got {s}"
        );
        assert!(
            (262..=269).contains(&e),
            "expected speech end near 266, got {e}"
        );
    }

    #[test]
    fn detect_speech_bounds_drops_short_isolated_edge_burst() {
        let mut energy = Vec::new();
        energy.extend(std::iter::repeat_n(0.01_f32, 10));
        energy.extend(std::iter::repeat_n(0.70_f32, 10)); // 100ms noise burst
        energy.extend(std::iter::repeat_n(0.01_f32, 60)); // 600ms gap
        energy.extend(std::iter::repeat_n(0.60_f32, 100)); // main speech
        energy.extend(std::iter::repeat_n(0.01_f32, 10));

        let (s, e) = detect_speech_bounds(&energy).expect("bounds expected");
        assert!((75..=81).contains(&s), "expected start near 77, got {s}");
        assert!((178..=185).contains(&e), "expected end near 182, got {e}");
    }

    #[test]
    fn normalize_peak_boosts_quiet_speech_and_ignores_silence() {
        let quiet = vec![0.0_f32, 0.05, -0.10, 0.04];
        let norm = normalize_peak(&quiet, 0.65, 8.0);
        let peak = norm.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        assert!((peak - 0.65).abs() < 1e-4, "expected peak 0.65, got {peak}");

        let silence = vec![0.001_f32, -0.002, 0.0];
        let untouched = normalize_peak(&silence, 0.65, 8.0);
        assert_eq!(untouched, silence);
    }
}

use serde::{Deserialize, Serialize};

use crate::pitch::{PitchContour, extract_pitch_contour};
use crate::wav::MonoAudio;
use crate::waveform::{
    WaveformBin, compute_energy_envelope, compute_waveform, detect_speech_bounds,
};

fn default_active_range() -> (f32, f32) {
    (0.0, 1.0)
}

/// Full acoustic comparison result between a native phrase and a user shadowing take.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComparisonReport {
    /// Downsampled native waveform bins for Canvas rendering (full segment span).
    pub native_waveform: Vec<WaveformBin>,
    /// Downsampled user waveform bins for Canvas rendering (trimmed active speech span).
    pub user_waveform: Vec<WaveformBin>,
    /// Speaker-normalized native pitch contour (full segment span).
    pub native_pitch: PitchContour,
    /// Speaker-normalized user pitch contour (trimmed active speech span).
    pub user_pitch: PitchContour,
    /// Normalized `[start_ratio, end_ratio]` inside the native segment containing active speech.
    #[serde(default = "default_active_range")]
    pub native_active_range: (f32, f32),
    /// Melodic contour similarity score (`0.0..=100.0`).
    pub intonation_score: f32,
    /// Energy/pause timing alignment score (`0.0..=100.0`).
    pub rhythm_score: f32,
    /// Ratio of user active speaking duration to native active speaking duration (`1.0` = matched).
    pub pace_ratio: f32,
}

/// Trim leading/trailing silence and edge click transients from a speech recording.
///
/// Falls back to returning a clone of `audio` if the trimmed speech span is shorter than 80 ms.
pub fn trim_speech_audio(audio: &MonoAudio) -> MonoAudio {
    let energy = compute_energy_envelope(&audio.samples, audio.sample_rate, 10);
    let Some((u_start, u_end)) = detect_speech_bounds(&energy) else {
        return audio.clone();
    };
    let trimmed = audio.slice_ms(u_start as u64 * 10, (u_end as u64 + 1) * 10 + 20);
    if trimmed.duration_ms() >= 80 {
        trimmed
    } else {
        audio.clone()
    }
}

/// Compare a user recording against a native phrase clip.
pub fn compare_speech(
    native: &MonoAudio,
    user: &MonoAudio,
    waveform_bins: usize,
) -> ComparisonReport {
    let native_energy = compute_energy_envelope(&native.samples, native.sample_rate, 10);
    let user_energy = compute_energy_envelope(&user.samples, user.sample_rate, 10);

    let (n_start, n_end) =
        detect_speech_bounds(&native_energy).unwrap_or((0, native_energy.len().saturating_sub(1)));
    let (u_start, u_end) =
        detect_speech_bounds(&user_energy).unwrap_or((0, user_energy.len().saturating_sub(1)));

    let native_active_range = if native_energy.is_empty() {
        (0.0, 1.0)
    } else {
        let total = native_energy.len() as f32;
        let r0 = (n_start as f32 / total).clamp(0.0, 0.95);
        let r1 = ((n_end + 1) as f32 / total).clamp((r0 + 0.05).min(1.0), 1.0);
        (r0, r1)
    };

    let user_trimmed = trim_speech_audio(user);

    // Keep native aligned 1:1 with segment start..end for playhead & click-to-seek,
    // while user overlay uses trimmed active speech so pre/post-roll silence disappears.
    let native_waveform = compute_waveform(&native.samples, waveform_bins);
    let user_waveform = compute_waveform(&user_trimmed.samples, waveform_bins);

    let native_pitch = extract_pitch_contour(&native.samples, native.sample_rate);
    let user_pitch = extract_pitch_contour(&user_trimmed.samples, user_trimmed.sample_rate);

    let intonation_score = score_pitch_dtw(&native_pitch, &user_pitch);

    let n_active_len = if native_energy.is_empty() {
        0
    } else {
        n_end.saturating_sub(n_start) + 1
    };
    let u_active_len = if user_energy.is_empty() {
        0
    } else {
        u_end.saturating_sub(u_start) + 1
    };
    let pace_ratio = if n_active_len == 0 {
        1.0
    } else {
        (u_active_len as f32 / n_active_len as f32).clamp(0.25, 3.0)
    };

    let n_trim = if native_energy.is_empty() {
        &[][..]
    } else {
        &native_energy[n_start..=n_end]
    };
    let u_trim = if user_energy.is_empty() {
        &[][..]
    } else {
        &user_energy[u_start..=u_end]
    };
    let rhythm_score = score_rhythm_dtw(n_trim, u_trim, pace_ratio);

    ComparisonReport {
        native_waveform,
        user_waveform,
        native_pitch,
        user_pitch,
        native_active_range,
        intonation_score,
        rhythm_score,
        pace_ratio,
    }
}

fn score_pitch_dtw(native: &PitchContour, user: &PitchContour) -> f32 {
    let n_feat = build_pitch_features(&native.semitones);
    let u_feat = build_pitch_features(&user.semitones);

    if n_feat.len() < 4 || u_feat.len() < 4 {
        return 0.0;
    }

    let avg_dist = dtw_distance(&n_feat, &u_feat, |(a_st, a_sl), (b_st, b_sl)| {
        let st_diff = (a_st - b_st).abs();
        let slope_diff = (a_sl - b_sl).abs();
        0.65 * st_diff + 1.15 * slope_diff
    });

    // Typical good match averages ~0.8 - 2.0 semitone-weighted distance; monotone against expressive > 4.5.
    let score = 100.0 * (-0.28 * avg_dist).exp();
    score.clamp(0.0, 100.0)
}

/// Build `(semitone, local_slope)` features strictly from voiced frames.
///
/// Slopes are computed only between adjacent voiced frames (zero across unvoiced gaps)
/// and clamped to `[-3.0, 3.0]` so consonant gaps never inject fake slope cliffs.
fn build_pitch_features(semitones: &[Option<f32>]) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for (i, opt_st) in semitones.iter().enumerate() {
        let Some(st) = *opt_st else {
            continue;
        };
        let next_st = semitones.get(i + 1).and_then(|v| *v);
        let prev_st = if i > 0 {
            semitones.get(i - 1).and_then(|v| *v)
        } else {
            None
        };
        let slope = match (prev_st, next_st) {
            (Some(p), Some(n)) => (n - p) * 0.5,
            (_, Some(n)) => n - st,
            (Some(p), None) => st - p,
            (None, None) => 0.0,
        }
        .clamp(-3.0, 3.0);
        out.push((st, slope));
    }
    out
}

fn score_rhythm_dtw(n_trim: &[f32], u_trim: &[f32], pace_ratio: f32) -> f32 {
    if n_trim.is_empty() || u_trim.is_empty() {
        return 0.0;
    }

    let n_norm = rescale_to_unit_p95(n_trim);
    let u_norm = rescale_to_unit_p95(u_trim);

    let avg_dist = dtw_distance(&n_norm, &u_norm, |&a, &b| (a - b).abs());
    let envelope_score = 100.0 * (-3.2 * avg_dist).exp();
    let pace_penalty = ((pace_ratio - 1.0).abs() * 35.0).min(45.0);
    (envelope_score - pace_penalty).clamp(0.0, 100.0)
}

fn rescale_to_unit_p95(slice: &[f32]) -> Vec<f32> {
    if slice.is_empty() {
        return Vec::new();
    }
    let ref_val = if slice.len() >= 10 {
        let mut sorted = slice.to_vec();
        sorted.sort_by(f32::total_cmp);
        let idx = ((sorted.len() - 1) as f32 * 0.95).round() as usize;
        sorted[idx.min(sorted.len() - 1)].max(1e-5)
    } else {
        slice.iter().copied().fold(0.0_f32, f32::max).max(1e-5)
    };
    slice
        .iter()
        .map(|&v| (v / ref_val).clamp(0.0, 1.0))
        .collect()
}

/// Sakoe-Chiba banded Dynamic Time Warping returning mean per-step path cost.
fn dtw_distance<T, F>(a: &[T], b: &[T], cost_fn: F) -> f32
where
    F: Fn(&T, &T) -> f32,
{
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return f32::MAX;
    }

    let band = ((n.max(m) as f32) * 0.30).ceil() as usize + n.abs_diff(m) + 4;
    let inf = 1e18_f32;
    let mut prev = vec![inf; m + 1];
    let mut curr = vec![inf; m + 1];
    prev[0] = 0.0;

    for i in 1..=n {
        curr.fill(inf);
        let j_center = i * m / n;
        let j_start = j_center.saturating_sub(band).max(1);
        let j_end = (j_center + band).min(m);

        for j in j_start..=j_end {
            let cost = cost_fn(&a[i - 1], &b[j - 1]);
            let best_prev = prev[j].min(curr[j - 1]).min(prev[j - 1]);
            curr[j] = cost + best_prev;
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    let total = prev[m];
    if total >= inf * 0.5 {
        10.0
    } else {
        total / (n.max(m) as f32)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::f32::consts::PI;

    use super::*;

    fn synth_contour(
        base_hz: f32,
        contour_fn: impl Fn(f32) -> f32,
        sample_rate: u32,
        duration_s: f32,
    ) -> MonoAudio {
        let count = (sample_rate as f32 * duration_s) as usize;
        let mut phase = 0.0_f32;
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            let progress = i as f32 / count as f32;
            let hz = base_hz * contour_fn(progress);
            phase += 2.0 * PI * hz / sample_rate as f32;
            // Gentle speech-like amplitude envelope.
            let env = (progress * PI).sin().powf(0.4);
            samples.push(env * (0.5 * phase.sin() + 0.25 * (2.0 * phase).sin()));
        }
        MonoAudio::new(samples, sample_rate).unwrap()
    }

    #[test]
    fn male_and_female_matching_melody_scores_high() {
        let rising_falling = |t: f32| 1.0 + 0.25 * (2.0 * PI * t).sin();
        let male = synth_contour(115.0, rising_falling, 24_000, 1.2);
        let female = synth_contour(225.0, rising_falling, 24_000, 1.2);

        let report = compare_speech(&male, &female, 128);
        assert!(
            report.intonation_score > 85.0,
            "expected high cross-voice melody score, got {}",
            report.intonation_score
        );
    }

    #[test]
    fn monotone_against_expressive_melody_scores_lower() {
        let expressive = synth_contour(
            180.0,
            |t| {
                if t < 0.5 {
                    1.3 - 0.5 * t
                } else {
                    0.8 + 0.8 * (t - 0.5)
                }
            },
            24_000,
            1.2,
        );
        let monotone = synth_contour(180.0, |_| 1.0, 24_000, 1.2);

        let good = compare_speech(&expressive, &expressive, 128);
        let flat = compare_speech(&expressive, &monotone, 128);
        assert!(
            good.intonation_score > flat.intonation_score + 25.0,
            "expected expressive ({}) >> flat ({})",
            good.intonation_score,
            flat.intonation_score
        );
    }

    #[test]
    fn quiet_mic_signal_scores_high_against_loud_native() {
        let melody = |t: f32| 1.0 + 0.22 * (2.0 * PI * t).sin();
        let loud = synth_contour(120.0, melody, 48_000, 1.4);
        let quiet_samples: Vec<f32> = synth_contour(155.0, melody, 48_000, 1.4)
            .samples
            .into_iter()
            .map(|s| s * 0.08)
            .collect();
        let quiet = MonoAudio::new(quiet_samples, 48_000).unwrap();

        let report = compare_speech(&loud, &quiet, 128);
        assert!(
            report.intonation_score > 85.0,
            "expected high score for quiet mic vs loud native, got {}",
            report.intonation_score
        );
        assert!(
            report.rhythm_score > 80.0,
            "expected high rhythm score, got {}",
            report.rhythm_score
        );
    }

    #[test]
    fn edge_silence_and_keypress_clicks_do_not_inflate_pace() {
        let sr = 48_000_u32;
        let speech = synth_contour(160.0, |t| 1.0 + 0.2 * (2.0 * PI * t).sin(), sr, 1.5);
        let mut noisy_take = Vec::new();

        // 700ms silence + 35ms click + 650ms silence
        noisy_take.resize((sr as usize * 70) / 100, 0.0005);
        for i in 0..((sr as usize * 35) / 1000) {
            let phase = (i as f32) * 0.4;
            noisy_take.push(0.55 * phase.sin());
        }
        noisy_take.resize(noisy_take.len() + (sr as usize * 65) / 100, 0.0005);

        // Actual speech at quiet mic level
        noisy_take.extend(speech.samples.iter().map(|&s| s * 0.12));

        // 600ms silence + 35ms click + 300ms silence
        noisy_take.resize(noisy_take.len() + (sr as usize * 60) / 100, 0.0005);
        for i in 0..((sr as usize * 35) / 1000) {
            let phase = (i as f32) * 0.5;
            noisy_take.push(0.50 * phase.sin());
        }
        noisy_take.resize(noisy_take.len() + (sr as usize * 30) / 100, 0.0005);

        let user = MonoAudio::new(noisy_take, sr).unwrap();
        let report = compare_speech(&speech, &user, 128);
        assert!(
            (0.90..=1.15).contains(&report.pace_ratio),
            "expected pace_ratio ~1.0 without click inflation, got {}",
            report.pace_ratio
        );
        assert!(
            report.rhythm_score > 75.0,
            "expected rhythm_score > 75 after trimming clicks, got {}",
            report.rhythm_score
        );
    }
}

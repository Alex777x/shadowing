use crate::error::{DspError, DspResult};
use crate::wav::MonoAudio;

/// Pitch-preserving time-stretching using WSOLA (Waveform Similarity Overlap-Add).
///
/// `rate = 0.75` slows playback down (output is ~1.33x longer) without lowering pitch.
/// `rate = 1.25` speeds playback up (output is ~0.80x shorter) without raising pitch.
pub fn wsola_stretch(input: &MonoAudio, rate: f32) -> DspResult<MonoAudio> {
    if !(0.5..=1.5).contains(&rate) || !rate.is_finite() {
        return Err(DspError::InvalidRate(rate));
    }

    if (rate - 1.0).abs() < 1e-3 || input.samples.len() < 1024 {
        return Ok(input.clone());
    }

    let sr = input.sample_rate;
    let win_len = (((sr as f32) * 0.028).round() as usize).max(64) & !1;
    let syn_hop = win_len / 2;
    let ana_hop = ((syn_hop as f32) * rate).round().max(1.0) as usize;
    let search_radius = (((sr as f32) * 0.012).round() as usize).max(8);

    let hann: Vec<f32> = (0..win_len)
        .map(|i| 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / win_len as f32).cos()))
        .collect();

    let expected_len = ((input.samples.len() as f32) / rate).ceil() as usize + win_len;
    let mut output = vec![0.0_f32; expected_len];
    let mut norm = vec![0.0_f32; expected_len];

    // Copy initial frame directly.
    let first_len = win_len.min(input.samples.len());
    for i in 0..first_len {
        output[i] += input.samples[i] * hann[i];
        norm[i] += hann[i];
    }

    let mut out_pos = syn_hop;
    let mut nominal_in = ana_hop;
    let mut prev_in_end = syn_hop;

    while nominal_in + win_len <= input.samples.len() {
        let min_cand = nominal_in.saturating_sub(search_radius);
        let max_cand = (nominal_in + search_radius).min(input.samples.len() - win_len);

        // Compare overlap region with natural continuation after the previous synthesis frame.
        let overlap_len = syn_hop.min(input.samples.len().saturating_sub(prev_in_end));
        let best_in = if overlap_len >= 16 && max_cand > min_cand {
            let ref_slice = &input.samples[prev_in_end..prev_in_end + overlap_len];
            let mut best_idx = nominal_in.clamp(min_cand, max_cand);
            let mut best_corr = f32::MIN;

            for cand in min_cand..=max_cand {
                let cand_slice = &input.samples[cand..cand + overlap_len];
                let mut dot = 0.0_f32;
                let mut energy = 1e-9_f32;
                for k in 0..overlap_len {
                    dot += ref_slice[k] * cand_slice[k];
                    energy += cand_slice[k] * cand_slice[k];
                }
                let score = dot / energy.sqrt();
                if score > best_corr {
                    best_corr = score;
                    best_idx = cand;
                }
            }
            best_idx
        } else {
            nominal_in
        };

        if out_pos + win_len > output.len() {
            output.resize(out_pos + win_len, 0.0);
            norm.resize(out_pos + win_len, 0.0);
        }

        for i in 0..win_len {
            output[out_pos + i] += input.samples[best_in + i] * hann[i];
            norm[out_pos + i] += hann[i];
        }

        prev_in_end = best_in + syn_hop;
        out_pos += syn_hop;
        nominal_in += ana_hop;
    }

    let final_len = out_pos.min(output.len());
    output.truncate(final_len);
    for (sample, &w) in output.iter_mut().zip(norm.iter()) {
        if w > 1e-4 {
            *sample /= w;
        }
        *sample = sample.clamp(-1.0, 1.0);
    }

    MonoAudio::new(output, sr)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::f32::consts::PI;

    use super::*;
    use crate::pitch::extract_pitch_contour;

    #[test]
    fn wsola_slowdown_preserves_pitch_and_extends_duration() {
        let sr = 48_000;
        let len = sr as usize; // 1.0s
        let samples: Vec<f32> = (0..len)
            .map(|i| {
                let t = i as f32 / sr as f32;
                0.5 * (2.0 * PI * 220.0 * t).sin() + 0.2 * (2.0 * PI * 440.0 * t).sin()
            })
            .collect();
        let input = MonoAudio::new(samples, sr).unwrap();

        let slowed = wsola_stretch(&input, 0.75).unwrap();
        let ratio = slowed.samples.len() as f32 / input.samples.len() as f32;
        assert!(
            (ratio - (1.0 / 0.75)).abs() < 0.08,
            "expected ~1.33x duration ratio, got {ratio}"
        );

        let contour = extract_pitch_contour(&slowed.samples, slowed.sample_rate);
        let median = contour.median_hz.expect("pitch should remain voiced");
        assert!(
            (median - 220.0).abs() <= 5.0,
            "expected preserved pitch ~220 Hz, got {median}"
        );
    }
}

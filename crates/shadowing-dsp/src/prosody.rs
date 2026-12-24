use serde::{Deserialize, Serialize};

use crate::pitch::PitchContour;
use crate::wav::MonoAudio;
use crate::waveform::compute_energy_envelope;

/// Relative acoustic stress level of a word inside a phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StressLevel {
    /// Unstressed / reduced function word or low-energy token.
    Weak,
    /// Standard prominence.
    Normal,
    /// Primary stressed content word carrying pitch or loudness peak.
    Strong,
}

/// Net melodic movement inside a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PitchDirection {
    Rising,
    Falling,
    Flat,
}

/// Offline acoustic prosody annotation for one word token inside a segment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WordProsody {
    pub stress: StressLevel,
    pub stress_score: f32,
    pub pitch_dir: PitchDirection,
    pub pause_after_ms: u64,
}

const FUNCTION_WORDS: &[&str] = &[
    "a", "an", "the", "to", "of", "in", "on", "at", "for", "is", "am", "are", "was", "were", "be",
    "it", "he", "she", "we", "they", "you", "i", "my", "your", "our", "his", "her", "and", "or",
    "but", "if", "as", "so", "that", "with", "by", "from", "this",
];

fn normalize_token(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_ascii_lowercase()
}

fn is_function_word(word: &str) -> bool {
    let norm = normalize_token(word);
    FUNCTION_WORDS.contains(&norm.as_str())
}

/// Compute real acoustic word stress, pitch glide direction, and trailing pause duration
/// for each word token inside `native_slice`.
pub fn analyze_phrase_prosody(
    native_slice: &MonoAudio,
    segment_start_ms: u64,
    native_pitch: &PitchContour,
    words: &[(&str, u64, u64)],
) -> Vec<WordProsody> {
    if words.is_empty() {
        return Vec::new();
    }

    let sr = native_slice.sample_rate;
    let total_samples = native_slice.samples.len();
    let energy_env = compute_energy_envelope(&native_slice.samples, sr, 10);
    let frame_ms = native_pitch.frame_ms.max(1.0);

    let mut word_rms = Vec::with_capacity(words.len());
    let mut dur_per_char = Vec::with_capacity(words.len());
    let mut pitch_prom = Vec::with_capacity(words.len());
    let mut pitch_dirs = Vec::with_capacity(words.len());
    let mut word_e0 = Vec::with_capacity(words.len());

    for &(_word, w_start_abs, w_end_abs) in words {
        let rel_start_ms = w_start_abs.saturating_sub(segment_start_ms);
        let rel_end_ms = w_end_abs
            .saturating_sub(segment_start_ms)
            .max(rel_start_ms + 20);
        word_e0.push(((rel_start_ms / 10) as usize).min(energy_env.len()));

        // RMS loudness in the word's sample slice.
        let s0 =
            (((rel_start_ms.saturating_mul(u64::from(sr))) / 1000) as usize).min(total_samples);
        let s1 =
            (((rel_end_ms.saturating_mul(u64::from(sr))) / 1000) as usize).clamp(s0, total_samples);
        let rms = if s1 > s0 {
            let sl = &native_slice.samples[s0..s1];
            (sl.iter().map(|&x| x * x).sum::<f32>() / sl.len() as f32).sqrt()
        } else {
            0.0
        };
        word_rms.push(rms);

        // Duration per character (spoken vowels lengthen under stress).
        let char_count = _word.chars().filter(|c| c.is_alphanumeric()).count().max(1);
        dur_per_char.push(rel_end_ms.saturating_sub(rel_start_ms) as f32 / char_count as f32);

        // Voiced pitch prominence and glide direction across the word.
        let f0 =
            ((rel_start_ms as f32 / frame_ms).floor() as usize).min(native_pitch.semitones.len());
        let f1 = ((rel_end_ms as f32 / frame_ms).ceil() as usize)
            .clamp(f0, native_pitch.semitones.len());
        let voiced: Vec<f32> = native_pitch.semitones[f0..f1]
            .iter()
            .flatten()
            .copied()
            .collect();

        if voiced.is_empty() {
            pitch_prom.push(0.0_f32);
            pitch_dirs.push(PitchDirection::Flat);
        } else {
            let max_abs_st = voiced.iter().map(|v| v.abs()).fold(0.0_f32, f32::max);
            pitch_prom.push((max_abs_st / 5.0).clamp(0.0, 1.0));

            if voiced.len() >= 4 {
                let mid = voiced.len() / 2;
                let first_mean = voiced[..mid].iter().sum::<f32>() / mid as f32;
                let second_mean = voiced[mid..].iter().sum::<f32>() / (voiced.len() - mid) as f32;
                let delta = second_mean - first_mean;
                if delta >= 1.6 {
                    pitch_dirs.push(PitchDirection::Rising);
                } else if delta <= -1.6 {
                    pitch_dirs.push(PitchDirection::Falling);
                } else {
                    pitch_dirs.push(PitchDirection::Flat);
                }
            } else {
                pitch_dirs.push(PitchDirection::Flat);
            }
        }
    }

    let max_rms = word_rms.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let mut sorted_dpc = dur_per_char.clone();
    sorted_dpc.sort_by(f32::total_cmp);
    let median_dpc = sorted_dpc[sorted_dpc.len() / 2].max(1.0);

    let mut scores = Vec::with_capacity(words.len());
    let mut func_flags = Vec::with_capacity(words.len());

    for (i, &(word, _, _)) in words.iter().enumerate() {
        let energy_norm = (word_rms[i] / max_rms).clamp(0.0, 1.0);
        let dur_norm = ((dur_per_char[i] / median_dpc) * 0.55).clamp(0.0, 1.0);
        let mut score = 0.55 * energy_norm + 0.30 * pitch_prom[i] + 0.15 * dur_norm;
        let is_func = is_function_word(word);
        if is_func {
            score *= 0.72;
        }
        scores.push(score);
        func_flags.push(is_func);
    }

    let mut stress_levels: Vec<StressLevel> = scores
        .iter()
        .zip(&func_flags)
        .map(|(&score, &is_func)| {
            if score >= 0.62 {
                StressLevel::Strong
            } else if score <= 0.34 || (is_func && score < 0.48) {
                StressLevel::Weak
            } else {
                StressLevel::Normal
            }
        })
        .collect();

    // Ensure longer phrases always highlight at least their strongest content word.
    if words.len() >= 4
        && !stress_levels.contains(&StressLevel::Strong)
        && let Some((best_idx, _)) = scores
            .iter()
            .enumerate()
            .filter(|&(i, _)| !func_flags[i])
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
    {
        stress_levels[best_idx] = StressLevel::Strong;
    }

    let mut out = Vec::with_capacity(words.len());
    for i in 0..words.len() {
        let pause_after_ms = if i + 1 < words.len() {
            let e0 = word_e0[i];
            let next_e0 = word_e0[i + 1].clamp(e0, energy_env.len());
            let mut silent_frames = 0_u64;
            for &e in energy_env[e0..next_e0].iter().rev() {
                if e < 0.14 {
                    silent_frames += 1;
                } else {
                    break;
                }
            }
            silent_frames * 10
        } else {
            0
        };
        out.push(WordProsody {
            stress: stress_levels[i],
            stress_score: scores[i],
            pitch_dir: pitch_dirs[i],
            pause_after_ms,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::f32::consts::PI;

    use super::*;
    use crate::pitch::extract_pitch_contour;

    fn append_tone(buf: &mut Vec<f32>, sr: u32, dur_ms: u64, hz_start: f32, hz_end: f32, amp: f32) {
        let n = ((u64::from(sr) * dur_ms) / 1000) as usize;
        let mut phase = 0.0_f32;
        for i in 0..n {
            let t = i as f32 / n.max(1) as f32;
            let hz = hz_start + (hz_end - hz_start) * t;
            phase += 2.0 * PI * hz / sr as f32;
            buf.push(amp * (0.7 * phase.sin() + 0.3 * (2.0 * phase).sin()));
        }
    }

    #[test]
    fn highlights_loud_content_word_and_softens_weak_function_word() {
        let sr = 48_000_u32;
        let mut samples = Vec::new();
        // "the" (weak, quiet 0.08, flat 120 Hz, 180ms)
        append_tone(&mut samples, sr, 180, 120.0, 120.0, 0.08);
        // "question" (strong, loud 0.55, rising 120->185 Hz, 480ms)
        append_tone(&mut samples, sr, 480, 120.0, 185.0, 0.55);
        // trailing silence inside "question," window (260ms)
        samples.resize(samples.len() + ((sr as usize) * 260) / 1000, 0.0);
        // "is" (weak, quiet 0.09, flat 120 Hz, 180ms)
        append_tone(&mut samples, sr, 180, 120.0, 120.0, 0.09);
        // "important" (medium-strong, 0.42, falling 165->105 Hz, 480ms)
        append_tone(&mut samples, sr, 480, 165.0, 105.0, 0.42);

        let audio = MonoAudio::new(samples, sr).unwrap();
        let pitch = extract_pitch_contour(&audio.samples, sr);
        let words = [
            ("the", 1_000_u64, 1_180_u64),
            ("question,", 1_180, 1_920),
            ("is", 1_920, 2_100),
            ("important", 2_100, 2_580),
        ];

        let prosody = analyze_phrase_prosody(&audio, 1_000, &pitch, &words);
        assert_eq!(prosody.len(), 4);
        assert_eq!(prosody[0].stress, StressLevel::Weak);
        assert_eq!(prosody[1].stress, StressLevel::Strong);
        assert_eq!(prosody[1].pitch_dir, PitchDirection::Rising);
        assert!(
            prosody[1].pause_after_ms >= 200,
            "expected trailing acoustic silence detected inside question, got {}ms",
            prosody[1].pause_after_ms
        );
        assert_eq!(prosody[2].stress, StressLevel::Weak);
        assert_eq!(prosody[3].pitch_dir, PitchDirection::Falling);
    }

    #[test]
    fn ignores_non_silent_timestamp_gap_between_words() {
        let sr = 48_000_u32;
        let mut samples = Vec::new();
        // Continuous loud speech from 0..1000 ms with zero silence.
        append_tone(&mut samples, sr, 1_000, 130.0, 160.0, 0.45);
        let audio = MonoAudio::new(samples, sr).unwrap();
        let pitch = extract_pitch_contour(&audio.samples, sr);
        // Artificial 300 ms timestamp gap over continuous speech (200..500 ms).
        let words = [("common", 0_u64, 200_u64), ("motivational", 500, 950)];

        let prosody = analyze_phrase_prosody(&audio, 0, &pitch, &words);
        assert_eq!(prosody.len(), 2);
        assert!(
            prosody[0].pause_after_ms < 100,
            "expected no fake pause over loud speech, got {}ms",
            prosody[0].pause_after_ms
        );
    }
}

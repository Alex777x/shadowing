use shadowing_core::{NewSegment, NewWordToken};
use shadowing_dsp::MonoAudio;

const HOP_MS: u64 = 10;
const MIN_VALLEY_MS: u64 = 60;
const TAIL_PAD_MS: u64 = 55;
const LEAD_PAD_MS: u64 = 45;
const LOCAL_WINDOW_MS: u64 = 4_000;

struct RmsEnvelope {
    frames: Vec<f32>,
    noise_floor: f32,
    audio_dur_ms: u64,
}

impl RmsEnvelope {
    fn from_audio(audio: &MonoAudio) -> Self {
        let sr = audio.sample_rate;
        let hop = ((u64::from(sr) * HOP_MS) / 1000).max(1) as usize;
        let win = (hop * 2).max(hop);
        let audio_dur_ms = (audio.samples.len() as u64 * 1000) / u64::from(sr.max(1));

        let mut frames = Vec::with_capacity(audio.samples.len() / hop + 1);
        let mut s0 = 0_usize;
        while s0 < audio.samples.len() {
            let s1 = (s0 + win).min(audio.samples.len());
            let slice = &audio.samples[s0..s1];
            let mean_sq = slice.iter().map(|&x| x * x).sum::<f32>() / slice.len().max(1) as f32;
            frames.push(mean_sq.sqrt());
            s0 += hop;
        }

        let noise_floor = percentile(&frames, 0.15);
        Self {
            frames,
            noise_floor,
            audio_dur_ms,
        }
    }

    fn ms_to_idx(&self, ms: u64) -> usize {
        ((ms / HOP_MS) as usize).min(self.frames.len())
    }

    fn rms_at(&self, ms: u64) -> f32 {
        if self.frames.is_empty() {
            return 0.0;
        }
        let idx = ((ms / HOP_MS) as usize).min(self.frames.len() - 1);
        self.frames[idx]
    }

    fn local_threshold(&self, center_ms: u64) -> f32 {
        if self.frames.is_empty() {
            return 0.004;
        }
        let lo = self.ms_to_idx(center_ms.saturating_sub(LOCAL_WINDOW_MS));
        let hi = self
            .ms_to_idx(center_ms.saturating_add(LOCAL_WINDOW_MS))
            .max(lo + 1)
            .min(self.frames.len());
        let local_p90 = percentile(&self.frames[lo..hi], 0.90);
        let upper = (local_p90 * 0.24).max(0.004);
        let lower = (self.noise_floor * 2.0).min(upper);
        (local_p90 * 0.10).clamp(lower, upper).max(0.004)
    }

    fn find_best_valley(
        &self,
        approx_ms: u64,
        search_lo: u64,
        search_hi: u64,
        clamp_lo: u64,
        clamp_hi: u64,
        thr: f32,
    ) -> Option<(u64, u64)> {
        if self.frames.is_empty() || search_lo >= search_hi || clamp_lo >= clamp_hi {
            return None;
        }

        let scan_lo = self.ms_to_idx(clamp_lo);
        let scan_hi = self.ms_to_idx(clamp_hi).min(self.frames.len());
        if scan_lo >= scan_hi {
            return None;
        }

        let approx_in_speech = self.rms_at(approx_ms) > thr * 1.5;

        let mut best: Option<(f32, u64, u64)> = None;
        let mut idx = scan_lo;

        while idx < scan_hi {
            if self.frames[idx] <= thr {
                let run_start = idx;
                let mut sum_rms = 0.0_f32;
                while idx < scan_hi && self.frames[idx] <= thr {
                    sum_rms += self.frames[idx];
                    idx += 1;
                }
                let run_end = idx;
                let v_start = (run_start as u64 * HOP_MS).max(clamp_lo);
                let v_end = (run_end as u64 * HOP_MS).min(clamp_hi);

                // Keep only valleys overlapping the search window.
                if v_end <= search_lo || v_start >= search_hi {
                    continue;
                }
                let dur = v_end.saturating_sub(v_start);
                if dur < MIN_VALLEY_MS {
                    continue;
                }

                let mean_rms = sum_rms / (run_end - run_start).max(1) as f32;
                let dist = if approx_ms < v_start {
                    v_start - approx_ms
                } else {
                    approx_ms.saturating_sub(v_end)
                };
                // Whisper heuristic timestamps drift early, so prefer forward pauses
                // when the current boundary sits on active speech energy.
                let forward_bonus = if approx_in_speech && v_start >= approx_ms {
                    60.0
                } else {
                    0.0
                };
                let score = (dur.min(650) as f32 * 1.35)
                    - (dist as f32 * 1.0)
                    - ((mean_rms / thr.max(1e-5)) * 80.0)
                    + forward_bonus;

                if best.is_none_or(|(best_score, _, _)| score > best_score) {
                    best = Some((score, v_start, v_end));
                }
            } else {
                idx += 1;
            }
        }

        best.map(|(_, s, e)| (s, e))
    }

    fn find_min_rms_ms(&self, lo_ms: u64, hi_ms: u64) -> u64 {
        let i0 = self.ms_to_idx(lo_ms);
        let i1 = self.ms_to_idx(hi_ms).min(self.frames.len());
        if i0 >= i1 {
            return lo_ms;
        }
        let mut best_idx = i0;
        let mut best_val = self.frames[i0];
        for (offset, &val) in self.frames[i0..i1].iter().enumerate() {
            if val < best_val {
                best_val = val;
                best_idx = i0 + offset;
            }
        }
        best_idx as u64 * HOP_MS
    }
}

fn percentile(values: &[f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let idx = ((sorted.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Snap Whisper segment boundaries to real acoustic silence valleys in `audio`
/// so phrases do not clip final syllables or drag dead silence and trailing
/// fragments into the start of the next phrase.
pub fn snap_segments_to_audio_pauses(segments: &mut [NewSegment], audio: &MonoAudio) {
    if segments.is_empty() || audio.samples.is_empty() || audio.sample_rate == 0 {
        return;
    }

    let env = RmsEnvelope::from_audio(audio);
    if env.frames.is_empty() {
        return;
    }

    // Clamp outer bounds inside audio duration first.
    for seg in segments.iter_mut() {
        seg.start_ms = seg.start_ms.min(env.audio_dur_ms);
        seg.end_ms = seg.end_ms.min(env.audio_dur_ms).max(seg.start_ms);
    }

    // Snap inter-segment boundaries sequentially so each step sees updated starts.
    for k in 0..segments.len().saturating_sub(1) {
        let seg_k_start = segments[k].start_ms;
        let seg_k_end = segments[k].end_ms;
        let seg_next_start = segments[k + 1].start_ms;
        let seg_next_end = segments[k + 1].end_ms;

        let approx_ms = if seg_k_end <= seg_next_start {
            seg_k_end + (seg_next_start - seg_k_end) / 2
        } else {
            seg_k_end
        };

        let seg_k_dur = seg_k_end.saturating_sub(seg_k_start);
        let seg_next_dur = seg_next_end.saturating_sub(seg_next_start);
        let k_keep = (seg_k_dur / 3).max(200).min(seg_k_dur / 2);
        let next_keep = (seg_next_dur / 3).max(200).min(seg_next_dur / 2);

        let search_lo = approx_ms.saturating_sub(450).max(seg_k_start + k_keep);
        let search_hi = approx_ms
            .saturating_add(900)
            .min(seg_next_end.saturating_sub(next_keep))
            .min(env.audio_dur_ms);

        if search_lo >= search_hi {
            if segments[k].end_ms > segments[k + 1].start_ms {
                let mid = (seg_k_end + seg_next_start) / 2;
                segments[k].end_ms = mid.max(seg_k_start);
                segments[k + 1].start_ms = mid.min(seg_next_end).max(segments[k].end_ms);
            }
            continue;
        }

        let thr = env.local_threshold(approx_ms);
        let clamp_lo = seg_k_start + k_keep.min(150);
        let clamp_hi = seg_next_end
            .saturating_sub(next_keep.min(150))
            .min(env.audio_dur_ms);

        let (new_end, new_start) = if let Some((v_start, v_end)) =
            env.find_best_valley(approx_ms, search_lo, search_hi, clamp_lo, clamp_hi, thr)
        {
            let mid = v_start + (v_end - v_start) / 2;
            let e = (v_start + TAIL_PAD_MS).min(mid);
            let s = v_end.saturating_sub(LEAD_PAD_MS).max(mid);
            (e.max(seg_k_start), s.min(seg_next_end).max(e))
        } else {
            let fb_lo = approx_ms.saturating_sub(250).max(search_lo);
            let fb_hi = approx_ms.saturating_add(350).min(search_hi);
            let min_ms = env.find_min_rms_ms(fb_lo, fb_hi);
            let clamped = min_ms.clamp(seg_k_start, seg_next_end);
            (clamped, clamped)
        };

        segments[k].end_ms = new_end;
        segments[k + 1].start_ms = new_start.max(new_end);
    }

    // Outer boundary 1: extend backward if first segment starts mid-speech,
    // or trim dead leading silence.
    if let Some(first) = segments.first_mut() {
        let thr = env.local_threshold(first.start_ms);
        if env.rms_at(first.start_ms) > thr {
            let start_idx = env.ms_to_idx(first.start_ms).min(env.frames.len());
            let min_idx = env.ms_to_idx(first.start_ms.saturating_sub(600));
            let mut idx = start_idx;
            let mut quiet_run = 0_u64;
            let mut speech_start_idx = start_idx;
            while idx > min_idx {
                idx -= 1;
                if env.frames[idx] <= thr {
                    quiet_run += HOP_MS;
                    if quiet_run >= 40 {
                        speech_start_idx = idx + (quiet_run / HOP_MS) as usize;
                        break;
                    }
                } else {
                    quiet_run = 0;
                    speech_start_idx = idx;
                }
            }
            if speech_start_idx < start_idx {
                let speech_start_ms = speech_start_idx as u64 * HOP_MS;
                first.start_ms = speech_start_ms
                    .saturating_sub(LEAD_PAD_MS)
                    .min(first.start_ms);
            }
        } else {
            let dur = first.end_ms.saturating_sub(first.start_ms);
            if dur > 200 {
                let i0 = env.ms_to_idx(first.start_ms);
                let scan_limit = env.ms_to_idx(first.start_ms + (dur * 6) / 10);
                let mut idx = i0;
                while idx < scan_limit && env.frames[idx] <= thr {
                    idx += 1;
                }
                let leading_ms = (idx.saturating_sub(i0)) as u64 * HOP_MS;
                if leading_ms > 80 && idx < scan_limit {
                    let speech_start_ms = idx as u64 * HOP_MS;
                    first.start_ms = speech_start_ms
                        .saturating_sub(LEAD_PAD_MS)
                        .clamp(first.start_ms, first.end_ms.saturating_sub(100));
                }
            }
        }
    }

    // Outer boundary 2: extend clipped ending or trim excessive trailing silence on last segment.
    if let Some(last) = segments.last_mut() {
        let thr = env.local_threshold(last.end_ms);
        if env.rms_at(last.end_ms) > thr {
            let i0 = env.ms_to_idx(last.end_ms);
            let scan_end = env
                .ms_to_idx(last.end_ms.saturating_add(800))
                .min(env.frames.len());
            let mut quiet_start: Option<usize> = None;
            let mut quiet_len = 0_u64;
            let mut found_end: Option<u64> = None;
            for (offset, &rms) in env.frames[i0..scan_end].iter().enumerate() {
                let idx = i0 + offset;
                if rms <= thr {
                    if quiet_start.is_none() {
                        quiet_start = Some(idx);
                        quiet_len = 0;
                    }
                    quiet_len += HOP_MS;
                    if quiet_len >= MIN_VALLEY_MS {
                        let vs = quiet_start.unwrap_or(idx) as u64 * HOP_MS;
                        found_end = Some((vs + TAIL_PAD_MS).min(env.audio_dur_ms));
                        break;
                    }
                } else {
                    quiet_start = None;
                    quiet_len = 0;
                }
            }
            if let Some(new_end) = found_end {
                last.end_ms = new_end.max(last.end_ms);
            } else if scan_end == env.frames.len() {
                last.end_ms = env.audio_dur_ms.max(last.end_ms);
            }
        } else {
            let dur = last.end_ms.saturating_sub(last.start_ms);
            if dur > 300 {
                let min_idx = env.ms_to_idx(last.start_ms + dur / 2);
                let end_idx = env.ms_to_idx(last.end_ms).min(env.frames.len());
                let mut idx = end_idx;
                while idx > min_idx && env.frames[idx - 1] <= thr {
                    idx -= 1;
                }
                let trailing_ms = end_idx.saturating_sub(idx) as u64 * HOP_MS;
                if trailing_ms > 180 && idx > min_idx {
                    let speech_end_ms = idx as u64 * HOP_MS;
                    last.end_ms = (speech_end_ms + TAIL_PAD_MS)
                        .min(last.end_ms)
                        .max(last.start_ms + 100);
                }
            }
        }
    }

    // Reconcile every segment's word tokens with its snapped [start_ms, end_ms].
    for seg in segments.iter_mut() {
        reconcile_segment_tokens(seg);
    }
}

fn reconcile_segment_tokens(seg: &mut NewSegment) {
    if seg.tokens.is_empty() {
        return;
    }
    let seg_start = seg.start_ms;
    let seg_end = seg.end_ms.max(seg_start);
    let seg_dur = seg_end.saturating_sub(seg_start);

    if seg.tokens.len() == 1 {
        seg.tokens[0].start_ms = seg_start;
        seg.tokens[0].end_ms = seg_end;
        return;
    }

    // Snap outer token edges to segment bounds.
    if let Some(first) = seg.tokens.first_mut() {
        first.start_ms = seg_start;
        if first.end_ms < seg_start + 20 {
            first.end_ms = (seg_start + 20).min(seg_end);
        }
    }
    if let Some(last) = seg.tokens.last_mut() {
        last.end_ms = seg_end;
        if last.start_ms > seg_end.saturating_sub(20) {
            last.start_ms = seg_end.saturating_sub(20).max(seg_start);
        }
    }

    // Clamp interior tokens strictly inside [seg_start, seg_end] and check monotonicity.
    let mut needs_redistribute = false;
    let mut prev_start = seg_start;
    let mut prev_end = seg_start;
    let n = seg.tokens.len();

    for (i, tok) in seg.tokens.iter_mut().enumerate() {
        tok.start_ms = tok.start_ms.clamp(seg_start, seg_end);
        tok.end_ms = tok.end_ms.clamp(tok.start_ms, seg_end);
        if i == 0 {
            tok.start_ms = seg_start;
        }
        if i + 1 == n {
            tok.end_ms = seg_end;
        }
        if tok.start_ms < prev_start {
            tok.start_ms = prev_end.min(seg_end);
        }
        if i > 0 && tok.start_ms < prev_end {
            // Slight clamp if previous token spilled forward.
            tok.start_ms = prev_end.min(seg_end);
        }
        if tok.end_ms < tok.start_ms {
            tok.end_ms = tok.start_ms;
        }
        if tok.end_ms.saturating_sub(tok.start_ms) < 20 && seg_dur >= n as u64 * 20 {
            needs_redistribute = true;
        }
        prev_start = tok.start_ms;
        prev_end = tok.end_ms;
    }

    if needs_redistribute {
        redistribute_tokens(&mut seg.tokens, seg_start, seg_end);
    }
}

fn redistribute_tokens(tokens: &mut [NewWordToken], start_ms: u64, end_ms: u64) {
    let total_chars: usize = tokens.iter().map(|t| t.word.chars().count().max(1)).sum();
    let dur = end_ms.saturating_sub(start_ms).max(1);
    let n = tokens.len();
    let min_step = if dur >= n as u64 * 20 { 20 } else { 0 };
    let mut cursor = start_ms;

    for (i, tok) in tokens.iter_mut().enumerate() {
        let weight = tok.word.chars().count().max(1) as u64;
        let remaining_slots = (n - 1 - i) as u64;
        let max_end = end_ms.saturating_sub(remaining_slots * min_step);
        let w_end = if i + 1 == n {
            end_ms
        } else {
            let share = (dur * weight) / (total_chars as u64).max(1);
            (cursor + share.max(min_step)).min(max_end)
        };
        tok.start_ms = cursor;
        tok.end_ms = w_end.max(cursor);
        cursor = tok.end_ms;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::f32::consts::PI;

    use super::*;
    use shadowing_core::normalize_word;

    fn make_tone(sr: u32, dur_ms: u64, amp: f32) -> Vec<f32> {
        let n = ((u64::from(sr) * dur_ms) / 1000) as usize;
        (0..n)
            .map(|i| amp * (2.0 * PI * 180.0 * i as f32 / sr as f32).sin())
            .collect()
    }

    fn seg(start_ms: u64, end_ms: u64, words: &[(&str, u64, u64)]) -> NewSegment {
        NewSegment {
            start_ms,
            end_ms,
            text: words.iter().map(|w| w.0).collect::<Vec<_>>().join(" "),
            speaker_id: None,
            tokens: words
                .iter()
                .map(|&(w, s, e)| NewWordToken {
                    word: w.to_string(),
                    normalized_word: normalize_word(w),
                    start_ms: s,
                    end_ms: e,
                    confidence: 0.9,
                })
                .collect(),
        }
    }

    #[test]
    fn snaps_early_whisper_cut_into_real_silence_valley() {
        let sr = 16_000_u32;
        let mut samples = Vec::new();
        // Phrase 1 speech: 0..2260 ms
        samples.extend(make_tone(sr, 2_260, 0.25));
        // Real inter-sentence silence: 2260..3020 ms (760 ms)
        samples.resize(samples.len() + ((sr as usize) * 760) / 1000, 0.0);
        // Phrase 2 speech: 3020..5600 ms
        samples.extend(make_tone(sr, 2_580, 0.25));
        let audio = MonoAudio::new(samples, sr).unwrap();

        // Simulate Whisper cutting 180 ms early at 2080/2080 ms.
        let mut segments = vec![
            seg(
                0,
                2_080,
                &[("sheer", 0, 1_100), ("cowardice.", 1_100, 2_080)],
            ),
            seg(
                2_080,
                5_600,
                &[
                    ("So", 2_080, 2_260),
                    ("a", 2_510, 2_600),
                    ("question.", 3_020, 5_600),
                ],
            ),
        ];

        snap_segments_to_audio_pauses(&mut segments, &audio);

        assert!(
            (2_260..=2_400).contains(&segments[0].end_ms),
            "expected seg[0].end_ms in 2260..=2400, got {}",
            segments[0].end_ms
        );
        assert!(
            (2_920..=3_020).contains(&segments[1].start_ms),
            "expected seg[1].start_ms in 2920..=3020, got {}",
            segments[1].start_ms
        );
        assert!(segments[0].end_ms <= segments[1].start_ms);
        for s in &segments {
            for w in &s.tokens {
                assert!(w.start_ms >= s.start_ms && w.end_ms <= s.end_ms);
                assert!(w.start_ms <= w.end_ms);
            }
            for pair in s.tokens.windows(2) {
                assert!(pair[0].end_ms <= pair[1].start_ms);
            }
        }
    }

    #[test]
    fn trims_leading_silence_and_extends_clipped_final_segment() {
        let sr = 16_000_u32;
        let mut samples = Vec::new();
        // Leading silence: 0..400 ms
        samples.resize(((sr as usize) * 400) / 1000, 0.0);
        // Speech: 400..2200 ms
        samples.extend(make_tone(sr, 1_800, 0.25));
        // Trailing silence: 2200..2800 ms
        samples.resize(samples.len() + ((sr as usize) * 600) / 1000, 0.0);
        let audio = MonoAudio::new(samples, sr).unwrap();

        let mut segments = vec![seg(0, 1_900, &[("Hello", 0, 900), ("world.", 900, 1_900)])];

        snap_segments_to_audio_pauses(&mut segments, &audio);

        assert!(
            (320..=420).contains(&segments[0].start_ms),
            "expected trimmed start_ms in 320..=420, got {}",
            segments[0].start_ms
        );
        assert!(
            (2_200..=2_350).contains(&segments[0].end_ms),
            "expected extended end_ms in 2200..=2350, got {}",
            segments[0].end_ms
        );
        assert_eq!(segments[0].tokens[0].start_ms, segments[0].start_ms);
        assert_eq!(segments[0].tokens[1].end_ms, segments[0].end_ms);
    }

    #[test]
    fn extends_first_segment_backward_when_starting_mid_word() {
        let sr = 16_000_u32;
        let mut samples = Vec::new();
        // Leading silence: 0..240 ms
        samples.resize(((sr as usize) * 240) / 1000, 0.0);
        // Speech: 240..2200 ms
        samples.extend(make_tone(sr, 1_960, 0.25));
        // Trailing silence: 2200..2500 ms
        samples.resize(samples.len() + ((sr as usize) * 300) / 1000, 0.0);
        let audio = MonoAudio::new(samples, sr).unwrap();

        // Simulate DTW starting 60 ms late on the first word.
        let mut segments = vec![seg(300, 2_250, &[("I", 300, 500), ("fell", 500, 2_250)])];
        snap_segments_to_audio_pauses(&mut segments, &audio);

        assert!(
            (170..=240).contains(&segments[0].start_ms),
            "expected extended start_ms in 170..=240, got {}",
            segments[0].start_ms
        );
        assert_eq!(segments[0].tokens[0].start_ms, segments[0].start_ms);
    }

    #[test]
    fn handles_empty_and_continuous_speech_gracefully() {
        let sr = 16_000_u32;
        let audio = MonoAudio::new(make_tone(sr, 3_000, 0.25), sr).unwrap();
        let mut empty: Vec<NewSegment> = Vec::new();
        snap_segments_to_audio_pauses(&mut empty, &audio);
        assert!(empty.is_empty());

        let mut segs = vec![
            seg(0, 1_400, &[("first", 0, 700), ("part", 700, 1_400)]),
            seg(
                1_400,
                3_000,
                &[("second", 1_400, 2_200), ("part", 2_200, 3_000)],
            ),
        ];
        snap_segments_to_audio_pauses(&mut segs, &audio);
        assert!(segs[0].end_ms <= segs[1].start_ms);
        assert!(segs[0].start_ms < segs[0].end_ms);
        assert!(segs[1].start_ms < segs[1].end_ms);
    }
}

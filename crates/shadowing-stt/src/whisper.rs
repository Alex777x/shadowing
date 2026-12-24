use std::path::Path;

use shadowing_core::NewSegment;
use shadowing_dsp::read_wav;
use whisper_rs::{
    DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters,
};

use crate::align::snap_segments_to_audio_pauses;
use crate::error::{SttError, SttResult};
use crate::subtitles::{TimedWord, group_words_into_segments};

#[derive(Debug, Clone)]
struct RawWordSpan {
    word: String,
    t0_ms: u64,
    t1_ms: u64,
    first_dtw_ms: Option<u64>,
    last_dtw_ms: Option<u64>,
    confidence: f32,
}

pub(crate) fn dtw_preset_for_model_path(model_path: &Path) -> DtwMode<'static> {
    let name = model_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let preset = if name.contains("large-v3-turbo") || name.contains("turbo") {
        Some(DtwModelPreset::LargeV3Turbo)
    } else if name.contains("large-v3") {
        Some(DtwModelPreset::LargeV3)
    } else if name.contains("large-v2") {
        Some(DtwModelPreset::LargeV2)
    } else if name.contains("large-v1") {
        Some(DtwModelPreset::LargeV1)
    } else if name.contains("medium.en") {
        Some(DtwModelPreset::MediumEn)
    } else if name.contains("medium") {
        Some(DtwModelPreset::Medium)
    } else if name.contains("small.en") {
        Some(DtwModelPreset::SmallEn)
    } else if name.contains("small") {
        Some(DtwModelPreset::Small)
    } else if name.contains("base.en") {
        Some(DtwModelPreset::BaseEn)
    } else if name.contains("base") {
        Some(DtwModelPreset::Base)
    } else if name.contains("tiny.en") {
        Some(DtwModelPreset::TinyEn)
    } else if name.contains("tiny") {
        Some(DtwModelPreset::Tiny)
    } else {
        None
    };

    match preset {
        Some(model_preset) => DtwMode::ModelPreset { model_preset },
        None => DtwMode::TopMost { n_top: 4 },
    }
}

fn finalize_word_spans(raw_words: Vec<RawWordSpan>, audio_dur_ms: u64) -> Vec<TimedWord> {
    let mut out = Vec::with_capacity(raw_words.len());
    let mut prev_start_ms = 0_u64;

    for i in 0..raw_words.len() {
        let raw = &raw_words[i];
        let raw_start = raw.first_dtw_ms.unwrap_or(raw.t0_ms);
        let start_ms = raw_start.max(prev_start_ms).min(audio_dur_ms);
        prev_start_ms = start_ms;

        let next_start_ms = raw_words.get(i + 1).map(|n| {
            n.first_dtw_ms
                .unwrap_or(n.t0_ms)
                .max(start_ms)
                .min(audio_dur_ms)
        });

        let end_ms = if raw.first_dtw_ms.is_some() {
            let trimmed = raw.word.trim_end_matches(['"', '\'', ')', ']', '”', '’']);
            let tail_ms = if trimmed.ends_with(['.', '?', '!']) {
                240
            } else {
                180
            };
            let dtw_base = raw.last_dtw_ms.unwrap_or(start_ms).max(start_ms);
            let mut est = dtw_base.saturating_add(tail_ms);
            if let Some(next_s) = next_start_ms
                && next_s > start_ms
            {
                est = est.min(next_s);
            }
            est
        } else {
            let mut est = raw.t1_ms.max(start_ms);
            if let Some(next_s) = next_start_ms
                && next_s > start_ms
            {
                est = est.min(next_s);
            }
            est
        };

        let clamped_end = end_ms.max(start_ms + 40).min(audio_dur_ms.max(start_ms));
        out.push(TimedWord {
            word: raw.word.clone(),
            start_ms,
            end_ms: clamped_end,
            confidence: raw.confidence,
        });
    }

    out
}

/// Transcribe a normalized 16 kHz mono WAV file using local `whisper-rs` (with Metal on macOS).
pub async fn transcribe_wav_16k(
    wav_16k_path: &Path,
    model_path: &Path,
    language: Option<String>,
) -> SttResult<Vec<NewSegment>> {
    let wav_path = wav_16k_path.to_path_buf();
    let model = model_path.to_path_buf();

    tokio::task::spawn_blocking(move || transcribe_blocking(&wav_path, &model, language.as_deref()))
        .await
        .map_err(|e| SttError::Whisper(format!("transcription task failed: {e}")))?
}

fn transcribe_blocking(
    wav_16k_path: &Path,
    model_path: &Path,
    language: Option<&str>,
) -> SttResult<Vec<NewSegment>> {
    if !model_path.exists() {
        return Err(SttError::ModelMissing(model_path.display().to_string()));
    }

    let audio = read_wav(wav_16k_path)?;
    if audio.samples.is_empty() {
        return Ok(Vec::new());
    }
    let audio_dur_ms = (audio.samples.len() as u64 * 1000) / u64::from(audio.sample_rate.max(1));

    let mut ctx_params = WhisperContextParameters::default();
    ctx_params.dtw_parameters(DtwParameters {
        mode: dtw_preset_for_model_path(model_path),
        ..DtwParameters::default()
    });

    let ctx = WhisperContext::new_with_params(model_path, ctx_params)
        .map_err(|e| SttError::Whisper(e.to_string()))?;

    let mut state = ctx
        .create_state()
        .map_err(|e| SttError::Whisper(e.to_string()))?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 8)) as i32;
    params.set_n_threads(threads);
    params.set_translate(false);
    params.set_token_timestamps(true);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_language(language);

    state
        .full(params, &audio.samples)
        .map_err(|e| SttError::Whisper(e.to_string()))?;

    let n_segments = state.full_n_segments();
    let mut raw_words: Vec<RawWordSpan> = Vec::new();

    for seg_idx in 0..n_segments {
        let Some(segment) = state.get_segment(seg_idx) else {
            continue;
        };
        let n_tokens = segment.n_tokens();

        let mut current_word = String::new();
        let mut current_t0_ms = 0_u64;
        let mut current_t1_ms = 0_u64;
        let mut first_dtw_ms: Option<u64> = None;
        let mut last_dtw_ms: Option<u64> = None;
        let mut current_prob = 1.0_f32;

        for tok_idx in 0..n_tokens {
            let Some(token) = segment.get_token(tok_idx) else {
                continue;
            };
            let Ok(piece_cow) = token.to_str_lossy() else {
                continue;
            };
            let piece = piece_cow.as_ref();

            // Skip Whisper special control/metadata tokens like `[_BEG_]`, `[MUSIC]`, `<|en|>`.
            let trimmed = piece.trim();
            if trimmed.is_empty()
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
                || (trimmed.starts_with("<|") && trimmed.ends_with("|>"))
            {
                continue;
            }

            let data = token.token_data();
            // Whisper timestamps are in 10ms centiseconds.
            let t0_ms = u64::try_from(data.t0.max(0)).unwrap_or(0) * 10;
            let t1_ms = u64::try_from(data.t1.max(0)).unwrap_or(0) * 10;
            let dtw_ms = u64::try_from(data.t_dtw).ok().map(|v| v * 10);
            let prob = token.token_probability().clamp(0.0, 1.0);

            let starts_new_word = piece.starts_with(char::is_whitespace) || current_word.is_empty();
            if starts_new_word && !current_word.is_empty() {
                raw_words.push(RawWordSpan {
                    word: current_word.trim().to_string(),
                    t0_ms: current_t0_ms,
                    t1_ms: current_t1_ms.max(current_t0_ms),
                    first_dtw_ms,
                    last_dtw_ms,
                    confidence: current_prob,
                });
                current_word.clear();
                first_dtw_ms = None;
                last_dtw_ms = None;
            }

            if current_word.is_empty() {
                current_t0_ms = t0_ms;
                current_t1_ms = t1_ms;
                first_dtw_ms = dtw_ms;
                last_dtw_ms = dtw_ms;
                current_prob = prob;
            } else {
                current_t1_ms = current_t1_ms.max(t1_ms);
                if first_dtw_ms.is_none() {
                    first_dtw_ms = dtw_ms;
                }
                if dtw_ms.is_some() {
                    last_dtw_ms = dtw_ms;
                }
                current_prob = current_prob.min(prob);
            }
            current_word.push_str(piece);
        }

        if !current_word.trim().is_empty() {
            raw_words.push(RawWordSpan {
                word: current_word.trim().to_string(),
                t0_ms: current_t0_ms,
                t1_ms: current_t1_ms.max(current_t0_ms),
                first_dtw_ms,
                last_dtw_ms,
                confidence: current_prob,
            });
        }
    }

    let timed_words = finalize_word_spans(raw_words, audio_dur_ms);
    let mut segments = group_words_into_segments(timed_words);
    snap_segments_to_audio_pauses(&mut segments, &audio);
    Ok(segments)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn maps_model_filenames_to_dtw_presets() {
        assert!(matches!(
            dtw_preset_for_model_path(Path::new("/m/ggml-base.en.bin")),
            DtwMode::ModelPreset {
                model_preset: DtwModelPreset::BaseEn
            }
        ));
        assert!(matches!(
            dtw_preset_for_model_path(Path::new("/m/ggml-small.bin")),
            DtwMode::ModelPreset {
                model_preset: DtwModelPreset::Small
            }
        ));
        assert!(matches!(
            dtw_preset_for_model_path(Path::new("/m/ggml-large-v3-turbo.bin")),
            DtwMode::ModelPreset {
                model_preset: DtwModelPreset::LargeV3Turbo
            }
        ));
        assert!(matches!(
            dtw_preset_for_model_path(Path::new("/m/custom.bin")),
            DtwMode::TopMost { n_top: 4 }
        ));
    }

    #[test]
    fn finalizes_dtw_word_spans_without_swallowing_pauses() {
        let raw = vec![
            RawWordSpan {
                word: "cowardice.".to_string(),
                t0_ms: 7_310,
                t1_ms: 8_080,
                first_dtw_ms: Some(7_800),
                last_dtw_ms: Some(8_120),
                confidence: 0.95,
            },
            RawWordSpan {
                word: "So".to_string(),
                t0_ms: 8_080,
                t1_ms: 8_260,
                first_dtw_ms: Some(9_040),
                last_dtw_ms: Some(9_040),
                confidence: 0.98,
            },
            RawWordSpan {
                word: "a".to_string(),
                t0_ms: 8_510,
                t1_ms: 8_600,
                first_dtw_ms: Some(9_160),
                last_dtw_ms: Some(9_160),
                confidence: 0.99,
            },
        ];

        let words = finalize_word_spans(raw, 10_000);
        assert_eq!(words[0].start_ms, 7_800);
        assert_eq!(words[0].end_ms, 8_360);
        assert_eq!(words[1].start_ms, 9_040);
        assert_eq!(words[1].end_ms, 9_160);
        assert_eq!(words[2].start_ms, 9_160);
        assert_eq!(words[2].end_ms, 9_340);
    }
}

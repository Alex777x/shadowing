use std::f32::consts::PI;

use shadowing_core::{
    AppPaths, CoreResult, Database, MediaItem, MediaStatus, NewSegment, NewWordToken, SourceType,
    normalize_word, now_rfc3339,
};
use shadowing_dsp::{MonoAudio, write_wav};
use uuid::Uuid;

struct DemoPhraseSpec {
    text: &'static str,
    duration_ms: u64,
    base_hz: f32,
    slope: f32,
}

const DEMO_PHRASES: &[DemoPhraseSpec] = &[
    DemoPhraseSpec {
        text: "Could you pick it up on your way home?",
        duration_ms: 2_600,
        base_hz: 165.0,
        slope: 0.30,
    },
    DemoPhraseSpec {
        text: "Let's take a closer look at how this works.",
        duration_ms: 2_800,
        base_hz: 155.0,
        slope: -0.22,
    },
    DemoPhraseSpec {
        text: "Practice the melody and rhythm of each phrase.",
        duration_ms: 2_900,
        base_hz: 170.0,
        slope: 0.18,
    },
];

/// Generate a self-contained melodic demo item with 3 English phrases so the user
/// can test playback, looping, pitch visualization, and mic recording immediately.
pub fn create_demo_media(paths: &AppPaths, db: &mut Database) -> CoreResult<MediaItem> {
    let media_id = Uuid::new_v4().hyphenated().to_string();
    let layout = paths.ensure_media_dir(&media_id)?;

    let mut samples_48k = Vec::new();
    let mut samples_16k = Vec::new();
    let mut segments = Vec::with_capacity(DEMO_PHRASES.len());
    let mut cursor_ms = 0_u64;

    for phrase in DEMO_PHRASES {
        let gap_ms = 350_u64;
        append_silence(&mut samples_48k, 48_000, gap_ms);
        append_silence(&mut samples_16k, 16_000, gap_ms);
        cursor_ms += gap_ms;

        let start_ms = cursor_ms;
        let end_ms = start_ms + phrase.duration_ms;

        append_melodic_phrase(
            &mut samples_48k,
            48_000,
            phrase.duration_ms,
            phrase.base_hz,
            phrase.slope,
        );
        append_melodic_phrase(
            &mut samples_16k,
            16_000,
            phrase.duration_ms,
            phrase.base_hz,
            phrase.slope,
        );

        let tokens = build_demo_tokens(phrase.text, start_ms, end_ms);
        segments.push(NewSegment {
            start_ms,
            end_ms,
            text: phrase.text.to_string(),
            speaker_id: Some("A".to_string()),
            tokens,
        });

        cursor_ms = end_ms;
    }

    append_silence(&mut samples_48k, 48_000, 300);
    append_silence(&mut samples_16k, 16_000, 300);
    let total_ms = cursor_ms + 300;

    let a48 = MonoAudio::new(samples_48k, 48_000)
        .map_err(|e| shadowing_core::CoreError::InvalidId(format!("demo 48k audio error: {e}")))?;
    write_wav(&layout.audio_48k, &a48).map_err(|e| {
        shadowing_core::CoreError::InvalidId(format!("failed to write demo 48k WAV: {e}"))
    })?;
    let a16 = MonoAudio::new(samples_16k, 16_000)
        .map_err(|e| shadowing_core::CoreError::InvalidId(format!("demo 16k audio error: {e}")))?;
    write_wav(&layout.audio_16k, &a16).map_err(|e| {
        shadowing_core::CoreError::InvalidId(format!("failed to write demo 16k WAV: {e}"))
    })?;

    let item = MediaItem {
        id: media_id.clone(),
        title: "Demo: Everyday English Shadowing".to_string(),
        source_type: SourceType::Local,
        source_url_or_path: layout.audio_48k.display().to_string(),
        language: "en".to_string(),
        duration_ms: total_ms,
        has_video: false,
        status: MediaStatus::Ready,
        created_at: now_rfc3339(),
    };

    db.upsert_media_item(&item)?;
    db.replace_segments(&media_id, &segments)?;
    Ok(item)
}

fn append_silence(buf: &mut Vec<f32>, sample_rate: u32, duration_ms: u64) {
    let count = ((u64::from(sample_rate) * duration_ms) / 1000) as usize;
    buf.resize(buf.len() + count, 0.0);
}

fn append_melodic_phrase(
    buf: &mut Vec<f32>,
    sample_rate: u32,
    duration_ms: u64,
    base_hz: f32,
    slope: f32,
) {
    let count = ((u64::from(sample_rate) * duration_ms) / 1000) as usize;
    let mut phase = 0.0_f32;
    for i in 0..count {
        let p = i as f32 / count.max(1) as f32;
        let modulation = 1.0 + 0.14 * (3.0 * PI * p).sin() + slope * (p - 0.5);
        let hz = (base_hz * modulation).clamp(80.0, 420.0);
        phase += 2.0 * PI * hz / sample_rate as f32;

        // Syllabic amplitude pulsing so waveform & rhythm envelope look natural.
        let syllable_env = (0.35 + 0.65 * (7.0 * PI * p).sin().abs()).min(1.0);
        let edge_fade = (p * PI).sin().powf(0.25);
        let sample =
            0.35 * edge_fade * syllable_env * (0.6 * phase.sin() + 0.25 * (2.0 * phase).sin());
        buf.push(sample);
    }
}

fn build_demo_tokens(text: &str, start_ms: u64, end_ms: u64) -> Vec<NewWordToken> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let step = (end_ms.saturating_sub(start_ms)) / words.len() as u64;
    words
        .into_iter()
        .enumerate()
        .map(|(i, w)| {
            let w_start = start_ms + (i as u64) * step;
            let w_end = (w_start + step).min(end_ms);
            NewWordToken {
                word: w.to_string(),
                normalized_word: normalize_word(w),
                start_ms: w_start,
                end_ms: w_end,
                confidence: 1.0,
            }
        })
        .collect()
}

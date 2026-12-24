#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Diagnostic tool for verifying Whisper DTW transcription and acoustic pause snapping.
//!
//! Usage:
//!   cargo run -p shadowing-stt --example real_whisper_check -- <audio_16k.wav> <ggml-model.bin> [lang]

use std::path::PathBuf;
use std::time::Instant;

use shadowing_dsp::{MonoAudio, read_wav};
use shadowing_stt::transcribe_wav_16k;

fn rms_slice(audio: &MonoAudio, start_ms: u64, end_ms: u64) -> f32 {
    let sr = u64::from(audio.sample_rate);
    let s0 = ((start_ms * sr) / 1000) as usize;
    let s1 = ((end_ms * sr) / 1000) as usize;
    let s0 = s0.min(audio.samples.len());
    let s1 = s1.clamp(s0, audio.samples.len());
    if s1 <= s0 {
        return 0.0;
    }
    let slice = &audio.samples[s0..s1];
    (slice.iter().map(|&x| x * x).sum::<f32>() / slice.len() as f32).sqrt()
}

fn leading_silence_ms(audio: &MonoAudio, start_ms: u64, end_ms: u64, thr: f32) -> u64 {
    let mut t = start_ms;
    while t + 10 <= end_ms {
        if rms_slice(audio, t, t + 20) > thr {
            break;
        }
        t += 10;
    }
    t.saturating_sub(start_ms)
}

fn trailing_silence_ms(audio: &MonoAudio, start_ms: u64, end_ms: u64, thr: f32) -> u64 {
    let mut t = end_ms;
    while t >= start_ms + 20 {
        if rms_slice(audio, t - 20, t) > thr {
            break;
        }
        t -= 10;
    }
    end_ms.saturating_sub(t)
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!(
            "Usage: {} <audio_16k.wav> <ggml-model.bin> [lang]",
            args.first().map_or("real_whisper_check", String::as_str)
        );
        std::process::exit(1);
    }

    let wav_16k = PathBuf::from(&args[1]);
    let model = PathBuf::from(&args[2]);
    let lang = args.get(3).cloned();

    let audio_16k = read_wav(&wav_16k).expect("failed to read 16 kHz WAV");
    let dur_ms = audio_16k.duration_ms();
    println!(
        "Loaded {} ({dur_ms} ms, {} Hz)",
        wav_16k.display(),
        audio_16k.sample_rate
    );

    let mut frame_rms = Vec::new();
    let mut t = 0_u64;
    while t + 20 <= dur_ms {
        frame_rms.push(rms_slice(&audio_16k, t, t + 20));
        t += 20;
    }
    frame_rms.sort_by(f32::total_cmp);
    let noise_floor = frame_rms
        .get((frame_rms.len() * 15) / 100)
        .copied()
        .unwrap_or(0.0);
    let p90 = frame_rms
        .get((frame_rms.len() * 90) / 100)
        .copied()
        .unwrap_or(0.01);
    let thr = (p90 * 0.10)
        .clamp(
            (noise_floor * 2.0).min((p90 * 0.24).max(0.004)),
            (p90 * 0.24).max(0.004),
        )
        .max(0.004);
    println!("Global RMS: noise_floor={noise_floor:.4}, p90={p90:.4}, silence_thr={thr:.4}");

    let started = Instant::now();
    let segments = transcribe_wav_16k(&wav_16k, &model, lang)
        .await
        .expect("transcribe_wav_16k failed");
    println!(
        "Transcribed {} segments in {:.2}s",
        segments.len(),
        started.elapsed().as_secs_f64()
    );

    let mut overlaps = 0_usize;
    let mut high_lead = 0_usize;
    let mut clipped = 0_usize;
    let mut total_lead = 0_u64;
    let mut total_trail = 0_u64;

    for (idx, seg) in segments.iter().enumerate() {
        let rms_e = rms_slice(&audio_16k, seg.end_ms.saturating_sub(40), seg.end_ms);
        let lead = leading_silence_ms(&audio_16k, seg.start_ms, seg.end_ms, thr);
        let trail = trailing_silence_ms(&audio_16k, seg.start_ms, seg.end_ms, thr);
        total_lead += lead;
        total_trail += trail;
        if lead > 250 {
            high_lead += 1;
        }
        if rms_e > thr * 1.5 {
            clipped += 1;
        }
        if let Some(next) = segments.get(idx + 1)
            && seg.end_ms > next.start_ms
        {
            overlaps += 1;
        }
        if idx < 10 {
            println!(
                "  #{:>3} {:>6}..{:<6} ({:>5}ms) lead={:>3}ms trail={:>3}ms | {}",
                idx + 1,
                seg.start_ms,
                seg.end_ms,
                seg.end_ms.saturating_sub(seg.start_ms),
                lead,
                trail,
                seg.text
            );
        }
    }

    let n = segments.len().max(1) as f64;
    println!(
        "Summary: overlaps={overlaps}, high_lead(>250ms)={high_lead}, clipped_end={clipped}, avg_lead={:.1}ms, avg_trail={:.1}ms",
        total_lead as f64 / n,
        total_trail as f64 / n
    );
}

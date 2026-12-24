#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Diagnostic tool for evaluating `compare_speech` on real WAV recordings.
//!
//! Usage:
//!   cargo run -p shadowing-dsp --example real_audio_check -- <native.wav> <take.wav> [start_ms] [end_ms]

use std::path::PathBuf;

use shadowing_dsp::{compare_speech, read_wav};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!(
            "Usage: {} <native.wav> <take.wav> [start_ms] [end_ms]",
            args.first().map_or("real_audio_check", String::as_str)
        );
        std::process::exit(1);
    }

    let native_path = PathBuf::from(&args[1]);
    let take_path = PathBuf::from(&args[2]);
    let native_full = read_wav(&native_path).expect("failed to read native WAV");
    let take = read_wav(&take_path).expect("failed to read take WAV");

    let start_ms = args.get(3).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let end_ms = args
        .get(4)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_else(|| native_full.duration_ms());

    let native_slice = native_full.slice_ms(start_ms, end_ms);
    let report = compare_speech(&native_slice, &take, 140);
    println!(
        "native={}ms ({}..{}ms) | take={}ms | intonation={:.1}% | rhythm={:.1}% | pace={:.2}x | active_range=({:.2}, {:.2})",
        native_slice.duration_ms(),
        start_ms,
        end_ms,
        take.duration_ms(),
        report.intonation_score,
        report.rhythm_score,
        report.pace_ratio,
        report.native_active_range.0,
        report.native_active_range.1,
    );
}

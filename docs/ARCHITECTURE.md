# Architecture

Shadowing is a Rust Edition 2024 Cargo workspace targeting desktop platforms (macOS, Linux, Windows).

## Workspace Crates

| Crate | Status | Responsibility |
|---|---|---|
| `shadowing-core` | Active | Data models, SQLite persistence (`rusqlite`, WAL, foreign keys, versioned migrations), safe path management (`AppPaths`), and typed UI localization (`en`, `es`, `ru`). |
| `shadowing-dsp` | Active | Pure-Rust audio DSP: bounded WAV I/O, RMS waveform & speech-bound detection, adaptive YIN pitch contour extraction, semitone/DTW comparison scoring, offline acoustic prosody (`StressLevel`, `PitchDirection`, pauses), and WSOLA pitch-preserving time-stretch. |
| `shadowing-audio` | Active | `cpal` playback & microphone recording workers sharing a lock-free `AudioClock` (`Acquire`/`Release` flags + SPSC ring buffer), `pre-roll` and `15 ms` edge fades. |
| `shadowing-media` | Active | Hardened async wrappers around `ffmpeg`, `ffprobe`, and `yt-dlp` (strict HTTPS YouTube URL validation, timeouts, `kill_on_drop`, `--ignore-config`), plus a 2-slot windowed rawvideo frame decoder (`WindowedVideoDecoder`). |
| `shadowing-stt` | Active | `.srt`/`.vtt` parsing (including YouTube rolling `<c>` captions), sentence-first phrase grouping without comma splitting, verified GGML model downloads (SHA-256), `whisper-rs` transcription with DTW token timestamps, and acoustic RMS pause snapping (`align.rs`). |
| `shadowing-dict` | Active | HTTPS word/idiom/phrase translation client (`LazyLock<reqwest::Client>`, no redirects, 256 KiB cap) using Google Translate `gtx` + MyMemory fallback + Free Dictionary IPA enrichment. |
| `shadowing-app` | Active | `iced` 0.14 GUI, async job orchestration, cached comparison deck canvas, coaching explanations, procedural icon generator, and demo phrase synthesizer. |
| `shadowing-srs` | Scaffold | Planned FSRS spaced-repetition scheduler for vocabulary cards and weak segments. |
| `shadowing-ai` | Scaffold | Planned optional BYOK AI feedback adapter. |

## Persistence & Data Layout

All user data lives under the OS data directory (`directories::ProjectDirs::from("org", "shadowing", "Shadowing")`):

```text
<app_data_dir>/
├── shadowing.db          # SQLite (WAL, foreign_keys=ON, 0600 on Unix)
├── models/               # Verified Whisper GGML models (ggml-*.bin)
├── dictionaries/         # Reserved for offline dictionary packs
└── media/
    └── <canonical-uuid>/
        ├── source.*      # Imported YouTube media (when applicable)
        ├── audio_48k.wav # Normalized 48 kHz mono PCM (playback & DSP)
        ├── audio_16k.wav # Normalized 16 kHz mono PCM (Whisper STT)
        ├── thumb.jpg     # Cached 240 px thumbnail preview
        ├── takes/        # Recorded user takes (0600 on Unix)
        └── clips/        # Reserved for SRS phrase audio clips
```

Settings (`ui_lang`, `target_lang`, `yt_quality`, `record_start_mode`, migration markers) are stored in the SQLite `settings` table as JSON values. Translation lookups are cached in `ai_cache`.

## Safety & Concurrency Boundaries

- Workspace lints enforce `unsafe_code = "forbid"`, `clippy::unwrap_used = "deny"`, and `clippy::expect_used = "deny"` outside `#[cfg(test)]`.
- Destructive filesystem helpers (`AppPaths::remove_media_dir`, `AppPaths::remove_take_file`) validate canonical UUIDs, resolve `media_root`, reject symlinks via `symlink_metadata`, and verify containment before unlinking.
- Startup orphan cleanup runs **only** when SQLite opened persistently with no fallback warning.
- `AudioPlayer` coordinates playback lifecycle with a single `AtomicU8` (`STATE_PLAYING`, `STATE_PAUSED`, `STATE_FINISHED`) using `compare_exchange`, publishing playing state before calling `stream.play()` so short clips cannot wedge UI state.
- `WindowedVideoDecoder` holds a 2-slot cache (`[Option<DecodedWindow>; 2]`) to prevent prefetch thrashing and drops evicted frame buffers outside the mutex.
- `ComparisonDeckCanvas` caches static waveform, pitch, and marker geometry inside `iced::widget::canvas::Cache` so 30 FPS playhead/overlay redraws avoid recomputing DSP curves.

## Verification

Diagnostic CLI examples (taking explicit file paths):

```bash
cargo run -p shadowing-dsp --example real_audio_check -- <native.wav> <take.wav> [start_ms] [end_ms]
cargo run -p shadowing-stt --example real_whisper_check -- <audio_16k.wav> <ggml-model.bin> [lang]
```

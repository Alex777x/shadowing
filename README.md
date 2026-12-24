# Shadowing

A local-first desktop speech shadowing studio written in pure Rust (`iced` + `cpal` + `SQLite` + `whisper-rs`).

Practice pronunciation, intonation, rhythm, and speaking pace against real native videos or audio recordings — with local Whisper transcription, DTW-aligned sentence boundaries, acoustic pitch & waveform comparison, gentle count-in / voice-triggered recording, and interactive word/idiom lookup.

## Features (v0.1.0)

- **Media Library & Import**
  - Import local video/audio files (`mp4`, `mkv`, `mov`, `webm`, `mp3`, `wav`, `m4a`).
  - Import YouTube videos with selectable download quality (`Audio only`, `360p`, `480p`, `720p`, `1080p`) via `yt-dlp`. Two-stage import fetches media first and subtitles best-effort so HTTP 429 rate limits never fail a video import.
  - Built-in synthetic **Demo Phrase** generator to start practicing without external files.
  - Video thumbnails, unambiguous human-readable durations, and clean deletion of a media item together with all recorded takes.
- **Local Whisper Transcription & Subtitle Parsing**
  - Download official GGML models (`tiny.en`, `base.en`, `base`, `small`) with exact byte-size and SHA-256 verification.
  - Local `whisper-rs` transcription (Metal-accelerated on macOS) with **DTW token alignment** and **acoustic RMS silence-valley boundary snapping** so phrases do not clip word endings or drag dead silence into the next phrase.
  - Sentence-first grouping preserves full sentences across internal commas and speaker pauses (no mid-sentence comma splitting).
  - Supports `.srt` and `.vtt` (including rolling YouTube word-timed `<c>` captions).
- **Practice Studio**
  - **Soft Playback Start**: `200 ms` pre-roll lead-in on phrases with `15 ms` fade-in/out to prevent startling starts or clicks.
  - **Pitch-Preserving Speed Control**: WSOLA time-stretching (`0.75x`, `0.85x`, `1.00x`, `1.25x`), A–B looping, Phrase-by-Phrase and Continuous (`Stream`) modes.
  - **Record Start Modes** (persisted in SQLite): `3-2-1` visual countdown, `On voice` (voice-triggered start with ambient noise calibration), or `Instant`.
  - **Live Pacing Guide**: moving red `REC` bar follows the native speaker's pace while you record.
  - **Listen Modes**: `1: Native`, `2: My Take`, and `3: A→B Compare` (with automatic edge trimming and peak normalization).
  - **Blind Mode** (`B`): cycle between `Text`, `Masked` (click words to reveal), and `Audio Only`.
  - **Interactive Word & Idiom Translation**: click any word, `Shift+Click` (or use expand buttons) for multi-word idioms, or translate the full phrase; results are cached locally in SQLite.
  - **Offline Acoustic Prosody**: highlights stressed words (`Weak`/`Normal`/`Strong`), pitch glides (`↗`/`↘`), and genuine acoustic pauses (`|`/`‖`).
- **Acoustic Comparison Deck & Coaching**
  - Cached dual-layer canvas plotting normalized RMS rhythm bars, speaker-fair semitone pitch contours, stressed-word markers, and click-to-seek.
  - View filters: `All`, `Rhythm`, `Melody`.
  - Dynamic explanations and improvement tips for **Intonation**, **Rhythm**, and **Pace**.
- **Multilingual UI**: English (default), Spanish (`ES`), and Russian (`RU`).

## Prerequisites

- **Rust** `1.85+` (Edition 2024)
- **CMake** and a C/C++ compiler (required to build `whisper-rs`)
- **Linux only**: ALSA development headers (`libasound2-dev` on Debian/Ubuntu) and GTK/fontconfig dependencies for `iced`/`rfd`
- **Runtime CLI tools** (recommended):
  - `ffmpeg` and `ffprobe` — audio normalization, thumbnails, and windowed video preview
  - `yt-dlp` — optional, for importing YouTube URLs

On macOS with Homebrew:

```bash
brew install cmake ffmpeg yt-dlp
```

On Ubuntu/Debian:

```bash
sudo apt-get update && sudo apt-get install -y cmake build-essential pkg-config libasound2-dev ffmpeg
```

## Build & Run

```bash
# Run in release mode (recommended for smooth DSP and Whisper inference)
cargo run --release -p shadowing-app

# Run tests and lints
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

### macOS App Bundle (with Custom Icon & Ad-Hoc Signing)

```bash
# Builds target/release/Shadowing.app, generates AppIcon.icns in target/icon-build, signs, and launches
./scripts/bundle_macos_app.sh

# Useful flags
./scripts/bundle_macos_app.sh --no-launch
./scripts/bundle_macos_app.sh --dev
```

## Keyboard Shortcuts (Studio)

| Key | Action |
|---|---|
| `Space` | Play / Pause |
| `R` | Start / Stop recording (or cancel `3-2-1` / voice wait) |
| `←` / `→` | Previous / Next phrase |
| `L` | Toggle phrase loop |
| `B` | Cycle Blind Mode (`Text` → `Masked` → `Audio Only`) |
| `E` | Toggle acoustic stress markers |
| `/` | Search phrases |
| `1` / `2` / `3` | Play Native / My Take / A→B Compare |
| `Esc` | Cancel pending recording, close translation, or close metric help |

## Network & Privacy

Your media library, voice recordings, SQLite database, and Whisper transcriptions stay **100% local** in your OS app data directory (created with `0700` permissions on Unix; database and WAV takes use `0600`).

Network requests occur **only** when you explicitly trigger these actions:

1. **YouTube import**: runs `yt-dlp` against allowlisted HTTPS `youtube.com` / `youtu.be` URLs (`--ignore-config`, `--no-exec`, `--ies youtube`, `--max-filesize 500M`, timeout enforced).
2. **Whisper model download**: downloads official GGML weights over HTTPS from Hugging Face (`huggingface.co/ggerganov/whisper.cpp`), verified by exact byte size and SHA-256 before installation.
3. **Word/phrase translation**: queries Google Translate (`translate.googleapis.com`, fallback `api.mymemory.translated.net`) and Free Dictionary (`api.dictionaryapi.dev`) over HTTPS with no redirects and response size caps, then caches results in local SQLite.

## Roadmap

Two workspace crates are scaffolded as placeholders for upcoming releases:

- `crates/shadowing-srs` — FSRS spaced-repetition vocabulary & weak-phrase review queue (`fsrs`).
- `crates/shadowing-ai` — optional BYOK coaching/feedback layer (strictly opt-in).

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for workspace structure and design details.

## Contributing & Security

- Contributions, bug reports, and translations are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md).
- To report a security vulnerability, see [SECURITY.md](SECURITY.md).

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.

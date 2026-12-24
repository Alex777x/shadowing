# Contributing to Shadowing

Thanks for your interest in improving Shadowing! Bug reports, translations, DSP improvements, and PRs are all welcome.

## Development Setup

1. Install Rust `1.85+`, `cmake`, `ffmpeg`, and (optionally) `yt-dlp`. On Linux, also install `libasound2-dev`.
2. Clone the repo and verify tests pass:
   ```bash
   cargo test --workspace
   ```

## Code Quality Rules

All pull requests must pass:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Workspace lints strictly enforce:
- `unsafe_code = "forbid"`
- `clippy::unwrap_used = "deny"` and `clippy::expect_used = "deny"` (allowed inside `#[cfg(test)]` modules with `#![allow(clippy::unwrap_used, clippy::expect_used)]`)
- Parameterized SQLite queries only (`params![...]`)
- Bounded I/O, explicit timeouts, and `kill_on_drop(true)` on external CLI subprocesses
- HTTPS-only network calls with response size limits

## Translations

UI strings live in `crates/shadowing-core/src/i18n.rs`, coaching tips in `crates/shadowing-app/src/coaching.rs`, and duration formatting in `crates/shadowing-app/src/style.rs`. Currently supported: English (`en`, default), Spanish (`es`), and Russian (`ru`).

## Submitting Changes

- Keep PRs focused on a single bug fix, feature, or refactor.
- Add unit tests for new logic (in-memory SQLite for DB changes, synthetic waveforms for DSP).
- Avoid committing generated binaries, personal paths, or local media files.

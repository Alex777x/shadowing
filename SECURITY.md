# Security Policy

## Supported Versions

Only the latest release / `main` branch receives security fixes.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately using **GitHub Security Advisories** (`Security` → `Report a vulnerability` on this repository). Include:
- Affected file(s) and version/commit
- Steps to reproduce or a proof of concept
- Potential impact

## Trust Boundaries & Controls

- **Local files & media**: audio/video inputs are canonicalized and checked as regular files; `ffmpeg`/`ffprobe` use `-protocol_whitelist file`, timeouts, and `kill_on_drop(true)`. WAV reading caps preallocation and sanitizes non-finite float samples. Subtitle files are capped at 10 MiB.
- **YouTube URLs**: strictly validated (`https://`, allowlisted YouTube hosts, no explicit ports/credentials, video path prefixes only) and passed to `yt-dlp` after `--` with `--ignore-config`, `--no-exec`, `--ies youtube`, `--match-filter !is_live`, and `--max-filesize 500M`.
- **Network APIs**: HTTPS-only `reqwest` clients with timeouts; translation client disables redirects and caps response bodies at 256 KiB; Whisper GGML downloads require exact byte-size and SHA-256 verification before renaming into `models/`.
- **Filesystem deletion**: `AppPaths::remove_media_dir` and `AppPaths::remove_take_file` reject symlinks and verify canonical containment inside `media/<uuid>/`.
- **Database**: 100% parameterized SQLite queries with `PRAGMA foreign_keys = ON` and private file permissions (`0600` on Unix).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use shadowing_core::MediaLayout;
use tokio::process::Command;
use url::Url;

use crate::error::{MediaError, MediaResult};

const ALLOWED_YOUTUBE_HOSTS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "youtu.be",
    "music.youtube.com",
];

/// Preferred quality preset for YouTube downloads via `yt-dlp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum YoutubeQuality {
    /// Download audio stream only (smallest & fastest).
    AudioOnly,
    /// Up to 360p MP4.
    P360,
    /// Up to 480p MP4 (matches the Studio video viewport width).
    #[default]
    P480,
    /// Up to 720p MP4.
    P720,
    /// Up to 1080p MP4.
    P1080,
}

impl YoutubeQuality {
    /// All quality presets in ascending order.
    pub const ALL: &'static [Self] = &[
        Self::AudioOnly,
        Self::P360,
        Self::P480,
        Self::P720,
        Self::P1080,
    ];

    /// `yt-dlp` `-f` format selector string enforcing this cap.
    pub fn format_selector(self) -> &'static str {
        match self {
            Self::AudioOnly => "ba[ext=m4a]/ba/b",
            Self::P360 => {
                "bv*[height<=360][ext=mp4]+ba[ext=m4a]/bv*[height<=360]+ba/b[height<=360]/b"
            }
            Self::P480 => {
                "bv*[height<=480][ext=mp4]+ba[ext=m4a]/bv*[height<=480]+ba/b[height<=480]/b"
            }
            Self::P720 => {
                "bv*[height<=720][ext=mp4]+ba[ext=m4a]/bv*[height<=720]+ba/b[height<=720]/b"
            }
            Self::P1080 => {
                "bv*[height<=1080][ext=mp4]+ba[ext=m4a]/bv*[height<=1080]+ba/b[height<=1080]/b"
            }
        }
    }

    /// Whether this preset downloads audio only without video.
    pub fn is_audio_only(self) -> bool {
        matches!(self, Self::AudioOnly)
    }

    /// Stable string key for SQLite persistence.
    pub fn as_setting(self) -> &'static str {
        match self {
            Self::AudioOnly => "audio",
            Self::P360 => "360p",
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
        }
    }

    /// Parse stored setting string (defaults to [`Self::P480`]).
    pub fn from_setting(raw: &str) -> Self {
        match raw.trim().trim_matches('"') {
            "audio" => Self::AudioOnly,
            "360p" => Self::P360,
            "480p" => Self::P480,
            "720p" => Self::P720,
            "1080p" => Self::P1080,
            _ => Self::P480,
        }
    }
}

/// Result of a successful YouTube download via `yt-dlp`.
#[derive(Debug, Clone)]
pub struct DownloadedMedia {
    /// Video title reported by `yt-dlp`.
    pub title: String,
    /// Detected language if provided, else `"en"`.
    pub language: String,
    /// Path to downloaded media file inside the media directory.
    pub source_path: PathBuf,
    /// Optional path to downloaded `.vtt` or `.srt` subtitle file.
    pub subtitle_path: Option<PathBuf>,
    /// Optional warning if best-effort subtitle download failed (e.g. HTTP 429).
    pub subtitle_warning: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct YtDlpMetadata {
    title: Option<String>,
    language: Option<String>,
    subtitles: Option<HashMap<String, serde_json::Value>>,
    automatic_captions: Option<HashMap<String, serde_json::Value>>,
}

/// Strictly validate that `raw` is a safe HTTPS YouTube URL.
///
/// Prevents SSRF, local file access, and CLI flag injection (`--...`).
pub fn validate_youtube_url(raw: &str) -> MediaResult<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MediaError::InvalidUrl("URL is empty".to_string()));
    }
    if trimmed.starts_with('-') || trimmed.chars().any(char::is_whitespace) {
        return Err(MediaError::InvalidUrl(
            "URL contains forbidden prefix or whitespace".to_string(),
        ));
    }

    let parsed =
        Url::parse(trimmed).map_err(|e| MediaError::InvalidUrl(format!("malformed URL: {e}")))?;

    if parsed.scheme() != "https" {
        return Err(MediaError::InvalidUrl(
            "only https:// YouTube links are permitted".to_string(),
        ));
    }
    if parsed.port().is_some() {
        return Err(MediaError::InvalidUrl(
            "explicit port numbers are not allowed".to_string(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(MediaError::InvalidUrl(
            "credentials inside URL are not allowed".to_string(),
        ));
    }

    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| MediaError::InvalidUrl("URL is missing a host".to_string()))?;

    if !ALLOWED_YOUTUBE_HOSTS.contains(&host.as_str()) {
        return Err(MediaError::InvalidUrl(format!(
            "host '{host}' is not an allowed YouTube domain"
        )));
    }

    let path = parsed.path();
    let valid_path = if host == "youtu.be" {
        path.len() > 1 && path.starts_with('/')
    } else {
        path == "/watch"
            || path.starts_with("/shorts/")
            || path.starts_with("/embed/")
            || path.starts_with("/live/")
    };
    if !valid_path {
        return Err(MediaError::InvalidUrl(format!(
            "path '{path}' is not a supported YouTube video URL"
        )));
    }

    Ok(parsed)
}

/// Download a YouTube video (capped to `quality`) and, in a separate best-effort step,
/// fetch a single English subtitle track so HTTP 429 rate-limits never fail the video import.
pub async fn download_youtube(
    raw_url: &str,
    layout: &MediaLayout,
    quality: YoutubeQuality,
) -> MediaResult<DownloadedMedia> {
    let valid_url = validate_youtube_url(raw_url)?;
    let output_template = "source.%(ext)s";

    // Stage 1: download media + JSON metadata ONLY (no subtitle requests here).
    let mut stage1_args = vec![
        "--ignore-config",
        "--no-playlist",
        "--no-exec",
        "--no-overwrites",
        "--restrict-filenames",
        "--ies",
        "youtube",
        "--match-filter",
        "!is_live",
        "--max-filesize",
        "500M",
        "--socket-timeout",
        "15",
        "-f",
        quality.format_selector(),
    ];
    if !quality.is_audio_only() {
        stage1_args.extend(["--merge-output-format", "mp4"]);
    }
    stage1_args.extend([
        "-o",
        output_template,
        "--print-json",
        "--",
        valid_url.as_str(),
    ]);

    let output = tokio::time::timeout(
        std::time::Duration::from_secs(600),
        Command::new("yt-dlp")
            .current_dir(&layout.dir)
            .kill_on_drop(true)
            .args(stage1_args)
            .output(),
    )
    .await
    .map_err(|_| MediaError::CommandFailed {
        tool: "yt-dlp",
        message: "download timed out after 10 minutes".to_string(),
    })??;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(MediaError::CommandFailed {
            tool: "yt-dlp",
            message: if stderr.is_empty() {
                format!("exited with status {}", output.status)
            } else {
                stderr
            },
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let meta = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .and_then(|line| serde_json::from_str::<YtDlpMetadata>(line).ok())
        .unwrap_or_default();

    let title = meta
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "YouTube Video".to_string());
    let language = meta
        .language
        .as_deref()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "en".to_string());

    // Stage 2: best-effort download of AT MOST ONE English subtitle track.
    let mut subtitle_warning: Option<String> = None;
    if let Some((lang, is_auto)) = pick_best_english_track(&meta) {
        let mut args = vec![
            "--ignore-config",
            "--no-playlist",
            "--no-exec",
            "--no-overwrites",
            "--restrict-filenames",
            "--ies",
            "youtube",
            "--socket-timeout",
            "15",
            "--skip-download",
            "--sleep-subtitles",
            "2",
            "--ignore-errors",
            "--sub-format",
            "vtt/srt/best",
            "--sub-langs",
            lang.as_str(),
        ];
        if is_auto {
            args.push("--no-write-subs");
            args.push("--write-auto-subs");
        } else {
            args.push("--write-subs");
            args.push("--no-write-auto-subs");
        }
        args.extend(["-o", output_template, "--", valid_url.as_str()]);

        if let Ok(Ok(sub_output)) = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            Command::new("yt-dlp")
                .current_dir(&layout.dir)
                .kill_on_drop(true)
                .args(args)
                .output(),
        )
        .await
        {
            let stderr = String::from_utf8_lossy(&sub_output.stderr);
            let is_rate_limited =
                stderr.contains("429") || stderr.to_ascii_lowercase().contains("too many requests");
            if !sub_output.status.success() || is_rate_limited {
                subtitle_warning = Some(if is_rate_limited {
                    "rate_limited".to_string()
                } else {
                    let summary = stderr.trim();
                    if summary.is_empty() {
                        format!("subtitle fetch exited with {}", sub_output.status)
                    } else {
                        summary.to_string()
                    }
                });
            }
        }
    }

    let (source_path, subtitle_path) = locate_downloaded_files(&layout.dir)?;
    if subtitle_path.is_some() {
        subtitle_warning = None;
    }

    Ok(DownloadedMedia {
        title,
        language,
        source_path,
        subtitle_path,
        subtitle_warning,
    })
}

fn is_safe_lang_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 24
        && !code.starts_with('-')
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Choose at most ONE best English subtitle track from `yt-dlp` metadata.
///
/// Returns `(lang_code, is_auto)`. Prefers manually authored English tracks over
/// auto-generated captions to avoid requesting multiple variants and hitting HTTP 429.
fn pick_best_english_track(meta: &YtDlpMetadata) -> Option<(String, bool)> {
    const MANUAL_PRIORITY: &[&str] = &["en", "en-US", "en-GB", "en-AU", "en-CA", "en-orig"];
    const AUTO_PRIORITY: &[&str] = &["en-orig", "en", "en-US", "en-GB"];

    if let Some(manual) = &meta.subtitles {
        for &pref in MANUAL_PRIORITY {
            if manual.contains_key(pref) && is_safe_lang_code(pref) {
                return Some((pref.to_string(), false));
            }
        }
        let mut fallback_keys: Vec<&String> = manual
            .keys()
            .filter(|k| (k.starts_with("en-") || k.starts_with("en_")) && is_safe_lang_code(k))
            .collect();
        fallback_keys.sort();
        if let Some(first) = fallback_keys.first() {
            return Some(((*first).clone(), false));
        }
    }

    if let Some(auto) = &meta.automatic_captions {
        for &pref in AUTO_PRIORITY {
            if auto.contains_key(pref) && is_safe_lang_code(pref) {
                return Some((pref.to_string(), true));
            }
        }
        let mut fallback_keys: Vec<&String> = auto
            .keys()
            .filter(|k| k.starts_with("en-") && is_safe_lang_code(k))
            .collect();
        fallback_keys.sort();
        if let Some(first) = fallback_keys.first() {
            return Some(((*first).clone(), true));
        }
    }

    None
}

fn locate_downloaded_files(dir: &Path) -> MediaResult<(PathBuf, Option<PathBuf>)> {
    let mut media_file: Option<PathBuf> = None;
    let mut manual_sub: Option<PathBuf> = None;
    let mut orig_sub: Option<PathBuf> = None;
    let mut auto_sub: Option<PathBuf> = None;

    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("source.") {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();

        match ext.as_str() {
            "vtt" | "srt" => {
                // Prefer manual non-rolling English subtitles over auto-generated `<c>` rolling subs.
                let is_auto_rolling = {
                    use std::io::Read as _;
                    std::fs::File::open(&path)
                        .and_then(|f| {
                            let mut buf = String::new();
                            f.take(16_384).read_to_string(&mut buf)?;
                            Ok(buf.contains("<c>"))
                        })
                        .unwrap_or(false)
                };
                let is_en_variant = name.contains(".en.")
                    || name.contains(".en-US.")
                    || name.contains(".en-GB.")
                    || name.contains(".en-AU.")
                    || name.contains(".en-CA.");

                if !is_auto_rolling && is_en_variant && manual_sub.is_none() {
                    manual_sub = Some(path);
                } else if name.contains(".en-orig.") && orig_sub.is_none() {
                    orig_sub = Some(path);
                } else if auto_sub.is_none() {
                    auto_sub = Some(path);
                }
            }
            "mp4" | "mkv" | "webm" | "mov" | "m4a" | "mp3" | "wav" | "opus"
                if media_file.is_none() || ext == "mp4" =>
            {
                media_file = Some(path);
            }
            _ => {}
        }
    }

    let source_path =
        media_file.ok_or_else(|| MediaError::MissingOutput(dir.display().to_string()))?;
    Ok((source_path, manual_sub.or(orig_sub).or(auto_sub)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_url_allowlist_accepts_valid_and_rejects_unsafe() {
        assert!(validate_youtube_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_ok());
        assert!(validate_youtube_url("https://youtu.be/dQw4w9WgXcQ?t=10").is_ok());
        assert!(validate_youtube_url("https://m.youtube.com/watch?v=abc").is_ok());
        assert!(validate_youtube_url("https://www.youtube.com/shorts/abc123").is_ok());

        assert!(validate_youtube_url("").is_err());
        assert!(validate_youtube_url("--exec=whoami").is_err());
        assert!(validate_youtube_url("file:///etc/passwd").is_err());
        assert!(validate_youtube_url("http://127.0.0.1:8080/watch?v=1").is_err());
        assert!(validate_youtube_url("http://www.youtube.com/watch?v=1").is_err());
        assert!(validate_youtube_url("https://www.youtube.com:8443/watch?v=1").is_err());
        assert!(
            validate_youtube_url("https://www.youtube.com/redirect?q=https://evil.test").is_err()
        );
        assert!(validate_youtube_url("https://evil.example.com/youtube.com").is_err());
        assert!(validate_youtube_url("https://user:pass@youtube.com/watch?v=1").is_err());
    }

    #[test]
    fn pick_best_english_track_prefers_manual_and_validates_codes() {
        let mut manual = HashMap::new();
        manual.insert("en-GB".to_string(), serde_json::json!([]));
        manual.insert("en-US".to_string(), serde_json::json!([]));
        let mut auto = HashMap::new();
        auto.insert("en-orig".to_string(), serde_json::json!([]));
        auto.insert("en".to_string(), serde_json::json!([]));

        let meta = YtDlpMetadata {
            subtitles: Some(manual),
            automatic_captions: Some(auto.clone()),
            ..YtDlpMetadata::default()
        };
        assert_eq!(
            pick_best_english_track(&meta),
            Some(("en-US".to_string(), false))
        );

        let auto_only = YtDlpMetadata {
            subtitles: None,
            automatic_captions: Some(auto),
            ..YtDlpMetadata::default()
        };
        assert_eq!(
            pick_best_english_track(&auto_only),
            Some(("en-orig".to_string(), true))
        );

        let mut unsafe_keys = HashMap::new();
        unsafe_keys.insert("--exec=id".to_string(), serde_json::json!([]));
        unsafe_keys.insert("en;rm -rf /".to_string(), serde_json::json!([]));
        unsafe_keys.insert("en-IE".to_string(), serde_json::json!([]));
        let sanitized = YtDlpMetadata {
            subtitles: Some(unsafe_keys),
            automatic_captions: None,
            ..YtDlpMetadata::default()
        };
        assert_eq!(
            pick_best_english_track(&sanitized),
            Some(("en-IE".to_string(), false))
        );
    }

    #[test]
    fn youtube_quality_roundtrip_and_selectors() {
        for &q in YoutubeQuality::ALL {
            assert_eq!(YoutubeQuality::from_setting(q.as_setting()), q);
        }
        assert_eq!(
            YoutubeQuality::from_setting("unknown"),
            YoutubeQuality::P480
        );
        assert!(YoutubeQuality::AudioOnly.is_audio_only());
        assert!(!YoutubeQuality::AudioOnly.format_selector().contains("bv*"));
        assert!(
            YoutubeQuality::P360
                .format_selector()
                .contains("height<=360")
        );
        assert!(
            YoutubeQuality::P480
                .format_selector()
                .contains("height<=480")
        );
        assert!(
            YoutubeQuality::P720
                .format_selector()
                .contains("height<=720")
        );
        assert!(
            YoutubeQuality::P1080
                .format_selector()
                .contains("height<=1080")
        );
    }
}

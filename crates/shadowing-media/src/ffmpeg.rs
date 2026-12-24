use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use shadowing_core::MediaLayout;
use tokio::process::Command;

use crate::error::{MediaError, MediaResult};

/// Probed properties of an audio/video file.
#[derive(Debug, Clone, Default)]
pub struct MediaProbe {
    /// Media duration in milliseconds.
    pub duration_ms: u64,
    /// Whether a video stream is present.
    pub has_video: bool,
    /// Video width in pixels if present.
    pub width: Option<u32>,
    /// Video height in pixels if present.
    pub height: Option<u32>,
}

/// Availability status of external media CLI tools.
#[derive(Debug, Clone)]
pub struct ToolAvailability {
    /// `ffmpeg` binary works.
    pub ffmpeg: bool,
    /// `ffprobe` binary works.
    pub ffprobe: bool,
    /// `yt-dlp` binary works.
    pub yt_dlp: bool,
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    format: Option<FfprobeFormat>,
    streams: Option<Vec<FfprobeStream>>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

/// Check availability of `ffmpeg`, `ffprobe`, and `yt-dlp` in PATH.
pub async fn check_cli_tools() -> ToolAvailability {
    let probe_tool = |bin: &'static str, flag: &'static str| async move {
        tokio::time::timeout(
            Duration::from_secs(5),
            Command::new(bin).arg(flag).kill_on_drop(true).output(),
        )
        .await
        .is_ok_and(|res| res.is_ok_and(|o| o.status.success()))
    };
    let (ffmpeg, ffprobe, yt_dlp) = tokio::join!(
        probe_tool("ffmpeg", "-version"),
        probe_tool("ffprobe", "-version"),
        probe_tool("yt-dlp", "--version"),
    );
    ToolAvailability {
        ffmpeg,
        ffprobe,
        yt_dlp,
    }
}

/// Inspect a local media file using `ffprobe` with strict local protocol whitelisting.
pub async fn probe_media(source_path: &Path) -> MediaResult<MediaProbe> {
    let canonical = std::fs::canonicalize(source_path)?;
    if !canonical.is_file() {
        return Err(MediaError::CommandFailed {
            tool: "ffprobe",
            message: format!("input path is not a regular file: {}", canonical.display()),
        });
    }
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new("ffprobe")
            .kill_on_drop(true)
            .args([
                "-v",
                "quiet",
                "-protocol_whitelist",
                "file",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
                "-i",
            ])
            .arg(&canonical)
            .output(),
    )
    .await
    .map_err(|_| MediaError::CommandFailed {
        tool: "ffprobe",
        message: "probe timed out after 30s".to_string(),
    })??;

    if !output.status.success() {
        return Err(MediaError::CommandFailed {
            tool: "ffprobe",
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout)?;
    let duration_ms = parsed
        .format
        .and_then(|f| f.duration)
        .and_then(|d| d.parse::<f64>().ok())
        .map(|secs| (secs.max(0.0) * 1000.0).round() as u64)
        .unwrap_or(0);

    let video_stream = parsed
        .streams
        .unwrap_or_default()
        .into_iter()
        .find(|s| s.codec_type.as_deref() == Some("video") && s.width.unwrap_or(0) > 0);

    Ok(MediaProbe {
        duration_ms,
        has_video: video_stream.is_some(),
        width: video_stream.as_ref().and_then(|s| s.width),
        height: video_stream.as_ref().and_then(|s| s.height),
    })
}

/// Extract normalized `audio_48k.wav` and `audio_16k.wav` mono PCM tracks using `ffmpeg`.
pub async fn normalize_audio(source_path: &Path, layout: &MediaLayout) -> MediaResult<()> {
    let canonical = std::fs::canonicalize(source_path)?;
    if !canonical.is_file() {
        return Err(MediaError::CommandFailed {
            tool: "ffmpeg",
            message: format!("input path is not a regular file: {}", canonical.display()),
        });
    }
    extract_mono_wav(&canonical, &layout.audio_48k, 48_000).await?;
    extract_mono_wav(&canonical, &layout.audio_16k, 16_000).await?;
    Ok(())
}

async fn extract_mono_wav(
    canonical_source: &Path,
    dest: &Path,
    sample_rate: u32,
) -> MediaResult<()> {
    let rate_str = sample_rate.to_string();
    let abs_dest = if dest.is_absolute() {
        dest.to_path_buf()
    } else {
        std::env::current_dir()?.join(dest)
    };

    let output = tokio::time::timeout(
        Duration::from_secs(300),
        Command::new("ffmpeg")
            .kill_on_drop(true)
            .args([
                "-y",
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(canonical_source)
            .args(["-vn", "-ac", "1", "-ar", &rate_str, "-c:a", "pcm_s16le"])
            .arg(&abs_dest)
            .output(),
    )
    .await
    .map_err(|_| MediaError::CommandFailed {
        tool: "ffmpeg",
        message: "audio normalization timed out after 5 minutes".to_string(),
    })??;

    if !output.status.success() {
        return Err(MediaError::CommandFailed {
            tool: "ffmpeg",
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(())
}

/// Extract a compact 240px-wide JPEG thumbnail preview frame from a video file.
pub async fn extract_thumbnail(
    source_path: &Path,
    dest_jpg: &Path,
    duration_ms: u64,
) -> MediaResult<()> {
    let canonical = std::fs::canonicalize(source_path)?;
    if !canonical.is_file() {
        return Err(MediaError::CommandFailed {
            tool: "ffmpeg",
            message: format!("input path is not a regular file: {}", canonical.display()),
        });
    }
    let abs_dest = if dest_jpg.is_absolute() {
        dest_jpg.to_path_buf()
    } else {
        std::env::current_dir()?.join(dest_jpg)
    };

    let seek_s = if duration_ms < 1_000 {
        0.0
    } else {
        ((duration_ms as f64 / 1000.0) * 0.10).clamp(0.5, 5.0)
    };

    let ok_first = run_thumbnail_ffmpeg(&canonical, &abs_dest, seek_s).await?;
    if !ok_first && seek_s > 0.0 {
        let _ = run_thumbnail_ffmpeg(&canonical, &abs_dest, 0.0).await?;
    }
    Ok(())
}

async fn run_thumbnail_ffmpeg(
    canonical_source: &Path,
    abs_dest: &Path,
    seek_s: f64,
) -> MediaResult<bool> {
    let ss = format!("{seek_s:.2}");
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new("ffmpeg")
            .kill_on_drop(true)
            .args([
                "-y",
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-ss",
                &ss,
                "-i",
            ])
            .arg(canonical_source)
            .args(["-frames:v", "1", "-vf", "scale=240:-2", "-q:v", "4"])
            .arg(abs_dest)
            .output(),
    )
    .await
    .map_err(|_| MediaError::CommandFailed {
        tool: "ffmpeg",
        message: "thumbnail extraction timed out after 30s".to_string(),
    })??;
    Ok(output.status.success() && abs_dest.exists())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use shadowing_core::AppPaths;
    use shadowing_dsp::{MonoAudio, write_wav};
    use uuid::Uuid;

    #[tokio::test]
    async fn ffmpeg_normalizes_local_wav_to_48k_and_16k() {
        let tmp = std::env::temp_dir().join(format!("shadowing_media_test_{}", Uuid::new_v4()));
        let paths = AppPaths::from_root(tmp.clone()).unwrap();
        let media_id = Uuid::new_v4().hyphenated().to_string();
        let layout = paths.ensure_media_dir(&media_id).unwrap();

        let source_wav = layout.dir.join("input.wav");
        let audio = MonoAudio::new(vec![0.1_f32; 4_410], 44_100).unwrap();
        write_wav(&source_wav, &audio).unwrap();

        let probe = probe_media(&source_wav).await.unwrap();
        assert!(!probe.has_video);
        assert!(probe.duration_ms >= 90);

        normalize_audio(&source_wav, &layout).await.unwrap();
        assert!(layout.audio_48k.exists());
        assert!(layout.audio_16k.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}

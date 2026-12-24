use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use shadowing_core::{AppPaths, MediaItem, MediaStatus, NewSegment, SourceType, now_rfc3339};
use shadowing_media::{
    YoutubeQuality, download_youtube, extract_thumbnail, normalize_audio, probe_media,
};
use shadowing_stt::parse_subtitle_file;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct ImportedMedia {
    pub item: MediaItem,
    pub segments: Vec<NewSegment>,
    pub subtitle_rate_limited: bool,
}

const MAX_MEDIA_DURATION_MS: u64 = 7_200_000; // 2 hours

pub async fn import_youtube_job(
    paths: AppPaths,
    url: String,
    quality: YoutubeQuality,
    stage: Arc<AtomicU8>,
) -> Result<ImportedMedia, String> {
    let media_id = Uuid::new_v4().hyphenated().to_string();
    let layout = paths
        .ensure_media_dir(&media_id)
        .map_err(|e| e.to_string())?;

    stage.store(0, Ordering::Relaxed);
    let downloaded = match download_youtube(&url, &layout, quality).await {
        Ok(d) => d,
        Err(e) => {
            let _ = paths.remove_media_dir(&media_id);
            return Err(e.to_string());
        }
    };
    stage.store(1, Ordering::Relaxed);
    let probe = match probe_media(&downloaded.source_path).await {
        Ok(p) => p,
        Err(e) => {
            let _ = paths.remove_media_dir(&media_id);
            return Err(e.to_string());
        }
    };
    if probe.duration_ms > MAX_MEDIA_DURATION_MS {
        let _ = paths.remove_media_dir(&media_id);
        return Err("media exceeds maximum supported duration (2 hours)".to_string());
    }
    if let Err(e) = normalize_audio(&downloaded.source_path, &layout).await {
        let _ = paths.remove_media_dir(&media_id);
        return Err(e.to_string());
    }

    if probe.has_video {
        let _ = extract_thumbnail(
            &downloaded.source_path,
            &layout.thumbnail,
            probe.duration_ms,
        )
        .await;
    }

    stage.store(2, Ordering::Relaxed);
    let subtitle_rate_limited =
        downloaded.subtitle_path.is_none() && downloaded.subtitle_warning.is_some();
    let segments = match downloaded.subtitle_path {
        Some(sub_path) => tokio::task::spawn_blocking(move || parse_subtitle_file(&sub_path).ok())
            .await
            .ok()
            .flatten()
            .unwrap_or_default(),
        None => Vec::new(),
    };

    Ok(ImportedMedia {
        item: MediaItem {
            id: media_id,
            title: downloaded.title,
            source_type: SourceType::YouTube,
            source_url_or_path: downloaded.source_path.display().to_string(),
            language: downloaded.language,
            duration_ms: probe.duration_ms,
            has_video: probe.has_video,
            status: MediaStatus::Ready,
            created_at: now_rfc3339(),
        },
        segments,
        subtitle_rate_limited,
    })
}

pub async fn import_local_job(
    paths: AppPaths,
    file_path: PathBuf,
    stage: Arc<AtomicU8>,
) -> Result<ImportedMedia, String> {
    let media_id = Uuid::new_v4().hyphenated().to_string();
    let layout = paths
        .ensure_media_dir(&media_id)
        .map_err(|e| e.to_string())?;

    stage.store(0, Ordering::Relaxed);
    let probe = match probe_media(&file_path).await {
        Ok(p) => p,
        Err(e) => {
            let _ = paths.remove_media_dir(&media_id);
            return Err(e.to_string());
        }
    };
    if probe.duration_ms > MAX_MEDIA_DURATION_MS {
        let _ = paths.remove_media_dir(&media_id);
        return Err("media exceeds maximum supported duration (2 hours)".to_string());
    }
    if let Err(e) = normalize_audio(&file_path, &layout).await {
        let _ = paths.remove_media_dir(&media_id);
        return Err(e.to_string());
    }

    stage.store(1, Ordering::Relaxed);
    if probe.has_video {
        let _ = extract_thumbnail(&file_path, &layout.thumbnail, probe.duration_ms).await;
    }

    let title = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local Media")
        .to_string();

    Ok(ImportedMedia {
        item: MediaItem {
            id: media_id,
            title,
            source_type: SourceType::Local,
            source_url_or_path: file_path.display().to_string(),
            language: "en".to_string(),
            duration_ms: probe.duration_ms,
            has_video: probe.has_video,
            status: MediaStatus::Ready,
            created_at: now_rfc3339(),
        },
        segments: Vec::new(),
        subtitle_rate_limited: false,
    })
}

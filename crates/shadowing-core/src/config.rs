use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};

/// Manages safe, cross-platform local data directories for Shadowing.
#[derive(Debug, Clone)]
pub struct AppPaths {
    root: PathBuf,
}

impl AppPaths {
    /// Resolve the default OS application data directory and create required subdirectories.
    pub fn default_app_dirs() -> CoreResult<Self> {
        let proj_dirs =
            ProjectDirs::from("org", "shadowing", "Shadowing").ok_or(CoreError::NoDataDir)?;
        Self::from_root(proj_dirs.data_dir().to_path_buf())
    }

    /// Initialize directory layout rooted at a specific path (useful for tests and custom libraries).
    pub fn from_root(root: PathBuf) -> CoreResult<Self> {
        let paths = Self { root };
        paths.ensure_base_dirs()?;
        Ok(paths)
    }

    /// Ensure top-level application subdirectories exist with private permissions on Unix.
    pub fn ensure_base_dirs(&self) -> CoreResult<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(&self.root)?;
            if let Ok(meta) = fs::symlink_metadata(&self.root)
                && meta.file_type().is_dir()
            {
                let _ = fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700));
            }
        }
        #[cfg(not(unix))]
        {
            fs::create_dir_all(&self.root)?;
        }
        fs::create_dir_all(self.media_root())?;
        fs::create_dir_all(self.models_dir())?;
        fs::create_dir_all(self.dictionaries_dir())?;
        Ok(())
    }

    /// Root data directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// SQLite database path.
    pub fn database_path(&self) -> PathBuf {
        self.root.join("shadowing.db")
    }

    /// Root folder containing per-media directories.
    pub fn media_root(&self) -> PathBuf {
        self.root.join("media")
    }

    /// Folder containing Whisper GGML and local ONNX models.
    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    /// Folder containing offline SQLite FTS5 dictionary packs.
    pub fn dictionaries_dir(&self) -> PathBuf {
        self.root.join("dictionaries")
    }

    /// Validate that `media_id` is a canonical UUID string to prevent path traversal.
    pub fn validate_media_id(media_id: &str) -> CoreResult<Uuid> {
        let parsed = Uuid::parse_str(media_id)
            .map_err(|_| CoreError::InvalidId(format!("expected UUID, got '{media_id}'")))?;
        if parsed.hyphenated().to_string() != media_id {
            return Err(CoreError::InvalidId(format!(
                "non-canonical UUID format '{media_id}'"
            )));
        }
        Ok(parsed)
    }

    /// Directory for a single media item (`media/<uuid>/`).
    pub fn media_dir(&self, media_id: &str) -> CoreResult<PathBuf> {
        let uuid = Self::validate_media_id(media_id)?;
        Ok(self.media_root().join(uuid.hyphenated().to_string()))
    }

    /// Ensure all subdirectories for a media item exist (`takes/`, `clips/`).
    pub fn ensure_media_dir(&self, media_id: &str) -> CoreResult<MediaLayout> {
        let dir = self.media_dir(media_id)?;
        let takes_dir = dir.join("takes");
        let clips_dir = dir.join("clips");
        fs::create_dir_all(&takes_dir)?;
        fs::create_dir_all(&clips_dir)?;
        Ok(MediaLayout {
            audio_48k: dir.join("audio_48k.wav"),
            audio_16k: dir.join("audio_16k.wav"),
            thumbnail: dir.join("thumb.jpg"),
            takes_dir,
            clips_dir,
            dir,
        })
    }

    /// Path to the cached JPEG thumbnail preview for a media item.
    pub fn thumbnail_path(&self, media_id: &str) -> CoreResult<PathBuf> {
        Ok(self.media_dir(media_id)?.join("thumb.jpg"))
    }

    /// Safely remove a single media directory (`media/<uuid>/`) after checking canonical root
    /// containment and verifying the target is a real directory (not a symlink).
    pub fn remove_media_dir(&self, media_id: &str) -> CoreResult<()> {
        let uuid = Self::validate_media_id(media_id)?;
        let media_root = match fs::canonicalize(self.media_root()) {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let target = media_root.join(uuid.hyphenated().to_string());
        let meta = match fs::symlink_metadata(&target) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if !meta.file_type().is_dir() {
            return Err(CoreError::InvalidId(format!(
                "refusing to delete non-directory or symlink '{}'",
                target.display()
            )));
        }
        if target.parent() != Some(media_root.as_path()) {
            return Err(CoreError::InvalidId(format!(
                "target '{}' escapes media root",
                target.display()
            )));
        }
        fs::remove_dir_all(&target)?;
        Ok(())
    }

    /// Safely delete a recorded take WAV file only if it is a regular `.wav` file strictly
    /// inside `<media_root>/<canonical-uuid>/takes/`.
    pub fn remove_take_file(&self, take_path: &Path) -> CoreResult<()> {
        let meta = match fs::symlink_metadata(take_path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if !meta.file_type().is_file() {
            return Err(CoreError::InvalidId(format!(
                "refusing to delete non-regular take path '{}'",
                take_path.display()
            )));
        }
        let is_wav = take_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
        if !is_wav {
            return Err(CoreError::InvalidId(format!(
                "refusing to delete non-WAV take path '{}'",
                take_path.display()
            )));
        }
        let media_root = match fs::canonicalize(self.media_root()) {
            Ok(p) => p,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let parent = take_path.parent().ok_or_else(|| {
            CoreError::InvalidId(format!("take path '{}' has no parent", take_path.display()))
        })?;
        let canonical_parent = fs::canonicalize(parent)?;
        let rel = canonical_parent.strip_prefix(&media_root).map_err(|_| {
            CoreError::InvalidId(format!(
                "take path '{}' escapes media root",
                take_path.display()
            ))
        })?;
        let mut comps = rel.components();
        let Some(first) = comps.next().and_then(|c| c.as_os_str().to_str()) else {
            return Err(CoreError::InvalidId(
                "take path missing media UUID directory".to_string(),
            ));
        };
        let Some(second) = comps.next().and_then(|c| c.as_os_str().to_str()) else {
            return Err(CoreError::InvalidId(
                "take path missing 'takes' directory".to_string(),
            ));
        };
        if comps.next().is_some() || second != "takes" {
            return Err(CoreError::InvalidId(format!(
                "take path '{}' is outside <uuid>/takes/",
                take_path.display()
            )));
        }
        Self::validate_media_id(first)?;
        fs::remove_file(take_path)?;
        Ok(())
    }
}

/// Filesystem paths inside a single media item directory.
#[derive(Debug, Clone)]
pub struct MediaLayout {
    /// Root folder for this media item.
    pub dir: PathBuf,
    /// Normalized 48 kHz mono PCM WAV used for playback, DSP, and clip slicing.
    pub audio_48k: PathBuf,
    /// Normalized 16 kHz mono PCM WAV used for Whisper STT.
    pub audio_16k: PathBuf,
    /// Cached JPEG video thumbnail preview (`thumb.jpg`).
    pub thumbnail: PathBuf,
    /// Directory storing user take WAV recordings.
    pub takes_dir: PathBuf,
    /// Directory storing trimmed vocabulary audio clips.
    pub clips_dir: PathBuf,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn validate_media_id_rejects_traversal() {
        assert!(AppPaths::validate_media_id("../etc/passwd").is_err());
        assert!(AppPaths::validate_media_id("abc").is_err());

        let valid = Uuid::new_v4().hyphenated().to_string();
        assert!(AppPaths::validate_media_id(&valid).is_ok());
    }

    #[test]
    fn safe_deletion_enforces_root_and_wav_rules() {
        let tmp = std::env::temp_dir().join(format!("shadowing_cfg_test_{}", Uuid::new_v4()));
        let paths = AppPaths::from_root(tmp.clone()).expect("paths");
        let id = Uuid::new_v4().hyphenated().to_string();
        let layout = paths.ensure_media_dir(&id).expect("media dir");

        let valid_take = layout.takes_dir.join("take_1.wav");
        fs::write(&valid_take, b"RIFF").expect("write take");
        paths
            .remove_take_file(&valid_take)
            .expect("delete valid take");
        assert!(!valid_take.exists());

        let outside = tmp.join("outside.wav");
        fs::write(&outside, b"RIFF").expect("write outside");
        assert!(paths.remove_take_file(&outside).is_err());
        assert!(outside.exists());

        let bad_ext = layout.takes_dir.join("note.txt");
        fs::write(&bad_ext, b"hi").expect("write txt");
        assert!(paths.remove_take_file(&bad_ext).is_err());
        assert!(bad_ext.exists());

        #[cfg(unix)]
        {
            let target_dir = tmp.join("real_target");
            fs::create_dir_all(&target_dir).expect("target dir");
            let fake_id = Uuid::new_v4().hyphenated().to_string();
            let link_path = paths.media_root().join(&fake_id);
            std::os::unix::fs::symlink(&target_dir, &link_path).expect("symlink");
            assert!(paths.remove_media_dir(&fake_id).is_err());
            assert!(target_dir.exists());
        }

        paths.remove_media_dir(&id).expect("remove valid media dir");
        assert!(!layout.dir.exists());

        let _ = fs::remove_dir_all(&tmp);
    }
}

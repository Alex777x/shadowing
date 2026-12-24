use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use ring::digest::{Context, SHA256};
use tokio::io::AsyncWriteExt;

use crate::error::{SttError, SttResult};

/// Supported local Whisper GGML model presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WhisperModelKind {
    /// ~75 MB — fastest English-only model.
    TinyEn,
    /// ~142 MB — recommended fast & accurate English model.
    BaseEn,
    /// ~142 MB — multilingual base model.
    Base,
    /// ~466 MB — high-accuracy multilingual model.
    Small,
}

impl WhisperModelKind {
    /// All selectable model presets.
    pub const ALL: &'static [Self] = &[Self::TinyEn, Self::BaseEn, Self::Base, Self::Small];

    /// GGML filename inside `models/`.
    pub fn filename(self) -> &'static str {
        match self {
            Self::TinyEn => "ggml-tiny.en.bin",
            Self::BaseEn => "ggml-base.en.bin",
            Self::Base => "ggml-base.bin",
            Self::Small => "ggml-small.bin",
        }
    }

    /// Human-readable label with size hint.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::TinyEn => "Tiny English (~75 MB)",
            Self::BaseEn => "Base English (~142 MB) — Recommended",
            Self::Base => "Base Multilingual (~142 MB)",
            Self::Small => "Small Multilingual (~466 MB)",
        }
    }

    /// Official `whisper.cpp` GGML download URL.
    pub fn download_url(self) -> &'static str {
        match self {
            Self::TinyEn => {
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en.bin"
            }
            Self::BaseEn => {
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin"
            }
            Self::Base => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
            Self::Small => {
                "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin"
            }
        }
    }

    /// Exact byte size from upstream Git LFS pointer.
    pub fn expected_size_bytes(self) -> u64 {
        match self {
            Self::TinyEn => 77_704_715,
            Self::BaseEn => 147_964_211,
            Self::Base => 147_951_465,
            Self::Small => 487_601_967,
        }
    }

    /// Exact lowercase SHA-256 hex digest from upstream Git LFS pointer.
    pub fn expected_sha256(self) -> &'static str {
        match self {
            Self::TinyEn => "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
            Self::BaseEn => "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
            Self::Base => "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
            Self::Small => "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        }
    }

    /// Full path to this model inside `models_dir`.
    pub fn path_in(self, models_dir: &Path) -> PathBuf {
        models_dir.join(self.filename())
    }

    /// Check whether this model is installed and matches its expected byte size.
    pub fn is_installed(self, models_dir: &Path) -> bool {
        let path = self.path_in(models_dir);
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.expected_size_bytes())
    }
}

/// Find the best already-installed Whisper model inside `models_dir`.
pub fn find_preferred_installed_model(models_dir: &Path) -> Option<PathBuf> {
    let priority = [
        WhisperModelKind::Small,
        WhisperModelKind::BaseEn,
        WhisperModelKind::Base,
        WhisperModelKind::TinyEn,
    ];
    priority
        .into_iter()
        .find(|m| m.is_installed(models_dir))
        .map(|m| m.path_in(models_dir))
}

/// Stream-download a Whisper GGML model with timeouts, size cap, and SHA-256 verification.
pub async fn download_model(kind: WhisperModelKind, models_dir: &Path) -> SttResult<PathBuf> {
    tokio::fs::create_dir_all(models_dir).await?;
    let dest = kind.path_in(models_dir);
    let part = models_dir.join(format!("{}.part", kind.filename()));

    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()?;

    let response = client
        .get(kind.download_url())
        .send()
        .await?
        .error_for_status()?;

    let expected_size = kind.expected_size_bytes();
    if let Some(len) = response.content_length()
        && len != expected_size
    {
        return Err(SttError::IntegrityMismatch(format!(
            "unexpected Content-Length {len} bytes (expected {expected_size})"
        )));
    }

    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(&part).await?;
    let mut hasher = Context::new(&SHA256);
    let mut total_bytes = 0_u64;

    let dl_result = tokio::time::timeout(Duration::from_secs(600), async {
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if total_bytes > expected_size {
                return Err(SttError::IntegrityMismatch(format!(
                    "download exceeded expected size {expected_size} bytes"
                )));
            }
            hasher.update(&bytes);
            file.write_all(&bytes).await?;
        }
        Ok::<(), SttError>(())
    })
    .await;

    if dl_result.is_err() {
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
        return Err(SttError::IntegrityMismatch(
            "model download timed out after 10 minutes".to_string(),
        ));
    }
    if let Ok(Err(err)) = dl_result {
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
        return Err(err);
    }

    file.flush().await?;
    drop(file);

    if total_bytes != expected_size {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(SttError::IntegrityMismatch(format!(
            "downloaded {total_bytes} bytes (expected {expected_size})"
        )));
    }

    let actual_sha256 = to_lowercase_hex(hasher.finish().as_ref());
    let expected_sha256 = kind.expected_sha256();
    if actual_sha256 != expected_sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(SttError::IntegrityMismatch(format!(
            "SHA-256 mismatch: got {actual_sha256}, expected {expected_sha256}"
        )));
    }

    tokio::fs::rename(&part, &dest).await?;
    Ok(dest)
}

fn to_lowercase_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn all_models_have_valid_sha256_and_sizes() {
        for &kind in WhisperModelKind::ALL {
            assert_eq!(kind.expected_sha256().len(), 64);
            assert!(
                kind.expected_sha256()
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            );
            assert!(kind.expected_size_bytes() > 50_000_000);
        }
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        let mut ctx = Context::new(&SHA256);
        ctx.update(b"abc");
        let hex = to_lowercase_hex(ctx.finish().as_ref());
        assert_eq!(hex.len(), 64);
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

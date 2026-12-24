use thiserror::Error;

/// Errors returned by `shadowing-media`.
#[derive(Debug, Error)]
pub enum MediaError {
    /// Filesystem or process spawn I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Invalid or disallowed URL.
    #[error("invalid YouTube URL: {0}")]
    InvalidUrl(String),

    /// External tool (`yt-dlp` / `ffmpeg` / `ffprobe`) failed.
    #[error("{tool} failed: {message}")]
    CommandFailed { tool: &'static str, message: String },

    /// Failed to parse tool JSON output.
    #[error("failed to parse metadata: {0}")]
    Parse(#[from] serde_json::Error),

    /// Expected downloaded media file was not found.
    #[error("downloaded media file not found in {0}")]
    MissingOutput(String),
}

/// Convenience result alias for `shadowing-media`.
pub type MediaResult<T> = Result<T, MediaError>;

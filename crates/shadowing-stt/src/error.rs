use thiserror::Error;

/// Errors returned by `shadowing-stt`.
#[derive(Debug, Error)]
pub enum SttError {
    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Audio reading error.
    #[error("audio error: {0}")]
    Dsp(#[from] shadowing_dsp::DspError),

    /// Model download HTTP error.
    #[error("download error: {0}")]
    Http(#[from] reqwest::Error),

    /// Local Whisper engine error.
    #[error("Whisper error: {0}")]
    Whisper(String),

    /// Requested Whisper model file is not downloaded.
    #[error("Whisper model not found: {0}")]
    ModelMissing(String),

    /// Downloaded Whisper model failed size or SHA-256 integrity verification.
    #[error("model integrity check failed: {0}")]
    IntegrityMismatch(String),

    /// Malformed subtitle file.
    #[error("invalid subtitle format: {0}")]
    InvalidSubtitle(String),
}

/// Convenience result alias for `shadowing-stt`.
pub type SttResult<T> = Result<T, SttError>;

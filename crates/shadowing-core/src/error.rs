use thiserror::Error;

/// Errors returned by `shadowing-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    /// SQLite database error.
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization/deserialization error.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Invalid identifier (e.g. non-UUID media id used in path construction).
    #[error("invalid identifier: {0}")]
    InvalidId(String),

    /// Could not resolve application data directory from OS.
    #[error("could not resolve application data directory")]
    NoDataDir,

    /// Record not found.
    #[error("record not found: {0}")]
    NotFound(String),
}

/// Convenience result alias for `shadowing-core`.
pub type CoreResult<T> = Result<T, CoreError>;

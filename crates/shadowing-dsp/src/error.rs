use thiserror::Error;

/// Errors returned by `shadowing-dsp`.
#[derive(Debug, Error)]
pub enum DspError {
    /// WAV reading or writing error.
    #[error("WAV error: {0}")]
    Wav(#[from] hound::Error),

    /// Audio buffer has zero sample rate or incompatible parameters.
    #[error("invalid audio parameters: {0}")]
    InvalidAudio(String),

    /// Time-stretch rate out of supported range.
    #[error("playback rate {0} out of supported range [0.5, 1.5]")]
    InvalidRate(f32),
}

/// Convenience result alias for `shadowing-dsp`.
pub type DspResult<T> = Result<T, DspError>;

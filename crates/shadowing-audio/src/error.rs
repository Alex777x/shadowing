use thiserror::Error;

/// Errors returned by `shadowing-audio`.
#[derive(Debug, Error)]
pub enum AudioError {
    /// No audio output device is available.
    #[error("no audio output device found")]
    NoOutputDevice,

    /// No audio input (microphone) device is available.
    #[error("no microphone input device found")]
    NoInputDevice,

    /// Failed to query or configure an audio device.
    #[error("audio device error: {0}")]
    Device(String),

    /// Failed to build or start a `cpal` audio stream.
    #[error("audio stream error: {0}")]
    Stream(String),

    /// Audio DSP / WAV error.
    #[error("DSP error: {0}")]
    Dsp(#[from] shadowing_dsp::DspError),

    /// Attempted to stop recording when no recording is active.
    #[error("microphone is not currently recording")]
    NotRecording,

    /// Audio worker thread channel closed unexpectedly.
    #[error("audio worker thread stopped unexpectedly")]
    WorkerStopped,
}

/// Convenience result alias for `shadowing-audio`.
pub type AudioResult<T> = Result<T, AudioError>;

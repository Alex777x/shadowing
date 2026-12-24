//! Pure-Rust audio DSP: WAV I/O, waveforms, YIN F0 pitch, semitone DTW, WSOLA time-stretch.

pub mod compare;
pub mod error;
pub mod pitch;
pub mod prosody;
pub mod stretch;
pub mod wav;
pub mod waveform;

pub use compare::{ComparisonReport, compare_speech, trim_speech_audio};
pub use error::{DspError, DspResult};
pub use pitch::{PitchContour, extract_pitch_contour};
pub use prosody::{PitchDirection, StressLevel, WordProsody, analyze_phrase_prosody};
pub use stretch::wsola_stretch;
pub use wav::{MonoAudio, read_wav, write_wav};
pub use waveform::{
    WaveformBin, compute_energy_envelope, compute_waveform, detect_speech_bounds, normalize_peak,
};

//! Subtitle parsing (.srt/.vtt) and local Whisper transcription (`whisper-rs`).

pub mod align;
pub mod error;
pub mod models;
pub mod subtitles;
pub mod whisper;

pub use align::snap_segments_to_audio_pauses;
pub use error::{SttError, SttResult};
pub use models::{WhisperModelKind, download_model, find_preferred_installed_model};
pub use subtitles::{
    TimedWord, group_words_into_segments, parse_subtitle_file, parse_subtitles_str,
};
pub use whisper::transcribe_wav_16k;

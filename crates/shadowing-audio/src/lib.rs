//! Cross-platform audio playback (master clock) and microphone recording (`cpal`).

pub mod clock;
pub mod devices;
pub mod error;
pub mod player;
pub mod recorder;

pub use clock::AudioClock;
pub use devices::{AudioDevicesInfo, query_audio_devices};
pub use error::{AudioError, AudioResult};
pub use player::AudioPlayer;
pub use recorder::MicRecorder;

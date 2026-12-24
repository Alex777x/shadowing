//! Media import (`yt-dlp`), audio normalization (`ffmpeg`), and video frame decoding.

pub mod error;
pub mod ffmpeg;
pub mod video;
pub mod youtube;

pub use error::{MediaError, MediaResult};
pub use ffmpeg::{
    MediaProbe, ToolAvailability, check_cli_tools, extract_thumbnail, normalize_audio, probe_media,
};
pub use video::{RgbaFrame, VideoDecoder, WindowedVideoDecoder};
pub use youtube::{DownloadedMedia, YoutubeQuality, download_youtube, validate_youtube_url};

use serde::{Deserialize, Serialize};

/// Origin of a media item in the user's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceType {
    /// Imported via YouTube link (`yt-dlp`).
    YouTube,
    /// Imported from a local audio or video file.
    Local,
}

impl SourceType {
    /// Database representation.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::YouTube => "youtube",
            Self::Local => "local",
        }
    }

    /// Parse from database representation.
    pub fn from_db(value: &str) -> Self {
        match value {
            "youtube" => Self::YouTube,
            _ => Self::Local,
        }
    }
}

/// Processing lifecycle status of a media item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaStatus {
    /// Currently downloading or normalizing media.
    Importing,
    /// Ready for practice.
    Ready,
    /// Currently generating subtitles with Whisper.
    Transcribing,
    /// Import or processing failed.
    Failed,
}

impl MediaStatus {
    /// Database representation.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Importing => "importing",
            Self::Ready => "ready",
            Self::Transcribing => "transcribing",
            Self::Failed => "failed",
        }
    }

    /// Parse from database representation.
    pub fn from_db(value: &str) -> Self {
        match value {
            "importing" => Self::Importing,
            "transcribing" => Self::Transcribing,
            "failed" => Self::Failed,
            _ => Self::Ready,
        }
    }
}

/// A video or audio item stored in the local library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItem {
    /// Canonical UUID string.
    pub id: String,
    /// Human-readable title.
    pub title: String,
    /// Media origin.
    pub source_type: SourceType,
    /// Original URL or source file path.
    pub source_url_or_path: String,
    /// Target study language code (e.g., `"en"`).
    pub language: String,
    /// Duration in milliseconds.
    pub duration_ms: u64,
    /// Whether the source contains a video stream.
    pub has_video: bool,
    /// Processing status.
    pub status: MediaStatus,
    /// RFC3339 creation timestamp.
    pub created_at: String,
}

/// A natural phrase/sentence segment within a media item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// Database row ID (`0` before insertion).
    pub id: i64,
    /// Parent media UUID.
    pub media_id: String,
    /// Zero-based sequence index in the media item.
    pub seq_index: usize,
    /// Segment start timestamp in milliseconds.
    pub start_ms: u64,
    /// Segment end timestamp in milliseconds.
    pub end_ms: u64,
    /// Transcript text for this phrase.
    pub text: String,
    /// Optional speaker label (`"A"`, `"B"`, ...).
    pub speaker_id: Option<String>,
}

/// A single word token with exact timing inside a segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordToken {
    /// Database row ID (`0` before insertion).
    pub id: i64,
    /// Parent segment ID (`0` before insertion).
    pub segment_id: i64,
    /// Zero-based token index inside the segment.
    pub token_index: usize,
    /// Surface word text.
    pub word: String,
    /// Lowercased/punctuation-trimmed word for lookup and diffing.
    pub normalized_word: String,
    /// Word start timestamp in media milliseconds.
    pub start_ms: u64,
    /// Word end timestamp in media milliseconds.
    pub end_ms: u64,
    /// Optional confidence score (`0.0..=1.0`).
    pub confidence: f32,
}

/// A recorded user shadowing/repeat attempt for a segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Take {
    /// Database row ID.
    pub id: i64,
    /// Target segment ID.
    pub segment_id: i64,
    /// Relative or full path to the recorded WAV file.
    pub audio_path: String,
    /// Duration of the user's take in milliseconds.
    pub duration_ms: u64,
    /// Intonation match score (`0.0..=100.0`).
    pub intonation_score: f32,
    /// Rhythm match score (`0.0..=100.0`).
    pub rhythm_score: f32,
    /// Speaking pace ratio relative to native (`1.0` = same duration).
    pub pace_ratio: f32,
    /// Optional Whisper transcript of the user's recording.
    pub whisper_transcript: Option<String>,
    /// RFC3339 creation timestamp.
    pub created_at: String,
}

/// Input payload for inserting a segment and its word tokens atomically.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSegment {
    /// Start time in milliseconds.
    pub start_ms: u64,
    /// End time in milliseconds.
    pub end_ms: u64,
    /// Phrase text.
    pub text: String,
    /// Optional speaker ID.
    pub speaker_id: Option<String>,
    /// Word tokens belonging to this segment.
    pub tokens: Vec<NewWordToken>,
}

/// Input payload for a word token inside [`NewSegment`].
#[derive(Debug, Clone, PartialEq)]
pub struct NewWordToken {
    /// Surface word text.
    pub word: String,
    /// Normalized lowercase word.
    pub normalized_word: String,
    /// Start time in media milliseconds.
    pub start_ms: u64,
    /// End time in media milliseconds.
    pub end_ms: u64,
    /// Confidence score (`0.0..=1.0`).
    pub confidence: f32,
}

/// Input payload for inserting a recorded user take into SQLite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NewTake<'a> {
    /// Target segment ID.
    pub segment_id: i64,
    /// Path to recorded WAV file.
    pub audio_path: &'a str,
    /// Duration of the user's take in milliseconds.
    pub duration_ms: u64,
    /// Intonation match score (`0.0..=100.0`).
    pub intonation_score: f32,
    /// Rhythm match score (`0.0..=100.0`).
    pub rhythm_score: f32,
    /// Speaking pace ratio relative to native.
    pub pace_ratio: f32,
    /// Optional Whisper transcript of the user's recording.
    pub whisper_transcript: Option<&'a str>,
    /// RFC3339 creation timestamp.
    pub created_at: &'a str,
}

/// Normalize a surface token for lookup/comparison.
pub fn normalize_word(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase()
}

/// Current UTC timestamp formatted as RFC3339.
pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

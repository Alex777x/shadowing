//! Core domain models, SQLite storage, configuration paths, and UI localization.

pub mod config;
pub mod db;
pub mod error;
pub mod i18n;
pub mod models;

pub use config::{AppPaths, MediaLayout};
pub use db::Database;
pub use error::{CoreError, CoreResult};
pub use i18n::{UiLanguage, UiStrings};
pub use models::{
    MediaItem, MediaStatus, NewSegment, NewTake, NewWordToken, Segment, SourceType, Take,
    WordToken, normalize_word, now_rfc3339,
};

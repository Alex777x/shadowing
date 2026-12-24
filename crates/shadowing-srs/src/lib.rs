//! Spaced repetition (FSRS) and Anki export layer (Phase 3).

pub use fsrs::FSRS;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Construct a default FSRS scheduler instance.
pub fn default_scheduler() -> FSRS {
    FSRS::default()
}

/// Errors returned by spaced-repetition and Anki export operations.
#[derive(Debug, Error)]
pub enum SrsError {
    /// Scheduling error.
    #[error("SRS operation failed: {0}")]
    Failed(String),
}

/// Review rating aligned with FSRS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewRating {
    Again,
    Hard,
    Good,
    Easy,
}

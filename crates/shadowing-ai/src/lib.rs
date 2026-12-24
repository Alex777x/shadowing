//! Optional AI coaching and contextual translation layer (Phase 2).
//!
//! By default [`DisabledProvider`] is active so the application works 100% offline
//! and free of charge without any API key.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by optional AI providers.
#[derive(Debug, Error)]
pub enum AiError {
    /// No AI provider is configured.
    #[error("AI provider is disabled")]
    Disabled,
}

/// Optional contextual explanation payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextualExplanation {
    pub translation: String,
    pub ipa: Option<String>,
    pub grammar_note: Option<String>,
}

/// Abstraction over optional AI providers (`Disabled` | `Ollama` | `Gemini` | `OpenAI`).
pub trait AiProvider: Send + Sync {
    /// Whether this provider is actively configured and enabled.
    fn is_enabled(&self) -> bool;
}

/// Default zero-cost no-AI provider.
#[derive(Debug, Default, Clone, Copy)]
pub struct DisabledProvider;

impl AiProvider for DisabledProvider {
    fn is_enabled(&self) -> bool {
        false
    }
}

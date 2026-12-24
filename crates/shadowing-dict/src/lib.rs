//! Dictionary lookups, translation, and English IPA enrichment.

pub mod translate;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use translate::{
    TARGET_LANGUAGES, TranslationResult, normalize_lang_code, translate_text, translation_cache_key,
};

/// Errors returned by dictionary and translation operations.
#[derive(Debug, Error)]
pub enum DictError {
    /// Dictionary pack is not installed yet.
    #[error("offline dictionary pack not installed")]
    NotInstalled,
    /// Query was empty after trimming whitespace and outer punctuation.
    #[error("empty translation query")]
    EmptyQuery,
    /// Query exceeded maximum length.
    #[error("translation query is too long")]
    QueryTooLong,
    /// Network or HTTP failure while calling a translation/dictionary service.
    #[error("network error: {0}")]
    Network(String),
    /// Malformed or unexpected API response.
    #[error("parse error: {0}")]
    Parse(String),
}

/// Offline dictionary entry returned from local SQLite FTS5 packs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictEntry {
    pub headword: String,
    pub ipa: Option<String>,
    pub translations: Vec<String>,
}

/// Lookup interface for local offline dictionaries.
pub trait DictionaryProvider: Send + Sync {
    /// Look up a word or lemmatized form locally.
    fn lookup(&self, term: &str) -> Result<Option<DictEntry>, DictError>;
}

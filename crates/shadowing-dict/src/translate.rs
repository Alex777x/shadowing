use std::sync::LazyLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::DictError;

const MAX_RESPONSE_BYTES: usize = 262_144;
static HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(10))
        .user_agent("ShadowingApp/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

async fn read_response_text_limited(mut resp: reqwest::Response) -> Result<String, DictError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| DictError::Network(e.to_string()))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(DictError::Parse("response exceeded size limit".to_string()));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|e| DictError::Parse(e.to_string()))
}

/// Supported target translation languages `(code, short_label)`.
pub const TARGET_LANGUAGES: &[(&str, &str)] = &[
    ("ru", "RU"),
    ("pl", "PL"),
    ("uk", "UK"),
    ("de", "DE"),
    ("es", "ES"),
    ("fr", "FR"),
];

const MAX_QUERY_CHARS: usize = 500;
const DICT_TIMEOUT: Duration = Duration::from_millis(3_500);

/// Result of translating a word, idiom, or full phrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationResult {
    pub query: String,
    pub source_lang: String,
    pub target_lang: String,
    pub translation: String,
    pub ipa: Option<String>,
    pub part_of_speech: Option<String>,
    pub alternatives: Vec<String>,
    pub definition: Option<String>,
    pub provider: String,
}

/// Normalize BCP-47 language codes (e.g. `"en-US"` -> `"en"`).
pub fn normalize_lang_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "en".to_string();
    }
    let primary = trimmed
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
        .to_ascii_lowercase();
    if primary.len() >= 2 && primary.len() <= 8 && primary.chars().all(|c| c.is_ascii_alphabetic())
    {
        primary
    } else {
        "en".to_string()
    }
}

/// Clean a word or phrase query before translation/caching.
pub fn clean_query(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.contains(' ') {
        collapsed.trim().to_string()
    } else {
        collapsed
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
            .to_string()
    }
}

/// Stable SQLite cache key for a translation lookup.
pub fn translation_cache_key(query: &str, source_lang: &str, target_lang: &str) -> String {
    let src = normalize_lang_code(source_lang);
    let dst = normalize_lang_code(target_lang);
    let norm_query = clean_query(query).to_lowercase();
    format!("dict:v1:{src}:{dst}:{norm_query}")
}

/// Translate a word, idiom, or phrase with optional English IPA/definition enrichment.
///
/// Uses Google Translate `gtx` as primary, falling back to MyMemory if unavailable.
/// For single English words, runs a concurrent best-effort Free Dictionary lookup for IPA.
pub async fn translate_text(
    query: &str,
    source_lang: &str,
    target_lang: &str,
) -> Result<TranslationResult, DictError> {
    let cleaned = clean_query(query);
    if cleaned.is_empty() {
        return Err(DictError::EmptyQuery);
    }
    if cleaned.chars().count() > MAX_QUERY_CHARS {
        return Err(DictError::QueryTooLong);
    }

    let src = normalize_lang_code(source_lang);
    let dst = normalize_lang_code(target_lang);
    let is_single_english_word = src == "en" && !cleaned.contains(char::is_whitespace);

    let client = &*HTTP_CLIENT;

    let (trans_res, dict_info) = if is_single_english_word {
        tokio::join!(
            translate_with_fallback(client, &cleaned, &src, &dst),
            lookup_english_ipa(client, &cleaned)
        )
    } else {
        (
            translate_with_fallback(client, &cleaned, &src, &dst).await,
            None,
        )
    };

    let mut result = trans_res?;
    if let Some((ipa, dict_pos, def)) = dict_info {
        result.ipa = ipa;
        if result.part_of_speech.is_none() {
            result.part_of_speech = dict_pos;
        }
        result.definition = def;
    }

    Ok(result)
}

async fn translate_with_fallback(
    client: &reqwest::Client,
    cleaned: &str,
    src: &str,
    dst: &str,
) -> Result<TranslationResult, DictError> {
    match fetch_google_gtx(client, cleaned, src, dst).await {
        Ok(res) if !res.translation.trim().is_empty() => Ok(res),
        Ok(_) | Err(_) => fetch_mymemory(client, cleaned, src, dst).await,
    }
}

async fn fetch_google_gtx(
    client: &reqwest::Client,
    cleaned: &str,
    src: &str,
    dst: &str,
) -> Result<TranslationResult, DictError> {
    let url = Url::parse_with_params(
        "https://translate.googleapis.com/translate_a/single",
        &[
            ("client", "gtx"),
            ("sl", src),
            ("tl", dst),
            ("dt", "t"),
            ("dt", "bd"),
            ("q", cleaned),
        ],
    )
    .map_err(|e| DictError::Parse(e.to_string()))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| DictError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(DictError::Network(format!("HTTP {}", resp.status())));
    }

    let body = read_response_text_limited(resp).await?;
    let json: Value = serde_json::from_str(&body).map_err(|e| DictError::Parse(e.to_string()))?;
    let (translation, pos, alternatives) = parse_google_gtx_response(&json)?;

    Ok(TranslationResult {
        query: cleaned.to_string(),
        source_lang: src.to_string(),
        target_lang: dst.to_string(),
        translation,
        ipa: None,
        part_of_speech: pos,
        alternatives,
        definition: None,
        provider: "google_gtx".to_string(),
    })
}

fn parse_google_gtx_response(
    json: &Value,
) -> Result<(String, Option<String>, Vec<String>), DictError> {
    let root = json
        .as_array()
        .ok_or_else(|| DictError::Parse("expected top-level array".to_string()))?;

    let mut primary = String::new();
    if let Some(sentences) = root.first().and_then(Value::as_array) {
        for chunk in sentences {
            if let Some(piece) = chunk
                .as_array()
                .and_then(|c| c.first())
                .and_then(Value::as_str)
            {
                primary.push_str(piece);
            }
        }
    }
    let primary = primary.trim().to_string();
    if primary.is_empty() {
        return Err(DictError::Parse("empty translation text".to_string()));
    }

    let mut pos: Option<String> = None;
    let mut alternatives: Vec<String> = Vec::new();
    let primary_lower = primary.to_lowercase();

    if let Some(dict_blocks) = root.get(1).and_then(Value::as_array) {
        for block in dict_blocks {
            let Some(arr) = block.as_array() else {
                continue;
            };
            if pos.is_none()
                && let Some(p) = arr.first().and_then(Value::as_str)
                && !p.trim().is_empty()
            {
                pos = Some(p.trim().to_string());
            }
            if let Some(terms) = arr.get(1).and_then(Value::as_array) {
                for term_val in terms {
                    if let Some(term) = term_val.as_str() {
                        let t = term.trim();
                        if !t.is_empty()
                            && t.to_lowercase() != primary_lower
                            && !alternatives
                                .iter()
                                .any(|existing| existing.eq_ignore_ascii_case(t))
                        {
                            alternatives.push(t.to_string());
                            if alternatives.len() >= 5 {
                                break;
                            }
                        }
                    }
                }
            }
            if alternatives.len() >= 5 {
                break;
            }
        }
    }

    Ok((primary, pos, alternatives))
}

async fn fetch_mymemory(
    client: &reqwest::Client,
    cleaned: &str,
    src: &str,
    dst: &str,
) -> Result<TranslationResult, DictError> {
    let langpair = format!("{src}|{dst}");
    let url = Url::parse_with_params(
        "https://api.mymemory.translated.net/get",
        &[("q", cleaned), ("langpair", &langpair)],
    )
    .map_err(|e| DictError::Parse(e.to_string()))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| DictError::Network(e.to_string()))?;
    if !resp.status().is_success() {
        return Err(DictError::Network(format!("HTTP {}", resp.status())));
    }

    let body = read_response_text_limited(resp).await?;
    let json: Value = serde_json::from_str(&body).map_err(|e| DictError::Parse(e.to_string()))?;
    let translation = json
        .get("responseData")
        .and_then(|rd| rd.get("translatedText"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| DictError::Parse("missing translatedText".to_string()))?
        .to_string();

    Ok(TranslationResult {
        query: cleaned.to_string(),
        source_lang: src.to_string(),
        target_lang: dst.to_string(),
        translation,
        ipa: None,
        part_of_speech: None,
        alternatives: Vec::new(),
        definition: None,
        provider: "mymemory".to_string(),
    })
}

/// Generate simple English lemma candidates to improve Free Dictionary IPA hits.
pub fn english_lemma_candidates(word: &str) -> Vec<String> {
    let lower = word
        .trim_matches(|c: char| !c.is_ascii_alphabetic() && c != '\'')
        .to_ascii_lowercase();
    if lower.is_empty() {
        return Vec::new();
    }

    let mut out = vec![lower.clone()];
    let mut push_unique = |cand: String| {
        if cand.len() >= 2 && !out.contains(&cand) {
            out.push(cand);
        }
    };

    if let Some(stem) = lower.strip_suffix("ies") {
        push_unique(format!("{stem}y"));
    }
    if let Some(stem) = lower.strip_suffix("es") {
        push_unique(stem.to_string());
    }
    if let Some(stem) = lower.strip_suffix('s')
        && !lower.ends_with("ss")
    {
        push_unique(stem.to_string());
    }
    if let Some(stem) = lower.strip_suffix("ied") {
        push_unique(format!("{stem}y"));
    }
    if let Some(stem) = lower.strip_suffix("ed") {
        push_unique(stem.to_string());
        push_unique(format!("{stem}e"));
    }
    if let Some(stem) = lower.strip_suffix("ing") {
        push_unique(stem.to_string());
        push_unique(format!("{stem}e"));
    }
    out
}

async fn lookup_english_ipa(
    client: &reqwest::Client,
    word: &str,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
    for candidate in english_lemma_candidates(word) {
        if candidate.len() > 64
            || !candidate
                .chars()
                .all(|c| c.is_ascii_alphabetic() || c == '-')
        {
            continue;
        }
        let url_str = format!("https://api.dictionaryapi.dev/api/v2/entries/en/{candidate}");
        let Ok(resp) = client.get(url_str).timeout(DICT_TIMEOUT).send().await else {
            return None;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(body) = read_response_text_limited(resp).await else {
            return None;
        };
        let Ok(json) = serde_json::from_str::<Value>(&body) else {
            continue;
        };
        if let Some(parsed) = parse_free_dict_response(&json) {
            return Some(parsed);
        }
    }
    None
}

fn parse_free_dict_response(
    json: &Value,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let entry = json.as_array()?.first()?.as_object()?;

    let mut ipa = entry
        .get("phonetic")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if ipa.is_none()
        && let Some(phonetics) = entry.get("phonetics").and_then(Value::as_array)
    {
        for p in phonetics {
            if let Some(text) = p.get("text").and_then(Value::as_str) {
                let t = text.trim();
                if !t.is_empty() {
                    ipa = Some(t.to_string());
                    break;
                }
            }
        }
    }

    let mut pos = None;
    let mut def = None;
    if let Some(meaning) = entry
        .get("meanings")
        .and_then(Value::as_array)
        .and_then(|m| m.first())
    {
        pos = meaning
            .get("partOfSpeech")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        def = meaning
            .get("definitions")
            .and_then(Value::as_array)
            .and_then(|d| d.first())
            .and_then(|item| item.get("definition"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }

    (ipa.is_some() || pos.is_some() || def.is_some()).then_some((ipa, pos, def))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn normalizes_lang_codes_and_cache_keys() {
        assert_eq!(normalize_lang_code("en-US"), "en");
        assert_eq!(normalize_lang_code("PL_pl"), "pl");
        assert_eq!(normalize_lang_code(""), "en");
        assert_eq!(
            translation_cache_key("  Pick  it   up! ", "en-US", "ru"),
            "dict:v1:en:ru:pick it up!"
        );
        assert_eq!(
            translation_cache_key("reward?", "en", "ru"),
            "dict:v1:en:ru:reward"
        );
    }

    #[test]
    fn parses_google_gtx_idiom_and_alternatives() {
        let idiom: Value =
            serde_json::from_str(r#"[[["возьми это","pick it up",null,null,3]],null,"en"]"#)
                .unwrap();
        let (tr, pos, alts) = parse_google_gtx_response(&idiom).expect("valid idiom response");
        assert_eq!(tr, "возьми это");
        assert!(pos.is_none());
        assert!(alts.is_empty());

        let word: Value = serde_json::from_str(
            r#"[
                [["награда","reward",null,null,1]],
                [["noun",["награда","вознаграждение","премия","поощрение"]]]
            ]"#,
        )
        .unwrap();
        let (tr2, pos2, alts2) = parse_google_gtx_response(&word).expect("valid word response");
        assert_eq!(tr2, "награда");
        assert_eq!(pos2.as_deref(), Some("noun"));
        assert_eq!(alts2, vec!["вознаграждение", "премия", "поощрение"]);
    }

    #[test]
    fn parses_free_dict_ipa_and_definition() {
        let sample: Value = serde_json::from_str(
            r#"[{
                "word": "underlie",
                "phonetic": "/ˌʌn.dəˈlaɪ/",
                "meanings": [{
                    "partOfSpeech": "verb",
                    "definitions": [{"definition": "Be the cause or basis of something."}]
                }]
            }]"#,
        )
        .unwrap();
        let (ipa, pos, def) = parse_free_dict_response(&sample).expect("dict entry expected");
        assert_eq!(ipa.as_deref(), Some("/ˌʌn.dəˈlaɪ/"));
        assert_eq!(pos.as_deref(), Some("verb"));
        assert_eq!(def.as_deref(), Some("Be the cause or basis of something."));
    }

    #[test]
    fn generates_english_lemma_candidates() {
        let studies = english_lemma_candidates("studies");
        assert!(studies.contains(&"studies".to_string()));
        assert!(studies.contains(&"study".to_string()));

        let running = english_lemma_candidates("picking");
        assert!(running.contains(&"pick".to_string()));

        let loved = english_lemma_candidates("loved");
        assert!(loved.contains(&"love".to_string()));
    }
}

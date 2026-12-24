use std::path::Path;

use shadowing_core::{NewSegment, NewWordToken, normalize_word};

use crate::error::{SttError, SttResult};

/// A single word with millisecond timestamps produced by Whisper or word-timed VTT.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedWord {
    /// Surface word text.
    pub word: String,
    /// Start time in milliseconds.
    pub start_ms: u64,
    /// End time in milliseconds.
    pub end_ms: u64,
    /// Confidence (`0.0..=1.0`).
    pub confidence: f32,
}

const MAX_SUBTITLE_BYTES: u64 = 10 * 1024 * 1024;

/// Load and parse an `.srt` or `.vtt` subtitle file into phrase segments with word tokens.
pub fn parse_subtitle_file(path: &Path) -> SttResult<Vec<NewSegment>> {
    use std::io::Read as _;

    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(SttError::InvalidSubtitle(format!(
            "subtitle path is not a regular file: {}",
            path.display()
        )));
    }
    let mut content = String::new();
    let file = std::fs::File::open(path)?;
    file.take(MAX_SUBTITLE_BYTES + 1)
        .read_to_string(&mut content)?;
    if content.len() as u64 > MAX_SUBTITLE_BYTES {
        return Err(SttError::InvalidSubtitle(
            "subtitle file exceeds 10 MiB limit".to_string(),
        ));
    }
    let is_vtt = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("vtt"));
    parse_subtitles_str(&content, is_vtt)
}

/// Parse raw `.srt` or `.vtt` text into natural study phrases.
pub fn parse_subtitles_str(content: &str, is_vtt: bool) -> SttResult<Vec<NewSegment>> {
    let cleaned = content.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let blocks = cleaned.split("\n\n");

    let mut raw_cues: Vec<(u64, u64, String)> = Vec::new();
    let mut timed_words: Vec<TimedWord> = Vec::new();
    let mut saw_inline_word_tags = false;

    for block in blocks {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        if is_vtt
            && (lines[0].starts_with("WEBVTT")
                || lines[0].starts_with("NOTE")
                || lines[0].starts_with("STYLE")
                || lines[0].starts_with("REGION"))
        {
            continue;
        }

        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };

        let Some((start_ms, end_ms)) = parse_time_range(lines[arrow_idx]) else {
            continue;
        };
        if end_ms <= start_ms {
            continue;
        }

        let body_lines = &lines[arrow_idx + 1..];
        if body_lines.is_empty() {
            continue;
        }

        let tagged_lines: Vec<&str> = body_lines
            .iter()
            .copied()
            .filter(|line| line.contains("<c>") || contains_vtt_timestamp_tag(line))
            .collect();

        if !tagged_lines.is_empty() {
            saw_inline_word_tags = true;
            // YouTube rolling VTT puts the previous plain-text line above the new `<c>` line.
            // Extract ONLY from tagged lines so rolled-up text is never duplicated.
            let mut cue_words = Vec::new();
            for line in tagged_lines {
                cue_words.extend(extract_vtt_word_tags(line, start_ms, end_ms));
            }
            let cue_words = strip_non_speech_words(cue_words);
            append_without_overlap(&mut timed_words, cue_words);
        } else if saw_inline_word_tags {
            // Skip tiny 10-60ms freeze cues typical of YouTube rolling auto-captions.
            if end_ms.saturating_sub(start_ms) <= 60 {
                continue;
            }
            // For longer untagged cues inside a word-timed file, drop lines that merely
            // repeat the trailing suffix of already-emitted words.
            let mut new_lines = Vec::new();
            for line in body_lines {
                let text = clean_cue_text(line);
                if text.is_empty() || is_suffix_of_timed_words(&timed_words, &text) {
                    continue;
                }
                new_lines.push(text);
            }
            if !new_lines.is_empty() {
                let joined = new_lines.join(" ");
                let words: Vec<&str> = joined.split_whitespace().collect();
                if !words.is_empty() {
                    let dur = end_ms.saturating_sub(start_ms).max(1);
                    let total_chars: usize = words.iter().map(|w| w.chars().count().max(1)).sum();
                    let mut cursor = start_ms;
                    let mut cue_words = Vec::with_capacity(words.len());
                    for (idx, w) in words.iter().enumerate() {
                        let weight = w.chars().count().max(1);
                        let wd = if idx + 1 == words.len() {
                            end_ms.saturating_sub(cursor)
                        } else {
                            (dur * weight as u64) / (total_chars as u64).max(1)
                        };
                        let w_end = (cursor + wd.max(40)).min(end_ms.max(cursor + 40));
                        cue_words.push(TimedWord {
                            word: (*w).to_string(),
                            start_ms: cursor,
                            end_ms: w_end,
                            confidence: 0.90,
                        });
                        cursor = w_end;
                    }
                    let cue_words = strip_non_speech_words(cue_words);
                    append_without_overlap(&mut timed_words, cue_words);
                }
            }
        } else {
            let cleaned_lines: Vec<String> = body_lines
                .iter()
                .map(|l| clean_cue_text(l))
                .filter(|t| !t.is_empty())
                .collect();
            if !cleaned_lines.is_empty() {
                // Deduplicate plain 2-line rolling captions against the previous cue.
                let text = if let Some(prev) = raw_cues.last()
                    && cleaned_lines.len() >= 2
                    && prev.2.ends_with(&cleaned_lines[0])
                {
                    cleaned_lines[1..].join(" ")
                } else {
                    cleaned_lines.join(" ")
                };
                if !text.is_empty() {
                    raw_cues.push((start_ms, end_ms, text));
                }
            }
        }
    }

    if saw_inline_word_tags && !timed_words.is_empty() {
        let deduped = deduplicate_timed_words(timed_words);
        return Ok(group_words_into_segments(deduped));
    }

    let deduped_cues = deduplicate_rolling_cues(raw_cues);
    if deduped_cues.is_empty() && !cleaned.trim().is_empty() && !cleaned.contains("-->") {
        return Err(SttError::InvalidSubtitle(
            "no valid subtitle cues found".to_string(),
        ));
    }

    Ok(merge_fragmented_cues(deduped_cues))
}

/// Group a stream of word-level timestamps into natural shadowing phrases.
///
/// For punctuated streams (Whisper and punctuated subtitles), keeps complete
/// sentences intact across all internal commas and pauses — splitting only at
/// sentence-ending punctuation (`.`, `?`, `!`), unmistakable long pauses (> 1.8 s),
/// or an extreme runaway safety ceiling (60 words / 25 s).
/// Unpunctuated caption streams fall back to pause- and length-based chunking.
pub fn group_words_into_segments(words: Vec<TimedWord>) -> Vec<NewSegment> {
    if words.is_empty() {
        return Vec::new();
    }

    const PUNCTUATED_LONG_PAUSE_MS: u64 = 1_800;
    const PUNCTUATED_MAX_WORDS: usize = 60;
    const PUNCTUATED_MAX_DUR_MS: u64 = 25_000;

    const UNPUNCT_LONG_PAUSE_MS: u64 = 900;
    const UNPUNCT_MEDIUM_PAUSE_MS: u64 = 450;
    const UNPUNCT_HARD_MAX_WORDS: usize = 18;
    const UNPUNCT_HARD_MAX_DUR_MS: u64 = 7_500;

    let has_punctuation = words.iter().any(|w| is_sentence_end(&w.word));

    let mut segments = Vec::new();
    let mut buf: Vec<TimedWord> = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let next_word = &words[i];

        if let Some(prev) = buf.last() {
            let pause = next_word.start_ms.saturating_sub(prev.end_ms);
            let buf_dur = prev.end_ms.saturating_sub(buf[0].start_ms);

            if has_punctuation {
                if is_sentence_end(&prev.word) || pause > PUNCTUATED_LONG_PAUSE_MS {
                    flush_phrase(&mut buf, &mut segments);
                } else if buf.len() >= PUNCTUATED_MAX_WORDS || buf_dur >= PUNCTUATED_MAX_DUR_MS {
                    let rem = words_until_sentence_end(&words[i..]);
                    if rem > 3 {
                        if let Some(idx) = find_best_backtrack_split(&buf) {
                            let tail = buf.split_off(idx);
                            flush_phrase(&mut buf, &mut segments);
                            buf = tail;
                        } else {
                            flush_phrase(&mut buf, &mut segments);
                        }
                    }
                }
            } else {
                let pause_split = pause > UNPUNCT_LONG_PAUSE_MS
                    || (pause > UNPUNCT_MEDIUM_PAUSE_MS && (buf.len() >= 5 || buf_dur >= 2_200));

                if pause_split {
                    flush_phrase(&mut buf, &mut segments);
                } else if buf.len() >= UNPUNCT_HARD_MAX_WORDS || buf_dur >= UNPUNCT_HARD_MAX_DUR_MS
                {
                    if let Some(idx) = find_best_backtrack_split(&buf) {
                        let tail = buf.split_off(idx);
                        flush_phrase(&mut buf, &mut segments);
                        buf = tail;
                    } else {
                        flush_phrase(&mut buf, &mut segments);
                    }
                }
            }
        }

        buf.push(words[i].clone());
        i += 1;
    }

    flush_phrase(&mut buf, &mut segments);
    segments
}

fn words_until_sentence_end(slice: &[TimedWord]) -> usize {
    for (idx, w) in slice.iter().enumerate() {
        if is_sentence_end(&w.word) {
            return idx + 1;
        }
    }
    slice.len()
}

fn find_best_backtrack_split(buf: &[TimedWord]) -> Option<usize> {
    if buf.len() < 4 {
        return None;
    }
    let min_idx = (buf.len() / 2).max(2);

    // 1. Prefer the largest inter-word pause >= 120 ms.
    let mut best_pause_idx = None;
    let mut best_pause_ms = 119_u64;
    for k in min_idx..buf.len() {
        let pause = buf[k].start_ms.saturating_sub(buf[k - 1].end_ms);
        if pause > best_pause_ms {
            best_pause_ms = pause;
            best_pause_idx = Some(k);
        }
    }
    if best_pause_idx.is_some() {
        return best_pause_idx;
    }

    // 2. Otherwise split right before a conjunction / relative pronoun.
    (min_idx..buf.len())
        .rev()
        .find(|&k| is_soft_conjunction(&buf[k].word))
}

fn is_sentence_end(word: &str) -> bool {
    let trimmed = word.trim_end_matches(['"', '\'', ')', ']', '”', '’']);
    if !trimmed.ends_with(['.', '?', '!']) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "mr."
            | "mrs."
            | "ms."
            | "dr."
            | "prof."
            | "st."
            | "vs."
            | "jr."
            | "sr."
            | "e.g."
            | "i.e."
            | "u.s."
            | "u.k."
            | "a.m."
            | "p.m."
            | "etc."
    ) {
        return false;
    }
    // Single-letter initials like "J." or "A."
    if lower.len() == 2 && lower.ends_with('.') && lower.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    true
}

fn is_soft_conjunction(word: &str) -> bool {
    let norm = normalize_word(word);
    matches!(
        norm.as_str(),
        "and"
            | "but"
            | "or"
            | "so"
            | "because"
            | "which"
            | "that"
            | "where"
            | "when"
            | "while"
            | "if"
            | "although"
            | "however"
    )
}

fn merge_fragmented_cues(cues: Vec<(u64, u64, String)>) -> Vec<NewSegment> {
    if cues.is_empty() {
        return Vec::new();
    }

    let has_punctuation = cues
        .iter()
        .any(|(_, _, t)| t.split_whitespace().last().is_some_and(is_sentence_end));
    let (max_merge_gap_ms, max_merged_dur_ms, max_merged_words) = if has_punctuation {
        (1_800_u64, 25_000_u64, 60_usize)
    } else {
        (500_u64, 7_500_u64, 22_usize)
    };

    let mut segments = Vec::new();
    let mut cur_start = 0_u64;
    let mut cur_end = 0_u64;
    let mut cur_parts: Vec<String> = Vec::new();
    let mut cur_tokens: Vec<NewWordToken> = Vec::new();
    let mut cur_words = 0_usize;

    for (start_ms, end_ms, text) in cues {
        let cue_tokens = interpolate_word_tokens(&text, start_ms, end_ms);
        let cue_word_count = cue_tokens.len();

        let should_merge = if let Some(last_part) = cur_parts.last() {
            let last_word = last_part.split_whitespace().last().unwrap_or("");
            let gap = start_ms.saturating_sub(cur_end);
            let combined_dur = end_ms.saturating_sub(cur_start);
            !is_sentence_end(last_word)
                && gap <= max_merge_gap_ms
                && combined_dur <= max_merged_dur_ms
                && cur_words + cue_word_count <= max_merged_words
        } else {
            false
        };

        if !should_merge && !cur_parts.is_empty() {
            segments.push(NewSegment {
                start_ms: cur_start,
                end_ms: cur_end,
                text: cur_parts.join(" "),
                speaker_id: None,
                tokens: std::mem::take(&mut cur_tokens),
            });
            cur_parts.clear();
            cur_words = 0;
        }

        if cur_parts.is_empty() {
            cur_start = start_ms;
        }
        cur_end = cur_end.max(end_ms);
        cur_parts.push(text);
        cur_tokens.extend(cue_tokens);
        cur_words += cue_word_count;
    }

    if !cur_parts.is_empty() {
        segments.push(NewSegment {
            start_ms: cur_start,
            end_ms: cur_end,
            text: cur_parts.join(" "),
            speaker_id: None,
            tokens: cur_tokens,
        });
    }

    segments
}

fn strip_non_speech_words(words: Vec<TimedWord>) -> Vec<TimedWord> {
    words
        .into_iter()
        .filter(|w| {
            let t = w.word.trim();
            if t.is_empty() || t == ">>" || t == ">>>" {
                return false;
            }
            let bracketed = (t.starts_with('[') && t.ends_with(']'))
                || (t.starts_with('(') && t.ends_with(')'));
            !bracketed
        })
        .collect()
}

fn append_without_overlap(dst: &mut Vec<TimedWord>, incoming: Vec<TimedWord>) {
    if incoming.is_empty() {
        return;
    }
    let max_overlap = incoming.len().min(dst.len()).min(12);
    let mut overlap = 0;
    for k in (1..=max_overlap).rev() {
        let dst_tail = &dst[dst.len() - k..];
        let inc_head = &incoming[..k];
        let matches = dst_tail.iter().zip(inc_head.iter()).all(|(a, b)| {
            normalize_word(&a.word) == normalize_word(&b.word)
                && b.start_ms.abs_diff(a.start_ms) < 3_000
        });
        if matches {
            overlap = k;
            break;
        }
    }
    dst.extend(incoming.into_iter().skip(overlap));
}

fn is_suffix_of_timed_words(dst: &[TimedWord], line_text: &str) -> bool {
    let words: Vec<String> = line_text
        .split_whitespace()
        .map(normalize_word)
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() || words.len() > dst.len() {
        return false;
    }
    let tail = &dst[dst.len() - words.len()..];
    tail.iter()
        .zip(words.iter())
        .all(|(a, b)| normalize_word(&a.word) == *b)
}

fn flush_phrase(buf: &mut Vec<TimedWord>, out: &mut Vec<NewSegment>) {
    if buf.is_empty() {
        return;
    }
    let start_ms = buf[0].start_ms;
    let end_ms = buf
        .last()
        .map_or(start_ms + 200, |w| w.end_ms.max(start_ms + 100));
    let text = buf
        .iter()
        .map(|w| w.word.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    let tokens = buf
        .drain(..)
        .map(|w| NewWordToken {
            normalized_word: normalize_word(&w.word),
            word: w.word,
            start_ms: w.start_ms,
            end_ms: w.end_ms.max(w.start_ms + 40),
            confidence: w.confidence,
        })
        .collect();

    out.push(NewSegment {
        start_ms,
        end_ms,
        text,
        speaker_id: None,
        tokens,
    });
}

fn interpolate_word_tokens(text: &str, start_ms: u64, end_ms: u64) -> Vec<NewWordToken> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let total_chars: usize = words.iter().map(|w| w.chars().count().max(1)).sum();
    let duration = end_ms.saturating_sub(start_ms).max(1);
    let mut cursor = start_ms;
    let mut tokens = Vec::with_capacity(words.len());

    for (idx, word) in words.iter().enumerate() {
        let weight = word.chars().count().max(1);
        let word_dur = if idx + 1 == words.len() {
            end_ms.saturating_sub(cursor)
        } else {
            (duration * weight as u64) / (total_chars as u64).max(1)
        };
        let w_end = (cursor + word_dur.max(40)).min(end_ms.max(cursor + 40));
        tokens.push(NewWordToken {
            word: (*word).to_string(),
            normalized_word: normalize_word(word),
            start_ms: cursor,
            end_ms: w_end,
            confidence: 1.0,
        });
        cursor = w_end;
    }

    tokens
}

fn parse_time_range(line: &str) -> Option<(u64, u64)> {
    let (lhs, rhs_full) = line.split_once("-->")?;
    let rhs = rhs_full.split_whitespace().next()?;
    Some((
        parse_timestamp_ms(lhs.trim())?,
        parse_timestamp_ms(rhs.trim())?,
    ))
}

fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let normalized = raw.replace(',', ".");
    let (hms, ms_part) = match normalized.split_once('.') {
        Some((t, m)) => (t, m),
        None => (normalized.as_str(), "0"),
    };
    let parts: Vec<&str> = hms.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [hh, mm, ss] => (
            hh.parse::<u64>().ok()?,
            mm.parse::<u64>().ok()?,
            ss.parse::<u64>().ok()?,
        ),
        [mm, ss] => (0, mm.parse::<u64>().ok()?, ss.parse::<u64>().ok()?),
        _ => return None,
    };

    let ms_digits: String = ms_part.chars().take(3).collect();
    let ms_val = match ms_digits.len() {
        0 => 0,
        1 => ms_digits.parse::<u64>().ok()? * 100,
        2 => ms_digits.parse::<u64>().ok()? * 10,
        _ => ms_digits.parse::<u64>().ok()?,
    };

    let secs = h
        .checked_mul(3600)?
        .checked_add(m.checked_mul(60)?)?
        .checked_add(s)?;
    secs.checked_mul(1000)?.checked_add(ms_val)
}

fn contains_vtt_timestamp_tag(s: &str) -> bool {
    let Some(start) = s.find('<') else {
        return false;
    };
    let rest = &s[start + 1..];
    rest.chars().next().is_some_and(|c| c.is_ascii_digit()) && rest.contains(':')
}

fn extract_vtt_word_tags(raw: &str, cue_start: u64, cue_end: u64) -> Vec<TimedWord> {
    let mut entries: Vec<(u64, String)> = Vec::new();
    let mut current_ts = cue_start;
    let mut text_buf = String::new();
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                tag.push(tc);
            }
            if let Some(ts) = parse_timestamp_ms(tag.trim()) {
                let flushed = decode_html_entities(text_buf.trim());
                if !flushed.is_empty() {
                    for w in flushed.split_whitespace() {
                        entries.push((current_ts, w.to_string()));
                    }
                }
                text_buf.clear();
                current_ts = ts;
            }
        } else {
            text_buf.push(ch);
        }
    }

    let trailing = decode_html_entities(text_buf.trim());
    if !trailing.is_empty() {
        for w in trailing.split_whitespace() {
            entries.push((current_ts, w.to_string()));
        }
    }

    let mut out = Vec::with_capacity(entries.len());
    for i in 0..entries.len() {
        let (w_start, ref word) = entries[i];
        let next_start = entries
            .get(i + 1)
            .map_or(cue_end, |(ts, _)| *ts)
            .max(w_start + 60);
        out.push(TimedWord {
            word: word.clone(),
            start_ms: w_start,
            end_ms: next_start.min(cue_end.max(w_start + 60)),
            confidence: 0.95,
        });
    }
    out
}

fn deduplicate_timed_words(words: Vec<TimedWord>) -> Vec<TimedWord> {
    let mut deduped: Vec<TimedWord> = Vec::with_capacity(words.len());
    for word in words {
        if let Some(last) = deduped.last()
            && last.word == word.word
            && word.start_ms.abs_diff(last.start_ms) < 250
        {
            continue;
        }
        deduped.push(word);
    }
    deduped
}

fn deduplicate_rolling_cues(cues: Vec<(u64, u64, String)>) -> Vec<(u64, u64, String)> {
    let mut out: Vec<(u64, u64, String)> = Vec::new();
    for (start, end, text) in cues {
        if let Some(prev) = out.last_mut() {
            if prev.2 == text {
                prev.1 = prev.1.max(end);
                continue;
            }
            if text.starts_with(&prev.2) && start <= prev.1 + 100 {
                // Rolling caption expanded in place.
                prev.2 = text;
                prev.1 = end;
                continue;
            }
        }
        out.push((start, end, text));
    }
    out
}

fn clean_cue_text(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => stripped.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&stripped)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn parses_standard_srt() {
        let srt = "\
1
00:00:01,000 --> 00:00:03,500
Could you pick it up on your way home?

2
00:00:04,000 --> 00:00:06,200
Sure, I'll stop by the bakery.
";
        let segs = parse_subtitles_str(srt, false).expect("valid srt");
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].start_ms, 1000);
        assert_eq!(segs[0].end_ms, 3500);
        assert_eq!(segs[0].tokens.len(), 9);
        assert_eq!(segs[1].tokens[1].normalized_word, "i'll");
    }

    #[test]
    fn parses_youtube_word_timed_vtt() {
        let vtt = "\
WEBVTT
Kind: captions
Language: en

00:00:01.000 --> 00:00:02.800
Let's<00:00:01.200><c> take</c><00:00:01.450><c> a</c><00:00:01.600><c> look</c><00:00:02.000><c> at</c><00:00:02.200><c> this.</c>

00:00:03.600 --> 00:00:05.000
How<00:00:03.900><c> does</c><00:00:04.200><c> it</c><00:00:04.500><c> work?</c>
";
        let segs = parse_subtitles_str(vtt, true).expect("valid vtt");
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].text, "Let's take a look at this.");
        assert_eq!(segs[0].tokens[0].start_ms, 1000);
        assert_eq!(segs[0].tokens[1].start_ms, 1200);
        assert_eq!(segs[1].text, "How does it work?");
    }

    #[test]
    fn groups_words_by_pause_and_max_phrase_length() {
        // 25 words without punctuation, with a >900ms pause after word 2.
        let mut words = Vec::new();
        words.push(TimedWord {
            word: "Hello".to_string(),
            start_ms: 0,
            end_ms: 300,
            confidence: 0.9,
        });
        words.push(TimedWord {
            word: "everyone".to_string(),
            start_ms: 320,
            end_ms: 600,
            confidence: 0.9,
        });
        // Pause of 1000 ms (600 -> 1600) triggers phrase split; then 25 words split cleanly at 18.
        for i in 0..25_u64 {
            let start = 1600 + i * 250;
            words.push(TimedWord {
                word: format!("word{i}"),
                start_ms: start,
                end_ms: start + 200,
                confidence: 0.95,
            });
        }

        let segs = group_words_into_segments(words);
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].text, "Hello everyone");
        assert_eq!(segs[1].tokens.len(), 18);
        assert_eq!(segs[2].tokens.len(), 7);
    }

    #[test]
    fn keeps_complete_sentence_with_comma_pause_as_single_phrase() {
        // Multi-clause question example: 18 words, 6.29 s total.
        let s1 = "So a common motivational question is to ask, what would you do if you knew you couldn't fail?";
        let words1: Vec<TimedWord> = s1
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| TimedWord {
                word: w.to_string(),
                start_ms: (i as u64) * 340,
                end_ms: (i as u64) * 340 + 300,
                confidence: 0.95,
            })
            .collect();
        let segs1 = group_words_into_segments(words1);
        assert_eq!(segs1.len(), 1);
        assert_eq!(segs1[0].text, s1);

        // Three-part comma sentence: 20 words, ~5.2 s total.
        let s2 = "You can start the business and lose money, ask the girl out and get rejected, move cities and hate it.";
        let words2: Vec<TimedWord> = s2
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| TimedWord {
                word: w.to_string(),
                start_ms: (i as u64) * 260,
                end_ms: (i as u64) * 260 + 230,
                confidence: 0.95,
            })
            .collect();
        let segs2 = group_words_into_segments(words2);
        assert_eq!(segs2.len(), 1);
        assert_eq!(segs2[0].text, s2);
    }

    #[test]
    fn never_splits_long_multi_comma_sentence() {
        // Real 39-word, 12.4 s sentence previously split into phrases #127..#130,
        // including a 550 ms intra-sentence pause after "aside".
        let sentence = "To have your performance be a part of who you are, but not all of who you are, to have your confidence be built aside from what it is that you do not wrapped up and woven in with what you do.";
        let mut cursor = 0_u64;
        let words: Vec<TimedWord> = sentence
            .split_whitespace()
            .map(|w| {
                let start = cursor;
                let end = start + 240;
                cursor = end + if w == "aside" { 550 } else { 40 };
                TimedWord {
                    word: w.to_string(),
                    start_ms: start,
                    end_ms: end,
                    confidence: 0.96,
                }
            })
            .collect();

        let segs = group_words_into_segments(words);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, sentence);
    }

    #[test]
    fn deduplicates_rolling_youtube_captions() {
        let vtt = "\
WEBVTT

00:00:01.000 --> 00:00:02.000
Hello world

00:00:02.050 --> 00:00:03.200
Hello world today

00:00:03.250 --> 00:00:04.000
Hello world today
";
        let segs = parse_subtitles_str(vtt, true).expect("valid rolling vtt");
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].text, "Hello world today");
        assert_eq!(segs[0].start_ms, 1000);
        assert_eq!(segs[0].end_ms, 4000);
    }

    #[test]
    fn parses_real_youtube_two_line_rolling_vtt_without_duplication() {
        let vtt = "\
WEBVTT
Kind: captions
Language: en

00:00:00.000 --> 00:00:02.350 align:start position:0%
 
Welcome<00:00:00.560><c> to</c><00:00:00.680><c> Huberman</c><00:00:01.080><c> Lab</c><00:00:01.280><c> Essentials,</c>

00:00:02.350 --> 00:00:02.360 align:start position:0%
Welcome to Huberman Lab Essentials,
 

00:00:02.360 --> 00:00:04.590 align:start position:0%
Welcome to Huberman Lab Essentials,
where<00:00:02.480><c> we</c><00:00:02.680><c> revisit</c><00:00:03.200><c> past</c><00:00:03.560><c> episodes</c><00:00:04.400><c> for</c><00:00:04.520><c> the</c>

00:00:04.590 --> 00:00:04.600 align:start position:0%
where we revisit past episodes for the
 

00:00:04.600 --> 00:00:06.910 align:start position:0%
where we revisit past episodes for the
most<00:00:04.840><c> potent</c><00:00:05.280><c> and</c><00:00:05.440><c> actionable</c><00:00:06.200><c> science-based</c>

00:00:06.910 --> 00:00:06.920 align:start position:0%
most potent and actionable science-based
 

00:00:06.920 --> 00:00:08.870 align:start position:0%
most potent and actionable science-based
tools<00:00:07.560><c> for</c><00:00:07.720><c> mental</c><00:00:08.040><c> health,</c><00:00:08.520><c> physical</c>

00:00:08.870 --> 00:00:08.880 align:start position:0%
tools for mental health, physical
 

00:00:08.880 --> 00:00:11.750 align:start position:0%
tools for mental health, physical
health,<00:00:09.360><c> and</c><00:00:09.480><c> performance.</c>
";
        let segs = parse_subtitles_str(vtt, true).expect("valid rolling vtt");
        let combined = segs
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            combined,
            "Welcome to Huberman Lab Essentials, where we revisit past episodes for the most potent and actionable science-based tools for mental health, physical health, and performance."
        );
        // Complete punctuated sentence with commas must remain a single phrase.
        assert_eq!(
            segs.len(),
            1,
            "expected complete sentence intact, got {:?}",
            segs.iter().map(|s| &s.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn merges_short_manual_vtt_cues_with_accurate_tokens() {
        let vtt = "\
WEBVTT
Kind: captions
Language: en-GB

00:00:02.640 --> 00:00:03.942
Three, two, one.

00:00:06.547 --> 00:00:07.610
I mean, we were paired up
a lot during the Avengers,

00:00:07.610 --> 00:00:10.606
so I was diving on grenades
left, right and centre.

00:00:10.606 --> 00:00:11.750
I think he just does it

00:00:11.750 --> 00:00:14.200
so I look like a babysitter.
";
        let segs = parse_subtitles_str(vtt, true).expect("valid manual vtt");
        // Cue 2 (11 words) + Cue 3 (9 words) = 20 words <= MAX_MERGED_WORDS(22), merges cleanly!
        // Cue 4 (6 words) + Cue 5 (6 words) = 12 words <= 22, merges cleanly with exact token timing.
        assert_eq!(segs.len(), 3);
        assert_eq!(segs[0].text, "Three, two, one.");
        assert_eq!(
            segs[1].text,
            "I mean, we were paired up a lot during the Avengers, so I was diving on grenades left, right and centre."
        );
        assert_eq!(segs[1].start_ms, 6547);
        assert_eq!(segs[1].end_ms, 10606);
        assert_eq!(
            segs[2].text,
            "I think he just does it so I look like a babysitter."
        );
        let so_tok = segs[2]
            .tokens
            .iter()
            .find(|t| t.word == "so")
            .expect("so token");
        assert!(
            so_tok.start_ms >= 11700,
            "expected second cue token timing preserved, got {}",
            so_tok.start_ms
        );
    }

    #[test]
    fn avoids_orphan_words_and_respects_abbreviations() {
        // Abbreviation "Dr." must not split the sentence, and trailing "caffeine." must not become an orphan.
        let sentence = "Dr. Smith said they gave college students either placebo, nothing at all, or 200 milligrams of caffeine.";
        let words: Vec<TimedWord> = sentence
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| TimedWord {
                word: w.to_string(),
                start_ms: (i as u64) * 300,
                end_ms: (i as u64) * 300 + 250,
                confidence: 0.95,
            })
            .collect();

        let segs = group_words_into_segments(words);
        assert!(
            !segs[0].text.ends_with("Dr."),
            "must not split after Dr. abbreviation: {:?}",
            segs.iter().map(|s| &s.text).collect::<Vec<_>>()
        );
        assert!(
            segs.last().is_some_and(|s| s.tokens.len() >= 3),
            "must not leave orphan tail word: {:?}",
            segs.iter().map(|s| &s.text).collect::<Vec<_>>()
        );
    }
}

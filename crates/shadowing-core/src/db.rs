use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{CoreError, CoreResult};
use crate::models::{
    MediaItem, MediaStatus, NewSegment, NewTake, Segment, SourceType, Take, WordToken,
};

struct Migration {
    version: i64,
    name: &'static str,
    up: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial_schema",
        up: "
        CREATE TABLE IF NOT EXISTS media_items (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            source_type TEXT NOT NULL,
            source_url_or_path TEXT NOT NULL,
            language TEXT NOT NULL,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            has_video INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'ready',
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS segments (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            media_id TEXT NOT NULL,
            seq_index INTEGER NOT NULL,
            start_ms INTEGER NOT NULL,
            end_ms INTEGER NOT NULL,
            text TEXT NOT NULL,
            speaker_id TEXT,
            connected_speech_json TEXT,
            weak_spot_score REAL,
            FOREIGN KEY (media_id) REFERENCES media_items(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_segments_media_seq
            ON segments(media_id, seq_index);

        CREATE TABLE IF NOT EXISTS word_tokens (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            segment_id INTEGER NOT NULL,
            token_index INTEGER NOT NULL,
            word TEXT NOT NULL,
            normalized_word TEXT NOT NULL,
            start_ms INTEGER NOT NULL,
            end_ms INTEGER NOT NULL,
            confidence REAL NOT NULL DEFAULT 1.0,
            FOREIGN KEY (segment_id) REFERENCES segments(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_word_tokens_segment
            ON word_tokens(segment_id, token_index);

        CREATE TABLE IF NOT EXISTS takes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            segment_id INTEGER NOT NULL,
            audio_path TEXT NOT NULL,
            duration_ms INTEGER NOT NULL,
            intonation_score REAL NOT NULL,
            rhythm_score REAL NOT NULL,
            pace_ratio REAL NOT NULL,
            whisper_transcript TEXT,
            word_diff_json TEXT,
            ai_feedback_json TEXT,
            created_at TEXT NOT NULL,
            FOREIGN KEY (segment_id) REFERENCES segments(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_takes_segment
            ON takes(segment_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS ai_cache (
            cache_key TEXT PRIMARY KEY,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            response_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS vocab_cards (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            media_id TEXT NOT NULL,
            segment_id INTEGER,
            expression TEXT NOT NULL,
            context_sentence TEXT NOT NULL,
            translation TEXT NOT NULL,
            ipa TEXT,
            notes TEXT,
            clip_path TEXT,
            anki_note_id INTEGER,
            fsrs_state_json TEXT,
            due_at TEXT,
            created_at TEXT NOT NULL,
            FOREIGN KEY (media_id) REFERENCES media_items(id) ON DELETE CASCADE,
            FOREIGN KEY (segment_id) REFERENCES segments(id) ON DELETE SET NULL
        );
        CREATE INDEX IF NOT EXISTS idx_vocab_cards_due
            ON vocab_cards(due_at);

        CREATE TABLE IF NOT EXISTS srs_reviews (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            card_id INTEGER NOT NULL,
            rating INTEGER NOT NULL,
            reviewed_at TEXT NOT NULL,
            FOREIGN KEY (card_id) REFERENCES vocab_cards(id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS daily_stats (
            date TEXT PRIMARY KEY,
            speaking_seconds INTEGER NOT NULL DEFAULT 0,
            takes_count INTEGER NOT NULL DEFAULT 0,
            avg_intonation REAL NOT NULL DEFAULT 0.0,
            avg_rhythm REAL NOT NULL DEFAULT 0.0,
            cards_reviewed INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL
        );
    ",
    },
    Migration {
        version: 2,
        name: "add_fk_and_sort_indexes",
        up: "
        CREATE INDEX IF NOT EXISTS idx_media_items_created_at
            ON media_items(created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_takes_segment_id
            ON takes(segment_id, id DESC);
        CREATE INDEX IF NOT EXISTS idx_vocab_cards_media
            ON vocab_cards(media_id);
        CREATE INDEX IF NOT EXISTS idx_vocab_cards_segment
            ON vocab_cards(segment_id);
        CREATE INDEX IF NOT EXISTS idx_srs_reviews_card
            ON srs_reviews(card_id);
    ",
    },
];

/// Thread-confined SQLite database handle with WAL mode, foreign keys, and parameterized queries.
pub struct Database {
    conn: Connection,
}

impl Database {
    /// Open or create an on-disk SQLite database and apply pending migrations.
    pub fn open(path: &Path) -> CoreResult<Self> {
        let conn = Connection::open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Self::init_connection(conn)
    }

    /// Open an in-memory SQLite database (primarily for tests) and apply migrations.
    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_connection(conn)
    }

    fn init_connection(conn: Connection) -> CoreResult<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA temp_store = MEMORY;
            ",
        )?;
        let mut db = Self { conn };
        db.run_migrations()?;
        Ok(db)
    }

    fn run_migrations(&mut self) -> CoreResult<()> {
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            )",
            [],
        )?;

        let current_version: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;

        for migration in MIGRATIONS {
            if migration.version > current_version {
                let tx = self.conn.transaction()?;
                tx.execute_batch(migration.up)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, name) VALUES (?1, ?2)",
                    params![migration.version, migration.name],
                )?;
                tx.commit()?;
            }
        }
        Ok(())
    }

    /// Insert or replace a media item.
    pub fn upsert_media_item(&self, item: &MediaItem) -> CoreResult<()> {
        self.conn.execute(
            "INSERT INTO media_items (
                id, title, source_type, source_url_or_path, language,
                duration_ms, has_video, status, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                duration_ms = excluded.duration_ms,
                has_video = excluded.has_video,
                status = excluded.status",
            params![
                item.id,
                item.title,
                item.source_type.as_str(),
                item.source_url_or_path,
                item.language,
                i64::try_from(item.duration_ms).unwrap_or(i64::MAX),
                i64::from(item.has_video),
                item.status.as_str(),
                item.created_at,
            ],
        )?;
        Ok(())
    }

    /// List all media items ordered newest first.
    pub fn list_media_items(&self) -> CoreResult<Vec<MediaItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, source_type, source_url_or_path, language,
                    duration_ms, has_video, status, created_at
             FROM media_items
             ORDER BY created_at DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            let source_type_str: String = row.get(2)?;
            let duration_raw: i64 = row.get(5)?;
            let has_video_raw: i64 = row.get(6)?;
            let status_str: String = row.get(7)?;
            Ok(MediaItem {
                id: row.get(0)?,
                title: row.get(1)?,
                source_type: SourceType::from_db(&source_type_str),
                source_url_or_path: row.get(3)?,
                language: row.get(4)?,
                duration_ms: u64::try_from(duration_raw.max(0)).unwrap_or(0),
                has_video: has_video_raw != 0,
                status: MediaStatus::from_db(&status_str),
                created_at: row.get(8)?,
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Delete a media item and cascade-delete its segments, word tokens, and takes.
    pub fn delete_media_item(&self, media_id: &str) -> CoreResult<()> {
        self.conn
            .execute("DELETE FROM media_items WHERE id = ?1", params![media_id])?;
        Ok(())
    }

    /// Replace all segments and word tokens for a media item inside a single transaction.
    pub fn replace_segments(&mut self, media_id: &str, segments: &[NewSegment]) -> CoreResult<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM segments WHERE media_id = ?1",
            params![media_id],
        )?;

        {
            let mut seg_stmt = tx.prepare(
                "INSERT INTO segments (media_id, seq_index, start_ms, end_ms, text, speaker_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut tok_stmt = tx.prepare(
                "INSERT INTO word_tokens (
                    segment_id, token_index, word, normalized_word, start_ms, end_ms, confidence
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;

            for (seq_idx, seg) in segments.iter().enumerate() {
                seg_stmt.execute(params![
                    media_id,
                    i64::try_from(seq_idx).unwrap_or(i64::MAX),
                    i64::try_from(seg.start_ms).unwrap_or(i64::MAX),
                    i64::try_from(seg.end_ms).unwrap_or(i64::MAX),
                    seg.text,
                    seg.speaker_id,
                ])?;
                let segment_id = tx.last_insert_rowid();

                for (tok_idx, tok) in seg.tokens.iter().enumerate() {
                    tok_stmt.execute(params![
                        segment_id,
                        i64::try_from(tok_idx).unwrap_or(i64::MAX),
                        tok.word,
                        tok.normalized_word,
                        i64::try_from(tok.start_ms).unwrap_or(i64::MAX),
                        i64::try_from(tok.end_ms).unwrap_or(i64::MAX),
                        f64::from(tok.confidence),
                    ])?;
                }
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// Fetch all segments for a media item ordered by `seq_index`.
    pub fn list_segments(&self, media_id: &str) -> CoreResult<Vec<Segment>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, media_id, seq_index, start_ms, end_ms, text, speaker_id
             FROM segments
             WHERE media_id = ?1
             ORDER BY seq_index ASC",
        )?;

        let rows = stmt.query_map(params![media_id], |row| {
            let seq_raw: i64 = row.get(2)?;
            let start_raw: i64 = row.get(3)?;
            let end_raw: i64 = row.get(4)?;
            Ok(Segment {
                id: row.get(0)?,
                media_id: row.get(1)?,
                seq_index: usize::try_from(seq_raw.max(0)).unwrap_or(0),
                start_ms: u64::try_from(start_raw.max(0)).unwrap_or(0),
                end_ms: u64::try_from(end_raw.max(0)).unwrap_or(0),
                text: row.get(5)?,
                speaker_id: row.get(6)?,
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Fetch word tokens for a specific segment ordered by `token_index`.
    pub fn list_word_tokens(&self, segment_id: i64) -> CoreResult<Vec<WordToken>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, segment_id, token_index, word, normalized_word,
                    start_ms, end_ms, confidence
             FROM word_tokens
             WHERE segment_id = ?1
             ORDER BY token_index ASC",
        )?;

        let rows = stmt.query_map(params![segment_id], |row| {
            let idx_raw: i64 = row.get(2)?;
            let start_raw: i64 = row.get(5)?;
            let end_raw: i64 = row.get(6)?;
            let conf_raw: f64 = row.get(7)?;
            Ok(WordToken {
                id: row.get(0)?,
                segment_id: row.get(1)?,
                token_index: usize::try_from(idx_raw.max(0)).unwrap_or(0),
                word: row.get(3)?,
                normalized_word: row.get(4)?,
                start_ms: u64::try_from(start_raw.max(0)).unwrap_or(0),
                end_ms: u64::try_from(end_raw.max(0)).unwrap_or(0),
                confidence: conf_raw as f32,
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// List all media items along with their segment counts in a single query.
    pub fn list_media_items_with_counts(&self) -> CoreResult<Vec<(MediaItem, usize)>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.title, m.source_type, m.source_url_or_path, m.language,
                    m.duration_ms, m.has_video, m.status, m.created_at,
                    COUNT(s.id) AS seg_count
             FROM media_items m
             LEFT JOIN segments s ON s.media_id = m.id
             GROUP BY m.id
             ORDER BY m.created_at DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            let source_type_str: String = row.get(2)?;
            let duration_raw: i64 = row.get(5)?;
            let has_video_raw: i64 = row.get(6)?;
            let status_str: String = row.get(7)?;
            let count_raw: i64 = row.get(9)?;
            let item = MediaItem {
                id: row.get(0)?,
                title: row.get(1)?,
                source_type: SourceType::from_db(&source_type_str),
                source_url_or_path: row.get(3)?,
                language: row.get(4)?,
                duration_ms: u64::try_from(duration_raw.max(0)).unwrap_or(0),
                has_video: has_video_raw != 0,
                status: MediaStatus::from_db(&status_str),
                created_at: row.get(8)?,
            };
            let count = usize::try_from(count_raw.max(0)).unwrap_or(0);
            Ok((item, count))
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Insert a user shadowing take and return its assigned ID.
    pub fn insert_take(&self, take: &NewTake<'_>) -> CoreResult<i64> {
        self.conn.execute(
            "INSERT INTO takes (
                segment_id, audio_path, duration_ms, intonation_score,
                rhythm_score, pace_ratio, whisper_transcript, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                take.segment_id,
                take.audio_path,
                i64::try_from(take.duration_ms).unwrap_or(i64::MAX),
                f64::from(take.intonation_score),
                f64::from(take.rhythm_score),
                f64::from(take.pace_ratio),
                take.whisper_transcript,
                take.created_at,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// List recorded takes for a segment ordered newest first.
    pub fn list_takes(&self, segment_id: i64) -> CoreResult<Vec<Take>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, segment_id, audio_path, duration_ms, intonation_score,
                    rhythm_score, pace_ratio, whisper_transcript, created_at
             FROM takes
             WHERE segment_id = ?1
             ORDER BY id DESC",
        )?;

        let rows = stmt.query_map(params![segment_id], |row| {
            let dur_raw: i64 = row.get(3)?;
            let int_raw: f64 = row.get(4)?;
            let rhy_raw: f64 = row.get(5)?;
            let pace_raw: f64 = row.get(6)?;
            Ok(Take {
                id: row.get(0)?,
                segment_id: row.get(1)?,
                audio_path: row.get(2)?,
                duration_ms: u64::try_from(dur_raw.max(0)).unwrap_or(0),
                intonation_score: int_raw as f32,
                rhythm_score: rhy_raw as f32,
                pace_ratio: pace_raw as f32,
                whisper_transcript: row.get(7)?,
                created_at: row.get(8)?,
            })
        })?;

        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Fetch `(take_count, best_combined_score)` per segment for a media item.
    pub fn list_segment_take_summaries(
        &self,
        media_id: &str,
    ) -> CoreResult<HashMap<i64, (usize, f32)>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.segment_id, COUNT(t.id), MAX((t.intonation_score + t.rhythm_score) * 0.5)
             FROM takes t
             INNER JOIN segments s ON s.id = t.segment_id
             WHERE s.media_id = ?1
             GROUP BY t.segment_id",
        )?;

        let rows = stmt.query_map(params![media_id], |row| {
            let seg_id: i64 = row.get(0)?;
            let count_raw: i64 = row.get(1)?;
            let best_raw: f64 = row.get(2)?;
            Ok((
                seg_id,
                (
                    usize::try_from(count_raw.max(0)).unwrap_or(0),
                    best_raw as f32,
                ),
            ))
        })?;

        let mut map = HashMap::new();
        for res in rows {
            let (seg_id, summary) = res?;
            map.insert(seg_id, summary);
        }
        Ok(map)
    }

    /// Delete a single recorded user take by its database ID.
    pub fn delete_take(&self, take_id: i64) -> CoreResult<()> {
        self.conn
            .execute("DELETE FROM takes WHERE id = ?1", params![take_id])?;
        Ok(())
    }

    /// List all recorded take audio file paths belonging to a media item.
    pub fn list_take_paths_for_media(&self, media_id: &str) -> CoreResult<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.audio_path
             FROM takes t
             INNER JOIN segments s ON s.id = t.segment_id
             WHERE s.media_id = ?1",
        )?;
        let rows = stmt.query_map(params![media_id], |row| row.get(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(CoreError::from)
    }

    /// Merge segment at `seq_index` with the immediately following segment (`seq_index + 1`).
    ///
    /// Preserves all word tokens in order, extends `end_ms`, keeps takes attached to the
    /// first segment, and re-indexes subsequent segments. Returns `Ok(false)` if there is
    /// no next segment.
    pub fn merge_segment_with_next(
        &mut self,
        media_id: &str,
        seq_index: usize,
    ) -> CoreResult<bool> {
        let tx = self.conn.transaction()?;
        let seq_a = i64::try_from(seq_index).unwrap_or(i64::MAX);
        let seq_b = seq_a.saturating_add(1);

        let seg_a: Option<(i64, i64, String)> = tx
            .query_row(
                "SELECT id, end_ms, text FROM segments WHERE media_id = ?1 AND seq_index = ?2",
                params![media_id, seq_a],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let seg_b: Option<(i64, i64, String)> = tx
            .query_row(
                "SELECT id, end_ms, text FROM segments WHERE media_id = ?1 AND seq_index = ?2",
                params![media_id, seq_b],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        let (Some((id_a, end_a, text_a)), Some((id_b, end_b, text_b))) = (seg_a, seg_b) else {
            return Ok(false);
        };

        let merged_text = format!("{} {}", text_a.trim(), text_b.trim());
        let merged_end = end_a.max(end_b);
        tx.execute(
            "UPDATE segments SET text = ?1, end_ms = ?2 WHERE id = ?3",
            params![merged_text, merged_end, id_a],
        )?;

        let offset: i64 = tx.query_row(
            "SELECT COALESCE(MAX(token_index) + 1, 0) FROM word_tokens WHERE segment_id = ?1",
            params![id_a],
            |row| row.get(0),
        )?;
        tx.execute(
            "UPDATE word_tokens
             SET segment_id = ?1, token_index = token_index + ?2
             WHERE segment_id = ?3",
            params![id_a, offset, id_b],
        )?;

        tx.execute("DELETE FROM segments WHERE id = ?1", params![id_b])?;
        tx.execute(
            "UPDATE segments
             SET seq_index = seq_index - 1
             WHERE media_id = ?1 AND seq_index > ?2",
            params![media_id, seq_b],
        )?;

        tx.commit()?;
        Ok(true)
    }

    /// Automatically merge legacy mid-sentence comma fragments that fit within
    /// full-sentence bounds (gap <= 1.8 s, duration <= 25 s, words <= 60) in a single transaction
    /// without losing takes.
    ///
    /// Never merges a second segment that already has recorded takes attached to it.
    pub fn auto_merge_comma_fragments(&mut self, media_id: &str) -> CoreResult<usize> {
        use std::collections::HashSet;

        let tx = self.conn.transaction()?;
        let mut segs: Vec<(i64, u64, u64, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, start_ms, end_ms, text
                 FROM segments
                 WHERE media_id = ?1
                 ORDER BY seq_index ASC",
            )?;
            let rows = stmt.query_map(params![media_id], |row| {
                let id: i64 = row.get(0)?;
                let start_raw: i64 = row.get(1)?;
                let end_raw: i64 = row.get(2)?;
                let text: String = row.get(3)?;
                Ok((
                    id,
                    u64::try_from(start_raw.max(0)).unwrap_or(0),
                    u64::try_from(end_raw.max(0)).unwrap_or(0),
                    text,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        if segs.len() < 2 {
            return Ok(0);
        }

        let has_takes: HashSet<i64> = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT t.segment_id
                 FROM takes t
                 INNER JOIN segments s ON s.id = t.segment_id
                 WHERE s.media_id = ?1",
            )?;
            let rows = stmt.query_map(params![media_id], |row| row.get::<_, i64>(0))?;
            rows.collect::<Result<HashSet<_>, _>>()?
        };

        let mut merges = 0_usize;
        let mut idx = 0_usize;
        while idx + 1 < segs.len() {
            let (id_a, start_a, end_a, ref text_a) = segs[idx];
            let (id_b, start_b, end_b, ref text_b) = segs[idx + 1];

            let last_word = text_a.split_whitespace().last().unwrap_or("");
            let gap_ms = start_b.saturating_sub(end_a);
            let combined_dur_ms = end_b.saturating_sub(start_a);
            let combined_words =
                text_a.split_whitespace().count() + text_b.split_whitespace().count();

            let can_merge = !is_sentence_end_word(last_word)
                && gap_ms <= 1_800
                && combined_dur_ms <= 25_000
                && combined_words <= 60
                && !has_takes.contains(&id_b);

            if !can_merge {
                idx += 1;
                continue;
            }

            let merged_end = end_a.max(end_b);
            let merged_text = format!("{} {}", text_a.trim(), text_b.trim())
                .trim()
                .to_string();

            let offset: i64 = tx.query_row(
                "SELECT COALESCE(MAX(token_index) + 1, 0) FROM word_tokens WHERE segment_id = ?1",
                params![id_a],
                |row| row.get(0),
            )?;
            tx.execute(
                "UPDATE word_tokens
                 SET segment_id = ?1, token_index = token_index + ?2
                 WHERE segment_id = ?3",
                params![id_a, offset, id_b],
            )?;
            tx.execute(
                "UPDATE segments SET end_ms = ?1, text = ?2 WHERE id = ?3",
                params![
                    i64::try_from(merged_end).unwrap_or(i64::MAX),
                    merged_text,
                    id_a
                ],
            )?;
            tx.execute("DELETE FROM segments WHERE id = ?1", params![id_b])?;

            segs[idx].2 = merged_end;
            segs[idx].3 = merged_text;
            segs.remove(idx + 1);
            merges += 1;
        }

        if merges > 0 {
            let mut reindex_stmt =
                tx.prepare("UPDATE segments SET seq_index = ?1 WHERE id = ?2")?;
            for (new_idx, &(seg_id, _, _, _)) in segs.iter().enumerate() {
                reindex_stmt.execute(params![i64::try_from(new_idx).unwrap_or(0), seg_id])?;
            }
            drop(reindex_stmt);
        }

        tx.commit()?;
        Ok(merges)
    }

    /// Look up a cached JSON translation in `ai_cache`.
    pub fn get_cached_translation(&self, cache_key: &str) -> CoreResult<Option<String>> {
        let value = self
            .conn
            .query_row(
                "SELECT response_json FROM ai_cache WHERE cache_key = ?1",
                params![cache_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Store or overwrite a cached JSON translation in `ai_cache`.
    pub fn put_cached_translation(
        &self,
        cache_key: &str,
        provider: &str,
        response_json: &str,
        created_at: &str,
    ) -> CoreResult<()> {
        self.conn.execute(
            "INSERT INTO ai_cache (cache_key, provider, model, response_json, created_at)
             VALUES (?1, ?2, 'translate', ?3, ?4)
             ON CONFLICT(cache_key) DO UPDATE SET
                 provider = excluded.provider,
                 response_json = excluded.response_json,
                 created_at = excluded.created_at",
            params![cache_key, provider, response_json, created_at],
        )?;
        Ok(())
    }

    /// Persist a JSON-encoded setting under `key`.
    pub fn set_setting(&self, key: &str, value_json: &str) -> CoreResult<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value_json) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![key, value_json],
        )?;
        Ok(())
    }

    /// Read a setting value by `key`.
    pub fn get_setting(&self, key: &str) -> CoreResult<Option<String>> {
        let value = self
            .conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }
}

fn is_sentence_end_word(word: &str) -> bool {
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
    !(lower.len() == 2 && lower.ends_with('.') && lower.as_bytes()[0].is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::models::NewWordToken;
    use uuid::Uuid;

    fn sample_media(id: &str, title: &str) -> MediaItem {
        MediaItem {
            id: id.to_string(),
            title: title.to_string(),
            source_type: SourceType::Local,
            source_url_or_path: "/tmp/sample.mp4".to_string(),
            language: "en".to_string(),
            duration_ms: 12_000,
            has_video: true,
            status: MediaStatus::Ready,
            created_at: "2026-12-15T16:00:00Z".to_string(),
        }
    }

    #[test]
    fn migrations_are_idempotent() {
        let mut db = Database::open_in_memory().unwrap();
        db.run_migrations().unwrap();
        let items = db.list_media_items().unwrap();
        assert!(items.is_empty());
    }

    #[test]
    fn media_segments_tokens_and_takes_crud_cascade() {
        let mut db = Database::open_in_memory().unwrap();
        let id = Uuid::new_v4().hyphenated().to_string();
        db.upsert_media_item(&sample_media(&id, "Morning Dialogue"))
            .unwrap();

        let seg = NewSegment {
            start_ms: 500,
            end_ms: 2_300,
            text: "Could you pick it up on your way home?".to_string(),
            speaker_id: Some("A".to_string()),
            tokens: vec![NewWordToken {
                word: "Could".to_string(),
                normalized_word: "could".to_string(),
                start_ms: 500,
                end_ms: 750,
                confidence: 0.96,
            }],
        };

        db.replace_segments(&id, &[seg]).unwrap();
        let with_counts = db.list_media_items_with_counts().unwrap();
        assert_eq!(with_counts.len(), 1);
        assert_eq!(with_counts[0].1, 1);

        let segments = db.list_segments(&id).unwrap();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "Could you pick it up on your way home?");

        let tokens = db.list_word_tokens(segments[0].id).unwrap();
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].normalized_word, "could");

        let take_id = db
            .insert_take(&NewTake {
                segment_id: segments[0].id,
                audio_path: "takes/take_1.wav",
                duration_ms: 1_750,
                intonation_score: 88.5,
                rhythm_score: 91.0,
                pace_ratio: 0.97,
                whisper_transcript: Some("could you pick it up on your way home"),
                created_at: "2026-12-15T16:05:00Z",
            })
            .unwrap();
        assert!(take_id > 0);
        assert_eq!(db.list_takes(segments[0].id).unwrap().len(), 1);

        db.delete_media_item(&id).unwrap();
        assert!(db.list_media_items().unwrap().is_empty());
        assert!(db.list_segments(&id).unwrap().is_empty());
        assert!(db.list_takes(segments[0].id).unwrap().is_empty());
    }

    #[test]
    fn parameterized_queries_prevent_sql_injection() {
        let db = Database::open_in_memory().unwrap();
        let id = Uuid::new_v4().hyphenated().to_string();
        let malicious = "'; DROP TABLE media_items; --";
        db.upsert_media_item(&sample_media(&id, malicious)).unwrap();

        let items = db.list_media_items().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, malicious);
    }

    #[test]
    fn settings_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.get_setting("ui_lang").unwrap(), None);
        db.set_setting("ui_lang", "\"en\"").unwrap();
        assert_eq!(
            db.get_setting("ui_lang").unwrap().as_deref(),
            Some("\"en\"")
        );
    }

    #[test]
    fn segment_take_summaries_and_delete_take() {
        let mut db = Database::open_in_memory().unwrap();
        let id = Uuid::new_v4().hyphenated().to_string();
        db.upsert_media_item(&sample_media(&id, "Summary Test"))
            .unwrap();
        db.replace_segments(
            &id,
            &[NewSegment {
                start_ms: 0,
                end_ms: 2_000,
                text: "Testing take summaries.".to_string(),
                speaker_id: None,
                tokens: Vec::new(),
            }],
        )
        .unwrap();
        let seg_id = db.list_segments(&id).unwrap()[0].id;

        let t1 = db
            .insert_take(&NewTake {
                segment_id: seg_id,
                audio_path: "t1.wav",
                duration_ms: 1_900,
                intonation_score: 60.0,
                rhythm_score: 70.0,
                pace_ratio: 1.0,
                whisper_transcript: None,
                created_at: "2026-12-24T12:00:00Z",
            })
            .unwrap();
        let t2 = db
            .insert_take(&NewTake {
                segment_id: seg_id,
                audio_path: "t2.wav",
                duration_ms: 1_950,
                intonation_score: 80.0,
                rhythm_score: 90.0,
                pace_ratio: 0.98,
                whisper_transcript: None,
                created_at: "2026-12-24T12:01:00Z",
            })
            .unwrap();

        let summaries = db.list_segment_take_summaries(&id).unwrap();
        let (count, best) = summaries.get(&seg_id).copied().unwrap();
        assert_eq!(count, 2);
        assert!((best - 85.0).abs() < 0.1);

        db.delete_take(t2).unwrap();
        let summaries_after = db.list_segment_take_summaries(&id).unwrap();
        let (count2, best2) = summaries_after.get(&seg_id).copied().unwrap();
        assert_eq!(count2, 1);
        assert!((best2 - 65.0).abs() < 0.1);

        db.delete_take(t1).unwrap();
        assert!(db.list_segment_take_summaries(&id).unwrap().is_empty());
    }

    #[test]
    fn translation_cache_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let key = "dict:v1:en:ru:reward";
        assert_eq!(db.get_cached_translation(key).unwrap(), None);
        db.put_cached_translation(
            key,
            "google_gtx",
            "{\"translation\":\"награда\"}",
            "2026-12-24T12:00:00Z",
        )
        .unwrap();
        assert_eq!(
            db.get_cached_translation(key).unwrap().as_deref(),
            Some("{\"translation\":\"награда\"}")
        );
        db.put_cached_translation(
            key,
            "mymemory",
            "{\"translation\":\"вознаграждение\"}",
            "2026-12-24T12:05:00Z",
        )
        .unwrap();
        assert_eq!(
            db.get_cached_translation(key).unwrap().as_deref(),
            Some("{\"translation\":\"вознаграждение\"}")
        );
    }

    #[test]
    fn merge_segment_with_next_combines_text_tokens_and_reindexes() {
        let mut db = Database::open_in_memory().unwrap();
        let id = Uuid::new_v4().hyphenated().to_string();
        db.upsert_media_item(&sample_media(&id, "Merge Test"))
            .unwrap();
        db.replace_segments(
            &id,
            &[
                NewSegment {
                    start_ms: 8_899,
                    end_ms: 12_330,
                    text: "So a common question is to ask,".to_string(),
                    speaker_id: None,
                    tokens: vec![NewWordToken {
                        word: "ask,".to_string(),
                        normalized_word: "ask".to_string(),
                        start_ms: 11_500,
                        end_ms: 12_330,
                        confidence: 1.0,
                    }],
                },
                NewSegment {
                    start_ms: 12_340,
                    end_ms: 15_189,
                    text: "what would you do?".to_string(),
                    speaker_id: None,
                    tokens: vec![NewWordToken {
                        word: "what".to_string(),
                        normalized_word: "what".to_string(),
                        start_ms: 12_340,
                        end_ms: 12_539,
                        confidence: 1.0,
                    }],
                },
                NewSegment {
                    start_ms: 15_199,
                    end_ms: 18_000,
                    text: "Third sentence.".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
            ],
        )
        .unwrap();

        let first_id = db.list_segments(&id).unwrap()[0].id;
        db.insert_take(&NewTake {
            segment_id: first_id,
            audio_path: "t.wav",
            duration_ms: 3_000,
            intonation_score: 80.0,
            rhythm_score: 75.0,
            pace_ratio: 1.0,
            whisper_transcript: None,
            created_at: "2026-12-24T13:00:00Z",
        })
        .unwrap();

        let paths = db.list_take_paths_for_media(&id).unwrap();
        assert_eq!(paths, vec!["t.wav".to_string()]);

        assert!(db.merge_segment_with_next(&id, 0).unwrap());
        let segs = db.list_segments(&id).unwrap();
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].seq_index, 0);
        assert_eq!(segs[0].start_ms, 8_899);
        assert_eq!(segs[0].end_ms, 15_189);
        assert_eq!(
            segs[0].text,
            "So a common question is to ask, what would you do?"
        );
        assert_eq!(segs[1].seq_index, 1);
        assert_eq!(segs[1].text, "Third sentence.");

        let toks = db.list_word_tokens(segs[0].id).unwrap();
        assert_eq!(toks.len(), 2);
        assert_eq!(toks[0].word, "ask,");
        assert_eq!(toks[0].token_index, 0);
        assert_eq!(toks[1].word, "what");
        assert_eq!(toks[1].token_index, 1);

        assert_eq!(db.list_takes(segs[0].id).unwrap().len(), 1);
        assert!(db.merge_segment_with_next(&id, 0).unwrap());
        assert!(!db.merge_segment_with_next(&id, 0).unwrap());
    }

    #[test]
    fn auto_merge_comma_fragments_merges_three_part_sentence_safely() {
        let mut db = Database::open_in_memory().unwrap();
        let id = Uuid::new_v4().hyphenated().to_string();
        db.upsert_media_item(&sample_media(&id, "Auto Merge Test"))
            .unwrap();
        db.replace_segments(
            &id,
            &[
                NewSegment {
                    start_ms: 21_219,
                    end_ms: 22_260,
                    text: "You know you can fail.".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 22_260,
                    end_ms: 24_459,
                    text: "You can start the business and lose money,".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 24_459,
                    end_ms: 26_180,
                    text: "ask the girl out and get rejected,".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 26_180,
                    end_ms: 27_459,
                    text: "move cities and hate it.".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 27_500,
                    end_ms: 29_000,
                    text: "First half,".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 29_050,
                    end_ms: 30_500,
                    text: "second half with take.".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 546_080,
                    end_ms: 548_300,
                    text: "To have your performance be a part of who you are,".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 548_300,
                    end_ms: 549_480,
                    text: "but not all of who you are,".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 549_480,
                    end_ms: 552_570,
                    text: "to have your confidence be built aside".to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
                NewSegment {
                    start_ms: 553_120,
                    end_ms: 558_500,
                    text:
                        "from what it is that you do not wrapped up and woven in with what you do."
                            .to_string(),
                    speaker_id: None,
                    tokens: Vec::new(),
                },
            ],
        )
        .unwrap();

        let initial = db.list_segments(&id).unwrap();
        // Attach take to segment #5 ("You know you can fail.") and last segment ("second half with take.").
        db.insert_take(&NewTake {
            segment_id: initial[0].id,
            audio_path: "t0.wav",
            duration_ms: 1_000,
            intonation_score: 78.0,
            rhythm_score: 85.0,
            pace_ratio: 0.97,
            whisper_transcript: None,
            created_at: "2026-12-24T13:20:00Z",
        })
        .unwrap();
        db.insert_take(&NewTake {
            segment_id: initial[5].id,
            audio_path: "t5.wav",
            duration_ms: 1_400,
            intonation_score: 80.0,
            rhythm_score: 80.0,
            pace_ratio: 1.0,
            whisper_transcript: None,
            created_at: "2026-12-24T13:21:00Z",
        })
        .unwrap();

        let merged_count = db.auto_merge_comma_fragments(&id).unwrap();
        assert_eq!(merged_count, 5);

        let after = db.list_segments(&id).unwrap();
        assert_eq!(after.len(), 5);
        assert_eq!(after[0].text, "You know you can fail.");
        assert_eq!(db.list_takes(after[0].id).unwrap().len(), 1);
        assert_eq!(
            after[1].text,
            "You can start the business and lose money, ask the girl out and get rejected, move cities and hate it."
        );
        // Pair where second half already has a take must NOT be auto-merged.
        assert_eq!(after[2].text, "First half,");
        assert_eq!(after[3].text, "second half with take.");
        assert_eq!(db.list_takes(after[3].id).unwrap().len(), 1);
        // Long 4-part >22-word sentence merges completely into one phrase.
        assert_eq!(
            after[4].text,
            "To have your performance be a part of who you are, but not all of who you are, to have your confidence be built aside from what it is that you do not wrapped up and woven in with what you do."
        );
    }
}

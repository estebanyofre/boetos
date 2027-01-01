//! Cross-chat retrieval over the existing FTS index and optional local vectors.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::{MessageRole, RepositoryError, split_images};

use super::{SqliteRepository, storage};

pub const DIMENSIONS: usize = 256;
pub type Vector = [f32; DIMENSIONS];
const HITS: usize = 4;
const VECTOR_MIN: f32 = 0.18;
const EXCERPT: usize = 480;

/// Untrusted text with its original message identity and provenance.
#[derive(Clone, Debug, Serialize)]
pub struct ChatRecall {
    pub conversation_id: String,
    pub title: String,
    pub message_id: String,
    pub created_at: Option<String>,
    pub role: MessageRole,
    pub external: bool,
    pub external_urls: Vec<String>,
    pub excerpt: String,
}

const ELIGIBLE: &str = "c.memory_excluded = 0 AND m.status = 'complete'
    AND m.role IN ('user', 'assistant')
    AND instr(m.content, '```boetos-chat-memory') = 0
    AND (m.reply_to IS NULL OR NOT EXISTS (
        SELECT 1 FROM message newer WHERE newer.reply_to = m.reply_to
        AND newer.status = 'complete' AND newer.ordinal > m.ordinal
    ))";
const SOURCE: &str = "SELECT c.id, c.title, m.id, m.created_at, m.role, m.content";

/// Reads one search row. Only a human message without an attachment has a known
/// author; assistant text may contain untracked external input and stays marked.
fn hit(row: &Row<'_>) -> rusqlite::Result<ChatRecall> {
    let assistant = row.get::<_, String>(4)? == "assistant";
    let content: String = row.get(5)?;
    let (text, attachments) = split_images(&content);
    let external_urls = if assistant {
        content
            .lines()
            .skip_while(|line| *line != crate::SOURCES_FENCE)
            .nth(1)
            .and_then(|json| serde_json::from_str::<Vec<String>>(json).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(ChatRecall {
        conversation_id: row.get(0)?,
        title: row.get(1)?,
        message_id: row.get(2)?,
        created_at: row.get(3)?,
        role: if assistant {
            MessageRole::Assistant
        } else {
            MessageRole::User
        },
        external: assistant || !attachments.is_empty(),
        external_urls,
        excerpt: text.chars().take(EXCERPT).collect(),
    })
}

/// Extracts up to 12 distinct substantial terms for FTS, dropping Spanish and
/// English question words so requests such as “what did I say?” do not match.
fn literal_query(text: &str) -> String {
    const COMMON: &[&str] = &[
        "about",
        "and",
        "aquella",
        "aquel",
        "chat",
        "chats",
        "como",
        "cómo",
        "cual",
        "cuál",
        "cuando",
        "cuándo",
        "dame",
        "del",
        "dicho",
        "did",
        "dije",
        "dime",
        "dónde",
        "donde",
        "era",
        "esta",
        "este",
        "for",
        "from",
        "había",
        "habíamos",
        "have",
        "know",
        "months",
        "para",
        "pasado",
        "please",
        "por",
        "que",
        "qué",
        "recall",
        "recordás",
        "recuerda",
        "recuerdas",
        "remember",
        "said",
        "sobre",
        "tell",
        "that",
        "the",
        "this",
        "told",
        "was",
        "were",
        "what",
        "when",
        "where",
        "which",
        "with",
        "would",
        "you",
        "your",
    ];
    let mut seen = HashSet::new();
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|term| term.chars().count() >= 3 && !COMMON.contains(&term.as_str()))
        .filter(|term| seen.insert(term.clone()))
        .take(12)
        .map(|term| format!("\"{term}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Returns FTS matches with exact terms ranked by BM25, or propagates index
/// errors to the caller that can rebuild and retry. `chat` is omitted entirely.
fn lexical(db: &Connection, query: &str, chat: &str) -> Result<Vec<ChatRecall>, RepositoryError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    db.prepare_cached(&format!(
        "{SOURCE}, snippet(message_fts, 0, '', '', ' … ', 64) FROM message_fts
         JOIN message_search_key k ON k.rowid = message_fts.rowid
         JOIN message m ON m.id = k.message_id JOIN conversation c ON c.id = m.conversation_id
         WHERE message_fts MATCH ? AND c.id != ? AND {ELIGIBLE}
         ORDER BY bm25(message_fts), m.created_at DESC, m.id LIMIT {HITS}"
    ))
    .map_err(storage)?
    .query_map(params![query, chat], |row| {
        let mut source = hit(row)?;
        let excerpt: String = row.get(6)?;
        source.excerpt = excerpt.chars().take(EXCERPT).collect();
        Ok(source)
    })
    .map_err(storage)?
    .collect::<rusqlite::Result<_>>()
    .map_err(storage)
}

/// Returns top cosine matches (vectors are normalized), leaving time for
/// SQLite to return their source rows. Invalid blobs cannot become matches.
fn semantic(
    db: &Connection,
    vector: &Vector,
    chat: &str,
    deadline: Instant,
) -> Result<Vec<ChatRecall>, RepositoryError> {
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT m.id, e.vector FROM chat_embedding e
         JOIN message m ON m.id = e.message_id JOIN conversation c ON c.id = m.conversation_id
         WHERE c.id != ? AND {ELIGIBLE}"
        ))
        .map_err(storage)?;
    let mut rows = statement.query([chat]).map_err(storage)?;
    let mut best = Vec::<(f32, String)>::with_capacity(HITS + 1);
    while Instant::now() < deadline {
        let Some(row) = rows.next().map_err(storage)? else {
            break;
        };
        let bytes: Vec<u8> = row.get(1).map_err(storage)?;
        let Ok(bytes) = <[u8; DIMENSIONS * 4]>::try_from(bytes) else {
            continue;
        };
        let score: f32 = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(vector)
            .map(|(part, value)| f32::from_le_bytes(*part) * value)
            .sum();
        if (VECTOR_MIN..=1.001).contains(&score) {
            best.push((score, row.get(0).map_err(storage)?));
            best.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            best.truncate(HITS);
        }
    }
    let mut load = db
        .prepare_cached(&format!(
            "{SOURCE} FROM message m JOIN conversation c ON c.id = m.conversation_id WHERE m.id = ?"
        ))
        .map_err(storage)?;
    best.into_iter()
        .map(|(_, id)| load.query_row([id], hit).map_err(storage))
        .collect()
}

impl SqliteRepository {
    /// Compares the existing FTS index with its external content and rebuilds it
    /// from message rows if SQLite reports a mismatch. Propagates write failures.
    pub async fn repair_chat_search(&self) -> Result<(), RepositoryError> {
        self.write(|db| {
            if db
                .execute(
                    "INSERT INTO message_fts(message_fts, rank) VALUES ('integrity-check', 1)",
                    [],
                )
                .is_err()
            {
                db.execute(
                    "INSERT INTO message_fts(message_fts) VALUES ('rebuild')",
                    [],
                )
                .map_err(storage)?;
            }
            Ok(())
        })
        .await
    }

    /// Searches complete past messages in other eligible chats. Matches FTS
    /// terms and optionally blends a normalized query vector; storage errors
    /// are propagated. An index error triggers one repair from the source rows.
    pub async fn recall_chats(
        &self,
        text: &str,
        chat: String,
        vector: Option<Vector>,
        deadline: Instant,
    ) -> Result<Vec<ChatRecall>, RepositoryError> {
        let query = literal_query(&text.chars().take(500).collect::<String>());
        let read = || {
            let query = query.clone();
            let chat = chat.clone();
            self.read(move |db| {
                let excluded = db
                    .query_row(
                        "SELECT memory_excluded FROM conversation WHERE id = ?",
                        [&chat],
                        |row| row.get::<_, bool>(0),
                    )
                    .optional()
                    .map_err(storage)?;
                if excluded != Some(false) {
                    return Ok(Vec::new());
                }
                let words = lexical(db, &query, &chat)?;
                // Leave room to load source rows and return existing FTS
                // matches, even when only part of the vector index fits.
                let scan_end = deadline
                    .checked_sub(Duration::from_millis(7))
                    .unwrap_or(deadline);
                let meaning = vector
                    .as_ref()
                    .and_then(|vector| semantic(db, vector, &chat, scan_end).ok())
                    .unwrap_or_default();
                let mut seen = HashSet::new();
                let mut meaning = meaning.into_iter().map(Some).chain(std::iter::repeat(None));
                let mut words = words.into_iter().map(Some).chain(std::iter::repeat(None));
                Ok((0..HITS)
                    .flat_map(|_| [meaning.next().flatten(), words.next().flatten()])
                    .flatten()
                    .filter(|item| seen.insert(item.message_id.clone()))
                    .take(HITS)
                    .collect())
            })
        };
        match read().await {
            Ok(found) => Ok(found),
            Err(_) if Instant::now() < deadline => {
                self.repair_chat_search().await?;
                read().await
            }
            Err(error) => Err(error),
        }
    }

    /// Returns up to 32 messages missing a vector, with the most recent first so
    /// the index becomes useful while catching up. A broken blob is requeued.
    pub async fn pending_chat_embeddings(&self) -> Result<Vec<ChatRecall>, RepositoryError> {
        self.read(|db| {
            db.prepare_cached(&format!(
                "{SOURCE} FROM message m JOIN conversation c ON c.id = m.conversation_id
                 LEFT JOIN chat_embedding e ON e.message_id = m.id
                 WHERE (e.message_id IS NULL OR length(e.vector) != {}) AND {ELIGIBLE}
                 ORDER BY m.created_at DESC, m.id LIMIT 32",
                DIMENSIONS * 4
            ))
            .map_err(storage)?
            .query_map([], hit)
            .map_err(storage)?
            .collect::<rusqlite::Result<_>>()
            .map_err(storage)
        })
        .await
    }

    /// Stores one computed batch (zero vectors mark empty/unsupported text).
    /// Checks the live source and privacy flag in the same write transaction.
    pub async fn save_chat_embeddings(
        &self,
        rows: Vec<(String, Vector)>,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            let mut statement = db
                .prepare_cached(&format!(
                    "INSERT OR REPLACE INTO chat_embedding(message_id, vector)
                 SELECT m.id, ?2 FROM message m JOIN conversation c ON c.id = m.conversation_id
                 WHERE m.id = ?1 AND {ELIGIBLE}"
                ))
                .map_err(storage)?;
            for (id, vector) in rows {
                let bytes: Vec<u8> = vector.into_iter().flat_map(f32::to_le_bytes).collect();
                statement.execute(params![id, bytes]).map_err(storage)?;
            }
            Ok(())
        })
        .await
    }

    /// Sets whether `chat` participates in cross-chat retrieval, returning
    /// `NotFound` if deleted; exclusion also drops vectors in the transaction.
    pub async fn set_chat_memory_excluded(
        &self,
        chat: String,
        excluded: bool,
    ) -> Result<(), RepositoryError> {
        self.write(move |db| {
            if db
                .execute(
                    "UPDATE conversation SET memory_excluded = ? WHERE id = ?",
                    params![excluded, chat],
                )
                .map_err(storage)?
                == 0
            {
                return Err(RepositoryError::NotFound);
            }
            Ok(())
        })
        .await
    }

    /// Returns the exclusion flag and the latest extractive digest if saved.
    /// A missing chat returns `NotFound`.
    pub async fn chat_memory_status(
        &self,
        chat: String,
    ) -> Result<(bool, Option<String>), RepositoryError> {
        self.read(move |db| {
            db.query_row(
                "SELECT c.memory_excluded, s.content FROM conversation c
                 LEFT JOIN chat_summary s ON s.conversation_id = c.id WHERE c.id = ?",
                [chat],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(storage)?
            .ok_or(RepositoryError::NotFound)
        })
        .await
    }

    /// Builds a bounded extractive digest of complete human messages before
    /// `before` (exclusive), preserving the start and the newest omitted turns.
    /// Stores the exact digest used so it can be inspected offline.
    pub async fn summarize_chat(
        &self,
        chat: String,
        before: u32,
    ) -> Result<Option<String>, RepositoryError> {
        if before <= 1 {
            return Ok(None);
        }
        self.write(move |db| {
            if let Some(summary) = db.query_row(
                "SELECT content FROM chat_summary WHERE conversation_id = ? AND through_ordinal = ?",
                params![chat, before - 1], |row| row.get(0),
            ).optional().map_err(storage)? {
                return Ok(Some(summary));
            }
            let mut statement = db.prepare_cached(
                "SELECT content FROM (
                   SELECT content, ordinal FROM (
                     SELECT content, ordinal FROM message WHERE conversation_id = ?1
                     AND ordinal < ?2 AND role = 'user' ORDER BY ordinal LIMIT 5
                   ) UNION SELECT content, ordinal FROM (
                     SELECT content, ordinal FROM message WHERE conversation_id = ?1
                     AND ordinal < ?2 AND role = 'user' ORDER BY ordinal DESC LIMIT 4
                   )
                 ) ORDER BY ordinal"
            ).map_err(storage)?;
            let snippets = statement.query_map(params![chat, before], |row| {
                let text: String = row.get(0)?;
                Ok(split_images(&text).0.chars().take(280).collect::<String>())
            }).map_err(storage)?.collect::<rusqlite::Result<Vec<_>>>().map_err(storage)?;
            if snippets.is_empty() {
                return Ok(None);
            }
            let content = snippets.join("\n\n");
            db.execute(
                "INSERT INTO chat_summary(conversation_id, through_ordinal, content) VALUES (?, ?, ?)
                 ON CONFLICT(conversation_id) DO UPDATE SET
                   through_ordinal=excluded.through_ordinal,content=excluded.content",
                params![chat, before - 1, content],
            ).map_err(storage)?;
            Ok(Some(content))
        }).await
    }
}

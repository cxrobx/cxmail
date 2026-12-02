//! Trigger-maintained email/attachment chunks and exact cosine retrieval.
use super::search::{SearchFilters, SearchResult};
use crate::error::AppError;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashMap;

pub const CHUNK_CHARS: usize = 1_600;
pub const MAX_CHUNKS: usize = 64;

/// The blank characters a chunk may not consist of. `chunks()` and the
/// backfill SELECT must agree on this set: SQLite's `trim()` strips only
/// spaces, so a newline-only body passed the SELECT, chunked to nothing, and
/// was re-selected on every pass, forever (T257). Spelled once, used by both.
const BLANK: &[char] = &[' ', '\t', '\n', '\r', '\u{0B}', '\u{0C}', '\u{A0}'];
const BLANK_SQL: &str = "' '||char(9,10,13,11,12,160)";

fn is_blank(s: &str) -> bool {
    s.trim_matches(BLANK).is_empty()
}

#[derive(Debug, Clone, Serialize)]
pub struct KnowledgeHit {
    pub result: SearchResult,
    pub source: String,
    pub text: String,
    pub semantic: bool,
}
#[derive(Debug, Clone)]
pub struct PendingChunk {
    pub id: i64,
    pub message_id: i64,
    pub text: String,
    pub from_email: String,
    pub subject: String,
    pub date: String,
}

pub(crate) fn create_tables(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS knowledge_chunks(
        id INTEGER PRIMARY KEY, message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        source TEXT NOT NULL, chunk_index INTEGER NOT NULL, text TEXT NOT NULL,
        embedding TEXT, embedding_key TEXT, UNIQUE(message_id,source,chunk_index)
    );
    CREATE INDEX IF NOT EXISTS idx_knowledge_message ON knowledge_chunks(message_id);
    CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts USING fts5(text, tokenize='porter unicode61 remove_diacritics 2');
    CREATE TRIGGER IF NOT EXISTS knowledge_ai AFTER INSERT ON knowledge_chunks BEGIN
      INSERT INTO knowledge_fts(rowid,text) VALUES(new.id,new.text); END;
    CREATE TRIGGER IF NOT EXISTS knowledge_ad AFTER DELETE ON knowledge_chunks BEGIN
      DELETE FROM knowledge_fts WHERE rowid=old.id; END;
    CREATE TRIGGER IF NOT EXISTS knowledge_au AFTER UPDATE OF text ON knowledge_chunks BEGIN
      UPDATE knowledge_fts SET text=new.text WHERE rowid=new.id; END;
    CREATE TRIGGER IF NOT EXISTS knowledge_body_ad AFTER DELETE ON message_bodies BEGIN
      DELETE FROM knowledge_chunks WHERE source='Email' AND message_id IN
        (SELECT id FROM messages WHERE account_id=old.account_id AND folder_name=old.folder_name AND uid=old.uid); END;
    CREATE TRIGGER IF NOT EXISTS knowledge_body_au AFTER UPDATE OF plain_text ON message_bodies BEGIN
      DELETE FROM knowledge_chunks WHERE source='Email' AND message_id IN
        (SELECT id FROM messages WHERE account_id=new.account_id AND folder_name=new.folder_name AND uid=new.uid)
        AND COALESCE(old.plain_text,'')<>COALESCE(new.plain_text,''); END;")
}

pub fn chunks(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().take(CHUNK_CHARS * MAX_CHUNKS).collect();
    chars
        .chunks(CHUNK_CHARS)
        .map(|x| x.iter().collect::<String>())
        .filter(|s| !is_blank(s))
        .collect()
}

/// Disposable binary copies avoid parsing JSON on each query. Old helpers
/// can still read and update the JSON; their writes invalidate packed copies.
pub(crate) fn create_vector_cache(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS knowledge_vectors (
            chunk_id INTEGER PRIMARY KEY REFERENCES knowledge_chunks(id) ON DELETE CASCADE,
            vector BLOB NOT NULL
        );
        CREATE TRIGGER IF NOT EXISTS knowledge_vector_invalidate AFTER UPDATE OF embedding, embedding_key ON knowledge_chunks
        WHEN old.embedding IS NOT new.embedding OR old.embedding_key IS NOT new.embedding_key BEGIN
            DELETE FROM knowledge_vectors WHERE chunk_id = old.id;
        END;
        CREATE TRIGGER IF NOT EXISTS knowledge_vector_delete AFTER DELETE ON knowledge_chunks BEGIN
            DELETE FROM knowledge_vectors WHERE chunk_id = old.id;
        END;",
    )
}

fn has_vector_cache(c: &Connection) -> rusqlite::Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='knowledge_vectors')",
        [],
        |r| r.get(0),
    )
}

fn pack_vector(vector: &[f32]) -> Vec<u8> {
    vector
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// Repack existing vectors locally without model calls. The empty blob marks
/// malformed legacy data so a bad row can't block the rest of the backfill.
pub fn repack_vectors(c: &Connection, key: &str, limit: usize) -> Result<usize, AppError> {
    if !has_vector_cache(c)? {
        return Ok(0);
    }
    // Read/pack first, then compare the original text on insert. This avoids
    // stale cache fills and a read-to-write upgrade during concurrent sync.
    let batch = {
        let mut stmt = c.prepare(&format!(
            "SELECT k.id,k.embedding {}
             AND k.embedding_key=?1 AND octet_length(k.embedding)>2
             AND NOT EXISTS(SELECT 1 FROM knowledge_vectors v WHERE v.chunk_id=k.id)
             ORDER BY k.id LIMIT ?2",
            eligible_sql()
        ))?;
        let rows = stmt
            .query_map(params![key, limit as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    if batch.is_empty() {
        return Ok(0);
    }
    let packed = batch
        .iter()
        .map(|(_, json)| {
            serde_json::from_str::<Vec<f32>>(json)
                .ok()
                .filter(|v| validate_vector(v).is_ok())
                .map_or_else(Vec::new, |v| pack_vector(&v))
        })
        .collect::<Vec<_>>();
    let tx = c.unchecked_transaction()?;
    {
        let mut insert = tx.prepare(&format!(
            "INSERT OR IGNORE INTO knowledge_vectors(chunk_id,vector)
             SELECT k.id,?1 {} AND k.id=?2 AND k.embedding_key=?3 AND k.embedding=?4",
            eligible_sql()
        ))?;
        for ((id, json), vector) in batch.iter().zip(packed) {
            insert.execute(params![vector, id, key, json])?;
        }
    }
    tx.commit()?;
    Ok(batch.len())
}

pub fn index_source(
    c: &Connection,
    message_id: i64,
    source: &str,
    text: &str,
) -> Result<(), AppError> {
    let parts = chunks(text);
    for (i, text) in parts.iter().enumerate() {
        c.execute("INSERT INTO knowledge_chunks(message_id,source,chunk_index,text) VALUES(?1,?2,?3,?4)
          ON CONFLICT(message_id,source,chunk_index) DO UPDATE SET text=excluded.text,
          embedding=CASE WHEN knowledge_chunks.text=excluded.text THEN knowledge_chunks.embedding ELSE NULL END,
          embedding_key=CASE WHEN knowledge_chunks.text=excluded.text THEN knowledge_chunks.embedding_key ELSE NULL END",
          params![message_id,source,i as i64,text])?;
    }
    c.execute(
        "DELETE FROM knowledge_chunks WHERE message_id=?1 AND source=?2 AND chunk_index>=?3",
        params![message_id, source, parts.len() as i64],
    )?;
    Ok(())
}

/// Bounded lazy backfill of cached bodies. Attachments are indexed when their
/// raw MIME bytes are next parsed or explicitly requested from the UI.
///
/// One transaction per batch: autocommitting every chunk insert made each a
/// separate commit while the caller held the app's DB mutex (gotcha #11).
/// Callers loop small batches and release the lock between them.
///
/// Returns how many selected rows actually left a chunk behind, not how many
/// were selected: callers loop until a batch comes back short, and a row that
/// chunks to nothing is selected again next time, so counting it as progress
/// is what let the loop spin.
pub fn backfill(c: &Connection, limit: usize) -> Result<usize, AppError> {
    let tx = c.unchecked_transaction()?;
    let batch = tx
        .prepare(&format!(
            "SELECT m.id,b.plain_text FROM messages m JOIN message_bodies b
      ON b.account_id=m.account_id AND b.folder_name=m.folder_name AND b.uid=m.uid
      WHERE length(trim(COALESCE(b.plain_text,''),{BLANK_SQL}))>0 AND NOT EXISTS
        (SELECT 1 FROM knowledge_chunks k WHERE k.message_id=m.id AND k.source='Email')
      ORDER BY m.id DESC LIMIT ?1"
        ))?
        .query_map([limit as i64], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut chunked = 0;
    for (id, text) in &batch {
        index_source(&tx, *id, "Email", text)?;
        if !chunks(text).is_empty() {
            chunked += 1;
        }
    }
    tx.commit()?;
    Ok(chunked)
}

/// Chunks of opted-in, visible accounts. `pending` and `progress` share it so
/// the Settings count can never disagree with what the indexer will pick up.
fn eligible_sql() -> String {
    format!(
        "FROM knowledge_chunks k JOIN messages m ON m.id=k.message_id
      JOIN intelligence_accounts i ON i.account_id=m.account_id
      WHERE i.semantic_search=1 AND {}",
        super::accounts::visible_in_aggregates_sql("m.account_id")
    )
}

pub fn pending(c: &Connection, key: &str, limit: usize) -> Result<Vec<PendingChunk>, AppError> {
    Ok(c.prepare(&format!("SELECT k.id,k.message_id,k.text,COALESCE(m.from_email,''),COALESCE(m.subject,''),m.date
      {} AND (k.embedding IS NULL OR COALESCE(k.embedding_key,'')<>?1)
      ORDER BY datetime(m.date) DESC,k.id LIMIT ?2", eligible_sql()))?
      .query_map(params![key,limit as i64],|r|Ok(PendingChunk{id:r.get(0)?,message_id:r.get(1)?,text:r.get(2)?,from_email:r.get(3)?,subject:r.get(4)?,date:r.get(5)?}))?
      .collect::<rusqlite::Result<Vec<_>>>()?)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct IndexProgress {
    /// Passages in accounts opted into meaning search.
    pub chunks: i64,
    /// Of those, searchable with the current endpoint and model.
    pub embedded: i64,
    /// Still to send. Withheld passages are done, so they count in neither.
    pub pending: i64,
}

pub fn progress(c: &Connection, key: &str) -> Result<IndexProgress, AppError> {
    Ok(c.query_row(
        &format!(
            "SELECT count(*),
              COALESCE(sum(k.embedding_key=?1 AND octet_length(k.embedding)>2),0),
              COALESCE(sum(k.embedding IS NULL OR COALESCE(k.embedding_key,'')<>?1),0) {}",
            eligible_sql()
        ),
        [key],
        |r| {
            Ok(IndexProgress {
                chunks: r.get(0)?,
                embedded: r.get(1)?,
                pending: r.get(2)?,
            })
        },
    )?)
}

/// Same index coverage, restricted to the companion's authoritative account
/// scope. Another account's vectors must not make this scope appear ready.
pub fn progress_in_accounts(c: &Connection, key: &str, ids: &[String]) -> Result<IndexProgress, AppError> {
    if ids.is_empty() { return Ok(IndexProgress::default()); }
    let placeholders=(2..ids.len()+2).map(|i|format!("?{i}")).collect::<Vec<_>>().join(",");
    let mut bind: Vec<&dyn rusqlite::types::ToSql> = vec![&key];
    for id in ids { bind.push(id); }
    Ok(c.query_row(&format!("SELECT count(*),
        COALESCE(sum(k.embedding_key=?1 AND octet_length(k.embedding)>2),0),
        COALESCE(sum(k.embedding IS NULL OR COALESCE(k.embedding_key,'')<>?1),0)
        FROM knowledge_chunks k JOIN messages m ON m.id=k.message_id
        JOIN intelligence_accounts i ON i.account_id=m.account_id
        WHERE i.semantic_search=1 AND m.account_id IN ({placeholders})"),bind.as_slice(),|r|Ok(IndexProgress {chunks:r.get(0)?,embedded:r.get(1)?,pending:r.get(2)?}))?)
}

pub fn save_embedding(
    c: &Connection,
    chunk: &PendingChunk,
    key: &str,
    vector: &[f32],
) -> Result<bool, AppError> {
    validate_vector(vector)?;
    let json = serde_json::to_string(vector).map_err(|e| AppError::General(e.to_string()))?;
    let cached = has_vector_cache(c)?;
    let changed = c.execute(
        "UPDATE knowledge_chunks SET embedding=?1,embedding_key=?2 WHERE id=?3 AND text=?4
      AND EXISTS(SELECT 1 FROM intelligence_accounts i JOIN messages m ON m.account_id=i.account_id
                 WHERE m.id=knowledge_chunks.message_id AND i.semantic_search=1)",
        params![json, key, chunk.id, chunk.text],
    )? == 1;
    if changed && cached {
        // Compare with the current row in case an older helper concurrently
        // changed or removed the source after the UPDATE.
        c.execute(
            "INSERT OR REPLACE INTO knowledge_vectors(chunk_id,vector)
             SELECT id,?1 FROM knowledge_chunks WHERE id=?2 AND embedding_key=?3 AND embedding=?4",
            params![pack_vector(vector), chunk.id, key, json],
        )?;
    }
    Ok(changed)
}

pub fn validate_vector(v: &[f32]) -> Result<(), AppError> {
    if v.is_empty()
        || v.len() > 8192
        || v.iter().any(|x| !x.is_finite())
        || v.iter().all(|x| *x == 0.0)
    {
        return Err(AppError::AiService("Invalid embedding vector".into()));
    }
    Ok(())
}

/// Page one chronological union, so document-only hits neither disappear on
/// load-more nor displace keyword rows before OFFSET is applied.
pub fn lexical_search(
    c: &Connection,
    f: &SearchFilters,
    limit: u32,
    offset: u32,
    prefix: bool,
) -> Result<Vec<SearchResult>, AppError> {
    if f.account_ids.as_ref().is_some_and(|ids| ids.is_empty()) || limit == 0 {
        return Ok(Vec::new());
    }
    let Some(doc_expr) = f
        .keywords
        .as_deref()
        .and_then(|s| super::search::build_match_expr(s, prefix))
    else {
        return super::search::search(c, f, limit, offset, prefix);
    };
    let classic_expr = match &f.filename {
        Some(name) => format!(
            "{{attachment_names}}: \"{}\"* AND ({doc_expr})",
            name.replace('"', "\"\"")
        ),
        None => doc_expr.clone(),
    };
    let (mut conditions, mut bind, idx) = super::search::metadata_predicates(f, 1);
    let classic = idx;
    let document = idx + 1;
    let limit_idx = idx + 2;
    let offset_idx = idx + 3;
    bind.push(Box::new(classic_expr));
    bind.push(Box::new(doc_expr));
    bind.push(Box::new(limit));
    bind.push(Box::new(offset));
    conditions.push(format!("m.id IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?{classic} UNION SELECT k.message_id FROM knowledge_chunks k JOIN knowledge_fts ON knowledge_fts.rowid=k.id WHERE knowledge_fts MATCH ?{document})"));
    let sql=format!("SELECT m.account_id,m.folder_name,m.uid,m.subject,m.from_name,m.from_email,m.date,m.is_read,m.has_attachments,
      COALESCE((SELECT k.source||': '||substr(k.text,1,220) FROM knowledge_chunks k JOIN knowledge_fts ON knowledge_fts.rowid=k.id WHERE k.message_id=m.id AND k.source<>'Email' AND knowledge_fts MATCH ?{document} ORDER BY k.chunk_index LIMIT 1),
      (SELECT snippet(messages_fts,-1,'{hs}','{he}',' … ',12) FROM messages_fts WHERE rowid=m.id AND messages_fts MATCH ?{classic}),m.snippet,'')
      FROM messages m WHERE {} ORDER BY datetime(m.date) DESC,m.id DESC LIMIT ?{limit_idx} OFFSET ?{offset_idx}",conditions.join(" AND "),hs=super::search::HIGHLIGHT_START,he=super::search::HIGHLIGHT_END);
    let bound: Vec<&dyn rusqlite::types::ToSql> = bind.iter().map(|p| p.as_ref()).collect();
    Ok(c.prepare(&sql)?
        .query_map(bound.as_slice(), |r| {
            Ok(SearchResult {
                account_id: r.get(0)?,
                folder_name: r.get(1)?,
                uid: r.get(2)?,
                subject: r.get(3)?,
                from_name: r.get(4)?,
                from_email: r.get(5)?,
                date: r.get(6)?,
                is_read: r.get(7)?,
                has_attachments: r.get(8)?,
                snippet: super::search::clean_snippet_display(&r.get::<_, String>(9)?),
                score: 0.0,
                semantic_match: false,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}
pub fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    if a.len() != b.len() || validate_vector(a).is_err() {
        return None;
    }
    score_vector(a, squared_norm(a), b.iter().copied())
}

fn squared_norm(vector: &[f32]) -> f64 {
    vector.iter().map(|&x| f64::from(x).powi(2)).sum()
}

fn score_vector(query: &[f32], query_norm: f64, values: impl Iterator<Item = f32>) -> Option<f32> {
    let (mut dot, mut norm) = (0f64, 0f64);
    for (&x, y) in query.iter().zip(values) {
        dot += f64::from(x) * f64::from(y);
        norm += f64::from(y).powi(2);
    }
    (norm.is_finite() && norm > 0.0).then(|| (dot / (query_norm * norm).sqrt()) as f32)
}

fn score_stored_vector(
    query: &[f32],
    norm: f64,
    stored: rusqlite::types::ValueRef<'_>,
) -> Option<f32> {
    use rusqlite::types::ValueRef;
    match stored {
        ValueRef::Blob(bytes) if bytes.len() == query.len() * 4 => score_vector(
            query,
            norm,
            bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        ),
        ValueRef::Text(json) => {
            let vector = serde_json::from_slice::<Vec<f32>>(json).ok()?;
            if vector.len() != query.len() {
                return None;
            }
            score_vector(query, norm, vector.into_iter())
        }
        _ => None,
    }
}

pub fn retrieve(
    c: &Connection,
    f: &SearchFilters,
    vector: Option<(&str, &[f32])>,
    limit: usize,
) -> Result<Vec<KnowledgeHit>, AppError> {
    retrieve_ordered(
        c,
        f,
        vector.map(|(key, query)| (key, query, 0.35)),
        limit,
        false,
    )
}

pub fn ranked_documents(
    c: &Connection,
    f: &SearchFilters,
    limit: usize,
) -> Result<Vec<KnowledgeHit>, AppError> {
    retrieve_ordered(c, f, None, limit, true)
}

pub fn retrieve_semantic(
    c: &Connection,
    f: &SearchFilters,
    key: &str,
    query: &[f32],
    minimum: f32,
    limit: usize,
) -> Result<Vec<KnowledgeHit>, AppError> {
    retrieve_ordered(c, f, Some((key, query, minimum.max(0.35))), limit, false)
}

/// An empty filtered vector scope can settle without a model request.
pub fn has_semantic_candidates(
    c: &Connection,
    filters: &SearchFilters,
    key: &str,
) -> Result<bool, AppError> {
    if filters
        .account_ids
        .as_ref()
        .is_some_and(|ids| ids.is_empty())
    {
        return Ok(false);
    }
    let (mut predicates, mut bind, next) = super::search::metadata_predicates(filters, 1);
    predicates.push(semantic_predicate(next));
    predicates.push("octet_length(k.embedding)>2".into());
    bind.push(Box::new(key.to_owned()));
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM knowledge_chunks k JOIN messages m ON m.id=k.message_id WHERE {})",
        predicates.join(" AND ")
    );
    let bind = bind.iter().map(|value| value.as_ref()).collect::<Vec<_>>();
    Ok(c.query_row(&sql, bind.as_slice(), |row| row.get(0))?)
}

fn semantic_predicate(index: usize) -> String {
    format!("k.embedding_key=?{index} AND k.embedding IS NOT NULL AND EXISTS(SELECT 1 FROM intelligence_accounts i WHERE i.account_id=m.account_id AND i.semantic_search=1)")
}

fn compare_hits(a: &KnowledgeHit, b: &KnowledgeHit) -> std::cmp::Ordering {
    a.result
        .score
        .total_cmp(&b.result.score)
        .then_with(|| b.result.date.cmp(&a.result.date))
        .then_with(|| a.result.account_id.cmp(&b.result.account_id))
        .then_with(|| a.result.folder_name.cmp(&b.result.folder_name))
        .then_with(|| a.result.uid.cmp(&b.result.uid))
}

fn retrieve_ordered(
    c: &Connection,
    f: &SearchFilters,
    vector: Option<(&str, &[f32], f32)>,
    limit: usize,
    relevance: bool,
) -> Result<Vec<KnowledgeHit>, AppError> {
    if limit == 0 || f.account_ids.as_ref().is_some_and(|ids| ids.is_empty()) {
        return Ok(Vec::new());
    }
    let (mut conditions, mut bind, mut idx) = super::search::metadata_predicates(f, 1);
    let lexical = vector.is_none();
    let packed = !lexical && has_vector_cache(c)?;
    let mut query_norm = 0.0;
    if let Some((key, v, _)) = vector {
        validate_vector(v)?;
        query_norm = squared_norm(v);
        conditions.push(semantic_predicate(idx));
        bind.push(Box::new(key.to_string()));
        idx += 1;
    } else {
        let Some(expr) = f
            .keywords
            .as_deref()
            .and_then(|s| super::search::build_match_expr(s, false))
        else {
            return Ok(Vec::new());
        };
        conditions.push(format!("knowledge_fts MATCH ?{idx}"));
        bind.push(Box::new(expr));
        idx += 1;
    }
    let sql=format!("SELECT m.account_id,m.folder_name,m.uid,m.subject,m.from_name,m.from_email,m.date,m.is_read,m.has_attachments,
        k.source,k.text,{},{} FROM knowledge_chunks k JOIN messages m ON m.id=k.message_id {} WHERE {} {}",
        if lexical {"NULL"} else if packed {"COALESCE(v.vector,k.embedding)"} else {"k.embedding"},
        if lexical && relevance {"bm25(knowledge_fts)"}else{"0.0"},
        if lexical{"JOIN knowledge_fts ON knowledge_fts.rowid=k.id"}else if packed {"LEFT JOIN knowledge_vectors v ON v.chunk_id=k.id"}else{""},conditions.join(" AND "),
        if lexical{format!("ORDER BY {} LIMIT ?{idx}", if relevance {"bm25(knowledge_fts), datetime(m.date) DESC, k.id"} else {"datetime(m.date) DESC"})}else{String::new()});
    if lexical {
        bind.push(Box::new((limit * 4) as i64));
    }
    let bound: Vec<&dyn rusqlite::types::ToSql> = bind.iter().map(|x| x.as_ref()).collect();
    let mut stmt = c.prepare(&sql)?;
    let mut rows = stmt.query(bound.as_slice())?;
    let mut hits: HashMap<(String, String, u32), KnowledgeHit> = HashMap::new();
    while let Some(r) = rows.next()? {
        let score = if let Some((_, query, minimum)) = vector {
            match score_stored_vector(query, query_norm, r.get_ref(11)?) {
                Some(score) if score >= minimum => -score,
                _ => continue,
            }
        } else {
            r.get(12)?
        };
        let key = (r.get(0)?, r.get(1)?, r.get(2)?);
        if hits.get(&key).is_some_and(|old| score >= old.result.score) {
            continue;
        }
        let mut hit = KnowledgeHit {
            result: SearchResult {
                account_id: key.0.clone(),
                folder_name: key.1.clone(),
                uid: key.2,
                subject: r.get(3)?,
                from_name: r.get(4)?,
                from_email: r.get(5)?,
                date: r.get(6)?,
                is_read: r.get(7)?,
                has_attachments: r.get(8)?,
                snippet: String::new(),
                score,
                semantic_match: !lexical,
            },
            source: r.get(9)?,
            text: r.get(10)?,
            semantic: !lexical,
        };
        hit.result.snippet = format!(
            "{}: {}",
            hit.source,
            hit.text.chars().take(220).collect::<String>()
        );
        hits.insert(key, hit);
        // Keep memory bounded while streaming the index.
        if hits.len() > limit * 4 {
            let mut ordered: Vec<_> = hits.into_iter().collect();
            ordered.sort_unstable_by(|a, b| compare_hits(&a.1, &b.1));
            ordered.truncate(limit * 2);
            hits = ordered.into_iter().collect();
        }
    }
    let mut hits: Vec<_> = hits.into_values().collect();
    hits.sort_unstable_by(compare_hits);
    hits.truncate(limit);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vectors_require_finite_values_and_matching_dimensions() {
        assert!(cosine(&[1.0, 0.0], &[2.0, 0.0]).unwrap() > 0.99);
        assert!(cosine(&[1.0], &[1.0, 0.0]).is_none());
        assert!(validate_vector(&[f32::NAN]).is_err());
        assert!(validate_vector(&[0.0]).is_err());
    }
    #[test]
    fn unicode_chunks_never_split_codepoints_or_grow_without_bound() {
        let s = "é😎".repeat(100_000);
        let c = chunks(&s);
        assert_eq!(c.len(), MAX_CHUNKS);
        assert!(c.iter().all(|x| x.chars().count() <= CHUNK_CHARS));
    }
}

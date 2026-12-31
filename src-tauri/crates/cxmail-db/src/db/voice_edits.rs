use crate::error::AppError;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearningInsightRow {
    pub id: i64,
    pub account_id: String,
    pub insight_text: String,
    pub prompt_addition: String,
    pub source_edit_count: i64,
    pub confidence: f64,
    pub is_active: bool,
    pub dedupe_key: String,
    pub created_at: String,
    pub updated_at: String,
}

pub fn insert_draft_edit(
    conn: &Connection,
    account_id: &str,
    ai_draft: &str,
    sent_body: &str,
    similarity: f64,
    recipient_email: Option<&str>,
) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO ai_draft_edits (account_id, ai_draft, sent_body, similarity, recipient_email)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            account_id,
            ai_draft,
            sent_body,
            similarity,
            recipient_email.map(|e| e.to_lowercase()),
        ],
    )?;
    Ok(())
}

/// Days and emails a search for patterns looks back over. Old habits age out.
const LEARNING_DAYS: i64 = 184;
const LEARNING_EMAILS: usize = 80;

/// One email from first draft to what the user approved and sent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovedEdit {
    pub id: i64,
    pub recipient: String,
    /// `YYYY-MM-DD`
    pub day: String,
    /// `None` when only the requests and the sent email are known.
    pub first_draft: Option<String>,
    /// What the user asked to have changed, oldest first.
    pub requests: Vec<String>,
    pub sent: String,
    /// False when the first draft went out as written. Those count too: a habit
    /// has to survive the emails where the user left things alone.
    pub changed: bool,
}

/// Text compared by what it says: letters, digits and punctuation, without
/// spacing or bullet marks, which differ between a draft and its sent copy.
fn compared(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '•' | '*' | '\u{200c}' | '\u{feff}'))
        .collect()
}

/// Fill the cleaned columns for pairs that lack them: signature off, first
/// version and requests attached, `changed` set. Pairs written by an older
/// binary are picked up on the next call. The original pair is not touched.
pub fn fill_cleaned(conn: &Connection) -> Result<(), AppError> {
    let rows = {
        let mut stmt = conn.prepare(
            "SELECT e.id, e.account_id, e.ai_draft, e.sent_body, o.draft_id
             FROM ai_draft_edits e LEFT JOIN ai_draft_origins o ON o.matched_edit_id = e.id
             WHERE e.sent_clean IS NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, account, ai_draft, sent_body, draft_id) in rows {
        let keys = super::signatures::match_keys(conn, &account);
        let sent =
            super::voice_origins::trim_sent_text(super::signatures::cut_signature(&sent_body, &keys));
        // The in-app writer has one version and no chat, so its draft is the first.
        let (first, requests, versions): (_, Vec<String>, _) = match &draft_id {
            None => (Some(ai_draft.clone()), Vec::new(), 1),
            Some(draft) => {
                let mut stmt = conn.prepare(
                    "SELECT n, ai_text, user_request FROM ai_draft_revisions
                     WHERE draft_id = ?1 ORDER BY n",
                )?;
                let versions = stmt
                    .query_map([draft], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                (
                    versions.iter().find(|v| v.0 == 1).map(|v| v.1.clone()),
                    versions.iter().filter_map(|v| v.2.clone()).collect(),
                    versions.last().map_or(1, |v| v.0),
                )
            }
        };
        let by_hand = compared(&ai_draft) != compared(&sent);
        // A request says something changed even when the first draft is gone.
        let changed = match &first {
            Some(first) => Some(compared(first) != compared(&sent)),
            None => (!requests.is_empty()).then_some(true),
        };
        conn.execute(
            "UPDATE ai_draft_edits SET first_draft = ?2, sent_clean = ?3, requests = ?4,
                    rounds = ?5, changed = ?6
             WHERE id = ?1 AND sent_clean IS NULL",
            params![
                id,
                first,
                sent,
                serde_json::json!(requests).to_string(),
                versions - 1 + i64::from(by_hand),
                changed,
            ],
        )?;
    }
    Ok(())
}

/// Emails the user approved where it is known what they changed, newest first.
pub fn list_approved_edits(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<ApprovedEdit>, AppError> {
    let mut stmt = conn.prepare(
        // A pair is stored when the next draft is written, which can be days
        // later. The draft's own date says when the user was asked for changes.
        "SELECT e.id, COALESCE(e.recipient_email, ''),
                date(COALESCE(o.created_at, e.created_at)) AS day, e.first_draft,
                COALESCE(e.requests, '[]'), e.sent_clean, e.changed
         FROM ai_draft_edits e LEFT JOIN ai_draft_origins o ON o.matched_edit_id = e.id
         WHERE e.account_id = ?1 AND e.changed IS NOT NULL
           AND day >= date('now', printf('-%d days', ?2))
         ORDER BY day DESC, e.id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![account_id, LEARNING_DAYS, LEARNING_EMAILS as i64],
        |r| {
            Ok(ApprovedEdit {
                id: r.get(0)?,
                recipient: r.get(1)?,
                day: r.get(2)?,
                first_draft: r.get(3)?,
                requests: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                sent: r.get(5)?,
                changed: r.get(6)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// How many of those the user changed before sending.
pub fn count_changed_edits(conn: &Connection, account_id: &str) -> Result<i64, AppError> {
    Ok(list_approved_edits(conn, account_id)?.iter().filter(|e| e.changed).count() as i64)
}

/// Average rounds of changes per email: the latest ten, and the ten before.
/// `None` until both halves are full, so a trend never rests on a few emails.
pub fn rounds_trend(conn: &Connection, account_id: &str) -> Result<Option<(f64, f64)>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT rounds FROM ai_draft_edits WHERE account_id = ?1 AND rounds IS NOT NULL
         ORDER BY created_at DESC, id DESC LIMIT 20",
    )?;
    let rounds = stmt
        .query_map([account_id], |r| r.get::<_, f64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rounds.len() < 20 {
        return Ok(None);
    }
    let average = |part: &[f64]| part.iter().sum::<f64>() / part.len() as f64;
    Ok(Some((average(&rounds[..10]), average(&rounds[10..]))))
}

/// Returns the `prompt_addition` strings of all currently-active insights, newest first.
pub fn list_active_insights(
    conn: &Connection,
    account_id: &str,
    limit: usize,
) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT prompt_addition FROM voice_learning_insights
         WHERE account_id = ?1 AND is_active = 1
         ORDER BY confidence DESC, source_edit_count DESC
         LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(params![account_id, limit as i64], |row| {
            row.get::<_, String>(0)
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// A pattern found in the user's changes, waiting for their answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lesson {
    pub id: i64,
    pub text: String,
    /// Empty when it holds across contacts.
    pub recipient: String,
    pub emails: i64,
    pub contacts: i64,
}

/// Save a proposal. It reaches no draft until the user keeps it, and one they
/// already answered stays answered.
pub fn propose_lesson(
    conn: &Connection,
    account_id: &str,
    text: &str,
    recipient: &str,
    emails: i64,
    contacts: i64,
) -> Result<bool, AppError> {
    let key: String = text.to_lowercase().chars().take(80).collect();
    Ok(conn.execute(
        "INSERT INTO voice_learning_insights
           (account_id, insight_text, prompt_addition, source_edit_count, confidence, is_active,
            dedupe_key, status, recipient_email, contacts, updated_at)
         VALUES (?1, ?2, ?2, ?3, 0, 0, ?4, 'proposed', ?5, ?6, datetime('now'))
         ON CONFLICT(account_id, dedupe_key) DO UPDATE SET
            source_edit_count = excluded.source_edit_count, contacts = excluded.contacts,
            recipient_email = excluded.recipient_email, updated_at = datetime('now')
         WHERE voice_learning_insights.status = 'proposed'",
        params![account_id, text, emails, key, recipient, contacts],
    )? > 0)
}

pub fn list_lessons(
    conn: &Connection,
    account_id: &str,
    status: &str,
) -> Result<Vec<Lesson>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, prompt_addition, COALESCE(recipient_email, ''), source_edit_count,
                COALESCE(contacts, 1)
         FROM voice_learning_insights WHERE account_id = ?1 AND status = ?2
         ORDER BY source_edit_count DESC, id",
    )?;
    let rows = stmt.query_map(params![account_id, status], |r| {
        Ok(Lesson {
            id: r.get(0)?,
            text: r.get(1)?,
            recipient: r.get(2)?,
            emails: r.get(3)?,
            contacts: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Record the user's answer. Returns false when it was already answered.
pub fn answer_lesson(conn: &Connection, id: i64, keep: bool) -> Result<bool, AppError> {
    Ok(conn.execute(
        "UPDATE voice_learning_insights SET status = ?2, updated_at = datetime('now')
         WHERE id = ?1 AND status = 'proposed'",
        params![id, if keep { "kept" } else { "dismissed" }],
    )? == 1)
}

pub fn list_all_insights(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<LearningInsightRow>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, insight_text, prompt_addition, source_edit_count, confidence,
                is_active, dedupe_key, created_at, updated_at
         FROM voice_learning_insights
         WHERE account_id = ?1
         ORDER BY confidence DESC, source_edit_count DESC",
    )?;
    let rows = stmt
        .query_map(params![account_id], |row| {
            Ok(LearningInsightRow {
                id: row.get(0)?,
                account_id: row.get(1)?,
                insight_text: row.get(2)?,
                prompt_addition: row.get(3)?,
                source_edit_count: row.get(4)?,
                confidence: row.get(5)?,
                is_active: row.get::<_, i64>(6)? != 0,
                dedupe_key: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// Jaccard similarity on word sets. Returns 1.0 when texts are identical sets, 0.0 when disjoint.
pub fn jaccard_similarity(a: &str, b: &str) -> f64 {
    use std::collections::HashSet;
    let normalize = |s: &str| -> HashSet<String> {
        s.split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect()
    };
    let a_set = normalize(a);
    let b_set = normalize(b);
    if a_set.is_empty() && b_set.is_empty() {
        return 1.0;
    }
    let intersection = a_set.intersection(&b_set).count() as f64;
    let union = a_set.union(&b_set).count() as f64;
    if union == 0.0 {
        return 0.0;
    }
    intersection / union
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jaccard_identical_texts() {
        assert!(
            (jaccard_similarity("Hi Alex, sounds good.", "Hi Alex, sounds good.") - 1.0).abs()
                < 0.001
        );
    }

    #[test]
    fn jaccard_no_overlap() {
        assert!(jaccard_similarity("apple banana", "carrot dragonfruit") < 0.01);
    }

    #[test]
    fn jaccard_partial_overlap() {
        let s = jaccard_similarity("hi alex sounds good", "hi alex sounds great");
        assert!(s > 0.4 && s < 0.9);
    }

    #[test]
    fn jaccard_case_insensitive() {
        assert!((jaccard_similarity("Hello World", "hello world") - 1.0).abs() < 0.001);
    }
}

use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipientProfileRow {
    pub account_id: String,
    pub recipient_email: String,
    pub profile_json: String,
    pub sample_count: i64,
    pub last_extracted_message_date: String,
    pub model_used: Option<String>,
    pub generated_at: String,
    pub learning_version: i64,
}

pub fn get(
    conn: &Connection,
    account_id: &str,
    recipient_email: &str,
) -> Result<Option<RecipientProfileRow>, AppError> {
    let row = conn
        .query_row(
            "SELECT account_id, recipient_email, profile_json, sample_count,
                    last_extracted_message_date, model_used, generated_at,
                    learning_version
             FROM voice_profiles_recipient
             WHERE account_id = ?1 AND recipient_email = ?2",
            params![account_id, recipient_email.to_lowercase()],
            |row| {
                Ok(RecipientProfileRow {
                    account_id: row.get(0)?,
                    recipient_email: row.get(1)?,
                    profile_json: row.get(2)?,
                    sample_count: row.get(3)?,
                    last_extracted_message_date: row.get(4)?,
                    model_used: row.get(5)?,
                    generated_at: row.get(6)?,
                    learning_version: row.get(7)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

pub fn upsert(
    conn: &Connection,
    account_id: &str,
    recipient_email: &str,
    profile_json: &str,
    model_used: &str,
    sample_count: i64,
    last_extracted_message_date: &str,
) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO voice_profiles_recipient
            (account_id, recipient_email, profile_json, sample_count,
             last_extracted_message_date, model_used, generated_at, learning_version)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'), 1)
         ON CONFLICT(account_id, recipient_email) DO UPDATE SET
             profile_json = excluded.profile_json,
             sample_count = excluded.sample_count,
             last_extracted_message_date = excluded.last_extracted_message_date,
             model_used = excluded.model_used,
             generated_at = excluded.generated_at,
             learning_version = excluded.learning_version",
        params![
            account_id,
            recipient_email.to_lowercase(),
            profile_json,
            sample_count,
            last_extracted_message_date,
            model_used,
        ],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, account_id: &str, recipient_email: &str) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM voice_profiles_recipient
         WHERE account_id = ?1 AND recipient_email = ?2",
        params![account_id, recipient_email.to_lowercase()],
    )?;
    Ok(())
}

pub fn list_for_account(
    conn: &Connection,
    account_id: &str,
) -> Result<Vec<RecipientProfileRow>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT account_id, recipient_email, profile_json, sample_count,
                last_extracted_message_date, model_used, generated_at,
                learning_version
         FROM voice_profiles_recipient
         WHERE account_id = ?1
         ORDER BY datetime(generated_at) DESC",
    )?;
    let rows = stmt
        .query_map(params![account_id], |row| {
            Ok(RecipientProfileRow {
                account_id: row.get(0)?,
                recipient_email: row.get(1)?,
                profile_json: row.get(2)?,
                sample_count: row.get(3)?,
                last_extracted_message_date: row.get(4)?,
                model_used: row.get(5)?,
                generated_at: row.get(6)?,
                learning_version: row.get(7)?,
            })
        })?
        .filter_map(|r| r.ok())
        .collect();
    Ok(rows)
}

/// A revision survives resetting a profile so that an older in-flight
/// extraction cannot silently recreate it.
pub fn create_preferences(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS voice_preferences (
           account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
           recipient_email TEXT NOT NULL,
           excluded INTEGER NOT NULL DEFAULT 0,
           revision INTEGER NOT NULL DEFAULT 0,
           PRIMARY KEY(account_id, recipient_email)
         );",
    )
}

/// Changes to any exclusion invalidate in-flight learning from this account.
pub fn revision(conn: &Connection, account: &str) -> Result<i64, AppError> {
    Ok(conn.query_row(
        "SELECT coalesce(sum(revision),0) FROM voice_preferences WHERE account_id=?1",
        [account],
        |r| r.get(0),
    )?)
}

pub fn preference(
    conn: &Connection,
    account: &str,
    recipient: &str,
) -> Result<(bool, i64), AppError> {
    let result = conn.query_row(
        "SELECT excluded,revision FROM voice_preferences WHERE account_id=?1 AND recipient_email=?2",
        params![account, recipient.trim().to_lowercase()],
        |r| Ok((r.get(0)?,r.get(1)?)),
    ).optional()?;
    Ok(result.unwrap_or_default())
}

/// Resetting preserves explicit writing rules. Exclusion also removes the
/// contact's learning pairs, origins and sample assignments, never their mail.
pub fn set_preference(
    conn: &Connection,
    account: &str,
    recipient: &str,
    excluded: bool,
) -> Result<(), AppError> {
    let recipient = recipient.trim().to_lowercase();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO voice_preferences(account_id,recipient_email,excluded,revision)
         VALUES(?1,?2,?3,1) ON CONFLICT(account_id,recipient_email) DO UPDATE SET
         excluded=?3,revision=voice_preferences.revision+1",
        params![account, recipient, excluded],
    )?;
    if recipient.is_empty() {
        super::voice_profiles::delete(&tx, account)?;
    } else {
        delete(&tx, account, &recipient)?;
        tx.execute(
            "DELETE FROM recipient_voice_buckets WHERE account_id=?1 AND recipient_email=?2",
            params![account, recipient],
        )?;
        if excluded {
            tx.execute(
                "DELETE FROM ai_draft_origins WHERE account_id=?1 AND recipient_email=?2",
                params![account, recipient],
            )?;
            for table in ["ai_draft_edits", "ai_draft_revisions"] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE account_id=?1 AND recipient_email=?2"),
                    params![account, recipient],
                )?;
            }
            // An unanswered lesson about this person was learned from their mail.
            tx.execute(
                "DELETE FROM voice_learning_insights
                 WHERE account_id=?1 AND recipient_email=?2 AND status='proposed'",
                params![account, recipient],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Shared by the five voice sample queries, including previously assigned
/// style buckets. Skip address parsing for accounts without exclusions.
pub const SAMPLE_ALLOWED: &str = "NOT EXISTS (
    SELECT 1 FROM voice_preferences vp
    WHERE vp.account_id=m.account_id AND vp.excluded=1 AND vp.recipient_email IN (
        SELECT lower(json_extract(value,'$.email')) FROM json_each(nullif(m.to_list,''))
        UNION ALL SELECT lower(json_extract(value,'$.email')) FROM json_each(nullif(m.cc_list,''))
        UNION ALL SELECT lower(json_extract(value,'$.email')) FROM json_each(nullif(mb.to_json,''))
        UNION ALL SELECT lower(json_extract(value,'$.email')) FROM json_each(nullif(mb.cc_json,''))
        UNION ALL SELECT lower(json_extract(value,'$.email')) FROM json_each(nullif(mb.bcc_json,''))
    )
)";

#[cfg(test)]
mod preference_tests {
    use super::*;
    #[test]
    fn reset_and_exclude_are_scoped_and_keep_explicit_rules() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        create_preferences(&conn).unwrap();
        create_preferences(&conn).unwrap();
        for id in ["a", "b"] {
            conn.execute("INSERT INTO accounts(id,email,provider,imap_host,smtp_host) VALUES(?1,?2,'imap','example.org','example.org')",params![id, format!("{id}@example.org")]).unwrap();
            upsert(
                &conn,
                id,
                "sam@example.org",
                "{}",
                "fixture",
                5,
                "2026-01-01",
            )
            .unwrap();
            crate::db::voice_edits::insert_draft_edit(
                &conn,
                id,
                "hello",
                "hi",
                0.5,
                Some("sam@example.org"),
            )
            .unwrap();
            crate::db::voice_edits::fill_cleaned(&conn).unwrap();
        }
        use crate::db::voice_pinned_rules as rules;
        rules::add(
            &conn,
            "a",
            rules::Scope::Recipient,
            "sam@example.org",
            rules::Kind::Rule,
            "Skip the greeting",
        )
        .unwrap();
        set_preference(&conn, "a", " SAM@example.org ", true).unwrap();
        assert_eq!(
            preference(&conn, "a", "sam@example.org").unwrap(),
            (true, 1)
        );
        assert!(get(&conn, "a", "sam@example.org").unwrap().is_none());
        assert_eq!(
            crate::db::voice_edits::count_changed_edits(&conn, "a").unwrap(),
            0
        );
        assert_eq!(
            crate::db::voice_edits::count_changed_edits(&conn, "b").unwrap(),
            1
        );
        assert!(get(&conn, "b", "sam@example.org").unwrap().is_some());
        assert_eq!(
            rules::list_effective(&conn, "a", "sam@example.org", rules::Kind::Rule)
                .unwrap()
                .len(),
            1
        );
        set_preference(&conn, "a", "sam@example.org", false).unwrap();
        assert_eq!(
            preference(&conn, "a", "sam@example.org").unwrap(),
            (false, 2)
        );
    }
}

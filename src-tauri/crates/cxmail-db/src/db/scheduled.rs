use crate::error::AppError;
use rusqlite::{params, Connection};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ScheduledRow {
    pub id: i64,
    pub account_id: String,
    pub email_json: String,
    pub send_at: String,
    pub status: String,
    pub error_message: Option<String>,
    pub created_at: String,
}

pub fn insert(
    conn: &Connection,
    account_id: &str,
    email_json: &str,
    send_at: &str,
) -> Result<i64, AppError> {
    conn.execute(
        "INSERT INTO scheduled_emails (account_id, email_json, send_at)
         VALUES (?1, ?2, ?3)",
        params![account_id, email_json, send_at],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Return scheduled emails whose send_at time has passed and are still pending.
pub fn list_due(conn: &Connection) -> Result<Vec<ScheduledRow>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, email_json, send_at, status, error_message, created_at
         FROM scheduled_emails
         WHERE datetime(send_at) <= datetime('now') AND status = 'pending'
         ORDER BY send_at ASC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ScheduledRow {
                id: row.get(0)?,
                account_id: row.get(1)?,
                email_json: row.get(2)?,
                send_at: row.get(3)?,
                status: row.get(4)?,
                error_message: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Return all pending scheduled emails (for the Scheduled view).
pub fn list_pending(conn: &Connection) -> Result<Vec<ScheduledRow>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, email_json, send_at, status, error_message, created_at
         FROM scheduled_emails
         WHERE status = 'pending'
         ORDER BY send_at ASC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ScheduledRow {
                id: row.get(0)?,
                account_id: row.get(1)?,
                email_json: row.get(2)?,
                send_at: row.get(3)?,
                status: row.get(4)?,
                error_message: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// A timeout can expose the claim for review, never release it to a worker.
/// The original worker may still record a late positive acknowledgement.
pub fn flag_interrupted(conn: &Connection) -> Result<usize, AppError> {
    Ok(conn.execute(
        "UPDATE scheduled_emails SET status='uncertain',
        error_message='Delivery interrupted. Check Sent before sending again.'
        WHERE status='sending' AND (claimed_at IS NULL OR claimed_at < unixepoch()-600)",
        [],
    )?)
}

pub fn save_conflict(conn: &Connection, account: &str, json: &str) -> Result<i64, AppError> {
    conn.execute(
        "INSERT INTO scheduled_emails(account_id,email_json,send_at,status,error_message)
        VALUES(?1,?2,datetime('now'),'recovered','Local copy of a conflicting draft')",
        params![account, json],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Hide large attachment bodies on history rows. Pending jobs still use the
/// complete snapshot for revision checks, including schedules from older builds.

pub fn list_outbox(conn: &Connection) -> Result<Vec<ScheduledRow>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id,
             CASE WHEN status='pending' OR NOT json_valid(email_json) THEN email_json
                  ELSE json_remove(email_json,'$.attachments','$.html_body','$.plain_body') END, send_at, status, error_message, created_at
         FROM scheduled_emails
         WHERE status <> 'sent' OR id IN (
             SELECT id FROM scheduled_emails WHERE status = 'sent' ORDER BY claimed_at DESC,id DESC LIMIT 25
         )
         ORDER BY CASE status WHEN 'failed' THEN 0 WHEN 'uncertain' THEN 0
             WHEN 'held' THEN 1 WHEN 'sending' THEN 2 WHEN 'pending' THEN 3 ELSE 4 END,
             CASE WHEN status = 'sent' THEN -COALESCE(claimed_at,0) ELSE julianday(send_at) END, id DESC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(ScheduledRow {
                id: row.get(0)?,
                account_id: row.get(1)?,
                email_json: row.get(2)?,
                send_at: row.get(3)?,
                status: row.get(4)?,
                error_message: row.get(5)?,
                created_at: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// A grace-period send is never 'pending'. Only its originating timer can
/// claim it. After a quit, it remains recoverable without being retried.
pub fn hold(conn: &Connection, account: &str, json: &str, delay: u32) -> Result<i64, AppError> {
    conn.execute(
        "INSERT INTO scheduled_emails (account_id, email_json, send_at, status)
         VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%fZ','now','+' || ?3 || ' seconds'), 'held')",
        params![account, json, delay],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Competes atomically with Undo. A timer that slept through its deadline
/// must leave mail for review instead of surprising the user hours later.
pub fn release(conn: &Connection, id: i64) -> Result<bool, AppError> {
    Ok(conn.execute(
        "UPDATE scheduled_emails SET status = 'sending', claimed_at = unixepoch()
         WHERE id = ?1 AND status = 'held'
         AND julianday(send_at) >= julianday('now','-60 seconds')",
        [id],
    )? == 1)
}

pub fn undo(conn: &Connection, id: i64) -> Result<(), AppError> {
    if conn.execute(
        "UPDATE scheduled_emails SET status = 'recovered'
         WHERE id = ?1 AND status = 'held'",
        [id],
    )? != 1
    {
        return Err(AppError::NotFound(
            "This send has already started or been cancelled".into(),
        ));
    }
    Ok(())
}

pub fn dismiss(conn: &Connection, id: i64) -> Result<(), AppError> {
    if conn.execute(
        "DELETE FROM scheduled_emails WHERE id = ?1 AND status IN ('recovered','failed','uncertain','sent')", [id],
    )? != 1 {
        return Err(AppError::NotFound("Delivery is still in progress or was already removed".into()));
    }
    Ok(())
}

/// A due scan and a Scheduled window both hold snapshots. Only the matching
/// revision may transition out of pending, even across SQLite connections.
/// The caller must claim *before* tracking or SMTP, with no lock across I/O.
pub fn claim(conn: &Connection, row: &ScheduledRow, require_due: bool) -> Result<bool, AppError> {
    use rusqlite::OptionalExtension;
    // A late hold and a normal claim compete in the same UPDATE. A user
    // deliberately choosing Send now is a fresh approval, independent of age.
    let status:Option<String>=conn.query_row(
        "UPDATE scheduled_emails SET status = CASE
           WHEN ?5 AND julianday(send_at)<julianday('now','-1 hour') AND
                CASE WHEN json_valid(email_json) THEN json_extract(email_json,'$.hold_if_late') ELSE 0 END
           THEN 'recovered' ELSE 'sending' END, claimed_at = unixepoch()
         WHERE id = ?1 AND account_id = ?2 AND email_json = ?3 AND send_at = ?4
           AND status = 'pending' AND (NOT ?5 OR datetime(send_at) <= datetime('now'))
         RETURNING status",
        params![row.id,row.account_id,row.email_json,row.send_at,require_due],|r|r.get(0)
    ).optional()?;
    Ok(status.as_deref() == Some("sending"))
}

/// Called in the same enqueue transaction as hold/insert. Nothing becomes
/// due until the corresponding accepted delivery has committed.
pub fn set_reminder(conn: &Connection, id: i64, when: Option<&str>) -> Result<(), AppError> {
    let Some(when) = when else {
        return Ok(());
    };
    if chrono::DateTime::parse_from_rfc3339(when).is_err()
        || conn.execute(
            "UPDATE scheduled_emails SET email_json=json_set(email_json,'$.followup_at',?2)
         WHERE id=?1 AND status IN ('pending','held') AND julianday(?2)>julianday(send_at)",
            params![id, when],
        )? != 1
    {
        return Err(AppError::General(
            "Choose a reminder after the delivery time.".into(),
        ));
    }
    Ok(())
}

/// The Message-ID the mail really went out with, for the follow-up reminder.
pub fn set_sent_message_id(conn: &Connection, id: i64, sent: &str) -> Result<(), AppError> {
    conn.execute(
        "UPDATE scheduled_emails SET email_json=json_set(email_json,'$.delivery_message_id',?2)
         WHERE id=?1 AND status='sending' AND json_valid(email_json)
           AND json_extract(email_json,'$.delivery_message_id') IS NOT NULL",
        params![id, sent],
    )?;
    Ok(())
}

/// A failed final write must leave the claim in place, never make it retryable.
pub fn finish(conn: &Connection, id: i64, failure: Option<&str>) -> Result<(), AppError> {
    if failure.is_some() {
        return record_outcome(conn, id, "failed", failure);
    }
    let tx = conn.unchecked_transaction()?;
    // Capture the thread before record_outcome drops References. Cleanup
    // must never roll back an accepted delivery or turn it into a retry.
    let reply = tx.query_row(
        "SELECT account_id, json_extract(email_json,'$.references'), json_extract(email_json,'$.in_reply_to')
         FROM scheduled_emails WHERE id=?1 AND json_valid(email_json)",
        [id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
    );
    record_outcome(&tx, id, "sent", None)?;
    // The Sent record retains only the envelope needed for the reminder.
    // Invalid legacy payloads have no reminder. A second completion cannot
    // reach this point, so a previously dismissed reminder stays dismissed.
    let reminder: Option<String> = tx.query_row(
        "SELECT CASE WHEN json_valid(email_json) THEN json_extract(email_json,'$.followup_at') END
         FROM scheduled_emails WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    if let Some(when) = reminder {
        tx.execute(
            "INSERT INTO followup_reminders
            (account_id,sent_message_id,sender_email,to_email,subject,remind_at)
            SELECT account_id,json_extract(email_json,'$.delivery_message_id'),
              json_extract(email_json,'$.from_email'),json_extract(email_json,'$.to[0].email'),
              json_extract(email_json,'$.subject'),?2
            FROM scheduled_emails WHERE id=?1",
            params![id, when],
        )?;
    }
    tx.commit()?;
    if let Ok((account, references, parent)) = reply {
        if let Err(e) = super::draft_cleanup::record_reply(conn, &account, references.as_deref(), parent.as_deref()) {
            log::warn!("Could not invalidate older drafts for sent Outbox item {id}: {e}");
        }
    }
    Ok(())
}

pub fn uncertain(conn: &Connection, id: i64) -> Result<(), AppError> {
    record_outcome(
        conn,
        id,
        "uncertain",
        Some("Delivery could not be confirmed. Check Sent before sending again."),
    )
}

fn record_outcome(
    conn: &Connection,
    id: i64,
    status: &str,
    failure: Option<&str>,
) -> Result<(), AppError> {
    let changed = conn.execute(
        "UPDATE scheduled_emails SET status = ?1, error_message = ?2,
            email_json = CASE WHEN ?1 = 'sent' AND json_valid(email_json)
                THEN json_remove(email_json,'$.attachments','$.html_body','$.plain_body','$.bcc','$.cc','$.references')
                ELSE email_json END
         WHERE id = ?3 AND (status = 'sending' OR (status = 'uncertain' AND ?1='sent'))",
        params![status, failure, id],
    )?;
    if changed != 1 {
        return Err(AppError::NotFound(
            "Scheduled send is no longer claimed".into(),
        ));
    }
    Ok(())
}

pub fn cancel(conn: &Connection, row: &ScheduledRow) -> Result<(), AppError> {
    let changed = conn.execute(
        "UPDATE scheduled_emails SET status='recovered', error_message='Schedule cancelled · Draft available'
         WHERE id = ?1 AND account_id = ?2 AND email_json = ?3 AND send_at = ?4
           AND status = 'pending'",
        params![row.id, row.account_id, row.email_json, row.send_at],
    )?;
    if changed != 1 {
        return Err(AppError::NotFound(
            "Schedule changed or is no longer pending".into(),
        ));
    }
    Ok(())
}

pub fn get_by_id(conn: &Connection, id: i64) -> Result<Option<ScheduledRow>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT id, account_id, email_json, send_at, status, error_message, created_at
         FROM scheduled_emails WHERE id = ?1",
    )?;
    let mut rows = stmt.query_map(params![id], |row| {
        Ok(ScheduledRow {
            id: row.get(0)?,
            account_id: row.get(1)?,
            email_json: row.get(2)?,
            send_at: row.get(3)?,
            status: row.get(4)?,
            error_message: row.get(5)?,
            created_at: row.get(6)?,
        })
    })?;
    match rows.next() {
        Some(Ok(row)) => Ok(Some(row)),
        Some(Err(e)) => Err(AppError::Database(e)),
        None => Ok(None),
    }
}

pub fn update_email(
    conn: &Connection,
    row: &ScheduledRow,
    email_json: &str,
    send_at: &str,
) -> Result<(), AppError> {
    if conn.query_row(
        "SELECT CASE WHEN json_valid(?1) THEN COALESCE(
         julianday(json_extract(?1, '$.followup_at')) <= julianday(?2),0) ELSE 0 END",
        params![email_json, send_at],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AppError::General(
            "Choose a delivery time before your follow-up reminder.".into(),
        ));
    }
    let affected = conn.execute(
        "UPDATE scheduled_emails SET email_json = ?1, send_at = ?2
         WHERE id = ?3 AND status = 'pending' AND account_id = ?4
             AND email_json = ?5 AND send_at = ?6",
        params![
            email_json,
            send_at,
            row.id,
            row.account_id,
            row.email_json,
            row.send_at
        ],
    )?;
    if affected == 0 {
        return Err(AppError::NotFound(
            "Scheduled email not found or already processed".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        create_table(&conn);
        conn
    }

    fn create_table(conn: &Connection) {
        conn.execute_batch(
            "CREATE TABLE scheduled_emails (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL,
                email_json TEXT NOT NULL,
                send_at TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                error_message TEXT,
                claimed_at INTEGER,
                created_at TEXT NOT NULL DEFAULT (datetime('now')));",
        )
        .unwrap();
    }

    #[test]
    fn two_independent_workers_cannot_submit_the_same_message() {
        use std::sync::{Arc, Barrier};
        let path = std::env::temp_dir().join(format!("cxmail-{}.sqlite", uuid::Uuid::new_v4()));
        let desktop = Connection::open(&path).unwrap();
        create_table(&desktop);
        let helper = Connection::open(&path).unwrap();
        insert(&desktop, "a", "reviewed", "2000-01-01").unwrap();
        let gate = Arc::new(Barrier::new(2));
        let workers = [desktop, helper].map(|conn| {
            let gate = gate.clone();
            std::thread::spawn(move || {
                let row = list_due(&conn).unwrap().remove(0);
                gate.wait();
                claim(&conn, &row, true).unwrap()
            })
        });
        let results = workers.map(|worker| worker.join().unwrap());
        std::fs::remove_file(path).unwrap();
        assert_ne!(results[0], results[1]);
    }

    /// Regression for the ISO-vs-`datetime('now')` lexicographic bug. A row dated
    /// today at the very start of the UTC day is always in the past, yet shares
    /// today's UTC date. With a raw string compare
    /// (`'2026-06-03T00:00:00.001Z' <= '2026-06-03 12:00:00'`) the `T` (0x54) vs
    /// space (0x20) at index 10 wrongly excludes it; wrapping both operands in
    /// `datetime()` fixes it. A naive 2020/2999 fixture would NOT catch this.
    #[test]
    fn list_due_returns_iso_row_dated_today_at_utc_midnight() {
        let conn = setup();
        conn.execute(
            "INSERT INTO scheduled_emails (account_id, email_json, send_at, status)
             VALUES ('a', '{}', date('now') || 'T00:00:00.001Z', 'pending')",
            [],
        )
        .unwrap();

        let due = list_due(&conn).unwrap();
        assert_eq!(due.len(), 1, "today's UTC-midnight ISO row must be due");
    }

    #[test]
    fn list_due_excludes_future_and_non_pending() {
        let conn = setup();
        // Future pending row: not due.
        conn.execute(
            "INSERT INTO scheduled_emails (account_id, email_json, send_at, status)
             VALUES ('a', '{}', '2999-12-31T23:59:59.000Z', 'pending')",
            [],
        )
        .unwrap();
        // Past row, already sent: excluded by the status filter.
        conn.execute(
            "INSERT INTO scheduled_emails (account_id, email_json, send_at, status)
             VALUES ('a', '{}', date('now') || 'T00:00:00.001Z', 'sent')",
            [],
        )
        .unwrap();

        let due = list_due(&conn).unwrap();
        assert!(
            due.is_empty(),
            "future and non-pending rows must be excluded"
        );
    }

    #[test]
    fn followup_belongs_to_the_accepted_send_only() {
        let c = setup();
        c.execute_batch("CREATE TABLE followup_reminders(account_id,sent_message_id,sender_email,to_email,subject,remind_at)").unwrap();
        let message = r#"{"delivery_message_id":"<test>","from_email":"a@example.org","to":[{"email":"b@example.org"}],"html_body":"proof"}"#;
        for action in ["cancel", "fail", "sent"] {
            let id = insert(&c, "a", message, "2020-01-01").unwrap();
            assert!(set_reminder(&c, id, Some("2019-01-01T12:00:00Z")).is_err());
            set_reminder(&c, id, Some("2030-01-01T12:00:00Z")).unwrap();
            let row = get_by_id(&c, id).unwrap().unwrap();
            assert!(update_email(&c, &row, &row.email_json, "2031-01-01").is_err());
            if action == "cancel" {
                cancel(&c, &row).unwrap();
                assert!(get_by_id(&c, id)
                    .unwrap()
                    .unwrap()
                    .email_json
                    .contains("proof"));
            } else {
                assert!(claim(&c, &row, true).unwrap());
                set_sent_message_id(&c, id, "<renamed>").unwrap();
                finish(&c, id, (action == "fail").then_some("error")).unwrap();
                assert!(finish(&c, id, None).is_err());
            }
            // The reminder names the mail as it went out, not as we first wrote it.
            let ids: Option<String> = c.query_row("SELECT group_concat(sent_message_id) FROM followup_reminders WHERE to_email='b@example.org'",[],|r|r.get(0)).unwrap();
            assert_eq!(ids.as_deref(), (action == "sent").then_some("<renamed>"));
        }
    }

    #[test]
    fn opt_in_late_mail_is_held_until_review() {
        let c = setup();
        for (automatic, late, expected) in [
            (true, true, false),
            (false, true, true),
            (true, false, true),
        ] {
            let date = if late {
                "2000-01-01".into()
            } else {
                c.query_row("SELECT datetime('now','-3 minutes')", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap()
            };
            let id = insert(&c, "a", r#"{"hold_if_late":true}"#, &date).unwrap();
            let row = get_by_id(&c, id).unwrap().unwrap();
            assert_eq!(claim(&c, &row, automatic).unwrap(), expected);
            if !expected {
                assert_eq!(get_by_id(&c, id).unwrap().unwrap().status, "recovered");
                assert!(!claim(&c, &row, true).unwrap());
            }
        }
    }

    #[test]
    fn timer_and_manual_send_have_one_winner() {
        for timer_first in [true, false] {
            let conn = setup();
            let id = insert(&conn, "a", "original", "2000-01-01").unwrap();
            let snapshot = list_due(&conn).unwrap().remove(0);
            assert!(claim(&conn, &snapshot, timer_first).unwrap());
            assert!(!claim(&conn, &snapshot, !timer_first).unwrap());
            assert!(cancel(&conn, &snapshot).is_err());
            assert!(update_email(&conn, &snapshot, "changed", "2001-01-01").is_err());
            assert!(list_due(&conn).unwrap().is_empty());
            finish(&conn, id, None).unwrap();
            assert!(finish(&conn, id, Some("late")).is_err());
            assert!(cancel(&conn, &snapshot).is_err());
            assert_eq!(get_by_id(&conn, id).unwrap().unwrap().status, "sent");
        }
    }

    #[test]
    fn edits_and_cancellations_invalidate_snapshots() {
        let conn = setup();
        insert(&conn, "a", "original", "2000-01-01").unwrap();
        for (body, date) in [("changed", "2000-01-01"), ("changed", "2001-01-01")] {
            let stale = list_due(&conn).unwrap().remove(0);
            update_email(&conn, &stale, body, date).unwrap();
            assert!(update_email(&conn, &stale, "late", date).is_err());
            assert!(!claim(&conn, &stale, true).unwrap());
            assert!(!claim(&conn, &stale, false).unwrap());
            assert!(cancel(&conn, &stale).is_err());
        }
        let current = list_due(&conn).unwrap().remove(0);
        cancel(&conn, &current).unwrap();
        assert!(!claim(&conn, &current, true).unwrap());
    }

    #[test]
    fn only_manual_send_can_claim_future_mail_and_failure_retains_it() {
        let conn = setup();
        let id = insert(&conn, "a", "body", "2999-12-31").unwrap();
        let row = get_by_id(&conn, id).unwrap().unwrap();
        assert!(!claim(&conn, &row, true).unwrap());
        assert!(claim(&conn, &row, false).unwrap());
        finish(&conn, id, Some("network error")).unwrap();
        let failed = get_by_id(&conn, id).unwrap().unwrap();
        assert_eq!(failed.status, "failed");
        assert_eq!(failed.email_json, "body");
        assert_eq!(failed.error_message.as_deref(), Some("network error"));
        assert!(!claim(&conn, &row, false).unwrap());
    }

    #[test]
    fn held_mail_and_uncertain_delivery_are_never_due() {
        let c = setup();
        let original = r#"{"subject":"fixture","attachments":[{"data_base64":"Zm9v"}]}"#;
        let id = hold(&c, "a", original, 0).unwrap();
        assert!(list_due(&c).unwrap().is_empty());
        assert!(list_pending(&c).unwrap().is_empty());
        undo(&c, id).unwrap();
        assert!(!release(&c, id).unwrap());
        assert_eq!(get_by_id(&c, id).unwrap().unwrap().email_json, original);
        dismiss(&c, id).unwrap();
        let id = hold(&c, "a", original, 0).unwrap();
        assert!(release(&c, id).unwrap());
        assert!(undo(&c, id).is_err());
        assert!(dismiss(&c, id).is_err());
        uncertain(&c, id).unwrap();
        assert!(!release(&c, id).unwrap());
        assert_eq!(list_outbox(&c).unwrap()[0].status, "uncertain");
        assert!(!list_outbox(&c).unwrap()[0].email_json.contains("Zm9v"));
        assert_eq!(get_by_id(&c, id).unwrap().unwrap().email_json, original);
    }

    #[test]
    fn sleeping_through_undo_never_sends_late_and_sent_has_no_body() {
        let c = setup();
        let id = hold(&c, "a", "{}", 0).unwrap();
        c.execute("UPDATE scheduled_emails SET send_at='2000-01-01'", [])
            .unwrap();
        assert!(!release(&c, id).unwrap());
        assert!(list_due(&c).unwrap().is_empty());
        let id = hold(
            &c,
            "a",
            r#"{"subject":"ok","html_body":"private","bcc":[1],"attachments":[2]}"#,
            0,
        )
        .unwrap();
        assert!(release(&c, id).unwrap());
        finish(&c, id, None).unwrap();
        assert_eq!(
            get_by_id(&c, id).unwrap().unwrap().email_json,
            r#"{"subject":"ok"}"#
        );
    }

    #[test]
    fn interrupted_worker_and_conflict_copy_cannot_send_on_restart() {
        let c = setup();
        let id = hold(&c, "a", "{}", 0).unwrap();
        save_conflict(&c, "a", "{}").unwrap();
        release(&c, id).unwrap();
        assert_eq!(flag_interrupted(&c).unwrap(), 0);
        c.execute("UPDATE scheduled_emails SET claimed_at=unixepoch()-601", [])
            .unwrap();
        assert_eq!(flag_interrupted(&c).unwrap(), 1);
        assert!(list_due(&c).unwrap().is_empty());
        assert!(!release(&c, id).unwrap());
        finish(&c, id, None).unwrap();
        assert_eq!(get_by_id(&c, id).unwrap().unwrap().status, "sent");
    }
}

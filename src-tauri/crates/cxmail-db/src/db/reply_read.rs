//! Mark a thread read once you have replied in it.
//!
//! The question asked: which unread INBOX messages belong to a thread in which
//! the account sent a message *after* they arrived? Having answered them is the
//! proof they were read, wherever the reply was sent from (CXMail on the Mac or
//! the phone, Gmail web), because every one of those lands in the Sent folder
//! that `sync_all_inboxes` already pulls.
//!
//! Three guards make it safe to run every sync tick:
//!
//! - **Strictly after.** `datetime(sent.date) > datetime(inbox.date)`. A
//!   message that arrives after the reply stays unread, and a message sent to
//!   yourself (its INBOX and Sent copies carry the same `Date:`) is not its own
//!   reply.
//! - **Each Sent message is acted on once.** A per-account watermark records the
//!   highest Sent UID already considered, so marking a message unread by hand
//!   sticks: a later tick looks only at Sent UIDs above the watermark. The first
//!   run starts from 0, which clears what was already answered.
//! - **A UIDVALIDITY change does not replay history.** If the Sent folder was
//!   renumbered, the watermark jumps to the new maximum without marking anything.
//!
//! Subject-only fallback roots (`uid:<folder>:<uid>`) never match: a thread
//! with no Message-ID chain has no proof the reply belongs to it.
//!
//! The watermark table is created on first use (`create_tables`, the
//! `send_proposals` pattern) rather than by a numbered migration.

use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension};

pub fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS reply_read_watermarks (
            account_id    TEXT NOT NULL,
            sent_folder   TEXT NOT NULL,
            uidvalidity   INTEGER,
            last_sent_uid INTEGER NOT NULL DEFAULT 0,
            updated_at    TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (account_id, sent_folder)
        );",
    )
}

/// What one tick should do for one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyReadPlan {
    pub sent_folder: String,
    pub uidvalidity: Option<u32>,
    /// Highest Sent UID in the local cache; the watermark moves here on commit.
    pub new_watermark: u32,
    /// INBOX UIDs to mark `\Seen`.
    pub inbox_uids: Vec<u32>,
}

/// Work out which INBOX messages a newly seen reply has answered.
pub fn plan(conn: &Connection, account_id: &str, sent_folder: &str) -> Result<ReplyReadPlan, AppError> {
    create_tables(conn)?;

    let uidvalidity: Option<u32> = conn
        .query_row(
            "SELECT uidvalidity FROM sync_state WHERE account_id = ?1 AND folder_name = ?2",
            params![account_id, sent_folder],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten()
        .map(|v| v as u32);

    let max_sent_uid: u32 = conn.query_row(
        "SELECT COALESCE(MAX(uid), 0) FROM messages WHERE account_id = ?1 AND folder_name = ?2",
        params![account_id, sent_folder],
        |r| r.get::<_, i64>(0).map(|v| v as u32),
    )?;

    let stored: Option<(Option<u32>, u32)> = conn
        .query_row(
            "SELECT uidvalidity, last_sent_uid FROM reply_read_watermarks
             WHERE account_id = ?1 AND sent_folder = ?2",
            params![account_id, sent_folder],
            |r| {
                Ok((
                    r.get::<_, Option<i64>>(0)?.map(|v| v as u32),
                    r.get::<_, i64>(1)? as u32,
                ))
            },
        )
        .optional()?;

    let watermark = match stored {
        None => 0,
        Some((stored_validity, last)) => {
            if stored_validity.is_some() && uidvalidity.is_some() && stored_validity != uidvalidity {
                // Renumbered: skip to the new maximum, mark nothing.
                return Ok(ReplyReadPlan {
                    sent_folder: sent_folder.to_string(),
                    uidvalidity,
                    new_watermark: max_sent_uid,
                    inbox_uids: Vec::new(),
                });
            }
            last
        }
    };

    if max_sent_uid <= watermark {
        return Ok(ReplyReadPlan {
            sent_folder: sent_folder.to_string(),
            uidvalidity,
            new_watermark: watermark,
            inbox_uids: Vec::new(),
        });
    }

    let mut stmt = conn.prepare(
        "SELECT DISTINCT m.uid FROM messages m
         WHERE m.account_id = ?1
           AND m.folder_name = 'INBOX'
           AND m.is_read = 0
           AND m.thread_root_id IS NOT NULL
           AND m.thread_root_id NOT LIKE 'uid:%'
           AND EXISTS (
               SELECT 1 FROM messages s
               WHERE s.account_id = m.account_id
                 AND s.folder_name = ?2
                 AND s.uid > ?3
                 AND s.thread_root_id = m.thread_root_id
                 AND datetime(s.date) > datetime(m.date)
           )
         ORDER BY m.uid",
    )?;
    let inbox_uids = stmt
        .query_map(params![account_id, sent_folder, watermark as i64], |r| {
            r.get::<_, i64>(0).map(|v| v as u32)
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(ReplyReadPlan {
        sent_folder: sent_folder.to_string(),
        uidvalidity,
        new_watermark: max_sent_uid,
        inbox_uids,
    })
}

/// Record the outcome: mark `marked` read locally and, only when every planned
/// message was marked on the server, advance the watermark. A partial failure
/// leaves the watermark where it was so the next tick retries; the query skips
/// what is already read, so a retry never double-counts.
pub fn commit(
    conn: &Connection,
    account_id: &str,
    plan: &ReplyReadPlan,
    marked: &[u32],
) -> Result<(), AppError> {
    create_tables(conn)?;
    for uid in marked {
        conn.execute(
            "UPDATE messages SET is_read = 1 WHERE account_id = ?1 AND folder_name = 'INBOX' AND uid = ?2",
            params![account_id, *uid as i64],
        )?;
    }
    if marked.len() == plan.inbox_uids.len() {
        conn.execute(
            "INSERT INTO reply_read_watermarks (account_id, sent_folder, uidvalidity, last_sent_uid, updated_at)
             VALUES (?1, ?2, ?3, ?4, datetime('now'))
             ON CONFLICT(account_id, sent_folder) DO UPDATE SET
                uidvalidity = excluded.uidvalidity,
                last_sent_uid = excluded.last_sent_uid,
                updated_at = excluded.updated_at",
            params![
                account_id,
                plan.sent_folder,
                plan.uidvalidity.map(|v| v as i64),
                plan.new_watermark as i64
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACC: &str = "acc-1";
    const SENT: &str = "[Gmail]/Sent Mail";

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id,email,provider,imap_host,smtp_host)
             VALUES (?1,'me@example.com','gmail','imap.example.com','smtp.example.com')",
            params![ACC],
        )
        .unwrap();
        conn
    }

    fn msg(conn: &Connection, folder: &str, uid: u32, date: &str, root: &str, is_read: bool) {
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, subject, date, is_read, thread_root_id)
             VALUES (?1, ?2, ?3, 'Re: Check In', ?4, ?5, ?6)",
            params![ACC, folder, uid as i64, date, is_read as i32, root],
        )
        .unwrap();
    }

    fn is_read(conn: &Connection, uid: u32) -> bool {
        conn.query_row(
            "SELECT is_read FROM messages WHERE account_id = ?1 AND folder_name = 'INBOX' AND uid = ?2",
            params![ACC, uid as i64],
            |r| r.get::<_, i32>(0),
        )
        .unwrap()
            != 0
    }

    fn run(conn: &Connection) -> Vec<u32> {
        let p = plan(conn, ACC, SENT).unwrap();
        commit(conn, ACC, &p, &p.inbox_uids).unwrap();
        p.inbox_uids
    }

    #[test]
    fn reply_marks_earlier_messages_in_thread_read() {
        let conn = setup();
        msg(&conn, "INBOX", 1, "2026-12-11T22:15:08+00:00", "<t1@x>", false);
        msg(&conn, "INBOX", 2, "2026-12-11T22:16:51+00:00", "<t1@x>", false);
        msg(&conn, "INBOX", 3, "2026-12-11T22:00:00+00:00", "<other@x>", false);
        msg(&conn, SENT, 10, "2026-12-12T14:00:04+00:00", "<t1@x>", true);
        assert_eq!(run(&conn), vec![1, 2]);
        assert!(is_read(&conn, 1) && is_read(&conn, 2));
        assert!(!is_read(&conn, 3), "other threads are untouched");
    }

    #[test]
    fn message_arriving_after_the_reply_stays_unread() {
        let conn = setup();
        msg(&conn, SENT, 10, "2026-12-12T14:00:04+00:00", "<t1@x>", true);
        msg(&conn, "INBOX", 1, "2026-12-12T15:00:00+00:00", "<t1@x>", false);
        assert!(run(&conn).is_empty());
    }

    #[test]
    fn mail_to_yourself_is_not_its_own_reply() {
        let conn = setup();
        msg(&conn, "INBOX", 1, "2026-12-01T13:08:00+00:00", "<self@x>", false);
        msg(&conn, SENT, 10, "2026-12-01T13:08:00+00:00", "<self@x>", true);
        assert!(run(&conn).is_empty());
    }

    #[test]
    fn subject_fallback_roots_never_match() {
        let conn = setup();
        msg(&conn, "INBOX", 1, "2026-12-01T10:00:00+00:00", "uid:INBOX:1", false);
        msg(&conn, SENT, 10, "2026-12-02T10:00:00+00:00", "uid:INBOX:1", true);
        assert!(run(&conn).is_empty());
    }

    #[test]
    fn marking_unread_by_hand_sticks_after_the_reply_was_handled() {
        let conn = setup();
        msg(&conn, "INBOX", 1, "2026-12-11T22:15:08+00:00", "<t1@x>", false);
        msg(&conn, SENT, 10, "2026-12-12T14:00:04+00:00", "<t1@x>", true);
        assert_eq!(run(&conn), vec![1]);
        conn.execute("UPDATE messages SET is_read = 0 WHERE folder_name = 'INBOX' AND uid = 1", [])
            .unwrap();
        assert!(run(&conn).is_empty(), "same reply is not acted on twice");
        // A new reply in the same thread does count again.
        msg(&conn, SENT, 11, "2026-12-13T09:00:00+00:00", "<t1@x>", true);
        assert_eq!(run(&conn), vec![1]);
    }

    #[test]
    fn partial_server_failure_keeps_watermark_for_retry() {
        let conn = setup();
        msg(&conn, "INBOX", 1, "2026-12-11T10:00:00+00:00", "<t1@x>", false);
        msg(&conn, "INBOX", 2, "2026-12-11T11:00:00+00:00", "<t1@x>", false);
        msg(&conn, SENT, 10, "2026-12-12T10:00:00+00:00", "<t1@x>", true);
        let p = plan(&conn, ACC, SENT).unwrap();
        commit(&conn, ACC, &p, &[1]).unwrap();
        assert_eq!(run(&conn), vec![2], "the unmarked one is retried");
    }

    #[test]
    fn uidvalidity_change_skips_without_marking() {
        let conn = setup();
        conn.execute(
            "INSERT INTO sync_state (account_id, folder_name, last_uid, uidvalidity) VALUES (?1, ?2, 0, 5)",
            params![ACC, SENT],
        )
        .unwrap();
        msg(&conn, SENT, 10, "2026-12-01T10:00:00+00:00", "<old@x>", true);
        run(&conn);
        conn.execute("UPDATE sync_state SET uidvalidity = 6", []).unwrap();
        msg(&conn, "INBOX", 1, "2026-12-11T10:00:00+00:00", "<t1@x>", false);
        msg(&conn, SENT, 3, "2026-12-12T10:00:00+00:00", "<t1@x>", true);
        assert!(run(&conn).is_empty());
        msg(&conn, SENT, 20, "2026-12-13T10:00:00+00:00", "<t1@x>", true);
        assert_eq!(run(&conn), vec![1], "works again from the new watermark");
    }
}

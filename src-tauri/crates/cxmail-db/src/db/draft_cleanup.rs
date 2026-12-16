//! Invalidate old reply drafts without destroying unsent work on IMAP.
//! Sent and Drafts can sync in either order. Deriving membership at read time
//! also covers old mail, foreign drafts without a CXMail ID and cache rebuilds.
//! A local SMTP acknowledgement covers the gap before Sent sync (and accounts
//! whose SMTP server never files a Sent copy).

use crate::error::AppError;
use cxmail_core::mail::message_id::normalize_message_id;
use rusqlite::{params, Connection};

pub(crate) fn create_schema(conn: &Connection) -> rusqlite::Result<()> {
    // Start with the small set of Drafts folders, then probe the account/root
    // index for Sent evidence. Never use a stitched subject-only thread or
    // infer a send from a From address. NULL/invalid dates fail open.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS draft_reply_cutoffs (
            account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
            thread_root_id TEXT NOT NULL,
            accepted_at REAL NOT NULL,
            PRIMARY KEY(account_id, thread_root_id)
         ) WITHOUT ROWID;
         CREATE VIEW IF NOT EXISTS superseded_drafts AS
         SELECT d.id, d.account_id, d.folder_name, d.uid
           FROM folders df CROSS JOIN messages d
             ON d.account_id=df.account_id AND d.folder_name=df.name
          WHERE df.folder_type='drafts'
            AND trim(d.thread_root_id) GLOB '<?*@?*>'
            AND (length(trim(d.in_reply_to))>0 OR length(trim(d.reference_ids))>0)
            AND (EXISTS (
                SELECT 1 FROM draft_reply_cutoffs c
                 WHERE c.account_id=d.account_id AND c.thread_root_id=d.thread_root_id
                   AND c.accepted_at > julianday(d.date)
            ) OR EXISTS (
                SELECT 1 FROM messages s
                JOIN folders sf ON sf.account_id=s.account_id AND sf.name=s.folder_name
                 WHERE s.account_id=d.account_id AND s.thread_root_id=d.thread_root_id
                   AND sf.folder_type='sent'
                   AND (length(trim(s.in_reply_to))>0 OR length(trim(s.reference_ids))>0)
                   AND julianday(s.date) > julianday(d.date)
            ));",
    )
}

/// Called only after SMTP acceptance. Never derive this time from a scheduled
/// delivery date, which can be hours away from actual submission.
pub fn record_reply(
    conn: &Connection,
    account: &str,
    references: Option<&str>,
    in_reply_to: Option<&str>,
) -> rusqlite::Result<()> {
    let Some(root) = references
        .and_then(normalize_message_id)
        .or_else(|| in_reply_to.and_then(normalize_message_id))
    else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO draft_reply_cutoffs(account_id, thread_root_id, accepted_at)
         VALUES (?1, ?2, julianday('now'))
         ON CONFLICT(account_id, thread_root_id) DO UPDATE SET
            accepted_at=MAX(accepted_at,excluded.accepted_at)",
        params![account, root],
    )?;
    Ok(())
}

pub fn ensure_current(
    conn: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
) -> Result<(), AppError> {
    if conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM superseded_drafts
            WHERE account_id=?1 AND folder_name=?2 AND uid=?3)",
        params![account, folder, uid],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AppError::General(
            "A newer reply was sent in this conversation. Start a new reply from the thread."
                .into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{messages, scheduled, schema, search};

    const ROOT: &str = "<root@example.org>";
    const DRAFTS: &str = "Brouillons";
    const SENT: &str = "Envoyés";

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        schema::initialize(&conn).unwrap();
        for account in ["a", "b"] {
            conn.execute(
                "INSERT INTO accounts(id,email,provider,imap_host,smtp_host)
                 VALUES (?1,?1||'@example.org','imap','imap.example.org','smtp.example.org')",
                [account],
            )
            .unwrap();
            for (name, kind) in [(DRAFTS, "drafts"), (SENT, "sent"), ("INBOX", "inbox")] {
                conn.execute(
                    "INSERT INTO folders(account_id,name,folder_type) VALUES (?1,?2,?3)",
                    params![account, name, kind],
                )
                .unwrap();
            }
        }
        conn
    }

    fn seed(c: &Connection, account: &str, folder: &str, uid: u32, date: &str) {
        c.execute(
            "INSERT INTO messages(account_id,folder_name,uid,message_id,thread_root_id,
                reference_ids,in_reply_to,date,subject,is_read)
             VALUES (?1,?2,?3,'<'||?2||?3||'@example.org>',?4,?4,'<parent@example.org>',?5,'Budget',1)",
            params![account, folder, uid, ROOT, date],
        ).unwrap();
    }

    #[test]
    fn each_send_retires_every_earlier_alternative_across_lists_threads_and_search() {
        let c = setup();
        seed(&c, "a", "INBOX", 1, "2026-12-01T08:00:00Z");
        seed(&c, "a", DRAFTS, 2, "2026-12-01T10:01:00+01:00");
        seed(&c, "a", DRAFTS, 3, "2026-12-01T09:02:00Z");
        seed(&c, "a", "INBOX", 4, "2026-12-01T09:10:00Z");
        let list = || {
            messages::list_all_inboxes(&c, 0, 20, None, None, false)
                .unwrap()
                .0
        };
        assert_eq!(
            list()[0].thread_draft_count,
            2,
            "incoming mail is not a send"
        );
        seed(&c, "a", SENT, 5, "2026-12-01 09:11:00");
        // Late sync of another device's copy, then a genuinely new reply.
        seed(&c, "a", DRAFTS, 6, "2026-12-01T09:03:00Z");
        seed(&c, "a", DRAFTS, 7, "2026-12-01T09:11:00.500Z");
        assert_eq!(list()[0].thread_draft_count, 1);
        assert_eq!(list()[0].thread_count, 2);
        assert_eq!(messages::get_thread(&c, "a", ROOT).unwrap().len(), 4);
        assert_eq!(
            messages::get_thread_with_ids(&c, "a", ROOT).unwrap().len(),
            4
        );
        assert_eq!(
            messages::get_thread_uids_in_folder(&c, "a", DRAFTS, ROOT).unwrap(),
            [7]
        );
        let drafts = || messages::list_by_folder(&c, "a", DRAFTS, 0, 10, None, false).unwrap();
        assert_eq!(drafts().0[0].uid, 7);
        let hits = || {
            search::search(
                &c,
                &search::SearchFilters {
                    folder: Some("drafts".into()),
                    keywords: Some("Budget".into()),
                    ..Default::default()
                },
                20,
                0,
                false,
            )
            .unwrap()
        };
        assert_eq!(hits().len(), 1);
        assert_eq!(hits()[0].uid, 7);
        seed(&c, "a", SENT, 8, "2026-12-01T09:12:00Z");
        assert_eq!(list()[0].thread_draft_count, 0);
        assert_eq!(drafts().1, 0);
        assert!(hits().is_empty());
        assert_eq!(messages::get_thread(&c, "a", ROOT).unwrap().len(), 4);
        assert_eq!(
            messages::get_uids_for_folder(&c, "a", DRAFTS)
                .unwrap()
                .len(),
            4
        );
    }

    #[test]
    fn preserves_ambiguous_dates_other_accounts_and_subject_only_matches() {
        let c = setup();
        seed(&c, "b", DRAFTS, 1, "2026-01-01");
        for (uid, date) in [
            (1, "2026-01-01"),
            (2, "bad"),
            (3, "2026-01-02"),
            (4, "2026-01-01"),
            (5, "2026-01-01"),
        ] {
            seed(&c, "a", DRAFTS, uid, date);
        }
        c.execute(
            "UPDATE messages SET in_reply_to=NULL,reference_ids=NULL WHERE uid=4",
            [],
        )
        .unwrap();
        c.execute(
            "UPDATE messages SET thread_root_id='<other@example.org>' WHERE uid=5",
            [],
        )
        .unwrap();
        seed(&c, "a", SENT, 6, "2026-01-02");
        c.execute(
            "UPDATE messages SET in_reply_to=NULL,reference_ids=NULL WHERE uid=6",
            [],
        )
        .unwrap();
        assert!(ensure_current(&c, "a", DRAFTS, 1).is_ok());
        seed(&c, "a", SENT, 7, "2026-01-02");
        assert!(ensure_current(&c, "a", DRAFTS, 1).is_err());
        assert!(ensure_current(&c, "b", DRAFTS, 1).is_ok());
        for uid in 2..=5 {
            ensure_current(&c, "a", DRAFTS, uid).unwrap();
        }
    }

    #[test]
    fn only_confirmed_delivery_invalidates_before_a_sent_copy_exists() {
        let c = setup();
        seed(&c, "a", DRAFTS, 1, "2020-01-01");
        seed(&c, "a", DRAFTS, 2, "2999-01-01");
        let json = r#"{"references":"<root@example.org> <parent@example.org>","in_reply_to":"<parent@example.org>"}"#;
        let held = scheduled::hold(&c, "a", json, 5).unwrap();
        scheduled::undo(&c, held).unwrap();
        for outcome in ["failed", "uncertain", "accepted"] {
            let id = scheduled::insert(&c, "a", json, "2000-01-01").unwrap();
            let row = scheduled::get_by_id(&c, id).unwrap().unwrap();
            assert!(scheduled::claim(&c, &row, true).unwrap());
            ensure_current(&c, "a", DRAFTS, 1).unwrap();
            match outcome {
                "failed" => scheduled::finish(&c, id, Some("failed")).unwrap(),
                "uncertain" => scheduled::uncertain(&c, id).unwrap(),
                _ => scheduled::finish(&c, id, None).unwrap(),
            }
        }
        assert!(ensure_current(&c, "a", DRAFTS, 1).is_err());
        ensure_current(&c, "a", DRAFTS, 2).unwrap();
    }
}

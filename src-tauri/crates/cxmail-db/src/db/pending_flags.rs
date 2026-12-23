//! Durable Seen/Flagged intent. A UID is only meaningful in one UIDVALIDITY
//! epoch. Deleting the message (including a folder reset) deletes its intent.
use crate::error::AppError;
use rusqlite::{params, Connection};

pub fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS pending_flags (
            account_id TEXT NOT NULL, folder_name TEXT NOT NULL,
            uidvalidity INTEGER NOT NULL, uid INTEGER NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('seen','star')),
            desired INTEGER NOT NULL, revision TEXT NOT NULL,
            acknowledged INTEGER,
            PRIMARY KEY(account_id,folder_name,uidvalidity,uid,kind),
            FOREIGN KEY(account_id,folder_name,uid) REFERENCES messages(account_id,folder_name,uid) ON DELETE CASCADE
        ) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS pending_flag_work ON pending_flags(acknowledged);
        CREATE TRIGGER IF NOT EXISTS pending_flag_overlay AFTER UPDATE OF is_read, is_flagged ON messages
        WHEN EXISTS (SELECT 1 FROM pending_flags f
             WHERE f.account_id=NEW.account_id AND f.folder_name=NEW.folder_name AND f.uid=NEW.uid
               AND (acknowledged IS NULL OR acknowledged >= unixepoch()-120)
               AND desired != CASE kind WHEN 'seen' THEN NEW.is_read ELSE NEW.is_flagged END)
        BEGIN
            UPDATE messages SET
                is_read=COALESCE((SELECT desired FROM pending_flags f WHERE f.account_id=NEW.account_id AND f.folder_name=NEW.folder_name AND f.uid=NEW.uid AND kind='seen' AND (acknowledged IS NULL OR acknowledged >= unixepoch()-120)), NEW.is_read),
                is_flagged=COALESCE((SELECT desired FROM pending_flags f WHERE f.account_id=NEW.account_id AND f.folder_name=NEW.folder_name AND f.uid=NEW.uid AND kind='star' AND (acknowledged IS NULL OR acknowledged >= unixepoch()-120)), NEW.is_flagged)
            WHERE account_id=NEW.account_id AND folder_name=NEW.folder_name AND uid=NEW.uid;
        END;"
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flag {
    Seen,
    Star,
}

#[derive(Debug)]
pub struct Change {
    pub account: String,
    pub folder: String,
    pub epoch: u32,
    pub uid: u32,
    pub flag: Flag,
    pub desired: bool,
    revision: String,
}

pub fn enqueue(
    conn: &mut Connection,
    account: &str,
    folder: &str,
    uids: &[u32],
    flag: Flag,
    desired: bool,
) -> Result<(), AppError> {
    if account.is_empty()
        || folder.is_empty()
        || folder.contains(['\0', '\r', '\n'])
        || uids.contains(&0)
    {
        return Err(AppError::General(
            "Invalid mailbox or message identity.".into(),
        ));
    }
    if uids.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if super::old_mail::is_old(folder) {
        // No server has this folder, so the change is only ours to keep.
        let sql = match flag {
            Flag::Seen => "UPDATE messages SET is_read=?4 WHERE account_id=?1 AND folder_name=?2 AND uid=?3",
            Flag::Star => "UPDATE messages SET is_flagged=?4 WHERE account_id=?1 AND folder_name=?2 AND uid=?3",
        };
        for uid in uids {
            tx.execute(sql, params![account, folder, uid, desired])?;
        }
        tx.commit()?;
        return Ok(());
    }
    let epoch: Option<u32> = tx.query_row(
        "SELECT (SELECT uidvalidity FROM sync_state WHERE account_id=?1 AND folder_name=?2)",
        params![account, folder],
        |r| r.get(0),
    )?;
    let epoch = epoch
        .filter(|n| *n != 0)
        .ok_or_else(|| AppError::General("Sync this folder before changing flags.".into()))?;
    let (kind, sql) = match flag {
        Flag::Seen => (
            "seen",
            "UPDATE messages SET is_read=?4 WHERE account_id=?1 AND folder_name=?2 AND uid=?3",
        ),
        Flag::Star => (
            "star",
            "UPDATE messages SET is_flagged=?4 WHERE account_id=?1 AND folder_name=?2 AND uid=?3",
        ),
    };
    for uid in uids {
        tx.execute(
            "INSERT INTO pending_flags(account_id,folder_name,uidvalidity,uid,kind,desired,revision)
             VALUES(?1,?2,?3,?4,?5,?6,lower(hex(randomblob(16))))
             ON CONFLICT(account_id,folder_name,uidvalidity,uid,kind) DO UPDATE SET
                 desired=excluded.desired, revision=excluded.revision, acknowledged=NULL",
            params![account,folder,epoch,uid,kind,desired])?;
        if tx.execute(sql, params![account, folder, uid, desired])? != 1 {
            return Err(AppError::NotFound(
                "Message is no longer in this folder.".into(),
            ));
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn count(conn: &Connection) -> Result<u32, AppError> {
    Ok(conn.query_row(
        "SELECT count(*) FROM pending_flags WHERE acknowledged IS NULL",
        [],
        |r| r.get(0),
    )?)
}

pub fn pending(conn: &Connection) -> Result<Vec<Change>, AppError> {
    // Keep a short acknowledgement barrier for FETCH batches that started
    // before STORE succeeded. Never submit acknowledged operations again.
    conn.execute(
        "DELETE FROM pending_flags WHERE acknowledged < unixepoch()-120",
        [],
    )?;
    let mut stmt = conn.prepare(
        "SELECT account_id,folder_name,uidvalidity,uid,kind,desired,revision FROM pending_flags
         WHERE acknowledged IS NULL ORDER BY account_id,folder_name,uidvalidity,uid,kind",
    )?;
    let pending = stmt
        .query_map([], |r| {
            Ok(Change {
                account: r.get(0)?,
                folder: r.get(1)?,
                epoch: r.get(2)?,
                uid: r.get(3)?,
                flag: if r.get::<_, String>(4)? == "seen" {
                    Flag::Seen
                } else {
                    Flag::Star
                },
                desired: r.get(5)?,
                revision: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(pending)
}

pub fn current(conn: &Connection, change: &Change) -> Result<bool, AppError> {
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM pending_flags WHERE account_id=?1 AND folder_name=?2 AND uidvalidity=?3 AND uid=?4 AND revision=?5 AND acknowledged IS NULL)",
        params![change.account,change.folder,change.epoch,change.uid,change.revision],|r| r.get(0))?)
}

pub fn acknowledge(conn: &Connection, change: &Change) -> Result<(), AppError> {
    conn.execute("UPDATE pending_flags SET acknowledged=unixepoch() WHERE account_id=?1 AND folder_name=?2 AND uidvalidity=?3 AND uid=?4 AND revision=?5",
        params![change.account,change.folder,change.epoch,change.uid,change.revision])?;
    Ok(())
}

/// Forget one change that turned out to be about another email.
pub fn withdraw(conn: &Connection, change: &Change) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM pending_flags WHERE account_id=?1 AND folder_name=?2 AND uidvalidity=?3 AND uid=?4 AND revision=?5",
        params![change.account, change.folder, change.epoch, change.uid, change.revision],
    )?;
    Ok(())
}

pub fn invalidate(conn: &Connection, change: &Change) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM pending_flags WHERE account_id=?1 AND folder_name=?2 AND uidvalidity=?3",
        params![change.account, change.folder, change.epoch],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON;
          CREATE TABLE messages(account_id TEXT, folder_name TEXT, uid INTEGER, is_read INTEGER, is_flagged INTEGER, UNIQUE(account_id,folder_name,uid));
          CREATE TABLE sync_state(account_id TEXT,folder_name TEXT,uidvalidity INTEGER);
          INSERT INTO sync_state VALUES('a','INBOX',23);
          INSERT INTO messages VALUES('a','INBOX',7,0,0);").unwrap();
        create_tables(&c).unwrap();
        create_tables(&c).unwrap();
        c
    }

    #[test]
    fn stale_fetch_and_stale_ack_cannot_undo_the_latest_intent() {
        let mut c = db();
        enqueue(&mut c, "a", "INBOX", &[7], Flag::Seen, true).unwrap();
        let first = pending(&c).unwrap().remove(0);
        enqueue(&mut c, "a", "INBOX", &[7], Flag::Seen, false).unwrap();
        enqueue(&mut c, "a", "INBOX", &[7], Flag::Star, true).unwrap();
        acknowledge(&c, &first).unwrap();
        assert!(!current(&c, &first).unwrap());
        assert_eq!(count(&c).unwrap(), 2);
        for acknowledged in [false, true] {
            if acknowledged {
                for job in pending(&c).unwrap() {
                    acknowledge(&c, &job).unwrap();
                }
                assert_eq!(count(&c).unwrap(), 0);
            }
            crate::db::messages::apply_server_flags(&c, "a", "INBOX", &[(7, true, false)]).unwrap();
            let flags: (bool, bool) = c
                .query_row("SELECT is_read,is_flagged FROM messages", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(flags, (false, true));
        }
    }

    #[test]
    fn reset_and_missing_messages_never_transfer_intent() {
        let mut c = db();
        assert!(enqueue(&mut c, "a", "INBOX", &[7, 8], Flag::Seen, true).is_err());
        assert_eq!(count(&c).unwrap(), 0);
        enqueue(&mut c, "a", "INBOX", &[7], Flag::Seen, true).unwrap();
        let old = pending(&c).unwrap().remove(0);
        c.execute_batch("DELETE FROM messages; UPDATE sync_state SET uidvalidity=24; INSERT INTO messages VALUES('a','INBOX',7,0,0);").unwrap();
        assert_eq!(count(&c).unwrap(), 0);
        enqueue(&mut c, "a", "INBOX", &[7], Flag::Seen, true).unwrap();
        invalidate(&c, &old).unwrap();
        assert_eq!(pending(&c).unwrap()[0].epoch, 24);
    }
}

//! Mail kept from a mailbox the server has replaced (gotcha #75).
//!
//! An IMAP UID means something only inside one mailbox. When an account is
//! deleted and made again under the same address, the new mailbox starts at
//! UID 1, and Gmail gives it the same UIDVALIDITY. The rows stored here then
//! name mail that no longer exists, while their UIDs name somebody else's
//! message on the server: anything done to one of them would hit the other.
//!
//! So those rows move to a folder that exists only on this Mac. They stay
//! readable and searchable, and [`check_on_server`] keeps them away from IMAP.

use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

/// `folders.folder_type` of a folder that exists only on this Mac.
pub const FOLDER_TYPE: &str = "old";

/// Says nothing about what's inside: several queries take a folder NAME with
/// "sent" or "draft" in it for the account's own.
const PREFIX: &str = "CXMail old mail ";

/// Tables whose rows are about the server's mailbox, not about the mail in it:
/// how far it was read, what to tell it, and which draft has which number there.
/// They are cleared, also when the folder has no mail to keep. Every other table
/// keyed by folder moves with the mail.
const ABOUT_THE_SERVER: [(&str, &str); 4] = [
    ("pending_flags", "folder_name"),
    ("sync_state", "folder_name"),
    ("drafts", "folder_name"),
    ("reply_read_watermarks", "sent_folder"),
];

/// Tables that point at one message by folder and UID under other column names.
const POINTERS: [(&str, &str, &str); 2] = [
    ("campaign_recipients", "reply_account_id", "reply_folder_name"),
    ("ai_draft_origins", "account_id", "matched_folder"),
];

/// Columns that name a conversation or a message, which is `uid:<folder>:<uid>`
/// for one that came without a Message-ID.
const NAMES: [(&str, &str, &str); 5] = [
    ("messages", "account_id", "thread_root_id"),
    ("campaign_recipients", "reply_account_id", "reply_thread_root_id"),
    ("draft_reply_cutoffs", "account_id", "thread_root_id"),
    ("nudge_dismissals", "account_id", "thread_key"),
    ("message_risk", "account_id", "message_key"),
];

/// Is `folder` one that [`set_aside`] made?
pub fn is_old(folder: &str) -> bool {
    number(folder).is_some()
}

fn number(folder: &str) -> Option<u32> {
    folder.strip_prefix(PREFIX)?.parse().ok()
}

/// Refuse to take an old folder to the server, which doesn't have it.
pub fn check_on_server(folder: &str) -> Result<(), AppError> {
    if is_old(folder) {
        return Err(AppError::General(
            "This is old mail from a mailbox that has since been replaced. It's only on this Mac, \
             so you can read what was saved, but not change it or download the rest."
                .into(),
        ));
    }
    Ok(())
}

/// The Message-ID of each of `uids` that is stored, newest first.
pub fn message_ids(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    uids: &[u32],
) -> Result<Vec<(u32, Option<String>)>, AppError> {
    let mut found = Vec::with_capacity(uids.len());
    for uids in uids.chunks(500) {
        let list = uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let mut stmt = conn.prepare(&format!(
            "SELECT uid, message_id FROM messages
              WHERE uid IN ({list}) AND account_id = ?1 AND folder_name = ?2 ORDER BY uid DESC"
        ))?;
        let rows = stmt.query_map([account_id, folder], |r| Ok((r.get(0)?, r.get(1)?)))?;
        for row in rows {
            found.push(row?);
        }
    }
    Ok(found)
}

/// Move what is stored for `folder` into an old folder, so that it starts again
/// from the server. Returns what the new folder is called.
///
/// `generation` is the `sync_state` row the caller judged the folder by. If it
/// is gone, somebody else has already done this and the rows here are the new
/// mailbox's: nothing moves, and the answer is None.
pub fn set_aside(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    generation: i64,
) -> Result<Option<String>, AppError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if !super::sync_state::is_current(&tx, generation)? {
        return Ok(None);
    }
    // Children name their message by folder and UID, with no ON UPDATE rule.
    tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;

    let next = {
        let mut stmt = tx.prepare(
            "SELECT name FROM folders WHERE account_id = ?1
             UNION SELECT folder_name FROM messages WHERE account_id = ?1",
        )?;
        let names = stmt.query_map([account_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        names.iter().filter_map(|n| number(n)).max().unwrap_or(0) + 1
    };
    let to = format!("{PREFIX}{next}");
    let shown = label(&tx, account_id, folder)?;

    forget_the_server(&tx, account_id, folder)?;
    if folder.eq_ignore_ascii_case("INBOX") {
        // Nobody deletes an INBOX, so the whole account was made again. The
        // other folders are judged one by one as they sync. Until then their
        // UIDVALIDITY is unknown, so none of their mail is deleted unproven. A
        // new row, so that a sync already under way can't put the old value back.
        tx.execute(
            "INSERT OR REPLACE INTO sync_state (account_id, folder_name, last_uid, last_synced)
             SELECT account_id, folder_name, last_uid, last_synced FROM sync_state WHERE account_id = ?1",
            [account_id],
        )?;
    }
    tx.execute(
        "UPDATE folders SET unread_count = 0, total_count = 0, uidvalidity = NULL, uidnext = NULL
          WHERE account_id = ?1 AND name = ?2",
        [account_id, folder],
    )?;
    tx.execute(
        "INSERT INTO folders (account_id, name, display_name, folder_type) VALUES (?1, ?2, ?3, ?4)",
        [account_id, &to, &shown, FOLDER_TYPE],
    )?;
    let tables = keyed_by_folder(&tx)?;
    let by_folder = tables.iter().map(|t| (t.as_str(), "account_id", "folder_name"));
    for (table, account, column) in by_folder.chain(POINTERS) {
        tx.execute(
            &format!("UPDATE \"{table}\" SET {column} = ?3 WHERE {account} = ?1 AND {column} = ?2"),
            [account_id, folder, &to],
        )?;
    }
    // The new mailbox is about to use the same folder and UIDs again.
    for (table, account, column) in NAMES {
        tx.execute(
            &format!(
                "UPDATE {table} SET {column} = 'uid:' || ?3 || substr({column}, length(?2) + 5)
                  WHERE {account} = ?1 AND substr({column}, 1, length(?2) + 5) = 'uid:' || ?2 || ':'"
            ),
            [account_id, folder, &to],
        )?;
    }
    tx.commit()?;
    Ok(Some(shown))
}

/// Forget what was noted about `folder` on the server: its numbers start again.
pub(super) fn forget_the_server(conn: &Connection, account_id: &str, folder: &str) -> Result<(), AppError> {
    super::reply_read::create_tables(conn)?;
    for (table, column) in ABOUT_THE_SERVER {
        conn.execute(&format!("DELETE FROM {table} WHERE account_id = ?1 AND {column} = ?2"), [account_id, folder])?;
    }
    Ok(())
}

/// Every table with an `account_id` and a `folder_name`, read from the database
/// so a table added later can't be forgotten.
fn keyed_by_folder(conn: &Connection) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT m.name FROM sqlite_master m
          WHERE m.type = 'table'
            AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name = 'account_id')
            AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name = 'folder_name')
          ORDER BY m.name",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// "Old Inbox", "Old Sent Mail", then "Old Inbox 2" if it happens again.
fn label(conn: &Connection, account_id: &str, folder: &str) -> Result<String, AppError> {
    let shown = if folder.eq_ignore_ascii_case("INBOX") {
        "Inbox"
    } else {
        folder.strip_prefix("[Gmail]/").unwrap_or(folder)
    };
    let mut label = format!("Old {shown}");
    let mut n = 1;
    while conn
        .query_row(
            "SELECT 1 FROM folders WHERE account_id = ?1 AND display_name = ?2",
            params![account_id, label],
            |_| Ok(()),
        )
        .optional()?
        .is_some()
    {
        n += 1;
        label = format!("Old {shown} {n}");
    }
    Ok(label)
}

#[cfg(test)]
mod tests;

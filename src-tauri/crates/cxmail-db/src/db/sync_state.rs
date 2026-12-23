use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

#[derive(Debug, Clone, Default)]
pub struct SyncStateRow {
    /// Changes when the folder starts again from nothing: what was worked out
    /// from an earlier row says nothing about the mail there now.
    pub generation: i64,
    pub account_id: String,
    pub folder_name: String,
    pub last_uid: u32,
    pub uidvalidity: Option<u32>,
    pub last_synced: Option<String>,
    pub last_flags_reconciled_at: Option<String>,
    pub last_existence_reconciled_at: Option<String>,
    pub last_error: Option<String>,
    pub last_error_at: Option<String>,
}

pub fn get(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
) -> Result<Option<SyncStateRow>, AppError> {
    conn.query_row(
        "SELECT account_id, folder_name, last_uid, uidvalidity, last_synced,
                last_flags_reconciled_at, last_existence_reconciled_at,
                last_error, last_error_at, id
         FROM sync_state
         WHERE account_id = ?1 AND folder_name = ?2",
        params![account_id, folder_name],
        |row| {
            Ok(SyncStateRow {
                account_id: row.get(0)?,
                folder_name: row.get(1)?,
                last_uid: row.get::<_, i64>(2)? as u32,
                uidvalidity: row.get(3)?,
                last_synced: row.get(4)?,
                last_flags_reconciled_at: row.get(5)?,
                last_existence_reconciled_at: row.get(6)?,
                last_error: row.get(7)?,
                last_error_at: row.get(8)?,
                generation: row.get(9)?,
            })
        },
    )
    .optional()
    .map_err(AppError::Database)
}

pub fn seed_if_missing_from_local_max(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
) -> Result<SyncStateRow, AppError> {
    if let Some(state) = get(conn, account_id, folder_name)? {
        return Ok(state);
    }

    let last_uid: u32 = conn.query_row(
        "SELECT COALESCE(MAX(uid), 0) FROM messages WHERE account_id = ?1 AND folder_name = ?2",
        params![account_id, folder_name],
        |row| row.get::<_, i64>(0).map(|value| value as u32),
    )?;

    conn.execute(
        "INSERT INTO sync_state (account_id, folder_name, last_uid)
         VALUES (?1, ?2, ?3)",
        params![account_id, folder_name, last_uid],
    )?;

    get(conn, account_id, folder_name)?
        .ok_or_else(|| AppError::General("Failed to seed sync_state row".to_string()))
}

/// Is the folder still the one this row was read from?
pub fn is_current(conn: &Connection, generation: i64) -> Result<bool, AppError> {
    Ok(conn.query_row("SELECT EXISTS (SELECT 1 FROM sync_state WHERE id = ?1)", [generation], |r| r.get(0))?)
}

/// Record that a sync has fetched everything up to `last_uid`. Refused when the
/// folder has started again since the sync was planned: another process is
/// loading it from UID 1, and this would skip the part it hasn't reached.
///
/// `last_synced` stays empty until [`finish`] has set it once: a folder that is
/// still being filled has mail that isn't news.
pub fn advance(conn: &Connection, generation: i64, last_uid: u32, uidvalidity: u32) -> Result<(), AppError> {
    record_progress(conn, generation, last_uid, uidvalidity, false)
}

/// [`advance`] for the end of a sync: the folder has everything now.
pub fn finish(conn: &Connection, generation: i64, last_uid: u32, uidvalidity: u32) -> Result<(), AppError> {
    record_progress(conn, generation, last_uid, uidvalidity, true)
}

fn record_progress(
    conn: &Connection,
    generation: i64,
    last_uid: u32,
    uidvalidity: u32,
    complete: bool,
) -> Result<(), AppError> {
    let kept = conn.execute(
        "UPDATE sync_state SET last_uid = ?2, uidvalidity = ?3,
                last_synced = CASE WHEN ?4 OR last_synced IS NOT NULL THEN datetime('now') END,
                last_error = NULL, last_error_at = NULL
          WHERE id = ?1",
        params![generation, last_uid, uidvalidity, complete],
    )?;
    if kept == 0 {
        return Err(reloaded());
    }
    Ok(())
}

fn reloaded() -> AppError {
    AppError::General("This folder was reloaded while it was syncing. The next sync carries on from there.".into())
}

/// Forget a folder's messages, because the server has given the same mail new
/// numbers. Does nothing when another process already has (`generation`).
pub fn start_over(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
    generation: i64,
) -> Result<(), AppError> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if is_current(&tx, generation)? {
        super::messages::delete_folder_cache(&tx, account_id, folder_name)?;
        // This row too. The next sync makes a new one, for a folder that was
        // never synced.
        super::old_mail::forget_the_server(&tx, account_id, folder_name)?;
        tx.commit()?;
    }
    Ok(())
}

/// Set a folder's progress outright. A sync uses [`advance`] and [`finish`].
pub fn upsert_success(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
    last_uid: u32,
    uidvalidity: u32,
) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO sync_state (
            account_id, folder_name, last_uid, uidvalidity, last_synced, last_error, last_error_at
         ) VALUES (?1, ?2, ?3, ?4, datetime('now'), NULL, NULL)
         ON CONFLICT(account_id, folder_name) DO UPDATE SET
            last_uid = excluded.last_uid,
            uidvalidity = excluded.uidvalidity,
            last_synced = excluded.last_synced,
            last_error = NULL,
            last_error_at = NULL",
        params![account_id, folder_name, last_uid, uidvalidity],
    )?;
    Ok(())
}

pub fn record_error(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
    error: &str,
) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO sync_state (
            account_id, folder_name, last_error, last_error_at
         ) VALUES (?1, ?2, ?3, datetime('now'))
         ON CONFLICT(account_id, folder_name) DO UPDATE SET
            last_error = excluded.last_error,
            last_error_at = excluded.last_error_at",
        params![account_id, folder_name, error],
    )?;
    Ok(())
}

/// Have the next sync read the whole folder again. The mail stays, so its
/// `last_synced` does too. A new id, because a sync that is under way would put
/// `last_uid` back where it was: see `generation`.
pub fn read_again(conn: &Connection, generation: i64, uidvalidity: u32) -> Result<(), AppError> {
    let kept = conn.execute(
        "INSERT OR REPLACE INTO sync_state (account_id, folder_name, last_uid, uidvalidity, last_synced, last_error, last_error_at)
         SELECT account_id, folder_name, 0, ?2, last_synced, last_error, last_error_at FROM sync_state WHERE id = ?1",
        params![generation, uidvalidity],
    )?;
    if kept == 0 {
        return Err(reloaded());
    }
    Ok(())
}

pub fn mark_flags_reconciled(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE sync_state
         SET last_flags_reconciled_at = datetime('now')
         WHERE account_id = ?1 AND folder_name = ?2",
        params![account_id, folder_name],
    )?;
    Ok(())
}

pub fn mark_existence_reconciled(
    conn: &Connection,
    account_id: &str,
    folder_name: &str,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE sync_state
         SET last_existence_reconciled_at = datetime('now')
         WHERE account_id = ?1 AND folder_name = ?2",
        params![account_id, folder_name],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn setup_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(
            "
            CREATE TABLE messages (
                account_id TEXT NOT NULL,
                folder_name TEXT NOT NULL,
                uid INTEGER NOT NULL
            );

            CREATE TABLE sync_state (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL,
                folder_name TEXT NOT NULL,
                last_uid INTEGER DEFAULT 0,
                uidvalidity INTEGER,
                last_synced TEXT,
                last_flags_reconciled_at TEXT,
                last_existence_reconciled_at TEXT,
                last_error TEXT,
                last_error_at TEXT,
                UNIQUE(account_id, folder_name)
            );
            ",
        )
        .expect("schema");
        conn
    }

    #[test]
    fn seed_uses_max_local_uid_when_messages_exist() {
        let conn = setup_conn();
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid) VALUES (?1, ?2, ?3)",
            params!["acc-1", "INBOX", 41],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid) VALUES (?1, ?2, ?3)",
            params!["acc-1", "INBOX", 99],
        )
        .unwrap();

        let state = seed_if_missing_from_local_max(&conn, "acc-1", "INBOX").unwrap();

        assert_eq!(state.last_uid, 99);
        assert_eq!(state.uidvalidity, None);
    }

    #[test]
    fn seed_uses_zero_when_folder_is_empty() {
        let conn = setup_conn();

        let state = seed_if_missing_from_local_max(&conn, "acc-1", "INBOX").unwrap();

        assert_eq!(state.last_uid, 0);
    }

    #[test]
    fn upsert_success_advances_checkpoint() {
        let conn = setup_conn();
        seed_if_missing_from_local_max(&conn, "acc-1", "INBOX").unwrap();

        upsert_success(&conn, "acc-1", "INBOX", 123, 456).unwrap();
        let state = get(&conn, "acc-1", "INBOX").unwrap().unwrap();

        assert_eq!(state.last_uid, 123);
        assert_eq!(state.uidvalidity, Some(456));
        assert!(state.last_synced.is_some());
    }

    #[test]
    fn reading_again_starts_at_the_beginning_and_forgets_nothing_else() {
        let conn = setup_conn();
        upsert_success(&conn, "acc-1", "INBOX", 123, 456).unwrap();
        mark_flags_reconciled(&conn, "acc-1", "INBOX").unwrap();
        mark_existence_reconciled(&conn, "acc-1", "INBOX").unwrap();
        let before = get(&conn, "acc-1", "INBOX").unwrap().unwrap().generation;

        read_again(&conn, before, 456).unwrap();
        let state = get(&conn, "acc-1", "INBOX").unwrap().unwrap();

        assert_eq!((state.last_uid, state.uidvalidity), (0, Some(456)));
        assert!(state.last_synced.is_some(), "its mail isn't news");
        assert!(state.last_flags_reconciled_at.is_none());
        assert!(state.last_existence_reconciled_at.is_none());
        // A sync that was under way would move the checkpoint past the mail
        // this is meant to look over again.
        assert!(advance(&conn, before, 200, 456).is_err());
        assert!(read_again(&conn, before, 456).is_err());
        assert_eq!(get(&conn, "acc-1", "INBOX").unwrap().unwrap().last_uid, 0);
    }
}

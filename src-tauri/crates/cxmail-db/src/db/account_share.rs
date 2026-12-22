//! What account sharing between two Macs has to remember (gotcha #74). Never a
//! sign-in: those live in the Keychain, and travel sealed.
//!
//! - `account_share_seen`: ids of messages already acted on, so a replayed file
//!   does nothing.
//! - `account_share_removed`: accounts deleted on this Mac. The other Mac may
//!   not bring one back by itself. A trigger writes it, so no way of deleting an
//!   account can forget to.
//! - `account_share_there`: what the other Mac last said about having an
//!   account. A fresh sign-in is offered only when it said yes.
//! - `account_share_wanted`: sign-ins made here that are still to be offered. By
//!   account, not address, so removing the account withdraws it.
//! - `account_share_log`: the last thing that happened to each address, for
//!   Settings.

use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

pub fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS account_share_seen (
            id TEXT PRIMARY KEY,
            at INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS account_share_removed (
            email TEXT PRIMARY KEY,
            at    INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS account_share_there (
            email TEXT PRIMARY KEY,
            there INTEGER NOT NULL,
            at    INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS account_share_wanted (
            account_id TEXT PRIMARY KEY,
            is_new     INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS account_share_log (
            email TEXT PRIMARY KEY,
            event TEXT NOT NULL,
            at    INTEGER NOT NULL
         ) WITHOUT ROWID;
         CREATE TRIGGER IF NOT EXISTS accounts_removed AFTER DELETE ON accounts
         BEGIN
            INSERT INTO account_share_removed (email, at)
            VALUES (lower(trim(old.email)), CAST(strftime('%s', 'now') AS INTEGER))
            ON CONFLICT(email) DO UPDATE SET at = excluded.at;
            DELETE FROM account_share_wanted WHERE account_id = old.id;
         END;",
    )
}

/// The one spelling an address is compared and stored under here.
pub fn key(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

pub fn was_seen(conn: &Connection, id: &str) -> Result<bool, AppError> {
    Ok(conn
        .query_row("SELECT 1 FROM account_share_seen WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Remember `id`, and forget ids received before `forget_before`. That has to be
/// further back than the oldest message still accepted.
pub fn mark_seen(conn: &Connection, id: &str, now: i64, forget_before: i64) -> Result<(), AppError> {
    conn.execute("DELETE FROM account_share_seen WHERE at < ?1", [forget_before])?;
    conn.execute(
        "INSERT OR IGNORE INTO account_share_seen (id, at) VALUES (?1, ?2)",
        params![id, now],
    )?;
    Ok(())
}

/// When a message from the other Mac was last accepted.
pub fn last_heard(conn: &Connection) -> Result<Option<i64>, AppError> {
    Ok(conn.query_row("SELECT max(at) FROM account_share_seen", [], |r| r.get(0))?)
}

/// When this address was last deleted from this Mac.
pub fn removed_at(conn: &Connection, email: &str) -> Result<Option<i64>, AppError> {
    Ok(conn
        .query_row(
            "SELECT at FROM account_share_removed WHERE email = ?1",
            [key(email)],
            |r| r.get(0),
        )
        .optional()?)
}

/// Does the other Mac have this account, as far as it has told us?
pub fn is_there(conn: &Connection, email: &str) -> Result<bool, AppError> {
    Ok(conn
        .query_row("SELECT there FROM account_share_there WHERE email = ?1", [key(email)], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(false))
}

/// It said so in a message it wrote `at`. Messages arrive in any order, and the
/// latest one written counts.
pub fn set_there(conn: &Connection, email: &str, there: bool, at: i64) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO account_share_there (email, there, at) VALUES (?1, ?2, ?3)
         ON CONFLICT(email) DO UPDATE SET there = excluded.there, at = excluded.at
         WHERE excluded.at >= at",
        params![key(email), there, at],
    )?;
    Ok(())
}

/// Someone signed in here and wants the other Mac to have it. `new`: the account
/// wasn't here before.
pub fn want(conn: &Connection, email: &str, new: bool) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO account_share_wanted (account_id, is_new)
         SELECT id, ?2 FROM accounts WHERE lower(trim(email)) = ?1
         ON CONFLICT(account_id) DO UPDATE SET is_new = max(is_new, excluded.is_new)",
        params![key(email), new],
    )?;
    Ok(())
}

/// Offered, or no longer wanted.
pub fn unwant(conn: &Connection, email: &str) -> Result<(), AppError> {
    conn.execute(
        "DELETE FROM account_share_wanted
         WHERE account_id IN (SELECT id FROM accounts WHERE lower(trim(email)) = ?1)",
        [key(email)],
    )?;
    Ok(())
}

pub fn wanted(conn: &Connection) -> Result<Vec<(String, bool)>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT a.email, w.is_new FROM account_share_wanted w JOIN accounts a ON a.id = w.account_id
         ORDER BY a.email",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Sharing is being turned on, maybe with another Mac: what the last one had, and
/// what was meant for it, no longer counts. What was removed here still does.
pub fn start_over(conn: &Connection) -> Result<(), AppError> {
    Ok(conn.execute_batch(
        "DELETE FROM account_share_there;
         DELETE FROM account_share_wanted;
         DELETE FROM account_share_log;",
    )?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogEntry {
    pub email: String,
    pub event: String,
    pub at: i64,
}

pub fn log(conn: &Connection, email: &str, event: &str, now: i64) -> Result<(), AppError> {
    conn.execute(
        "INSERT INTO account_share_log (email, event, at) VALUES (?1, ?2, ?3)
         ON CONFLICT(email) DO UPDATE SET event = excluded.event, at = excluded.at",
        params![key(email), event, now],
    )?;
    Ok(())
}

/// Whatever was sent before `before` and never answered has expired by now. Was
/// there any?
pub fn give_up(conn: &Connection, before: i64) -> Result<bool, AppError> {
    let expired = conn.execute(
        "UPDATE account_share_log SET event = 'expired' WHERE event = 'sent' AND at < ?1",
        [before],
    )?;
    Ok(expired > 0)
}

/// What last happened to this address.
pub fn last_event(conn: &Connection, email: &str) -> Result<Option<String>, AppError> {
    Ok(conn
        .query_row("SELECT event FROM account_share_log WHERE email = ?1", [key(email)], |r| {
            r.get(0)
        })
        .optional()?)
}

pub fn log_entries(conn: &Connection) -> Result<Vec<LogEntry>, AppError> {
    let mut stmt =
        conn.prepare("SELECT email, event, at FROM account_share_log ORDER BY at DESC, email")?;
    let rows = stmt.query_map([], |r| {
        Ok(LogEntry { email: r.get(0)?, event: r.get(1)?, at: r.get(2)? })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The account with this address, however it is capitalized.
pub fn find_account(
    conn: &Connection,
    email: &str,
) -> Result<Option<super::accounts::Account>, AppError> {
    let wanted = key(email);
    Ok(super::accounts::list(conn)?.into_iter().find(|a| key(&a.email) == wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn
    }

    #[test]
    fn every_way_of_deleting_an_account_leaves_a_mark() {
        let conn = db();
        for (id, email) in [("a", "Dana@Kestrel.example"), ("b", "lee@kestrel.example")] {
            conn.execute(
                "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES (?1, ?2, 'gmail', 'i', 's')",
                [id, email],
            )
            .unwrap();
        }
        assert_eq!(removed_at(&conn, "dana@kestrel.example").unwrap(), None);
        crate::db::accounts::delete(&conn, "a").unwrap();
        conn.execute("DELETE FROM accounts WHERE email LIKE 'lee@%'", []).unwrap();
        assert!(removed_at(&conn, " dana@kestrel.EXAMPLE").unwrap().is_some());
        assert!(removed_at(&conn, "lee@kestrel.example").unwrap().is_some());
        assert_eq!(removed_at(&conn, "sam@kestrel.example").unwrap(), None);
    }

    #[test]
    fn seen_ids_are_kept_until_they_could_no_longer_be_accepted() {
        let conn = db();
        mark_seen(&conn, "one", 100, 0).unwrap();
        mark_seen(&conn, "one", 200, 0).unwrap();
        assert!(was_seen(&conn, "one").unwrap());
        assert!(!was_seen(&conn, "two").unwrap());
        assert_eq!(last_heard(&conn).unwrap(), Some(100));
        mark_seen(&conn, "two", 500, 300).unwrap();
        assert!(!was_seen(&conn, "one").unwrap());
        assert!(was_seen(&conn, "two").unwrap());
    }

    #[test]
    fn what_the_other_mac_wrote_last_counts() {
        let conn = db();
        let there = || is_there(&conn, "Dana@kestrel.example").unwrap();
        assert!(!there());
        for (said, at, now) in [(true, 10, true), (false, 20, false), (true, 15, false), (true, 20, true)]
        {
            set_there(&conn, "dana@kestrel.example", said, at).unwrap();
            assert_eq!(there(), now, "{said} at {at}");
        }
        start_over(&conn).unwrap();
        assert!(!there());
    }

    #[test]
    fn an_offer_goes_with_its_account() {
        let conn = db();
        let add = |id: &str| {
            conn.execute(
                "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES (?1, 'Dana@kestrel.example', 'gmail', 'i', 's')",
                [id],
            )
            .unwrap()
        };
        want(&conn, "dana@kestrel.example", true).unwrap();
        assert_eq!(wanted(&conn).unwrap(), [], "no such account");
        add("a");
        want(&conn, "dana@kestrel.example", true).unwrap();
        want(&conn, "dana@kestrel.example", false).unwrap();
        assert_eq!(wanted(&conn).unwrap(), [("Dana@kestrel.example".to_string(), true)]);
        crate::db::accounts::delete(&conn, "a").unwrap();
        let left: i64 = conn
            .query_row("SELECT count(*) FROM account_share_wanted", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        add("b");
        assert_eq!(wanted(&conn).unwrap(), [], "the same address again is another account");
        want(&conn, "dana@kestrel.example", false).unwrap();
        unwant(&conn, "DANA@kestrel.example").unwrap();
        assert_eq!(wanted(&conn).unwrap(), []);
    }

    /// What a watcher asks before every connection.
    #[test]
    fn an_account_is_read_as_it_is_now() {
        use crate::db::accounts::current;
        let db = std::sync::Mutex::new(db());
        let run = |sql: &str| db.lock().unwrap().execute_batch(sql).unwrap();
        run("INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('a', 'dana@kestrel.example', 'imap', 'one.example', 's')");
        assert_eq!(current(&db, "a").unwrap().imap_host, "one.example");
        run("UPDATE accounts SET imap_host = 'two.example'");
        assert_eq!(current(&db, "a").unwrap().imap_host, "two.example");
        run("DELETE FROM accounts");
        assert!(current(&db, "a").is_err());
    }

    #[test]
    fn the_log_keeps_the_latest_event_per_address() {
        let conn = db();
        log(&conn, "Dana@kestrel.example", "sent", 1).unwrap();
        log(&conn, "dana@kestrel.example", "added", 2).unwrap();
        assert_eq!(
            log_entries(&conn).unwrap(),
            [LogEntry { email: "dana@kestrel.example".into(), event: "added".into(), at: 2 }]
        );
    }
}

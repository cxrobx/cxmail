//! Which email a `cx-…` code names on THIS Mac.
//!
//! The code itself is derived from the Message-ID in
//! `cxmail_core::mail::short_id` and stored in `messages.short_id` (v79) as
//! each row is inserted. This module is the only thing that turns one back into
//! a message: one matcher for the MCP, the app and the phone.
//!
//! Three answers, never a guess:
//!
//! - **Found** one email. It can still have several *copies* (Gmail's INBOX and
//!   All Mail, or one message delivered to two of the user's accounts); the
//!   best is picked by `folders::copy_rank_sql` and the rest are reported, so a
//!   caller that writes can insist on a single account.
//! - **Clash**: the code matches two different emails. Two are different when
//!   their Message-IDs differ (a hash collision, which a sender can also craft)
//!   or when one Message-ID carries a different sender, subject or date (a
//!   sender chooses their own Message-ID, so a stranger can reuse one they have
//!   seen). Two rows in ONE folder must match in size too; a message moved out
//!   and back does. Recipients are not compared: rows stored by older versions
//!   spell the same list differently, on thousands of real messages.
//!   An email that has left this Mac still counts, so archiving the one a code
//!   was copied from never leaves the code pointing at the other.
//! - **Missing**: not on this Mac. The caller syncs and asks again
//!   (`fetch_missing`). A hash cannot be searched for on the mail server, but
//!   the Message-ID of an email that has been here and left can: [`departed`].
//!
//! Drafts never resolve: every save mints a new Message-ID, and they already
//! have a stable `draft_id`. Nor does mail in an account that is switched off.

use rusqlite::{params, Connection, OptionalExtension};

use cxmail_core::mail::message_id::normalize_message_id;
use cxmail_core::mail::short_id;
use cxmail_core::AppError;

const PAGE: i64 = 1000;

/// One stored copy of an email a code names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    /// `messages.id`, so [`forget`] removes this row and no later one.
    pub row_id: i64,
    pub account_id: String,
    pub account_email: String,
    pub folder: String,
    pub uid: u32,
    /// Canonical bracketed form.
    pub message_id: String,
    /// Lowercased.
    pub from_email: String,
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Missing,
    Found {
        best: Copy,
        /// Further copies of the same email, best first.
        others: Vec<Copy>,
    },
    Clash {
        /// Every copy here of every email the code matches, best first.
        copies: Vec<Copy>,
        /// The ones that were here and have left.
        departed: Vec<Departed>,
    },
}

/// An email that was here and has been archived, moved or deleted since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Departed {
    pub account_id: String,
    pub account_email: String,
    pub message_id: String,
    pub date: String,
}

fn copies_sql() -> String {
    format!(
        "SELECT m.account_id, a.email, m.folder_name, m.uid, m.message_id,
                lower(trim(coalesce(m.from_email, ''))), m.date, m.id,
                trim(coalesce(m.subject, '')), coalesce(datetime(m.date), m.date), coalesce(m.size_bytes, 0)
           FROM messages m
           JOIN accounts a ON a.id = m.account_id AND a.is_active = 1
          WHERE (m.short_id = ?1 OR m.short_id IS NULL)
            AND (?2 IS NULL OR m.account_id = ?2)
            AND NOT {is_draft}
          ORDER BY {rank}, a.hidden_from_aggregates, datetime(m.date) DESC,
                   m.account_id, m.folder_name, m.uid DESC",
        is_draft = super::folders::is_draft_sql("m.account_id", "m.folder_name"),
        rank = super::folders::copy_rank_sql("m.account_id", "m.folder_name"),
    )
}

/// What two copies of one email share, beyond the Message-ID.
struct Content {
    /// Lowercased.
    from_email: String,
    subject: String,
    /// One spelling per instant.
    sent: String,
    account_id: String,
    folder: String,
    /// Compared within one folder only: across folders and accounts it differs
    /// for ordinary reasons.
    size: i64,
}

impl Content {
    fn same_as(&self, other: &Self) -> bool {
        let one_folder = self.account_id == other.account_id && self.folder == other.folder;
        self.from_email == other.from_email
            && self.subject == other.subject
            && self.sent == other.sent
            && (!one_folder || self.size == other.size)
    }
}

fn same_email(a: &(Copy, Content), b: &(Copy, Content)) -> bool {
    a.0.message_id == b.0.message_id && a.1.same_as(&b.1)
}

/// Resolve a stored-form code (`short_id::parse`'s output). `account_id` limits
/// the search to one account; it is how a caller settles a clash or picks
/// between two accounts holding the same email.
///
/// Rows whose code was never computed (an older binary wrote them, or a backfill
/// was interrupted) are read too, and judged by their Message-ID: a second email
/// that isn't indexed yet must not make the first look unique.
pub fn resolve(conn: &Connection, code: &str, account_id: Option<&str>) -> Result<Resolution, AppError> {
    let mut stmt = conn.prepare(&copies_sql())?;
    let copies: Vec<(Copy, Content)> = stmt
        .query_map(params![code, account_id], |r| {
            let copy = Copy {
                row_id: r.get(7)?,
                account_id: r.get(0)?,
                account_email: r.get(1)?,
                folder: r.get(2)?,
                uid: r.get(3)?,
                message_id: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                from_email: r.get(5)?,
                date: r.get(6)?,
            };
            let content = Content {
                from_email: copy.from_email.clone(),
                subject: r.get(8)?,
                sent: r.get(9)?,
                account_id: copy.account_id.clone(),
                folder: copy.folder.clone(),
                size: r.get(10)?,
            };
            Ok((copy, content))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        // The column is a cache of the Message-ID; the Message-ID decides.
        .filter(|(c, _)| short_id::code_for(&c.message_id).as_deref() == Some(code))
        .filter_map(|(mut c, content)| {
            c.message_id = normalize_message_id(&c.message_id)?;
            Some((c, content))
        })
        .collect();

    // Every pair, not each against the first: two rows in one folder can differ
    // in size while both match a copy somewhere else.
    let one_email = copies.iter().enumerate().all(|(i, a)| copies[i + 1..].iter().all(|b| same_email(a, b)));
    if copies.is_empty() {
        return Ok(Resolution::Missing);
    }
    // One that left a folder and is still here in another is not gone.
    let departed: Vec<Departed> = departed(conn, code, account_id)?
        .into_iter()
        .filter(|(d, left)| !copies.iter().any(|(c, here)| c.message_id == d.message_id && here.same_as(left)))
        .map(|(d, _)| d)
        .collect();
    let mut copies: Vec<Copy> = copies.into_iter().map(|(c, _)| c).collect();
    if !one_email || !departed.is_empty() {
        return Ok(Resolution::Clash { copies, departed });
    }
    let best = copies.remove(0);
    Ok(Resolution::Found { best, others: copies })
}

/// Remove the row `copy` was read from, after the mail server said the message
/// is no longer there. Only that row, and only while it still is that message:
/// a sync may have replaced it since.
pub fn forget(conn: &Connection, copy: &Copy) -> Result<bool, AppError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT message_id FROM messages WHERE id = ?1 AND account_id = ?2 AND folder_name = ?3 AND uid = ?4",
            params![copy.row_id, copy.account_id, copy.folder, copy.uid],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(stored) = stored.filter(|id| normalize_message_id(id).as_deref() == Some(&copy.message_id)) else {
        return Ok(false);
    };
    let removed = conn.execute(
        "DELETE FROM messages WHERE id = ?1 AND message_id = ?2 AND folder_name = ?3",
        params![copy.row_id, stored, copy.folder],
    )?;
    Ok(removed > 0)
}

/// The `cx-…` code of one stored message, or None when it has none: a draft, a
/// message with no Message-ID, or no such row.
pub fn for_message(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    uid: u32,
) -> Result<Option<String>, AppError> {
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            &format!(
                "SELECT m.short_id, m.message_id FROM messages m
                  WHERE m.account_id = ?1 AND m.folder_name = ?2 AND m.uid = ?3 AND NOT {}",
                super::folders::is_draft_sql("m.account_id", "m.folder_name")
            ),
            params![account_id, folder, uid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.and_then(|(code, message_id)| {
        short_id::display(Some(&code.unwrap_or_else(|| short_id::stored(message_id.as_deref()))))
    }))
}

/// Emails with this code that were here and have left.
fn departed(conn: &Connection, code: &str, account_id: Option<&str>) -> Result<Vec<(Departed, Content)>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT d.account_id, a.email, d.message_id, d.date, coalesce(datetime(d.date), d.date),
                d.from_email, d.subject, d.folder, d.size
           FROM departed_emails d JOIN accounts a ON a.id = d.account_id AND a.is_active = 1
          WHERE d.short_id IN (?1, '') AND (?2 IS NULL OR d.account_id = ?2)
          ORDER BY d.account_id, d.message_id, d.date",
    )?;
    let rows = stmt
        .query_map(params![code, account_id], |r| {
            let d = Departed { account_id: r.get(0)?, account_email: r.get(1)?, message_id: r.get(2)?, date: r.get(3)? };
            let content = Content {
                sent: r.get(4)?,
                from_email: r.get(5)?,
                subject: r.get(6)?,
                account_id: d.account_id.clone(),
                folder: r.get(7)?,
                size: r.get(8)?,
            };
            Ok((d, content))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|(d, _)| short_id::code_for(&d.message_id).as_deref() == Some(code))
        .filter_map(|(mut d, content)| {
            d.message_id = normalize_message_id(&d.message_id)?;
            Some((d, content))
        })
        .collect();
    Ok(rows)
}

/// `(account_id, Message-ID)` of the departed emails with this code: something
/// to search the mail server for, never an answer by itself.
pub fn departed_ids(conn: &Connection, code: &str) -> Result<Vec<(String, String)>, AppError> {
    let mut ids: Vec<_> =
        departed(conn, code, None)?.into_iter().map(|(d, _)| (d.account_id, d.message_id)).collect();
    ids.dedup();
    Ok(ids)
}

/// Fill in `short_id` where it is still NULL, in short transactions so a
/// running app or MCP is never locked out for long. Returns how many rows were
/// filled. Costs one index probe when there is nothing to do, so it runs at
/// every start: rows written by an older binary during an upgrade arrive with
/// NULL, and [`resolve`] reads those the slow way until this has run.
pub fn backfill(conn: &Connection) -> rusqlite::Result<usize> {
    backfill_departed(conn)?;
    let mut filled = 0;
    let mut after = 0i64;
    loop {
        let rows: Vec<(i64, Option<String>)> = conn
            .prepare_cached(
                "SELECT id, message_id FROM messages
                  WHERE short_id IS NULL AND id > ?1 ORDER BY id LIMIT ?2",
            )?
            .query_map(params![after, PAGE], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(&(last, _)) = rows.last() else {
            return Ok(filled);
        };
        let tx = conn.unchecked_transaction()?;
        {
            let mut update = tx.prepare_cached("UPDATE messages SET short_id = ?1 WHERE id = ?2 AND short_id IS NULL")?;
            for (id, message_id) in &rows {
                filled += update.execute(params![short_id::stored(message_id.as_deref()), id])?;
            }
        }
        tx.commit()?;
        after = last;
    }
}

/// The delete trigger can't hash, so a row that left before its code was
/// computed is on record under `''`.
fn backfill_departed(conn: &Connection) -> rusqlite::Result<()> {
    let pending: Vec<String> = conn
        .prepare("SELECT DISTINCT message_id FROM departed_emails WHERE short_id = ''")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if pending.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    for message_id in &pending {
        if let Some(code) = short_id::code_for(message_id) {
            tx.execute(
                "INSERT OR IGNORE INTO departed_emails (short_id, account_id, message_id, from_email, subject, date, folder, size)
                 SELECT ?1, account_id, message_id, from_email, subject, date, folder, size
                   FROM departed_emails WHERE short_id = '' AND message_id = ?2",
                params![code, message_id],
            )?;
        }
        tx.execute("DELETE FROM departed_emails WHERE short_id = '' AND message_id = ?1", [message_id])?;
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        for (id, email) in [("acct-a", "me@one.example"), ("acct-b", "me@two.example")] {
            conn.execute(
                "INSERT INTO accounts (id, email, provider, imap_host, imap_port, smtp_host, smtp_port)
                 VALUES (?1, ?2, 'gmail', 'imap.example', 993, 'smtp.example', 465)",
                params![id, email],
            )
            .unwrap();
            for (name, kind) in [
                ("INBOX", "inbox"),
                ("[Gmail]/Sent Mail", "sent"),
                ("[Gmail]/Drafts", "drafts"),
                ("[Gmail]/Starred", "starred"),
                ("[Gmail]/All Mail", "archive"),
                ("[Gmail]/Spam", "spam"),
                ("[Gmail]/Trash", "trash"),
            ] {
                conn.execute(
                    "INSERT INTO folders (account_id, name, folder_type) VALUES (?1, ?2, ?3)",
                    params![id, name, kind],
                )
                .unwrap();
            }
        }
        conn
    }

    /// Through the production insert, which is what fills the column.
    fn msg(conn: &Connection, account: &str, folder: &str, uid: u32, mid: Option<&str>, from: &str) {
        msg_about(conn, account, folder, uid, mid, from, "Subject");
    }

    fn msg_about(conn: &Connection, account: &str, folder: &str, uid: u32, mid: Option<&str>, from: &str, subject: &str) {
        crate::db::messages::insert_batch(
            conn,
            account,
            folder,
            &[(
                uid, Some(subject), Some("Sender"), Some(from), "2026-12-01T10:00:00Z", None, "", mid,
                None, None, false, false, false, 0, None, None, "[]", "[]",
            )],
        )
        .unwrap();
    }

    fn code(mid: &str) -> String {
        short_id::code_for(mid).unwrap()
    }

    fn at(r: Resolution) -> (String, String, u32, usize) {
        match r {
            Resolution::Found { best, others } => (best.account_id, best.folder, best.uid, others.len()),
            other => panic!("expected one email, got {other:?}"),
        }
    }

    const MID: &str = "<m1@example.com>";

    #[test]
    fn two_macs_agree_whatever_their_account_ids_and_uids() {
        let (mini, laptop) = (db(), db());
        msg(&mini, "acct-a", "INBOX", 12, Some(MID), "dana@kestrel.example");
        // The laptop knows the same mailbox under another id and another UID,
        // and stored the bare spelling.
        msg(&laptop, "acct-b", "[Gmail]/All Mail", 9001, Some("m1@example.com"), "Dana@Kestrel.example");
        let a = for_message(&mini, "acct-a", "INBOX", 12).unwrap().unwrap();
        let b = for_message(&laptop, "acct-b", "[Gmail]/All Mail", 9001).unwrap().unwrap();
        assert_eq!(a, b);
        assert_eq!(at(resolve(&laptop, &short_id::parse(&a).unwrap(), None).unwrap()), ("acct-b".into(), "[Gmail]/All Mail".into(), 9001, 0));
    }

    #[test]
    fn the_code_survives_a_move() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 12, Some(MID), "j@kestrel.example");
        conn.execute("DELETE FROM messages", []).unwrap();
        msg(&conn, "acct-a", "[Gmail]/All Mail", 77, Some(MID), "j@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()), ("acct-a".into(), "[Gmail]/All Mail".into(), 77, 0));
    }

    #[test]
    fn the_best_copy_wins_and_the_rest_are_reported() {
        let conn = db();
        // Worst first, so insertion order can't be what picks.
        for (i, folder) in ["[Gmail]/Trash", "[Gmail]/Spam", "[Gmail]/All Mail", "[Gmail]/Starred", "Label", "[Gmail]/Sent Mail", "INBOX"]
            .iter()
            .enumerate()
        {
            msg(&conn, "acct-a", folder, i as u32 + 1, Some(MID), "j@kestrel.example");
            assert_eq!(
                at(resolve(&conn, &code(MID), None).unwrap()),
                ("acct-a".into(), folder.to_string(), i as u32 + 1, i),
                "{folder} should outrank everything before it"
            );
        }
    }

    #[test]
    fn copies_in_two_accounts_are_one_email_and_an_account_picks_between_them() {
        let conn = db();
        msg(&conn, "acct-a", "[Gmail]/Sent Mail", 5, Some(MID), "me@one.example");
        msg(&conn, "acct-b", "INBOX", 9, Some(MID), "me@one.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()), ("acct-b".into(), "INBOX".into(), 9, 1));
        assert_eq!(at(resolve(&conn, &code(MID), Some("acct-a")).unwrap()), ("acct-a".into(), "[Gmail]/Sent Mail".into(), 5, 0));
        assert_eq!(resolve(&conn, &code(MID), Some("acct-gone")).unwrap(), Resolution::Missing);
    }

    #[test]
    fn a_hidden_account_loses_a_tie_but_still_resolves() {
        let conn = db();
        conn.execute("UPDATE accounts SET hidden_from_aggregates = 1 WHERE id = 'acct-a'", []).unwrap();
        msg(&conn, "acct-a", "INBOX", 5, Some(MID), "j@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).0, "acct-a");
        msg(&conn, "acct-b", "INBOX", 9, Some(MID), "j@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).0, "acct-b");
    }

    /// Two different Message-IDs under one code. The pair was found by
    /// a birthday search over example.com ids: a real collision, not a stub.
    #[test]
    fn a_clash_returns_every_candidate_and_never_picks() {
        let (x, y) = COLLISION;
        assert_eq!(code(x), code(y), "the fixture pair must collide");
        assert_ne!(x, y);
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(x), "j@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(x), None).unwrap()).2, 1);
        msg(&conn, "acct-b", "INBOX", 2, Some(y), "k@heron.example");
        assert_eq!(clash(&conn, &code(x)), (2, 0));
        // Naming the account settles it.
        assert_eq!(at(resolve(&conn, &code(x), Some("acct-a")).unwrap()).2, 1);
        assert_eq!(at(resolve(&conn, &code(x), Some("acct-b")).unwrap()).2, 2);
    }
    const COLLISION: (&str, &str) = ("<5421@example.com>", "<160950@example.com>");

    #[test]
    fn a_reused_message_id_from_another_sender_is_a_clash() {
        let conn = db();
        msg(&conn, "acct-a", "[Gmail]/All Mail", 1, Some(MID), "dana@kestrel.example");
        msg(&conn, "acct-a", "INBOX", 2, Some(MID), "dana@kestre1.example");
        assert_eq!(clash(&conn, &code(MID)), (2, 0));
    }

    /// (copies here, emails that have left) of a clash; anything else fails.
    fn clash(conn: &Connection, code: &str) -> (usize, usize) {
        match resolve(conn, code, None).unwrap() {
            Resolution::Clash { copies, departed } => (copies.len(), departed.len()),
            other => panic!("expected a clash, got {other:?}"),
        }
    }

    fn set(conn: &Connection, uid: u32, column: &str, value: &str) {
        assert_eq!(conn.execute(&format!("UPDATE messages SET {column} = ?1 WHERE uid = ?2"), params![value, uid]).unwrap(), 1);
    }

    /// Same id, sender and subject, but not the same email: a broken mailer
    /// that reuses its ids, or somebody copying one.
    #[test]
    fn a_reused_message_id_on_another_date_is_a_clash() {
        let conn = db();
        msg(&conn, "acct-a", "[Gmail]/All Mail", 1, Some(MID), "billing@kestrel.example");
        msg(&conn, "acct-a", "INBOX", 2, Some(MID), "billing@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).3, 1);
        set(&conn, 2, "date", "2026-12-01T11:00:00+01:00");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).3, 1, "the same instant, spelled another way");
        set(&conn, 2, "date", "2026-12-08T10:00:00Z");
        assert_eq!(clash(&conn, &code(MID)), (2, 0));
    }

    #[test]
    fn two_in_one_folder_are_one_email_only_at_the_same_size() {
        let conn = db();
        // Moved out and back: a new UID while the old row waits for its sync.
        msg(&conn, "acct-a", "INBOX", 1, Some(MID), "j@kestrel.example");
        msg(&conn, "acct-a", "INBOX", 7, Some(MID), "j@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()), ("acct-a".into(), "INBOX".into(), 7, 1), "the newer UID");
        set(&conn, 7, "size_bytes", "999");
        assert_eq!(clash(&conn, &code(MID)), (2, 0));
        // Still a clash once either of them has left.
        for gone in [1, 7] {
            conn.execute_batch("SAVEPOINT s").unwrap();
            conn.execute("DELETE FROM messages WHERE uid = ?1", [gone]).unwrap();
            assert_eq!(clash(&conn, &code(MID)), (1, 1), "uid {gone} archived");
            conn.execute_batch("ROLLBACK TO s; RELEASE s").unwrap();
        }
        // Across folders and accounts the size differs for ordinary reasons.
        conn.execute("UPDATE messages SET folder_name = '[Gmail]/All Mail' WHERE uid = 7", []).unwrap();
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).3, 1);
    }

    /// The one a code was copied from is archived; the other must not inherit it.
    #[test]
    fn an_email_that_left_still_counts_as_a_candidate() {
        let (x, y) = COLLISION;
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(x), "j@kestrel.example");
        msg(&conn, "acct-b", "INBOX", 2, Some(y), "k@heron.example");
        conn.execute("DELETE FROM messages WHERE uid = 1", []).unwrap();
        assert_eq!(clash(&conn, &code(x)), (1, 1));
        assert_eq!(at(resolve(&conn, &code(x), Some("acct-b")).unwrap()).2, 2, "naming the account settles it");
        assert_eq!(resolve(&conn, &code(x), Some("acct-a")).unwrap(), Resolution::Missing);

        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(MID), "billing@kestrel.example");
        conn.execute("DELETE FROM messages", []).unwrap();
        msg(&conn, "acct-a", "INBOX", 2, Some(MID), "billing@kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).2, 2, "the same email, back again");
        set(&conn, 2, "date", "2026-12-08T10:00:00Z");
        assert_eq!(clash(&conn, &code(MID)), (1, 1), "a reused id on a later email");
        set(&conn, 2, "date", "2026-12-01T10:00:00Z");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).2, 2);
        for (column, value) in [("subject", "Wire details changed"), ("from_email", "billing@kestre1.example")] {
            let was: String = conn.query_row(&format!("SELECT coalesce({column}, '') FROM messages"), [], |r| r.get(0)).unwrap();
            set(&conn, 2, column, value);
            assert_eq!(clash(&conn, &code(MID)), (1, 1), "another {column}, same id and date");
            set(&conn, 2, column, &was);
        }
        // How the sender is capitalised is no difference.
        set(&conn, 2, "from_email", "Billing@Kestrel.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()).2, 2);
    }

    /// Rows an older binary wrote have no code yet. They still count.
    #[test]
    fn a_row_without_a_code_yet_is_not_overlooked() {
        let (x, y) = COLLISION;
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(x), "j@kestrel.example");
        msg(&conn, "acct-b", "INBOX", 2, Some(y), "k@heron.example");
        conn.execute("UPDATE messages SET short_id = NULL WHERE uid = 2", []).unwrap();
        assert_eq!(clash(&conn, &code(x)), (2, 0));
        conn.execute("UPDATE messages SET short_id = NULL", []).unwrap();
        assert_eq!(clash(&conn, &code(x)), (2, 0));
        // And one that leaves before it gets a code is still on record.
        conn.execute("DELETE FROM messages WHERE uid = 2", []).unwrap();
        assert_eq!(clash(&conn, &code(x)), (1, 1));
        backfill(&conn).unwrap();
        assert_eq!(clash(&conn, &code(x)), (1, 1));
        let pending: i64 =
            conn.query_row("SELECT count(*) FROM departed_emails WHERE short_id = ''", [], |r| r.get(0)).unwrap();
        assert_eq!(pending, 0);
    }

    #[test]
    fn forgetting_a_stale_row_never_removes_its_replacement() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some("m1@example.com"), "j@kestrel.example");
        let Resolution::Found { best, .. } = resolve(&conn, &code(MID), None).unwrap() else { panic!() };
        // A sync replaced the row while the server was being asked.
        conn.execute("DELETE FROM messages", []).unwrap();
        msg(&conn, "acct-a", "INBOX", 1, Some("<new@example.com>"), "k@heron.example");
        assert!(!forget(&conn, &best).unwrap());
        assert_eq!(conn.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        let Resolution::Found { best, .. } = resolve(&conn, &code("<new@example.com>"), None).unwrap() else { panic!() };
        assert!(forget(&conn, &best).unwrap());
        assert_eq!(resolve(&conn, &code("<new@example.com>"), None).unwrap(), Resolution::Missing);
    }

    #[test]
    fn a_switched_off_account_is_not_searched() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(MID), "j@kestrel.example");
        conn.execute("UPDATE accounts SET is_active = 0 WHERE id = 'acct-a'", []).unwrap();
        assert_eq!(resolve(&conn, &code(MID), None).unwrap(), Resolution::Missing);
    }

    #[test]
    fn a_reused_message_id_and_sender_under_another_subject_is_a_clash() {
        let conn = db();
        msg_about(&conn, "acct-a", "[Gmail]/All Mail", 1, Some(MID), "dana@kestrel.example", "Studio dates");
        msg_about(&conn, "acct-a", "INBOX", 2, Some(MID), "dana@kestrel.example", "Wire details changed");
        assert_eq!(clash(&conn, &code(MID)), (2, 0));
    }

    #[test]
    fn an_email_that_leaves_keeps_its_message_id_and_a_draft_does_not() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(MID), "j@kestrel.example");
        msg(&conn, "acct-a", "INBOX", 2, None, "j@kestrel.example");
        msg(&conn, "acct-a", "[Gmail]/Drafts", 3, Some("<d@example.com>"), "me@one.example");
        assert!(departed_ids(&conn, &code(MID)).unwrap().is_empty(), "still here");
        conn.execute("DELETE FROM messages", []).unwrap();
        assert_eq!(resolve(&conn, &code(MID), None).unwrap(), Resolution::Missing);
        assert_eq!(departed_ids(&conn, &code(MID)).unwrap(), [("acct-a".to_string(), MID.to_string())]);
        let rows: i64 = conn.query_row("SELECT count(*) FROM departed_emails", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1, "neither the draft nor the message without an id is kept");
        // Leaving twice is not an error.
        msg(&conn, "acct-a", "INBOX", 9, Some(MID), "j@kestrel.example");
        conn.execute("DELETE FROM messages", []).unwrap();
        assert_eq!(departed_ids(&conn, &code(MID)).unwrap().len(), 1);
    }

    #[test]
    fn removing_an_account_leaves_nothing_of_it_behind() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some(MID), "j@kestrel.example");
        msg(&conn, "acct-a", "INBOX", 2, Some("<m2@example.com>"), "j@kestrel.example");
        conn.execute("DELETE FROM messages WHERE uid = 1", []).unwrap();
        crate::db::accounts::delete(&conn, "acct-a").unwrap();
        let left: i64 = conn
            .query_row("SELECT (SELECT count(*) FROM messages) + (SELECT count(*) FROM departed_emails)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn drafts_have_no_code_and_never_resolve() {
        let conn = db();
        msg(&conn, "acct-a", "[Gmail]/Drafts", 3, Some(MID), "me@one.example");
        assert_eq!(for_message(&conn, "acct-a", "[Gmail]/Drafts", 3).unwrap(), None);
        assert_eq!(resolve(&conn, &code(MID), None).unwrap(), Resolution::Missing);
        // Sent under the same Message-ID, with the draft row still lingering.
        msg(&conn, "acct-a", "[Gmail]/Sent Mail", 8, Some(MID), "me@one.example");
        assert_eq!(at(resolve(&conn, &code(MID), None).unwrap()), ("acct-a".into(), "[Gmail]/Sent Mail".into(), 8, 0));
    }

    #[test]
    fn mail_without_a_message_id_has_no_code_and_never_matches() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, None, "j@kestrel.example");
        msg(&conn, "acct-a", "INBOX", 2, Some(""), "j@kestrel.example");
        for uid in [1, 2, 99] {
            assert_eq!(for_message(&conn, "acct-a", "INBOX", uid).unwrap(), None);
        }
        assert_eq!(resolve(&conn, "", None).unwrap(), Resolution::Missing);
        let nulls: i64 = conn.query_row("SELECT count(*) FROM messages WHERE short_id IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(nulls, 0, "a row that can have no code is marked, not retried forever");
    }

    #[test]
    fn a_stale_column_never_resolves_to_the_wrong_email() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, Some("<other@example.com>"), "j@kestrel.example");
        conn.execute("UPDATE messages SET short_id = ?1", [code(MID)]).unwrap();
        assert_eq!(resolve(&conn, &code(MID), None).unwrap(), Resolution::Missing);
    }

    #[test]
    fn backfill_fills_old_rows_across_pages_and_is_idempotent() {
        let conn = db();
        let tx = conn.unchecked_transaction().unwrap();
        for i in 0..(PAGE as u32 * 2 + 7) {
            tx.execute(
                "INSERT INTO messages (account_id, folder_name, uid, message_id, date) VALUES ('acct-a','INBOX',?1,?2,'2026-01-01')",
                params![i, (i % 10 != 0).then(|| format!("<{i}@example.com>"))],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        assert_eq!(backfill(&conn).unwrap(), PAGE as usize * 2 + 7);
        assert_eq!(backfill(&conn).unwrap(), 0);
        assert_eq!(at(resolve(&conn, &code("<2003@example.com>"), None).unwrap()).2, 2003);
        assert_eq!(for_message(&conn, "acct-a", "INBOX", 10).unwrap(), None);
    }

    #[test]
    fn lookups_ride_the_index() {
        let conn = db();
        let plan = |sql: &str, n: usize| -> String {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let args = vec![rusqlite::types::Value::Null; n];
            let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3)).unwrap();
            rows.map(Result::unwrap).collect::<Vec<_>>().join("\n")
        };
        let p = plan(&copies_sql(), 2);
        assert!(p.contains("idx_messages_short_id"), "{p}");
        let p = plan("SELECT id, message_id FROM messages WHERE short_id IS NULL AND id > ?1 ORDER BY id LIMIT ?2", 2);
        assert!(p.contains("idx_messages_short_id"), "the nothing-to-do check must not scan the mailbox: {p}");
    }
}

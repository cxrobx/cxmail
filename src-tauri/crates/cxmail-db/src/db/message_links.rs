//! Where a `cxmail://message/…` or `cxmail://thread/…` link points on THIS Mac.
//!
//! The MCP hands these links out with every message it shows an agent
//! (`read_email`, `read_thread`, `search_emails`), so an agent citing an email
//! as evidence can give the user one click to that exact message. The link is
//! keyed on the **Message-ID**, which survives a UID change, a move and a
//! different Mac (account ids are per machine). The account address, folder
//! and UID ride along as hints that pick the copy the agent actually read
//! when the same Message-ID exists in several places (Gmail's INBOX + All
//! Mail, or one message CC'd to two of the user's accounts). A hint never
//! filters: a stale UID or a renamed folder still finds the message.
//!
//! One resolver for both callers that need it (the app's deep-link command
//! `resolve_message_id_link`, and tests pinning the shape): "one matcher per question".
//!
//! Lookups bind both stored spellings of the Message-ID, `IN (?1, ?2)`, never a
//! function on the column, so `idx_messages_message_id` carries the query
//! (gotcha #30; pinned by `message_lookup_uses_the_message_id_index`).

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use cxmail_core::AppError;

/// A message on this Mac, as the reading pane addresses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageLocation {
    pub account_id: String,
    pub folder: String,
    pub uid: u32,
}

/// The optional hints a link carries alongside its Message-ID.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinkHints<'a> {
    pub account_email: Option<&'a str>,
    pub folder: Option<&'a str>,
    pub uid: Option<u32>,
}

/// Every copy of the message, best first: the hinted account, then the hinted
/// folder + UID, then the hinted folder, then the folder that holds the
/// canonical copy (`folder_rank_sql`), then newest. Accounts must be switched on
/// here, as in the phone's copy of this query (`remote/server.py`).
fn message_sql() -> String {
    format!(
        "SELECT m.account_id, m.folder_name, m.uid, m.thread_root_id
           FROM messages m
           JOIN accounts a ON a.id = m.account_id AND a.is_active = 1
          WHERE m.message_id IN (?1, ?2)
          ORDER BY (?3 IS NOT NULL AND lower(a.email) = lower(?3)) DESC,
                   (m.folder_name = ?4 AND m.uid = ?5) DESC,
                   (m.folder_name = ?4) DESC,
                   {rank},
                   datetime(m.date) DESC
          LIMIT 1",
        rank = super::folders::folder_rank_sql("m.account_id", "m.folder_name"),
    )
}

/// The newest member of a thread, drafts last (a link to a conversation opens
/// on its latest real message; the reading pane shows the rest of the stack).
fn thread_sql() -> String {
    format!(
        "SELECT m.folder_name, m.uid
           FROM messages m
          WHERE m.account_id = ?1 AND m.thread_root_id = ?2
          ORDER BY {is_draft},
                   datetime(m.date) DESC,
                   {rank}
          LIMIT 1",
        is_draft = super::folders::is_draft_sql("m.account_id", "m.folder_name"),
        rank = super::folders::folder_rank_sql("m.account_id", "m.folder_name"),
    )
}

/// The message a `cxmail://message/<Message-ID>` link names, or None when no
/// copy of it is on this Mac (yet). A malformed id matches nothing.
pub fn resolve_message(
    conn: &Connection,
    message_id: &str,
    hints: LinkHints<'_>,
) -> Result<Option<MessageLocation>, AppError> {
    Ok(anchor(conn, message_id, hints)?.map(|(loc, _)| loc))
}

/// The conversation a `cxmail://thread/<Message-ID>` link names: the newest
/// message in the thread holding that Message-ID, in the same account.
/// Falls back to the anchor message itself when it has no thread root.
pub fn resolve_thread(
    conn: &Connection,
    message_id: &str,
    hints: LinkHints<'_>,
) -> Result<Option<MessageLocation>, AppError> {
    let Some((anchor, root)) = anchor(conn, message_id, hints)? else {
        return Ok(None);
    };
    let Some(root) = root.filter(|r| !r.is_empty()) else {
        return Ok(Some(anchor));
    };
    let newest = conn
        .query_row(&thread_sql(), params![anchor.account_id, root], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?))
        })
        .optional()?;
    Ok(Some(match newest {
        Some((folder, uid)) => MessageLocation {
            account_id: anchor.account_id,
            folder,
            uid,
        },
        None => anchor,
    }))
}

fn anchor(
    conn: &Connection,
    message_id: &str,
    hints: LinkHints<'_>,
) -> Result<Option<(MessageLocation, Option<String>)>, AppError> {
    let Some((bracketed, bare)) =
        cxmail_core::mail::message_id::message_id_match_variants(message_id)
    else {
        return Ok(None);
    };
    let row = conn
        .query_row(
            &message_sql(),
            params![
                bracketed,
                bare,
                hints.account_email,
                hints.folder,
                hints.uid
            ],
            |r| {
                Ok((
                    MessageLocation {
                        account_id: r.get(0)?,
                        folder: r.get(1)?,
                        uid: r.get(2)?,
                    },
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        for (id, email) in [("acct-a", "chris@cxventures.io"), ("acct-b", "other@example.com")] {
            conn.execute(
                "INSERT INTO accounts (id, email, provider, imap_host, imap_port, smtp_host, smtp_port)
                 VALUES (?1, ?2, 'gmail', 'imap.gmail.com', 993, 'smtp.gmail.com', 465)",
                params![id, email],
            )
            .unwrap();
        }
        for (acct, name, ty) in [
            ("acct-a", "INBOX", "inbox"),
            ("acct-a", "[Gmail]/All Mail", "archive"),
            ("acct-a", "[Gmail]/Drafts", "drafts"),
            ("acct-b", "INBOX", "inbox"),
        ] {
            conn.execute(
                "INSERT INTO folders (account_id, name, folder_type) VALUES (?1, ?2, ?3)",
                params![acct, name, ty],
            )
            .unwrap();
        }
        conn
    }

    fn msg(conn: &Connection, acct: &str, folder: &str, uid: u32, mid: &str, root: &str, date: &str) {
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, message_id, thread_root_id, date)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![acct, folder, uid, mid, root, date],
        )
        .unwrap();
    }

    const MID: &str = "<SA0PR18MB3647+x=y/z@SA0PR18MB3647.namprd18.prod.outlook.com>";

    fn loc(acct: &str, folder: &str, uid: u32) -> Option<MessageLocation> {
        Some(MessageLocation { account_id: acct.into(), folder: folder.into(), uid })
    }

    #[test]
    fn prefers_inbox_over_all_mail_and_accepts_every_spelling() {
        let conn = db();
        msg(&conn, "acct-a", "[Gmail]/All Mail", 50, MID, MID, "2026-11-09T10:00:00Z");
        msg(&conn, "acct-a", "INBOX", 1108, MID, MID, "2026-11-09T10:00:00Z");
        let bare = &MID[1..MID.len() - 1];
        let escaped = format!("&lt;{bare}&gt;");
        for spelling in [MID, bare, escaped.as_str()] {
            assert_eq!(
                resolve_message(&conn, spelling, LinkHints::default()).unwrap(),
                loc("acct-a", "INBOX", 1108),
                "{spelling}"
            );
        }
    }

    #[test]
    fn a_bare_stored_id_still_matches() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 7, &MID[1..MID.len() - 1], "", "2026-11-09");
        assert_eq!(resolve_message(&conn, MID, LinkHints::default()).unwrap(), loc("acct-a", "INBOX", 7));
    }

    #[test]
    fn hints_pick_the_copy_the_agent_read_but_never_filter() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1108, MID, MID, "2026-11-09");
        msg(&conn, "acct-a", "[Gmail]/All Mail", 50, MID, MID, "2026-11-09");
        msg(&conn, "acct-b", "INBOX", 9, MID, MID, "2026-11-09");

        // The hinted account wins over a better-ranked folder elsewhere.
        let h = LinkHints { account_email: Some("OTHER@example.com"), ..Default::default() };
        assert_eq!(resolve_message(&conn, MID, h).unwrap(), loc("acct-b", "INBOX", 9));
        // The hinted folder wins inside the account.
        let h = LinkHints {
            account_email: Some("chris@cxventures.io"),
            folder: Some("[Gmail]/All Mail"),
            uid: Some(50),
        };
        assert_eq!(resolve_message(&conn, MID, h).unwrap(), loc("acct-a", "[Gmail]/All Mail", 50));
        // A stale UID, unknown folder and unknown account still find it.
        let h = LinkHints { account_email: Some("gone@example.com"), folder: Some("Old"), uid: Some(1) };
        assert!(resolve_message(&conn, MID, h).unwrap().is_some());
    }

    #[test]
    fn unknown_or_malformed_ids_resolve_to_none() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, MID, MID, "2026-11-09");
        assert_eq!(resolve_message(&conn, "<nope@example.com>", LinkHints::default()).unwrap(), None);
        assert_eq!(resolve_message(&conn, "", LinkHints::default()).unwrap(), None);
        assert_eq!(resolve_message(&conn, "no-at-sign", LinkHints::default()).unwrap(), None);
        assert_eq!(resolve_thread(&conn, "<nope@example.com>", LinkHints::default()).unwrap(), None);
    }

    #[test]
    fn thread_links_open_the_newest_real_message_in_the_same_account() {
        let conn = db();
        let root = "<root@example.com>";
        msg(&conn, "acct-a", "INBOX", 1, root, root, "2026-11-01T09:00:00Z");
        msg(&conn, "acct-a", "INBOX", 2, "<r1@example.com>", root, "2026-11-05T09:00:00Z");
        msg(&conn, "acct-a", "[Gmail]/All Mail", 3, "<r1@example.com>", root, "2026-11-05T09:00:00Z");
        // Newer, but a draft: it should not be what the link opens.
        msg(&conn, "acct-a", "[Gmail]/Drafts", 4, "<d@example.com>", root, "2026-11-06T09:00:00Z");
        // Same root in another account is a different mailbox's thread.
        msg(&conn, "acct-b", "INBOX", 5, "<b@example.com>", root, "2026-11-07T09:00:00Z");
        assert_eq!(resolve_thread(&conn, root, LinkHints::default()).unwrap(), loc("acct-a", "INBOX", 2));
        // Any member of the thread names the same conversation.
        assert_eq!(
            resolve_thread(&conn, "<r1@example.com>", LinkHints::default()).unwrap(),
            loc("acct-a", "INBOX", 2)
        );
    }

    #[test]
    fn a_message_with_no_thread_root_opens_itself() {
        let conn = db();
        msg(&conn, "acct-a", "INBOX", 1, MID, "", "2026-11-09");
        assert_eq!(resolve_thread(&conn, MID, LinkHints::default()).unwrap(), loc("acct-a", "INBOX", 1));
    }

    #[test]
    fn message_lookup_uses_the_message_id_index() {
        let conn = db();
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", message_sql()))
            .unwrap()
            .query_map(params!["<a@b>", "a@b", None::<String>, None::<String>, None::<u32>], |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|l| l.contains("idx_messages_message_id")),
            "message lookup must ride idx_messages_message_id: {plan:?}"
        );
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {}", thread_sql()))
            .unwrap()
            .query_map(params!["acct-a", "<a@b>"], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|l| l.contains("idx_messages_thread_root")),
            "thread lookup must ride idx_messages_thread_root: {plan:?}"
        );
    }
}

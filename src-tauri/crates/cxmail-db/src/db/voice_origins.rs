use super::{folders, messages, voice_edits};
use crate::error::AppError;
use cxmail_core::mail::text::html_to_plain_text;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use std::sync::OnceLock;

/// Longest change request kept with a draft version.
const MAX_REQUEST_CHARS: usize = 500;

/// Remember what the agent wrote. `ai_draft_origins` holds the latest version;
/// `ai_draft_revisions` keeps all of them, because most changes are asked for
/// in chat and reach the sent email through a new version. With only the last
/// one, the draft always looked as if the user had changed nothing.
pub fn record(
    conn: &Connection,
    draft_id: &str,
    account_id: &str,
    recipient_email: &str,
    subject: &str,
    ai_text: &str,
    user_request: Option<&str>,
) -> Result<(), AppError> {
    if super::voice_profiles_recipient::preference(conn, account_id, recipient_email)?.0 {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    let saved = tx.execute(
        "INSERT INTO ai_draft_origins (draft_id, account_id, recipient_email, subject, ai_text)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(draft_id) DO UPDATE SET
             recipient_email = excluded.recipient_email,
             subject = excluded.subject,
             ai_text = excluded.ai_text,
             updated_at = datetime('now'),
             revisions = ai_draft_origins.revisions + 1
         WHERE ai_draft_origins.matched_at IS NULL",
        params![
            draft_id,
            account_id,
            recipient_email.to_lowercase(),
            subject,
            ai_text
        ],
    )?;
    if saved > 0 {
        let request = user_request
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(|r| r.chars().take(MAX_REQUEST_CHARS).collect::<String>());
        // `n` is the draft's own version number, so a missing n = 1 says the
        // first version was written before versions were kept.
        tx.execute(
            "INSERT OR IGNORE INTO ai_draft_revisions
                (draft_id, account_id, recipient_email, n, ai_text, user_request)
             SELECT draft_id, account_id, recipient_email, revisions, ai_text, ?2
             FROM ai_draft_origins WHERE draft_id = ?1",
            params![draft_id, request],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn html_to_paragraph_text(html: &str) -> String {
    static BREAK_TAGS: OnceLock<Regex> = OnceLock::new();
    let tags = BREAK_TAGS.get_or_init(|| {
        Regex::new(r#"(?i)<(?:(br|li)\b(?:[^<>"']|"[^"]*"|'[^']*')*|/(p|div|h[1-6]|li)\s*)>"#)
            .unwrap()
    });
    let with_breaks = tags.replace_all(html, |tag: &regex::Captures<'_>| {
        if let Some(open) = tag.get(1) {
            if open.as_str().eq_ignore_ascii_case("li") {
                return "- ";
            }
            return "\n";
        }
        if tag[2].eq_ignore_ascii_case("li") {
            "\n"
        } else {
            "\n\n"
        }
    });
    let plain = html_to_plain_text(&with_breaks);
    let mut lines = Vec::new();
    for line in plain.trim().lines().map(str::trim) {
        if !line.is_empty() || lines.last().is_some_and(|last: &&str| !last.is_empty()) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

fn normalized_subject(subject: &str) -> String {
    let subject = subject.to_lowercase();
    let mut rest = subject.trim();
    while let Some((prefix, suffix)) = rest.split_once(':') {
        if !matches!(prefix, "re" | "fw" | "fwd") {
            break;
        }
        rest = suffix.trim_start();
    }
    rest.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn trim_sent_text(text: &str) -> String {
    static QUOTE_HEADERS: OnceLock<Regex> = OnceLock::new();
    static FOLDED_GMAIL_HEADER: OnceLock<Regex> = OnceLock::new();
    let quote_header = QUOTE_HEADERS.get_or_init(|| {
        Regex::new(r"^(?:.{1,200} wrote on .+:\s*$|On .+ wrote:\s*$|-+\s*Original Message\s*-+)")
            .unwrap()
    });
    let folded_gmail =
        FOLDED_GMAIL_HEADER.get_or_init(|| Regex::new(r"^On [^\n]+\n(?:.+ )?wrote:$").unwrap());
    let mut kept = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if matches!(line, "--" | "-- ")
            || quote_header.is_match(line)
            || (line.starts_with("On ")
                && lines.peek().is_some_and(|next| {
                    folded_gmail.is_match(&format!("{}\n{}", line.trim_end(), next.trim()))
                }))
        {
            break;
        }
        kept.push(line);
    }
    while kept
        .last()
        .is_some_and(|line| line.trim().is_empty() || line.trim_start().starts_with('>'))
    {
        kept.pop();
    }
    kept.join("\n").trim().to_owned()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReconcileStats {
    pub matched: usize,
    pub waiting_for_body: usize,
    pub unmatched: usize,
}

#[derive(Deserialize)]
struct Recipient {
    email: String,
}

/// Pair origins against the local Sent cache. Each pair is committed independently.
pub fn reconcile(conn: &Connection) -> Result<ReconcileStats, AppError> {
    let ids = {
        let mut stmt = conn.prepare(
            "SELECT draft_id FROM ai_draft_origins
             WHERE matched_at IS NULL AND updated_at >= datetime('now', '-30 days')
             ORDER BY created_at, rowid",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut stats = ReconcileStats::default();
    voice_edits::fill_cleaned(conn)?;
    for id in ids {
        let tx = conn.unchecked_transaction()?;
        let origin = tx
            .query_row(
                "SELECT account_id, recipient_email, subject, ai_text, created_at, updated_at
             FROM ai_draft_origins WHERE draft_id = ?1 AND matched_at IS NULL",
                [&id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((account, recipient, subject, ai_text, created, updated)) = origin else {
            continue;
        };
        let Some(folder) = folders::sent_folder_for_account(&tx, &account) else {
            stats.unmatched += 1;
            continue;
        };
        let candidate = {
            let mut stmt = tx.prepare(
                "SELECT m.uid, m.subject, m.to_list FROM messages m
                 WHERE m.account_id = ?1 AND m.folder_name = ?2
                   AND datetime(m.date) BETWEEN datetime(?3, '-10 minutes') AND datetime(?4, '+30 days')
                   AND NOT EXISTS (
                       SELECT 1 FROM ai_draft_origins o
                       WHERE o.account_id = m.account_id AND o.matched_folder = m.folder_name
                         AND o.matched_uid = m.uid
                   )
                 ORDER BY datetime(m.date), m.uid",
            )?;
            let mut rows = stmt.query(params![account, folder, created, updated])?;
            let subject = normalized_subject(&subject);
            let mut candidate = None;
            while let Some(row) = rows.next()? {
                let to = row.get::<_, Option<String>>(2)?;
                let recipients = to
                    .as_deref()
                    .and_then(|json| serde_json::from_str::<Vec<Recipient>>(json).ok());
                if recipients
                    .is_some_and(|list| list.iter().any(|r| r.email.to_lowercase() == recipient))
                    && normalized_subject(&row.get::<_, Option<String>>(1)?.unwrap_or_default())
                        == subject
                {
                    candidate = Some(row.get::<_, u32>(0)?);
                    break;
                }
            }
            candidate
        };
        let Some(uid) = candidate else {
            stats.unmatched += 1;
            continue;
        };
        let Some(body) = messages::get_body(&tx, &account, &folder, uid)? else {
            stats.waiting_for_body += 1;
            continue;
        };
        let sent = match body.plain_text {
            Some(plain) => plain,
            None => {
                let html: Option<String> = tx.query_row(
                    "SELECT html_body FROM message_bodies
                     WHERE account_id = ?1 AND folder_name = ?2 AND uid = ?3",
                    params![account, folder, uid],
                    |row| row.get(0),
                )?;
                let Some(html) = html.or(body.sanitized_html) else {
                    stats.waiting_for_body += 1;
                    continue;
                };
                html_to_paragraph_text(&html)
            }
        };
        let sent = trim_sent_text(&sent);
        let similarity = voice_edits::jaccard_similarity(&ai_text, &sent);
        voice_edits::insert_draft_edit(
            &tx,
            &account,
            &ai_text,
            &sent,
            similarity,
            Some(&recipient),
        )?;
        let edit_id = tx.last_insert_rowid();
        tx.execute(
            "UPDATE ai_draft_edits SET source = 'mcp' WHERE id = ?1",
            [edit_id],
        )?;
        tx.execute(
            "UPDATE ai_draft_origins SET
                 matched_folder = ?2, matched_uid = ?3, matched_edit_id = ?4, matched_at = datetime('now')
             WHERE draft_id = ?1",
            params![id, folder, uid, edit_id],
        )?;
        tx.commit()?;
        stats.matched += 1;
    }
    if stats.matched > 0 {
        voice_edits::fill_cleaned(conn)?;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECIPIENT: &str = "reader@inbox.example";

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        super::super::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('a', 'writer@outbox.example', 'imap', 'imap.outbox.example', 'smtp.outbox.example');
             INSERT INTO folders (account_id, name, folder_type) VALUES ('a', 'Sent', 'sent');",
        )
        .unwrap();
        conn
    }

    fn origin(conn: &Connection, id: &str, text: &str) {
        record(conn, id, "a", RECIPIENT, "Re: Project  update", text, None).unwrap();
    }

    fn message(conn: &Connection, uid: u32, recipient: &str, body: Option<&str>) {
        let to = serde_json::json!([{ "email": recipient, "name": null }]).to_string();
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, subject, date, to_list)
             VALUES ('a', 'Sent', ?1, 'Fwd: Re: project update',
                     datetime('now', printf('+%d seconds', ?1)), ?2)",
            params![uid, to],
        )
        .unwrap();
        if let Some(body) = body {
            messages::insert_body(conn, "a", "Sent", uid, Some(body), None, None, false).unwrap();
        }
    }

    fn edits(conn: &Connection) -> Vec<(String, String, String)> {
        let mut stmt = conn
            .prepare("SELECT ai_draft, sent_body, source FROM ai_draft_edits ORDER BY id")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn html_preserves_paragraphs_breaks_and_bullets() {
        assert_eq!(
            html_to_paragraph_text(
                "<H2>Résumé</H2><div>Hello &amp; welcome<BR />next line</div>\n\n\n\
                 <p>One <strong>paragraph</strong>.</p><ul><li>First</li><li>Second</li></ul>"
            ),
            "Résumé\n\nHello & welcome\nnext line\n\nOne paragraph.\n\n- First\n- Second"
        );
    }

    #[test]
    fn subject_strips_repeated_prefixes_and_normalizes_whitespace() {
        assert_eq!(
            normalized_subject("  Re: Fw: FWD:  Résumé\t Update "),
            "résumé update"
        );
        assert_eq!(
            normalized_subject(" Project: Re: Update"),
            "project: re: update"
        );
    }

    #[test]
    fn trims_quote_headers_signatures_and_trailing_quotes() {
        for tail in [
            "Reader wrote on Tuesday:\nOld text",
            "On Tuesday, Reader wrote:\n> Old text",
            "On Tuesday, Reader\n wrote:\n> Old text",
            "On Tuesday,\n Reader wrote:\n> Old text",
            "----- Original Message -----\nOld text",
            "--\nSignature",
            "-- \nSignature",
            "> Old text\n\n> Older text",
        ] {
            assert_eq!(
                trim_sent_text(&format!("New\n\nParagraph\n\n{tail}")),
                "New\n\nParagraph"
            );
        }
        assert_eq!(
            trim_sent_text("On Tuesday I work.\n-- extra"),
            "On Tuesday I work.\n-- extra"
        );
    }

    #[test]
    fn record_updates_latest_revision_and_preserves_first_timestamp() {
        let conn = setup();
        origin(&conn, "draft", "first");
        conn.execute_batch(
            "UPDATE ai_draft_origins SET created_at = '2000-01-01', updated_at = '2000-01-01'",
        )
        .unwrap();
        record(
            &conn,
            "draft",
            "a",
            "NEXT@INBOX.EXAMPLE",
            "New subject",
            "  latest\n\n",
            None,
        )
        .unwrap();
        let row = conn.query_row(
            "SELECT recipient_email, subject, ai_text, revisions, created_at, updated_at > created_at
             FROM ai_draft_origins",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        ).unwrap();
        assert_eq!(
            row,
            (
                "next@inbox.example".to_owned(),
                "New subject".to_owned(),
                "  latest\n\n".to_owned(),
                2,
                "2000-01-01".to_owned(),
                true
            )
        );
    }

    #[test]
    fn reconcile_pairs_same_subject_replies_in_date_order() {
        let conn = setup();
        origin(&conn, "z-first", "first draft");
        origin(&conn, "a-second", "second draft");
        conn.execute_batch(
            "UPDATE ai_draft_origins SET created_at = datetime('now', '-2 minutes')
             WHERE draft_id = 'z-first'",
        )
        .unwrap();
        message(&conn, 2, RECIPIENT, Some("second send"));
        message(
            &conn,
            1,
            "READER@INBOX.EXAMPLE",
            Some("first send\n-- \nSignature"),
        );
        assert_eq!(
            reconcile(&conn).unwrap(),
            ReconcileStats {
                matched: 2,
                ..Default::default()
            }
        );
        assert_eq!(
            edits(&conn),
            vec![
                ("first draft".into(), "first send".into(), "mcp".into()),
                ("second draft".into(), "second send".into(), "mcp".into()),
            ]
        );
        assert_eq!(reconcile(&conn).unwrap(), ReconcileStats::default());
    }

    #[test]
    fn waits_for_earliest_body_and_uses_html_fallback_when_it_arrives() {
        let conn = setup();
        origin(&conn, "draft", "authored");
        message(&conn, 1, RECIPIENT, None);
        message(&conn, 2, RECIPIENT, Some("later"));
        assert_eq!(
            reconcile(&conn).unwrap(),
            ReconcileStats {
                waiting_for_body: 1,
                ..Default::default()
            }
        );
        assert!(edits(&conn).is_empty());
        messages::insert_body(
            &conn,
            "a",
            "Sent",
            1,
            None,
            Some("<p>First</p><p>Second</p>"),
            None,
            false,
        )
        .unwrap();
        assert_eq!(reconcile(&conn).unwrap().matched, 1);
        assert_eq!(edits(&conn)[0].1, "First\n\nSecond");
    }

    #[test]
    fn excludes_claimed_messages_and_leaves_matched_origins_unchanged() {
        let conn = setup();
        origin(&conn, "first", "original");
        message(&conn, 1, RECIPIENT, Some("sent"));
        assert_eq!(reconcile(&conn).unwrap().matched, 1);
        origin(&conn, "first", "replacement");
        origin(&conn, "second", "another");
        assert_eq!(
            reconcile(&conn).unwrap(),
            ReconcileStats {
                unmatched: 1,
                ..Default::default()
            }
        );
        let (text, revisions, folder, uid, linked): (String, i64, String, u32, bool) = conn
            .query_row(
                "SELECT ai_text, revisions, matched_folder, matched_uid,
                        matched_edit_id IN (SELECT id FROM ai_draft_edits)
                 FROM ai_draft_origins WHERE draft_id = 'first'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            (text.as_str(), revisions, folder.as_str(), uid, linked),
            ("original", 1, "Sent", 1, true)
        );
        assert_eq!(edits(&conn).len(), 1);
    }

    #[test]
    fn recipient_must_match_address_not_substring_or_display_name() {
        let conn = setup();
        origin(&conn, "draft", "authored");
        message(
            &conn,
            1,
            "other-reader@inbox.example",
            Some("another recipient"),
        );
        conn.execute(
            "UPDATE messages SET to_list = ?1",
            [
                serde_json::json!([{ "email": "other-reader@inbox.example", "name": RECIPIENT }])
                    .to_string(),
            ],
        )
        .unwrap();
        assert_eq!(
            reconcile(&conn).unwrap(),
            ReconcileStats {
                unmatched: 1,
                ..Default::default()
            }
        );
        assert!(edits(&conn).is_empty());
    }

    #[test]
    fn keeps_the_first_draft_and_what_was_asked() {
        let conn = setup();
        conn.execute(
            "INSERT INTO signatures (account_id, name, html)
             VALUES ('a', 'Full', 'Sam Fixture<br>writer@outbox.example')",
            [],
        )
        .unwrap();
        origin(&conn, "d", "Hi, the long first draft with background.\n\nBest,");
        for (text, request) in [
            ("Hi, the short draft.\n\nBest,", "drop the background"),
            ("Hi, the short draft.\n\nThanks!", "just say Thanks!"),
        ] {
            record(&conn, "d", "a", RECIPIENT, "Re: Project update", text, Some(request)).unwrap();
        }
        message(
            &conn,
            1,
            RECIPIENT,
            Some("Hi, the short draft.\nThanks!\nSam Fixturewriter@outbox.example"),
        );
        assert_eq!(reconcile(&conn).unwrap().matched, 1);
        let edits = voice_edits::list_approved_edits(&conn, "a").unwrap();
        assert_eq!(edits.len(), 1);
        assert!(edits[0].first_draft.as_ref().unwrap().contains("background"));
        assert_eq!(edits[0].requests, ["drop the background", "just say Thanks!"]);
        assert_eq!(edits[0].sent, "Hi, the short draft.\nThanks!");
        // Two versions asked for, none typed by hand: spacing and the signature
        // are not changes.
        let rounds: i64 = conn
            .query_row("SELECT rounds FROM ai_draft_edits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rounds, 2);
    }

    /// A pair whose first version was never kept can't say what changed, and an
    /// email sent as first written didn't change.
    #[test]
    fn unknown_first_drafts_and_unchanged_emails_teach_nothing() {
        let conn = setup();
        origin(&conn, "old", "Second version");
        conn.execute("DELETE FROM ai_draft_revisions", []).unwrap();
        conn.execute("UPDATE ai_draft_origins SET revisions = 2", []).unwrap();
        message(&conn, 1, RECIPIENT, Some("Something else entirely"));
        conn.execute(
            "INSERT INTO ai_draft_edits (account_id, ai_draft, sent_body)
             VALUES ('a', '- Same words', 'Same  words')",
            [],
        )
        .unwrap();
        assert_eq!(reconcile(&conn).unwrap().matched, 1);
        assert_eq!(voice_edits::count_changed_edits(&conn, "a").unwrap(), 0);
        let filled: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM ai_draft_edits WHERE sent_clean IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(filled, 2);

        // What the user asked for still counts when the first version is gone.
        conn.execute_batch(
            "INSERT INTO ai_draft_revisions (draft_id, account_id, recipient_email, n, ai_text, user_request)
             SELECT draft_id, account_id, recipient_email, 2, ai_text, 'cut the last line'
             FROM ai_draft_origins WHERE draft_id = 'old';
             UPDATE ai_draft_edits SET sent_clean = NULL;",
        )
        .unwrap();
        voice_edits::fill_cleaned(&conn).unwrap();
        let edits = voice_edits::list_approved_edits(&conn, "a").unwrap();
        let known: Vec<_> = edits.iter().filter(|e| e.changed).collect();
        assert_eq!(known.len(), 1);
        assert_eq!((&known[0].first_draft, known[0].requests.len()), (&None, 1));
    }
}

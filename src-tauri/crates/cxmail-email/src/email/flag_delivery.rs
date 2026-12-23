//! Telling the server about queued Seen and Flagged changes.

use crate::db::{old_mail, pending_flags as flags};
use crate::email::imap;
use crate::error::AppError;
use crate::LockExt;
use rusqlite::Connection;
use std::collections::HashSet;
use std::sync::Mutex;

/// Send one folder's queued changes. A change is dropped when its UID turns out
/// to be another email on the server: it was made to the one stored here. So is
/// one whose email has left: the next to arrive can get that number.
pub async fn deliver<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    batch: &[flags::Change],
) -> Result<(), AppError> {
    let Some(first) = batch.first() else { return Ok(()) };
    let (epoch, _) = imap::select_folder(session, &first.folder).await?;
    if epoch != first.epoch {
        // The same UID could now be someone else's message.
        return flags::invalidate(&db.safe_lock(), first);
    }
    let uids: Vec<u32> = batch.iter().map(|c| c.uid).collect::<HashSet<_>>().into_iter().collect();
    let stored = old_mail::message_ids(&db.safe_lock(), &first.account, &first.folder, &uids)?;
    let there = imap::compare_emails(session, &stored).await?;
    for change in batch {
        if !there.is_there(&stored, change.uid) {
            flags::withdraw(&db.safe_lock(), change)?;
            continue;
        }
        if !flags::current(&db.safe_lock(), change)? {
            continue;
        }
        let name = match change.flag {
            flags::Flag::Seen => "\\Seen",
            flags::Flag::Star => "\\Flagged",
        };
        imap::store_flags(session, change.uid, change.desired, name).await?;
        flags::acknowledge(&db.safe_lock(), change)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::email::body_fetch::tests::wire;

    fn mac() -> Mutex<Connection> {
        let mut conn = Connection::open_in_memory().unwrap();
        db::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES ('a', 'me@kestrel.example', 'gmail', 'imap.example', 'smtp.example');
             INSERT INTO messages (account_id, folder_name, uid, date, message_id) VALUES
                 ('a', 'INBOX', 1, '2026-07-09T10:00:00Z', '<one@heron.example>'),
                 ('a', 'INBOX', 2, '2026-07-09T10:00:00Z', '<two@heron.example>'),
                 ('a', 'INBOX', 3, '2026-07-09T10:00:00Z', NULL);",
        )
        .unwrap();
        db::sync_state::upsert_success(&conn, "a", "INBOX", 3, 5).unwrap();
        flags::enqueue(&mut conn, "a", "INBOX", &[1, 2, 3], flags::Flag::Star, true).unwrap();
        Mutex::new(conn)
    }

    /// Deliver what is queued to a server where 1 is `first` and 2 is as stored.
    /// Returns the STOREs it was sent and how many changes still wait.
    async fn run(db: &Mutex<Connection>, uidvalidity: u32, first: &'static str, refuse: bool) -> (Vec<String>, u32) {
        run_with(db, uidvalidity, first, "", refuse).await
    }

    /// `third` is the Message-ID of 3, which is stored without one.
    async fn run_with(
        db: &Mutex<Connection>,
        uidvalidity: u32,
        first: &'static str,
        third: &'static str,
        refuse: bool,
    ) -> (Vec<String>, u32) {
        let (mut session, log) = wire(move |cmd| {
            if cmd.starts_with("SELECT") {
                return vec![
                    format!("* OK [UIDVALIDITY {uidvalidity}] ok"),
                    "* OK [UIDNEXT 9] ok".into(),
                    "{tag} OK [READ-WRITE] done".into(),
                ];
            }
            if cmd.starts_with("UID FETCH") {
                if refuse {
                    return vec!["{tag} NO not now".into()];
                }
                let mut out: Vec<String> = [(1, first), (2, "<two@heron.example>"), (3, third)]
                    .iter()
                    .filter(|(_, id)| *id != "gone")
                    .map(|(uid, id)| {
                        let head = format!("Message-ID: {id}\r\n\r\n");
                        format!("* {uid} FETCH (UID {uid} BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{head})", head.len())
                    })
                    .collect();
                out.push("{tag} OK done".into());
                return out;
            }
            vec!["{tag} OK done".into()]
        })
        .await;
        let batch = flags::pending(&db.safe_lock()).unwrap();
        let _ = deliver(&mut session, db, &batch).await;
        let sent = log.lock().unwrap().iter().filter(|c| c.starts_with("UID STORE")).cloned().collect();
        (sent, flags::count(&db.safe_lock()).unwrap())
    }

    #[tokio::test]
    async fn a_star_goes_only_to_the_email_it_was_given_to() {
        let (sent, waiting) = run(&mac(), 5, "<one@heron.example>", false).await;
        assert_eq!((sent.len(), waiting), (3, 0), "{sent:?}");
        // The number is somebody else's now: that change is dropped, not kept
        // for a later try, and the others still go.
        let (sent, waiting) = run(&mac(), 5, "<stranger@wren.example>", false).await;
        assert_eq!((sent.len(), waiting), (2, 0), "{sent:?}");
        assert!(sent.iter().all(|c| !c.starts_with("UID STORE 1 ")), "{sent:?}");
        // One without a Message-ID isn't the one that has one, on either side.
        let (sent, waiting) = run(&mac(), 5, "", false).await;
        assert_eq!((sent.len(), waiting), (2, 0), "{sent:?}");
        assert!(sent.iter().all(|c| !c.starts_with("UID STORE 1 ")), "{sent:?}");
        let (sent, waiting) = run_with(&mac(), 5, "<one@heron.example>", "<stranger@wren.example>", false).await;
        assert_eq!((sent.len(), waiting), (2, 0), "{sent:?}");
        assert!(sent.iter().all(|c| !c.starts_with("UID STORE 3 ")), "{sent:?}");
    }

    #[tokio::test]
    async fn nothing_is_sent_for_an_email_that_has_left() {
        // "gone": the server has nothing at 1 any more.
        let (sent, waiting) = run(&mac(), 5, "gone", false).await;
        assert_eq!((sent.len(), waiting), (2, 0), "{sent:?}");
        assert!(sent.iter().all(|c| !c.starts_with("UID STORE 1 ")), "{sent:?}");
    }

    #[tokio::test]
    async fn nothing_is_sent_when_the_server_wont_say_whose_number_it_is() {
        let (sent, waiting) = run(&mac(), 5, "<one@heron.example>", true).await;
        assert_eq!((sent.len(), waiting), (0, 3), "and it is tried again later");
        let (sent, waiting) = run(&mac(), 6, "<one@heron.example>", false).await;
        assert_eq!((sent.len(), waiting), (0, 0), "another UIDVALIDITY settles it");
    }
}

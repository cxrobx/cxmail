//! Moving and deleting stored messages on the server.
//!
//! A UID names an email only until its folder starts again (gotcha #75), and
//! these run long after somebody looked at the list: the app waits out its
//! Undo, an agent asks a person first. So an email is held on to by its stored
//! row, whose id is never used again, and compared with the server right before
//! anything happens to it.

use crate::email::message_id::message_id_match_variants;
use crate::email::{imap, sync};
use crate::error::AppError;
use crate::LockExt;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

/// A UID and the id of the row it was stored in when the email was chosen.
pub type Chosen = (u32, i64);

/// The emails at `uids`, for an action on them that will run later. An error
/// when one isn't stored any more: what was on screen is already out of date.
pub fn choose(conn: &Connection, account_id: &str, folder: &str, uids: &[u32]) -> Result<Vec<Chosen>, AppError> {
    let chosen = stored(conn, account_id, folder, uids)?;
    if chosen.len() < uids.len() {
        return Err(gone());
    }
    Ok(chosen)
}

fn stored(conn: &Connection, account_id: &str, folder: &str, uids: &[u32]) -> Result<Vec<Chosen>, AppError> {
    Ok(rows(conn, account_id, folder, uids)?.into_iter().map(|(uid, row, _)| (uid, row)).collect())
}

/// What an action was asked for, noted before it connects. By the time the
/// server answers, a sync may have put other mail at the same UIDs.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    uids: Vec<u32>,
    /// The stored row each UID stood for. One without a row was never seen here.
    rows: HashMap<u32, i64>,
    /// The ones somebody pointed at. The rest of a conversation goes along with
    /// them, and not without.
    picked: Vec<u32>,
}

/// `chosen` is what [`choose`] said about the emails somebody pointed at, when
/// that was a while ago. Without it they are all of `uids`, as stored now.
pub fn asked(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    uids: Vec<u32>,
    chosen: Option<Vec<Chosen>>,
) -> Result<Asked, AppError> {
    let mut rows: HashMap<u32, i64> = stored(conn, account_id, folder, &uids)?.into_iter().collect();
    let chosen = chosen.unwrap_or_else(|| rows.iter().map(|(uid, row)| (*uid, *row)).collect());
    let picked = chosen.iter().map(|(uid, _)| *uid).collect();
    rows.extend(chosen);
    Ok(Asked { uids, rows, picked })
}

pub type Row = (u32, i64, Option<String>);

/// UID, row id and Message-ID of the emails stored at `uids`.
fn rows(conn: &Connection, account_id: &str, folder: &str, uids: &[u32]) -> Result<Vec<Row>, AppError> {
    let mut stmt =
        conn.prepare("SELECT uid, id, message_id FROM messages WHERE account_id = ?1 AND folder_name = ?2 AND uid = ?3")?;
    let mut found = Vec::with_capacity(uids.len());
    for uid in uids {
        found.extend(
            stmt.query_row(params![account_id, folder, uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?,
        );
    }
    Ok(found)
}

fn gone() -> AppError {
    AppError::NotFound("This folder was reloaded, so that may be another email now. Nothing was moved.".into())
}

/// What became of the UIDs that were asked for.
#[derive(Debug, Default)]
struct Checked {
    /// Still the emails that were asked for, with their rows.
    ours: Vec<Chosen>,
    /// The same, but the server doesn't have them any more. Nothing may be sent
    /// for these: the next email to arrive can get the number.
    left: Vec<Chosen>,
    /// Taken by another email, here or on the server.
    others: Vec<u32>,
}

/// SELECT `folder` and compare the emails that were `asked` for with what is
/// stored now and with the server. One that isn't stored any more either is in
/// no list.
///
/// Whoever names a UID got it from what was stored here. So where nothing was, an
/// email that is there now, here or on the server, is one nobody has seen.
///
/// An error when the server lacks one of them and doesn't have the mailbox
/// stored here either: the row is then the only copy there is.
async fn check<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    asked: &Asked,
) -> Result<Checked, AppError> {
    imap::select_folder(session, folder).await?;
    let rows = rows(&db.safe_lock(), account_id, folder, &asked.uids)?;
    let now: HashMap<u32, i64> = rows.iter().map(|(uid, row, _)| (*uid, *row)).collect();
    let stored: Vec<_> = rows.into_iter().map(|(uid, _, id)| (uid, id)).collect();
    let there = imap::compare_emails(session, &stored).await?;
    if !there.absent.is_empty() && !sync::is_same_mailbox(session, db, account_id, folder).await? {
        return Err(gone());
    }
    let unseen: Vec<u32> = asked.uids.iter().copied().filter(|uid| !asked.rows.contains_key(uid)).collect();
    let strangers = imap::uid_search_range(session, &unseen).await?;
    let mut checked = Checked::default();
    let mut seen = HashSet::new();
    for uid in asked.uids.iter().copied().filter(|uid| seen.insert(*uid)) {
        let now = now.get(&uid);
        if there.other.contains(&uid) || strangers.contains(&uid) || now.is_some_and(|now| asked.rows.get(&uid) != Some(now)) {
            checked.others.push(uid);
        } else if let Some(row) = now {
            if there.absent.contains(&uid) { &mut checked.left } else { &mut checked.ours }.push((uid, *row));
        }
    }
    Ok(checked)
}

pub(crate) fn forget(db: &Mutex<Connection>, folder: &str, row: i64) -> Result<(), AppError> {
    db.safe_lock().execute("DELETE FROM messages WHERE id = ?1 AND folder_name = ?2", params![row, folder])?;
    Ok(())
}

/// How long a delete may spend on [`forget_copies`]. The email itself is already
/// in the Trash by then, and a copy that is left is only one too many here.
pub const COPIES_TIMEOUT: Duration = Duration::from_secs(20);

/// Stored copies of the emails `ids` in the account's other folders, by folder.
///
/// Gmail has one email in INBOX or Sent, in All Mail and under every label, and
/// a search stores what it finds in All Mail. Trashing it takes it out of all of
/// them there, and no regular sync looks at those folders again.
///
/// Not in Drafts, whose rows go only through `draft_revisions` (gotcha #75), nor
/// in the Trash, where the email is now, nor in an old folder, which no server has.
pub fn copies(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    ids: &[String],
) -> Result<BTreeMap<String, Vec<Row>>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT m.folder_name, m.uid, m.id, m.message_id FROM messages m
          WHERE m.message_id IN (?1, ?2) AND m.account_id = ?3 AND m.folder_name <> ?4
            AND NOT EXISTS (SELECT 1 FROM folders f WHERE f.account_id = m.account_id AND f.name = m.folder_name
                             AND f.folder_type IN ('drafts', 'trash'))",
    )?;
    let mut found: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    for (bracketed, bare) in ids.iter().filter_map(|id| message_id_match_variants(id)) {
        let rows = stmt.query_map(params![bracketed, bare, account_id, folder], |r| {
            Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))
        })?;
        for row in rows {
            let (name, row) = row?;
            if !crate::db::old_mail::is_old(&name) {
                found.entry(name).or_default().push(row);
            }
        }
    }
    Ok(found)
}

/// Drop the stored [`copies`] of emails that were just deleted from `folder`,
/// each only when the server has nothing there any more in the same mailbox.
/// Elsewhere than on Gmail a copy is an email of its own, is still there, and
/// stays. Never an error: the delete went well whatever becomes of this.
async fn forget_copies<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    ids: &[String],
) {
    let work = async {
        let copies = copies(&db.safe_lock(), account_id, folder, ids)?;
        for (name, rows) in copies {
            if let Err(e) = forget_absent(session, db, account_id, &name, &rows).await {
                // A label that was removed since, say. The others may still answer.
                log::warn!("copies of a deleted email in {name} were left: {e}");
            }
        }
        Ok::<(), AppError>(())
    };
    match tokio::time::timeout(COPIES_TIMEOUT, work).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => log::warn!("copies of a deleted email were left: {e}"),
        Err(_) => log::warn!("copies of a deleted email were left: the server took too long"),
    }
}

async fn forget_absent<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    rows: &[Row],
) -> Result<(), AppError> {
    imap::select_folder(session, folder).await?;
    let stored: Vec<_> = rows.iter().map(|(uid, _, id)| (*uid, id.clone())).collect();
    let there = imap::compare_emails(session, &stored).await?;
    if there.absent.is_empty() || !sync::is_same_mailbox(session, db, account_id, folder).await? {
        return Ok(());
    }
    for (_, row, _) in rows.iter().filter(|(uid, ..)| there.absent.contains(uid)) {
        forget(db, folder, *row)?;
    }
    Ok(())
}

/// The Message-IDs of stored rows, noted before the rows go.
fn ids_of(conn: &Connection, chosen: &[Chosen]) -> Result<Vec<String>, AppError> {
    let mut stmt = conn.prepare("SELECT message_id FROM messages WHERE id = ?1")?;
    let mut ids = Vec::new();
    for (_, row) in chosen {
        ids.extend(stmt.query_row([row], |r| r.get::<_, Option<String>>(0)).optional()?.flatten());
    }
    Ok(ids)
}

fn is_trash(conn: &Connection, account_id: &str, folder: &str) -> Result<bool, AppError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM folders WHERE account_id = ?1 AND name = ?2 AND folder_type = 'trash')",
        [account_id, folder],
        |r| r.get(0),
    )?)
}

/// Move what was `asked` for from `folder` to `destination` on the server and
/// drop the stored rows. All or nothing when one turns out to be another email.
pub async fn move_stored<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    destination: &str,
    asked: &Asked,
) -> Result<(), AppError> {
    let checked = check(session, db, account_id, folder, asked).await?;
    let here = |uid: &u32| checked.ours.iter().chain(&checked.left).any(|(ours, _)| ours == uid);
    if !checked.others.is_empty() || !(asked.picked.is_empty() || asked.picked.iter().any(here)) {
        return Err(gone());
    }
    let deleted = {
        let conn = db.safe_lock();
        if is_trash(&conn, account_id, destination)? { ids_of(&conn, &checked.ours)? } else { Vec::new() }
    };
    for (uid, row) in checked.ours {
        imap::move_message(session, uid, destination).await?;
        forget(db, folder, row)?;
    }
    for (_, row) in checked.left {
        forget(db, folder, row)?;
    }
    forget_copies(session, db, account_id, folder, &deleted).await;
    Ok(())
}

/// What [`remove_many`] did.
#[derive(Debug, Default)]
pub struct Removed {
    pub uids: Vec<u32>,
    pub problems: Vec<String>,
}

/// Move many emails to `trash`, or delete them for good without one, and drop
/// their stored rows. Emails whose place another one has are left alone.
pub async fn remove_many<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    trash: Option<&str>,
    asked: &Asked,
) -> Result<Removed, AppError> {
    /// Keeps a command under the server's limit for one line.
    const AT_ONCE: usize = 200;
    let checked = check(session, db, account_id, folder, asked).await?;
    let mut removed = Removed::default();
    if !checked.others.is_empty() {
        removed.problems.push(format!("{} are other emails on the server now and were left alone", checked.others.len()));
    }
    let mut deleted = Vec::new();
    for batch in checked.ours.chunks(AT_ONCE) {
        let ids = ids_of(&db.safe_lock(), batch)?;
        let uids: Vec<u32> = batch.iter().map(|(uid, _)| *uid).collect();
        let done = match trash {
            Some(trash) => imap::move_messages(session, &uids, trash).await,
            None => imap::remove_messages(session, &uids).await,
        };
        match done {
            Ok(()) => {
                for (_, row) in batch {
                    forget(db, folder, *row)?;
                }
                removed.uids.extend(uids);
                deleted.extend(ids);
            }
            Err(e) => removed.problems.push(e.to_string()),
        }
    }
    for (uid, row) in checked.left {
        forget(db, folder, row)?;
        removed.uids.push(uid);
    }
    forget_copies(session, db, account_id, folder, &deleted).await;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::email::body_fetch::tests::wire;

    const INBOX: &str = "INBOX";
    const TRASH: &str = "[Gmail]/Trash";

    fn mac() -> Mutex<Connection> {
        let conn = Connection::open_in_memory().unwrap();
        db::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES ('a', 'me@kestrel.example', 'gmail', 'imap.example', 'smtp.example');
             INSERT INTO folders (account_id, name, folder_type) VALUES ('a', 'INBOX', 'inbox');",
        )
        .unwrap();
        fill(&conn, "old", 1..=3);
        Mutex::new(conn)
    }

    fn fill(conn: &Connection, who: &str, uids: std::ops::RangeInclusive<u32>) {
        for uid in uids {
            conn.execute(
                "INSERT INTO messages (account_id, folder_name, uid, date, message_id)
                 VALUES ('a', 'INBOX', ?1, '2026-07-09T10:00:00Z', ?2)",
                params![uid, id(who, uid)],
            )
            .unwrap();
        }
        db::sync_state::seed_if_missing_from_local_max(conn, "a", INBOX).unwrap();
        db::sync_state::upsert_success(conn, "a", INBOX, 3, 1).unwrap();
    }

    fn id(who: &str, uid: u32) -> String {
        format!("<{who}-{uid}@heron.example>")
    }

    fn left(db: &Mutex<Connection>) -> Vec<u32> {
        let mut uids = db::messages::get_uids_for_folder(&db.safe_lock(), "a", INBOX).unwrap();
        uids.sort_unstable();
        uids
    }

    /// A server whose INBOX holds `who`'s mail under `uids`. `refuse` answers
    /// BAD to the commands that start with it.
    async fn server(
        who: &'static str,
        uids: &'static [u32],
        refuse: &'static str,
    ) -> (async_imap::Session<impl imap::ImapIo>, std::sync::Arc<Mutex<Vec<String>>>) {
        wire(move |cmd| {
            let mut out = Vec::new();
            if !refuse.is_empty() && cmd.starts_with(refuse) {
                return vec!["{tag} BAD no such command".into()];
            }
            if cmd.starts_with("SELECT") {
                out.push("* OK [UIDVALIDITY 1] ok".into());
                out.push("* OK [UIDNEXT 9] ok".into());
            } else if let Some(rest) = cmd.strip_prefix("UID FETCH ") {
                let asked = |uid: u32| {
                    rest.split(' ').next().unwrap().split(',').any(|part| {
                        let (a, b) = part.split_once(':').unwrap_or((part, part));
                        (a.parse().unwrap()..=b.parse().unwrap()).contains(&uid)
                    })
                };
                for uid in uids.iter().copied().filter(|uid| asked(*uid)) {
                    let head = format!("Message-ID: {}\r\n\r\n", id(who, uid));
                    out.push(format!("* {uid} FETCH (UID {uid} BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{head})", head.len()));
                }
            } else if let Some(rest) = cmd.strip_prefix("UID SEARCH UID ") {
                let hits: String = uids.iter().filter(|uid| rest == uid.to_string()).map(|uid| format!(" {uid}")).collect();
                out.push(format!("* SEARCH{hits}"));
            } else if let Some(rest) = cmd.strip_prefix("UID SEARCH HEADER Message-ID ") {
                let hits: String = uids.iter().filter(|uid| id(who, **uid) == rest.trim_matches('"')).map(|uid| format!(" {uid}")).collect();
                out.push(format!("* SEARCH{hits}"));
            }
            out.push("{tag} OK done".into());
            out
        })
        .await
    }

    /// Move `uids` to `to` on that server: did it go well, and which MOVEs did it get?
    async fn run(
        db: &Mutex<Connection>,
        (who, there): (&'static str, &'static [u32]),
        uids: &[u32],
        to: &str,
        chosen: &[Chosen],
    ) -> (bool, Vec<String>) {
        run_asked(db, (who, there), &ask(db, uids, chosen), to).await
    }

    /// The same for what was noted earlier.
    async fn run_asked(
        db: &Mutex<Connection>,
        (who, there): (&'static str, &'static [u32]),
        asked: &Asked,
        to: &str,
    ) -> (bool, Vec<String>) {
        let (mut session, log) = server(who, there, "").await;
        let done = move_stored(&mut session, db, "a", INBOX, to, asked).await.is_ok();
        let moves = log.lock().unwrap().iter().filter_map(|c| c.strip_prefix("UID MOVE ")).map(|c| c.split(' ').next().unwrap().to_string()).collect();
        (done, moves)
    }

    fn ask(db: &Mutex<Connection>, uids: &[u32], chosen: &[Chosen]) -> Asked {
        let chosen = (!chosen.is_empty()).then(|| chosen.to_vec());
        asked(&db.safe_lock(), "a", INBOX, uids.to_vec(), chosen).unwrap()
    }

    fn pressed(db: &Mutex<Connection>, uids: &[u32]) -> Vec<Chosen> {
        choose(&db.safe_lock(), "a", INBOX, uids).unwrap()
    }

    #[tokio::test]
    async fn an_email_moves_when_it_is_still_the_one_that_was_chosen() {
        let db = mac();
        let chosen = pressed(&db, &[1]);
        // 2 is the rest of the conversation, looked up when the Undo was over.
        assert_eq!(run(&db, ("old", &[1, 2, 3]), &[1, 2], TRASH, &chosen).await, (true, vec!["1".into(), "2".into()]));
        assert_eq!(left(&db), [3]);
        assert_eq!(run(&mac(), ("old", &[1, 2, 3]), &[1], TRASH, &[]).await, (true, vec!["1".into()]));
    }

    #[tokio::test]
    async fn a_uid_that_is_another_email_on_the_server_is_not_moved() {
        let db = mac();
        assert_eq!(run(&db, ("new", &[1, 2, 3]), &[1, 2], TRASH, &[]).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3]);
    }

    /// You press Delete, and before the Undo is over the folder is found
    /// replaced and its new mail loaded. Now the UID, the stored row and the
    /// server all agree, on an email you never touched.
    #[tokio::test]
    async fn a_delete_that_waited_out_its_undo_does_not_hit_the_new_mail() {
        let db = mac();
        let chosen = pressed(&db, &[1, 2]);
        let generation = db::sync_state::get(&db.safe_lock(), "a", INBOX).unwrap().unwrap().generation;
        db::old_mail::set_aside(&db.safe_lock(), "a", INBOX, generation).unwrap().unwrap();
        assert!(choose(&db.safe_lock(), "a", INBOX, &[1]).is_err(), "nothing to choose from yet");
        assert_eq!(run(&db, ("new", &[1, 2, 3]), &[1, 2], TRASH, &chosen).await, (false, vec![]), "not loaded yet");
        fill(&db.safe_lock(), "new", 1..=3);
        assert_eq!(run(&db, ("new", &[1, 2, 3]), &[1, 2], TRASH, &chosen).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3]);
    }

    /// The first look goes to the row, so it also sees one that left alone.
    #[tokio::test]
    async fn an_email_that_left_meanwhile_does_not_stop_the_others() {
        let db = mac();
        let chosen = pressed(&db, &[1, 2]);
        db::messages::delete_uids(&db.safe_lock(), "a", INBOX, &[1]).unwrap();
        assert_eq!(run(&db, ("old", &[2, 3]), &[1, 2], TRASH, &chosen).await, (true, vec!["2".into()]));
        assert_eq!(left(&db), [3]);
        assert_eq!(run(&db, ("old", &[3]), &[1, 2], TRASH, &chosen).await, (false, vec![]), "that did nothing, so say so");
    }

    /// The server has nothing at 3. In the same mailbox it was removed there. In
    /// a new one it never was, and the row here is the only copy.
    #[tokio::test]
    async fn an_email_the_server_lacks_is_dropped_only_in_the_same_mailbox() {
        let db = mac();
        assert_eq!(run(&db, ("old", &[1, 2]), &[3], TRASH, &pressed(&db, &[3])).await, (true, vec![]));
        assert_eq!(left(&db), [1, 2]);
        // The next email to arrive there may get its number, so nothing is sent.
        for trash in [Some(TRASH), None] {
            let db = mac();
            let (mut session, log) = server("old", &[1, 2], "").await;
            let removed = remove_many(&mut session, &db, "a", INBOX, trash, &ask(&db, &[2, 3], &[])).await.unwrap();
            assert_eq!((removed.uids, removed.problems.len(), left(&db)), (vec![2, 3], 0, vec![1]));
            let log = log.lock().unwrap();
            let sent: Vec<_> = log.iter().filter(|c| c.starts_with("UID MOVE") || c.starts_with("UID STORE") || c.starts_with("UID EXPUNGE")).collect();
            assert!(!sent.is_empty() && sent.iter().all(|c| c.split(' ').nth(2) == Some("2")), "{sent:?}");
        }

        let db = mac();
        assert_eq!(run(&db, ("new", &[1, 2]), &[3], TRASH, &pressed(&db, &[3])).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3]);
        let (mut session, log) = server("new", &[1, 2], "").await;
        assert!(remove_many(&mut session, &db, "a", INBOX, None, &ask(&db, &[3], &[])).await.is_err());
        assert_eq!(left(&db), [1, 2, 3]);
        assert!(!log.lock().unwrap().iter().any(|c| c.starts_with("UID STORE")));
    }

    #[tokio::test]
    async fn nothing_can_be_moved_into_an_old_folder() {
        let db = mac();
        assert_eq!(run(&db, ("old", &[1, 2, 3]), &[1], "CXMail old mail 1", &[]).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3]);
    }

    /// Whoever names a number got it from what is stored here. When nothing is
    /// any more, the server may have an email there that nobody has seen.
    #[tokio::test]
    async fn an_email_that_was_never_stored_here_is_left_alone() {
        let db = mac();
        assert_eq!(run(&db, ("old", &[1, 2, 3, 7]), &[1, 7], TRASH, &[]).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3]);
        let cases: [(&'static [u32], usize); 2] = [(&[1, 2, 3, 7], 1), (&[1, 2, 3], 0)];
        for (there, others) in cases {
            let db = mac();
            let (mut session, log) = server("old", there, "").await;
            let removed = remove_many(&mut session, &db, "a", INBOX, None, &ask(&db, &[1, 7], &[])).await.unwrap();
            assert_eq!((removed.uids, removed.problems.len()), (vec![1], others), "{there:?}");
            assert_eq!(left(&db), [2, 3]);
            assert!(log.lock().unwrap().iter().any(|c| c == "UID EXPUNGE 1"));
        }
        // A refused question is no "nothing there".
        let (mut session, _) = server("old", &[1, 2, 3], "UID SEARCH").await;
        let db = mac();
        assert!(remove_many(&mut session, &db, "a", INBOX, None, &ask(&db, &[7], &[])).await.is_err());
    }

    /// 7 was nowhere when it was asked for. While this connected it arrived, and
    /// a sync stored it.
    #[tokio::test]
    async fn an_email_that_arrives_meanwhile_is_left_alone() {
        let arrives = |db: &Mutex<Connection>| fill(&db.safe_lock(), "old", 7..=7);
        let db = mac();
        let both = ask(&db, &[1, 7], &[]);
        arrives(&db);
        let (mut session, log) = server("old", &[1, 2, 3, 7], "").await;
        let removed = remove_many(&mut session, &db, "a", INBOX, Some(TRASH), &both).await.unwrap();
        assert_eq!((removed.uids, removed.problems.len(), left(&db)), (vec![1], 1, vec![2, 3, 7]));
        assert!(log.lock().unwrap().contains(&format!("UID MOVE 1 \"{TRASH}\"")));

        let db = mac();
        let both = ask(&db, &[1, 7], &pressed(&db, &[1]));
        arrives(&db);
        assert_eq!(run_asked(&db, ("old", &[1, 2, 3, 7]), &both, TRASH).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3, 7]);
        // Nor is it anybody's to drop once the server has lost it again.
        assert_eq!(run_asked(&db, ("old", &[1, 2, 3]), &both, TRASH).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3, 7]);
    }

    /// What a mail rule asks before it marks an email on the server.
    #[tokio::test]
    async fn only_an_email_that_was_compared_and_is_there_counts() {
        let stored = [(1, Some(id("old", 1))), (2, Some(id("else", 2))), (3, Some(id("old", 3)))];
        let (mut session, _) = server("old", &[1, 2, 7], "").await;
        let there = imap::compare_emails(&mut session, &stored).await.unwrap();
        // 2 is another email, 3 has left, and nobody knew of 7.
        assert_eq!([1, 2, 3, 7].map(|uid| there.is_there(&stored, uid)), [true, false, false, false]);
    }

    /// 2 is the rest of the conversation. It was there when the Undo was over,
    /// and then the folder was found replaced and loaded again.
    #[tokio::test]
    async fn the_rest_of_a_conversation_is_held_on_to_as_well() {
        let db = mac();
        let both = ask(&db, &[1, 2], &pressed(&db, &[1]));
        db::messages::delete_uids(&db.safe_lock(), "a", INBOX, &[2]).unwrap();
        fill(&db.safe_lock(), "new", 2..=2);
        db.safe_lock().execute("UPDATE messages SET message_id = '<old-2@heron.example>' WHERE uid = 2", []).unwrap();
        assert_eq!(run_asked(&db, ("old", &[1, 2, 3]), &both, TRASH).await, (false, vec![]));
        assert_eq!(left(&db), [1, 2, 3]);
        // It doesn't go without the one that was picked.
        let both = ask(&db, &[1, 2], &pressed(&db, &[1]));
        db::messages::delete_uids(&db.safe_lock(), "a", INBOX, &[1]).unwrap();
        assert_eq!(run_asked(&db, ("old", &[2, 3]), &both, TRASH).await, (false, vec![]));
        assert_eq!(left(&db), [2, 3]);
    }

    /// The server's part of removing 1, 2 and 7 (neither stored here nor on the
    /// server), and what is still stored.
    async fn remove(trash: Option<&str>, refuse: &'static str) -> (Vec<String>, Removed, Vec<u32>) {
        let db = mac();
        db.safe_lock().execute("UPDATE messages SET message_id = '<else@heron.example>' WHERE uid = 2", []).unwrap();
        let (mut session, log) = server("old", &[1, 2, 3], refuse).await;
        let removed = remove_many(&mut session, &db, "a", INBOX, trash, &ask(&db, &[1, 2, 7], &[])).await.unwrap();
        let log = log.lock().unwrap();
        let sent = log.iter().filter(|c| !["LOGIN", "SELECT", "UID FETCH", "UID SEARCH"].iter().any(|p| c.starts_with(p))).cloned().collect();
        (sent, removed, left(&db))
    }

    #[tokio::test]
    async fn many_go_at_once_and_nothing_else_goes_with_them() {
        let (sent, removed, left) = remove(Some(TRASH), "").await;
        assert_eq!((sent, removed.uids, left), (vec![format!("UID MOVE 1 \"{TRASH}\"")], vec![1], vec![2, 3]));
        assert_eq!(removed.problems.len(), 1, "2 is another email there");

        // For good: only this one is expunged, not what else is marked.
        let (sent, removed, left) = remove(None, "").await;
        assert_eq!(sent, ["UID STORE 1 +FLAGS (\\Deleted)", "UID EXPUNGE 1"]);
        assert_eq!((removed.uids, left), (vec![1], vec![2, 3]));

        // More than one at once.
        let db = mac();
        let (mut session, log) = server("old", &[1, 2, 3], "").await;
        assert_eq!(remove_many(&mut session, &db, "a", INBOX, Some(TRASH), &ask(&db, &[1, 3], &[])).await.unwrap().uids, [1, 3]);
        assert!(log.lock().unwrap().contains(&format!("UID MOVE 1,3 \"{TRASH}\"")));

        // Refused: nothing is gone there, so nothing goes here.
        let (sent, removed, left) = remove(None, "UID STORE").await;
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!((removed.uids, removed.problems.len(), left), (vec![], 2, vec![1, 2, 3]));
    }

    const ALL: &str = "[Gmail]/All Mail";

    /// `mac`, whose emails 1 to 3 were also found by a search: 1 and 2 in All
    /// Mail as 51 and 52, 1 under a label, in Drafts and in an old folder.
    fn searched() -> Mutex<Connection> {
        let db = mac();
        let conn = db.safe_lock();
        for (name, kind) in [(TRASH, "trash"), (ALL, "archive"), ("Clients", "other"), ("[Gmail]/Drafts", "drafts"), ("CXMail old mail 1", "old")] {
            conn.execute("INSERT INTO folders (account_id, name, folder_type) VALUES ('a', ?1, ?2)", [name, kind]).unwrap();
        }
        for (name, uid, of) in [(ALL, 51, 1), (ALL, 52, 2), ("Clients", 61, 1), ("[Gmail]/Drafts", 71, 1), ("CXMail old mail 1", 81, 1)] {
            conn.execute(
                "INSERT INTO messages (account_id, folder_name, uid, date, message_id) VALUES ('a', ?1, ?2, '2026-07-09T10:00:00Z', ?3)",
                params![name, uid, id("old", of)],
            )
            .unwrap();
        }
        drop(conn);
        db
    }

    fn at(db: &Mutex<Connection>, folder: &str) -> Vec<u32> {
        let mut uids = db::messages::get_uids_for_folder(&db.safe_lock(), "a", folder).unwrap();
        uids.sort_unstable();
        uids
    }

    /// A server with several folders: who is at which UID in each.
    async fn folders(
        mail: &'static [(&'static str, &'static [(u32, &'static str, u32)])],
        no_select: &'static str,
    ) -> async_imap::Session<impl imap::ImapIo> {
        let selected: Mutex<&'static [(u32, &'static str, u32)]> = Mutex::new(&[]);
        wire(move |cmd| {
            let mut out: Vec<String> = Vec::new();
            let open = *selected.lock().unwrap();
            if let Some(name) = cmd.strip_prefix("SELECT ") {
                let name = name.trim_matches('"');
                if name == no_select {
                    return vec!["{tag} NO no such mailbox".into()];
                }
                *selected.lock().unwrap() = mail.iter().find(|(n, _)| *n == name).map(|(_, m)| *m).unwrap_or(&[]);
                out.push("* OK [UIDVALIDITY 1] ok".into());
                out.push("* OK [UIDNEXT 99] ok".into());
            } else if let Some(rest) = cmd.strip_prefix("UID FETCH ") {
                let set = rest.split(' ').next().unwrap();
                let asked = |uid: u32| {
                    set.split(',').any(|part| {
                        let (a, b) = part.split_once(':').unwrap_or((part, part));
                        (a.parse().unwrap()..=b.parse().unwrap()).contains(&uid)
                    })
                };
                for (uid, who, n) in open.iter().filter(|(uid, ..)| asked(*uid)) {
                    let head = format!("Message-ID: {}\r\n\r\n", id(who, *n));
                    out.push(format!("* {uid} FETCH (UID {uid} BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{head})", head.len()));
                }
            } else if let Some(rest) = cmd.strip_prefix("UID SEARCH UID ") {
                let hits: String = open.iter().filter(|(uid, ..)| rest.split(',').any(|r| r == uid.to_string())).map(|(uid, ..)| format!(" {uid}")).collect();
                out.push(format!("* SEARCH{hits}"));
            } else if let Some(rest) = cmd.strip_prefix("UID SEARCH HEADER Message-ID ") {
                let hits: String = open.iter().filter(|(_, who, n)| id(who, *n) == rest.trim_matches('"')).map(|(uid, ..)| format!(" {uid}")).collect();
                out.push(format!("* SEARCH{hits}"));
            }
            out.push("{tag} OK done".into());
            out
        })
        .await
        .0
    }

    const OLD_INBOX: (&str, &[(u32, &str, u32)]) = ("INBOX", &[(1, "old", 1), (2, "old", 2), (3, "old", 3)]);

    /// Gmail takes a trashed email out of All Mail and every label.
    #[tokio::test]
    async fn a_deleted_email_takes_its_stored_copies_along() {
        let db = searched();
        let mut session = folders(&[OLD_INBOX, (ALL, &[(52, "old", 2)])], "").await;
        move_stored(&mut session, &db, "a", INBOX, TRASH, &ask(&db, &[1], &[])).await.unwrap();
        assert_eq!((at(&db, INBOX), at(&db, ALL), at(&db, "Clients")), (vec![2, 3], vec![52], vec![]));
        assert_eq!((at(&db, "[Gmail]/Drafts"), at(&db, "CXMail old mail 1")), (vec![71], vec![81]), "never from here");

        let db = searched();
        let mut session = folders(&[OLD_INBOX, (ALL, &[])], "Clients").await;
        remove_many(&mut session, &db, "a", INBOX, Some(TRASH), &ask(&db, &[1, 2], &[])).await.unwrap();
        assert_eq!((at(&db, INBOX), at(&db, ALL)), (vec![3], vec![]), "the only two rows in All Mail");
        assert_eq!(at(&db, "Clients"), [61], "that folder gave no answer, and the delete still went well");
    }

    /// What was found on a search is often one single row.
    #[tokio::test]
    async fn the_only_stored_copy_in_all_mail_goes_too() {
        let db = searched();
        db::messages::delete_uids(&db.safe_lock(), "a", ALL, &[52]).unwrap();
        let mut session = folders(&[OLD_INBOX, (ALL, &[(40, "other", 1)])], "").await;
        move_stored(&mut session, &db, "a", INBOX, TRASH, &ask(&db, &[1], &[])).await.unwrap();
        assert_eq!(at(&db, ALL), Vec::<u32>::new());
    }

    #[tokio::test]
    async fn a_copy_stays_when_the_server_still_has_it_or_cannot_be_believed() {
        // Not Gmail: the copy is an email of its own.
        let there = folders(&[OLD_INBOX, (ALL, &[(51, "old", 1), (52, "old", 2)]), ("Clients", &[(61, "old", 1)])], "").await;
        // Another email has the number now.
        let taken = folders(&[OLD_INBOX, (ALL, &[(51, "new", 1), (52, "old", 2)]), ("Clients", &[(61, "new", 1)])], "").await;
        for mut session in [there, taken] {
            let db = searched();
            move_stored(&mut session, &db, "a", INBOX, TRASH, &ask(&db, &[1], &[])).await.unwrap();
            assert_eq!((at(&db, INBOX), at(&db, ALL), at(&db, "Clients")), (vec![2, 3], vec![51, 52], vec![61]));
        }
    }

    /// Archiving takes an email out of INBOX only, so nobody is asked.
    #[tokio::test]
    async fn archiving_leaves_the_copy_in_all_mail() {
        let db = searched();
        let mut session = folders(&[OLD_INBOX, (ALL, &[])], "").await;
        move_stored(&mut session, &db, "a", INBOX, ALL, &ask(&db, &[1], &[])).await.unwrap();
        assert_eq!((at(&db, INBOX), at(&db, ALL)), (vec![2, 3], vec![51, 52]));
    }
}

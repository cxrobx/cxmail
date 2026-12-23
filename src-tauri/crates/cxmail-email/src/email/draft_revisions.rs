//! A draft's revisions as the SERVER sees them (T666).
//!
//! `db::drafts` is each Mac's own belief about which UID is a draft's current
//! revision. It is fed by that Mac's writers and its folder sync, so it lags
//! whatever another machine wrote since. Two CXMail installs (or the app on
//! one Mac and `cxmail-mcp` on another) editing one draft used to trust that
//! belief: one Mac's compose window autosaved its stale text as a fresh
//! revision over an agent's edit from another Mac, and that agent's next
//! `edit_draft` by `draft_id` failed on a UID the window had already retired.
//!
//! The fix is to ask the server before every write. Every revision CXMail
//! writes carries `X-CXMail-Draft-Id` (`draft_local::DRAFT_ID_HEADER`), and
//! inside one UIDVALIDITY generation UIDs only ascend, so the highest UID in
//! the Drafts folder carrying a draft's id IS its newest revision, whoever
//! wrote it. This module is that one question (`scan`) plus the two pure rules
//! every writer applies to the answer (`resolve`, `superseded`).
//!
//! The scan fetches only the header field, for the whole folder, and matches
//! client-side. It deliberately does not use `UID SEARCH HEADER`: Gmail's
//! IMAP search runs on its own index, and a custom `X-` header is not
//! something to bet a draft on. A Drafts folder is small, so the fetch is too.

use crate::email::draft_local::DRAFT_ID_HEADER;
use crate::email::imap::{self, ImapIo};
use crate::email::message_id::normalize_message_id;
use crate::error::AppError;
use crate::{db, LockExt};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Every CXMail draft revision in the currently relevant folder, grouped by
/// draft id: `draft_id -> UIDs ascending`. Revisions without the header
/// (another client's drafts, or a draft Gmail's web composer rebuilt) are not
/// in it: they degrade to "unknown", never to a wrong match.
pub type DraftIndex = BTreeMap<String, Vec<u32>>;

/// What the folder held when it was scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftScan {
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub drafts: DraftIndex,
    /// The Message-ID of every revision in `drafts`, for `db::drafts::link`.
    pub names: BTreeMap<u32, String>,
}

impl DraftScan {
    /// UIDs of `draft_id`, ascending. Empty when the server has none.
    pub fn revisions(&self, draft_id: &str) -> &[u32] {
        self.drafts.get(draft_id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The draft id that revision `uid` carries, if any.
    pub fn draft_id_of(&self, uid: u32) -> Option<&str> {
        self.drafts
            .iter()
            .find(|(_, uids)| uids.contains(&uid))
            .map(|(id, _)| id.as_str())
    }

    /// The Message-ID of revision `uid`.
    pub fn name_of(&self, uid: u32) -> Option<&str> {
        self.names.get(&uid).map(String::as_str)
    }
}

/// SELECT `folder` and read every message's `X-CXMail-Draft-Id`. Leaves
/// `folder` selected, so a caller can APPEND / STORE straight after.
///
/// All of them or an error: a revision missing from the answer would read as
/// "nobody saved this since".
pub async fn scan<S: ImapIo>(session: &mut async_imap::Session<S>, folder: &str) -> Result<DraftScan, AppError> {
    use async_imap::imap_proto::Response;
    crate::db::old_mail::check_on_server(folder)?;
    let mailbox = session
        .select(folder)
        .await
        .map_err(|e| AppError::Imap(format!("SELECT {folder} failed: {e}")))?;
    let uidvalidity = mailbox
        .uid_validity
        .ok_or_else(|| AppError::Imap("No UIDVALIDITY in SELECT response".to_string()))?;
    let uidnext = mailbox.uid_next.unwrap_or(0);
    let mut drafts = DraftIndex::new();
    let mut names = BTreeMap::new();
    // `1:*` on an empty mailbox is a BAD on some servers; nothing to read anyway.
    if mailbox.exists == 0 {
        return Ok(DraftScan { uidvalidity, uidnext, drafts, names });
    }
    let command =
        format!("UID FETCH 1:* (UID BODY.PEEK[HEADER.FIELDS ({} MESSAGE-ID)])", DRAFT_ID_HEADER.to_ascii_uppercase());
    imap::run_to_completion(session, &command, |resp| {
        let Response::Fetch(_, attrs) = resp else { return };
        let text = imap::fetched_section(attrs).flatten().and_then(|h| std::str::from_utf8(h).ok()).unwrap_or("");
        if let (Some(uid), Some(id)) = (imap::fetched_uid(attrs), parse_draft_id(text)) {
            drafts.entry(id).or_default().push(uid);
            names.extend(imap::extract_message_id(text).map(|name| (uid, name)));
        }
    })
    .await
    .map_err(|e| AppError::Imap(format!("FETCH draft ids in {folder} failed: {e}")))?;
    for uids in drafts.values_mut() {
        uids.sort_unstable();
        uids.dedup();
    }
    Ok(DraftScan { uidvalidity, uidnext, drafts, names })
}

/// Does the server have the draft being edited here at `uid`? A new mailbox can
/// have another one there (gotcha #75). `known` is its draft id, for a draft
/// this Mac keeps track of, and `stored` its cached row
/// (`old_mail::message_ids`).
///
/// Only a yes lets the UID be retired. Another draft must not be replaced, nor
/// its id taken over. One that is gone leaves its number to whoever saves next,
/// and one without a name could be anybody's: a duplicate can be deleted.
///
/// That the stored row is the one on the server says nothing about `known`:
/// both can be a draft that got the number later. CXMail saves every revision
/// with the draft's id, and with a Message-ID of its own, which speaks for a
/// server that dropped the id.
pub async fn is_same_draft<S: ImapIo>(
    session: &mut async_imap::Session<S>,
    scan: &DraftScan,
    uid: u32,
    known: Option<&str>,
    stored: &[(u32, Option<String>)],
) -> Result<bool, AppError> {
    match (scan.draft_id_of(uid), known) {
        (Some(there), Some(here)) => Ok(there == here),
        _ => {
            let name = stored.iter().find(|(at, _)| *at == uid).and_then(|(_, id)| normalize_message_id(id.as_deref()?));
            let named = name.is_some_and(|name| known.is_none() || name.ends_with("@cxmail.app>"));
            let there = imap::compare_emails(session, stored).await?;
            Ok(named && there.other.is_empty() && there.absent.is_empty())
        }
    }
}

/// The id under which the draft at `uid` goes on, or None when it needs a new
/// one. `known` is the id a pointer here has for that number, and `ours` what
/// [`is_same_draft`] said.
///
/// A pointer to another draft must not lend its id: whoever still edits that
/// one by its id would replace this one. While the server has revisions of it
/// somewhere else it was only moved on, which [`resolve`] reports.
pub fn id_to_keep<'a>(scan: &'a DraftScan, uid: u32, known: Option<&'a str>, ours: bool) -> Option<&'a str> {
    match known {
        Some(id) => (ours || !scan.revisions(id).is_empty()).then_some(id),
        None => scan.draft_id_of(uid).filter(|_| ours),
    }
}

/// The draft id in a `HEADER.FIELDS (X-CXMAIL-DRAFT-ID)` response, if present.
/// Header names are case-insensitive (RFC 5322 §1.2.2).
pub fn parse_draft_id(header_text: &str) -> Option<String> {
    let name = DRAFT_ID_HEADER.to_ascii_lowercase();
    header_text.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k.trim().to_ascii_lowercase() == name)
            .then(|| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

/// Which revision a writer should replace, given what the server holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Write over this UID. Equal to `expected` unless the caller asked to
    /// follow the newest revision and the server had moved on.
    Write(u32),
    /// The server's newest revision is not the one the caller named, and the
    /// caller asked for exactly that one: refuse, before any APPEND.
    Moved { current: u32 },
    /// No revision of this draft carries the header. The caller falls back to
    /// its own existence check on `expected`.
    Unknown,
}

/// `revisions` ascending (from `DraftScan::revisions`). `follow_newest` is
/// true for a writer that addressed the logical draft (`draft_id`, no
/// `expected_uid`) and false for one holding a specific revision: the
/// compose window's autosave, or an agent that named a UID.
pub fn resolve(revisions: &[u32], expected: u32, follow_newest: bool) -> Resolution {
    let Some(&newest) = revisions.last() else {
        return Resolution::Unknown;
    };
    if newest == expected || follow_newest {
        Resolution::Write(newest)
    } else {
        Resolution::Moved { current: newest }
    }
}

/// The revisions to retire once `new_uid` is on the server: the one replaced
/// (none unless [`is_same_draft`] said yes)
/// plus every older revision of the same draft a lost race left behind, and
/// never anything at or above `new_uid` (a revision another writer appended
/// after ours is newer than ours, and is theirs to retire).
pub fn superseded(revisions: &[u32], replaced: Option<u32>, new_uid: u32) -> Vec<u32> {
    let mut out: Vec<u32> = revisions
        .iter()
        .copied()
        .chain(replaced)
        .filter(|&u| u < new_uid)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Point this Mac's `drafts` rows at the newest revision `scan` saw of every
/// draft in it. `db::drafts::link` is forward-only within a generation, so
/// this never regresses a row, and it creates the row for a draft another
/// machine started that this one has not synced yet.
pub fn link_scan(
    conn: &rusqlite::Connection,
    account_id: &str,
    folder: &str,
    scan: &DraftScan,
) {
    for (id, uids) in &scan.drafts {
        if let Some(&newest) = uids.last() {
            if let Err(e) =
                crate::db::drafts::link(conn, id, account_id, folder, scan.uidvalidity, newest, scan.name_of(newest))
            {
                log::warn!("draft scan: linking {id} to UID {newest} in {folder} failed: {e}");
            }
        }
    }
}

/// Retire `uids` from `folder`, one targeted `UID EXPUNGE` each (gotcha #57:
/// a mailbox-wide EXPUNGE would also purge what another client marked
/// `\Deleted`). Returns the ones actually retired, for [`evict`]. Failures are
/// logged, never fatal: a revision left behind is a duplicate, and the next
/// save's `superseded` retires it.
pub async fn retire<S: ImapIo>(session: &mut async_imap::Session<S>, folder: &str, uids: &[u32]) -> Vec<Retired> {
    if uids.is_empty() {
        return Vec::new();
    }
    if let Err(e) = imap::select_folder(session, folder).await {
        log::warn!("draft retire: SELECT {folder} failed: {e}");
        return Vec::new();
    }
    let mut names = match imap::fetch_message_ids_checked(session, uids).await {
        Ok(names) => names,
        Err(e) => {
            log::warn!("draft retire: could not read {uids:?} in {folder}: {e}");
            return Vec::new();
        }
    };
    let mut retired = Vec::with_capacity(uids.len());
    for &uid in uids {
        let Some(name) = names.remove(&uid) else { continue };
        match imap::remove_messages(session, &[uid]).await {
            Ok(()) => retired.push((uid, name)),
            Err(e) => log::warn!("draft retire: UID {uid} in {folder} not retired: {e}"),
        }
    }
    retired
}

/// The UID and Message-ID of a revision [`retire`] removed.
pub type Retired = (u32, Option<String>);

/// Drop the `retired` revisions stored here. An email with another Message-ID
/// at one of their UIDs is from the mailbox before this one, and it exists only
/// here until the folder's next sync sets it aside (gotcha #75).
pub fn evict(conn: &rusqlite::Connection, account_id: &str, folder: &str, retired: &[Retired]) -> Result<(), AppError> {
    for (uid, name) in retired {
        let stored = crate::db::messages::message_id_at(conn, account_id, folder, *uid)?.flatten();
        if name.is_some() && stored.as_deref().and_then(normalize_message_id) == *name {
            crate::db::messages::delete_uids(conn, account_id, folder, &[*uid])?;
        }
    }
    Ok(())
}

/// The draft revision an email was sent from, as the Outbox noted it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Revision {
    pub folder: String,
    pub uid: u32,
    pub uidvalidity: u32,
    pub draft_id: String,
}

impl Revision {
    fn matches(&self, scan: &DraftScan) -> bool {
        self.uidvalidity > 0
            && self.uidvalidity == scan.uidvalidity
            && scan.revisions(&self.draft_id).last() == Some(&self.uid)
    }
}

/// Move the draft of an email that was sent to `trash`. Does nothing once the
/// draft was saved again, here or on another Mac.
pub async fn trash_sent<S: ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<rusqlite::Connection>,
    account_id: &str,
    sent: &Revision,
    trash: &str,
) -> Result<(), AppError> {
    if !sent.matches(&scan(session, &sent.folder).await?) {
        return Ok(());
    }
    // The row to drop here goes by this name, see `evict`.
    let mut names = imap::fetch_message_ids_checked(session, &[sent.uid])
        .await
        .map_err(|e| AppError::Imap(format!("FETCH Message-ID in {} failed: {e}", sent.folder)))?;
    let Some(name) = names.remove(&sent.uid) else {
        return Ok(());
    };
    let token = uuid::Uuid::new_v4().to_string();
    {
        let conn = db.safe_lock();
        let tx = conn.unchecked_transaction()?;
        let Some(pointer) = db::drafts::get(&tx, &sent.draft_id)? else {
            return Ok(());
        };
        if pointer.account_id != account_id
            || pointer.folder_name != sent.folder
            || pointer.uidvalidity != sent.uidvalidity
            || db::drafts::claim(&tx, &sent.draft_id, sent.uid, &token)? != db::drafts::ClaimOutcome::Claimed
        {
            return Ok(());
        }
        tx.commit()?;
    }
    // The scan left exactly this mailbox selected. The edit claim is
    // short-lived even if the connection dies or the app quits.
    let moved = imap::move_message(session, sent.uid, trash).await;
    let conn = db.safe_lock();
    db::drafts::release(&conn, &sent.draft_id, &token)?;
    moved?;
    evict(&conn, account_id, &sent.folder, &[(sent.uid, name)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_header_case_insensitively_and_ignores_others() {
        let text = "x-cxmail-draft-id:  7f3e2a10-0001 \r\n\r\n";
        assert_eq!(parse_draft_id(text).as_deref(), Some("7f3e2a10-0001"));
        assert_eq!(
            parse_draft_id("X-CXMail-Draft-Id: d1\r\n").as_deref(),
            Some("d1")
        );
        assert_eq!(parse_draft_id("Subject: hi\r\n\r\n"), None);
        assert_eq!(parse_draft_id("X-CXMail-Draft-Id:   \r\n"), None);
        assert_eq!(parse_draft_id(""), None);
    }

    #[test]
    fn the_newest_revision_is_current_and_a_stale_writer_is_refused() {
        // The 2026-11-13 failure: Mac B held 1128, Mac A wrote 1129.
        assert_eq!(resolve(&[1128, 1129], 1129, false), Resolution::Write(1129));
        assert_eq!(
            resolve(&[1128, 1129], 1128, false),
            Resolution::Moved { current: 1129 }
        );
        // Our revision is already gone and only a newer one is left.
        assert_eq!(resolve(&[1130], 1127, false), Resolution::Moved { current: 1130 });
    }

    #[test]
    fn a_writer_addressing_the_logical_draft_follows_the_newest() {
        // Mac A's edit_draft by draft_id, with its cache still on 1129.
        assert_eq!(resolve(&[1130], 1129, true), Resolution::Write(1130));
        assert_eq!(resolve(&[1129], 1129, true), Resolution::Write(1129));
    }

    #[test]
    fn no_tagged_revision_is_unknown_not_a_match() {
        assert_eq!(resolve(&[], 10, true), Resolution::Unknown);
        assert_eq!(resolve(&[], 10, false), Resolution::Unknown);
    }

    #[test]
    fn superseded_takes_everything_older_and_nothing_newer() {
        // Leftover duplicates from the race are retired with the replaced one.
        assert_eq!(superseded(&[1128, 1130], Some(1130), 1131), vec![1128, 1130]);
        // The replaced UID is retired even when it carries no header.
        assert_eq!(superseded(&[], Some(42), 43), vec![42]);
        assert!(superseded(&[], None, 43).is_empty());
        // A revision appended after ours is newer and stays.
        assert_eq!(superseded(&[10, 12, 14], Some(12), 13), vec![10, 12]);
        // Never the new revision itself.
        assert_eq!(superseded(&[10, 11], Some(10), 11), vec![10]);
    }

    #[test]
    fn scan_lookups() {
        let mut drafts = DraftIndex::new();
        drafts.insert("a".into(), vec![3, 7]);
        drafts.insert("b".into(), vec![5]);
        let s = DraftScan { uidvalidity: 1, uidnext: 8, drafts, names: Default::default() };
        assert_eq!(s.revisions("a"), &[3, 7]);
        assert_eq!(s.revisions("zzz"), &[] as &[u32]);
        assert_eq!(s.draft_id_of(5), Some("b"));
        assert_eq!(s.draft_id_of(4), None);
    }

    /// Drafts `(uid, X-CXMail-Draft-Id, Message-ID)` on a server that ends its
    /// answers to FETCH with `end`.
    async fn drafts(
        there: &'static [(u32, &'static str, &'static str)],
        end: &'static str,
    ) -> async_imap::Session<impl ImapIo> {
        drafts_and_log(there, end).await.0
    }

    async fn drafts_and_log(
        there: &'static [(u32, &'static str, &'static str)],
        end: &'static str,
    ) -> (async_imap::Session<impl ImapIo>, std::sync::Arc<Mutex<Vec<String>>>) {
        let reply = move |cmd: &str| {
            let mut out: Vec<String> = Vec::new();
            if cmd.starts_with("SELECT") {
                out.push(format!("* {} EXISTS", there.len()));
                out.push("* OK [UIDVALIDITY 1] ok".into());
                out.push("* OK [UIDNEXT 10] ok".into());
            }
            if let Some(rest) = cmd.strip_prefix("UID FETCH ") {
                let one: Option<u32> = rest.split(' ').next().unwrap().parse().ok();
                for (uid, tag, id) in there.iter().filter(|(uid, ..)| one.is_none_or(|one| one == *uid)) {
                    let mut head = String::new();
                    for (asked, name, value) in [("X-CXMAIL", "X-CXMail-Draft-Id", tag), ("MESSAGE-ID", "Message-ID", id)] {
                        if rest.contains(asked) && !value.is_empty() {
                            head += &format!("{name}: {value}\r\n");
                        }
                    }
                    head += "\r\n";
                    out.push(format!("* 1 FETCH (UID {uid} BODY[HEADER.FIELDS (X)] {{{}}}\r\n{head})", head.len()));
                }
                out.push(end.into());
            } else {
                out.push("{tag} OK done".into());
            }
            out
        };
        crate::email::body_fetch::tests::wire(reply).await
    }

    #[test]
    fn retains_replaced_or_reused_uids() {
        let source = Revision { folder: "Drafts".into(), uid: 7, uidvalidity: 42, draft_id: "original".into() };
        let mut scan = DraftScan { uidnext: 8, uidvalidity: 42, drafts: Default::default(), names: Default::default() };
        scan.drafts.insert("other".into(), vec![7]);
        assert!(!source.matches(&scan));
        scan.drafts.clear();
        scan.drafts.insert("original".into(), vec![7]);
        assert!(source.matches(&scan));
        scan.uidvalidity = 43;
        assert!(!source.matches(&scan));
        scan.uidvalidity = 42;
        scan.drafts.insert("original".into(), vec![7, 8]);
        assert!(!source.matches(&scan));
    }

    /// The draft of a sent email goes to the trash and its row here with it. At
    /// its number the only copy of an older draft may still be stored.
    #[tokio::test]
    async fn the_draft_of_a_sent_email_takes_no_other_row_with_it() {
        let there: &[_] = &[(2, "d1", "<m2@x.example>"), (3, "d3", "")];
        // (the draft, the Message-ID stored at its number, does it move there?, is the row left?)
        for (uid, id, stored, moves, left) in [
            (2, "d1", Some("<m2@x.example>"), true, 0),
            (2, "d1", Some("<old@x.example>"), true, 1),
            (2, "d1", None, true, 1),
            (3, "d3", Some("<old@x.example>"), true, 1), // the draft has no name
            (3, "d3", None, true, 1),
            (2, "d3", Some("<m2@x.example>"), false, 1), // saved again since
        ] {
            let conn = rusqlite::Connection::open_in_memory().unwrap();
            crate::db::schema::initialize(&conn).unwrap();
            conn.execute_batch(
                "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                     VALUES ('a', 'me@kestrel.example', 'gmail', 'imap.example', 'smtp.example');",
            )
            .unwrap();
            db::drafts::link(&conn, id, "a", "Drafts", 1, uid, None).unwrap();
            conn.execute(
                "INSERT INTO messages (account_id, folder_name, uid, date, message_id) VALUES ('a', 'Drafts', ?1, '2026-07-09T10:00:00Z', ?2)",
                rusqlite::params![uid, stored],
            )
            .unwrap();
            db::sync_state::upsert_success(&conn, "a", "Drafts", 9, 1).unwrap();
            let db = Mutex::new(conn);
            let sent = Revision { folder: "Drafts".into(), uid, uidvalidity: 1, draft_id: id.into() };
            let (mut session, log) = drafts_and_log(there, "{tag} OK done").await;
            trash_sent(&mut session, &db, "a", &sent, "Trash").await.unwrap();
            assert_eq!(log.lock().unwrap().iter().any(|c| c.starts_with("UID MOVE")), moves, "{uid} {id}");
            let here = db::messages::get_uids_for_folder(&db.safe_lock(), "a", "Drafts").unwrap();
            assert_eq!(here.len(), left, "{uid} {id} {stored:?}");
            assert!(!db::drafts::claim_active(&db.safe_lock(), id).unwrap());
        }
    }

    /// Reading "nobody saved this since" out of half an answer would put an old
    /// text over a newer one.
    #[tokio::test]
    async fn a_scan_is_whole_or_an_error() {
        let there: &[_] = &[(3, "d1", "<m3@x.example>"), (7, "d1", "<m7@x.example>"), (8, "", "<m8@x.example>")];
        let scan = scan(&mut drafts(there, "{tag} OK done").await, "Drafts").await.unwrap();
        assert_eq!((scan.uidvalidity, scan.revisions("d1"), scan.drafts.len()), (1, &[3, 7][..], 1));
        assert_eq!([3, 7, 9].map(|uid| scan.name_of(uid)), [Some("<m3@x.example>"), Some("<m7@x.example>"), None]);
        for end in ["{tag} NO later", "CLOSE"] {
            assert!(super::scan(&mut drafts(there, end).await, "Drafts").await.is_err(), "{end}");
        }
        assert!(super::scan(&mut drafts(there, "{tag} OK done").await, "CXMail old mail 1").await.is_err());
    }

    /// A pointer can outlive its draft and name the number another one got.
    #[test]
    fn a_pointer_to_another_draft_doesnt_lend_its_id() {
        let mut scan = DraftScan { uidvalidity: 1, uidnext: 9, drafts: DraftIndex::new(), names: Default::default() };
        scan.drafts.insert("tagged".into(), vec![3]);
        scan.drafts.insert("moved".into(), vec![4, 7]);
        // (uid, the pointer's id, is it that draft?, the id to go on with)
        for (uid, known, ours, id) in [
            (1, Some("sent"), false, None),
            (1, Some("sent"), true, Some("sent")), // the server dropped the header
            (3, Some("tagged"), true, Some("tagged")),
            (3, Some("sent"), false, None),
            (2, Some("moved"), false, Some("moved")), // saved since: a conflict to report
            (3, None, true, Some("tagged")),
            (3, None, false, None),
            (1, None, true, None),
        ] {
            assert_eq!(id_to_keep(&scan, uid, known, ours), id, "{uid} {known:?} {ours}");
        }
    }

    /// The new mailbox has a new draft at 1, where an old one is stored here.
    /// Somebody who has the old one open and saves it must not replace the new
    /// one with it, nor take over its id.
    #[tokio::test]
    async fn a_new_draft_isnt_replaced_by_the_old_one_at_its_number() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES ('a', 'me@kestrel.example', 'gmail', 'imap.example', 'smtp.example');
             INSERT INTO messages (account_id, folder_name, uid, date, message_id) VALUES
                 ('a', 'Drafts', 1, '2026-07-09T10:00:00Z', '<old@x.example>'),
                 ('a', 'Drafts', 2, '2026-07-09T10:00:00Z', '<second@x.example>');",
        )
        .unwrap();
        let there: &[_] = &[(1, "new", "<new@x.example>"), (2, "second", "<second@x.example>")];
        let mut session = drafts(there, "{tag} OK done").await;
        let scan = scan(&mut session, "Drafts").await.unwrap();
        link_scan(&conn, "a", "Drafts", &scan);
        // What the editors go by: the id at the number, and then the answer below.
        let found = |uid| db::drafts::find_by_uid(&conn, "a", "Drafts", uid).unwrap().map(|row| row.draft_id);
        assert_eq!((found(1), found(2).as_deref()), (None, Some("second")));
        let stored = db::old_mail::message_ids(&conn, "a", "Drafts", &[1]).unwrap();
        assert!(!is_same_draft(&mut session, &scan, 1, None, &stored).await.unwrap());
        assert!(superseded(scan.revisions("fresh"), None, 3).is_empty());
    }

    /// Gotcha #75: in a new mailbox the number of a draft is another draft's.
    #[tokio::test]
    async fn a_number_is_not_proof_of_a_draft() {
        let there: &[_] =
            &[(1, "theirs", "<m1@x.example>"), (2, "", "<m2@x.example>"), (3, "", ""), (4, "", "<m4@cxmail.app>")];
        // (uid, its draft id here, its Message-ID here, is it the same?)
        for (uid, known, stored, same) in [
            (1, Some("theirs"), Some("<m1@x.example>"), true),
            (1, Some("ours"), Some("<m1@x.example>"), false),
            (1, Some("ours"), None, false),
            (1, None, Some("<m1@x.example>"), true), // never linked here: its id there is its own
            (1, None, Some("<ours@x.example>"), false),
            (4, Some("ours"), Some("<m4@cxmail.app>"), true), // the server dropped the header
            (4, Some("ours"), Some("<m5@cxmail.app>"), false),
            // Its id was at 2 once. This one was written elsewhere and got the number later.
            (2, Some("ours"), Some("<m2@x.example>"), false),
            (2, None, Some("<m2@x.example>"), true),
            (2, Some("ours"), Some("<ours@x.example>"), false),
            // Gone: whoever saves next in the new mailbox gets this number.
            (9, Some("ours"), Some("<m9@cxmail.app>"), false),
            (9, None, Some("<ours@x.example>"), false),
            // Nothing to tell it by, on the server or here.
            (3, Some("ours"), Some(""), false),
            (3, Some("ours"), None, false),
            (2, Some("ours"), None, false),
        ] {
            let mut session = drafts(there, "{tag} OK done").await;
            let scan = scan(&mut session, "Drafts").await.unwrap();
            let row = [(uid, stored.map(str::to_string))];
            let answer = is_same_draft(&mut session, &scan, uid, known, &row).await.unwrap();
            assert_eq!(answer, same, "{uid} {known:?} {stored:?}");
        }
        let mut session = drafts(there, "{tag} NO later").await;
        let scan = DraftScan { uidvalidity: 1, uidnext: 0, drafts: DraftIndex::new(), names: Default::default() };
        assert!(is_same_draft(&mut session, &scan, 2, None, &[(2, Some("<m2@x.example>".into()))]).await.is_err());
        // A draft that has no row here at all.
        let mut session = drafts(there, "{tag} OK done").await;
        assert!(!is_same_draft(&mut session, &scan, 2, None, &[]).await.unwrap());
    }

    /// A revision that was removed on the server goes here too, by its name:
    /// the same number may still hold a draft of the mailbox before this one,
    /// and that is the only copy.
    #[tokio::test]
    async fn only_the_revision_that_was_retired_is_dropped_here() {
        let there: &[_] = &[(1, "d1", "<m1@x.example>"), (2, "d1", ""), (3, "d1", "<m3@x.example>")];
        let mut session = drafts(there, "{tag} OK done").await;
        let retired = retire(&mut session, "Drafts", &[1, 2, 3, 9]).await;
        let name = |id: &str| Some(id.to_string());
        assert_eq!(retired, [(1, name("<m1@x.example>")), (2, None), (3, name("<m3@x.example>"))], "9 wasn't there");
        for end in ["{tag} NO later", "CLOSE"] {
            assert!(retire(&mut drafts(there, end).await, "Drafts", &[1]).await.is_empty(), "{end}: not without its name");
        }

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
                 VALUES ('a', 'me@kestrel.example', 'gmail', 'imap.example', 'smtp.example');
             INSERT INTO messages (account_id, folder_name, uid, date, message_id) VALUES
                 ('a', 'Drafts', 1, '2026-07-09T10:00:00Z', 'm1@x.example'),
                 ('a', 'Drafts', 2, '2026-07-09T10:00:00Z', NULL),
                 ('a', 'Drafts', 3, '2026-07-09T10:00:00Z', '<old@x.example>');",
        )
        .unwrap();
        evict(&conn, "a", "Drafts", &retired).unwrap();
        let mut left = crate::db::messages::get_uids_for_folder(&conn, "a", "Drafts").unwrap();
        left.sort_unstable();
        assert_eq!(left, [2, 3]);
    }
}

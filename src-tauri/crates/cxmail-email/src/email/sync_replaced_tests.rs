//! `start_folder_sync` against a scripted server: which mailboxes count as
//! replaced (gotcha #75), and what happens to the mail stored here.

use super::*;
use crate::email::body_fetch::tests::wire;
use std::collections::BTreeMap;

/// What the server holds in the one folder these tests open.
#[derive(Clone, Default)]
struct Mailbox {
    uidvalidity: u32,
    uidnext: u32,
    mail: BTreeMap<u32, String>,
    /// Sent instead of an answer to every command that starts with this.
    instead: Option<(&'static str, &'static str)>,
}

impl Mailbox {
    fn new(uidvalidity: u32, uidnext: u32, mail: impl IntoIterator<Item = (u32, String)>) -> Self {
        Mailbox { uidvalidity, uidnext, mail: mail.into_iter().collect(), instead: None }
    }

    fn reply(&self, cmd: &str) -> Vec<String> {
        if let Some((_, line)) = self.instead.filter(|(to, _)| cmd.starts_with(to)) {
            return vec![line.into()];
        }
        if cmd.starts_with("SELECT") {
            return vec![
                format!("* {} EXISTS", self.mail.len()),
                format!("* OK [UIDVALIDITY {}] ok", self.uidvalidity),
                format!("* OK [UIDNEXT {}] ok", self.uidnext),
                "{tag} OK [READ-WRITE] done".into(),
            ];
        }
        let mut out = Vec::new();
        if let Some(rest) = cmd.strip_prefix("UID FETCH ") {
            let set = rest.split(' ').next().unwrap();
            for (n, (uid, id)) in self.mail.iter().filter(|(uid, _)| in_set(set, **uid)).enumerate() {
                let head = format!("Message-ID: {id}\r\n\r\n");
                let envelope = if rest.contains("ENVELOPE") { "ENVELOPE (NIL \"Plan\" NIL NIL NIL NIL NIL NIL NIL NIL) " } else { "" };
                out.push(format!(
                    "* {} FETCH (UID {uid} {envelope}BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{head})",
                    n + 1,
                    head.len()
                ));
            }
        } else if let Some(id) = cmd.strip_prefix("UID SEARCH HEADER Message-ID ") {
            let hits: String =
                self.mail.iter().filter(|(_, have)| **have == id.trim_matches('"')).map(|(uid, _)| format!(" {uid}")).collect();
            out.push(format!("* SEARCH{hits}"));
        } else if let Some(set) = cmd.strip_prefix("UID SEARCH UID ") {
            let hits: String = self.mail.keys().filter(|uid| in_set(set, **uid)).map(|uid| format!(" {uid}")).collect();
            out.push(format!("* SEARCH{hits}"));
        } else {
            return vec!["{tag} BAD unexpected".into()];
        }
        out.push("{tag} OK done".into());
        out
    }
}

fn in_set(set: &str, uid: u32) -> bool {
    set.split(',').any(|part| match part.split_once(':') {
        Some((a, b)) => (a.parse().unwrap()..=b.parse().unwrap()).contains(&uid),
        None => part.parse() == Ok(uid),
    })
}

/// `(uid, "<{who}-{uid}@example.org>")`.
fn mail(who: &str, uids: impl IntoIterator<Item = u32>) -> Vec<(u32, String)> {
    uids.into_iter().map(|uid| (uid, format!("<{who}-{uid}@example.org>"))).collect()
}

/// A Mac that has synced `stored` as `folder`, up to `last_uid`.
fn mac(folder: &str, uidvalidity: u32, last_uid: u32, stored: &[(u32, String)]) -> Mutex<Connection> {
    let conn = Connection::open_in_memory().unwrap();
    seed(&conn, folder, uidvalidity, last_uid, stored);
    Mutex::new(conn)
}

fn seed(conn: &Connection, folder: &str, uidvalidity: u32, last_uid: u32, stored: &[(u32, String)]) {
    db::schema::initialize(conn).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('a', 'me@kestrel.example', 'gmail', 'imap.example', 'smtp.example');
         INSERT INTO folders (account_id, name, folder_type) VALUES
             ('a', 'INBOX', 'inbox'), ('a', 'Projects', 'other'), ('a', '[Gmail]/Drafts', 'drafts');",
    )
    .unwrap();
    for (uid, id) in stored {
        db::messages::insert_batch(conn, "a", folder, &[plain_row(*uid, id)]).unwrap();
    }
    db::sync_state::upsert_success(conn, "a", folder, last_uid, uidvalidity).unwrap();
}

#[allow(clippy::type_complexity)]
fn plain_row(uid: u32, id: &str) -> (
    u32, Option<&str>, Option<&str>, Option<&str>, &str, Option<&str>, &str, Option<&str>, Option<&str>,
    Option<&str>, bool, bool, bool, i64, Option<&str>, Option<&str>, &str, &str,
) {
    (
        uid, Some("Plan"), Some("Dana"), Some("dana@heron.example"), "2026-07-09T10:00:00Z", None, "",
        Some(id), None, None, false, false, false, 0, None, None, "[]", "[]",
    )
}

async fn start(db: &Mutex<Connection>, folder: &str, server: &Mailbox) -> (Result<FolderStart, AppError>, Vec<String>) {
    start_as(db, folder, server, NewStart::Allowed).await
}

async fn start_as(
    db: &Mutex<Connection>,
    folder: &str,
    server: &Mailbox,
    new_start: NewStart,
) -> (Result<FolderStart, AppError>, Vec<String>) {
    let script = server.clone();
    let (mut session, log) = wire(move |cmd| script.reply(cmd)).await;
    let start = start_folder_sync(&mut session, db, "a", folder, new_start).await;
    let asked = log.lock().unwrap().iter().filter(|c| c.starts_with("UID ")).cloned().collect();
    (start, asked)
}

/// Stored messages in `folder`, and in old folders.
fn stored(db: &Mutex<Connection>, folder: &str) -> (usize, usize) {
    let conn = db.safe_lock();
    let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as usize;
    (
        count(&format!("SELECT count(*) FROM messages WHERE folder_name = '{folder}'")),
        count("SELECT count(*) FROM messages m JOIN folders f ON f.name = m.folder_name WHERE f.folder_type = 'old'"),
    )
}

#[tokio::test]
async fn new_mail_in_the_same_mailbox_is_just_new_mail() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let (start, asked) = start(&db, "INBOX", &Mailbox::new(1, 33, mail("old", 1..33))).await;
    let start = start.unwrap();
    assert_eq!(start.plan.batches, [(31, 32)]);
    assert!(!start.was_reset);
    assert_eq!(start.existing_uids.len(), 30);
    assert_eq!(stored(&db, "INBOX"), (30, 0));
    assert_eq!(asked.len(), 1, "one question, not one per message: {asked:?}");
}

/// The next number says nothing: the new mailbox may have come to the same one.
#[tokio::test]
async fn a_new_mailbox_as_far_along_as_the_old_one_is_noticed() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 31, mail("new", 1..31))).await;
    let start = start.unwrap();
    assert_eq!((start.plan.batches, start.kept.as_deref()), (vec![(1, 30)], Some("Old Inbox")));
    assert_eq!(stored(&db, "INBOX"), (0, 30));
}

/// What happened: same UIDVALIDITY, fewer messages, every number reused.
#[tokio::test]
async fn a_mailbox_made_again_is_noticed_and_loaded_from_the_start() {
    let db = mac("INBOX", 1, 145, &mail("old", 1..=1977));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 146, mail("new", 1..146))).await;
    let start = start.unwrap();
    assert!(start.was_reset, "145 emails arriving at once are not news");
    assert!(start.existing_uids.is_empty());
    assert_eq!(start.plan.batches, [(1, 145)]);
    assert_eq!(stored(&db, "INBOX"), (0, 1977));
}

/// The new mailbox has already outgrown the old one, so no number is impossible.
#[tokio::test]
async fn a_bigger_new_mailbox_is_noticed_by_its_emails_alone() {
    let db = mac("INBOX", 1, 50, &mail("old", 1..=50));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 80, mail("new", 1..80))).await;
    assert!(start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 50));
}

/// The sync writes down how far it got, so half an answer would skip the rest of
/// the mail for good, and "none of them" would delete what is stored.
#[tokio::test]
async fn half_an_answer_from_the_server_is_an_error() {
    let one = "* 1 FETCH (UID 1 FLAGS (\\Seen \\Flagged) RFC822.SIZE 2048 ENVELOPE (\"Thu, 09 Jul 2026 10:00:00 +0000\" \"Plan\" \
               ((\"Dana\" NIL \"dana\" \"heron.example\")) NIL NIL ((NIL NIL \"me\" \"kestrel.example\")) NIL NIL NIL \
               \"<one@heron.example>\") BODY[HEADER.FIELDS (MESSAGE-ID)] {35}\r\nMessage-ID: <one@heron.example>\r\n\r\n)";
    for (end, whole) in [("{tag} OK done", true), ("{tag} NO try later", false), ("CLOSE", false)] {
        let (mut session, _) = wire(move |cmd| match cmd.starts_with("UID SEARCH") {
            true => vec!["* SEARCH 1".into(), end.into()],
            false => vec![one.into(), end.into()],
        })
        .await;
        let headers = imap::fetch_headers(&mut session, 1, 2).await;
        assert_eq!(headers.is_ok(), whole, "{end}: {:?}", headers.err());
        let Ok(headers) = headers else {
            assert!(imap::uid_search_range(&mut session, &[1, 2]).await.is_err(), "{end}");
            continue;
        };
        let h = &headers[0];
        assert_eq!((headers.len(), h.uid, h.size, h.is_read, h.is_flagged), (1, 1, 2048, true, true));
        assert_eq!((h.subject.as_deref(), h.from_name.as_deref()), (Some("Plan"), Some("Dana")));
        assert_eq!((h.from_email.as_deref(), h.message_id.as_deref()), (Some("dana@heron.example"), Some("<one@heron.example>")));
        assert!(h.to_list.contains("me@kestrel.example") && h.date.as_deref().unwrap().starts_with("2026-07-09"));
        assert_eq!(imap::uid_search_range(&mut session, &[1, 2]).await.unwrap(), HashSet::from([1]));
    }
}

/// `* n FETCH` with an envelope, as `fetch_headers` gets it.
fn header_line(uid: u32) -> String {
    let head = format!("Message-ID: <old-{uid}@example.org>\r\n\r\n");
    format!(
        "* {uid} FETCH (UID {uid} FLAGS () ENVELOPE (NIL \"Plan\" NIL NIL NIL NIL NIL NIL NIL NIL) BODY[HEADER.FIELDS (MESSAGE-ID)] {{{}}}\r\n{head})",
        head.len()
    )
}

/// One message the server can't give must not keep the folder from ever getting
/// past it. A server that gives nothing, or hangs up, has not answered.
#[tokio::test]
async fn one_message_the_server_cant_give_doesnt_block_the_others() {
    // (does the server refuse this set, given how often it has refused?, what arrives)
    type Refuses = fn(&str, usize) -> Option<&'static str>;
    let cases: [(Refuses, Option<Vec<u32>>); 5] = [
        (|_, _| None, Some((1..=8).collect())),
        (|set, _| in_set(set, 5).then_some("{tag} NO can't read it"), Some(vec![1, 2, 3, 4, 6, 7, 8])),
        (|set, n| (in_set(set, 5) && n < 4).then_some("{tag} BAD busy"), Some((1..=8).collect())),
        (|_, _| Some("{tag} NO busy"), None),
        (|set, _| in_set(set, 5).then_some(if set.contains("1:8") { "{tag} NO no" } else { "CLOSE" }), None),
    ];
    for (n, (refuses, expected)) in cases.into_iter().enumerate() {
        let refused = std::sync::atomic::AtomicUsize::new(0);
        let (mut session, log) = wire(move |cmd| {
            let set = cmd.strip_prefix("UID FETCH ").unwrap().split(' ').next().unwrap();
            if let Some(line) = refuses(set, refused.load(std::sync::atomic::Ordering::SeqCst)) {
                refused.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return vec![line.into()];
            }
            let mut out: Vec<String> = (1..=8).filter(|uid| in_set(set, *uid)).map(header_line).collect();
            // News about a message nobody asked for, and it has no headers.
            out.push("* 9 FETCH (UID 9 FLAGS (\\Seen))".into());
            out.push("{tag} OK done".into());
            out
        })
        .await;
        let headers = imap::fetch_headers(&mut session, 1, 8).await.ok().map(|found| {
            let mut uids: Vec<u32> = found.iter().map(|h| h.uid).collect();
            uids.sort_unstable();
            uids
        });
        assert_eq!(headers, expected, "case {n}: {:?}", log.lock().unwrap());
    }
}

/// The one message in a batch that is still there is refused each time. If the
/// server does give the newest one in the folder, it is that message, and the
/// mail after it must not wait for it. Otherwise it's the server.
#[tokio::test]
async fn a_refused_message_with_nothing_around_it_doesnt_block_the_folder() {
    for (newest, passes) in [("mail", true), ("{tag} NO busy", false), ("{tag} OK none", false), ("CLOSE", false)] {
        let (mut session, _) = wire(move |cmd| {
            let set = cmd.strip_prefix("UID FETCH ").unwrap().split(' ').next().unwrap();
            match set {
                "*" if newest == "mail" => vec![header_line(501), "{tag} OK done".into()],
                "*" => vec![newest.into()],
                set if in_set(set, 251) => vec!["{tag} NO can't read it".into()],
                _ => vec!["{tag} OK done".into()],
            }
        })
        .await;
        let headers = imap::fetch_headers(&mut session, 251, 500).await;
        assert_eq!(headers.is_ok(), passes, "{newest}");
        assert!(headers.is_err() || headers.unwrap().is_empty(), "501 belongs to the next batch");
    }
}

/// What the server says about read, starred and unread is written over what is
/// stored, so half of it is an error too.
#[tokio::test]
async fn half_the_flags_are_an_error() {
    for (end, whole) in [("{tag} OK done", true), ("{tag} NO try later", false), ("CLOSE", false)] {
        let (mut session, _) = wire(move |cmd| match cmd {
            "UID SEARCH UNSEEN" => vec!["* SEARCH 2".into(), end.into()],
            "UID FETCH 1:2 (UID FLAGS)" => {
                vec!["* 1 FETCH (UID 1 FLAGS (\\Seen \\Flagged))".into(), "* 2 FETCH (UID 2 FLAGS ())".into(), end.into()]
            }
            _ => vec!["{tag} BAD unexpected".into()],
        })
        .await;
        if !whole {
            assert!(imap::search_unseen(&mut session).await.is_err(), "{end}");
            assert!(imap::fetch_flags(&mut session, &[1, 2]).await.is_err(), "{end}");
            continue;
        }
        assert_eq!(imap::search_unseen(&mut session).await.unwrap(), HashSet::from([2]));
        let flags = imap::fetch_flags(&mut session, &[1, 2]).await.unwrap();
        let flags: Vec<_> = flags.iter().map(|f| (f.uid, f.is_read, f.is_flagged)).collect();
        assert_eq!(flags, [(1, true, true), (2, false, false)]);
    }
}

/// Somebody who keeps a tidy inbox has only high numbers left, which the new
/// mailbox hasn't reached: there is nothing to compare number by number.
#[tokio::test]
async fn a_new_mailbox_that_shares_no_numbers_is_noticed_by_searching() {
    let db = mac("INBOX", 1, 50_010, &mail("old", [50_001, 50_010]));
    let (start, asked) = start(&db, "INBOX", &Mailbox::new(1, 4, mail("new", 1..4))).await;
    let start = start.unwrap();
    assert_eq!(start.plan.batches, [(1, 3)]);
    assert_eq!(stored(&db, "INBOX"), (0, 2));
    assert!(asked.iter().filter(|c| c.starts_with("UID SEARCH")).count() == 2, "{asked:?}");
}

/// The version before this check slipped some new mail in among the old.
#[tokio::test]
async fn new_mail_already_mixed_in_doesnt_hide_it() {
    let mut here = mail("old", (1..=145).chain(149..=300));
    here.extend(mail("new", 146..=148));
    let db = mac("INBOX", 1, 153, &here);
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 154, mail("new", 1..154))).await;
    assert!(start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 300));
}

/// The same, where no number is impossible and only the majority can tell.
#[tokio::test]
async fn a_few_that_agree_dont_outvote_the_rest() {
    let mut here = mail("old", 1..=45);
    here.extend(mail("new", 46..=48));
    let db = mac("INBOX", 1, 48, &here);
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 60, mail("new", 1..60))).await;
    assert!(start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 48));
}

#[tokio::test]
async fn mail_deleted_elsewhere_proves_nothing() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 33, mail("old", [31, 32]))).await;
    assert!(!start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (30, 0));
}

/// One email that differs is an oddity while others agree.
#[tokio::test]
async fn one_odd_email_is_not_proof() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let mut there = mail("old", 1..33);
    there[29].1 = "<rewritten@example.org>".into();
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 33, there)).await;
    assert!(!start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (30, 0));
}

/// When it is the only one to compare, the rest are looked for by name.
#[tokio::test]
async fn one_that_differs_and_none_that_agrees_is_looked_into() {
    let one = |id: &str| [(30, id.to_string())];
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let mut there = Mailbox::new(1, 60, one("<new@example.org>"));
    // Archived and brought back: the same email under a new number.
    there.mail.insert(45, "<old-30@example.org>".into());
    let (healthy, _) = start(&db, "INBOX", &there).await;
    assert!(!healthy.unwrap().was_reset, "one of ours is there");
    assert_eq!(stored(&db, "INBOX"), (30, 0));

    let (replaced, _) = start(&db, "INBOX", &Mailbox::new(1, 60, one("<new@example.org>"))).await;
    assert!(replaced.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 30));
}

/// A folder where the server has dropped nearly everything stored here still
/// finds the few that can be compared.
#[tokio::test]
async fn a_thin_overlap_is_found_by_asking_wider() {
    let db = mac("INBOX", 1, 400, &mail("old", 1..=400));
    let (start, asked) = start(&db, "INBOX", &Mailbox::new(1, 450, mail("new", [7, 8, 9]))).await;
    assert!(start.unwrap().was_reset, "{asked:?}");
    assert_eq!(stored(&db, "INBOX"), (0, 400));
}

/// What is left on the server may be exactly what a sample steps over.
#[tokio::test]
async fn a_few_in_between_are_not_stepped_over() {
    let db = mac("INBOX", 1, 1000, &mail("old", 1..=1000));
    let (start, asked) = start(&db, "INBOX", &Mailbox::new(1, 1002, mail("new", [501, 503, 1001]))).await;
    assert_eq!(start.unwrap().kept.as_deref(), Some("Old Inbox"), "{asked:?}");
    assert_eq!(stored(&db, "INBOX"), (0, 1000));

    // The question which numbers are left may be refused like any other.
    for refusal in ["{tag} NO not now", "{tag} BAD what?", "CLOSE"] {
        let db = mac("INBOX", 1, 1000, &mail("old", 1..=1000));
        let there = Mailbox::new(1, 1002, mail("new", [501, 503, 1001]));
        let (start, _) = start_as(&db, "INBOX", &Mailbox { instead: Some(("UID SEARCH", refusal)), ..there }, NewStart::Allowed).await;
        assert!(start.is_err(), "{refusal}");
        assert_eq!(stored(&db, "INBOX"), (1000, 0));
    }

    // The same clear-out in one's own mailbox.
    let db = mac("INBOX", 1, 1000, &mail("old", 1..=1000));
    let (healthy, _) = start_as(&db, "INBOX", &Mailbox::new(1, 1002, mail("old", [501, 503, 1001])), NewStart::Allowed).await;
    assert!(!healthy.unwrap().started_over);
}

/// A search can bring in mail of the new mailbox before its folder is synced.
/// It isn't stored, and if some is here already it doesn't vouch for the rest.
#[tokio::test]
async fn what_a_search_finds_doesnt_vouch_for_the_folder() {
    for found in [&[] as &[u32], &[2], &[1, 2, 3]] {
        let here = [mail("old", 10..=20), mail("new", found.iter().copied())].concat();
        let db = mac("INBOX", 1, 20, &here);
        let server = Mailbox::new(1, 4, mail("new", 1..4));
        let script = server.clone();
        let (mut session, _) = wire(move |cmd| script.reply(cmd)).await;
        let headers = headers_to_store(&mut session, &db, "a", "INBOX", &[2, 3], |_| unreachable!()).await.unwrap();
        assert_eq!(headers.len(), 0, "{found:?}");
        let (start, _) = start(&db, "INBOX", &server).await;
        assert_eq!(start.unwrap().plan.batches, [(1, 3)], "{found:?}");
        assert_eq!(stored(&db, "INBOX"), (0, here.len()));
    }
    // In the mailbox that is stored here a search does keep what it finds.
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let server = Mailbox::new(1, 33, mail("old", 1..33));
    let (mut session, _) = wire(move |cmd| server.reply(cmd)).await;
    let headers = headers_to_store(&mut session, &db, "a", "INBOX", &[31, 32], |_| unreachable!()).await.unwrap();
    assert_eq!(headers.iter().map(|h| h.uid).collect::<Vec<_>>(), [31, 32]);
}

/// "Force full sync" reads everything again, and only once the folder has been
/// looked at: the last number and the UIDVALIDITY are what gives it away.
#[tokio::test]
async fn reading_a_folder_again_still_notices_a_new_mailbox() {
    let db = mac("INBOX", 1, 110, &mail("old", 100..=110));
    let (replaced, _) = start(&db, "INBOX", &Mailbox::new(1, 4, mail("new", 1..4))).await;
    assert!(replaced.unwrap().started_over);
    assert_eq!(stored(&db, "INBOX"), (0, 11));

    let db = mac("INBOX", 1, 110, &mail("old", 100..=110));
    let server = Mailbox::new(1, 112, mail("old", 99..112));
    let mut again = start(&db, "INBOX", &server).await.0.unwrap();
    assert_eq!(again.plan.batches, [(111, 111)]);
    let before = again.plan.clone();
    read_again(&db.safe_lock(), "a", "INBOX", &mut again).unwrap();
    assert_eq!((again.plan.batches.clone(), again.existing_uids.len(), again.was_reset), (vec![(1, 111)], 11, false));
    assert!(apply_header_batch(&db.safe_lock(), "a", "INBOX", &[], 111, &before).is_err(), "one sync at a time");
    assert_eq!(stored(&db, "INBOX"), (11, 0));

    // Cut short, it goes on from there, and the folder is still looked at.
    apply_header_batch(&db.safe_lock(), "a", "INBOX", &[], 50, &again.plan).unwrap();
    assert_eq!(start(&db, "INBOX", &server).await.0.unwrap().plan.batches, [(51, 111)]);
    let (replaced, _) = start(&db, "INBOX", &Mailbox::new(1, 4, mail("new", 1..4))).await;
    assert_eq!(replaced.unwrap().kept.as_deref(), Some("Old Inbox"));
}

/// Mail read from a file gets made-up numbers, far past the server's.
#[tokio::test]
async fn imported_mail_is_not_a_reason() {
    let mut here = mail("old", 1..=30);
    here.extend(mail("imported", 900_000_000..900_000_005));
    let db = mac("INBOX", 1, 30, &here);
    for server in [Mailbox::new(1, 33, mail("old", 1..33)), Mailbox::new(1, 33, vec![])] {
        let (start, _) = start(&db, "INBOX", &server).await;
        assert!(!start.unwrap().was_reset);
        assert_eq!(stored(&db, "INBOX"), (35, 0));
    }
}

/// A server can be a moment behind on the next number.
#[tokio::test]
async fn a_number_too_high_is_not_enough_when_the_mail_is_there() {
    let db = mac("INBOX", 1, 31, &mail("old", 1..=31));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 31, mail("old", 1..31))).await;
    assert!(!start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (31, 0));
}

#[tokio::test]
async fn a_renumbered_mailbox_is_fetched_again_and_keeps_nothing_old() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let same_mail: Vec<_> = mail("old", 1..=30).into_iter().map(|(uid, id)| (uid + 100, id)).collect();
    let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 131, same_mail)).await;
    let start = start.unwrap();
    assert!(start.was_reset);
    assert!(start.existing_uids.is_empty());
    assert_eq!(start.plan.batches, [(1, 130)]);
    assert_eq!(start.kept, None);
    assert_eq!(stored(&db, "INBOX"), (0, 0));
}

/// Under the new UIDVALIDITY the old numbers are in use by other emails, which
/// says nothing about whose mailbox it is.
#[tokio::test]
async fn new_numbers_that_overlap_the_old_ones_prove_nothing() {
    let db = mac("INBOX", 1, 40, &mail("old", 11..=40));
    let closed_up: Vec<_> = mail("old", 11..=40).into_iter().map(|(uid, id)| (uid - 10, id)).collect();
    let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 31, closed_up)).await;
    let start = start.unwrap();
    assert!(start.was_reset);
    assert_eq!(start.kept, None);
    assert_eq!(stored(&db, "INBOX"), (0, 0));
}

/// Clearing out the newest mail doesn't make the rest a stranger's.
#[tokio::test]
async fn a_renumbered_mailbox_whose_newest_mail_is_gone_is_still_the_same() {
    let db = mac("INBOX", 1, 100, &mail("old", 1..=100));
    let left: Vec<_> = mail("old", 1..=85).into_iter().map(|(uid, id)| (uid + 100, id)).collect();
    let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 186, left)).await;
    assert!(start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 0));
}

/// Deleting takes more than one email that happens to be in both: an older
/// version may have slipped it in among the old ones.
#[tokio::test]
async fn a_few_found_by_name_dont_get_the_rest_deleted() {
    let mut here = mail("old", 1..=40);
    here.extend(mail("new", 41..=43));
    let db = mac("INBOX", 1, 43, &here);
    let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 60, mail("new", 1..60))).await;
    assert_eq!(start.unwrap().kept.as_deref(), Some("Old Inbox"));
    assert_eq!(stored(&db, "INBOX"), (0, 43));
}

#[tokio::test]
async fn a_new_mailbox_that_says_so_keeps_the_old_mail_too() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 6, mail("new", 1..6))).await;
    assert!(start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 30));
}

/// Each folder answers for itself, whichever is opened first.
#[tokio::test]
async fn any_folder_can_be_found_replaced() {
    for (folder, kept) in [("Projects", "Old Projects"), ("[Gmail]/Drafts", "Old Drafts")] {
        for uidvalidity in [1, 2] {
            let db = mac(folder, 1, 30, &mail("old", 1..=30));
            db::messages::insert_batch(&db.safe_lock(), "a", "INBOX", &[plain_row(5, "<five@example.org>")]).unwrap();
            let (start, _) = start(&db, folder, &Mailbox::new(uidvalidity, 6, mail("new", 1..6))).await;
            let start = start.unwrap();
            assert_eq!((start.plan.batches, start.kept.as_deref()), (vec![(1, 5)], Some(kept)));
            assert_eq!(stored(&db, folder), (0, 30));
            assert_eq!(stored(&db, "INBOX").0, 1, "and only for itself");
        }
    }
}

/// An INBOX made again means the account was. That alone deletes nothing in the
/// other folders and moves nothing: one that was opened first and already holds
/// the new mail is left as it is.
#[tokio::test]
async fn a_replaced_inbox_makes_the_other_folders_prove_themselves() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    {
        let conn = db.safe_lock();
        for (folder, who) in [("Projects", "new"), ("[Gmail]/Drafts", "old")] {
            for (uid, id) in mail(who, 1..=5) {
                db::messages::insert_batch(&conn, "a", folder, &[plain_row(uid, &id)]).unwrap();
            }
            db::sync_state::upsert_success(&conn, "a", folder, 5, 1).unwrap();
        }
    }
    // One of them is in the middle of a sync that took the old numbers for good.
    let under_way = plan_for(&prepare_folder_sync(&db.safe_lock(), "a", "Projects").unwrap(), 1, 8);
    let (inbox, _) = start(&db, "INBOX", &Mailbox::new(1, 6, mail("new", 1..6))).await;
    assert_eq!(inbox.unwrap().kept.as_deref(), Some("Old Inbox"));
    assert!(apply_header_batch(&db.safe_lock(), "a", "Projects", &[], 7, &under_way).is_err());

    let (loaded, _) = start(&db, "Projects", &Mailbox::new(1, 8, mail("new", 1..8))).await;
    let loaded = loaded.unwrap();
    assert_eq!((loaded.plan.batches, loaded.kept, loaded.was_reset), (vec![(6, 7)], None, false));
    assert_eq!(stored(&db, "Projects").0, 5);

    // Not one number in common with the new Drafts, which is past the old one.
    let (drafts, _) = start(&db, "[Gmail]/Drafts", &Mailbox::new(1, 41, mail("new", 38..41))).await;
    assert_eq!(drafts.unwrap().kept.as_deref(), Some("Old Drafts"));
    assert_eq!(stored(&db, "[Gmail]/Drafts"), (0, 35));
}

/// A draft saved here before its folder was ever synced.
#[tokio::test]
async fn rows_that_came_before_the_first_sync_stay_and_the_rest_is_fetched() {
    let db = mac("INBOX", 1, 0, &[]);
    db::messages::insert_batch(&db.safe_lock(), "a", "[Gmail]/Drafts", &[plain_row(9, "<mine-9@example.org>")]).unwrap();
    let (start, _) = start(&db, "[Gmail]/Drafts", &Mailbox::new(6, 10, mail("mine", 3..10))).await;
    let start = start.unwrap();
    assert_eq!((start.plan.batches, start.was_reset, start.kept), (vec![(1, 9)], true, None));
    assert_eq!(stored(&db, "[Gmail]/Drafts"), (1, 0));
}

/// One email under the number it had here doesn't vouch for the rest when the
/// UIDVALIDITY has to be found out: that is the state a replaced INBOX leaves
/// the account's other folders in.
#[tokio::test]
async fn one_that_agrees_is_not_enough_for_unknown_numbers() {
    for (agree, kept) in [(1, true), (15, false)] {
        let db = mac("Projects", 1, 20, &mail("old", 1..=20));
        db.safe_lock().execute("UPDATE sync_state SET uidvalidity = NULL", []).unwrap();
        let server = Mailbox::new(1, 40, mail("old", 1..=agree).into_iter().chain(mail("new", 21..40)));
        let (start, _) = start(&db, "Projects", &server).await;
        assert_eq!(start.unwrap().kept.is_some(), kept, "{agree}");
        assert_eq!(stored(&db, "Projects"), if kept { (0, 20) } else { (20, 0) });
    }
}

/// The first draft saved in the new mailbox, before its folder is synced, is as
/// many as the one old draft stored here. A tie proves nothing.
#[tokio::test]
async fn one_new_draft_doesnt_speak_for_one_old_one() {
    const DRAFTS: &str = "[Gmail]/Drafts";
    for there in [vec![2], vec![1, 2]] {
        let db = mac(DRAFTS, 1, 100, &[mail("old", [1]), mail("new", [2])].concat());
        let (start, _) = start(&db, DRAFTS, &Mailbox::new(1, 3, mail("new", there.clone()))).await;
        let start = start.unwrap();
        assert_eq!((start.plan.batches, start.kept.as_deref()), (vec![(1, 2)], Some("Old Drafts")), "{there:?}");
        assert_eq!(stored(&db, DRAFTS), (0, 2));
    }
}

/// A sent draft leaves an empty folder and a note of the number it had. The next
/// draft to get that number may have been written anywhere, and an edit of the
/// sent one by its id would replace it.
#[tokio::test]
async fn an_empty_folder_forgets_which_drafts_it_had() {
    const DRAFTS: &str = "[Gmail]/Drafts";
    let db = mac(DRAFTS, 1, 1, &[]);
    let link = |id: &str, folder: &str| db::drafts::link(&db.safe_lock(), id, "a", folder, 1, 1, None).unwrap();
    link("sent", DRAFTS);
    link("other", "Projects");
    let has = |id: &str| db::drafts::get(&db.safe_lock(), id).unwrap().is_some();
    assert!(!start(&db, DRAFTS, &Mailbox::new(1, 2, vec![])).await.0.unwrap().started_over);
    assert!(has("sent"), "it's still the same mailbox");
    assert!(start(&db, DRAFTS, &Mailbox::new(1, 1, vec![])).await.0.unwrap().started_over);
    assert_eq!((has("sent"), has("other")), (false, true));
}

/// Saved past the last number that was read, a draft looks like any new one. So
/// the folder is looked at before it is stored next to the old ones: afterwards
/// one email agrees and one differs, and old draft 2 would be cleared out.
#[tokio::test]
async fn a_draft_is_stored_only_into_the_mailbox_it_was_saved_to() {
    use crate::email::draft_local::may_store;
    const DRAFTS: &str = "[Gmail]/Drafts";
    let ask = |db: &'static Mutex<Connection>, server: &Mailbox| {
        let script = server.clone();
        async move {
            let (mut session, _) = wire(move |cmd| script.reply(cmd)).await;
            may_store(&mut session, db, "a", DRAFTS).await
        }
    };
    let old = || &*Box::leak(Box::new(mac(DRAFTS, 1, 2, &mail("old", 1..=2))));
    // The new mailbox: 1 is another draft, 2 was retired, 3 has just been saved.
    let db = old();
    let replaced = Mailbox::new(1, 4, mail("new", [1, 3]));
    assert!(!ask(db, &replaced).await);
    assert_eq!(stored(db, DRAFTS), (2, 0), "it only asks");
    let first = start(db, DRAFTS, &replaced).await.0.unwrap();
    assert_eq!((first.plan.batches, first.kept.as_deref()), (vec![(1, 3)], Some("Old Drafts")));
    assert_eq!(stored(db, DRAFTS), (0, 2));
    assert!(ask(db, &replaced).await, "and now it is the same");

    // The ordinary save, also once an older revision has left.
    assert!(ask(old(), &Mailbox::new(1, 4, mail("old", 1..=3))).await);
    assert!(ask(old(), &Mailbox::new(1, 4, mail("old", 2..=3))).await);
    // Nobody knows.
    let refuses = Mailbox { instead: Some(("UID FETCH", "{tag} NO not now")), ..Mailbox::new(1, 4, mail("old", 1..=3)) };
    assert!(!ask(old(), &refuses).await);
}

/// Nothing is stored, so there is nothing to compare. What is left of the old
/// mailbox is the number it was read up to, and it would skip the new mail.
#[tokio::test]
async fn an_empty_folder_doesnt_skip_the_mail_of_a_new_mailbox() {
    let db = mac("INBOX", 1, 3_595, &[]);
    let server = Mailbox::new(1, 11, mail("new", 1..11));
    let first = start(&db, "INBOX", &server).await.0.unwrap();
    assert_eq!((first.plan.batches, first.started_over, first.kept), (vec![(1, 10)], true, None));
    let again = start(&db, "INBOX", &server).await.0.unwrap();
    assert_eq!((again.plan.batches, again.started_over), (vec![(1, 10)], false), "once is enough");
    // One that was emptied, and one that never had any mail.
    for (last_uid, uidnext) in [(30, 31), (30, 33), (0, 1)] {
        let db = mac("INBOX", 1, last_uid, &[]);
        assert!(!start(&db, "INBOX", &Mailbox::new(1, uidnext, vec![])).await.0.unwrap().started_over, "{last_uid}");
    }
}

/// A folder that was only ever searched: no sync will come and sort it out.
/// What it held of a replaced mailbox can be the only copy, too.
#[tokio::test]
async fn a_searched_folder_starts_again_when_a_search_finds_it_replaced() {
    // (here, there, next number, is it the same?, what is left here: as it was, set aside)
    for (here, there, uidnext, same, left) in [
        (mail("old", 10..=12), mail("new", 1..4), 4, false, (0, 3)),       // the numbers are too high
        (mail("old", 2..=4), mail("new", 1..=9), 10, false, (0, 3)),       // they are other emails'
        (mail("old", [3]), mail("new", 1..=9), 10, false, (0, 1)),
        (mail("old", 10..=12), mail("old", 10..=20), 21, true, (3, 0)),
        (mail("old", 10..=12), mail("old", 13..=20), 21, true, (3, 0)),    // all three were moved
        (mail("old", 10..=12), renumbered("old", 10..=12, 9), 4, false, (0, 0)), // still there, under 1 to 3
    ] {
        let db = mac("INBOX", 1, 0, &[]);
        for (uid, id) in &here {
            db::messages::insert_batch(&db.safe_lock(), "a", "Projects", &[plain_row(*uid, id)]).unwrap();
        }
        let server = Mailbox::new(1, uidnext, there.clone());
        let (mut session, log) = wire(move |cmd| server.reply(cmd)).await;
        assert_eq!(is_same_mailbox(&mut session, &db, "a", "Projects").await.unwrap(), same, "{here:?} {there:?}");
        assert_eq!(stored(&db, "Projects"), (here.len(), 0), "it only asks");
        assert!(headers_to_store(&mut session, &db, "a", "Projects", &[], |_| unreachable!()).await.unwrap().is_empty());
        assert_eq!(stored(&db, "Projects"), (here.len(), 0), "nothing was found");
        let found = there[0].0;
        // A window that shows the old mail hears of it before the new is fetched.
        let mut told = Vec::new();
        let headers = headers_to_store(&mut session, &db, "a", "Projects", &[found], |kept| {
            told.push((kept, stored(&db, "Projects").0, log.lock().unwrap().iter().any(|c| c.contains("RFC822.SIZE"))));
        })
        .await
        .unwrap();
        let kept = (left.1 > 0).then(|| "Old Projects".to_string());
        assert_eq!(told, if same { vec![] } else { vec![(kept, 0, false)] });
        assert_eq!(headers.iter().map(|h| h.uid).collect::<Vec<_>>(), [found]);
        assert_eq!(stored(&db, "Projects"), left, "{here:?} {there:?}");
        assert!(db::sync_state::get(&db.safe_lock(), "a", "Projects").unwrap().is_none(), "it isn't synced now either");
    }
}

/// `who`'s mail with every number `less` than it was.
fn renumbered(who: &str, uids: impl IntoIterator<Item = u32>, less: u32) -> Vec<(u32, String)> {
    mail(who, uids).into_iter().map(|(uid, id)| (uid - less, id)).collect()
}

/// Imported mail has numbers the server never gave out. It isn't there and never
/// was, and the rest of the folder is still checked, however much there is of it.
#[test]
fn imported_mail_is_never_cleared_out() {
    for imported in [3, FULL_EXISTENCE_WINDOW + 1] {
        let imports = mail("imported", (31..).take(imported));
        let db = mac("Projects", 1, 30, &[mail("old", 1..=30), imports].concat());
        let conn = db.safe_lock();
        let synced = plan_for(&prepare_folder_sync(&conn, "a", "Projects").unwrap(), 1, 31);
        let look = prepare_reconciliation(&conn, "a", "Projects", SyncMode::Full, &synced).unwrap();
        let left = FetchedReconciliation { unseen_uids: None, flags: vec![], existing_on_server: (2..=30).collect() };
        assert_eq!(apply_reconciliation(&conn, "a", "Projects", &look, left).unwrap(), (0, 1), "{imported}");
        let here = db::messages::get_uids_for_folder(&conn, "a", "Projects").unwrap();
        assert_eq!((here.len(), here.contains(&1), here.contains(&33)), (29 + imported, false, true));
    }
}

/// Silence is no proof, and going on would mix the new mail with the old: the
/// sync fails and is tried again. Only where the numbers are void already can
/// the mail not stay as it is, and then it's kept rather than deleted.
#[tokio::test]
async fn a_server_that_wont_answer_never_costs_mail() {
    for refusal in ["{tag} NO not now", "{tag} BAD what?"] {
        // (asked, uidvalidity, uidnext, what the server has)
        for (asked, uidvalidity, uidnext, there) in [
            ("UID FETCH", 1, 33, mail("old", 1..33)),
            ("UID FETCH", 1, 6, mail("new", 1..6)),
            ("UID SEARCH", 1, 6, vec![]),
        ] {
            let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
            let server = Mailbox { instead: Some((asked, refusal)), ..Mailbox::new(uidvalidity, uidnext, there) };
            let (first, _) = start(&db, "INBOX", &server).await;
            assert!(first.is_err(), "{asked} {uidnext}: {refusal}");
            assert_eq!(stored(&db, "INBOX"), (30, 0));
            assert_eq!(db::sync_state::get(&db.safe_lock(), "a", "INBOX").unwrap().unwrap().last_uid, 30);
            // It is only put off.
            let (again, _) = start(&db, "INBOX", &Mailbox { instead: None, ..server }).await;
            assert_eq!(again.unwrap().kept.is_some(), uidnext == 6, "{asked} {uidnext}");
        }
        let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
        let server = Mailbox { instead: Some(("UID SEARCH", refusal)), ..Mailbox::new(2, 33, mail("old", 1..33)) };
        assert!(start(&db, "INBOX", &server).await.0.unwrap().started_over);
        assert_eq!(stored(&db, "INBOX"), (0, 30));
    }
}

/// An email without a Message-ID where one with a Message-ID is stored is
/// another email. Where neither has one there is nothing to tell them apart by.
#[tokio::test]
async fn an_email_without_a_name_is_not_one_that_has_one() {
    let nameless = || (1..=6).map(|uid| (uid, String::new()));
    for (here, there, replaced) in [
        (mail("old", 1..=6), nameless().collect::<Vec<_>>(), true),
        (nameless().collect(), mail("new", 1..=6), true),
        (nameless().collect(), nameless().collect(), false),
        // Those that say nothing don't outvote those that do.
        (
            nameless().take(4).chain(mail("old", 5..=6)).collect(),
            nameless().take(4).chain(mail("new", 5..=6)).collect(),
            true,
        ),
    ] {
        let db = mac("INBOX", 1, 6, &here);
        let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 7, there)).await;
        assert_eq!(start.unwrap().kept.is_some(), replaced, "{here:?}");
    }
}

/// Before a row is dropped because the server doesn't have the email.
#[tokio::test]
async fn whoever_drops_a_row_can_ask_if_it_is_the_same_mailbox() {
    // Under new numbers "not at this one" says nothing about the email either.
    for (there, uidvalidity, same) in
        [(mail("old", 1..=4), 1, true), (mail("new", 1..=4), 1, false), (mail("old", 1..=4), 2, false)]
    {
        let db = mac("INBOX", 1, 6, &mail("old", 1..=6));
        let server = Mailbox::new(uidvalidity, 7, there);
        let (mut session, _) = wire(move |cmd| server.reply(cmd)).await;
        assert_eq!(is_same_mailbox(&mut session, &db, "a", "INBOX").await.unwrap(), same);
        assert_eq!(stored(&db, "INBOX"), (6, 0), "it only asks");
        // Never synced: a few finds of a search. Asking doesn't make it synced.
        assert!(is_same_mailbox(&mut session, &db, "a", "Projects").await.unwrap());
        assert!(db::sync_state::get(&db.safe_lock(), "a", "Projects").unwrap().is_none());
    }
}

/// Mail without a Message-ID can't be asked for.
#[tokio::test]
async fn mail_that_cant_be_named_is_kept_too() {
    let nameless: Vec<_> = (1..=5).map(|uid| (uid, String::new())).collect();
    let db = mac("INBOX", 1, 5, &nameless);
    let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 6, mail("new", 1..6))).await;
    assert!(start.unwrap().was_reset);
    assert_eq!(stored(&db, "INBOX"), (0, 5));
}

/// One email the server knows says nothing for the rest, whether they have no
/// name to ask for or all have the same one.
#[tokio::test]
async fn one_name_found_doesnt_speak_for_the_folder() {
    let nameless: Vec<_> = (1..=20).map(|uid| (uid, if uid == 1 { "<old-1@example.org>".into() } else { String::new() })).collect();
    let copies: Vec<_> = (1..=20).map(|uid| (uid, "<old-1@example.org>".to_string())).collect();
    for here in [nameless, copies] {
        let db = mac("INBOX", 1, 20, &here);
        let (start, _) = start(&db, "INBOX", &Mailbox::new(2, 6, mail("old", 1..6))).await;
        assert_eq!(start.unwrap().kept.as_deref(), Some("Old Inbox"));
        assert_eq!(stored(&db, "INBOX"), (0, 20));
    }
}

/// A folder that was mostly cleared out, where the two of the sample that are
/// left are stored under a wrong name: the rest of it is asked before deciding.
#[tokio::test]
async fn two_odd_ones_in_a_cleared_out_folder_are_not_proof() {
    let mut here = mail("old", 1..=400);
    here[399].1 = "<odd-400@example.org>".into();
    here[379].1 = "<odd-380@example.org>".into();
    let db = mac("INBOX", 1, 400, &here);
    let left = mail("old", (1..=19).chain([380, 400]));
    let (start, _) = start(&db, "INBOX", &Mailbox::new(1, 401, left)).await;
    let start = start.unwrap();
    assert!(!start.was_reset);
    assert_eq!(stored(&db, "INBOX"), (400, 0));
}

/// The app moved the old mail and was quit before the new mail came in. Whoever
/// goes on must not announce all of it.
#[tokio::test]
async fn carrying_on_from_a_start_that_was_cut_short_is_not_news() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let state = db::sync_state::get(&db.safe_lock(), "a", "INBOX").unwrap().unwrap();
    db::old_mail::set_aside(&db.safe_lock(), "a", "INBOX", state.generation).unwrap().unwrap();
    let server = Mailbox::new(1, 6, mail("new", 1..6));
    let (helper, _) = start_as(&db, "INBOX", &server, NewStart::LeaveToTheApp).await;
    let helper = helper.unwrap();
    assert_eq!((helper.plan.batches, helper.was_reset), (vec![(1, 5)], true));
}

/// The same when a part of the new mail is in already, until all of it is.
#[tokio::test]
async fn a_load_that_was_cut_short_goes_on_without_news() {
    // A replaced mailbox, and one that was only renumbered.
    for (uidvalidity, who) in [(1, "new"), (2, "old")] {
        let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
        let server = Mailbox::new(uidvalidity, 601, mail(who, 1..=600));
        let begun = start(&db, "INBOX", &server).await.0.unwrap();
        assert!(begun.was_reset && begun.started_over);
        assert_eq!(begun.plan.batches.len(), 3);
        apply_header_batch(&db.safe_lock(), "a", "INBOX", &[], 250, &begun.plan).unwrap();

        let resumed = start(&db, "INBOX", &server).await.0.unwrap();
        assert_eq!((resumed.was_reset, resumed.started_over, resumed.kept), (true, false, None));
        assert_eq!(resumed.plan.batches[0].0, 251, "from where it stopped");
        finalize_header_sync(&db.safe_lock(), "a", "INBOX", 600, &resumed.plan).unwrap();
        assert!(!start(&db, "INBOX", &server).await.0.unwrap().was_reset, "from here on new mail is news");
    }
}

#[tokio::test]
async fn a_dropped_connection_is_never_read_as_an_answer() {
    for uidvalidity in [1, 2] {
        let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
        let server = Mailbox { instead: Some(("UID", "CLOSE")), ..Mailbox::new(uidvalidity, 6, vec![]) };
        let (start, _) = start(&db, "INBOX", &server).await;
        assert!(start.is_err());
        assert_eq!(stored(&db, "INBOX"), (30, 0));
    }
}

/// Two syncs can come to the same conclusion. The second must not move the new
/// mailbox's mail aside as well.
#[tokio::test]
async fn whoever_comes_second_carries_on_from_the_first() {
    let file = TwoProcesses::new("second");
    let db = Mutex::new(file.open());
    seed(&db.safe_lock(), "INBOX", 1, 5, &mail("old", 1..=30));
    let server = Mailbox::new(1, 6, mail("new", 1..6));
    let script = server.clone();
    let other = Mutex::new(file.open());
    let done = std::sync::Once::new();
    let (mut session, _) = wire(move |cmd| {
        if cmd.starts_with("UID FETCH") {
            // The other sync finishes the job while this one is asking.
            done.call_once(|| {
                let conn = other.safe_lock();
                let state = db::sync_state::get(&conn, "a", "INBOX").unwrap().unwrap();
                assert!(db::old_mail::set_aside(&conn, "a", "INBOX", state.generation).unwrap().is_some());
                let plan = plan_for(&prepare_folder_sync(&conn, "a", "INBOX").unwrap(), 1, 6);
                apply_header_batch(&conn, "a", "INBOX", &[], 1, &plan).unwrap();
                db::messages::insert_batch(&conn, "a", "INBOX", &[plain_row(1, "<new-1@example.org>")]).unwrap();
            });
        }
        script.reply(cmd)
    })
    .await;
    let start = start_folder_sync(&mut session, &db, "a", "INBOX", NewStart::Allowed).await.unwrap();
    assert_eq!((start.was_reset, start.kept), (true, None), "told once, by the one that did it");
    assert_eq!(start.plan.batches, [(2, 5)]);
    assert_eq!(stored(&db, "INBOX"), (1, 30));
}

/// A sync that was planned before the folder started again must not record how
/// far IT got: the part the other sync has yet to fetch would be skipped.
#[test]
fn a_sync_planned_before_the_new_start_cant_skip_mail() {
    let file = TwoProcesses::new("stale");
    let (app, helper) = (file.open(), file.open());
    seed(&app, "INBOX", 1, 30, &mail("old", 1..=30));
    let stale = plan_for(&prepare_folder_sync(&helper, "a", "INBOX").unwrap(), 1, 600);
    let look = prepare_reconciliation(&helper, "a", "INBOX", SyncMode::Full, &stale).unwrap();
    db::old_mail::set_aside(&app, "a", "INBOX", stale.generation).unwrap().unwrap();
    let fresh = plan_for(&prepare_folder_sync(&app, "a", "INBOX").unwrap(), 1, 600);
    apply_header_batch(&app, "a", "INBOX", &[], 250, &fresh).unwrap();
    db::messages::insert_batch(&app, "a", "INBOX", &[plain_row(7, "<new-7@example.org>")]).unwrap();

    assert!(apply_header_batch(&helper, "a", "INBOX", &[], 599, &stale).is_err());
    assert!(finalize_header_sync(&helper, "a", "INBOX", 599, &stale).is_err());
    // Nor what it goes on to see, whether it looked at the rows before or after.
    let late = prepare_reconciliation(&helper, "a", "INBOX", SyncMode::Full, &stale).unwrap();
    for look in [look, late] {
        let gone = FetchedReconciliation { unseen_uids: None, flags: vec![], existing_on_server: HashSet::new() };
        assert_eq!(apply_reconciliation(&helper, "a", "INBOX", &look, gone).unwrap(), (0, 0));
    }
    let state = db::sync_state::get(&app, "a", "INBOX").unwrap().unwrap();
    assert_eq!(state.last_uid, 250);
    assert_eq!(db::messages::get_uids_for_folder(&app, "a", "INBOX").unwrap(), [7]);
}

/// "Reload" in Settings makes the row anew as well.
#[test]
fn starting_over_is_a_new_start_too() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let conn = db.safe_lock();
    let stale = plan_for(&prepare_folder_sync(&conn, "a", "INBOX").unwrap(), 1, 40);
    db::sync_state::start_over(&conn, "a", "INBOX", stale.generation).unwrap();
    assert!(apply_header_batch(&conn, "a", "INBOX", &[], 39, &stale).is_err());
    // And a second go with the old plan deletes nothing.
    db::messages::insert_batch(&conn, "a", "INBOX", &[plain_row(1, "<new-1@example.org>")]).unwrap();
    db::sync_state::start_over(&conn, "a", "INBOX", stale.generation).unwrap();
    assert_eq!(db::messages::get_uids_for_folder(&conn, "a", "INBOX").unwrap(), [1]);
}

/// The helper has no window to tell, so it changes nothing.
#[tokio::test]
async fn the_helper_leaves_it_to_the_app() {
    for uidvalidity in [1, 2] {
        let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
        let server = Mailbox::new(uidvalidity, 6, mail("new", 1..6));
        let (helper, _) = start_as(&db, "INBOX", &server, NewStart::LeaveToTheApp).await;
        assert!(helper.unwrap_err().to_string().contains("when it's open"));
        assert_eq!(stored(&db, "INBOX"), (30, 0));
        let (app, _) = start(&db, "INBOX", &server).await;
        assert_eq!(app.unwrap().kept.as_deref(), Some("Old Inbox"));
    }
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let (start, _) = start_as(&db, "INBOX", &Mailbox::new(1, 32, mail("old", 1..32)), NewStart::LeaveToTheApp).await;
    assert_eq!(start.unwrap().plan.batches, [(31, 31)]);
}

/// One database file open twice, as by the app and its helper.
struct TwoProcesses(std::path::PathBuf);

impl TwoProcesses {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("cxmail-replaced-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        TwoProcesses(path)
    }

    fn open(&self) -> Connection {
        Connection::open(&self.0).unwrap()
    }
}

impl Drop for TwoProcesses {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[tokio::test]
async fn an_old_folder_is_never_opened_on_the_server() {
    let db = mac("INBOX", 1, 30, &mail("old", 1..=30));
    let (start, asked) = start(&db, "CXMail old mail 1", &Mailbox::new(1, 6, mail("new", 1..6))).await;
    assert!(start.unwrap_err().to_string().contains("only on this Mac"));
    assert!(asked.is_empty());
}

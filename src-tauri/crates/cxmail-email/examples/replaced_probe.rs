//! Try the replaced-mailbox check (gotcha #75) on real mail, changing nothing
//! real: it reads the server and writes only to a copy of the database.
//!
//! ```bash
//! # Every folder of every account, compared email by email. Nothing should differ.
//! replaced_probe healthy ~/Library/Application\ Support/com.cxmail.app/cxmail.db
//! # One account on a private COPY: set the old mail aside, load the new.
//! replaced_probe replace /path/to/copy.db someone@example.org
//! ```
//!
//! Prints counts only. Build it under `secret run` for the Google client and
//! sign it as `com.cxmail.app`, or every account is a Keychain prompt (#31).

use cxmail_email::db::{self, accounts::Account};
use cxmail_email::email::sync::{self, NewStart};
use cxmail_email::email::{imap, message_id::normalize_message_id, parser};
use cxmail_email::LockExt;
use rusqlite::Connection;
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Fallible<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Fallible<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["healthy", live] => healthy(live).await,
        ["replace", copy, email] => {
            refuse_live(copy)?;
            replace(copy, email).await
        }
        _ => Err("usage: replaced_probe healthy <live.db> | replace <COPY.db> <email>".into()),
    }
}

/// `replace` writes. Whatever path or link it was given, the file must not be
/// the one CXMail uses.
fn refuse_live(copy: &str) -> Fallible<()> {
    use std::os::unix::fs::MetadataExt;
    let id = |path: &std::path::Path| std::fs::metadata(path).map(|m| (m.dev(), m.ino()));
    let real = std::fs::canonicalize(copy)?;
    let live = std::path::Path::new(&std::env::var("HOME")?).join("Library/Application Support/com.cxmail.app/cxmail.db");
    let same_file = live.exists() && id(&live)? == id(&real)?;
    if same_file || real.components().any(|part| part.as_os_str().eq_ignore_ascii_case("com.cxmail.app")) {
        return Err("that is the live mailbox; make a private copy with `sqlite3 <live.db> \".backup <copy.db>\"`".into());
    }
    Ok(())
}

/// A fresh database holding only what the check reads.
fn sketch(live: &str) -> Fallible<Connection> {
    let conn = Connection::open_in_memory()?;
    db::schema::initialize(&conn)?;
    conn.execute("ATTACH ?1 AS live", [format!("file:{}?mode=ro", live.replace(' ', "%20"))])?;
    let triggers: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'messages'")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for trigger in triggers {
        conn.execute_batch(&format!("DROP TRIGGER \"{trigger}\""))?;
    }
    for table in ["accounts", "folders", "sync_state", "messages"] {
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let columns = columns.join(", ");
        conn.execute_batch(&format!("INSERT INTO main.{table} ({columns}) SELECT {columns} FROM live.{table};"))?;
    }
    conn.execute_batch("DETACH live")?;
    Ok(conn)
}

async fn healthy(live: &str) -> Fallible<()> {
    let base = sketch(live)?;
    let accounts = db::accounts::list(&base)?;
    let base = std::sync::Arc::new(Mutex::new(base));
    let mut work = tokio::task::JoinSet::new();
    for (n, account) in accounts.into_iter().enumerate() {
        let base = base.clone();
        work.spawn(async move {
            // What was found before the time ran out still counts.
            let found = Mutex::new(Vec::new());
            let end = match tokio::time::timeout(Duration::from_secs(55), one(&base, &account, &found)).await {
                Ok(Ok(())) => String::new(),
                Ok(Err(e)) => format!(" stopped: {}", e.to_string().replace(&account.email, "<address>")),
                Err(_) => " stopped: out of time".into(),
            };
            let found = found.into_inner().unwrap();
            let sum = |f: fn(&Seen) -> usize| found.iter().map(f).sum::<usize>();
            let odd: Vec<&Seen> = found.iter().filter(|s| s.reset || s.other > 0).collect();
            format!(
                "{n:>2} {:<8} folders={:<3} same={:<5} other={} gone={:<4} slowest={}ms{end}{}",
                account.provider,
                found.len(),
                sum(|s| s.same),
                sum(|s| s.other),
                sum(|s| s.gone),
                found.iter().map(|s| s.ms).max().unwrap_or(0),
                if odd.is_empty() { String::new() } else { format!("\n   LOOK: {odd:?}") }
            )
        });
    }
    let mut lines = Vec::new();
    while let Some(line) = work.join_next().await {
        lines.push(line?);
    }
    lines.sort();
    println!("{}\n{}", lines.join("\n"), spellings(live)?);
    Ok(())
}

/// One folder: did the check call it replaced, and how do its emails compare?
#[derive(Debug)]
struct Seen {
    kind: String,
    reset: bool,
    kept: bool,
    same: usize,
    other: usize,
    gone: usize,
    ms: u128,
}

async fn one(db: &Mutex<Connection>, account: &Account, found: &Mutex<Vec<Seen>>) -> Fallible<()> {
    let folders: Vec<(String, String)> = db
        .safe_lock()
        .prepare(
            "SELECT m.folder_name, coalesce(max(f.folder_type), 'other') FROM messages m
              JOIN sync_state s ON s.account_id = m.account_id AND s.folder_name = m.folder_name
              JOIN folders f ON f.account_id = m.account_id AND f.name = m.folder_name AND f.folder_type <> 'old'
              WHERE m.account_id = ?1 GROUP BY 1 ORDER BY m.folder_name <> 'INBOX', count(*) DESC",
        )?
        .query_map([&account.id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut session = imap::connect_for_account(account).await?;
    for (folder, kind) in folders {
        // Compared separately, as many as one question takes, before the check
        // can change anything in this copy.
        let mut uids = db::messages::get_uids_for_folder(&db.safe_lock(), &account.id, &folder)?;
        uids.sort_unstable();
        let step = uids.len().div_ceil(1000).max(1);
        let uids: Vec<u32> = uids.into_iter().rev().step_by(step).collect();
        let stored = db::old_mail::message_ids(&db.safe_lock(), &account.id, &folder, &uids)?;
        let started = Instant::now();
        let start = match sync::start_folder_sync(&mut session, db, &account.id, &folder, NewStart::Allowed).await {
            Ok(start) => start,
            // A label that was deleted on the server since.
            Err(e) if e.to_string().contains("SELECT") => continue,
            Err(e) => return Err(e.into()),
        };
        let ms = started.elapsed().as_millis();
        let asked: Vec<u32> = stored.iter().map(|(uid, _)| *uid).collect();
        let there = imap::fetch_message_ids_checked(&mut session, &asked).await?;
        let mut seen = Seen { kind, reset: start.was_reset, kept: start.kept.is_some(), same: 0, other: 0, gone: 0, ms };
        for (uid, id) in &stored {
            match (id.as_deref().and_then(normalize_message_id), there.get(uid)) {
                (_, None) => seen.gone += 1,
                (here, Some(there)) if here == *there => seen.same += 1,
                _ => seen.other += 1,
            }
        }
        found.lock().unwrap().push(seen);
    }
    let _ = imap::disconnect(session, &account.email).await;
    Ok(())
}

/// The Message-ID a downloaded message is parsed to have must be the one stored
/// from its header, or its text would be refused as another email's.
fn spellings(live: &str) -> Fallible<String> {
    let conn = Connection::open_with_flags(live, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = conn.prepare(
        "SELECT m.message_id, h.raw_headers FROM message_headers h
          JOIN messages m ON m.account_id = h.account_id AND m.folder_name = h.folder_name AND m.uid = h.uid
         WHERE h.raw_headers IS NOT NULL AND m.message_id IS NOT NULL ORDER BY m.id DESC LIMIT 20000",
    )?;
    let mut rows = stmt.query([])?;
    let (mut same, mut other, mut neither) = (0, 0, 0);
    while let Some(row) = rows.next()? {
        let raw = format!("{}\r\n\r\n", row.get::<_, String>(1)?.trim_end());
        let parsed = parser::parse_message(raw.as_bytes()).message_id;
        match (normalize_message_id(&row.get::<_, String>(0)?), parsed.as_deref().and_then(normalize_message_id)) {
            (Some(a), Some(b)) if a == b => same += 1,
            (Some(_), Some(_)) => other += 1,
            _ => neither += 1,
        }
    }
    Ok(format!("Message-ID read twice: same={same} other={other} unreadable={neither}"))
}

async fn replace(copy: &str, email: &str) -> Fallible<()> {
    let conn = Connection::open(copy)?;
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    db::schema::initialize(&conn)?;
    let account = db::accounts::list(&conn)?.into_iter().find(|a| a.email == email).ok_or("no such account")?;
    let before = census(&conn, &account.id)?;
    let others = elsewhere(&conn, &account.id)?;
    let db = Mutex::new(conn);
    let mut session = imap::connect_for_account(&account).await?;
    // Sent first: what it loads must survive the INBOX being found replaced.
    let folder_of = |kind| db::folders::folder_for_account(&db.safe_lock(), &account.id, &account.provider, kind);
    let (sent, drafts) = (folder_of("sent"), folder_of("drafts"));
    for folder in [sent.as_str(), "INBOX", drafts.as_str(), sent.as_str(), "INBOX"] {
        let started = Instant::now();
        let start = sync::start_folder_sync(&mut session, &db, &account.id, folder, NewStart::Allowed).await?;
        println!(
            "{folder}: reset={} kept={:?} batches={:?} start={}ms",
            start.was_reset, start.kept, start.plan.batches, started.elapsed().as_millis()
        );
        let mut last = start.plan.initial_last_uid;
        for &(from, to) in &start.plan.batches {
            let headers = imap::fetch_headers(&mut session, from, to).await?;
            sync::apply_header_batch(&db.safe_lock(), &account.id, folder, &headers, to, &start.plan)?;
            last = to;
        }
        sync::finalize_header_sync(&db.safe_lock(), &account.id, folder, last, &start.plan)?;
    }
    let _ = imap::disconnect(session, &account.email).await;

    let conn = db.safe_lock();
    println!("before:\n{before}after:\n{}", census(&conn, &account.id)?);
    println!("other accounts unchanged: {}", others == elsewhere(&conn, &account.id)?);
    println!("broken links: {}", conn.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0))?);
    println!("integrity: {}", conn.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))?);
    println!(
        "search index: {:?}",
        conn.execute_batch("INSERT INTO messages_fts(messages_fts, rank) VALUES ('integrity-check', 1)")
    );
    Ok(())
}

fn census(conn: &Connection, account: &str) -> Fallible<String> {
    let mut stmt = conn.prepare(
        "SELECT m.folder_name, coalesce(f.display_name, ''), count(*), count(b.uid)
           FROM messages m
           LEFT JOIN folders f ON f.account_id = m.account_id AND f.name = m.folder_name
           LEFT JOIN message_bodies b ON b.account_id = m.account_id AND b.folder_name = m.folder_name AND b.uid = m.uid
          WHERE m.account_id = ?1 GROUP BY 1 ORDER BY 1",
    )?;
    let rows = stmt.query_map([account], |r| {
        Ok(format!(
            "  {} [{}] {} emails, {} with text\n",
            r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?
        ))
    })?;
    Ok(rows.collect::<Result<String, _>>()?)
}

fn elsewhere(conn: &Connection, account: &str) -> Fallible<String> {
    let mut stmt = conn.prepare(
        "SELECT account_id, folder_name, count(*), sum(uid), sum(is_read), sum(is_flagged) FROM messages
          WHERE account_id <> ?1 GROUP BY 1, 2 ORDER BY 1, 2",
    )?;
    let rows = stmt.query_map([account], |r| {
        Ok(format!("{:?}{:?}{:?}{:?}{:?}{:?}", r.get_ref(0)?, r.get_ref(1)?, r.get_ref(2)?, r.get_ref(3)?, r.get_ref(4)?, r.get_ref(5)?))
    })?;
    Ok(rows.collect::<Result<String, _>>()?)
}

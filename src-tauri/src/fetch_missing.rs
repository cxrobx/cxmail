//! Sync now, then look again: for a link or a `cx-` code that names mail this
//! Mac does not have yet.
//!
//! The background sync runs every 5 minutes, so a draft saved on one Mac was
//! unknown to the other for up to that long, and its link failed. A miss now
//! asks here. The folders that could hold the message are synced, several
//! accounts at a time, and the search stops at the first account that turns it
//! up. A draft id and a short code cannot be searched for on a mail server, so
//! "sync, then re-check" is the rule for every kind of target.
//!
//! One thing a sync can't find: mail that was archived, moved or deleted. Only
//! the inbox, Sent and Drafts are kept in sync. When the Message-ID is known,
//! from the link itself or from `departed_emails` for a code whose email was
//! here before, the account's other folders are searched for it.
//!
//! Three callers, one function: the web view (`fetch_missing_mail`), the MCP
//! and the phone's server (both over the socket bridge, `bridge::FETCH_MISSING`).
//! They ask the app rather than syncing themselves because the app is where
//! new-mail alerts come from, and whoever inserts a row first is the only one
//! who sees it as new.
//!
//! Not piling up:
//! - [`gate`] gives every folder one lock that all of the app's syncs share
//!   (background, IDLE and this), so a folder is synced once at a time.
//! - A sync that *began* after a request was made answers that request. Ten
//!   clicks on one link cost one sync, not ten. A sync already running when
//!   the request arrived does not count: it may have read the folder before
//!   the message landed.
//! - One login per account at a time here, and [`PARALLEL`] accounts overall.
//! - A link names the account it came from, so that one is asked first and the
//!   others only if it doesn't have it.
//! - An agent repeating a request that just failed is answered from memory.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use cxmail_core::bridge::{FetchOutcome, FetchRequest};
use tauri::{AppHandle, Emitter, Manager};
use tokio::time::Instant;

use crate::commands::messages::{locate_message, store_prefetched_bodies, sync_one_folder_limited};
use crate::email::imap;
use crate::error::AppError;
use crate::{db, AppState, LockExt};

/// How long a caller waits. Syncs still running at the limit finish on their
/// own, so their sessions log out cleanly and the mail still arrives.
pub const LIMIT: Duration = Duration::from_secs(25);
/// Accounts synced at once, across every caller.
const PARALLEL: usize = 5;
/// One account's whole job, so a dead socket cannot hold its turn forever.
const ACCOUNT_LIMIT: Duration = Duration::from_secs(60);
/// How long another sync may hold a folder before we go ahead regardless. The
/// gate avoids duplicate work; it must never be able to stop mail arriving. No
/// shorter than any routine sync's own time limit (45 s in the background, 60 s
/// here), so only a hung one, or the first sync of a huge folder, is passed. A
/// fetch never passes it: [`ACCOUNT_LIMIT`] ends first.
const GATE_WAIT: Duration = ACCOUNT_LIMIT;
/// The account a link names gets this long before the others are asked too.
const HEAD_START: Duration = Duration::from_secs(6);
/// An agent's repeat of a request that came back empty this recently is not
/// synced again.
const AGENT_REPEAT: Duration = Duration::from_secs(30);

// ── One sync per folder ─────────────────────────────────────────────────────

#[derive(Default)]
pub struct Gate {
    running: tokio::sync::Mutex<()>,
    /// When the last sync that completed cleanly STARTED.
    last_good_start: Mutex<Option<Instant>>,
    /// The next sync is to read the whole folder again.
    everything: AtomicBool,
}

pub struct GateGuard<'a> {
    gate: &'a Gate,
    started: Instant,
    _held: Option<tokio::sync::MutexGuard<'a, ()>>,
}

impl Gate {
    /// Take the folder for a sync, waiting for one already running, at most
    /// [`GATE_WAIT`].
    pub async fn enter(&self) -> GateGuard<'_> {
        let held = tokio::time::timeout(GATE_WAIT, self.running.lock()).await.ok();
        GateGuard { gate: self, started: Instant::now(), _held: held }
    }

    /// Have the next sync read the whole folder, not only what is new. Kept
    /// here rather than in the database, where winding the folder back would
    /// take away what the sync first tells a replaced mailbox by (gotcha #75).
    pub fn ask_for_everything(&self) {
        self.everything.store(true, Ordering::Relaxed);
    }

    /// Was that asked? Only the first to ask gets a yes.
    pub fn everything_asked(&self) -> bool {
        self.everything.swap(false, Ordering::Relaxed)
    }

    async fn wait_until_free(&self) {
        let _ = tokio::time::timeout(GATE_WAIT, self.running.lock()).await;
    }

    /// Has a sync that began at or after `t` read this folder to its end?
    pub fn synced_since(&self, t: Instant) -> bool {
        self.last_good_start.safe_lock().is_some_and(|s| s >= t)
    }
}

impl GateGuard<'_> {
    /// The sync read the folder to its end.
    pub fn completed(self) {
        let mut last = self.gate.last_good_start.safe_lock();
        if last.is_none_or(|t| t < self.started) {
            *last = Some(self.started);
        }
    }
}

type Keyed<T> = LazyLock<Mutex<HashMap<String, Arc<T>>>>;
static GATES: Keyed<Gate> = LazyLock::new(Default::default);
static ACCOUNT_TURNS: Keyed<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(PARALLEL);
static AGENT_MISSES: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

fn keyed<T: Default>(map: &Keyed<T>, key: String) -> Arc<T> {
    map.safe_lock().entry(key).or_default().clone()
}

/// The lock every sync of this folder in this process goes through.
pub fn gate(account_id: &str, folder: &str) -> Arc<Gate> {
    keyed(&GATES, format!("{account_id}\0{folder}"))
}

// ── What to look for ────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Draft(String),
    Message(String),
    Code(String),
}

impl Target {
    /// Requests come from a URL, a socket or an agent, so: one target, sane sizes.
    pub(crate) fn from_request(r: &FetchRequest) -> Result<Self, AppError> {
        let clean = |v: &Option<String>, max: usize| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= max)
                .map(str::to_string)
        };
        let code = r.code.as_deref().and_then(cxmail_core::mail::short_id::parse);
        match (clean(&r.draft_id, 128), clean(&r.message_id, 998), code) {
            (Some(id), None, None) => Ok(Self::Draft(id)),
            (None, Some(id), None) => Ok(Self::Message(id)),
            (None, None, Some(code)) => Ok(Self::Code(code)),
            _ => Err(AppError::General(
                "name one draft id, Message-ID or cx- code to fetch".to_string(),
            )),
        }
    }

    /// Would the caller find it now? In `account_id` alone when given. Each arm
    /// is the lookup the callers themselves use, so "here" means "opens".
    fn is_here(&self, conn: &rusqlite::Connection, account_id: Option<&str>) -> Result<bool, AppError> {
        Ok(match self {
            Self::Draft(id) => db::drafts::open_target(conn, id)?.is_some(),
            Self::Message(id) => {
                db::message_links::resolve_message(conn, id, Default::default())?.is_some()
            }
            // A clash is "here" too: the caller has to be told about it.
            Self::Code(code) => !matches!(
                db::short_ids::resolve(conn, code, account_id)?,
                db::short_ids::Resolution::Missing
            ),
        })
    }
}

/// One account's work, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Job {
    pub account_id: String,
    pub email: String,
    /// Folders to sync.
    pub folders: Vec<String>,
    /// Message-IDs to search for in `search_in` if the syncs didn't do it.
    pub ids: Vec<String>,
    pub search_in: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub jobs: Vec<Job>,
    /// The first job is the account a link names; the rest wait for it.
    pub lead: bool,
    /// Keep going after a find (`FetchRequest::every_account`).
    pub every: bool,
}

/// The switched-on account an address or id means.
fn account_named(accounts: &[db::accounts::Account], named: Option<&str>) -> Option<usize> {
    let named = named.map(str::trim).filter(|n| !n.is_empty())?;
    accounts.iter().position(|a| a.id == named || a.email.eq_ignore_ascii_case(named))
}

/// Folders worth searching by Message-ID, likeliest first: the archive, then
/// ordinary folders, Trash, Spam. Not the ones just synced, and not Drafts.
/// Gmail's labels are views of All Mail, so there they are skipped.
fn search_folders(
    conn: &rusqlite::Connection,
    a: &db::accounts::Account,
    synced: &[String],
) -> Result<Vec<String>, AppError> {
    let gmail = a.provider == "gmail" || a.imap_host.eq_ignore_ascii_case("imap.gmail.com");
    let mut folders: Vec<(u8, String)> = db::folders::list_by_account(conn, &a.id)?
        .into_iter()
        .filter_map(|f| {
            let rank = match f.folder_type.as_deref() {
                Some("archive") => 0,
                Some("trash") => 2,
                Some("spam") => 3,
                Some("inbox" | "sent" | "drafts" | db::old_mail::FOLDER_TYPE) => return None,
                _ if gmail => return None,
                _ => 1,
            };
            Some((rank, f.name))
        })
        .collect();
    if folders.is_empty() {
        for (rank, kind) in [(0, "archive"), (2, "trash")] {
            folders.push((rank, db::folders::folder_for_account(conn, &a.id, &a.provider, kind)));
        }
    }
    folders.sort();
    folders.dedup();
    Ok(folders.into_iter().map(|(_, f)| f).filter(|f| !synced.contains(f)).collect())
}

/// Which accounts and folders, best guess first.
///
/// A draft id names no account, so every account's Drafts folder is a
/// candidate, the one with the most recent draft activity first. A message or
/// code is looked for in every account's inbox and Sent, where new mail lands,
/// starting with any that had the email before. The account a link names goes
/// first, its hinted folder too; the others follow, since the same email may
/// have reached one of them. When `only_named` (an agent named the account
/// itself), no other account is touched.
/// Accounts whose logins are being refused go last.
pub(crate) fn plan(
    conn: &rusqlite::Connection,
    target: &Target,
    account_hint: Option<&str>,
    folder_hint: Option<&str>,
    only_named: bool,
    cooling: impl Fn(&str) -> bool,
) -> Result<Plan, AppError> {
    let mut accounts: Vec<_> =
        db::accounts::list(conn)?.into_iter().filter(|a| a.is_active).collect();
    let mut hinted = account_named(&accounts, account_hint);

    if let Target::Draft(_) = target {
        let mut jobs = Vec::new();
        for (i, a) in accounts.iter().enumerate() {
            let folder = db::folders::folder_for_account(conn, &a.id, &a.provider, "drafts");
            let last: Option<String> = conn.query_row(
                "SELECT MAX(updated_at) FROM drafts WHERE account_id = ?1",
                [&a.id],
                |r| r.get(0),
            )?;
            jobs.push((
                (hinted != Some(i), cooling(&a.email), std::cmp::Reverse(last)),
                Job {
                    account_id: a.id.clone(),
                    email: a.email.clone(),
                    folders: vec![folder],
                    ids: Vec::new(),
                    search_in: Vec::new(),
                },
            ));
        }
        jobs.sort_by(|a, b| a.0.cmp(&b.0));
        return Ok(Plan { jobs: jobs.into_iter().map(|(_, j)| j).collect(), ..Default::default() });
    }

    if only_named {
        accounts = hinted.map(|i| accounts.swap_remove(i)).into_iter().collect();
        hinted = (!accounts.is_empty()).then_some(0);
    }
    let departed = match target {
        Target::Code(code) => db::short_ids::departed_ids(conn, code)?,
        _ => Vec::new(),
    };
    let mut jobs = Vec::new();
    for (i, a) in accounts.iter().enumerate() {
        let is_hinted = hinted == Some(i);
        let mut folders: Vec<String> = Vec::new();
        // Only a folder this Mac already keeps up to date. A first sync of a
        // big archive would run far past the limit for one message.
        if let Some(f) = folder_hint.map(str::trim).filter(|_| is_hinted) {
            if db::sync_state::get(conn, &a.id, f)?.is_some_and(|s| s.last_synced.is_some()) {
                folders.push(f.to_string());
            }
        }
        let sent = db::folders::folder_for_account(conn, &a.id, &a.provider, "sent");
        for f in ["INBOX".to_string(), sent] {
            if !folders.contains(&f) {
                folders.push(f);
            }
        }
        let ids: Vec<String> = match target {
            Target::Message(id) => vec![id.clone()],
            _ => departed.iter().filter(|(acct, _)| *acct == a.id).map(|(_, id)| id.clone()).collect(),
        };
        let search_in = if ids.is_empty() { Vec::new() } else { search_folders(conn, a, &folders)? };
        jobs.push((is_hinted, Job { account_id: a.id.clone(), email: a.email.clone(), folders, ids, search_in }));
    }
    jobs.sort_by_key(|(is_hinted, j)| (!is_hinted, cooling(&j.email), j.ids.is_empty()));
    Ok(Plan { jobs: jobs.into_iter().map(|(_, j)| j).collect(), lead: hinted.is_some(), every: false })
}

// ── Running it ──────────────────────────────────────────────────────────────

type Found = Arc<dyn Fn() -> bool + Send + Sync>;
type SyncJob =
    Arc<dyn Fn(Job) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

/// Work through the plan, [`PARALLEL`] accounts at a time, until `found`, the
/// end of the list or `limit`. Jobs still running when this returns are left to
/// finish.
pub(crate) async fn run(plan: Plan, found: Found, sync: SyncJob, limit: Duration) -> FetchOutcome {
    let Plan { jobs, lead, every } = plan;
    let mut out = FetchOutcome { total: jobs.len() as u32, ..Default::default() };
    if !every && found() {
        out.found = true;
        return out;
    }
    let deadline = Instant::now() + limit;
    let lead_until = deadline.min(Instant::now() + HEAD_START);
    let mut lead_ahead = lead;
    let mut waiting = jobs.into_iter();
    let mut running = tokio::task::JoinSet::new();
    loop {
        while running.len() < if lead_ahead { 1 } else { PARALLEL } {
            let Some(job) = waiting.next() else { break };
            let sync = sync.clone();
            running.spawn(async move {
                let email = job.email.clone();
                (email, sync(job).await)
            });
        }
        let wake = if lead_ahead { lead_until } else { deadline };
        let done = tokio::time::timeout_at(wake, running.join_next()).await;
        if std::mem::take(&mut lead_ahead) && done.is_err() && wake < deadline {
            continue;
        }
        match done {
            Ok(None) => break,
            Ok(Some(Ok((_, Ok(()))))) => out.checked += 1,
            Ok(Some(Ok((email, Err(e))))) => {
                log::warn!("fetch missing: {email}: {e}");
                out.unreachable.push(email);
            }
            Ok(Some(Err(e))) => log::error!("fetch missing: a sync task died: {e}"),
            Err(_) => {
                out.timed_out = true;
                break;
            }
        }
        if !every && found() {
            break;
        }
    }
    running.detach_all();
    out.found = found();
    out.timed_out &= !out.found;
    out
}

/// Open this account's session if it isn't yet.
async fn opened<'s, 'a>(
    open: &'s mut Option<(imap::ImapSession, imap::SessionGuard<'a>)>,
    account: &'a db::accounts::Account,
) -> Result<&'s mut imap::ImapSession, AppError> {
    if open.is_none() {
        let session = imap::connect_for_account(account).await?;
        *open = Some((session, imap::SessionGuard::new(&account.email)));
    }
    open.as_mut()
        .map(|(session, _)| session)
        .ok_or_else(|| AppError::Imap("session closed".to_string()))
}

/// Work through one account over one session, stopping as soon as the message
/// is here: sync its folders, then search the rest for a known Message-ID.
async fn sync_account(
    app: &AppHandle,
    job: &Job,
    requested: Instant,
    found: &Found,
) -> Result<(), AppError> {
    let turn = keyed(&ACCOUNT_TURNS, job.account_id.clone());
    let _turn = turn.lock().await;
    let _slot = SLOTS.acquire().await;
    // Whoever asked has given up; only work that has begun is finished.
    if requested.elapsed() >= LIMIT {
        return Err(AppError::Imap("no turn in time".to_string()));
    }
    let state = app.state::<AppState>();
    let account = {
        let conn = state.db.safe_lock();
        db::accounts::get_by_id(&conn, &job.account_id)?
            .ok_or_else(|| AppError::NotFound("Account not found".to_string()))?
    };

    let mut open: Option<(imap::ImapSession, imap::SessionGuard<'_>)> = None;
    let result = async {
        for folder in &job.folders {
            let gate = gate(&account.id, folder);
            gate.wait_until_free().await;
            if found() {
                return Ok(());
            }
            if gate.synced_since(requested) {
                continue;
            }
            let session = opened(&mut open, &account).await?;
            let bodies = sync_one_folder_limited(&state, app, &account, folder, session, requested).await?;
            store_prefetched_bodies(&state, &account.id, folder, &bodies);
            // An open list on this folder repaints; nothing else reacts.
            let _ = app.emit(
                "folder-sync-progress",
                serde_json::json!({ "account_id": account.id, "folder": folder }),
            );
        }
        for id in &job.ids {
            if found() {
                return Ok(());
            }
            let session = opened(&mut open, &account).await?;
            locate_message(&state, app, &account, &job.search_in, id, session).await?;
        }
        Ok(())
    }
    .await;
    if let Some((session, mut accounting)) = open {
        accounting.disarm();
        let _ = imap::disconnect(session, &account.email).await;
    }
    result
}

/// Sync until the requested mail is in this Mac's database, or give up.
pub async fn fetch(app: &AppHandle, request: &FetchRequest) -> Result<FetchOutcome, AppError> {
    let target = Target::from_request(request)?;
    let requested = Instant::now();
    let state = app.state::<AppState>();

    let memo = format!("{target:?}|{:?}", request.account);
    if request.agent {
        let mut misses = AGENT_MISSES.safe_lock();
        misses.retain(|_, at| at.elapsed() < AGENT_REPEAT);
        if misses.contains_key(&memo) {
            log::info!("fetch missing: repeat of a request that just came back empty");
            return Ok(FetchOutcome::default());
        }
    }

    // An agent that names an account means that one and no other.
    let only_named = request.agent && request.account.is_some();
    let mut plan = {
        let conn = state.open_read_conn()?;
        plan(
            &conn,
            &target,
            request.account.as_deref(),
            request.folder.as_deref(),
            only_named,
            |email| imap::background_cooldown_remaining(email).is_some(),
        )?
    };
    plan.every = request.every_account;
    let scope = plan.jobs.first().filter(|_| only_named).map(|j| j.account_id.clone());

    let found_in = {
        let (app, target) = (app.clone(), target.clone());
        move |account_id: Option<String>| -> Found {
            let (app, target) = (app.clone(), target.clone());
            Arc::new(move || {
                app.state::<AppState>()
                    .open_read_conn()
                    .and_then(|conn| target.is_here(&conn, account_id.as_deref()))
                    .unwrap_or_else(|e| {
                        log::warn!("fetch missing: could not look again: {e}");
                        false
                    })
            })
        }
    };
    let found = found_in(scope.clone());
    let sync: SyncJob = {
        let (app, every) = (app.clone(), plan.every);
        Arc::new(move |job| {
            // Checking every account, one that has it doesn't excuse the next.
            let found = found_in(if every { Some(job.account_id.clone()) } else { scope.clone() });
            let app = app.clone();
            Box::pin(async move {
                match tokio::time::timeout(ACCOUNT_LIMIT, sync_account(&app, &job, requested, &found)).await {
                    Ok(r) => r.map_err(|e| e.to_string()),
                    Err(_) => Err("timed out".to_string()),
                }
            })
        })
    };

    let out = run(plan, found, sync, LIMIT).await;
    log::info!(
        "fetch missing: found={} timed_out={} checked {}/{} in {} ms ({} unreachable)",
        out.found,
        out.timed_out,
        out.checked,
        out.total,
        requested.elapsed().as_millis(),
        out.unreachable.len()
    );
    if request.agent && !out.found && !out.timed_out {
        AGENT_MISSES.safe_lock().insert(memo, Instant::now());
    }
    if out.checked > 0 {
        crate::notify::update_badge(app);
    }
    Ok(out)
}

/// The web view's way in: a `cxmail://` link missed.
#[tauri::command]
pub async fn fetch_missing_mail(
    app: AppHandle,
    draft_id: Option<String>,
    message_id: Option<String>,
    account: Option<String>,
    folder: Option<String>,
) -> Result<FetchOutcome, AppError> {
    fetch(
        &app,
        &FetchRequest { draft_id, message_id, account, folder, ..Default::default() },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn job(n: usize) -> Job {
        Job { account_id: format!("a{n}"), email: format!("a{n}@x.example"), folders: vec!["Drafts".into()], ids: vec![], search_in: vec![] }
    }

    fn jobs(n: usize) -> Plan {
        Plan { jobs: (0..n).map(job).collect(), ..Default::default() }
    }

    /// A fake mailbox: account `holder` has the message; each sync takes `secs`.
    struct Fake {
        here: Arc<AtomicBool>,
        started: Arc<AtomicUsize>,
        finished: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
    }

    fn fake(holder: Option<&'static str>, secs: u64, broken: Option<&'static str>) -> (Fake, Found, SyncJob) {
        let f = Fake {
            here: Default::default(),
            started: Default::default(),
            finished: Default::default(),
            peak: Default::default(),
        };
        let here = f.here.clone();
        let found: Found = Arc::new(move || here.load(Ordering::SeqCst));
        let (here, started, finished, peak) =
            (f.here.clone(), f.started.clone(), f.finished.clone(), f.peak.clone());
        let sync: SyncJob = Arc::new(move |job| {
            let (here, started, finished, peak) =
                (here.clone(), started.clone(), finished.clone(), peak.clone());
            Box::pin(async move {
                let now = started.fetch_add(1, Ordering::SeqCst) + 1 - finished.load(Ordering::SeqCst);
                peak.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(secs)).await;
                finished.fetch_add(1, Ordering::SeqCst);
                if Some(job.account_id.as_str()) == broken {
                    return Err("login refused".to_string());
                }
                if Some(job.account_id.as_str()) == holder {
                    here.store(true, Ordering::SeqCst);
                }
                Ok(())
            })
        });
        (f, found, sync)
    }

    #[tokio::test(start_paused = true)]
    async fn stops_at_the_account_that_has_it() {
        let (f, found, sync) = fake(Some("a0"), 2, None);
        let out = run(jobs(14), found, sync, LIMIT).await;
        assert!(out.found && !out.timed_out);
        assert_eq!(f.started.load(Ordering::SeqCst), PARALLEL, "later accounts are left alone");
    }

    /// Before changing a message, a copy in a later account has to be seen too.
    #[tokio::test(start_paused = true)]
    async fn every_account_is_checked_when_the_caller_will_change_something() {
        let (f, found, sync) = fake(Some("a0"), 2, None);
        let out = run(Plan { every: true, ..jobs(14) }, found, sync, LIMIT).await;
        assert!(out.found && !out.timed_out);
        assert_eq!((out.checked, out.total), (14, 14));
        assert_eq!(f.started.load(Ordering::SeqCst), 14);
    }

    #[tokio::test(start_paused = true)]
    async fn the_account_a_link_names_is_asked_alone_first() {
        let (f, found, sync) = fake(Some("a0"), 2, None);
        assert!(run(Plan { lead: true, ..jobs(14) }, found, sync, LIMIT).await.found);
        assert_eq!(f.started.load(Ordering::SeqCst), 1, "nobody else was bothered");

        let (f, found, sync) = fake(Some("a3"), 2, None);
        assert!(run(Plan { lead: true, ..jobs(14) }, found, sync, LIMIT).await.found, "it had reached another account");
        assert_eq!(f.started.load(Ordering::SeqCst), 1 + PARALLEL);
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_named_account_does_not_hold_up_the_others() {
        let here = Arc::new(AtomicBool::new(false));
        let (seen, landed) = (here.clone(), here.clone());
        let sync: SyncJob = Arc::new(move |job| {
            let landed = landed.clone();
            Box::pin(async move {
                let slow = job.account_id == "a0";
                tokio::time::sleep(Duration::from_secs(if slow { 40 } else { 2 })).await;
                landed.fetch_or(job.account_id == "a2", Ordering::SeqCst);
                Ok(())
            })
        });
        let began = Instant::now();
        let out = run(Plan { lead: true, ..jobs(3) }, Arc::new(move || seen.load(Ordering::SeqCst)), sync, LIMIT).await;
        assert!(out.found);
        assert_eq!(began.elapsed(), HEAD_START + Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn already_here_syncs_nothing() {
        let (f, found, sync) = fake(None, 2, None);
        f.here.store(true, Ordering::SeqCst);
        let out = run(jobs(1), found, sync, LIMIT).await;
        assert!(out.found);
        assert_eq!(f.started.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_miss_checks_every_account_a_few_at_a_time_and_names_the_broken_one() {
        let (f, found, sync) = fake(None, 2, Some("a3"));
        let out = run(jobs(14), found, sync, LIMIT).await;
        assert!(!out.found && !out.timed_out);
        assert_eq!((out.checked, out.total), (13, 14));
        assert_eq!(out.unreachable, ["a3@x.example"]);
        assert_eq!(f.peak.load(Ordering::SeqCst), PARALLEL);
    }

    #[tokio::test(start_paused = true)]
    async fn the_limit_ends_the_wait_but_not_the_sync() {
        let (f, found, sync) = fake(Some("a0"), 40, None);
        let began = Instant::now();
        let out = run(jobs(1), found, sync, LIMIT).await;
        assert!(out.timed_out && !out.found);
        assert_eq!(began.elapsed(), LIMIT);
        assert_eq!(f.finished.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(f.finished.load(Ordering::SeqCst), 1, "it still finished, so its session logs out");
        assert!(f.here.load(Ordering::SeqCst), "and the mail still arrived");
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_sync_that_began_after_the_request_answers_it() {
        let gate = Gate::default();
        let background = gate.enter().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let requested = Instant::now();
        background.completed();
        assert!(!gate.synced_since(requested), "it may have read the folder too early");
        tokio::time::sleep(Duration::from_secs(1)).await;
        gate.enter().await.completed();
        assert!(gate.synced_since(requested));
    }

    /// "Force full sync" is a wish for the next sync, and one sync grants it.
    #[test]
    fn everything_is_read_once_per_wish() {
        let gate = Gate::default();
        assert!(!gate.everything_asked());
        gate.ask_for_everything();
        gate.ask_for_everything();
        assert!(gate.everything_asked());
        assert!(!gate.everything_asked());
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_sync_answers_nobody() {
        let gate = Gate::default();
        let requested = Instant::now();
        drop(gate.enter().await);
        assert!(!gate.synced_since(requested));
    }

    #[tokio::test(start_paused = true)]
    async fn a_stuck_sync_cannot_block_the_folder_for_good() {
        let gate = Gate::default();
        let _stuck = gate.enter().await;
        let began = Instant::now();
        let next = gate.enter().await;
        assert_eq!(began.elapsed(), GATE_WAIT);
        next.completed();
    }

    #[test]
    fn a_request_names_exactly_one_thing() {
        let draft = FetchRequest { draft_id: Some(" d1 ".into()), ..Default::default() };
        assert_eq!(Target::from_request(&draft).unwrap(), Target::Draft("d1".into()));
        let code = FetchRequest { code: Some("CX-7K3QF2A · Someone: “Hi”".into()), ..Default::default() };
        assert_eq!(Target::from_request(&code).unwrap(), Target::Code("7k3qf2a".into()));
        for bad in [
            FetchRequest::default(),
            FetchRequest { message_id: Some("a@x".into()), ..draft.clone() },
            FetchRequest { draft_id: Some("d".repeat(129)), ..Default::default() },
            FetchRequest { code: Some("not a code".into()), ..Default::default() },
        ] {
            assert!(Target::from_request(&bad).is_err(), "{bad:?}");
        }
    }

    fn mailbox() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        db::schema::initialize(&conn).unwrap();
        for (i, id) in ["one", "two", "three"].iter().enumerate() {
            conn.execute(
                "INSERT INTO accounts (id, email, provider, imap_host, imap_port, smtp_host, smtp_port, sort_order)
                 VALUES (?1, ?1 || '@x.example', 'icloud', 'h', 993, 'h', 587, ?2)",
                rusqlite::params![id, i as i64],
            )
            .unwrap();
        }
        conn
    }

    fn order(jobs: &[Job]) -> Vec<&str> {
        jobs.iter().map(|j| j.account_id.as_str()).collect()
    }

    #[test]
    fn drafts_look_in_the_most_recently_used_account_first_and_refused_logins_last() {
        let conn = mailbox();
        db::drafts::link(&conn, "old", "one", "Drafts", 1, 1, None).unwrap();
        db::drafts::link(&conn, "new", "three", "Drafts", 1, 1, None).unwrap();
        conn.execute("UPDATE drafts SET updated_at = '2020-01-01T00:00:00.000Z' WHERE draft_id = 'old'", [])
            .unwrap();
        let target = Target::Draft("missing".into());
        let jobs = plan(&conn, &target, None, None, false, |_| false).unwrap().jobs;
        assert_eq!(order(&jobs), ["three", "one", "two"]);
        assert_eq!(jobs[0].folders, ["Drafts"], "a draft is only ever in Drafts");
        let jobs = plan(&conn, &target, None, None, false, |e| e.starts_with("three")).unwrap().jobs;
        assert_eq!(order(&jobs), ["one", "two", "three"]);
        conn.execute("UPDATE accounts SET is_active = 0 WHERE id = 'one'", []).unwrap();
        assert_eq!(order(&plan(&conn, &target, None, None, false, |_| false).unwrap().jobs), ["three", "two"]);
    }

    #[test]
    fn a_message_checks_the_hinted_account_or_every_inbox() {
        let conn = mailbox();
        let target = Target::Message("a@x.example".into());
        let all = plan(&conn, &target, None, Some("Archive"), false, |_| false).unwrap().jobs;
        assert_eq!(order(&all), ["one", "two", "three"]);
        assert_eq!(all[0].folders[0], "INBOX", "a folder hint without an account means nothing");

        let both = plan(&conn, &target, Some("TWO@x.example"), Some("Archive"), false, |_| false).unwrap();
        assert!(both.lead);
        let hinted = both.jobs;
        assert_eq!(order(&hinted), ["two", "one", "three"], "the others still follow");
        assert_eq!(hinted[1].folders[0], "INBOX");
        let named = plan(&conn, &target, Some("two"), None, true, |_| false).unwrap().jobs;
        assert_eq!(order(&named), ["two"], "an agent that names an account means only that one");
        assert!(plan(&conn, &target, Some("nobody"), None, true, |_| false).unwrap().jobs.is_empty());
        assert_eq!(hinted[0].folders[0], "INBOX", "Archive was never synced here");
        db::sync_state::upsert_success(&conn, "two", "Archive", 5, 1).unwrap();
        let hinted = plan(&conn, &target, Some("two"), Some("Archive"), false, |_| false).unwrap().jobs;
        assert_eq!(hinted[0].folders[..2], ["Archive", "INBOX"]);
        assert_eq!(hinted[1].folders[0], "INBOX", "the folder hint is about the account the link names");

        assert_eq!(hinted[0].ids, ["a@x.example"], "a link carries its Message-ID, so archived mail can be searched for");
        assert_eq!(hinted[0].search_in, ["Trash"], "Archive was already synced; before a folder list, the usual names");

        // An account this Mac does not have is no hint at all.
        let unknown = plan(&conn, &target, Some("other-mac-id"), None, false, |_| false).unwrap().jobs;
        assert_eq!(unknown.len(), 3);
    }

    /// What ends a fetch is what the caller would find, not any trace of it.
    #[test]
    fn here_means_the_caller_would_find_it() {
        let conn = mailbox();
        let mid = "<m1@x.example>";
        let stored = cxmail_core::mail::short_id::stored(Some(mid));
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, message_id, short_id, date) VALUES ('one','INBOX',1,?1,?2,'2026-01-01')",
            [mid, &stored],
        )
        .unwrap();
        let (code, message) = (Target::Code(stored), Target::Message(mid.into()));
        assert!(code.is_here(&conn, None).unwrap() && code.is_here(&conn, Some("one")).unwrap());
        assert!(!code.is_here(&conn, Some("two")).unwrap(), "another account's copy doesn't answer for this one");
        assert!(message.is_here(&conn, None).unwrap());
        conn.execute("UPDATE accounts SET is_active = 0 WHERE id = 'one'", []).unwrap();
        assert!(!code.is_here(&conn, None).unwrap() && !message.is_here(&conn, None).unwrap());

        // A pointer into the Trash is not the draft.
        for (name, kind) in [("Drafts", "drafts"), ("Trash", "trash")] {
            conn.execute("INSERT INTO folders (account_id, name, folder_type) VALUES ('two', ?1, ?2)", [name, kind]).unwrap();
        }
        let draft = Target::Draft("d1".into());
        db::drafts::link(&conn, "d1", "two", "Trash", 1, 4, None).unwrap();
        assert!(!draft.is_here(&conn, None).unwrap());
        db::drafts::link(&conn, "d1", "two", "Drafts", 1, 5, None).unwrap();
        assert!(!draft.is_here(&conn, None).unwrap(), "this Mac has never read that folder");
        db::sync_state::upsert_success(&conn, "two", "Drafts", 5, 1).unwrap();
        assert!(draft.is_here(&conn, None).unwrap());
        // Renumbered: UID 5 may be another draft now, until a sync finds this one.
        conn.execute("UPDATE sync_state SET uidvalidity = NULL WHERE account_id = 'two'", []).unwrap();
        assert!(!draft.is_here(&conn, None).unwrap());
        db::sync_state::upsert_success(&conn, "two", "Drafts", 9, 2).unwrap();
        assert!(!draft.is_here(&conn, None).unwrap());
        db::drafts::link(&conn, "d1", "two", "Drafts", 2, 9, None).unwrap();
        assert!(draft.is_here(&conn, None).unwrap());
    }

    #[test]
    fn a_code_whose_email_was_archived_is_searched_for_where_it_was() {
        let conn = mailbox();
        let mid = "<m1@x.example>";
        let code = Target::Code(cxmail_core::mail::short_id::code_for(mid).unwrap());
        let jobs = plan(&conn, &code, None, None, false, |_| false).unwrap().jobs;
        assert!(jobs.iter().all(|j| j.ids.is_empty() && j.search_in.is_empty()), "a hash alone can't be searched for");

        for (name, kind) in [("INBOX", "inbox"), ("Drafts", "drafts"), ("Junk", "spam"), ("Trash", "trash"), ("Clients", "other"), ("CXMail old mail 1", db::old_mail::FOLDER_TYPE), ("Archive", "archive")] {
            conn.execute("INSERT INTO folders (account_id, name, folder_type) VALUES ('three', ?1, ?2)", [name, kind]).unwrap();
        }
        conn.execute(
            "INSERT INTO messages (account_id, folder_name, uid, message_id, short_id, date) VALUES ('three','INBOX',1,?1,?2,'2026-01-01')",
            [mid, &cxmail_core::mail::short_id::stored(Some(mid))],
        )
        .unwrap();
        conn.execute("DELETE FROM messages", []).unwrap();
        let jobs = plan(&conn, &code, None, None, false, |_| false).unwrap().jobs;
        assert_eq!(order(&jobs), ["three", "one", "two"], "the account that had it goes first");
        assert_eq!(jobs[0].ids, [mid]);
        assert_eq!(jobs[0].search_in, ["Archive", "Clients", "Trash", "Junk"]);
        assert!(jobs[1].ids.is_empty());

        // Gmail: labels are views of All Mail.
        conn.execute("UPDATE accounts SET provider = 'gmail' WHERE id = 'three'", []).unwrap();
        assert_eq!(plan(&conn, &code, None, None, false, |_| false).unwrap().jobs[0].search_in, ["Archive", "Trash", "Junk"]);
    }
}

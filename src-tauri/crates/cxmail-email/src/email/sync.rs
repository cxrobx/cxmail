use crate::db;
use crate::email::imap;
use crate::email::message_id::normalize_message_id;
use crate::error::AppError;
use crate::LockExt;
use chrono::{DateTime, NaiveDateTime, Utc};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;
use std::time::Duration;

const FETCH_BATCH_SIZE: u32 = 250;
const LIMITED_FLAG_WINDOW: u32 = 250;
const FULL_EXISTENCE_WINDOW: usize = 500;
const LIMITED_FLAG_RECONCILE_INTERVAL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncMode {
    Full,
    Limited,
}

#[derive(Debug)]
pub struct PreparedFolderSync {
    pub sync_state: db::sync_state::SyncStateRow,
    pub existing_uids: HashSet<u32>,
}

#[derive(Debug, Clone)]
pub struct SelectedPlan {
    /// `SyncStateRow::generation` of the folder this was planned for.
    pub generation: i64,
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub initial_last_uid: u32,
    pub reset_required: bool,
    pub batches: Vec<(u32, u32)>,
}

#[derive(Debug)]
pub struct ReconciliationPlan {
    generation: i64,
    reconcile_flags: bool,
    flag_uids: Vec<u32>,
    reconcile_existence: bool,
    existence_uids: Vec<u32>,
}

#[derive(Debug)]
pub struct FetchedReconciliation {
    unseen_uids: Option<HashSet<u32>>,
    flags: Vec<imap::ImapMessageFlags>,
    existing_on_server: HashSet<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SyncPlan {
    reset_required: bool,
    initial_last_uid: u32,
    batches: Vec<(u32, u32)>,
}

pub fn prepare_folder_sync(
    conn: &Connection,
    account_id: &str,
    folder: &str,
) -> Result<PreparedFolderSync, AppError> {
    let sync_state = db::sync_state::seed_if_missing_from_local_max(conn, account_id, folder)?;
    let existing_uids = db::messages::get_uids_for_folder(conn, account_id, folder)?
        .into_iter()
        .collect();

    Ok(PreparedFolderSync {
        sync_state,
        existing_uids,
    })
}

/// Where a folder sync starts: what to fetch, and what was already here.
#[derive(Debug)]
pub struct FolderStart {
    pub plan: SelectedPlan,
    pub existing_uids: HashSet<u32>,
    /// The folder is being filled from nothing, so its mail isn't news. True as
    /// well for whoever carries on after a start that somebody else made.
    pub was_reset: bool,
    /// The UIDs stored here before are no longer valid. The window must be told:
    /// what it holds in memory for this folder is about other emails.
    pub started_over: bool,
    /// The mailbox was replaced, and its old mail is now in the folder shown
    /// under this name.
    pub kept: Option<String>,
}

/// Who may give a folder a new start. The helper leaves it to the app, which
/// has a window full of what the folder held before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewStart {
    Allowed,
    LeaveToTheApp,
}

/// SELECT the folder, deal with a mailbox that is no longer the one stored
/// here, and work out what to fetch. The one way any sync starts: the app, its
/// IDLE watcher and the helper all call this, so none can skip the check.
///
/// Two things can have happened to the numbers stored here. The server
/// renumbered the same mail (a new UIDVALIDITY): the folder's rows go, and the
/// same mail comes back under its new numbers. Or there is another mailbox
/// (gotcha #75): the mail stored here exists nowhere else, so it moves to old
/// folders first. Rows are only ever deleted when the server has been seen to
/// hold the same mail.
pub async fn start_folder_sync<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    new_start: NewStart,
) -> Result<FolderStart, AppError> {
    let mut stored = prepare_folder_sync(&db.safe_lock(), account_id, folder)?;
    let (uidvalidity, uidnext) = imap::select_folder(session, folder).await?;
    let mut plan = plan_for(&stored, uidvalidity, uidnext);
    let found = judge(session, db, account_id, folder, &stored, &plan).await?;
    if found == Found::TheSame {
        let was_reset = stored.sync_state.last_synced.is_none();
        if plan.reset_required {
            // Nobody had said which mailbox these numbers are from, and it is
            // this one. Rows that no sync brought say nothing of what is below.
            stored.sync_state.uidvalidity = Some(uidvalidity);
            if was_reset {
                stored.sync_state.last_uid = 0;
            }
            plan = plan_for(&stored, uidvalidity, uidnext);
        }
        return Ok(FolderStart { plan, existing_uids: stored.existing_uids, was_reset, started_over: false, kept: None });
    }
    if new_start == NewStart::LeaveToTheApp {
        return Err(AppError::General(format!("{folder} needs loading again, which CXMail does when it's open.")));
    }

    let conn = db.safe_lock();
    let kept = clear_for(found, &conn, account_id, folder, stored.sync_state.generation)?;
    // Whether that was this sync or one that got here first, the folder now
    // starts from what is stored for the new mailbox.
    let stored = prepare_folder_sync(&conn, account_id, folder)?;
    let plan = plan_for(&stored, uidvalidity, uidnext);
    if plan.reset_required {
        return Err(AppError::General(format!("{folder} changed again while it was being reloaded.")));
    }
    Ok(FolderStart { plan, existing_uids: stored.existing_uids, was_reset: true, started_over: true, kept })
}

/// Empty a folder that turned out not to be [`Found::TheSame`]. Returns what the
/// folder is called that has its mail now, when the server doesn't have it.
fn clear_for(
    found: Found,
    conn: &Connection,
    account_id: &str,
    folder: &str,
    generation: i64,
) -> Result<Option<String>, AppError> {
    if found == Found::Another {
        log::warn!("{folder} was replaced on the server for account {account_id}: keeping its mail in an old folder");
        return db::old_mail::set_aside(conn, account_id, folder, generation);
    }
    db::sync_state::start_over(conn, account_id, folder, generation)?;
    Ok(None)
}

/// Make `start` read the whole folder again ("Force full sync"). Only for a
/// folder that [`start_folder_sync`] has just looked at: what it goes by, the
/// last UID and the UIDVALIDITY, is what this winds back.
pub fn read_again(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    start: &mut FolderStart,
) -> Result<(), AppError> {
    db::sync_state::read_again(conn, start.plan.generation, start.plan.uidvalidity)?;
    let stored = prepare_folder_sync(conn, account_id, folder)?;
    start.plan = plan_for(&stored, start.plan.uidvalidity, start.plan.uidnext);
    start.existing_uids = stored.existing_uids;
    Ok(())
}

fn plan_for(stored: &PreparedFolderSync, uidvalidity: u32, uidnext: u32) -> SelectedPlan {
    let plan = build_sync_plan(stored.sync_state.uidvalidity, stored.sync_state.last_uid, uidvalidity, uidnext);
    SelectedPlan {
        generation: stored.sync_state.generation,
        uidvalidity,
        uidnext,
        initial_last_uid: plan.initial_last_uid,
        reset_required: plan.reset_required,
        batches: plan.batches,
    }
}

/// What the SELECTed folder is to the one stored here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    TheSame,
    /// The same mail under new numbers.
    Renumbered,
    /// Other mail.
    Another,
}

/// How many stored messages to ask the server about, spread over the folder.
const SAMPLE: usize = 20;
/// How many when too few of those are still on the server to tell.
const WIDE_SAMPLE: usize = 500;

/// Is the folder on the server still the one stored here? For whoever is about
/// to drop a stored email because the server doesn't have it: in a replaced
/// mailbox that is no reason (gotcha #75). Leaves the folder SELECTed.
pub async fn is_same_mailbox<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
) -> Result<bool, AppError> {
    Ok(look_at(session, db, account_id, folder).await?.0 == Found::TheSame)
}

/// SELECT `folder` and compare it, changing nothing here. Also says whether it
/// is a folder that gets synced.
async fn look_at<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
) -> Result<(Found, bool), AppError> {
    let (uidvalidity, uidnext) = imap::select_folder(session, folder).await?;
    let (stored, synced) = {
        let conn = db.safe_lock();
        let state = db::sync_state::get(&conn, account_id, folder)?;
        let existing_uids: HashSet<u32> =
            db::messages::get_uids_for_folder(&conn, account_id, folder)?.into_iter().collect();
        let synced = state.is_some();
        // Never synced: what is stored are a few finds of a search. Nobody noted
        // the UIDVALIDITY, so only the numbers and the emails can speak.
        let sync_state = state.unwrap_or_else(|| db::sync_state::SyncStateRow {
            last_uid: existing_uids.iter().copied().max().unwrap_or(0),
            uidvalidity: Some(uidvalidity),
            ..Default::default()
        });
        (PreparedFolderSync { sync_state, existing_uids }, synced)
    };
    let plan = plan_for(&stored, uidvalidity, uidnext);
    Ok((judge(session, db, account_id, folder, &stored, &plan).await?, synced))
}

/// Headers of mail a search found in `folder`, to store outside a sync.
///
/// While the mailbox there is another one than the one stored here, new mail
/// among the old would speak for it when the next sync asks (gotcha #75). So a
/// folder that gets synced gets none: its sync brings them in. No sync comes to
/// a folder that was only ever searched, so that one starts again right here.
/// `started_over` is told so, and what the folder is called that has its mail
/// now, before anything new is fetched: a window may be showing the old mail.
pub async fn headers_to_store<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    uids: &[u32],
    started_over: impl FnOnce(Option<String>),
) -> Result<Vec<imap::ImapMessageHeader>, AppError> {
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let (found, synced) = look_at(session, db, account_id, folder).await?;
    if found != Found::TheSame {
        let kept = {
            let conn = db.safe_lock();
            if synced || db::sync_state::get(&conn, account_id, folder)?.is_some() {
                return Ok(Vec::new());
            }
            // Clearing the folder takes this row away again.
            let state = db::sync_state::seed_if_missing_from_local_max(&conn, account_id, folder)?;
            clear_for(found, &conn, account_id, folder, state.generation)?
        };
        started_over(kept);
    }
    imap::fetch_headers_for_uids(session, uids).await
}

/// Is the mail in the SELECTed folder the mail stored here?
///
/// UIDVALIDITY is meant to answer that and doesn't: Gmail gives an account made
/// again under the same address the same value. So the emails are asked instead.
///
/// - Every sync compares a sample of the stored messages with what the server
///   has under the same numbers. In one mailbox a number never changes hands,
///   so two that did, and more than didn't, are proof. One that did has more of
///   the folder compared before anything is decided, and so has a sample the
///   server has nothing of: then it's asked which numbers are still there.
/// - When that settles nothing and the numbers look wrong (a new or unknown
///   UIDVALIDITY, a last number the server hasn't reached, one message that
///   differs and none that agrees), it looks for the sample by Message-ID.
///
/// Numbers that can't be right (the first two of those) need more than half of
/// the sample to agree. A few always can: a search or a saved draft puts mail of
/// the new mailbox here before its folder is synced.
///
/// `Renumbered` gets the rows deleted, so it takes most of the sample being on
/// the server. A folder that would need that and can't show it is `Another`:
/// its mail is kept.
///
/// A server that refuses the question has said nothing, so the sync fails and
/// is tried again. Going on would mix new mail in, and that mail would vouch
/// for the old next time. Only a new UIDVALIDITY doesn't wait for a search the
/// server may never allow.
///
/// One replacement can't be told from an ordinary clear-out: the UIDVALIDITY is
/// the same, the new folder has already passed the old one's last number, and
/// not one of its messages has a number that is stored here.
async fn judge<S: imap::ImapIo>(
    session: &mut async_imap::Session<S>,
    db: &Mutex<Connection>,
    account_id: &str,
    folder: &str,
    stored: &PreparedFolderSync,
    plan: &SelectedPlan,
) -> Result<Found, AppError> {
    let void = plan.reset_required || stored.sync_state.last_uid >= plan.uidnext;
    let mut uids: Vec<u32> = stored.existing_uids.iter().copied().collect();
    if uids.is_empty() {
        // Nothing to keep. How far it was read still says what to skip.
        return Ok(if void { Found::Renumbered } else { Found::TheSame });
    }
    uids.sort_unstable_by(|a, b| b.cmp(a));
    let ids = |uids: &[u32]| -> Result<Vec<(u32, Option<String>)>, AppError> {
        let rows = db::old_mail::message_ids(&db.safe_lock(), account_id, folder, uids)?;
        Ok(rows.into_iter().map(|(uid, id)| (uid, id.as_deref().and_then(normalize_message_id))).collect())
    };
    let failed = |e| AppError::Imap(format!("Could not check that {folder} is still the same mailbox: {e}"));

    let mut suspect = void;
    // Under another UIDVALIDITY the same number is no longer the same message.
    let numbers_hold = stored.sync_state.uidvalidity.is_none_or(|v| v == plan.uidvalidity);
    if numbers_hold {
        let mut could_be: Vec<u32> = uids.iter().copied().filter(|uid| *uid < plan.uidnext).collect();
        for size in [SAMPLE, WIDE_SAMPLE] {
            if size == WIDE_SAMPLE {
                let range = format!("UID {}:{}", could_be[could_be.len() - 1], could_be[0]);
                let there: HashSet<u32> =
                    imap::search_checked(session, &range).await.map_err(failed)?.into_iter().collect();
                could_be.retain(|uid| there.contains(uid));
            }
            let asked = spread(&could_be, size);
            // First: by the time the server answers, another sync may have put
            // other mail here.
            let here = ids(&asked)?;
            let there = imap::fetch_message_ids_checked(session, &asked).await.map_err(failed)?;
            let (mut same, mut other) = (0, 0);
            for (uid, here) in here {
                match there.get(&uid) {
                    // Two without a Message-ID can't be told apart.
                    Some(None) if here.is_none() => {}
                    Some(there) if *there == here => same += 1,
                    Some(_) => other += 1,
                    None => {}
                }
            }
            suspect |= other > 0;
            let asked_all = could_be.len() <= size;
            if other > 0 && size == SAMPLE && !asked_all {
                continue;
            }
            if other >= 2 && other > same {
                return Ok(Found::Another);
            }
            // With the numbers to back it, one that agrees is enough.
            if same > 0 && (!void || 2 * same > uids.len().min(size)) {
                return Ok(Found::TheSame);
            }
            if same + other >= 2 || asked_all {
                break;
            }
        }
    }
    if !suspect {
        return Ok(Found::TheSame);
    }

    // Copies of one email are found together, so they count once.
    let sample = spread(&uids, SAMPLE);
    let names: BTreeSet<String> = ids(&sample)?.into_iter().filter_map(|(_, id)| id).collect();
    let mut found = 0;
    for id in names {
        let Some(query) = crate::email::server_search::message_id_query(&id) else { continue };
        match imap::search_checked(session, &query).await {
            Ok(hits) if hits.is_empty() => {}
            Ok(_) => found += 1,
            Err(async_imap::error::Error::No(_) | async_imap::error::Error::Bad(_)) if plan.reset_required => break,
            Err(e) => return Err(failed(e)),
        }
        if found > 0 && !void {
            return Ok(Found::TheSame);
        }
    }
    Ok(if void && found > sample.len() / 2 { Found::Renumbered } else { Found::Another })
}

/// Up to `n` of `sorted`, evenly spaced, the first always among them.
fn spread(sorted: &[u32], n: usize) -> Vec<u32> {
    let n = n.min(sorted.len());
    (0..n).map(|i| sorted[i * sorted.len() / n]).collect()
}

/// Insert one batch of fetched headers (INSERT OR IGNORE — never clobbers an
/// existing row) and advance `sync_state.last_uid` to `batch_end_uid`. We use
/// the batch's end UID rather than `headers.last().uid` so that empty/sparse
/// batches still move the floor — otherwise a dead range (e.g. all UIDs
/// expunged) would force every subsequent sync to re-scan it.
///
/// `sync_state::advance` also clears `last_error` / `last_error_at` and bumps
/// `last_synced`, so each successful batch advertises forward progress even
/// when an outer per-account timeout later cancels the loop. A folder's first
/// load only counts as synced once it's complete: until then its mail isn't news.
/// Classify new message headers and update their category in the database.
///
/// Called by `apply_header_batch`, which is the ONLY way a message row is
/// created, so a message cannot exist without having been classified. It used
/// to live in `commands/messages.rs` and be called by hand after each insert —
/// and only the app's full-sync path remembered. `idle.rs` and `bin/helper.rs`
/// insert through the same batch function and did not, so every message that
/// arrived by IDLE — which is most of them, since the helper is a KeepAlive
/// LaunchAgent running whether the app is open or not — was stored with
/// `category = NULL`. `COALESCE(category, 'primary')` then showed all of it in
/// Primary: 11,943 inbox messages on the live mailbox, 58.6% of the last 45
/// days. Folding it into the insert is what stops that returning (gotcha #36:
/// one matcher, not three call sites that must remember).
///
/// Pipeline per header:
///   1. Sender override (user-configured per-sender category)
///   2. Heuristic classifier (`email::categorize`)
///   3. User mail_rules — can override category via `set_category` action
///      or apply `mark_read` / `mark_flagged` side-effects.
pub fn classify_headers(
    conn: &rusqlite::Connection,
    account_id: &str,
    folder: &str,
    headers: &[imap::ImapMessageHeader],
) {
    // Load rules once per sync batch. Filter to active rules that either
    // match this account or are global (account_id = None).
    let rules: Vec<db::rules::MailRule> = match db::rules::list(conn) {
        Ok(all) => all
            .into_iter()
            .filter(|r| r.is_active)
            .filter(|r| {
                r.account_id
                    .as_deref()
                    .map(|a| a == account_id)
                    .unwrap_or(true)
            })
            .collect(),
        Err(e) => {
            log::warn!("Failed to load mail_rules, continuing without rule eval: {e}");
            Vec::new()
        }
    };

    for h in headers {
        let from_email = h.from_email.as_deref().unwrap_or("");

        // 1. Sender override, 2. heuristic classifier.
        let (mut category, mut source) =
            match db::categories::get_sender_category(conn, from_email) {
                // Keep a domain default distinct from a manual decision on
                // this message. An approved, account-specific rule may then
                // override that default and Undo can restore it.
                Ok(Some(cat)) => (cat, "sender".to_string()),
                _ => {
                    let input = crate::email::categorize::ClassificationInput {
                        from_email,
                        from_name: h.from_name.as_deref(),
                        subject: h.subject.as_deref(),
                        has_list_unsubscribe: h.list_unsubscribe.is_some(),
                        precedence: h.precedence.as_deref(),
                    };
                    let (cat, _confidence) = crate::email::categorize::classify(&input);
                    (cat.as_str().to_string(), "heuristic".to_string())
                }
            };

        // 3. Evaluate user rules. Rules see from / to / subject. The body is
        // NOT available at classify time (headers only), so a `body` condition
        // can never match — the MCP rejects them at creation for that reason,
        // and `list_mail_rules` warns about any legacy rule that has one.
        if !rules.is_empty() {
            let subject = h.subject.as_deref().unwrap_or("");
            let actions =
                db::rules::evaluate(&rules, from_email, &h.to_list, subject, "", account_id);
            let mut rule_marked_read = false;
            let mut rule_marked_flagged = false;
            for action in &actions {
                match action.action_type.as_str() {
                    "set_category" => {
                        if let Some(ref cat) = action.value {
                            category = cat.clone();
                            source = "rule".to_string();
                        }
                    }
                    "mark_read" => rule_marked_read = true,
                    "mark_flagged" => rule_marked_flagged = true,
                    // "move" and "delete" are intentionally not auto-applied
                    // during sync — they're destructive/IMAP side-effects
                    // that should be triggered from the UI or a dedicated
                    // rules-runner command, not the hot sync path.
                    _ => {}
                }
            }
            if rule_marked_read {
                if let Err(e) = db::messages::update_flags(conn, account_id, folder, h.uid, true) {
                    log::warn!("rule mark_read failed for uid {}: {e}", h.uid);
                }
            }
            if rule_marked_flagged {
                if let Err(e) = conn.execute(
                    "UPDATE messages SET is_flagged = 1 WHERE account_id = ?1 AND folder_name = ?2 AND uid = ?3",
                    rusqlite::params![account_id, folder, h.uid],
                ) {
                    log::warn!("rule mark_flagged failed for uid {}: {e}", h.uid);
                }
            }
        }

        if let Err(e) = db::categories::update_message_category(
            conn, account_id, folder, h.uid, &category, &source,
        ) {
            log::error!("Failed to update category for message {}: {e}", h.uid);
        }
    }
    // Personal rules only touch local state after ordinary classification.
    // A missing/old table cannot prevent mail from arriving.
    if let Err(e) = db::rules::history::apply_new(
        conn, account_id, folder,
        headers.iter().map(|h| (h.uid, h.from_email.as_deref().unwrap_or(""))),
    ) {
        log::warn!("Could not apply personal rules to this batch: {e}");
    }
}

/// Store each header's delivery-header addresses (v64). Best-effort: they feed
/// send-as suggestions and the reply default, so a failure is logged, never
/// allowed to fail the sync that carried them.
pub fn record_delivered_to(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    headers: &[imap::ImapMessageHeader],
) {
    let rows: Vec<(u32, &str)> = headers
        .iter()
        .filter_map(|h| h.delivered_to.as_deref().map(|d| (h.uid, d)))
        .collect();
    if rows.is_empty() {
        return;
    }
    if let Err(e) = db::messages::set_delivered_to_batch(conn, account_id, folder, &rows) {
        log::warn!("sync: recording delivered-to for {folder} failed: {e}");
    }
}

pub fn apply_header_batch(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    headers: &[imap::ImapMessageHeader],
    batch_end_uid: u32,
    plan: &SelectedPlan,
) -> Result<(), AppError> {
    // First, and in one transaction with the rows: a folder that has started
    // again since the plan was made must not get this batch under its numbers.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    db::sync_state::advance(conn, plan.generation, batch_end_uid, plan.uidvalidity)?;
    if !headers.is_empty() {
        let batch = headers_to_insert_batch(headers);
        db::messages::insert_batch(conn, account_id, folder, &batch)?;
        // Inside the insert, deliberately: see `classify_headers`. Every caller
        // gets it, and a new caller cannot forget it.
        classify_headers(conn, account_id, folder, headers);
        record_delivered_to(conn, account_id, folder, headers);
        // Re-link drafts this software saved (v60): the compose window's
        // autosave and any other CXMail instance mint a new UID per save, and
        // the header is how the logical draft follows it through a sync.
        // `link` is forward-only within this uidvalidity, so seeing the old
        // and the new revision in either order cannot regress the pointer.
        // Drafts only: a stranger can put the header on a message they send,
        // and Gmail's Trash and All Mail hold copies of drafts that carry it.
        let drafts = headers.iter().any(|h| h.draft_id.is_some())
            && db::folders::is_drafts_folder(conn, account_id, folder)?;
        for h in headers.iter().filter(|_| drafts) {
            if let Some(id) = h.draft_id.as_deref() {
                if let Err(e) = db::drafts::link(conn, id, account_id, folder, plan.uidvalidity, h.uid, h.message_id.as_deref()) {
                    log::warn!("sync: linking draft {id} to UID {} in {folder} failed: {e}", h.uid);
                }
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Final write at the end of a header sync. Always runs `sync_state::finish` (so
/// a zero-batch sync still bumps `last_synced` and clears any stale
/// `last_error`) and updates the folders-table metadata. Caller passes
/// `final_last_uid` = batches.last().end_uid (or `plan.initial_last_uid` if
/// no batches ran).
pub fn finalize_header_sync(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    final_last_uid: u32,
    plan: &SelectedPlan,
) -> Result<(), AppError> {
    db::sync_state::finish(conn, plan.generation, final_last_uid, plan.uidvalidity)?;
    db::folders::update_sync_info(conn, account_id, folder, plan.uidvalidity, plan.uidnext)?;
    Ok(())
}

/// `synced` is the plan the headers were just fetched by, on the same session.
pub fn prepare_reconciliation(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    mode: SyncMode,
    synced: &SelectedPlan,
) -> Result<ReconciliationPlan, AppError> {
    let sync_state = db::sync_state::get(conn, account_id, folder)?.ok_or_else(|| {
        AppError::General("sync_state row missing during reconciliation".to_string())
    })?;

    let reconcile_flags = should_reconcile_flags(&sync_state, mode);
    let flag_uids = if reconcile_flags {
        match mode {
            SyncMode::Full => db::messages::get_uids_for_folder(conn, account_id, folder)?,
            SyncMode::Limited => db::messages::get_recent_uids_for_folder(
                conn,
                account_id,
                folder,
                LIMITED_FLAG_WINDOW,
            )?,
        }
    } else {
        Vec::new()
    };

    // Saving a revision replaces its UID. Other devices can retire drafts
    // without producing any new headers, so check existence on every tick.
    let is_drafts: bool = conn.query_row(
        &format!("SELECT {}", db::folders::is_draft_sql("?1", "?2")),
        rusqlite::params![account_id, folder],
        |row| row.get(0),
    )?;
    let reconcile_existence = is_drafts || matches!(mode, SyncMode::Full);
    let mut existence_uids = Vec::new();
    if reconcile_existence {
        existence_uids = db::messages::get_uids_for_folder(conn, account_id, folder)?;
        // A message past the last number the server gave out was never on it: it
        // was imported here. That it isn't there now is no reason to delete it.
        existence_uids.retain(|uid| *uid < synced.uidnext);
        if !is_drafts {
            existence_uids.sort_unstable_by(|a, b| b.cmp(a));
            existence_uids.truncate(FULL_EXISTENCE_WINDOW);
        }
    }

    Ok(ReconciliationPlan {
        generation: synced.generation,
        reconcile_flags,
        flag_uids,
        reconcile_existence,
        existence_uids,
    })
}

pub async fn fetch_reconciliation(
    session: &mut imap::ImapSession,
    plan: &ReconciliationPlan,
) -> Result<FetchedReconciliation, AppError> {
    let unseen_uids = match imap::search_unseen(session).await {
        Ok(uids) => Some(uids),
        Err(e) => {
            log::warn!("SEARCH UNSEEN failed (unread count will be stale): {e}");
            None
        }
    };

    let flags = if plan.reconcile_flags {
        if !plan.flag_uids.is_empty() {
            imap::fetch_flags(session, &plan.flag_uids).await?
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let existing_on_server = if plan.reconcile_existence {
        if !plan.existence_uids.is_empty() {
            imap::uid_search_range(session, &plan.existence_uids).await?
        } else {
            HashSet::new()
        }
    } else {
        HashSet::new()
    };

    Ok(FetchedReconciliation {
        unseen_uids,
        flags,
        existing_on_server,
    })
}

pub fn apply_reconciliation(
    conn: &Connection,
    account_id: &str,
    folder: &str,
    plan: &ReconciliationPlan,
    fetched: FetchedReconciliation,
) -> Result<(u32, u32), AppError> {
    // One transaction for the check and everything it allows.
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if !db::sync_state::is_current(conn, plan.generation)? {
        // The folder started again meanwhile: this is about its former mail.
        return Ok((0, 0));
    }
    if let Some(ref unseen_uids) = fetched.unseen_uids {
        db::folders::update_counts(conn, account_id, folder, unseen_uids.len() as i32)?;
    }

    let mut updated_count = 0u32;
    if plan.reconcile_flags {
        updated_count = db::messages::apply_server_flags(
            conn,
            account_id,
            folder,
            &fetched
                .flags
                .iter()
                .map(|item| (item.uid, item.is_read, item.is_flagged))
                .collect::<Vec<_>>(),
        )?;
        db::sync_state::mark_flags_reconciled(conn, account_id, folder)?;
    }

    let mut deleted_count = 0u32;
    if plan.reconcile_existence {
        let missing_uids: Vec<u32> = plan
            .existence_uids
            .iter()
            .copied()
            .filter(|uid| !fetched.existing_on_server.contains(uid))
            .collect();
        if !missing_uids.is_empty() {
            deleted_count = db::messages::delete_uids(conn, account_id, folder, &missing_uids)?;
        }
        db::sync_state::mark_existence_reconciled(conn, account_id, folder)?;
    }

    tx.commit()?;
    Ok((updated_count, deleted_count))
}

fn headers_to_insert_batch(
    headers: &[imap::ImapMessageHeader],
) -> Vec<(
    u32,
    Option<&str>,
    Option<&str>,
    Option<&str>,
    &str,
    Option<&str>,
    &str,
    Option<&str>,
    Option<&str>,
    Option<&str>,
    bool,
    bool,
    bool,
    i64,
    Option<&str>,
    Option<&str>,
    &str,
    &str,
)> {
    headers
        .iter()
        .map(|header| {
            (
                header.uid,
                header.subject.as_deref(),
                header.from_name.as_deref(),
                header.from_email.as_deref(),
                header.date.as_deref().unwrap_or(""),
                None::<&str>,
                "[]",
                header.message_id.as_deref(),
                header.in_reply_to.as_deref(),
                header.references.as_deref(),
                header.is_read,
                header.is_flagged,
                false,
                header.size as i64,
                header.list_unsubscribe.as_deref(),
                header.list_unsubscribe_post.as_deref(),
                header.to_list.as_str(),
                header.cc_list.as_str(),
            )
        })
        .collect()
}

fn should_reconcile_flags(state: &db::sync_state::SyncStateRow, mode: SyncMode) -> bool {
    match mode {
        SyncMode::Full => true,
        SyncMode::Limited => state
            .last_flags_reconciled_at
            .as_deref()
            .and_then(parse_sqlite_datetime)
            .map(|timestamp| {
                Utc::now() - timestamp
                    >= chrono::Duration::from_std(LIMITED_FLAG_RECONCILE_INTERVAL).unwrap()
            })
            .unwrap_or(true),
    }
}

fn parse_sqlite_datetime(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
                .ok()
                .map(|naive| DateTime::from_naive_utc_and_offset(naive, Utc))
        })
}

fn build_sync_plan(
    stored_uidvalidity: Option<u32>,
    stored_last_uid: u32,
    server_uidvalidity: u32,
    uidnext: u32,
) -> SyncPlan {
    let reset_required = match stored_uidvalidity {
        Some(stored) => stored != server_uidvalidity,
        None => stored_last_uid > 0, // Have cached msgs but no uidvalidity recorded → reset
    };

    let initial_last_uid = if reset_required {
        0
    } else {
        stored_last_uid.min(uidnext.saturating_sub(1))
    };

    let start_uid = initial_last_uid.saturating_add(1);
    let end_uid = uidnext.saturating_sub(1);
    let batches = build_fetch_batches(start_uid, end_uid, FETCH_BATCH_SIZE);

    SyncPlan {
        reset_required,
        initial_last_uid,
        batches,
    }
}

fn build_fetch_batches(start_uid: u32, end_uid: u32, batch_size: u32) -> Vec<(u32, u32)> {
    if end_uid < start_uid || batch_size == 0 {
        return Vec::new();
    }

    let mut batches = Vec::new();
    let mut current_start = start_uid;
    while current_start <= end_uid {
        let current_end = current_start
            .saturating_add(batch_size.saturating_sub(1))
            .min(end_uid);
        batches.push((current_start, current_end));
        if current_end == u32::MAX {
            break;
        }
        current_start = current_end.saturating_add(1);
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(conn: &Connection, account: &str, folder: &str, uidvalidity: u32, uidnext: u32) -> SelectedPlan {
        let stored = prepare_folder_sync(conn, account, folder).unwrap();
        SelectedPlan { uidvalidity, ..plan_for(&stored, uidvalidity, uidnext) }
    }

    /// A sync that found the folder as it is now and fetched `headers`.
    fn apply_header_batch(
        conn: &Connection,
        account: &str,
        folder: &str,
        headers: &[imap::ImapMessageHeader],
        end: u32,
        uidvalidity: u32,
    ) -> Result<(), AppError> {
        super::apply_header_batch(conn, account, folder, headers, end, &plan(conn, account, folder, uidvalidity, end + 1))
    }

    #[test]
    fn first_sync_after_seed_with_existing_messages_triggers_reset() {
        // When uidvalidity is unknown (None) but messages exist locally (last_uid > 0),
        // we must reset to re-validate against the server's uidvalidity
        let plan = build_sync_plan(None, 50, 1, 56);

        assert!(plan.reset_required);
        assert_eq!(plan.initial_last_uid, 0);
        assert_eq!(plan.batches, vec![(1, 55)]);
    }

    #[test]
    fn first_sync_fresh_folder_no_reset() {
        // When uidvalidity is unknown and no local messages exist, no reset needed
        let plan = build_sync_plan(None, 0, 1, 56);

        assert!(!plan.reset_required);
        assert_eq!(plan.initial_last_uid, 0);
        assert_eq!(plan.batches, vec![(1, 55)]);
    }

    #[test]
    fn unchanged_uidnext_fetches_nothing() {
        let plan = build_sync_plan(Some(1), 55, 1, 56);

        assert!(plan.batches.is_empty());
    }

    #[test]
    fn large_gap_is_fetched_in_full_batches() {
        let plan = build_sync_plan(Some(1), 100, 1, 356);

        assert_eq!(plan.batches, vec![(101, 350), (351, 355)]);
    }

    #[test]
    fn uidvalidity_mismatch_forces_reset_and_rebuild() {
        let plan = build_sync_plan(Some(9), 50, 10, 26);

        assert!(plan.reset_required);
        assert_eq!(plan.initial_last_uid, 0);
        assert_eq!(plan.batches, vec![(1, 25)]);
    }

    // -------- per-batch checkpointing tests --------

    fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch(
            "
            CREATE TABLE messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL,
                folder_name TEXT NOT NULL,
                uid INTEGER NOT NULL,
                message_id TEXT,
                in_reply_to TEXT,
                reference_ids TEXT,
                subject TEXT,
                from_name TEXT,
                from_email TEXT,
                to_list TEXT,
                cc_list TEXT,
                date TEXT NOT NULL,
                snippet TEXT,
                flags TEXT,
                is_read INTEGER NOT NULL DEFAULT 0,
                is_flagged INTEGER NOT NULL DEFAULT 0,
                has_attachments INTEGER NOT NULL DEFAULT 0,
                size_bytes INTEGER DEFAULT 0,
                list_unsubscribe TEXT,
                list_unsubscribe_post TEXT,
                thread_root_id TEXT,
                delivered_to TEXT,
                short_id TEXT,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                UNIQUE(account_id, folder_name, uid)
            );

            CREATE TABLE sync_state (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL,
                folder_name TEXT NOT NULL,
                last_uid INTEGER DEFAULT 0,
                uidvalidity INTEGER,
                last_synced TEXT,
                last_flags_reconciled_at TEXT,
                last_existence_reconciled_at TEXT,
                last_error TEXT,
                last_error_at TEXT,
                UNIQUE(account_id, folder_name)
            );

            CREATE TABLE folders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id TEXT NOT NULL,
                name TEXT NOT NULL,
                display_name TEXT,
                folder_type TEXT,
                delimiter TEXT,
                flags TEXT,
                total_count INTEGER DEFAULT 0,
                unread_count INTEGER DEFAULT 0,
                uidvalidity INTEGER,
                uidnext INTEGER,
                last_synced TEXT,
                UNIQUE(account_id, name)
            );
            ",
        )
        .expect("schema");

        conn.execute(
            "INSERT INTO folders (account_id, name) VALUES ('acc-1', 'INBOX')",
            [],
        )
        .unwrap();

        conn
    }

    /// The invariant that stops the NULL-category leak coming back.
    ///
    /// Classification used to be a separate call the caller made after
    /// `apply_header_batch`, and two of the three callers (`idle.rs`,
    /// `bin/helper.rs`) never made it — 11,943 inbox messages on the live
    /// mailbox ended up with `category = NULL`, which `COALESCE(category,
    /// 'primary')` shows in Primary. If someone hoists classification back out
    /// of the insert, this fails.
    #[test]
    fn a_message_cannot_be_inserted_without_being_classified() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('acct', 'chris@cxventures.io', 'gmail', 'imap.gmail.com', 'smtp.gmail.com')",
            [],
        )
        .unwrap();

        let mut promo = header(1, "50% off everything this weekend");
        promo.from_email = Some("newsletter@e.lululemon.com".to_string());
        promo.list_unsubscribe = Some("<https://example.com/u>".to_string());
        let plain = header(2, "Re: the contract");

        apply_header_batch(&conn, "acct", "INBOX", &[promo, plain], 2, 7).unwrap();

        let categories: Vec<Option<String>> = conn
            .prepare("SELECT category FROM messages WHERE account_id='acct' ORDER BY uid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(categories.len(), 2);
        for (uid, c) in categories.iter().enumerate() {
            assert!(c.is_some(), "uid {} was stored unclassified", uid + 1);
        }
        // And the List-Unsubscribe signal actually reached the classifier —
        // half the unclassified inbox carries it, and without it every bulk
        // sender lands in Primary.
        assert_eq!(categories[0].as_deref(), Some("promotions"));
    }

    #[test]
    fn reviewed_rule_runs_on_new_headers_and_undo_preserves_manual_moves() {
        use crate::db::rules::history;
        let mut c = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&c).unwrap();
        c.execute(
            "INSERT INTO accounts(id,email,provider,imap_host,smtp_host)
             VALUES('acct','me@example.org','imap','imap.example.org','smtp.example.org')",
            [],
        ).unwrap();

        c.execute(
            "INSERT INTO folders (account_id,name,folder_type) VALUES ('acct','INBOX','inbox')",
            [],
        ).unwrap();

        let recent = |uid| {
            let mut h = header(uid, "Project details");
            h.date = Some(chrono::Utc::now().to_rfc3339());
            h
        };
        apply_header_batch(&c, "acct", "INBOX", &[recent(1), recent(2), recent(3)], 3, 7).unwrap();
        for uid in 1..=3 {
            history::record_move(&c, "acct", "INBOX", uid, "social").unwrap();
        }
        let draft = history::Draft {
            pattern: history::overview(&c).unwrap().proposals.remove(0).pattern,
            skip_starred: true,
            skip_files: false,
        };
        let rule = history::activate(&mut c, &draft, None).unwrap();
        apply_header_batch(&c, "acct", "INBOX", &[recent(4)], 4, 7).unwrap();
        let source = |c: &Connection, uid: u32| c.query_row(
            "SELECT category_source FROM messages WHERE uid=?1", [uid], |r| r.get::<_, String>(0),
        ).unwrap();
        assert_eq!(source(&c, 4), format!("personal:{rule}"));
        assert_eq!(history::undo(&mut c, rule).unwrap(), 1);
        assert_eq!(source(&c, 1), "user");
        assert!(!source(&c, 4).starts_with("personal:"));
    }

    #[test]
    fn background_sync_reconciles_removed_drafts_even_without_new_headers() {
        let conn = Connection::open_in_memory().unwrap();
        db::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts(id,email,provider,imap_host,smtp_host)
             VALUES ('a','a@example.org','imap','imap.example.org','smtp.example.org');
             INSERT INTO folders(account_id,name,folder_type) VALUES
                ('a','Brouillons','drafts'), ('a','INBOX','inbox');",
        ).unwrap();
        for folder in ["INBOX", "Brouillons"] {
            apply_header_batch(&conn, "a", folder, &[header(1, "old"), header(2, "current")], 2, 9).unwrap();
            let plan = prepare_reconciliation(&conn, "a", folder, SyncMode::Limited, &plan(&conn, "a", folder, 9, 3)).unwrap();
            if folder == "INBOX" {
                assert!(!plan.reconcile_existence);
                continue;
            }
            assert_eq!(plan.existence_uids.len(), 2);
            let fetched = FetchedReconciliation {
                unseen_uids: None,
                flags: vec![],
                existing_on_server: HashSet::from([2]),
            };
            let (_, deleted) = apply_reconciliation(&conn, "a", folder, &plan, fetched).unwrap();
            assert_eq!(deleted, 1);
            assert_eq!(db::messages::get_uids_for_folder(&conn, "a", folder).unwrap(), [2]);
        }
    }

    /// v60: a synced header carrying `X-CXMail-Draft-Id` links the drafts
    /// row, and the pointer only ever moves forward within the generation —
    /// the sync may report the old and the new revision in either order.
    #[test]
    fn apply_header_batch_links_drafts_forward_only() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('acct', 'chris@cxventures.io', 'gmail', 'imap.gmail.com', 'smtp.gmail.com')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO folders (account_id, name, folder_type) VALUES ('acct', 'Drafts', 'drafts')", []).unwrap();
        let mut newer = header(12, "v2");
        newer.draft_id = Some("d1".into());
        newer.message_id = Some("<v2@cxmail.app>".into());
        let mut older = header(10, "v1");
        older.draft_id = Some("d1".into());
        let mut plain = header(11, "not a draft");
        plain.draft_id = None;

        apply_header_batch(&conn, "acct", "Drafts", &[newer], 12, 7).unwrap();
        // The OLD revision arriving afterwards must not regress the pointer.
        apply_header_batch(&conn, "acct", "Drafts", &[older, plain], 12, 7).unwrap();
        let row = crate::db::drafts::get(&conn, "d1").unwrap().unwrap();
        assert_eq!((row.current_uid, row.uidvalidity, row.folder_name.as_str()), (12, 7, "Drafts"));
        assert!(crate::db::drafts::find_by_uid(&conn, "acct", "Drafts", 11).unwrap().is_none());
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM drafts", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1, "a header without the id links nothing");
    }

    /// Anyone can write the header on a message they send, and Gmail keeps
    /// copies of drafts in All Mail and Trash. Neither may move the pointer.
    #[test]
    fn a_draft_id_outside_the_drafts_folder_links_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::initialize(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO accounts (id, email, provider, imap_host, smtp_host)
             VALUES ('acct', 'me@example.com', 'gmail', 'imap.example', 'smtp.example');",
        )
        .unwrap();
        let revision = |uid| {
            let mut h = header(uid, "v");
            h.draft_id = Some("d1".into());
            h
        };
        let at = |conn: &Connection| db::drafts::get(conn, "d1").unwrap().map(|d| (d.folder_name, d.current_uid));
        apply_header_batch(&conn, "acct", "INBOX", &[revision(900)], 900, 7).unwrap();
        assert_eq!(at(&conn), None);
        // Before the folder list has been read, the provider's name for it.
        apply_header_batch(&conn, "acct", "[Gmail]/Drafts", &[revision(12)], 12, 7).unwrap();
        assert_eq!(at(&conn), Some(("[Gmail]/Drafts".into(), 12)));
        conn.execute_batch(
            "INSERT INTO folders (account_id, name, folder_type) VALUES
               ('acct', '[Gmail]/Drafts', 'drafts'), ('acct', '[Gmail]/Trash', 'trash'), ('acct', 'INBOX', 'inbox');",
        )
        .unwrap();
        for folder in ["INBOX", "[Gmail]/Trash", "[Gmail]/All Mail"] {
            apply_header_batch(&conn, "acct", folder, &[revision(901)], 901, 7).unwrap();
            assert_eq!(at(&conn), Some(("[Gmail]/Drafts".into(), 12)), "{folder}");
        }
        apply_header_batch(&conn, "acct", "[Gmail]/Drafts", &[revision(13)], 13, 7).unwrap();
        assert_eq!(at(&conn), Some(("[Gmail]/Drafts".into(), 13)));
    }

    fn header(uid: u32, subject: &str) -> imap::ImapMessageHeader {
        imap::ImapMessageHeader {
            uid,
            subject: Some(subject.to_string()),
            from_name: None,
            from_email: Some("sender@example.com".to_string()),
            to_list: "[]".to_string(),
            cc_list: "[]".to_string(),
            date: Some("2026-03-31 12:00:00".to_string()),
            message_id: None,
            in_reply_to: None,
            references: None,
            flags: Vec::new(),
            size: 100,
            is_read: false,
            is_flagged: false,
            list_unsubscribe: None,
            list_unsubscribe_post: None,
            precedence: None,
            draft_id: None,
            delivered_to: None,
        }
    }

    fn read_sync_state(
        conn: &Connection,
    ) -> (u32, Option<u32>, Option<String>, Option<String>) {
        conn.query_row(
            "SELECT last_uid, uidvalidity, last_error, last_synced FROM sync_state
             WHERE account_id = 'acc-1' AND folder_name = 'INBOX'",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)? as u32,
                    row.get::<_, Option<u32>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .unwrap()
    }

    #[test]
    fn apply_header_batch_with_headers_advances_to_batch_end() {
        // Sparse batch: only UID 10 and 20 returned, but batch covered 1..=250.
        // Floor must move to 250 so the next sync skips the dead range.
        let conn = setup_db();
        let headers = vec![header(10, "ten"), header(20, "twenty")];

        apply_header_batch(&conn, "acc-1", "INBOX", &headers, 250, 7).unwrap();

        let (last_uid, uidvalidity, _, _) = read_sync_state(&conn);
        assert_eq!(last_uid, 250);
        assert_eq!(uidvalidity, Some(7));
    }

    #[test]
    fn apply_header_batch_empty_advances_to_batch_end() {
        let conn = setup_db();

        apply_header_batch(&conn, "acc-1", "INBOX", &[], 50, 7).unwrap();

        let (last_uid, uidvalidity, _, _) = read_sync_state(&conn);
        assert_eq!(last_uid, 50);
        assert_eq!(uidvalidity, Some(7));
    }

    #[test]
    fn apply_header_batch_inserts_or_ignores() {
        let conn = setup_db();
        // Pre-insert UID=10 with subject "orig"
        let preexisting = vec![header(10, "orig")];
        apply_header_batch(&conn, "acc-1", "INBOX", &preexisting, 10, 7).unwrap();

        // Re-insert UID=10 with subject "new" — should NOT clobber
        let updated = vec![header(10, "new")];
        apply_header_batch(&conn, "acc-1", "INBOX", &updated, 11, 7).unwrap();

        let stored: String = conn
            .query_row(
                "SELECT subject FROM messages WHERE account_id = 'acc-1'
                 AND folder_name = 'INBOX' AND uid = 10",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, "orig");
    }

    #[test]
    fn apply_header_batch_clears_last_error() {
        let conn = setup_db();
        // Pre-set last_error
        db::sync_state::record_error(&conn, "acc-1", "INBOX", "Timed out").unwrap();
        let (_, _, before, _) = read_sync_state(&conn);
        assert_eq!(before.as_deref(), Some("Timed out"));

        apply_header_batch(&conn, "acc-1", "INBOX", &[header(1, "x")], 100, 7).unwrap();

        let (_, _, after, _) = read_sync_state(&conn);
        assert_eq!(after, None);
    }

    #[test]
    fn finalize_header_sync_clears_last_error_with_zero_batches() {
        let conn = setup_db();
        db::sync_state::record_error(&conn, "acc-1", "INBOX", "Timed out").unwrap();

        finalize_header_sync(&conn, "acc-1", "INBOX", 42, &plan(&conn, "acc-1", "INBOX", 7, 43)).unwrap();

        let (last_uid, uidvalidity, last_error, last_synced) = read_sync_state(&conn);
        assert_eq!(last_uid, 42);
        assert_eq!(uidvalidity, Some(7));
        assert_eq!(last_error, None);
        assert!(last_synced.is_some());

        // folders.uidvalidity / uidnext also updated
        let (fv, fn_): (Option<u32>, Option<u32>) = conn
            .query_row(
                "SELECT uidvalidity, uidnext FROM folders WHERE account_id = 'acc-1' AND name = 'INBOX'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(fv, Some(7));
        assert_eq!(fn_, Some(43));
    }
}

#[cfg(test)]
#[path = "sync_replaced_tests.rs"]
mod replaced_tests;

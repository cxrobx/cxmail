//! Agent-proposed scheduled sends (`specs/scheduled-send-proposals.md`).
//!
//! An agent may line drafts up for a send time; only a person can make them
//! go. Two halves, deliberately split:
//!
//! - [`propose`] (the MCP tool `propose_scheduled_send`) fetches each draft
//!   fresh from IMAP and snapshots it — every To/Cc/Bcc, subject, a body hash
//!   and the SHA-256 of the stored draft — into `send_proposals`. It schedules
//!   nothing.
//! - [`approve`] is reached only from the desktop's Tauri IPC and CXMail
//!   Remote's signed-helper subcommands, never from the MCP tool list. The
//!   approver must echo the proposal's `proposal_sha256` (the exact set they
//!   were shown). Each draft is fetched again; one whose bytes changed since
//!   the snapshot is refused as `stale`, never scheduled in its changed form.
//!   Approved items go through `email::scheduling::schedule_outgoing`, the same
//!   writer the compose window's Schedule Send uses, and fire from the app's
//!   loop via `db::scheduled::list_due`.
//!
//! Default-deny: a proposal expires at its send time or 48 hours after it was
//! made, whichever is first, and an expired proposal cannot be approved.

use crate::remote_send;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use cxmail_core::error::AppError;
use cxmail_db::db;
use cxmail_db::db::send_proposals::{NewItem, NewProposal, Proposal, Recipient};
use cxmail_email::email::{parser, scheduling};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_DRAFTS: usize = 50;
pub const APPROVAL_WINDOW_HOURS: i64 = 48;
const MIN_LEAD_SECONDS: i64 = 120;
const MAX_LEAD_DAYS: i64 = 366;
/// The whole email is snapshotted so the reviewer reads every word before
/// approving. Proposals made before 2026-12-06 kept only 600 characters;
/// [`with_live_bodies`] fills those in from the live draft.
const BODY_CHARS: usize = 100_000;
const LEGACY_PREVIEW_CHARS: usize = 600;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct DraftRef {
    pub folder: String,
    pub uid: u32,
}

/// Who approved or rejected. There is deliberately no MCP variant.
#[derive(Debug, Clone, Copy)]
pub enum Surface {
    Desktop,
    Remote,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Desktop => "desktop",
            Surface::Remote => "remote",
        }
    }
}

/// One draft as fetched from IMAP, parsed once.
pub struct FetchedDraft {
    pub raw_digest: String,
    pub parsed: parser::ParsedMessage,
    pub blocked: Option<String>,
    pub attachments: Vec<String>,
}

impl FetchedDraft {
    pub fn from_raw(raw: &[u8]) -> Result<Self, AppError> {
        // Gotcha #9: the parser can panic on hostile HTML.
        let parsed = std::panic::catch_unwind(|| parser::parse_message_without_attachment_text(raw))
            .map_err(|_| AppError::Parse("The draft could not be parsed.".into()))?;
        let blocked = remote_send::blocked_reason(&parsed)
            .or_else(|| parser::reviewed_draft_mime(raw).err().map(str::to_owned));
        Ok(Self {
            raw_digest: remote_send::digest(raw),
            attachments: parser::draft_attachment_names(raw),
            parsed,
            blocked,
        })
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn recipients(list: &[parser::EmailAddress]) -> Vec<Recipient> {
    list.iter()
        .map(|a| Recipient { name: a.name.clone(), email: a.email.clone() })
        .collect()
}

fn body_sha256(p: &parser::ParsedMessage) -> String {
    let mut buf = Vec::new();
    buf.extend_from_slice(p.html_body.as_deref().unwrap_or("").as_bytes());
    buf.push(0);
    buf.extend_from_slice(p.plain_text.as_deref().unwrap_or("").as_bytes());
    sha256_hex(&buf)
}

/// What the reviewer reads: the whole email, signature and quoted tail
/// included, with its paragraph and line breaks. The shared
/// `html_to_plain_text` flattens to one line (it is built for snippets), so
/// block ends are marked as newlines first and source whitespace is folded.
fn review_text(p: &parser::ParsedMessage) -> String {
    use std::sync::OnceLock;
    static PARA: OnceLock<regex::Regex> = OnceLock::new();
    static LINE: OnceLock<regex::Regex> = OnceLock::new();
    let text = match p.html_body.as_deref() {
        Some(html) => {
            let html = html.replace(['\r', '\n'], " ");
            let para = PARA.get_or_init(|| {
                regex::Regex::new(r"(?i)</(?:p|h[1-6]|blockquote|table|ul|ol)\s*>").expect("paragraph ends")
            });
            let line = LINE.get_or_init(|| {
                regex::Regex::new(r"(?i)<br\s*/?>|</(?:div|li|tr)\s*>").expect("line ends")
            });
            let html = para.replace_all(&html, "\n\n");
            let html = line.replace_all(&html, "\n");
            cxmail_core::mail::text::html_to_plain_text(&html)
        }
        None => p.plain_text.clone().unwrap_or_default().replace("\r\n", "\n"),
    };
    let mut out = String::new();
    let mut blank = 0;
    for raw in text.split('\n') {
        let line = raw.split(|c: char| c.is_whitespace()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(&line);
    }
    out.chars().take(BODY_CHARS).collect()
}

fn fmt_utc(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Parse an ISO-8601 time that carries its own offset ("2026-12-07T09:00:00-05:00"
/// or "...Z") and return it as UTC (`...Z`, the storage form the Scheduled view
/// parses). Refuses a bare local time: "9am" is ambiguous without a zone.
pub fn normalize_send_at(input: &str, now: DateTime<Utc>) -> Result<DateTime<Utc>, AppError> {
    let t = DateTime::parse_from_rfc3339(input.trim())
        .map_err(|_| {
            AppError::General(format!(
                "send_at {input:?} must be ISO-8601 with an offset, e.g. 2026-12-07T09:00:00-05:00"
            ))
        })?
        .with_timezone(&Utc);
    if t < now + Duration::seconds(MIN_LEAD_SECONDS) {
        return Err(AppError::General(
            "send_at must be at least two minutes from now.".into(),
        ));
    }
    if t > now + Duration::days(MAX_LEAD_DAYS) {
        return Err(AppError::General("send_at must be within the next year.".into()));
    }
    Ok(t)
}

/// SHA-256 over what the approver is agreeing to: account, send time and each
/// draft's exact stored bytes (by digest), in order.
pub fn proposal_digest(account_id: &str, send_at: &str, items: &[(String, u32, String)]) -> String {
    let mut s = format!("cxmail-send-proposal-v1\n{account_id}\n{send_at}\n");
    for (folder, uid, digest) in items {
        s.push_str(&format!("{folder}\t{uid}\t{digest}\n"));
    }
    sha256_hex(s.as_bytes())
}

/// Snapshot already-fetched drafts into a pending proposal. All-or-nothing:
/// any draft that is missing, unsendable, carries attachments, sends from an
/// address the account can't use, or repeats, refuses the whole proposal.
pub fn propose_with_drafts(
    conn: &mut Connection,
    account_id: &str,
    send_at: DateTime<Utc>,
    drafts: Vec<(DraftRef, Result<FetchedDraft, AppError>)>,
    note: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Proposal, AppError> {
    if drafts.is_empty() || drafts.len() > MAX_DRAFTS {
        return Err(AppError::General(format!("Propose between 1 and {MAX_DRAFTS} drafts.")));
    }
    let account = db::accounts::get_by_id(conn, account_id)?
        .ok_or_else(|| AppError::NotFound("Account not found".into()))?;
    let addresses = db::identities::send_as_addresses(
        conn,
        &account.id,
        &account.email,
        account.display_name.as_deref(),
    )?;

    let mut problems = Vec::new();
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (r, fetched) in drafts {
        let label = format!("{}#{}", r.folder, r.uid);
        if !seen.insert((r.folder.clone(), r.uid)) {
            problems.push(format!("{label}: listed twice"));
            continue;
        }
        let f = match fetched {
            Ok(f) => f,
            Err(e) => {
                problems.push(format!("{label}: {e}"));
                continue;
            }
        };
        if let Some(why) = &f.blocked {
            problems.push(format!("{label}: {why}"));
            continue;
        }
        if !f.attachments.is_empty() {
            problems.push(format!(
                "{label}: has attachments ({}); scheduled sends don't carry them yet, so schedule it from the compose window",
                f.attachments.join(", ")
            ));
            continue;
        }
        if db::identities::resolve_send_as(&addresses, Some(&f.parsed.from_email)).is_err() {
            problems.push(format!("{label}: From {} is not an address this account can send as", f.parsed.from_email));
            continue;
        }
        let p = &f.parsed;
        let preview = review_text(p);
        items.push(NewItem {
            folder: r.folder,
            uid: r.uid,
            draft_digest: f.raw_digest.clone(),
            from_email: p.from_email.clone(),
            from_name: p.from_name.clone(),
            to: recipients(&p.to_list),
            cc: recipients(&p.cc_list),
            bcc: recipients(&p.bcc_list),
            subject: p.subject.clone().unwrap_or_default(),
            body_preview: preview,
            body_sha256: body_sha256(p),
        });
    }
    if !problems.is_empty() {
        return Err(AppError::General(format!(
            "Nothing was proposed. Fix these drafts and propose again:\n- {}",
            problems.join("\n- ")
        )));
    }

    let send_at_s = fmt_utc(send_at);
    let expires = std::cmp::min(send_at, now + Duration::hours(APPROVAL_WINDOW_HOURS));
    let digest = proposal_digest(
        account_id,
        &send_at_s,
        &items.iter().map(|i| (i.folder.clone(), i.uid, i.draft_digest.clone())).collect::<Vec<_>>(),
    );
    let id = uuid::Uuid::new_v4().to_string();
    db::send_proposals::insert(
        conn,
        &NewProposal {
            id: &id,
            account_id,
            send_at: &send_at_s,
            proposal_sha256: &digest,
            proposed_by: "mcp",
            note,
            created_at: &fmt_utc(now),
            expires_at: &fmt_utc(expires),
            items: &items,
        },
    )?;
    db::send_proposals::get(conn, &id)?
        .ok_or_else(|| AppError::General("proposal vanished after insert".into()))
}

/// The MCP tool's path: validate the time, fetch every draft, snapshot.
pub async fn propose(
    db_path: &str,
    account_id: &str,
    drafts: Vec<DraftRef>,
    send_at: &str,
    note: Option<&str>,
) -> Result<Proposal, AppError> {
    let now = Utc::now();
    let when = normalize_send_at(send_at, now)?;
    if drafts.is_empty() || drafts.len() > MAX_DRAFTS {
        return Err(AppError::General(format!("Propose between 1 and {MAX_DRAFTS} drafts.")));
    }
    let refs: Vec<(String, u32)> = drafts.iter().map(|d| (d.folder.clone(), d.uid)).collect();
    let raws = remote_send::fetch_drafts_raw(db_path, account_id, &refs).await?;
    let fetched = drafts
        .into_iter()
        .zip(raws)
        .map(|(r, raw)| (r, raw.and_then(|b| FetchedDraft::from_raw(&b))))
        .collect();
    let mut conn = open_db(db_path)?;
    propose_with_drafts(&mut conn, account_id, when, fetched, note, Utc::now())
}

fn open_db(db_path: &str) -> Result<Connection, AppError> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(conn)
}

#[derive(Debug, Serialize)]
pub struct ApprovalOutcome {
    pub proposal: Proposal,
    pub scheduled: usize,
    pub stale: usize,
    pub rejected: usize,
    pub failed: usize,
}

/// Refusals that need no IMAP: unknown, decided, expired, wrong digest, or a
/// rejected position that isn't in the proposal.
pub fn check_approvable(
    conn: &Connection,
    id: &str,
    confirm_sha256: &str,
    reject_positions: &[i64],
) -> Result<Proposal, AppError> {
    let p = db::send_proposals::get(conn, id)?
        .ok_or_else(|| AppError::NotFound("Send proposal not found".into()))?;
    if p.status != "pending" {
        return Err(AppError::General(format!(
            "This proposal is {} and can no longer be approved.",
            p.status
        )));
    }
    if p.proposal_sha256 != confirm_sha256.trim().to_ascii_lowercase() {
        return Err(AppError::General(
            "The proposal you approved does not match the stored one. Reopen it and review again.".into(),
        ));
    }
    if let Some(bad) = reject_positions.iter().find(|r| !p.items.iter().any(|i| i.position == **r)) {
        return Err(AppError::General(format!("Item {bad} is not part of this proposal.")));
    }
    Ok(p)
}

/// The decision, given each kept item's fresh fetch. The ONLY function that
/// turns a proposal into `scheduled_emails` rows; its callers are the desktop
/// IPC command and the Remote helper subcommand, both human surfaces.
fn approve_with_drafts(
    conn: &mut Connection,
    companion: Option<&Connection>,
    id: &str,
    confirm_sha256: &str,
    reject_positions: &[i64],
    fetched: Vec<(i64, Result<FetchedDraft, AppError>)>,
    surface: Surface,
) -> Result<ApprovalOutcome, AppError> {
    let p = check_approvable(conn, id, confirm_sha256, reject_positions)?;
    let account = db::accounts::get_by_id(conn, &p.account_id)?
        .ok_or_else(|| AppError::NotFound("Account not found".into()))?;
    let addresses = db::identities::send_as_addresses(
        conn,
        &account.id,
        &account.email,
        account.display_name.as_deref(),
    )?;
    let mut fetched: std::collections::HashMap<i64, Result<FetchedDraft, AppError>> =
        fetched.into_iter().collect();

    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if !db::send_proposals::claim_for_approval(&tx, id, surface.as_str())? {
        return Err(AppError::General(
            "This proposal was already decided or has expired. Nothing was scheduled.".into(),
        ));
    }
    let (mut scheduled, mut stale, mut rejected, mut failed) = (0, 0, 0, 0);
    for item in &p.items {
        if reject_positions.contains(&item.position) {
            db::send_proposals::set_item_outcome(&tx, id, item.position, "rejected", None, None)?;
            rejected += 1;
            continue;
        }
        let f = match fetched.remove(&item.position) {
            Some(Ok(f)) => f,
            Some(Err(e)) => {
                db::send_proposals::set_item_outcome(&tx, id, item.position, "stale", None, Some(&e.to_string()))?;
                stale += 1;
                continue;
            }
            None => {
                db::send_proposals::set_item_outcome(&tx, id, item.position, "stale", None, Some("The draft could not be re-read."))?;
                stale += 1;
                continue;
            }
        };
        // The digest covers every byte; the field comparison is belt and
        // braces so a recipient or subject change can never slip through.
        let same = f.raw_digest == item.draft_digest
            && recipients(&f.parsed.to_list) == item.to
            && recipients(&f.parsed.cc_list) == item.cc
            && recipients(&f.parsed.bcc_list) == item.bcc
            && f.parsed.subject.clone().unwrap_or_default() == item.subject
            && body_sha256(&f.parsed) == item.body_sha256;
        if !same {
            db::send_proposals::set_item_outcome(
                &tx, id, item.position, "stale", None,
                Some("The draft changed after it was proposed. Not scheduled: propose it again."),
            )?;
            stale += 1;
            continue;
        }
        let outgoing = db::identities::resolve_send_as(&addresses, Some(&f.parsed.from_email))
            .map_err(|e| e.to_string())
            .and_then(|from| remote_send::outgoing_from_draft(&f.parsed, &from));
        let email = match outgoing {
            Ok(e) if f.blocked.is_none() && f.attachments.is_empty() => e,
            Ok(_) => {
                let why = f.blocked.clone().unwrap_or_else(|| "The draft now has attachments.".into());
                db::send_proposals::set_item_outcome(&tx, id, item.position, "failed", None, Some(&why))?;
                failed += 1;
                continue;
            }
            Err(why) => {
                db::send_proposals::set_item_outcome(&tx, id, item.position, "failed", None, Some(&why))?;
                failed += 1;
                continue;
            }
        };
        let source = crate::outbox::proposal_source(&tx, &p.account_id, item)?;
        if crate::outbox::already_owned(&tx, companion, &p.account_id, item, source.as_ref())? {
            db::send_proposals::set_item_outcome(
                &tx, id, item.position, "failed", None,
                Some("This exact draft already has a delivery. Check Outbox and Sent."),
            )?;
            failed += 1;
            continue;
        }
        let res = scheduling::schedule_outgoing(&tx, &p.account_id, email, &p.send_at, source.as_ref())?;
        db::send_proposals::set_item_outcome(&tx, id, item.position, "scheduled", Some(res.id), None)?;
        scheduled += 1;
    }
    tx.commit()?;
    let proposal = db::send_proposals::get(conn, id)?
        .ok_or_else(|| AppError::General("proposal vanished".into()))?;
    Ok(ApprovalOutcome { proposal, scheduled, stale, rejected, failed })
}

/// Desktop / Remote approval: cheap refusals first, then re-fetch every kept
/// draft (no DB connection held across the IMAP await), then decide.
pub async fn approve(
    db_path: &str,
    id: &str,
    confirm_sha256: &str,
    reject_positions: &[i64],
    surface: Surface,
) -> Result<ApprovalOutcome, AppError> {
    let p = {
        let conn = open_db(db_path)?;
        check_approvable(&conn, id, confirm_sha256, reject_positions)?
    };
    let kept: Vec<_> = p.items.iter().filter(|i| !reject_positions.contains(&i.position)).collect();
    let _guard = crate::outbox::ownership_guard(db_path)?;
    let fetched = if kept.is_empty() {
        Vec::new()
    } else {
        let refs: Vec<(String, u32)> = kept.iter().map(|i| (i.folder.clone(), i.uid)).collect();
        let raws = remote_send::fetch_drafts_raw(db_path, &p.account_id, &refs).await?;
        kept.iter()
            .zip(raws)
            .map(|(i, raw)| (i.position, raw.and_then(|b| FetchedDraft::from_raw(&b))))
            .collect()
    };
    let mut conn = open_db(db_path)?;
    let companion = crate::outbox::companion(db_path)?;
    approve_with_drafts(&mut conn, companion.as_ref(), id, confirm_sha256, reject_positions, fetched, surface)
}

pub fn reject(db_path: &str, id: &str, surface: Surface) -> Result<Proposal, AppError> {
    let conn = open_db(db_path)?;
    db::send_proposals::reject(&conn, id, surface.as_str())?;
    db::send_proposals::get(&conn, id)?.ok_or_else(|| AppError::NotFound("Send proposal not found".into()))
}

/// An agent's own undo: withdraw a pending proposal an agent made, e.g. one it
/// has just replaced. It can only stop sends: it writes the same `rejected`
/// state a person's Reject does, with `decided_by` left NULL. The column's
/// CHECK (schema v73) admits only desktop / remote / expiry, and every person
/// and expiry decision sets one of those, so `rejected` + NULL means withdrawn
/// by an agent without a table rebuild. Approving stays out of the MCP's reach.
pub fn withdraw(db_path: &str, id: &str) -> Result<Proposal, AppError> {
    let conn = open_db(db_path)?;
    let p = db::send_proposals::get(&conn, id)?
        .ok_or_else(|| AppError::NotFound("Send proposal not found".into()))?;
    if p.proposed_by != "mcp" {
        return Err(AppError::General("Only a proposal an agent made can be withdrawn by an agent.".into()));
    }
    db::send_proposals::withdraw(&conn, id)?;
    db::send_proposals::get(&conn, id)?.ok_or_else(|| AppError::NotFound("Send proposal not found".into()))
}

pub fn list(db_path: &str, status: Option<&str>) -> Result<Vec<Proposal>, AppError> {
    let conn = open_db(db_path)?;
    db::send_proposals::list(&conn, status)
}

pub fn detail(db_path: &str, id: &str) -> Result<Proposal, AppError> {
    let conn = open_db(db_path)?;
    db::send_proposals::get(&conn, id)?.ok_or_else(|| AppError::NotFound("Send proposal not found".into()))
}

/// The review read for a pending proposal: re-fetch each undecided draft and
/// compare its bytes with the snapshot. A match may show the draft's full text
/// in place of a legacy 600-character preview (same bytes, so it is exactly
/// what approving sends). A mismatch is flagged `draft_changed`, because
/// approval will refuse that item as stale. If the mail server can't be
/// reached the snapshot is returned unchanged: this read never blocks review.
pub async fn with_live_bodies(db_path: &str, mut p: Proposal) -> Proposal {
    if p.status != "pending" {
        return p;
    }
    let open: Vec<usize> = (0..p.items.len()).filter(|&n| p.items[n].status == "pending").collect();
    if open.is_empty() {
        return p;
    }
    let refs: Vec<(String, u32)> = open.iter().map(|&n| (p.items[n].folder.clone(), p.items[n].uid)).collect();
    let raws = match remote_send::fetch_drafts_raw(db_path, &p.account_id, &refs).await {
        Ok(r) => r,
        Err(e) => {
            log::warn!("send proposal {}: live drafts unavailable, showing snapshot: {e}", p.id);
            return p;
        }
    };
    for (n, raw) in open.into_iter().zip(raws) {
        let item = &mut p.items[n];
        match raw.and_then(|b| FetchedDraft::from_raw(&b)) {
            Ok(f) if f.raw_digest == item.draft_digest => {
                let full = review_text(&f.parsed);
                if item.body_preview.chars().count() >= LEGACY_PREVIEW_CHARS
                    && full.chars().count() > item.body_preview.chars().count()
                {
                    item.body_preview = full;
                }
            }
            Ok(_) => item.draft_changed = true,
            // Gone or unreadable: approval reports it stale with the reason.
            Err(_) => item.draft_changed = true,
        }
    }
    p
}

/// Every pending proposal, each with [`with_live_bodies`] applied.
pub async fn list_pending_live(db_path: &str) -> Result<Vec<Proposal>, AppError> {
    let mut out = Vec::new();
    for p in list(db_path, Some("pending"))? {
        out.push(with_live_bodies(db_path, p).await);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(to: &str, subject: &str, body: &str) -> String {
        format!(
            "From: Me <me@example.com>\r\nTo: {to}\r\nCc: cc@example.org\r\nBcc: secret@example.org\r\nSubject: {subject}\r\nMessage-ID: <{}@cxmail.app>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>{body}</p>\r\n",
            uuid::Uuid::new_v4()
        )
    }

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::schema::initialize(&conn).unwrap();
        conn.execute(
            "INSERT INTO accounts (id, email, display_name, provider, imap_host, smtp_host)
             VALUES ('a', 'me@example.com', 'Me', 'gmail', 'imap.example.com', 'smtp.example.com')",
            [],
        )
        .unwrap();
        conn
    }

    fn scheduled_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM scheduled_emails", [], |r| r.get(0)).unwrap()
    }

    fn fd(raw: &str) -> Result<FetchedDraft, AppError> {
        FetchedDraft::from_raw(raw.as_bytes())
    }

    fn r(uid: u32) -> DraftRef {
        DraftRef { folder: "[Gmail]/Drafts".into(), uid }
    }

    /// Propose three drafts for Monday 9am ET.
    fn proposed(conn: &mut Connection, raws: &[String]) -> Proposal {
        let now = Utc::now();
        let send_at = now + Duration::days(2);
        propose_with_drafts(
            conn,
            "a",
            send_at,
            raws.iter().enumerate().map(|(i, raw)| (r(100 + i as u32), fd(raw))).collect(),
            None,
            now,
        )
        .unwrap()
    }

    fn raws() -> Vec<String> {
        vec![
            draft("Ann <ann@example.org>", "PocketBuddy intro", "one"),
            draft("bob@example.org", "PocketBuddy intro", "two"),
            draft("cat@example.org, dee@example.org", "PocketBuddy intro", "three"),
        ]
    }

    #[test]
    fn send_at_needs_an_offset_and_a_future_time() {
        let now = Utc::now();
        assert!(normalize_send_at("2026-12-07T09:00:00", now).is_err(), "no offset");
        assert!(normalize_send_at(&fmt_utc(now - Duration::hours(1)), now).is_err(), "past");
        assert!(normalize_send_at(&fmt_utc(now + Duration::days(400)), now).is_err(), "too far");
        let t = now + Duration::days(2);
        let with_offset = t.with_timezone(&chrono::FixedOffset::west_opt(5 * 3600).unwrap()).to_rfc3339();
        let got = normalize_send_at(&with_offset, now).unwrap();
        assert_eq!(got.timestamp(), t.timestamp());
        assert!(fmt_utc(got).ends_with('Z'));
    }

    #[test]
    fn propose_snapshots_every_recipient_and_schedules_nothing() {
        let mut c = conn();
        let p = proposed(&mut c, &raws());
        assert_eq!(p.status, "pending");
        assert_eq!(p.items.len(), 3);
        assert_eq!(p.items[2].to.len(), 2);
        assert_eq!(p.items[0].cc[0].email, "cc@example.org");
        assert_eq!(p.items[0].bcc[0].email, "secret@example.org");
        assert_eq!(scheduled_count(&c), 0, "a proposal must never schedule");
        // Expires at the earlier of send time and 48h.
        let exp = DateTime::parse_from_rfc3339(&p.expires_at).unwrap();
        let send = DateTime::parse_from_rfc3339(&p.send_at).unwrap();
        assert!(exp <= send);
    }

    #[test]
    fn propose_keeps_the_whole_email_for_review() {
        // Proposals used to keep 600 characters, so the reviewer approved
        // emails they could not finish reading (2026-12-06).
        let long = format!("{} the last line", "word ".repeat(400));
        let mut c = conn();
        let p = proposed(&mut c, &[draft("ann@example.org", "Long", &long)]);
        let body = &p.items[0].body_preview;
        assert!(body.chars().count() > 2000, "got {} chars", body.chars().count());
        assert!(body.ends_with("the last line"), "tail missing: …{}", &body[body.len() - 40..]);
        assert!(!p.items[0].draft_changed);
    }

    #[test]
    fn an_agent_can_withdraw_its_proposal_but_never_a_decided_one() {
        let dir = std::env::temp_dir().join(format!("cxmail-withdraw-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let db_path = path.to_str().unwrap();
        let mut c = Connection::open(&path).unwrap();
        db::schema::initialize(&c).unwrap();
        c.execute(
            "INSERT INTO accounts (id, email, display_name, provider, imap_host, smtp_host)
             VALUES ('a', 'me@example.com', 'Me', 'gmail', 'imap.example.com', 'smtp.example.com')",
            [],
        )
        .unwrap();
        let p = proposed(&mut c, &raws());
        let w = withdraw(db_path, &p.id).unwrap();
        assert_eq!(w.status, "rejected");
        assert_eq!(w.decided_by, None, "withdrawn = rejected with no person or expiry recorded");
        assert!(w.decided_at.is_some());
        assert!(w.items.iter().all(|i| i.status == "rejected"));
        assert_eq!(scheduled_count(&c), 0);
        // Withdrawing is not a second chance at anything: a decided proposal stays decided.
        assert!(withdraw(db_path, &p.id).is_err());
        assert!(withdraw(db_path, "00000000-0000-4000-8000-000000000000").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn review_text_keeps_paragraphs_and_line_breaks() {
        let raw = draft(
            "ann@example.org",
            "Breaks",
            "Hi Ann,</p>\r\n<p>First   paragraph\r\n wraps here.</p><p>Thanks,<br>Chris<br/>PocketBuddy",
        );
        let mut c = conn();
        let p = proposed(&mut c, &[raw]);
        assert_eq!(
            p.items[0].body_preview,
            "Hi Ann,\n\nFirst paragraph wraps here.\n\nThanks,\nChris\nPocketBuddy"
        );
    }

    #[test]
    fn propose_is_all_or_nothing() {
        let mut c = conn();
        let now = Utc::now();
        let with_attachment = "From: me@example.com\r\nTo: x@example.org\r\nSubject: s\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=q.pdf\r\n\r\nJVBERi0x\r\n--b--\r\n";
        let err = propose_with_drafts(
            &mut c,
            "a",
            now + Duration::days(1),
            vec![
                (r(1), fd(&raws()[0])),
                (r(2), Err(AppError::NotFound("gone".into()))),
                (r(3), fd(with_attachment)),
                (r(1), fd(&raws()[0])),
                (r(4), fd(&draft("x@example.org", "s", "b").replace("me@example.com", "stranger@evil.example"))),
            ],
            None,
            now,
        )
        .unwrap_err()
        .to_string();
        for needle in ["#2: ", "has attachments", "listed twice", "not an address this account can send as"] {
            assert!(err.contains(needle), "{needle:?} missing from {err}");
        }
        let n: i64 = c.query_row("SELECT COUNT(*) FROM send_proposals", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn approve_writes_scheduled_rows_at_the_proposed_time() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        let fetched = raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        let out = approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[], fetched, Surface::Desktop).unwrap();
        assert_eq!((out.scheduled, out.stale, out.rejected, out.failed), (3, 0, 0, 0));
        assert_eq!(out.proposal.status, "approved");
        assert_eq!(out.proposal.decided_by.as_deref(), Some("desktop"));
        assert_eq!(scheduled_count(&c), 3);
        let rows = db::scheduled::list_pending(&c).unwrap();
        for row in &rows {
            assert_eq!(row.send_at, p.send_at);
            let e: cxmail_email::email::smtp::OutgoingEmail = serde_json::from_str(&row.email_json).unwrap();
            assert_eq!(e.bcc[0].email, "secret@example.org", "Bcc survives into the scheduled row");
        }
        // Each item points at its row.
        assert!(out.proposal.items.iter().all(|i| i.scheduled_email_id.is_some()));
        // Single use.
        let again = raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        assert!(approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[], again, Surface::Remote).is_err());
        assert_eq!(scheduled_count(&c), 3);
    }

    #[test]
    fn desktop_and_proposal_share_the_exact_draft_when_sync_lags() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        for item in &p.items {
            db::drafts::link(&c, &format!("draft-{}",item.position), "a", &item.folder, 44, item.uid, None).unwrap();
        }
        let source = crate::outbox::proposal_source(&c, "a", &p.items[0]).unwrap().unwrap();
        let saved = serde_json::json!({"source_draft":source}).to_string();
        db::scheduled::hold(&c, "a", &saved, 10).unwrap();
        let fetch = raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        let out = approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[], fetch, Surface::Desktop).unwrap();
        assert_eq!((out.scheduled,out.failed),(2,1));
        let item = &out.proposal.items[1];
        let id = item.scheduled_email_id.unwrap();
        c.execute("UPDATE scheduled_emails SET status='sent' WHERE id=?1", [id]).unwrap();
        let mut draft = crate::outbox::proposal_source(&c, "a", item).unwrap().unwrap();
        assert!(crate::outbox::validate_source(&c,None,"a",&mut draft).is_err());
    }

    #[test]
    fn duplicate_proposals_do_not_copy_remote_or_desktop_schedules() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        let phone = Connection::open_in_memory().unwrap();
        phone.execute_batch("CREATE TABLE sends(account,folder,uid,digest,status)").unwrap();
        let item = &p.items[0];
        phone.execute("INSERT INTO sends VALUES('a',?1,?2,?3,'pending')",
            rusqlite::params![item.folder,item.uid,item.draft_digest]).unwrap();
        let fetch = || raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        let out = approve_with_drafts(&mut c, Some(&phone), &p.id, &p.proposal_sha256, &[], fetch(), Surface::Desktop).unwrap();
        assert_eq!((out.scheduled,out.failed),(2,1));
        let q = proposed(&mut c, &raws);
        let again = approve_with_drafts(&mut c, Some(&phone), &q.id, &q.proposal_sha256, &[], fetch(), Surface::Remote).unwrap();
        assert_eq!((again.scheduled,again.failed),(0,3));
        assert_eq!(scheduled_count(&c),2);
    }

    #[test]
    fn approved_rows_are_found_by_the_shared_due_scan() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        let fetched = raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[], fetched, Surface::Remote).unwrap();
        assert!(db::scheduled::list_due(&c).unwrap().is_empty(), "not due before send_at");
        c.execute("UPDATE scheduled_emails SET send_at = date('now') || 'T00:00:00.001Z'", []).unwrap();
        assert_eq!(db::scheduled::list_due(&c).unwrap().len(), 3);
    }

    #[test]
    fn a_changed_draft_is_refused_as_stale_and_rejected_items_are_skipped() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        let edited = raws[1].replace("bob@example.org", "bob@example.org, extra@example.org");
        let fetched = vec![
            (0, fd(&raws[0])),
            (1, fd(&edited)),
            // position 2 rejected by the person: not fetched at all
        ];
        let out = approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[2], fetched, Surface::Desktop).unwrap();
        assert_eq!((out.scheduled, out.stale, out.rejected), (1, 1, 1));
        let item = |pos: i64| out.proposal.items.iter().find(|i| i.position == pos).unwrap().clone();
        assert_eq!(item(1).status, "stale");
        assert!(item(1).note.unwrap().contains("changed"));
        assert_eq!(item(2).status, "rejected");
        assert_eq!(scheduled_count(&c), 1);
        let row = &db::scheduled::list_pending(&c).unwrap()[0];
        assert!(!row.email_json.contains("extra@example.org"));
    }

    #[test]
    fn a_vanished_draft_is_stale() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws[..1].to_vec());
        let out = approve_with_drafts(
            &mut c, None, &p.id, &p.proposal_sha256, &[],
            vec![(0, Err(AppError::NotFound("Draft UID 100 is gone".into())))],
            Surface::Desktop,
        )
        .unwrap();
        assert_eq!((out.scheduled, out.stale), (0, 1));
        assert_eq!(scheduled_count(&c), 0);
    }

    #[test]
    fn wrong_digest_or_expired_proposal_schedules_nothing() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        let fetched = || raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        assert!(approve_with_drafts(&mut c, None, &p.id, "deadbeef", &[], fetched(), Surface::Desktop).is_err());
        assert!(approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[9], fetched(), Surface::Desktop).is_err());
        // Expire it with the gotcha #23 fixture shape (today's UTC date, past).
        c.execute(
            "UPDATE send_proposals SET expires_at = date('now') || 'T00:00:00.001Z' WHERE id = ?1",
            [&p.id],
        )
        .unwrap();
        let err = approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[], fetched(), Surface::Desktop)
            .unwrap_err()
            .to_string();
        assert!(err.contains("expired"), "{err}");
        assert_eq!(db::send_proposals::get(&c, &p.id).unwrap().unwrap().status, "expired");
        assert_eq!(scheduled_count(&c), 0);
    }

    #[test]
    fn rejecting_a_proposal_is_final() {
        let mut c = conn();
        let raws = raws();
        let p = proposed(&mut c, &raws);
        db::send_proposals::reject(&c, &p.id, "remote").unwrap();
        let fetched = raws.iter().enumerate().map(|(i, raw)| (i as i64, fd(raw))).collect();
        assert!(approve_with_drafts(&mut c, None, &p.id, &p.proposal_sha256, &[], fetched, Surface::Desktop).is_err());
        assert_eq!(scheduled_count(&c), 0);
    }

    /// No MCP-reachable code may write `scheduled_emails` or approve a
    /// proposal. The MCP server's source names neither the scheduling writer
    /// nor the approval path, and only this module (behind human surfaces)
    /// calls `schedule_outgoing` inside the crate.
    #[test]
    fn the_mcp_server_cannot_schedule_or_approve() {
        let server = include_str!("mcp/server.rs");
        for forbidden in [
            "schedule_outgoing",
            "scheduled::insert",
            "INSERT INTO scheduled_emails",
            "send_proposals::approve",
            "approve_with_drafts",
            "claim_for_approval",
        ] {
            assert!(!server.contains(forbidden), "mcp/server.rs must not reference {forbidden}");
        }
        for (name, src) in [
            ("remote_send.rs", include_str!("remote_send.rs")),
            ("remote_campaigns.rs", include_str!("remote_campaigns.rs")),
            ("risk_eval.rs", include_str!("risk_eval.rs")),
            ("mcp/untrusted.rs", include_str!("mcp/untrusted.rs")),
        ] {
            assert!(!src.contains("schedule_outgoing") && !src.contains("scheduled::insert"), "{name} writes scheduled_emails");
        }
        // Inside this module the writer appears once, in approve_with_drafts,
        // after claim_for_approval (the approval record) succeeded.
        let me = include_str!("send_proposals.rs");
        let body = &me[..me.find("#[cfg(test)]").unwrap()];
        assert_eq!(body.matches("scheduling::schedule_outgoing(").count(), 1);
        let claim = body.find("claim_for_approval(&tx").unwrap();
        let write = body.find("scheduling::schedule_outgoing(").unwrap();
        assert!(claim < write);
    }
}

//! Agent-proposed scheduled sends awaiting a person's approval (schema v73,
//! `specs/scheduled-send-proposals.md`).
//!
//! A proposal is a snapshot, never a schedule: the MCP's
//! `propose_scheduled_send` writes one `send_proposals` row plus one
//! `send_proposal_items` row per draft (full To/Cc/Bcc, subject, draft digest)
//! and nothing else. Only a person approving on the desktop or in CXMail Remote
//! turns items into `scheduled_emails` rows — see
//! `cxmail_mcp::send_proposals::approve_with_drafts`, the one writer that does.
//!
//! This module is plain persistence. Every time comparison wraps both operands
//! in `datetime()` (gotcha #23 / `specs/scheduled-send-reliability.md`).

use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Create both tables idempotently. Called by the v73 migration and again by
/// every writer, because an older installed build that opens the same database
/// writes its own (lower) schema version back.
pub fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS send_proposals (
            id TEXT PRIMARY KEY,
            account_id TEXT NOT NULL,
            send_at TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
            proposal_sha256 TEXT NOT NULL,
            proposed_by TEXT NOT NULL DEFAULT 'mcp',
            note TEXT,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            decided_at TEXT,
            decided_by TEXT CHECK (decided_by IS NULL OR decided_by IN ('desktop', 'remote', 'expiry'))
        );
        CREATE INDEX IF NOT EXISTS idx_send_proposals_status ON send_proposals(status, created_at);

        CREATE TABLE IF NOT EXISTS send_proposal_items (
            proposal_id TEXT NOT NULL REFERENCES send_proposals(id) ON DELETE CASCADE,
            position INTEGER NOT NULL,
            folder TEXT NOT NULL,
            uid INTEGER NOT NULL,
            draft_digest TEXT NOT NULL,
            from_email TEXT NOT NULL,
            from_name TEXT,
            to_json TEXT NOT NULL,
            cc_json TEXT NOT NULL,
            bcc_json TEXT NOT NULL,
            subject TEXT NOT NULL,
            body_preview TEXT NOT NULL,
            body_sha256 TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending'
                CHECK (status IN ('pending', 'scheduled', 'rejected', 'stale', 'failed')),
            scheduled_email_id INTEGER,
            note TEXT,
            PRIMARY KEY (proposal_id, position)
        );
        "#,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recipient {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProposalItem {
    pub position: i64,
    pub folder: String,
    pub uid: u32,
    pub draft_digest: String,
    pub from_email: String,
    pub from_name: Option<String>,
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
    pub subject: String,
    pub body_preview: String,
    pub body_sha256: String,
    pub status: String,
    pub scheduled_email_id: Option<i64>,
    pub note: Option<String>,
    /// Not stored. Set by the review read when the live draft no longer
    /// matches the snapshot, so approving will mark this item stale.
    pub draft_changed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Proposal {
    pub id: String,
    pub account_id: String,
    pub send_at: String,
    pub status: String,
    pub proposal_sha256: String,
    pub proposed_by: String,
    pub note: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub decided_at: Option<String>,
    pub decided_by: Option<String>,
    pub items: Vec<ProposalItem>,
}

/// One item as the proposer snapshots it.
#[derive(Debug, Clone)]
pub struct NewItem {
    pub folder: String,
    pub uid: u32,
    pub draft_digest: String,
    pub from_email: String,
    pub from_name: Option<String>,
    pub to: Vec<Recipient>,
    pub cc: Vec<Recipient>,
    pub bcc: Vec<Recipient>,
    pub subject: String,
    pub body_preview: String,
    pub body_sha256: String,
}

pub struct NewProposal<'a> {
    pub id: &'a str,
    pub account_id: &'a str,
    pub send_at: &'a str,
    pub proposal_sha256: &'a str,
    pub proposed_by: &'a str,
    pub note: Option<&'a str>,
    pub created_at: &'a str,
    pub expires_at: &'a str,
    pub items: &'a [NewItem],
}

fn to_json(list: &[Recipient]) -> Result<String, AppError> {
    serde_json::to_string(list).map_err(|e| AppError::General(format!("recipients: {e}")))
}

fn from_json(s: &str) -> Vec<Recipient> {
    serde_json::from_str(s).unwrap_or_default()
}

/// Insert a proposal and its items in one transaction. Never touches
/// `scheduled_emails`.
pub fn insert(conn: &mut Connection, p: &NewProposal<'_>) -> Result<(), AppError> {
    create_tables(conn)?;
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO send_proposals
           (id, account_id, send_at, proposal_sha256, proposed_by, note, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![p.id, p.account_id, p.send_at, p.proposal_sha256, p.proposed_by, p.note, p.created_at, p.expires_at],
    )?;
    for (i, it) in p.items.iter().enumerate() {
        tx.execute(
            "INSERT INTO send_proposal_items
               (proposal_id, position, folder, uid, draft_digest, from_email, from_name,
                to_json, cc_json, bcc_json, subject, body_preview, body_sha256)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                p.id,
                i as i64,
                it.folder,
                it.uid,
                it.draft_digest,
                it.from_email,
                it.from_name,
                to_json(&it.to)?,
                to_json(&it.cc)?,
                to_json(&it.bcc)?,
                it.subject,
                it.body_preview,
                it.body_sha256,
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Default-deny: mark every pending proposal whose `expires_at` has passed as
/// expired. Returns how many changed.
pub fn expire_due(conn: &Connection) -> Result<usize, AppError> {
    create_tables(conn)?;
    Ok(conn.execute(
        "UPDATE send_proposals
            SET status = 'expired', decided_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), decided_by = 'expiry'
          WHERE status = 'pending' AND datetime(expires_at) <= datetime('now')",
        [],
    )?)
}

fn load_items(conn: &Connection, id: &str) -> Result<Vec<ProposalItem>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT position, folder, uid, draft_digest, from_email, from_name, to_json, cc_json,
                bcc_json, subject, body_preview, body_sha256, status, scheduled_email_id, note
           FROM send_proposal_items WHERE proposal_id = ?1 ORDER BY position",
    )?;
    let rows = stmt
        .query_map(params![id], |r| {
            Ok(ProposalItem {
                position: r.get(0)?,
                folder: r.get(1)?,
                uid: r.get(2)?,
                draft_digest: r.get(3)?,
                from_email: r.get(4)?,
                from_name: r.get(5)?,
                to: from_json(&r.get::<_, String>(6)?),
                cc: from_json(&r.get::<_, String>(7)?),
                bcc: from_json(&r.get::<_, String>(8)?),
                subject: r.get(9)?,
                body_preview: r.get(10)?,
                body_sha256: r.get(11)?,
                status: r.get(12)?,
                scheduled_email_id: r.get(13)?,
                note: r.get(14)?,
                draft_changed: false,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

const PROPOSAL_COLS: &str = "id, account_id, send_at, status, proposal_sha256, proposed_by, note,
                             created_at, expires_at, decided_at, decided_by";

fn row_to_proposal(r: &rusqlite::Row<'_>) -> rusqlite::Result<Proposal> {
    Ok(Proposal {
        id: r.get(0)?,
        account_id: r.get(1)?,
        send_at: r.get(2)?,
        status: r.get(3)?,
        proposal_sha256: r.get(4)?,
        proposed_by: r.get(5)?,
        note: r.get(6)?,
        created_at: r.get(7)?,
        expires_at: r.get(8)?,
        decided_at: r.get(9)?,
        decided_by: r.get(10)?,
        items: Vec::new(),
    })
}

/// A proposal with its items, after expiring anything overdue.
pub fn get(conn: &Connection, id: &str) -> Result<Option<Proposal>, AppError> {
    expire_due(conn)?;
    let p = conn
        .query_row(
            &format!("SELECT {PROPOSAL_COLS} FROM send_proposals WHERE id = ?1"),
            params![id],
            row_to_proposal,
        )
        .optional()?;
    match p {
        Some(mut p) => {
            p.items = load_items(conn, &p.id)?;
            Ok(Some(p))
        }
        None => Ok(None),
    }
}

/// Proposals newest first; `status` filters (e.g. `pending`).
pub fn list(conn: &Connection, status: Option<&str>) -> Result<Vec<Proposal>, AppError> {
    expire_due(conn)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {PROPOSAL_COLS} FROM send_proposals
          WHERE (?1 IS NULL OR status = ?1)
          ORDER BY created_at DESC LIMIT 100"
    ))?;
    let mut out = stmt
        .query_map(params![status], row_to_proposal)?
        .collect::<Result<Vec<_>, _>>()?;
    for p in &mut out {
        p.items = load_items(conn, &p.id)?;
    }
    Ok(out)
}

/// Pending → rejected. Errors when the proposal is not pending.
pub fn reject(conn: &Connection, id: &str, surface: &str) -> Result<(), AppError> {
    expire_due(conn)?;
    let changed = conn.execute(
        "UPDATE send_proposals
            SET status = 'rejected', decided_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), decided_by = ?2
          WHERE id = ?1 AND status = 'pending'",
        params![id, surface],
    )?;
    if changed == 0 {
        return Err(AppError::General(
            "This proposal is no longer pending (already decided or expired).".into(),
        ));
    }
    conn.execute(
        "UPDATE send_proposal_items SET status = 'rejected' WHERE proposal_id = ?1 AND status = 'pending'",
        params![id],
    )?;
    Ok(())
}

/// An agent withdraws its own pending proposal: `rejected` with `decided_by`
/// NULL (the column's CHECK admits only desktop / remote / expiry, each set by
/// a person or by expiry, so NULL marks an agent's withdrawal).
pub fn withdraw(conn: &Connection, id: &str) -> Result<(), AppError> {
    let changed = conn.execute(
        "UPDATE send_proposals
            SET status = 'rejected', decided_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), decided_by = NULL
          WHERE id = ?1 AND status = 'pending'",
        params![id],
    )?;
    if changed == 0 {
        return Err(AppError::General(
            "This proposal is no longer pending (already decided or expired).".into(),
        ));
    }
    conn.execute(
        "UPDATE send_proposal_items SET status = 'rejected' WHERE proposal_id = ?1 AND status = 'pending'",
        params![id],
    )?;
    Ok(())
}

/// Atomically claim a pending, unexpired proposal for approval: pending →
/// approved in one conditional UPDATE, so two approvers (desktop and phone)
/// cannot both schedule it. Returns false when someone else got there first,
/// it was rejected, or it has expired.
pub fn claim_for_approval(conn: &Connection, id: &str, surface: &str) -> Result<bool, AppError> {
    Ok(conn.execute(
        "UPDATE send_proposals
            SET status = 'approved', decided_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), decided_by = ?2
          WHERE id = ?1 AND status = 'pending' AND datetime(expires_at) > datetime('now')",
        params![id, surface],
    )? == 1)
}

pub fn set_item_outcome(
    conn: &Connection,
    id: &str,
    position: i64,
    status: &str,
    scheduled_email_id: Option<i64>,
    note: Option<&str>,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE send_proposal_items SET status = ?3, scheduled_email_id = ?4, note = ?5
          WHERE proposal_id = ?1 AND position = ?2",
        params![id, position, status, scheduled_email_id, note],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        create_tables(&c).unwrap();
        c
    }

    fn item() -> NewItem {
        NewItem {
            folder: "Drafts".into(),
            uid: 7,
            draft_digest: "d".into(),
            from_email: "me@example.com".into(),
            from_name: None,
            to: vec![Recipient { name: Some("Ann".into()), email: "ann@example.org".into() }],
            cc: vec![],
            bcc: vec![Recipient { name: None, email: "b@example.org".into() }],
            subject: "Hi".into(),
            body_preview: "hello".into(),
            body_sha256: "h".into(),
        }
    }

    fn add(c: &mut Connection, id: &str, expires_at: &str) {
        insert(
            c,
            &NewProposal {
                id,
                account_id: "a",
                send_at: "2999-01-01T14:00:00.000Z",
                proposal_sha256: "p",
                proposed_by: "mcp",
                note: None,
                created_at: "2026-12-05T00:00:00.000Z",
                expires_at,
                items: &[item()],
            },
        )
        .unwrap();
    }

    #[test]
    fn round_trips_every_recipient() {
        let mut c = conn();
        add(&mut c, "p1", "2999-01-01T00:00:00.000Z");
        let p = get(&c, "p1").unwrap().unwrap();
        assert_eq!(p.status, "pending");
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].to[0].email, "ann@example.org");
        assert_eq!(p.items[0].bcc[0].email, "b@example.org");
    }

    /// Same fixture shape as `scheduled::tests`: today's UTC date, already past.
    #[test]
    fn expiry_uses_wrapped_datetime_comparison() {
        let mut c = conn();
        let today_midnight: String = c
            .query_row("SELECT date('now') || 'T00:00:00.001Z'", [], |r| r.get(0))
            .unwrap();
        add(&mut c, "p1", &today_midnight);
        assert_eq!(expire_due(&c).unwrap(), 1);
        let p = get(&c, "p1").unwrap().unwrap();
        assert_eq!(p.status, "expired");
        assert_eq!(p.decided_by.as_deref(), Some("expiry"));
        assert!(!claim_for_approval(&c, "p1", "desktop").unwrap());
    }

    #[test]
    fn claim_is_single_use_and_reject_needs_pending() {
        let mut c = conn();
        add(&mut c, "p1", "2999-01-01T00:00:00.000Z");
        assert!(claim_for_approval(&c, "p1", "desktop").unwrap());
        assert!(!claim_for_approval(&c, "p1", "remote").unwrap());
        assert!(reject(&c, "p1", "remote").is_err());
    }
}

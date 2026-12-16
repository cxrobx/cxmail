//! A mark belongs to one user decision, even when the queue collapsed many
//! messages into that row. Only explicitly accepted rules affect future mail.
use super::{MessageRef, NeedsYouItem};
use crate::error::AppError;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(crate) fn create_tables(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS needs_you_feedback (
            id TEXT PRIMARY KEY,
            account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
            kind TEXT NOT NULL CHECK(kind IN ('not_important','false_positive')),
            marked_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
            sender TEXT NOT NULL, sender_name TEXT, subject TEXT NOT NULL,
            member_count INTEGER NOT NULL, alert INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS needs_you_feedback_members (
            source_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
            feedback_id TEXT NOT NULL REFERENCES needs_you_feedback(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_feedback_members ON needs_you_feedback_members(feedback_id);
        CREATE TABLE IF NOT EXISTS needs_you_alert_rules (
            account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
            sender TEXT NOT NULL, subject TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('active','dismissed')),
            PRIMARY KEY(account_id,sender,subject)
        );",
    )
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    NotImportant,
    FalsePositive,
}

#[derive(Serialize)]
pub struct Mark {
    pub id: String,
    pub account: String,
    pub sender: String,
    pub sender_name: Option<String>,
    pub subject: String,
    pub marked_at: String,
    pub kind: String,
    pub member_count: u32,
}

#[derive(Serialize)]
pub struct Pattern {
    pub account_id: String,
    pub account: String,
    pub sender: String,
    pub subject: String,
    pub marks: u32,
    pub state: String,
}

#[derive(Serialize)]
pub struct History {
    pub marks: Vec<Mark>,
    pub patterns: Vec<Pattern>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Apply,
    Dismiss,
    Remove,
}

type Scope = (String, String, String);

pub(super) fn active(c: &Connection) -> rusqlite::Result<HashSet<Scope>> {
    let mut q = c.prepare(
        "SELECT account_id,sender,subject FROM needs_you_alert_rules WHERE state='active'",
    )?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    rows.collect()
}

fn stale() -> AppError {
    AppError::General("Needs You changed. Refresh and try again.".into())
}

pub fn record(
    c: &mut Connection,
    members: &[MessageRef],
    kind: Kind,
    use_triage: bool,
) -> Result<String, AppError> {
    if members.is_empty() {
        return Err(stale());
    }
    // Reconstruct the group and its scope from a single snapshot. Never trust
    // client-supplied sender details or hide an unseen, newly arrived sibling.
    let tx = c.transaction()?;
    let item = super::list(&tx, u32::MAX, use_triage)?
        .into_iter()
        .find(|row| row.members == members)
        .ok_or_else(stale)?;
    let id = uuid::Uuid::new_v4().to_string();
    insert(&tx, &id, &item, kind)?;
    tx.commit()?;
    Ok(id)
}

fn insert(c: &Connection, id: &str, item: &NeedsYouItem, kind: Kind) -> Result<(), AppError> {
    let kind = match kind {
        Kind::NotImportant => "not_important",
        Kind::FalsePositive => "false_positive",
    };
    let sender = item
        .from_email
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    // The display collapse key strips numbers. A learned rule must never do
    // this (e.g. server 1 and server 2 could be completely unrelated).
    let subject = item.subject.as_deref().unwrap_or_default().trim();
    let alert = item.action_type == "alert" && sender.contains('@') && !subject.is_empty();
    c.execute("INSERT INTO needs_you_feedback(id,account_id,kind,sender,sender_name,subject,member_count,alert)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![id,item.account_id,kind,sender,item.from_name,subject,item.members.len(),alert])?;
    let mut stmt =
        c.prepare("INSERT INTO needs_you_feedback_members(source_id,feedback_id) VALUES (?1,?2)")?;
    for m in &item.members {
        stmt.execute(params![m.source_id, id])?;
    }
    Ok(())
}

pub fn restore(c: &Connection, id: &str) -> Result<(), AppError> {
    if c.execute("DELETE FROM needs_you_feedback WHERE id=?1", [id])? != 1 {
        return Err(stale());
    }
    Ok(())
}

pub fn history(c: &Connection) -> Result<History, AppError> {
    let mut q = c.prepare(
        "SELECT f.id,a.email,f.sender,f.sender_name,f.subject,f.marked_at,f.kind,f.member_count
        FROM needs_you_feedback f JOIN accounts a ON a.id=f.account_id
        WHERE a.hidden_from_aggregates=0 ORDER BY f.marked_at DESC,f.rowid DESC",
    )?;
    let marks = q
        .query_map([], |r| {
            Ok(Mark {
                id: r.get(0)?,
                account: r.get(1)?,
                sender: r.get(2)?,
                sender_name: r.get(3)?,
                subject: r.get(4)?,
                marked_at: r.get(5)?,
                kind: r.get(6)?,
                member_count: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(History {
        marks,
        patterns: patterns(c)?,
    })
}

fn patterns(c: &Connection) -> rusqlite::Result<Vec<Pattern>> {
    // Active rules are independent of the history that originally suggested them.
    let mut q = c.prepare(
        "WITH counts AS (
        SELECT account_id,sender,subject,count(*) AS n FROM needs_you_feedback
        WHERE alert=1 GROUP BY account_id,sender,subject
    ), scopes AS (
        SELECT account_id,sender,subject FROM counts WHERE n>=2
        UNION SELECT account_id,sender,subject FROM needs_you_alert_rules
    )
    SELECT a.id,a.email,s.sender,s.subject,coalesce(c.n,0),coalesce(r.state,'suggested')
    FROM scopes s JOIN accounts a ON a.id=s.account_id
    LEFT JOIN counts c USING(account_id,sender,subject)
    LEFT JOIN needs_you_alert_rules r USING(account_id,sender,subject)
    WHERE a.hidden_from_aggregates=0 ORDER BY 5 DESC,2,3,4",
    )?;
    let rows = q.query_map([], |r| {
        Ok(Pattern {
            account_id: r.get(0)?,
            account: r.get(1)?,
            sender: r.get(2)?,
            subject: r.get(3)?,
            marks: r.get(4)?,
            state: r.get(5)?,
        })
    })?;
    rows.collect()
}

pub fn decide(
    c: &mut Connection,
    account_id: &str,
    sender: &str,
    subject: &str,
    decision: Decision,
) -> Result<(), AppError> {
    let tx = c.transaction()?;
    let scope = patterns(&tx)?
        .into_iter()
        .find(|p| p.account_id == account_id && p.sender == sender && p.subject == subject)
        .ok_or_else(stale)?;
    match decision {
        Decision::Remove if scope.state != "suggested" => {
            tx.execute("DELETE FROM needs_you_alert_rules WHERE account_id=?1 AND sender=?2 AND subject=?3",params![account_id,sender,subject])?;
        }
        Decision::Apply | Decision::Dismiss if scope.state == "suggested" => {
            let state = if matches!(decision, Decision::Apply) {
                "active"
            } else {
                "dismissed"
            };
            tx.execute("INSERT INTO needs_you_alert_rules(account_id,sender,subject,state) VALUES (?1,?2,?3,?4)",params![account_id,sender,subject,state])?;
        }
        _ => return Err(stale()),
    }
    tx.commit()?;
    Ok(())
}

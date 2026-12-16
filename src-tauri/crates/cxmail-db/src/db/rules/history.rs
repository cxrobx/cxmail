//! Local and reversible personal rules. A single category move never teaches
//! a whole domain. Only explicit desktop actions count as examples. Automatic
//! applications are journalled separately and never train another rule.
use crate::error::AppError;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub(crate) fn create_tables(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS rule_examples (
           message_pk INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
           kind TEXT NOT NULL, target TEXT NOT NULL,
           acted_at TEXT NOT NULL DEFAULT (datetime('now')),
           PRIMARY KEY(message_pk,kind)
         );
         CREATE INDEX IF NOT EXISTS idx_rule_examples_age ON rule_examples(acted_at);
         CREATE TABLE IF NOT EXISTS personal_rules (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
           sender TEXT NOT NULL, target TEXT NOT NULL,
           skip_starred INTEGER NOT NULL, skip_files INTEGER NOT NULL,
           state TEXT NOT NULL CHECK(state IN ('active','undone','dismissed')),
           activated_at TEXT NOT NULL DEFAULT (datetime('now')),
           watermark INTEGER NOT NULL
         );
         CREATE UNIQUE INDEX IF NOT EXISTS idx_personal_rules_sender
           ON personal_rules(account_id,sender) WHERE state='active';
         CREATE TABLE IF NOT EXISTS personal_rule_changes (
           rule_id INTEGER NOT NULL REFERENCES personal_rules(id) ON DELETE CASCADE,
           message_pk INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
           old_category TEXT, old_source TEXT, snooze_id INTEGER,
           applied_at TEXT NOT NULL DEFAULT (datetime('now')),
           PRIMARY KEY(rule_id,message_pk)
         );
         CREATE INDEX IF NOT EXISTS idx_personal_rule_message ON personal_rule_changes(message_pk);"
    )
}

pub fn valid_category(s: &str) -> bool {
    matches!(s, "primary" | "updates" | "social" | "promotions" | "junk")
}

pub fn record_move(
    c: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
    target: &str,
) -> Result<(), AppError> {
    if !valid_category(target) {
        return Err(AppError::General("Unknown category".into()));
    }
    let changed = c.execute(
        "UPDATE messages SET category=?4,category_source='user'
       WHERE account_id=?1 AND folder_name=?2 AND uid=?3 AND COALESCE(category,'primary')<>?4",
        params![account, folder, uid, target],
    )?;
    if changed == 1 {
        record(c, account, folder, uid, "category", target)?;
    }
    Ok(())
}

pub fn record_snooze(
    c: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
) -> Result<(), AppError> {
    record(c, account, folder, uid, "snooze", "snooze")
}

pub fn forget_snooze(
    c: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
) -> Result<(), AppError> {
    c.execute(
        "DELETE FROM rule_examples WHERE kind='snooze' AND message_pk=(
        SELECT id FROM messages WHERE account_id=?1 AND folder_name=?2 AND uid=?3)",
        params![account, folder, uid],
    )?;
    Ok(())
}

fn record(
    c: &Connection,
    account: &str,
    folder: &str,
    uid: u32,
    kind: &str,
    target: &str,
) -> Result<(), AppError> {
    c.execute("INSERT INTO rule_examples(message_pk,kind,target)
        SELECT m.id,?4,?5 FROM messages m JOIN folders f ON f.account_id=m.account_id AND f.name=m.folder_name
        WHERE m.account_id=?1 AND m.folder_name=?2 AND m.uid=?3 AND f.folder_type='inbox'
        ON CONFLICT(message_pk,kind) DO UPDATE SET target=excluded.target,acted_at=datetime('now')",
        params![account,folder,uid,kind,target])?;
    c.execute(
        "DELETE FROM rule_examples WHERE acted_at<datetime('now','-30 days')",
        [],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Pattern {
    pub account_id: String,
    pub sender: String,
    pub target: String,
}

#[derive(Debug, Serialize)]
pub struct Proposal {
    pub pattern: Pattern,
    pub account: String,
    pub examples: u32,
}

#[derive(Debug, Serialize)]
pub struct Active {
    pub id: i64,
    pub pattern: Pattern,
    pub account: String,
    pub state: String,
    pub changes: u32,
    pub skip_starred: bool,
    pub skip_files: bool,
}

#[derive(Debug, Serialize)]
pub struct Overview {
    pub proposals: Vec<Proposal>,
    pub history: Vec<Active>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Draft {
    pub pattern: Pattern,
    pub skip_starred: bool,
    pub skip_files: bool,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    pub examples: Vec<String>,
    pub ids: Vec<i64>,
    pub count: usize,
}

fn pattern(row: &rusqlite::Row<'_>) -> rusqlite::Result<Pattern> {
    Ok(Pattern {
        account_id: row.get(0)?,
        sender: row.get(1)?,
        target: row.get(2)?,
    })
}

pub fn overview(c: &Connection) -> Result<Overview, AppError> {
    // Require three distinct messages. A mixed history for the same action
    // type is a sign to keep asking, not evidence for either destination.
    let mut stmt=c.prepare(
        "WITH evidence AS (
          SELECT m.account_id,lower(trim(m.from_email)) AS sender,e.kind,e.target,m.id
          FROM rule_examples e JOIN messages m ON m.id=e.message_pk
          WHERE e.acted_at>=datetime('now','-30 days') AND m.from_email IS NOT NULL
        )
        SELECT x.account_id,x.sender,min(x.target),a.email,count(*)
        FROM evidence x JOIN accounts a ON a.id=x.account_id
        WHERE a.hidden_from_aggregates=0 AND NOT EXISTS (
          SELECT 1 FROM personal_rules r WHERE r.account_id=x.account_id AND r.sender=x.sender
            AND (r.state='active' OR (r.target=x.target AND r.activated_at>=datetime('now','-30 days')))
        )
        GROUP BY x.account_id,x.sender,x.kind
        HAVING count(*)>=3 AND min(x.target)=max(x.target) AND min(x.target)<>'junk'
        ORDER BY count(*) DESC,x.account_id,x.sender,x.kind LIMIT 30")?;
    let proposals = stmt
        .query_map([], |r| {
            Ok(Proposal {
                pattern: pattern(r)?,
                account: r.get(3)?,
                examples: r.get(4)?,
            })
        })?
        .filter(|row| {
            row.as_ref().map_or(true, |p| {
                cxmail_core::campaigns::is_valid_email(&p.pattern.sender)
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut stmt = c.prepare(
        "SELECT r.account_id,r.sender,r.target,a.email,r.id,r.state,
               (SELECT count(*) FROM personal_rule_changes j WHERE j.rule_id=r.id),
               r.skip_starred,r.skip_files
         FROM personal_rules r JOIN accounts a ON a.id=r.account_id
         WHERE a.hidden_from_aggregates=0 AND r.state<>'dismissed'
         ORDER BY r.state='active' DESC,r.id DESC",
    )?;
    let history = stmt
        .query_map([], |r| {
            Ok(Active {
                id: r.get(4)?,
                pattern: pattern(r)?,
                account: r.get(3)?,
                state: r.get(5)?,
                changes: r.get(6)?,
                skip_starred: r.get(7)?,
                skip_files: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Overview { proposals, history })
}

fn check(c: &Connection, p: &Pattern) -> Result<(), AppError> {
    if !(p.target == "snooze" || (valid_category(&p.target) && p.target != "junk"))
        || !overview(c)?.proposals.iter().any(|s| s.pattern == *p)
    {
        return Err(AppError::General(
            "This suggestion changed. Refresh mail rules.".into(),
        ));
    }
    Ok(())
}

// One eligibility check for dry runs, reviewed backfills and future syncs.
// Never override a manual decision, a normal rule, a pin, or a snooze.
const ELIGIBLE: &str = "m.account_id=?1 AND lower(trim(m.from_email))=?2
    AND m.is_muted=0 AND m.is_pinned=0
    AND (NOT ?3 OR m.is_flagged=0)
    AND (NOT ?4 OR (m.has_attachments=0 AND EXISTS (
        SELECT 1 FROM message_bodies b WHERE b.account_id=m.account_id
          AND b.folder_name=m.folder_name AND b.uid=m.uid AND b.attachment_metadata_checked=1)))
    AND coalesce(m.category,'primary') NOT IN ('junk',?5)
    AND coalesce(m.category_source,'heuristic') IN ('heuristic','sender')
    AND EXISTS (SELECT 1 FROM folders f WHERE f.account_id=m.account_id
                AND f.name=m.folder_name AND f.folder_type='inbox')
    AND NOT EXISTS (SELECT 1 FROM snoozed_messages s WHERE s.account_id=m.account_id
                    AND s.folder_name=m.folder_name AND s.uid=m.uid)
    AND NOT EXISTS (SELECT 1 FROM rule_examples x WHERE x.message_pk=m.id AND x.kind='snooze')";

const MAX_BACKFILL: usize = 200;

pub fn preview(c: &Connection, d: &Draft) -> Result<Preview, AppError> {
    let p = &d.pattern;
    check(c, p)?;
    let mut stmt = c.prepare(&format!(
        "SELECT m.id,m.subject FROM messages m
        WHERE {ELIGIBLE} AND datetime(m.date)>=datetime('now','-30 days')
        ORDER BY m.id DESC"
    ))?;
    let mut rows = stmt.query(params![
        p.account_id,
        p.sender,
        d.skip_starred,
        d.skip_files,
        p.target
    ])?;
    let mut out = Preview {
        examples: Vec::new(),
        ids: Vec::new(),
        count: 0,
    };
    while let Some(row) = rows.next()? {
        out.count += 1;
        if out.count <= MAX_BACKFILL {
            out.ids.push(row.get(0)?);
        }
        if out.count <= 5 {
            out.examples.push(
                row.get::<_, Option<String>>(1)?
                    .unwrap_or_else(|| "(No subject)".into()),
            );
        }
    }
    if out.count > MAX_BACKFILL {
        out.ids.clear();
    }
    Ok(out)
}

/// No background activation. Revalidate observations and the exact reviewed
/// message identities under a single write transaction before changing mail.
pub fn activate(
    c: &mut Connection,
    d: &Draft,
    reviewed_ids: Option<Vec<i64>>,
) -> Result<i64, AppError> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = preview(&tx, d)?;
    if let Some(ids) = &reviewed_ids {
        if current.count > MAX_BACKFILL || current.ids != *ids {
            return Err(AppError::General(
                "Matches changed. Preview again before applying.".into(),
            ));
        }
    }
    let id = save(&tx, d, "active")?;
    if let Some(ids) = reviewed_ids {
        for pk in ids {
            apply(&tx, id, pk, &d.pattern.target)?;
        }
    }
    tx.commit()?;
    Ok(id)
}

fn save(c: &Connection, d: &Draft, state: &str) -> Result<i64, AppError> {
    let p = &d.pattern;
    c.execute("INSERT INTO personal_rules(account_id,sender,target,skip_starred,skip_files,state,watermark)
        VALUES(?1,?2,?3,?4,?5,?6,(SELECT coalesce(max(id),0) FROM messages))",
        params![p.account_id,p.sender,p.target,d.skip_starred,d.skip_files,state])?;
    Ok(c.last_insert_rowid())
}

pub fn dismiss(c: &mut Connection, d: &Draft) -> Result<(), AppError> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check(&tx, &d.pattern)?;
    save(&tx, d, "dismissed")?;
    tx.commit()?;
    Ok(())
}

fn apply(c: &Connection, id: i64, pk: i64, target: &str) -> Result<(), AppError> {
    let written = c.execute(
        "INSERT OR IGNORE INTO personal_rule_changes(rule_id,message_pk,old_category,old_source)
        SELECT ?1,id,category,category_source FROM messages WHERE id=?2",
        params![id, pk],
    )?;
    if written == 0 {
        return Ok(());
    }
    if target == "snooze" {
        c.execute(
            "INSERT INTO snoozed_messages(account_id,folder_name,uid,wake_at)
            SELECT account_id,folder_name,uid,strftime('%Y-%m-%dT%H:%M:%SZ','now','+1 day')
            FROM messages WHERE id=?1",
            [pk],
        )?;
        c.execute(
            "UPDATE personal_rule_changes SET snooze_id=?3 WHERE rule_id=?1 AND message_pk=?2",
            params![id, pk, c.last_insert_rowid()],
        )?;
    } else {
        c.execute(
            "UPDATE messages SET category=?2,category_source=?3 WHERE id=?1",
            params![pk, target, format!("personal:{id}")],
        )?;
    }
    Ok(())
}

/// The batch may already be inside the sync transaction. A savepoint keeps
/// the journal and effect inseparable either way.
pub fn apply_new<'a>(
    c: &Connection,
    account: &str,
    folder: &str,
    headers: impl Iterator<Item = (u32, &'a str)>,
) -> Result<(), AppError> {
    let rules = {
        let mut stmt = c.prepare(
            "SELECT account_id,sender,target,id,skip_starred,skip_files,watermark,activated_at
           FROM personal_rules WHERE state='active' AND account_id=?1
           AND EXISTS(SELECT 1 FROM accounts WHERE id=?1 AND hidden_from_aggregates=0)",
        )?;
        let rows = stmt.query_map([account], |r| {
            Ok((
                r.get::<_, String>(1)?,
                (
                    r.get::<_, i64>(3)?,
                    Draft {
                        pattern: pattern(r)?,
                        skip_starred: r.get(4)?,
                        skip_files: r.get(5)?,
                    },
                    r.get::<_, i64>(6)?,
                    r.get::<_, String>(7)?,
                ),
            ))
        })?;
        rows.collect::<Result<std::collections::HashMap<_, _>, _>>()?
    };
    if rules.is_empty() {
        return Ok(());
    }
    c.execute_batch("SAVEPOINT personal_rule_batch")?;
    let result = (|| -> Result<(), AppError> {
        let mut stmt = c.prepare(&format!(
            "SELECT m.id FROM messages m WHERE {ELIGIBLE}
           AND m.folder_name=?6 AND m.uid=?7 AND m.id>?8 AND datetime(m.date)>=datetime(?9)
           AND EXISTS (SELECT 1 FROM personal_rules WHERE id=?10 AND state='active')"
        ))?;
        for (uid, sender) in headers {
            if let Some((id, d, watermark, activated)) =
                rules.get(&sender.trim().to_ascii_lowercase())
            {
                let p = &d.pattern;
                let pk: Option<i64> = stmt
                    .query_row(
                        params![
                            p.account_id,
                            p.sender,
                            d.skip_starred,
                            d.skip_files,
                            p.target,
                            folder,
                            uid,
                            watermark,
                            activated,
                            id
                        ],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(pk) = pk {
                    apply(c, *id, pk, &p.target)?;
                }
            }
        }
        Ok(())
    })();
    if result.is_err() {
        c.execute_batch("ROLLBACK TO personal_rule_batch")?;
    }
    c.execute_batch("RELEASE personal_rule_batch")?;
    result
}

/// Disable the rule and reverse only effects that still belong to it. Later
/// human edits, UID reuse, expired snoozes and replacement snoozes all win.
pub fn undo(c: &mut Connection, id: i64) -> Result<u32, AppError> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute(
        "UPDATE personal_rules SET state='undone' WHERE id=?1 AND state='active'",
        [id],
    )? != 1
    {
        return Err(AppError::NotFound("Rule no longer active".into()));
    }
    let category = tx.execute(
        "UPDATE messages AS m SET category=j.old_category,category_source=j.old_source
         FROM personal_rule_changes j JOIN personal_rules r ON r.id=j.rule_id
         WHERE j.rule_id=?1 AND j.message_pk=m.id AND m.category_source=?2 AND m.category=r.target",
        params![id, format!("personal:{id}")],
    )?;
    let snoozes = tx.execute(
        "DELETE FROM snoozed_messages WHERE id IN (
          SELECT snooze_id FROM personal_rule_changes WHERE rule_id=?1 AND snooze_id IS NOT NULL)",
        [id],
    )?;
    tx.commit()?;
    Ok((category + snoozes) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{schema, snoozed};

    const SENDER: &str = "paper@example.org";
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema::initialize(&c).unwrap();
        c.execute_batch("INSERT INTO accounts (id,email,provider,imap_host,smtp_host) VALUES
           ('a','studio@example.org','imap','test','test'), ('b','personal@example.org','imap','test','test');
           INSERT INTO folders (account_id,name,folder_type) VALUES
            ('a','INBOX','inbox'),('b','INBOX','inbox'),('a','Sent','sent');").unwrap();
        for n in 1..=9 {
            message(&c, "a", n)
        }
        message(&c, "b", 4);
        c.execute_batch(
            "UPDATE messages SET is_flagged=1 WHERE uid=5;
            UPDATE messages SET is_pinned=1 WHERE uid=6;
            UPDATE messages SET has_attachments=1 WHERE uid=7;
            UPDATE messages SET category_source='rule' WHERE uid=8;",
        )
        .unwrap();
        c
    }
    fn message(c: &Connection, account: &str, n: u32) {
        c.execute("INSERT INTO messages(account_id,folder_name,uid,date,subject,from_email,category,category_source)
            VALUES(?1,'INBOX',?2,datetime('now'),?3,?4,'primary','heuristic')",
            params![account,n,format!("Invoice {n}"),SENDER]).unwrap();
        c.execute(
            "INSERT INTO message_bodies(account_id,folder_name,uid,attachment_metadata_checked)
          VALUES(?1,'INBOX',?2,1)",
            params![account, n],
        )
        .unwrap();
    }
    fn category(c: &Connection, uid: u32) -> String {
        c.query_row(
            "SELECT category FROM messages WHERE account_id='a' AND uid=?1",
            [uid],
            |r| r.get(0),
        )
        .unwrap()
    }
    fn suggest(c: &Connection, target: &str) -> Draft {
        for uid in 1..=3 {
            if target == "snooze" {
                record_snooze(c, "a", "INBOX", uid).unwrap();
            } else {
                record_move(c, "a", "INBOX", uid, target).unwrap();
            }
        }
        let pattern = overview(c).unwrap().proposals.remove(0).pattern;
        Draft {
            pattern,
            skip_starred: true,
            skip_files: true,
        }
    }

    #[test]
    fn upgrading_75_is_additive_idempotent_and_does_not_infer_old_moves() {
        let c = db();
        c.execute_batch(
            "DROP TABLE personal_rule_changes; DROP TABLE personal_rules; DROP TABLE rule_examples;
           UPDATE schema_version SET version=75; UPDATE messages SET category_source='user';",
        )
        .unwrap();
        schema::initialize(&c).unwrap();
        create_tables(&c).unwrap();
        assert!(overview(&c).unwrap().proposals.is_empty());
        assert_eq!(category(&c, 4), "primary");
    }

    #[test]
    fn no_implicit_permission_no_blanket_domain_override_no_duplicate_training() {
        let c = db();
        for _ in 0..3 {
            record_snooze(&c, "a", "INBOX", 1).unwrap();
        }
        assert!(overview(&c).unwrap().proposals.is_empty());
        assert!(record_move(&c, "a", "INBOX", 4, "delete").is_err());
        let d = suggest(&c, "updates");
        assert_eq!(d.pattern.sender, SENDER);
        assert_eq!(d.pattern.account_id, "a");
        assert!(
            crate::db::categories::get_sender_category(&c, "other@example.org")
                .unwrap()
                .is_none()
        );
        record_move(&c, "a", "INBOX", 2, "social").unwrap();
        assert!(overview(&c).unwrap().proposals.is_empty());
        c.execute("UPDATE accounts SET hidden_from_aggregates=1", [])
            .unwrap();
        assert!(preview(&c, &d).is_err());
    }

    #[test]
    fn preview_scope_stale_activation_and_human_changes_are_respected() {
        let mut c = db();
        let mut draft = suggest(&c, "updates");
        let before = c.total_changes();
        let dry = preview(&c, &draft).unwrap();
        assert_eq!(dry.examples, ["Invoice 9", "Invoice 4"]);
        assert_eq!(c.total_changes(), before);
        draft.skip_files = false;
        assert_eq!(preview(&c, &draft).unwrap().count, 3);
        assert!(activate(&mut c, &draft, Some(dry.ids)).is_err());
        assert_eq!(category(&c, 9), "primary");
        let ids = preview(&c, &draft).unwrap().ids;
        let id = activate(&mut c, &draft, Some(ids)).unwrap();
        assert_eq!(category(&c, 4), "updates");
        assert_eq!(category(&c, 5), "primary");
        assert_eq!(category(&c, 8), "primary");
        record_move(&c, "a", "INBOX", 4, "social").unwrap();
        assert_eq!(undo(&mut c, id).unwrap(), 2);
        assert_eq!(category(&c, 4), "social");
        assert_eq!(category(&c, 7), "primary");
        assert!(undo(&mut c, id).is_err());
    }

    #[test]
    fn unknown_attachment_state_is_never_treated_as_clear() {
        let mut c = db();
        let d = suggest(&c, "updates");
        activate(&mut c, &d, None).unwrap();
        message(&c, "a", 10);
        c.execute(
            "UPDATE message_bodies SET attachment_metadata_checked=0 WHERE uid=10",
            [],
        )
        .unwrap();
        apply_new(&c, "a", "INBOX", [(10, SENDER)].into_iter()).unwrap();
        assert_eq!(category(&c, 10), "primary");
        c.execute(
            "UPDATE message_bodies SET attachment_metadata_checked=1 WHERE uid=10",
            [],
        )
        .unwrap();
        apply_new(&c, "a", "INBOX", [(10, SENDER)].into_iter()).unwrap();
        assert_eq!(category(&c, 10), "updates");
    }

    #[test]
    fn future_only_rules_never_touch_old_mail_or_replay_a_snooze() {
        let mut c = db();
        let d = suggest(&c, "snooze");
        let id = activate(&mut c, &d, None).unwrap();
        message(&c, "a", 10);
        message(&c, "a", 11);
        let batch = [(4, SENDER), (10, SENDER), (11, SENDER)];
        for _ in 0..2 {
            apply_new(&c, "a", "INBOX", batch.into_iter()).unwrap();
        }
        assert_eq!(snoozed::list_all(&c).unwrap().len(), 2);
        snoozed::delete_by_message(&c, "a", "INBOX", 10).unwrap();
        apply_new(&c, "a", "INBOX", batch.into_iter()).unwrap();
        assert_eq!(snoozed::list_all(&c).unwrap().len(), 1);
        snoozed::insert(&c, "a", "INBOX", 11, "2999-01-01T12:00:00Z").unwrap();
        assert_eq!(undo(&mut c, id).unwrap(), 0);
        assert_eq!(
            snoozed::list_all(&c).unwrap()[0].wake_at,
            "2999-01-01T12:00:00Z"
        );
    }

    #[test]
    fn no_replay_after_uid_reuse_and_manual_selections_cannot_expand_scope() {
        let mut c = db();
        let mut d = suggest(&c, "updates");
        d.pattern.account_id = "b".into();
        assert!(activate(&mut c, &d, None).is_err());
        d.pattern.account_id = "a".into();
        let id = activate(&mut c, &d, None).unwrap();
        message(&c, "a", 10);
        apply_new(&c, "a", "INBOX", [(10, SENDER)].into_iter()).unwrap();
        assert_eq!(category(&c, 10), "updates");
        c.execute("DELETE FROM messages WHERE uid=10", []).unwrap();
        message(&c, "a", 10);
        assert_eq!(undo(&mut c, id).unwrap(), 0);
        assert_eq!(category(&c, 10), "primary");
    }
}

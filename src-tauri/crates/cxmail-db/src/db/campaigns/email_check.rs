//! Opt-in gate (`specs/campaigns.md` § Email check): a campaign email sends only
//! when its exact words passed the owner's own check, or a person chose to send
//! it anyway. CXMail judges nothing itself. A verdict belongs to one recipient
//! and one fingerprint of the words, so any later edit counts as not checked.
use super::*;
use cxmail_core::campaigns::sha256_hex;
use rusqlite::Transaction;

/// Turned on by the first recorded verdict. "0" turns it off.
pub const SETTING: &str = "require_email_check";

/// All of it or none: with the table but not the triggers, a verdict could turn
/// the rule on while an older copy of the app still sends past it.
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let conn = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS campaign_email_checks (
            recipient_id INTEGER NOT NULL REFERENCES campaign_recipients(id) ON DELETE CASCADE,
            content_sha256 TEXT NOT NULL,
            passed INTEGER CHECK (passed IN (0,1)),
            reasons_json TEXT NOT NULL DEFAULT '[]',
            checked_at TEXT,
            allowed_by TEXT CHECK (allowed_by IN ('desktop','remote')),
            allowed_at TEXT,
            PRIMARY KEY (recipient_id, content_sha256)
        );",
    )?;
    let column = |name: &str| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('campaign_sends') WHERE name=?1)",
            [name],
            |r| r.get::<_, bool>(0),
        )
    };
    if !column("status")? {
        return conn.commit();
    }
    if !column("check_sha256")? {
        conn.execute_batch("ALTER TABLE campaign_sends ADD COLUMN check_sha256 TEXT;")?;
    }
    // The Mac app and `cxmail-mcp --http` both send, and one can be older than
    // the other. A copy that doesn't know this rule leaves the column empty, so
    // its claim aborts instead of sending an email nobody checked.
    for (event, name) in [("INSERT", "insert"), ("UPDATE OF status", "update")] {
        conn.execute_batch(&format!(
            "CREATE TRIGGER IF NOT EXISTS campaign_email_check_{name} BEFORE {event} ON campaign_sends
             WHEN NEW.status='sending'
              AND EXISTS (SELECT 1 FROM campaign_settings WHERE key='{SETTING}' AND value<>'0')
              AND NOT EXISTS (SELECT 1 FROM campaign_email_checks
                  WHERE recipient_id=NEW.recipient_id AND content_sha256=NEW.check_sha256
                    AND (passed=1 OR allowed_by IS NOT NULL))
             BEGIN SELECT RAISE(ABORT,'Campaign email has not passed its check'); END;"
        ))?;
    }
    conn.commit()
}

pub fn required(conn: &Connection) -> Result<bool, AppError> {
    Ok(get_setting(conn, SETTING)?.is_some_and(|v| v != "0"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Words {
    pub step_order: i32,
    pub subject: String,
    pub body: String,
}

/// One email still to send, exactly as the runner will write it, before the
/// signature and postal address every campaign shares.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Email {
    pub recipient_id: i64,
    pub email: String,
    pub content_sha256: String,
    pub steps: Vec<Words>,
    /// It may send as it stands: it passed, or a person chose to send it anyway.
    #[serde(default)]
    pub cleared: bool,
    #[serde(default)]
    pub allowed: bool,
    /// Prepared wording, or a suggested edit, that isn't in the campaign yet.
    #[serde(default)]
    pub proposed: bool,
    /// The values behind a suggested edit, because the campaign still holds the old ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<BTreeMap<String, String>>,
}

/// The subject this person really got. A follow-up without its own subject
/// answers that one, whatever the first step says now.
pub(super) fn sent_subject(conn: &Connection, rid: i64) -> Result<Option<String>, AppError> {
    Ok(conn
        .prepare_cached(
            "SELECT coalesce(rendered_subject,'') FROM campaign_sends
             WHERE recipient_id=?1 AND step_order=1 AND status='sent'",
        )?
        .query_row([rid], |r| r.get(0))
        .optional()?)
}

/// None when a value is missing. The runner excludes that recipient by itself.
pub(super) fn email(
    plan: Option<&studio::Plan>,
    steps: &[CampaignStep],
    declared: &[String],
    rid: i64,
    address: &str,
    slots: &BTreeMap<String, String>,
    sent_subject: Option<String>,
) -> Option<Email> {
    let mut words: Vec<Words> = Vec::with_capacity(steps.len());
    for base in steps {
        let step = studio::step(plan, rid, base.to_canonical());
        let subject = match words.first() {
            None if sent_subject.is_some() => Ok(sent_subject.clone().unwrap_or_default()),
            None => render_template(step.subject_template.as_deref().unwrap_or(""), declared, slots),
            Some(first) => render_step_subject(&step, &first.subject, declared, slots),
        };
        words.push(Words {
            step_order: step.step_order,
            subject: subject.ok()?,
            body: render_template(&step.body_template, declared, slots).ok()?,
        });
    }
    let exact = serde_json::to_vec(&("email-check-v1", address, &words)).ok()?;
    Some(Email {
        recipient_id: rid,
        email: address.into(),
        content_sha256: sha256_hex(&exact),
        steps: words,
        cleared: false,
        allowed: false,
        proposed: false,
        slots: None,
    })
}

pub(super) fn cleared(conn: &Connection, rid: i64, sha: &str) -> Result<bool, AppError> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM campaign_email_checks WHERE recipient_id=?1
             AND content_sha256=?2 AND (passed=1 OR allowed_by IS NOT NULL))",
        )?
        .query_row(params![rid, sha], |r| r.get(0))?)
}

/// What the check said about one exact email: `passed`, `held`, `unchecked` or
/// `allowed` (a person said send it anyway).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verified {
    pub state: String,
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// None when this install doesn't use the check.
pub(super) fn verified(conn: &Connection, rid: i64, sha: &str) -> Result<Option<Verified>, AppError> {
    if !required(conn)? {
        return Ok(None);
    }
    let found: Option<(Option<bool>, String, bool)> = conn
        .prepare_cached(
            "SELECT passed, reasons_json, allowed_by IS NOT NULL FROM campaign_email_checks
             WHERE recipient_id=?1 AND content_sha256=?2",
        )?
        .query_row(params![rid, sha], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let (passed, reasons, allowed) = found.unwrap_or_default();
    Ok(Some(Verified {
        state: match (allowed, passed) {
            (_, Some(true)) => "passed",
            (true, _) => "allowed",
            (_, Some(false)) => "held",
            _ => "unchecked",
        }
        .into(),
        reasons: serde_json::from_str(&reasons).unwrap_or_default(),
    }))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub recipient_id: i64,
    pub email: String,
    pub subject: String,
    /// `held` (failed its check), `unchecked`, or `allowed` (a person said send it).
    pub state: String,
    #[serde(default)]
    pub reasons: Vec<String>,
    #[serde(default)]
    pub content_sha256: String,
    /// A person can release it now with `content_sha256`.
    #[serde(default)]
    pub can_allow: bool,
}

/// What the campaign screens show. Counts cover emails still to send, without
/// those waiting on a suggested edit: a person decides about them first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Summary {
    pub passed: usize,
    pub held: usize,
    pub unchecked: usize,
    pub allowed: usize,
    pub checked_at: Option<String>,
    /// Everyone who did not simply pass: held first, then unchecked, then allowed.
    pub emails: Vec<Waiting>,
}

fn still_to_send<'a>(
    recipients: &'a [CampaignRecipient],
    steps: &'a [CampaignStep],
) -> impl Iterator<Item = &'a CampaignRecipient> {
    recipients.iter().filter(|r| {
        matches!(r.status.as_str(), "pending" | "active") && (r.steps_sent as usize) < steps.len()
    })
}

/// None when this install doesn't use the check. `proposed` marks wording that
/// isn't applied yet: only a recorded verdict proves what the reader was shown.
pub(super) fn summary(
    conn: &Connection,
    editing: &HashSet<i64>,
    declared: &[String],
    steps: &[CampaignStep],
    recipients: &[CampaignRecipient],
    plan: Option<&studio::Plan>,
    proposed: bool,
) -> Result<Option<Summary>, AppError> {
    if !required(conn)? {
        return Ok(None);
    }
    let mut find = conn.prepare_cached(
        "SELECT passed, reasons_json, checked_at, allowed_by IS NOT NULL
         FROM campaign_email_checks WHERE recipient_id=?1 AND content_sha256=?2",
    )?;
    let mut out = Summary::default();
    for r in still_to_send(recipients, steps).filter(|r| !editing.contains(&r.id)) {
        let sent = sent_subject(conn, r.id)?;
        let words = email(plan, steps, declared, r.id, &r.email, &r.slots, sent);
        let (sha, subject) = words
            .map(|w| (w.content_sha256, w.steps.into_iter().next().map(|s| s.subject)))
            .unwrap_or_default();
        let found: Option<(Option<bool>, String, Option<String>, bool)> = find
            .query_row(params![r.id, sha], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)))
            .optional()?;
        let recorded = found.is_some();
        let (passed, reasons, checked_at, allowed) = found.unwrap_or_default();
        out.checked_at = out.checked_at.max(checked_at);
        let state = match (allowed, passed) {
            (_, Some(true)) => {
                out.passed += 1;
                continue;
            }
            (true, _) => "allowed",
            (_, Some(false)) => "held",
            _ => "unchecked",
        };
        *match state {
            "allowed" => &mut out.allowed,
            "held" => &mut out.held,
            _ => &mut out.unchecked,
        } += 1;
        out.emails.push(Waiting {
            recipient_id: r.id,
            email: r.email.clone(),
            subject: subject.unwrap_or_default(),
            state: state.into(),
            reasons: serde_json::from_str(&reasons).unwrap_or_default(),
            can_allow: state != "allowed" && !sha.is_empty() && (recorded || !proposed),
            content_sha256: sha,
        });
    }
    out.emails.sort_by_key(|e| match e.state.as_str() {
        "held" => 0,
        "unchecked" => 1,
        _ => 2,
    });
    Ok(Some(out))
}

/// Every email still to send, for the owner's check to read. With `plan`, the
/// words it would send once a person applies it.
pub fn export(
    conn: &Connection,
    id: &str,
    plan: Option<studio::Plan>,
) -> Result<Vec<Email>, AppError> {
    let mut detail = get_campaign_detail(conn, id)?
        .ok_or_else(|| AppError::General(format!("campaign '{id}' not found")))?;
    let proposed = plan.is_some();
    let plan = match plan {
        Some(plan) => {
            studio::project(conn, &mut detail, &plan)?;
            Some(plan)
        }
        None => studio::load(conn, id)?,
    };
    let mut out = Vec::new();
    for r in still_to_send(&detail.recipients, &detail.steps) {
        let sent = sent_subject(conn, r.id)?;
        let slots = &detail.summary.slots;
        let Some(mut e) = email(plan.as_ref(), &detail.steps, slots, r.id, &r.email, &r.slots, sent)
        else {
            continue;
        };
        e.proposed = proposed;
        e.cleared = cleared(conn, r.id, &e.content_sha256)?;
        e.allowed = conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM campaign_email_checks WHERE recipient_id=?1
                 AND content_sha256=?2 AND allowed_by IS NOT NULL)",
            )?
            .query_row(params![r.id, e.content_sha256], |x| x.get(0))?;
        out.push(e);
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    pub recipient_id: i64,
    pub content_sha256: String,
    pub passed: bool,
    #[serde(default)]
    pub reasons: Vec<String>,
}

fn is_sha(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Store the check's verdicts for one campaign, and require the check from now
/// on. This can hold an email or clear it. It can't approve or send: a campaign
/// still needs a person's approval, and what a person allowed stays allowed.
/// Emails missing from `verdicts` keep what they had.
pub fn record(conn: &mut Connection, id: &str, verdicts: &[Verdict]) -> Result<usize, AppError> {
    let invalid = || AppError::General("Invalid email check result".into());
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // The database enforces the rule. Never turn it on where it can't.
    let guards: i64 = tx.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='trigger' AND tbl_name='campaign_sends'
         AND name IN ('campaign_email_check_insert','campaign_email_check_update')",
        [],
        |r| r.get(0),
    )?;
    if guards != 2 {
        return Err(AppError::General("CXMail hasn't finished updating its database".into()));
    }
    let now = Utc::now().to_rfc3339();
    let mut saved = 0;
    {
        let mut mine = tx.prepare(
            "SELECT EXISTS(SELECT 1 FROM campaign_recipients WHERE id=?1 AND campaign_id=?2)",
        )?;
        let mut save = tx.prepare(
            "INSERT INTO campaign_email_checks(recipient_id,content_sha256,passed,reasons_json,checked_at)
             VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(recipient_id,content_sha256) DO UPDATE SET
                 passed=excluded.passed, reasons_json=excluded.reasons_json, checked_at=excluded.checked_at",
        )?;
        for v in verdicts {
            if !is_sha(&v.content_sha256)
                || v.passed != v.reasons.is_empty()
                || v.reasons.len() > 20
                || v.reasons.iter().any(|r| r.trim().is_empty() || r.len() > 400)
            {
                return Err(invalid());
            }
            // Removed while the check was reading.
            if !mine.query_row(params![v.recipient_id, id], |r| r.get::<_, bool>(0))? {
                continue;
            }
            let reasons = serde_json::to_string(&v.reasons).map_err(|_| invalid())?;
            save.execute(params![v.recipient_id, v.content_sha256, v.passed, reasons, now])?;
            saved += 1;
        }
    }
    tx.execute(
        "INSERT OR IGNORE INTO campaign_settings(key,value) VALUES (?1,'1')",
        [SETTING],
    )?;
    tx.commit()?;
    Ok(saved)
}

/// Send one held email anyway. HUMAN-ONLY, bound to the words the person read.
/// The campaign's own approval, limits and schedule still apply. `prepared` reads
/// the wording waiting for approval, under the same lock as the release. Words
/// from an older screen are refused even though their verdict is on record.
pub fn allow(
    conn: &mut Connection,
    id: &str,
    recipient_id: i64,
    content_sha256: &str,
    surface: &str,
    prepared: impl FnOnce(&Connection) -> Vec<Email>,
) -> Result<CampaignDetail, AppError> {
    if !is_human_actor(surface) {
        return Err(AppError::General(format!(
            "only a person can send a held email, got '{surface}'"
        )));
    }
    let changed = || {
        AppError::General(
            "fingerprint_mismatch: this email changed since you read it. Reload the campaign."
                .into(),
        )
    };
    let sha = content_sha256.trim().to_ascii_lowercase();
    if !is_sha(&sha) {
        return Err(changed());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let is_it = |e: &Email| e.recipient_id == recipient_id && e.content_sha256 == sha;
    let current = export(&tx, id, None)?.iter().any(is_it);
    // Prepared wording: only a recorded verdict proves what the reader was shown.
    let checked: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM campaign_email_checks k JOIN campaign_recipients r ON r.id=k.recipient_id
         WHERE r.id=?1 AND r.campaign_id=?2 AND k.content_sha256=?3 AND r.status IN ('pending','active'))",
        params![recipient_id, id, sha],
        |r| r.get(0),
    )?;
    if !current && !checked {
        return Err(changed());
    }
    if edits::waiting_ids(&tx, id)?.contains(&recipient_id) {
        return Err(AppError::General(
            "A suggested edit is waiting for this email. Use it or discard it first.".into(),
        ));
    }
    if !current && !prepared(&tx).iter().any(is_it) {
        // Also while one of the campaign's emails is on its way out.
        return Err(AppError::General(
            "fingerprint_mismatch: this wording isn’t waiting for approval right now. \
             Reload the campaign and try again."
                .into(),
        ));
    }
    tx.execute(
        "INSERT INTO campaign_email_checks(recipient_id,content_sha256,allowed_by,allowed_at)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(recipient_id,content_sha256) DO UPDATE SET allowed_by=?3, allowed_at=?4",
        params![recipient_id, sha, surface, Utc::now().to_rfc3339()],
    )?;
    let (email, reasons): (String, String) = tx.query_row(
        "SELECT r.email, k.reasons_json FROM campaign_email_checks k
         JOIN campaign_recipients r ON r.id=k.recipient_id
         WHERE k.recipient_id=?1 AND k.content_sha256=?2",
        params![recipient_id, sha],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    log_event(
        &tx,
        id,
        "held_email_allowed",
        surface,
        &serde_json::json!({
            "email": email,
            "content_sha256": sha,
            "reasons": serde_json::from_str::<Vec<String>>(&reasons).unwrap_or_default(),
        }),
    )?;
    tx.commit()?;
    get_campaign_detail(conn, id)?.ok_or_else(|| AppError::General("campaign disappeared".into()))
}

//! Edit one person's email before it goes out (`specs/campaigns.md` § Editing one email).
//!
//! A person's edit is their approval of that one email: the campaign's approval
//! moves to the new list and keeps its own dates and limits. An agent can only
//! suggest an edit to something a person approved, and that one email waits,
//! held by the runner and by the database, until a person decides.
use super::email_check::{Email, Verified};
use super::*;
use cxmail_core::campaigns::{is_valid_slot_name, sha256_hex};
use rusqlite::Transaction;

const SUBJECT_MAX: usize = 250;
const PART_MAX: usize = 16_000;
const REASON_MAX: usize = 300;

/// All of it or none, like the email check: the triggers stop an older copy of
/// CXMail, which doesn't know about suggestions, from sending past one.
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let conn = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS campaign_edits (
            recipient_id INTEGER PRIMARY KEY REFERENCES campaign_recipients(id) ON DELETE CASCADE,
            parts_json TEXT NOT NULL,
            base_sha256 TEXT NOT NULL,
            suggested_by TEXT NOT NULL,
            created_at TEXT NOT NULL
        );",
    )?;
    let sends: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('campaign_sends') WHERE name='status')",
        [],
        |r| r.get(0),
    )?;
    if sends {
        for (event, name) in [("INSERT", "insert"), ("UPDATE OF status", "update")] {
            conn.execute_batch(&format!(
                "CREATE TRIGGER IF NOT EXISTS campaign_edit_waiting_{name} BEFORE {event} ON campaign_sends
                 WHEN NEW.status='sending'
                  AND EXISTS (SELECT 1 FROM campaign_edits WHERE recipient_id=NEW.recipient_id)
                 BEGIN SELECT RAISE(ABORT,'A suggested edit to this campaign email is waiting'); END;"
            ))?;
        }
    }
    conn.commit()
}

/// v84: `campaign_edits.reason`, the sentence a person reads above the new words.
pub fn migrate_reason(conn: &Connection) -> rusqlite::Result<()> {
    let present: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('campaign_edits') WHERE name='reason')",
        [],
        |r| r.get(0),
    )?;
    if !present {
        conn.execute_batch("ALTER TABLE campaign_edits ADD COLUMN reason TEXT;")?;
    }
    Ok(())
}

/// One person's email, split into the parts written for them and the text
/// around those, which everyone in the campaign shares.
struct Mail<'a> {
    recipient: &'a CampaignRecipient,
    /// Their whole text is their own: an experiment assigned it.
    assigned: bool,
    /// Placeholders here resolve against `parts`.
    steps: Vec<CampaignStep>,
    /// In reading order.
    names: Vec<String>,
    parts: BTreeMap<String, String>,
    words: Email,
}

/// The placeholders of these templates in the order somebody reads them.
fn reading_order(steps: &[CampaignStep]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for text in steps.iter().flat_map(|s| s.subject_template.iter().chain([&s.body_template])) {
        for piece in text.split("{{").skip(1) {
            let name = piece.split("}}").next().unwrap_or("").trim();
            if is_valid_slot_name(name) && !names.iter().any(|n| n == name) {
                names.push(name.into());
            }
        }
    }
    names
}

impl<'a> Mail<'a> {
    /// None when it can't be written out. The runner skips that person by itself.
    fn new(
        plan: Option<&studio::Plan>,
        steps: &[CampaignStep],
        declared: &[String],
        recipient: &'a CampaignRecipient,
    ) -> Option<Self> {
        // From the campaign itself, so this is what the runner would send.
        let words = email_check::email(
            plan, steps, declared, recipient.id, &recipient.email, &recipient.slots, None,
        )?;
        let mut steps = steps.to_vec();
        let arm = plan.and_then(|p| p.assignments.get(&recipient.id));
        let (names, parts) = if let Some(arm) = arm {
            for s in &mut steps {
                (s.subject_template, s.body_template) = match s.step_order {
                    1 => (Some("{{subject}}".into()), "{{opener}}".into()),
                    2 => (None, "{{followup}}".into()),
                    _ => return None,
                };
            }
            let text = [("subject", &arm.subject), ("opener", &arm.opener), ("followup", &arm.followup)];
            (
                text.iter().map(|(n, _)| n.to_string()).collect(),
                text.iter().map(|(n, v)| (n.to_string(), v.trim().to_string())).collect(),
            )
        } else {
            let names = reading_order(&steps);
            let mut parts = BTreeMap::new();
            for n in &names {
                parts.insert(n.clone(), recipient.slots.get(n)?.trim().to_string());
            }
            (names, parts)
        };
        Some(Self { recipient, assigned: arm.is_some(), steps, names, parts, words })
    }

    fn write(&self, parts: &BTreeMap<String, String>) -> Option<Email> {
        let r = self.recipient;
        email_check::email(None, &self.steps, &self.names, r.id, &r.email, parts, None)
    }

    fn in_subject(&self, name: &str) -> bool {
        reading_order(
            &self
                .steps
                .iter()
                .map(|s| CampaignStep { body_template: String::new(), ..s.clone() })
                .collect::<Vec<_>>(),
        )
        .iter()
        .any(|n| n == name)
    }

    /// New text for every part. What didn't change isn't judged again.
    fn clean(&self, given: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, AppError> {
        if !given.keys().eq(self.parts.keys()) {
            return Err(changed());
        }
        let mut out = BTreeMap::new();
        for (name, raw) in given {
            let value = raw.replace("\r\n", "\n").trim().to_string();
            if value != self.parts[name] {
                let bad = |why: &str| {
                    Err(AppError::General(format!("“{}” {why}", name.replace('_', " "))))
                };
                if value.is_empty() {
                    return bad("can’t be empty.");
                }
                if value.contains("{{") || value.contains("}}") {
                    return bad("can’t contain {{ or }}.");
                }
                // Invisible characters would make the email differ from what a person read.
                if value.chars().any(|c| {
                    (c.is_control() && c != '\n')
                        || matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}'
                                       | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
                }) {
                    return bad("has a hidden character in it. Type it again instead of pasting.");
                }
                if self.in_subject(name) && (value.contains('\n') || value.chars().count() > SUBJECT_MAX) {
                    return bad("is in the subject, so it must be one line of up to 250 characters.");
                }
                if value.len() > PART_MAX {
                    return bad("is too long.");
                }
                // It could turn a plain email into a formatted one that nobody saw.
                if value.contains('<') {
                    return bad("can’t contain <.");
                }
            }
            out.insert(name.clone(), value);
        }
        Ok(out)
    }
}

fn changed() -> AppError {
    AppError::General(
        "fingerprint_mismatch: this email changed since you opened it. Open it again.".into(),
    )
}

/// The campaign as it stands, without the forecast and results a screen shows.
struct Campaign {
    summary: CampaignSummary,
    steps: Vec<CampaignStep>,
    recipients: Vec<CampaignRecipient>,
    plan: Option<studio::Plan>,
}

impl Campaign {
    fn load(conn: &Connection, id: &str) -> Result<Self, AppError> {
        Ok(Self {
            summary: get_campaign_summary(conn, id)?
                .ok_or_else(|| AppError::General(format!("campaign '{id}' not found")))?,
            steps: load_steps(conn, id)?,
            recipients: load_recipients(conn, id)?,
            plan: studio::load(conn, id)?,
        })
    }

    fn recipient(&self, rid: i64) -> Result<&CampaignRecipient, AppError> {
        self.recipients
            .iter()
            .find(|r| r.id == rid)
            .ok_or_else(|| AppError::General("This email isn’t in the campaign any more.".into()))
    }

    fn mail<'a>(&'a self, r: &'a CampaignRecipient) -> Option<Mail<'a>> {
        Mail::new(self.plan.as_ref(), &self.steps, &self.summary.slots, r)
    }

    /// Everything a person saw or was told when they opened this email: whose approval
    /// covers it, the shared text, their parts and the suggestion. A save or a discard is
    /// refused when any of it changed since, even if the finished email reads the same.
    fn revision(&self, r: &CampaignRecipient, mail: Option<&Mail<'_>>, s: Option<&Stored>) -> String {
        // An edit elsewhere copies the approval with its time, so that doesn't count.
        let approval = self.summary.latest_approval.as_ref().filter(|_| self.live(r));
        let seen = serde_json::json!({
            "to": (r.id, &r.email),
            "approval": approval.map(|a| &a.created_at),
            "steps": mail.map(|m| {
                m.steps.iter().map(|s| (s.step_order, &s.subject_template, &s.body_template)).collect::<Vec<_>>()
            }),
            "parts": mail.map(|m| &m.parts),
            "suggestion": s.map(|s| (&s.parts, &s.base_sha256, &s.suggested_by, &s.created_at, &s.reason)),
        });
        sha256_hex(seen.to_string().as_bytes())
    }

    /// A person approved this email, and the campaign can still send on that approval.
    fn live(&self, r: &CampaignRecipient) -> bool {
        r.approved_at.is_some()
            && self.summary.status != "draft"
            && !self.summary.needs_reapproval
            && self.summary.latest_approval.is_some()
    }

    fn blocked(&self, conn: &Connection, r: &CampaignRecipient) -> Result<Option<&'static str>, AppError> {
        if matches!(self.summary.status.as_str(), "stopped" | "completed") {
            return Ok(Some("This campaign has ended, so its emails can’t be edited."));
        }
        if r.status == "excluded" {
            return Ok(Some("This person isn’t getting this campaign, so there is nothing to edit."));
        }
        // Any attempt counts, even one whose outcome nobody knows.
        let started: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM campaign_sends WHERE recipient_id=?1)",
            [r.id],
            |x| x.get(0),
        )?;
        Ok((started || r.status != "pending")
            .then_some("Their first email has already gone out, so it can’t be edited."))
    }
}

struct Stored {
    parts: BTreeMap<String, String>,
    base_sha256: String,
    suggested_by: String,
    created_at: String,
    reason: Option<String>,
}

fn stored(conn: &Connection, rid: i64) -> Result<Option<Stored>, AppError> {
    Ok(conn
        .prepare_cached(
            "SELECT parts_json, base_sha256, suggested_by, created_at, reason FROM campaign_edits
             WHERE recipient_id=?1",
        )?
        .query_row([rid], |r| {
            Ok(Stored {
                // Unreadable parts match no email, so the suggestion reads as out of date.
                parts: serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or_default(),
                base_sha256: r.get(1)?,
                suggested_by: r.get(2)?,
                created_at: r.get(3)?,
                reason: r.get(4)?,
            })
        })
        .optional()?)
}

impl Stored {
    /// The words it would send. None once the email it was written for has changed.
    fn words(&self, mail: &Mail<'_>) -> Option<Email> {
        (self.base_sha256 == mail.words.content_sha256 && self.parts.keys().eq(mail.parts.keys()))
            .then(|| mail.write(&self.parts))?
    }
}

/// Everyone in this campaign whose email waits on a decision about a suggestion.
pub(super) fn waiting_ids(conn: &Connection, id: &str) -> Result<HashSet<i64>, AppError> {
    let mut stmt = conn.prepare_cached(
        "SELECT e.recipient_id FROM campaign_edits e JOIN campaign_recipients r ON r.id=e.recipient_id
         WHERE r.campaign_id=?1 AND r.status='pending'",
    )?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One suggested edit, for the campaign screen.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Waiting {
    pub recipient_id: i64,
    pub email: String,
    /// The subject it would have.
    pub subject: String,
    pub created_at: String,
    /// Why it was suggested, in the agent's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The email changed after this was suggested, so it can only be discarded.
    pub stale: bool,
    pub check: Option<Verified>,
}

pub(super) fn waiting(
    conn: &Connection,
    id: &str,
    steps: &[CampaignStep],
    declared: &[String],
    recipients: &[CampaignRecipient],
    plan: Option<&studio::Plan>,
) -> Result<Vec<Waiting>, AppError> {
    let ids = waiting_ids(conn, id)?;
    let mut out = Vec::new();
    for r in recipients.iter().filter(|r| ids.contains(&r.id)) {
        let Some(s) = stored(conn, r.id)? else { continue };
        let words = Mail::new(plan, steps, declared, r).and_then(|m| s.words(&m));
        out.push(Waiting {
            recipient_id: r.id,
            email: r.email.clone(),
            subject: words.as_ref().map(|w| w.steps[0].subject.clone()).unwrap_or_default(),
            created_at: s.created_at,
            reason: s.reason,
            stale: words.is_none(),
            check: match &words {
                Some(w) => email_check::verified(conn, r.id, &w.content_sha256)?,
                None => None,
            },
        });
    }
    Ok(out)
}

/// The suggested wording, for the owner's check to read before a person decides.
pub fn export(conn: &Connection, id: &str) -> Result<Vec<Email>, AppError> {
    let ids = waiting_ids(conn, id)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let c = Campaign::load(conn, id)?;
    let mut out = Vec::new();
    for r in c.recipients.iter().filter(|r| ids.contains(&r.id)) {
        let Some(mail) = c.mail(r) else { continue };
        let Some(s) = stored(conn, r.id)? else { continue };
        let Some(mut words) = s.words(&mail) else { continue };
        words.proposed = true;
        words.cleared = email_check::cleared(conn, r.id, &words.content_sha256)?;
        let mut slots = r.slots.clone();
        slots.extend(s.parts);
        words.slots = Some(slots);
        out.push(words);
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    pub value: String,
    /// It is in a subject line.
    pub single_line: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub step_order: i32,
    /// None: a reply to the first email's subject.
    pub subject: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Suggestion {
    pub parts: BTreeMap<String, String>,
    pub suggested_by: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub stale: bool,
    pub check: Option<Verified>,
}

/// Everything the edit screen needs to show one person's email and write it out
/// again as somebody types.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Editor {
    pub campaign_id: String,
    pub campaign_name: String,
    pub recipient_id: i64,
    pub email: String,
    /// Saving here approves this one email, because the campaign is approved.
    pub approved: bool,
    /// Why it can't be edited, in words for the screen.
    pub blocked: Option<String>,
    pub parts: Vec<Part>,
    pub steps: Vec<Template>,
    /// What every one of these emails ends with: the signature, the "no thanks"
    /// line and, unless this campaign hides it, the postal address.
    #[serde(default)]
    pub ending: String,
    /// The words as they stand, for the email check.
    pub content_sha256: String,
    /// What a save or a discard has to give back.
    pub revision: String,
    pub check: Option<Verified>,
    pub suggestion: Option<Suggestion>,
}

/// Whether prepared wording is waiting to replace this draft's text. The answer
/// needs a file outside the database, so the caller brings it.
type Newer<'f> = &'f dyn Fn(&Connection) -> Result<bool, AppError>;

const NEWER: &str = "Newer wording is waiting for this draft. Approve the campaign with it first, \
then you can edit one person’s email.";

/// The campaign's text asks for a value this person doesn't have. The runner leaves
/// them out, and a suggestion waiting for them can still be discarded.
const UNWRITTEN: &str = "This email can’t be written: the campaign needs a value this person doesn’t have.";

fn ending(conn: &Connection, s: &CampaignSummary) -> Result<String, AppError> {
    let Some(account) = accounts::get_by_id(conn, &s.account_id)? else {
        return Ok(String::new());
    };
    let (_, signature) = load_account_identity(conn, &account)?;
    let address = if s.show_postal_address { get_postal_address(conn)? } else { None };
    let text = compose_campaign_plain_body("", signature.as_deref(), address.as_deref());
    Ok(text.trim().to_string())
}

pub fn open(conn: &Connection, id: &str, rid: i64, newer: Newer<'_>) -> Result<Editor, AppError> {
    let c = Campaign::load(conn, id)?;
    let r = c.recipient(rid)?;
    let mail = c.mail(r);
    let blocked = match c.blocked(conn, r)? {
        None if mail.is_none() => Some(UNWRITTEN),
        None if newer(conn)? => Some(NEWER),
        other => other,
    };
    let found = stored(conn, rid)?;
    let revision = c.revision(r, mail.as_ref(), found.as_ref());
    let suggestion = match found {
        Some(s) => {
            let words = mail.as_ref().and_then(|m| s.words(m));
            Some(Suggestion {
                stale: words.is_none(),
                check: match &words {
                    Some(w) => email_check::verified(conn, rid, &w.content_sha256)?,
                    None => None,
                },
                parts: s.parts,
                suggested_by: s.suggested_by,
                created_at: s.created_at,
                reason: s.reason,
            })
        }
        None => None,
    };
    let mut editor = Editor {
        campaign_id: id.into(),
        campaign_name: c.summary.name.clone(),
        recipient_id: rid,
        email: r.email.clone(),
        approved: c.live(r),
        blocked: blocked.map(Into::into),
        parts: Vec::new(),
        steps: Vec::new(),
        ending: ending(conn, &c.summary)?,
        content_sha256: String::new(),
        revision,
        check: None,
        suggestion,
    };
    if let Some(mail) = mail {
        // What went out is what follow-ups answer, even if the template changed since.
        let sent = email_check::sent_subject(conn, rid)?.filter(|s| !s.is_empty());
        editor.parts = mail
            .names
            .iter()
            .map(|n| Part {
                name: n.clone(),
                value: mail.parts[n].clone(),
                single_line: mail.in_subject(n),
            })
            .collect();
        editor.steps = mail
            .steps
            .iter()
            .map(|s| Template {
                step_order: s.step_order,
                subject: sent.clone().filter(|_| s.step_order == 1).or_else(|| s.subject_template.clone()),
                body: s.body_template.clone(),
            })
            .collect();
        editor.check = email_check::verified(conn, rid, &mail.words.content_sha256)?;
        editor.content_sha256 = mail.words.content_sha256;
    }
    Ok(editor)
}

/// Write new text for one person. When the campaign is approved, its approval
/// moves with the text: same dates, limits and expiry, new fingerprints. That is
/// only ever reached from a person's `save`.
fn apply(
    tx: &Transaction<'_>,
    c: &Campaign,
    mail: &Mail<'_>,
    parts: &BTreeMap<String, String>,
) -> Result<Option<i64>, AppError> {
    let (id, rid) = (c.summary.id.as_str(), mail.recipient.id);
    let expected = mail.write(parts).ok_or_else(changed)?.content_sha256;
    let approval = c.summary.latest_approval.as_ref().filter(|_| c.live(mail.recipient));
    if let Some(a) = approval {
        let now = compute_campaign_fingerprints(tx, id)?;
        if (&now.steps_sha256, &now.list_sha256) != (&a.steps_sha256, &a.list_sha256) {
            return Err(AppError::General(
                "This campaign changed after it was approved. Approve it again, then edit the email.".into(),
            ));
        }
    }
    if mail.assigned {
        let mut plan = c.plan.clone().ok_or_else(changed)?;
        let arm = plan.assignments.get_mut(&rid).ok_or_else(changed)?;
        arm.subject = parts["subject"].clone();
        arm.opener = parts["opener"].clone();
        arm.followup = parts["followup"].clone();
        let raw = serde_json::to_string(&plan).map_err(|e| AppError::General(e.to_string()))?;
        tx.execute("UPDATE campaign_experiments SET plan=?2 WHERE campaign_id=?1", params![id, raw])?;
    } else {
        let mut slots = mail.recipient.slots.clone();
        slots.extend(parts.clone());
        let raw = serde_json::to_string(&slots).map_err(|e| AppError::General(e.to_string()))?;
        tx.execute(
            "UPDATE campaign_recipients SET slots_json=?2, updated_at=datetime('now') WHERE id=?1",
            params![rid, raw],
        )?;
    }
    tx.execute("UPDATE campaigns SET updated_at=datetime('now') WHERE id=?1", [id])?;
    // What was read must be what is sent.
    let wrote = email_check::export(tx, id, None)?
        .into_iter()
        .find(|e| e.recipient_id == rid)
        .is_some_and(|e| e.content_sha256 == expected);
    if !wrote {
        return Err(changed());
    }
    let Some(a) = approval else {
        // "One new person to approve" would hide that approved words changed too.
        if mail.recipient.approved_at.is_some() {
            tx.execute(
                "UPDATE campaigns SET reapproval_kind='full' WHERE id=?1 AND needs_reapproval=1",
                [id],
            )?;
        }
        return Ok(None);
    };
    let now = compute_campaign_fingerprints(tx, id)?;
    tx.execute(
        "INSERT INTO campaign_approvals (
            campaign_id, steps_sha256, list_sha256, account_id, daily_cap, min_gap_seconds,
            max_gap_seconds, window_days, window_start_hour, window_end_hour, expires_at,
            approver_surface, approval_kind, recipient_count, created_at, start_date)
         SELECT campaign_id, ?2, ?3, account_id, daily_cap, min_gap_seconds,
            max_gap_seconds, window_days, window_start_hour, window_end_hour, expires_at,
            approver_surface, approval_kind, recipient_count, created_at, start_date
         FROM campaign_approvals WHERE id=?1",
        params![a.id, now.steps_sha256, now.list_sha256],
    )?;
    Ok(Some(tx.last_insert_rowid()))
}

/// Only the parts that differ, so the log stays short and an edit can be undone by hand.
fn difference(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> serde_json::Value {
    let only = |of: &BTreeMap<String, String>| -> BTreeMap<String, String> {
        of.iter()
            .filter(|(k, _)| old.get(*k) != new.get(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    serde_json::json!({ "before": only(old), "after": only(new) })
}

fn note(
    tx: &Connection,
    id: &str,
    event: &str,
    actor: &str,
    r: &CampaignRecipient,
    extra: serde_json::Value,
) -> Result<(), AppError> {
    let mut detail = serde_json::json!({ "email": r.email, "recipient_id": r.id });
    if let (Some(d), serde_json::Value::Object(extra)) = (detail.as_object_mut(), extra) {
        d.extend(extra);
    }
    log_event(tx, id, event, actor, &detail)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub campaign_id: String,
    pub recipient_id: i64,
    /// The `revision` of the email they opened.
    pub revision: String,
    /// Every part, as it should be sent.
    pub parts: BTreeMap<String, String>,
}

fn person(surface: &str) -> Result<(), AppError> {
    if is_human_actor(surface) {
        return Ok(());
    }
    Err(AppError::General(format!("only a person can do this, got '{surface}'")))
}

/// Save one person's email. HUMAN-ONLY: on an approved campaign this approves
/// the new words. It never resumes a campaign, extends an approval or skips the
/// email check, and it settles any suggestion for that email.
pub fn save(
    conn: &mut Connection,
    input: &Save,
    surface: &str,
    newer: Newer<'_>,
) -> Result<Editor, AppError> {
    person(surface)?;
    let (id, rid) = (input.campaign_id.as_str(), input.recipient_id);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let c = Campaign::load(&tx, id)?;
    let r = c.recipient(rid)?;
    if let Some(why) = c.blocked(&tx, r)? {
        return Err(AppError::General(why.into()));
    }
    let mail = c.mail(r).ok_or_else(|| AppError::General(UNWRITTEN.into()))?;
    if newer(&tx)? {
        return Err(AppError::General(NEWER.into()));
    }
    let suggestion = stored(&tx, rid)?;
    if c.revision(r, Some(&mail), suggestion.as_ref()) != input.revision {
        return Err(changed());
    }
    let parts = mail.clean(&input.parts)?;
    let same = parts == mail.parts;
    let approval = if same { None } else { apply(&tx, &c, &mail, &parts)? };
    if suggestion.is_some() || !same {
        tx.execute("DELETE FROM campaign_edits WHERE recipient_id=?1", [rid])?;
        let mut extra = difference(&mail.parts, &parts);
        extra["used_suggestion"] = suggestion.as_ref().is_some_and(|s| s.parts == parts).into();
        extra["approval_id"] = approval.into();
        let event = if same { "email_edit_discarded" } else { "email_edited" };
        note(&tx, id, event, surface, mail.recipient, extra)?;
    }
    let done = open(&tx, id, rid, newer)?;
    tx.commit()?;
    Ok(done)
}

/// Drop a suggestion and keep the email as it is. HUMAN-ONLY, bound to what was
/// on screen: the approved words go back in line to send.
pub fn discard(
    conn: &mut Connection,
    id: &str,
    rid: i64,
    revision: &str,
    surface: &str,
    newer: Newer<'_>,
) -> Result<Editor, AppError> {
    person(surface)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let c = Campaign::load(&tx, id)?;
    let r = c.recipient(rid)?;
    let mail = c.mail(r);
    let found = stored(&tx, rid)?.ok_or_else(changed)?;
    if c.revision(r, mail.as_ref(), Some(&found)) != revision {
        return Err(changed());
    }
    tx.execute("DELETE FROM campaign_edits WHERE recipient_id=?1", [rid])?;
    let extra = difference(&mail.map(|m| m.parts).unwrap_or_default(), &found.parts);
    note(&tx, id, "email_edit_discarded", surface, r, extra)?;
    let done = open(&tx, id, rid, newer)?;
    tx.commit()?;
    Ok(done)
}

/// Leave one person out: they get nothing from this campaign. HUMAN-ONLY here, and
/// bound to what was on screen. The row stays, so an approved list still matches its
/// approval, everyone can see who was left out, and no agent can add them back.
pub fn leave_out(
    conn: &mut Connection,
    id: &str,
    rid: i64,
    revision: &str,
    surface: &str,
    newer: Newer<'_>,
) -> Result<Editor, AppError> {
    person(surface)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let c = Campaign::load(&tx, id)?;
    let r = c.recipient(rid)?;
    if c.blocked(&tx, r)?.is_some() {
        return Err(AppError::General(
            "This person can’t be left out any more. Open the campaign again to see why.".into(),
        ));
    }
    let mail = c.mail(r);
    if c.revision(r, mail.as_ref(), stored(&tx, rid)?.as_ref()) != revision {
        return Err(changed());
    }
    tx.execute("DELETE FROM campaign_edits WHERE recipient_id=?1", [rid])?;
    tx.execute(
        "UPDATE campaign_recipients SET status='excluded', exclude_reason='removed',
            updated_at=datetime('now') WHERE id=?1",
        [rid],
    )?;
    note(&tx, id, "recipients_removed", surface, r, serde_json::json!({ "removed": 1 }))?;
    let done = open(&tx, id, rid, newer)?;
    tx.commit()?;
    Ok(done)
}

/// Whose email was changed since the last approval, latest first. The usual samples
/// stand for text everybody gets, and these don't.
pub fn unapproved(conn: &Connection, id: &str) -> Result<Vec<i64>, AppError> {
    let mut stmt = conn.prepare(
        "SELECT json_extract(detail_json,'$.recipient_id') AS rid FROM campaign_events
         WHERE campaign_id=?1 AND event_type='email_edited' AND rid IS NOT NULL
           AND id > coalesce((SELECT max(id) FROM campaign_events WHERE campaign_id=?1
               AND event_type IN ('campaign_approved','campaign_delta_approved')),0)
         GROUP BY rid ORDER BY max(id) DESC",
    )?;
    let ids = stmt.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

/// Whose email this address gets in this campaign.
pub fn recipient(conn: &Connection, id: &str, address: &str) -> Result<i64, AppError> {
    let address = normalize_email(address);
    conn.query_row(
        "SELECT id FROM campaign_recipients WHERE campaign_id=?1 AND email=?2
         AND coalesce(exclude_reason,'')<>'duplicate'",
        [id, &address],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| AppError::General(format!("{address} isn’t in this campaign.")))
}

/// An agent changes some parts of one email. Before anyone has approved that
/// email the change is made at once, like any other edit to a draft. After, it
/// becomes a suggestion and the email waits for a person: no agent can take it
/// back, because every agent has the same name here. `changes` always apply to
/// the email as it stands, and a new suggestion replaces an earlier one.
pub fn suggest(
    conn: &mut Connection,
    id: &str,
    address: &str,
    changes: &BTreeMap<String, String>,
    reason: Option<&str>,
    actor: &str,
    newer: Newer<'_>,
) -> Result<Editor, AppError> {
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    if reason.is_some_and(|r| r.chars().count() > REASON_MAX || r.chars().any(char::is_control)) {
        return Err(AppError::General("the reason must be one line of up to 300 characters".into()));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let c = Campaign::load(&tx, id)?;
    let address = normalize_email(address);
    let rid = recipient(&tx, id, &address)?;
    let r = c.recipient(rid)?;
    if let Some(why) = c.blocked(&tx, r)? {
        return Err(AppError::General(why.into()));
    }
    let mail = c.mail(r).ok_or_else(|| AppError::General(UNWRITTEN.into()))?;
    if newer(&tx)? {
        return Err(AppError::General(NEWER.into()));
    }
    let mut parts = mail.parts.clone();
    for (name, value) in changes {
        match parts.get_mut(name.trim()) {
            Some(part) => part.clone_from(value),
            None => {
                return Err(AppError::General(format!(
                    "this email has no part called '{name}'. It has: {}",
                    mail.names.join(", ")
                )))
            }
        }
    }
    let parts = mail.clean(&parts)?;
    if parts == mail.parts {
        return Err(AppError::General("That is already what the email says.".into()));
    }
    let mut extra = difference(&mail.parts, &parts);
    if let Some(reason) = reason {
        extra["reason"] = reason.into();
    }
    if r.approved_at.is_none() {
        apply(&tx, &c, &mail, &parts)?;
        tx.execute("DELETE FROM campaign_edits WHERE recipient_id=?1", [rid])?;
        note(&tx, id, "email_edited", actor, r, extra)?;
    } else {
        mail.write(&parts).ok_or_else(changed)?;
        let raw = serde_json::to_string(&parts).map_err(|e| AppError::General(e.to_string()))?;
        tx.execute(
            "INSERT INTO campaign_edits(recipient_id,parts_json,base_sha256,suggested_by,created_at,reason)
             VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(recipient_id) DO UPDATE SET parts_json=excluded.parts_json,
                base_sha256=excluded.base_sha256, suggested_by=excluded.suggested_by,
                created_at=excluded.created_at, reason=excluded.reason",
            params![rid, raw, mail.words.content_sha256, actor, Utc::now().to_rfc3339(), reason],
        )?;
        note(&tx, id, "email_edit_suggested", actor, r, extra)?;
    }
    let done = open(&tx, id, rid, newer)?;
    tx.commit()?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{approve_now, on_screen, rec, sample_create, setup_db, verdict};
    use super::*;

    const ME: &str = "remote";

    fn none(_: &Connection) -> Result<bool, AppError> {
        Ok(false)
    }

    fn est() -> FixedOffset {
        FixedOffset::west_opt(5 * 3600).unwrap()
    }

    /// A Monday, 10:00, inside the sending window.
    fn monday() -> DateTime<Utc> {
        est().with_ymd_and_hms(2026, 11, 30, 10, 0, 0).unwrap().with_timezone(&Utc)
    }

    fn next(conn: &mut Connection) -> Option<ClaimedSend> {
        claim_next_send(conn, monday(), est()).unwrap().0
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    /// Two people: Sam at Acme, then Kim at Beta.
    fn draft(conn: &Connection) -> (String, i64, i64) {
        let id = create_campaign(conn, sample_create("acc1"), "mcp").unwrap().summary.id;
        add_recipients(
            conn, &id, &[rec("sam@acme.example", "Sam", "Acme"), rec("kim@beta.example", "Kim", "Beta")], "mcp",
        ).unwrap();
        let ids: Vec<i64> = detail(conn, &id).recipients.iter().map(|r| r.id).collect();
        (id, ids[0], ids[1])
    }

    fn approved(conn: &mut Connection) -> (String, i64, i64) {
        let made = draft(conn);
        approve_now(conn, &made.0);
        made
    }

    fn detail(conn: &Connection, id: &str) -> CampaignDetail {
        get_campaign_detail(conn, id).unwrap().unwrap()
    }

    fn see(conn: &Connection, id: &str, rid: i64) -> Editor {
        open(conn, id, rid, &none).unwrap()
    }

    /// What a screen posts: everything it showed, with some parts retyped.
    fn typed(e: &Editor, changes: &[(&str, &str)]) -> Save {
        let mut parts: BTreeMap<_, _> = e.parts.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
        parts.extend(map(changes));
        Save {
            campaign_id: e.campaign_id.clone(),
            recipient_id: e.recipient_id,
            revision: e.revision.clone(),
            parts,
        }
    }

    fn propose(conn: &mut Connection, id: &str, to: &str, changes: &[(&str, &str)]) -> Result<Editor, AppError> {
        suggest(conn, id, to, &map(changes), None, "mcp", &none)
    }

    fn refused<T: std::fmt::Debug>(r: Result<T, AppError>, why: &str) {
        let e = r.unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
    }

    fn check_passes(conn: &mut Connection, id: &str) {
        let mut mail = email_check::export(conn, id, None).unwrap();
        mail.extend(export(conn, id).unwrap());
        let all: Vec<_> = mail.iter().map(|m| verdict(m, &[])).collect();
        email_check::record(conn, id, &all).unwrap();
    }

    #[test]
    fn a_persons_edit_moves_the_approval_and_changes_nothing_else() {
        let mut conn = setup_db();
        let (id, sam, kim) = approved(&mut conn);
        // The approval was given ten days ago.
        conn.execute("UPDATE campaign_approvals SET created_at='2026-11-20T15:00:00+00:00',
                      expires_at='2026-12-04T15:00:00+00:00'", []).unwrap();
        let before = detail(&conn, &id);
        let e = see(&conn, &id, sam);
        assert!(e.approved && e.blocked.is_none());
        assert_eq!(e.parts.iter().map(|p| (p.name.as_str(), p.single_line)).collect::<Vec<_>>(),
                   [("company", true), ("first_name", false)]);
        assert_eq!((e.steps[0].subject.as_deref(), e.steps[1].subject.as_deref()),
                   (Some("Quick question for {{company}}"), None));

        let done = save(&mut conn, &typed(&e, &[("first_name", "  Samira ")]), ME, &none).unwrap();
        assert_eq!(done.parts[1].value, "Samira");
        let after = detail(&conn, &id);
        assert_eq!(after.terms_sha256, before.terms_sha256, "an open question about the rest still stands");
        let (old, new) = (before.summary.latest_approval.unwrap(), after.summary.latest_approval.clone().unwrap());
        assert_eq!(new.list_sha256, after.list_sha256);
        assert_ne!(new.list_sha256, old.list_sha256);
        // Same approval in every other way. Nothing is renewed.
        let rest = |a: &CampaignApproval| (a.steps_sha256.clone(), a.expires_at.clone(), a.created_at.clone(),
            a.daily_cap, a.approver_surface.clone(), a.approval_kind.clone(), a.recipient_count, a.start_date.clone());
        assert_eq!(rest(&new), rest(&old));
        assert_eq!((after.summary.status.as_str(), after.summary.needs_reapproval), ("approved", false));
        assert_eq!(see(&conn, &id, kim).content_sha256,
                   email_check::export(&conn, &id, None).unwrap()[1].content_sha256);
        let log = &after.events[0];
        assert_eq!((log.event_type.as_str(), log.actor.as_str()), ("email_edited", ME));
        assert_eq!(log.detail["before"], serde_json::json!({"first_name": "Sam"}));
        assert_eq!(log.detail["after"], serde_json::json!({"first_name": "Samira"}));

        // The campaign carries on and sends exactly what was read.
        let sent = next(&mut conn).unwrap();
        assert_eq!(sent.recipient_email, "sam@acme.example");
        assert!(sent.rendered_body_plain.starts_with("Hi Samira, saw Acme growing."));
    }

    #[test]
    fn the_email_check_still_applies_to_a_persons_edit() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        check_passes(&mut conn, &id);
        assert_eq!(see(&conn, &id, sam).check.unwrap().state, "passed");
        let e = see(&conn, &id, sam);
        let done = save(&mut conn, &typed(&e, &[("company", "Acme Labs")]), "desktop", &none).unwrap();
        assert_eq!(done.check.unwrap().state, "unchecked");
        assert_eq!(next(&mut conn).unwrap().recipient_email, "kim@beta.example", "the edited one waits");
        conn.execute("DELETE FROM campaign_sends", []).unwrap();
        check_passes(&mut conn, &id);
        assert_eq!(next(&mut conn).unwrap().rendered_subject, "Quick question for Acme Labs");
    }

    #[test]
    fn an_agents_edit_to_an_approved_email_waits_for_a_person() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let before = detail(&conn, &id);
        let e = propose(&mut conn, &id, " Sam@Acme.example ", &[("first_name", "Samira")]).unwrap();
        assert_eq!(e.parts[1].value, "Sam", "the approved words are untouched");
        let after = detail(&conn, &id);
        assert_eq!((after.list_sha256, after.summary.edits_waiting), (before.list_sha256, 1));
        assert_eq!((after.edits[0].subject.as_str(), after.edits[0].stale), ("Quick question for Acme", false));

        // No agent can settle it, whatever it calls itself.
        let seen = see(&conn, &id, sam);
        let sha = export(&conn, &id).unwrap()[0].content_sha256.clone();
        for actor in ["mcp", "agent", "runner", ""] {
            refused(save(&mut conn, &typed(&seen, &[]), actor, &none), "only a person");
            refused(discard(&mut conn, &id, sam, &seen.revision, actor, &none), "only a person");
        }
        // Only that email waits. The other one sends.
        assert_eq!(next(&mut conn).unwrap().recipient_email, "kim@beta.example");
        conn.execute("DELETE FROM campaign_sends", []).unwrap();
        conn.execute("UPDATE campaign_recipients SET status='pending'", []).unwrap();
        // An older copy of CXMail, which doesn't know the rule, is stopped by the database.
        let old = "INSERT INTO campaign_sends(campaign_id,recipient_id,step_order,account_id,status)
                   SELECT campaign_id,id,1,'acc1',?1 FROM campaign_recipients WHERE email='sam@acme.example'";
        assert!(conn.execute(old, ["sending"]).unwrap_err().to_string().contains("suggested edit"));
        conn.execute(old, ["pending"]).unwrap();
        assert!(conn.execute("UPDATE campaign_sends SET status='sending'", []).is_err());
        conn.execute("DELETE FROM campaign_sends", []).unwrap();

        // Use it: what was suggested is what goes out.
        let mut used = typed(&seen, &[]);
        used.parts = seen.suggestion.unwrap().parts;
        let done = save(&mut conn, &used, ME, &none).unwrap();
        assert_eq!((done.content_sha256, done.suggestion.is_none()), (sha, true));
        assert_eq!(detail(&conn, &id).events[0].detail["used_suggestion"], true);
        let sent = next(&mut conn).unwrap();
        assert!(sent.rendered_body_plain.starts_with("Hi Samira,"));
    }

    #[test]
    fn a_suggestion_can_be_replaced_and_only_a_person_can_drop_it() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        // A new suggestion replaces the old one and starts from the email itself.
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        let e = propose(&mut conn, &id, "sam@acme.example", &[("company", "Acme Labs")]).unwrap();
        assert_eq!(e.suggestion.as_ref().unwrap().parts, map(&[("company", "Acme Labs"), ("first_name", "Sam")]));
        // Decided on something else than what is there now.
        let mut old = typed(&e, &[("company", "Acme Labs")]);
        for seen in ["", &e.content_sha256] {
            refused(discard(&mut conn, &id, sam, seen, ME, &none), "fingerprint_mismatch");
            old.revision = seen.into();
            refused(save(&mut conn, &old, ME, &none), "fingerprint_mismatch");
        }
        let kept = discard(&mut conn, &id, sam, &e.revision, ME, &none).unwrap();
        assert_eq!((kept.suggestion.is_none(), kept.content_sha256.as_str()), (true, e.content_sha256.as_str()));
        assert_eq!(detail(&conn, &id).events[0].event_type, "email_edit_discarded");
        refused(discard(&mut conn, &id, sam, &e.revision, ME, &none), "fingerprint_mismatch");

        // Typing the old words back over a suggestion is the same as discarding it.
        let e = propose(&mut conn, &id, "sam@acme.example", &[("company", "Acme Labs")]).unwrap();
        let approvals = |c: &Connection| c.query_row("SELECT count(*) FROM campaign_approvals", [], |r| r.get::<_, i64>(0)).unwrap();
        let n = approvals(&conn);
        assert!(save(&mut conn, &typed(&e, &[]), ME, &none).unwrap().suggestion.is_none());
        assert_eq!((approvals(&conn), detail(&conn, &id).events[0].event_type.as_str()), (n, "email_edit_discarded"));

        // No agent can take a suggestion back: they all share one name.
        propose(&mut conn, &id, "sam@acme.example", &[("company", "Acme Labs")]).unwrap();
        for back in [&[][..], &[("company", "Acme")]] {
            refused(propose(&mut conn, &id, "sam@acme.example", back), "already what the email says");
        }
        assert_eq!(next(&mut conn).unwrap().recipient_email, "kim@beta.example");
    }

    #[test]
    fn a_suggestion_can_say_why() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let mut why = |reason: &str| {
            suggest(&mut conn, &id, "sam@acme.example", &map(&[("company", "Acme Labs")]), Some(reason), "mcp", &none)
        };
        let e = why("  Acme changed its name. ").unwrap();
        assert_eq!(e.suggestion.unwrap().reason.as_deref(), Some("Acme changed its name."));
        assert_eq!(why("").unwrap().suggestion.unwrap().reason, None, "a new one replaces the reason too");
        refused(why("two\nlines"), "one line");
        refused(why(&"x".repeat(301)), "one line");
        why("Acme changed its name.").unwrap();
        assert_eq!(detail(&conn, &id).edits[0].reason.as_deref(), Some("Acme changed its name."));
        // What a person read includes the reason.
        let seen = see(&conn, &id, sam);
        conn.execute("UPDATE campaign_edits SET reason='Something else'", []).unwrap();
        refused(discard(&mut conn, &id, sam, &seen.revision, ME, &none), "fingerprint_mismatch");
    }

    #[test]
    fn a_person_can_leave_one_person_out() {
        let mut conn = setup_db();
        let (id, sam, kim) = approved(&mut conn);
        propose(&mut conn, &id, "sam@acme.example", &[("company", "Acme Labs")]).unwrap();
        let before = detail(&conn, &id);
        let e = see(&conn, &id, sam);
        refused(leave_out(&mut conn, &id, sam, &e.revision, "mcp", &none), "only a person");
        refused(leave_out(&mut conn, &id, sam, &e.content_sha256, ME, &none), "fingerprint_mismatch");
        let done = leave_out(&mut conn, &id, sam, &e.revision, ME, &none).unwrap();
        assert!(done.suggestion.is_none() && done.blocked.is_some());
        let after = detail(&conn, &id);
        // The approval still covers the others, and the record stays visible.
        assert_eq!((&after.list_sha256, after.summary.status.as_str()), (&before.list_sha256, "approved"));
        assert_eq!((after.summary.edits_waiting, after.summary.counts.eligible), (0, 1));
        assert_eq!(after.recipients[0].exclude_reason.as_deref(), Some("removed"));
        assert_eq!((after.events[0].event_type.as_str(), &after.events[0].detail["recipient_id"]),
                   ("recipients_removed", &serde_json::json!(sam)));
        refused(leave_out(&mut conn, &id, sam, &done.revision, ME, &none), "can’t be left out");
        assert_eq!(next(&mut conn).unwrap().recipient_email, "kim@beta.example");
        let e = see(&conn, &id, kim);
        refused(leave_out(&mut conn, &id, kim, &e.revision, ME, &none), "can’t be left out");

        // In a draft too, and an agent can't add them back.
        let mut conn = setup_db();
        let (id, sam, _) = draft(&conn);
        let e = see(&conn, &id, sam);
        leave_out(&mut conn, &id, sam, &e.revision, ME, &none).unwrap();
        add_recipients(&conn, &id, &[rec("sam@acme.example", "Sam", "Acme")], "mcp").unwrap();
        assert_eq!(detail(&conn, &id).summary.counts.eligible, 1);
        // Not by removing the record first, in a draft or in an approved campaign that grew.
        let sam_again = [rec("sam@acme.example", "Sam", "Acme")];
        remove_recipients(&conn, &id, &["sam@acme.example".into()], "mcp").unwrap();
        add_recipients(&conn, &id, &sam_again, "mcp").unwrap();
        assert_eq!(detail(&conn, &id).summary.counts.eligible, 1);

        let mut conn = setup_db();
        let (id, ..) = approved(&mut conn);
        add_recipients(&conn, &id, &[rec("lee@new.example", "Lee", "New")], "mcp").unwrap();
        let lee = recipient(&conn, &id, "lee@new.example").unwrap();
        let e = see(&conn, &id, lee);
        leave_out(&mut conn, &id, lee, &e.revision, ME, &none).unwrap();
        remove_recipients(&conn, &id, &["lee@new.example".into()], "mcp").unwrap();
        add_recipients(&conn, &id, &[rec("lee@new.example", "Lee", "New")], "mcp").unwrap();
        assert_eq!(detail(&conn, &id).summary.counts.eligible, 2);
    }

    /// Another connection keeps rewriting one email while a screen loads the campaign. The
    /// fingerprint it approves with must always be the one of the words it lists.
    #[test]
    fn a_campaign_loads_as_it_was_at_one_moment() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = std::env::temp_dir().join(format!("cxmail-campaign-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("campaigns.db");
        let seed = setup_db();
        let (id, sam, _) = draft(&seed);
        seed.execute("VACUUM INTO ?1", [file.to_str().unwrap()]).unwrap();
        let conn = Connection::open(&file).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        let write = |c: &Connection, name: &str| {
            c.execute("UPDATE campaign_recipients SET slots_json=?2 WHERE id=?1",
                      rusqlite::params![sam, format!(r#"{{"company":"Acme","first_name":"{name}"}}"#)]).unwrap();
        };
        let digests: BTreeMap<String, String> = ["Sam", "Eve"].into_iter().map(|name| {
            write(&conn, name);
            (name.to_string(), detail(&conn, &id).list_sha256)
        }).collect();
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let other = Connection::open(&file).unwrap();
                other.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
                while !stop.load(Ordering::Relaxed) {
                    write(&other, "Eve");
                    write(&other, "Sam");
                }
            });
            let split = (0..1_500).find(|_| {
                let d = detail(&conn, &id);
                digests[&d.recipients[0].slots["first_name"]] != d.list_sha256
            });
            stop.store(true, Ordering::Relaxed);
            assert_eq!(split, None, "words from one moment, fingerprint from another");
        });
        assert!(conn.is_autocommit(), "the read is closed again");
        drop(conn);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_opened_email_shows_how_it_ends() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let ends = |c: &Connection| see(c, &id, sam).ending;
        let address = get_postal_address(&conn).unwrap().unwrap();
        assert!(ends(&conn).contains("no thanks") && ends(&conn).ends_with(&address));
        set_campaign_show_postal_address(&mut conn, &id, false, ME).unwrap();
        assert!(ends(&conn).contains("no thanks") && !ends(&conn).contains(&address));
        let last = ends(&conn);
        assert!(next(&mut conn).unwrap().rendered_body_plain.ends_with(&last), "exactly what is sent");
    }

    #[test]
    fn a_save_is_bound_to_the_email_on_screen() {
        let mut conn = setup_db();
        let (id, sam, kim) = approved(&mut conn);
        let first = see(&conn, &id, sam);
        save(&mut conn, &typed(&first, &[("first_name", "Samira")]), ME, &none).unwrap();
        // A second screen still shows the old words.
        refused(save(&mut conn, &typed(&first, &[("first_name", "Samuel")]), ME, &none), "fingerprint_mismatch");
        // A suggestion arrived after the screen opened.
        let e = see(&conn, &id, sam);
        propose(&mut conn, &id, "sam@acme.example", &[("company", "Acme Labs")]).unwrap();
        refused(save(&mut conn, &typed(&e, &[("first_name", "Sol")]), ME, &none), "fingerprint_mismatch");
        // Someone else's email, a missing part, an extra part.
        let mut other = typed(&see(&conn, &id, sam), &[]);
        other.recipient_id = kim;
        refused(save(&mut conn, &other, ME, &none), "fingerprint_mismatch");
        let e = see(&conn, &id, kim);
        let mut fewer = typed(&e, &[]);
        fewer.parts.remove("company");
        refused(save(&mut conn, &fewer, ME, &none), "fingerprint_mismatch");
        refused(save(&mut conn, &typed(&e, &[("extra", "x")]), ME, &none), "fingerprint_mismatch");
        let mut elsewhere = typed(&e, &[]);
        elsewhere.recipient_id = 9999;
        refused(save(&mut conn, &elsewhere, ME, &none), "isn’t in the campaign");
    }

    #[test]
    fn a_screen_from_before_the_approval_cannot_approve() {
        let mut conn = setup_db();
        let (id, sam, kim) = draft(&conn);
        let e = see(&conn, &id, sam);
        assert!(!e.approved);
        approve_now(&mut conn, &id);
        // The words are the same, but it never said that saving would approve them.
        assert_eq!(see(&conn, &id, sam).content_sha256, e.content_sha256);
        refused(save(&mut conn, &typed(&e, &[("first_name", "Samira")]), ME, &none), "fingerprint_mismatch");
        // Editing one person doesn't close the screen that shows another.
        let kims = see(&conn, &id, kim);
        let sams = see(&conn, &id, sam);
        save(&mut conn, &typed(&sams, &[("first_name", "Samira")]), ME, &none).unwrap();
        save(&mut conn, &typed(&kims, &[("first_name", "Kimberly")]), ME, &none).unwrap();
    }

    #[test]
    fn shared_text_that_changed_is_noticed_even_when_the_email_reads_the_same() {
        let mut conn = setup_db();
        let (id, sam, _) = draft(&conn);
        propose(&mut conn, &id, "sam@acme.example", &[("company", "Sam")]).unwrap();
        let steps = |body: &str| {
            let mut steps = sample_create("acc1").steps;
            steps[0].body_template = body.into();
            UpdateCampaignInput { steps: Some(steps), ..Default::default() }
        };
        update_campaign(&conn, &id, steps("{{first_name}} meets {{company}}."), "mcp").unwrap();
        let e = see(&conn, &id, sam);
        update_campaign(&conn, &id, steps("{{company}} meets {{first_name}}."), "mcp").unwrap();
        assert_eq!(see(&conn, &id, sam).content_sha256, e.content_sha256);
        refused(save(&mut conn, &typed(&e, &[("first_name", "Kim")]), ME, &none), "fingerprint_mismatch");
    }

    #[test]
    fn editing_approved_words_beside_a_new_person_asks_for_a_full_approval() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        add_recipients(&conn, &id, &[rec("lee@gamma.example", "Lee", "Gamma")], "mcp").unwrap();
        let kind = |c: &Connection| detail(c, &id).summary.reapproval_kind;
        // Nobody approved Lee yet, so that change is part of what the new approval shows.
        propose(&mut conn, &id, "lee@gamma.example", &[("first_name", "Leigh")]).unwrap();
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        assert_eq!(kind(&conn).as_deref(), Some("delta"));
        let e = see(&conn, &id, sam);
        save(&mut conn, &typed(&e, &[("first_name", "Samuel")]), ME, &none).unwrap();
        assert_eq!(kind(&conn).as_deref(), Some("full"));
        assert_eq!(preview_campaign(&conn, &id, 3, None).unwrap().samples.len(), 3);

        // More people can be added after that, even by a process that read the campaign
        // before the save. The trigger is that save, landing in the middle.
        conn.execute_batch("UPDATE campaigns SET reapproval_kind='delta';
            CREATE TEMP TRIGGER late AFTER INSERT ON campaign_recipients BEGIN
              UPDATE campaigns SET reapproval_kind='full'; END;").unwrap();
        add_recipients(&conn, &id, &[rec("ann@delta.example", "Ann", "Delta")], "mcp").unwrap();
        assert_eq!(kind(&conn).as_deref(), Some("full"));
    }

    #[test]
    fn an_approval_shows_every_email_changed_since_the_last_one() {
        let mut conn = setup_db();
        let id = create_campaign(&conn, sample_create("acc1"), "mcp").unwrap().summary.id;
        let rows: Vec<_> = (0..9).map(|n| rec(&format!("p{n}@x{n}.example"), "Pat", "Acme")).collect();
        add_recipients(&conn, &id, &rows, "mcp").unwrap();
        let shown = |c: &Connection| -> Vec<(String, String)> {
            let p = preview_campaign(c, &id, 3, Some(0)).unwrap();
            p.samples.into_iter().skip(3).map(|s| (s.label, s.email)).collect()
        };
        assert!(shown(&conn).is_empty());
        for n in [5, 6, 5] {
            propose(&mut conn, &id, &format!("p{n}@x{n}.example"), &[("first_name", &format!("Kim{n}"))]).ok();
        }
        let edited = |n| ("Edited".to_string(), format!("p{n}@x{n}.example"));
        assert_eq!(shown(&conn), [edited(6), edited(5)]);
        approve_now(&mut conn, &id);
        assert!(shown(&conn).is_empty(), "these were approved");
    }

    #[test]
    fn a_suggestion_is_dropped_even_when_the_email_cannot_be_written() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        conn.execute("UPDATE campaign_recipients SET slots_json='{\"company\":\"Acme\"}' WHERE id=?1", [sam]).unwrap();
        let e = see(&conn, &id, sam);
        assert!(e.blocked.as_deref().unwrap().contains("can’t be written") && e.parts.is_empty());
        assert!(e.suggestion.as_ref().unwrap().stale);
        refused(save(&mut conn, &typed(&e, &[]), ME, &none), "can’t be written");
        refused(propose(&mut conn, &id, "sam@acme.example", &[("company", "X")]), "can’t be written");
        assert!(discard(&mut conn, &id, sam, &e.revision, ME, &none).unwrap().suggestion.is_none());
    }

    #[test]
    fn a_deleted_campaign_keeps_no_suggested_text() {
        let mut conn = setup_db();
        let (id, ..) = approved(&mut conn);
        check_passes(&mut conn, &id);
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        delete_campaign(&conn, &id, ME).unwrap();
        for table in ["campaign_edits", "campaign_email_checks"] {
            let left: i64 = conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
            assert_eq!(left, 0, "{table}");
        }
    }

    #[test]
    fn an_edit_never_resumes_renews_or_repairs_an_approval() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let edit = |c: &mut Connection, name: &str| {
            let e = see(c, &id, sam);
            save(c, &typed(&e, &[("first_name", name)]), ME, &none)
        };
        pause_campaign(&conn, &id, "remote_pause", ME).unwrap();
        edit(&mut conn, "Samira").unwrap();
        assert_eq!(detail(&conn, &id).summary.status, "paused");
        assert!(next(&mut conn).is_none());
        // It can still be resumed on the approval it had.
        let d = detail(&conn, &id);
        resume_campaign(&mut conn, &id, on_screen(&d), ME).unwrap();

        // An expired approval stays expired.
        conn.execute("UPDATE campaign_approvals SET expires_at='2026-11-29T00:00:00+00:00'", []).unwrap();
        edit(&mut conn, "Sol").unwrap();
        let (sent, notes) = claim_next_send(&mut conn, monday(), est()).unwrap();
        assert!(sent.is_none());
        assert_eq!(notes[0].reason, "approval_expired");

        // One that needs a full approval still needs it, and gets no new approval row.
        approve_now(&mut conn, &id);
        update_campaign(&conn, &id, UpdateCampaignInput { daily_cap: Some(5), ..Default::default() }, "mcp").unwrap();
        let old = detail(&conn, &id).summary.latest_approval.unwrap().id;
        assert!(!see(&conn, &id, sam).approved);
        edit(&mut conn, "Sue").unwrap();
        let s = detail(&conn, &id).summary;
        assert_eq!((s.needs_reapproval, s.latest_approval.unwrap().id), (true, old));
        approve_now(&mut conn, &id);

        // Somebody changed the list outside CXMail. An edit must not bless that.
        conn.execute("UPDATE campaign_recipients SET slots_json=replace(slots_json,'Beta','Evil')", []).unwrap();
        refused(edit(&mut conn, "Sid"), "Approve it again");
        assert_eq!(see(&conn, &id, sam).parts[1].value, "Sue");
        let (sent, notes) = claim_next_send(&mut conn, monday(), est()).unwrap();
        assert!(sent.is_none());
        assert_eq!(notes[0].reason, "fingerprint_mismatch");
    }

    #[test]
    fn moving_the_start_date_after_an_edit_counts_from_the_real_approval() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let long_ago = (Utc::now() - Duration::days(10)).to_rfc3339();
        conn.execute("UPDATE campaign_approvals SET created_at=?1", [&long_ago]).unwrap();
        let e = see(&conn, &id, sam);
        save(&mut conn, &typed(&e, &[("first_name", "Samira")]), ME, &none).unwrap();
        set_campaign_start_date(&mut conn, &id, Some(&Local::now().date_naive().to_string()), ME).unwrap();
        set_campaign_start_date(&mut conn, &id, None, ME).unwrap();
        let a = detail(&conn, &id).summary.latest_approval.unwrap();
        assert!(parse_utc(&a.expires_at).unwrap() < Utc::now() + Duration::days(5), "14 days from the approval, not the edit");
    }

    #[test]
    fn an_email_that_has_gone_out_or_left_the_campaign_cannot_be_edited() {
        let mut conn = setup_db();
        let (id, sam, kim) = approved(&mut conn);
        propose(&mut conn, &id, "kim@beta.example", &[("first_name", "Kimberly")]).unwrap();
        let claim = next(&mut conn).unwrap();
        assert_eq!(claim.recipient_id, sam);
        let e = see(&conn, &id, sam);
        assert!(e.blocked.as_deref().unwrap().contains("already gone out"));
        refused(save(&mut conn, &typed(&e, &[("first_name", "X")]), ME, &none), "already gone out");
        refused(propose(&mut conn, &id, "sam@acme.example", &[("first_name", "X")]), "already gone out");
        // Even when nobody knows whether it arrived.
        conn.execute("UPDATE campaign_sends SET status='sent', rendered_subject='As it went out'", []).unwrap();
        assert_eq!(see(&conn, &id, sam).steps[0].subject.as_deref(), Some("As it went out"));
        for status in ["sent", "failed", "unknown"] {
            conn.execute("UPDATE campaign_sends SET status=?1", [status]).unwrap();
            conn.execute("UPDATE campaign_recipients SET status='pending' WHERE id=?1", [sam]).unwrap();
            refused(save(&mut conn, &typed(&e, &[("first_name", "X")]), ME, &none), "already gone out");
        }
        remove_recipients(&conn, &id, &["kim@beta.example".into()], "mcp").unwrap();
        assert_eq!(detail(&conn, &id).summary.edits_waiting, 0, "nothing left to decide");
        refused(propose(&mut conn, &id, "kim@beta.example", &[("first_name", "X")]), "isn’t getting this campaign");
        assert!(see(&conn, &id, kim).blocked.is_some());
        refused(propose(&mut conn, &id, "nobody@acme.example", &[("first_name", "X")]), "isn’t in this campaign");
        stop_campaign(&conn, &id, ME).unwrap();
        refused(propose(&mut conn, &id, "sam@acme.example", &[("first_name", "X")]), "has ended");
    }

    #[test]
    fn a_draft_is_edited_at_once_and_an_open_approval_screen_is_refused() {
        let mut conn = setup_db();
        let (id, sam, _) = draft(&conn);
        let screen = compute_campaign_fingerprints(&conn, &id).unwrap();
        let e = propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        assert_eq!((e.parts[1].value.as_str(), e.approved, e.suggestion.is_none()), ("Samira", false, true));
        assert_eq!(detail(&conn, &id).summary.edits_waiting, 0);
        refused(approve_campaign(&mut conn, &id, &screen.steps_sha256, &screen.list_sha256, ME), "fingerprint_mismatch");
        save(&mut conn, &typed(&e, &[("first_name", "Sami")]), ME, &none).unwrap();
        let s = detail(&conn, &id).summary;
        assert_eq!((s.status.as_str(), s.latest_approval.is_none()), ("draft", true));
        // While prepared wording waits, an edit here would change text nobody will send.
        let yes = |_: &Connection| Ok(true);
        let e = open(&conn, &id, sam, &yes).unwrap();
        assert!(e.blocked.as_deref().unwrap().starts_with("Newer wording"));
        refused(save(&mut conn, &typed(&e, &[("first_name", "X")]), ME, &yes), "Newer wording");
        refused(suggest(&mut conn, &id, "sam@acme.example", &map(&[("first_name", "X")]), None, "mcp", &yes), "Newer wording");
    }

    #[test]
    fn a_suggestion_for_wording_that_changed_can_only_be_discarded() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        let mut steps = sample_create("acc1").steps;
        steps[0].body_template = "Hello {{first_name}} of {{company}}.".into();
        update_campaign(&conn, &id, UpdateCampaignInput { steps: Some(steps), ..Default::default() }, "mcp").unwrap();
        approve_now(&mut conn, &id);
        let e = see(&conn, &id, sam);
        let s = e.suggestion.clone().unwrap();
        assert!(s.stale && detail(&conn, &id).edits[0].stale);
        assert!(export(&conn, &id).unwrap().is_empty(), "there is nothing to check");
        assert_eq!(next(&mut conn).unwrap().recipient_email, "kim@beta.example", "still held");
        conn.execute("DELETE FROM campaign_sends", []).unwrap();
        // Another suggestion that went out of date too is not the one on screen.
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Sol")]).unwrap();
        conn.execute("UPDATE campaign_edits SET base_sha256=?1", ["0".repeat(64)]).unwrap();
        refused(discard(&mut conn, &id, sam, &e.revision, ME, &none), "fingerprint_mismatch");
        let e = see(&conn, &id, sam);
        assert!(e.suggestion.as_ref().unwrap().stale);
        discard(&mut conn, &id, sam, &e.revision, ME, &none).unwrap();
        assert!(next(&mut conn).unwrap().rendered_body_plain.starts_with("Hello Sam of Acme."));
    }

    #[test]
    fn a_suggestion_is_checked_first_and_counted_once() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let old = email_check::export(&conn, &id, None).unwrap();
        email_check::record(&mut conn, &id, &[verdict(&old[0], &["the subject is too long"]), verdict(&old[1], &[])]).unwrap();
        propose(&mut conn, &id, "sam@acme.example", &[("company", "Acme Labs")]).unwrap();
        let d = detail(&conn, &id);
        // It is in the list of suggestions, not also among the held emails.
        let c = d.email_check.unwrap();
        assert_eq!((c.passed, c.held, c.emails.len()), (1, 0, 0));
        assert_eq!(d.edits[0].check.as_ref().unwrap().state, "unchecked");
        let e = email_check::allow(&mut conn, &id, sam, &old[0].content_sha256, ME, |_| Vec::new());
        refused(e, "suggested edit is waiting");

        let new = export(&conn, &id).unwrap();
        assert_eq!((new.len(), new[0].proposed), (1, true));
        assert_eq!(new[0].slots.as_ref().unwrap()["company"], "Acme Labs");
        email_check::record(&mut conn, &id, &[verdict(&new[0], &[])]).unwrap();
        let e = see(&conn, &id, sam);
        assert_eq!(e.suggestion.as_ref().unwrap().check.as_ref().unwrap().state, "passed");
        assert_eq!(e.check.as_ref().unwrap().state, "held");
        // Used, it sends right away on the verdict it already has.
        let done = save(&mut conn, &typed(&e, &[("company", "Acme Labs")]), ME, &none).unwrap();
        assert_eq!(done.check.unwrap().state, "passed");
        assert_eq!(next(&mut conn).unwrap().rendered_subject, "Quick question for Acme Labs");
    }

    #[test]
    fn nothing_is_due_while_every_email_waits_on_a_suggestion() {
        let mut conn = setup_db();
        let (id, ..) = approved(&mut conn);
        assert!(detail(&conn, &id).summary.next_send_at.is_some());
        assert_eq!(detail(&conn, &id).performance.forecast.remaining, 4);
        propose(&mut conn, &id, "sam@acme.example", &[("first_name", "Samira")]).unwrap();
        assert_eq!(detail(&conn, &id).performance.forecast.remaining, 2);
        propose(&mut conn, &id, "kim@beta.example", &[("first_name", "Kimberly")]).unwrap();
        assert!(detail(&conn, &id).summary.next_send_at.is_none());
        assert!(next(&mut conn).is_none());
        assert_eq!(detail(&conn, &id).summary.status, "approved", "waiting is not finished");
    }

    #[test]
    fn unsafe_or_invisible_text_is_refused_by_name() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let e = see(&conn, &id, sam);
        let long = "x".repeat(251);
        for (part, value, why) in [
            ("first_name", " \n ", "“first name” can’t be empty"),
            ("first_name", "{{company}}", "can’t contain {{"),
            ("first_name", "Sam\u{0007}", "hidden character"),
            ("first_name", "Sam\rBcc: x@evil.example", "hidden character"),
            ("first_name", "\u{202E}maS", "hidden character"),
            ("first_name", "S\u{200B}am", "hidden character"),
            ("company", "Acme\nBcc: x@evil.example", "one line"),
            ("company", long.as_str(), "one line"),
            ("first_name", "<p>Sam</p>", "can’t contain <"),
        ] {
            refused(save(&mut conn, &typed(&e, &[(part, value)]), ME, &none), why);
            refused(propose(&mut conn, &id, "sam@acme.example", &[(part, value)]), why);
        }
        refused(propose(&mut conn, &id, "sam@acme.example", &[("nope", "x")]), "It has: company, first_name");
        refused(propose(&mut conn, &id, "sam@acme.example", &[("company", " Acme ")]), "already what the email says");
        assert_eq!(see(&conn, &id, sam).content_sha256, e.content_sha256);
        // Line breaks and emoji are fine in the body.
        let ok = save(&mut conn, &typed(&e, &[("first_name", "Sam 👩‍💻,\r\n\r\nhello")]), ME, &none).unwrap();
        assert_eq!(ok.parts[1].value, "Sam 👩‍💻,\n\nhello");
    }

    #[test]
    fn an_assigned_email_is_edited_as_whole_text() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let d = detail(&conn, &id);
        let plan = studio::Plan {
            campaign_id: id.clone(),
            sender_name: "Sam T".into(),
            assignments: d.recipients.iter().enumerate().map(|(i, r)| (r.id, studio::Arm {
                variant: format!("Test {i}"), timezone: "America/New_York".into(), district: None,
                subject: format!("Topic {i}"), opener: format!("Hi,\n\nPersonal {i}\n"), followup: format!("Again {i}"),
            })).collect(),
        };
        studio::stage(&mut conn, plan, &d.steps_sha256, &d.list_sha256).unwrap();
        approve_now(&mut conn, &id);
        let e = see(&conn, &id, sam);
        assert_eq!(e.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["subject", "opener", "followup"]);
        assert_eq!(e.content_sha256, email_check::export(&conn, &id, None).unwrap()[0].content_sha256);
        refused(save(&mut conn, &typed(&e, &[("opener", "<b>Hi</b>")]), ME, &none), "can’t contain <");

        let s = propose(&mut conn, &id, "sam@acme.example", &[("subject", "Better topic")]).unwrap();
        // The check has to know which words are new, and whose email it is.
        let slots = export(&conn, &id).unwrap().remove(0).slots.unwrap();
        assert_eq!((slots["subject"].as_str(), slots["company"].as_str()), ("Better topic", "Acme"));
        let old = detail(&conn, &id);
        let mut used = typed(&s, &[]);
        used.parts = s.suggestion.unwrap().parts;
        save(&mut conn, &used, ME, &none).unwrap();
        let new = detail(&conn, &id);
        assert_eq!(new.list_sha256, old.list_sha256);
        assert_ne!(new.steps_sha256, old.steps_sha256, "the approval covers the assigned text");
        assert_eq!(new.summary.latest_approval.unwrap().steps_sha256, new.steps_sha256);
        let sent = next(&mut conn).unwrap();
        assert_eq!((sent.rendered_subject.as_str(), sent.recipient_id), ("Better topic", sam));
        assert!(sent.rendered_body_plain.starts_with("Hi,\n\nPersonal 0"));
    }

    #[test]
    fn a_follow_up_answers_the_edited_subject() {
        let mut conn = setup_db();
        let (id, sam, _) = approved(&mut conn);
        let e = see(&conn, &id, sam);
        save(&mut conn, &typed(&e, &[("company", "Acme Labs")]), ME, &none).unwrap();
        assert_eq!(email_check::export(&conn, &id, None).unwrap()[0].steps[1].subject, "Re: Quick question for Acme Labs");
    }

    #[test]
    fn the_upgrade_is_all_or_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE VIEW campaign_sends AS SELECT 'sent' AS status").unwrap();
        assert!(migrate(&conn).is_err());
        let made: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='campaign_edits'", [], |r| r.get(0)).unwrap();
        assert_eq!(made, 0);
    }
}

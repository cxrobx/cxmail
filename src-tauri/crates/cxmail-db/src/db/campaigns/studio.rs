//! An experiment changes copy and timing only for existing, unsent recipients.
//! Its complete assignment is covered by the human approval digest. Only a
//! person's own edit to one email (`edits`) changes it afterwards.
use super::*;
use chrono_tz::Tz;
use cxmail_core::campaigns::sha256_hex;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS campaign_experiments (
        campaign_id TEXT PRIMARY KEY REFERENCES campaigns(id) ON DELETE CASCADE,
        plan TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS campaign_outcomes (
        recipient_id INTEGER NOT NULL REFERENCES campaign_recipients(id) ON DELETE CASCADE,
        kind TEXT NOT NULL, value TEXT NOT NULL,
        PRIMARY KEY(recipient_id,kind)
    );
    CREATE TABLE IF NOT EXISTS campaign_health (
        account_id TEXT PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        checked_at TEXT NOT NULL, report TEXT NOT NULL
    );",
    )
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Arm {
    pub variant: String,
    pub timezone: String,
    pub district: Option<String>,
    pub subject: String,
    pub opener: String,
    pub followup: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub campaign_id: String,
    pub sender_name: String,
    pub assignments: BTreeMap<i64, Arm>,
}

pub(super) fn load(conn: &Connection, id: &str) -> Result<Option<Plan>, AppError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT plan FROM campaign_experiments WHERE campaign_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|json| {
        serde_json::from_str(&json)
            .map_err(|_| AppError::General("Invalid campaign experiment".into()))
    })
    .transpose()
}

pub(super) fn digest(conn: &Connection, id: &str, base: String) -> Result<String, AppError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT plan FROM campaign_experiments WHERE campaign_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match raw {
        Some(json) => experiment_digest(&base, &json),
        None => base,
    })
}

pub(super) fn step(plan: Option<&Plan>, rid: i64, mut base: CanonicalStep) -> CanonicalStep {
    if let Some(arm) = plan.and_then(|p| p.assignments.get(&rid)) {
        if base.step_order == 1 {
            base.subject_template = Some(arm.subject.clone());
            base.body_template = arm.opener.clone();
        } else if base.step_order == 2 {
            base.subject_template = None;
            base.body_template = arm.followup.clone();
        }
    }
    base
}

fn invalid(reason: &str) -> AppError {
    AppError::General(reason.into())
}
fn single(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

/// Canonical snapshot shared with Remote's read-only review. Use arrays rather
/// than objects so column names and map ordering cannot affect the digest.
pub fn review_version(conn: &Connection, id: &str) -> Result<String, AppError> {
    use rusqlite::types::ValueRef;
    use serde_json::Value;
    let mut snapshot = Vec::new();
    for sql in include_str!("../../../../../../remote/campaign_snapshot.sql")
        .split(';').map(str::trim).filter(|s| !s.is_empty())
    {
        let mut stmt = conn.prepare(sql)?;
        let n = stmt.column_count();
        let mut rows = stmt.query([id])?;
        let mut table = Vec::new();
        while let Some(row) = rows.next()? {
            let mut values = Vec::with_capacity(n);
            for col in 0..n {
                values.push(match row.get_ref(col)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(i) => Value::from(i),
                    ValueRef::Text(_) => Value::String(row.get(col)?),
                    _ => return Err(invalid("Unexpected campaign field")),
                });
            }
            table.push(values);
        }
        snapshot.push(table);
    }
    Ok(sha256_hex(&serde_json::to_vec(&snapshot).map_err(|_| invalid("Invalid snapshot"))?))
}

pub fn stage(
    conn: &mut Connection,
    plan: Plan,
    steps_hash: &str,
    list_hash: &str,
) -> Result<(), AppError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    stage_locked(&tx, plan, steps_hash, list_hash, "desktop")?;
    tx.commit()?;
    Ok(())
}

fn experiment_digest(base: &str, json: &str) -> String {
    sha256_hex(format!("experiment-v1\n{base}\n{json}").as_bytes())
}

pub fn preview_proposal(
    conn: &Connection,
    plan: Plan,
    prepared: i64,
) -> Result<CampaignPreview, AppError> {
    let id = plan.campaign_id.clone();
    render_preview(conn, &id, 3, None, Some(pending_plan(conn, plan, prepared)?))
}

pub(super) fn project(conn: &Connection, d: &mut CampaignDetail, plan: &Plan) -> Result<(), AppError> {
    validate(conn, d, plan, &d.steps_sha256, &d.list_sha256)?;
    let raw = serde_json::to_string(plan).map_err(|_| invalid("Invalid plan"))?;
    d.steps_sha256 = experiment_digest(&d.steps_sha256, &raw);
    d.summary.status = "paused".into();
    d.summary.needs_reapproval = true;
    d.summary.reapproval_kind = Some("full".into());
    d.performance.forecast = forecast(conn, &d.summary, &d.recipients, &d.steps, Some(plan), Utc::now())?;
    Ok(())
}

/// The plan without the people whose first email went out after it was prepared.
pub fn pending_plan(
    tx: &Connection,
    mut plan: Plan,
    prepared: i64,
) -> Result<Plan, AppError> {
    let id = plan.campaign_id.clone();
    let confirmed = {
        let mut stmt = tx.prepare(
            "SELECT r.id FROM campaign_recipients r JOIN campaign_sends s
             ON s.recipient_id=r.id AND s.campaign_id=r.campaign_id
             WHERE r.campaign_id=?1 AND r.status IN ('active','done','replied','bounced','unsubscribed')
             AND s.step_order=1 AND s.status='sent' AND CAST(strftime('%s',s.sent_at) AS INTEGER)>=?2"
        )?;
        let rows = stmt.query_map(params![id, prepared], |row| row.get::<_, i64>(0))?;
        rows.collect::<rusqlite::Result<HashSet<_>>>()?
    };
    plan.assignments.retain(|rid, _| !confirmed.contains(rid));
    Ok(plan)
}

pub fn stage_reviewed(
    tx: &rusqlite::Transaction<'_>,
    plan: Plan,
    prepared: i64,
) -> Result<String, AppError> {
    let plan = pending_plan(tx, plan, prepared)?;
    let id = plan.campaign_id.clone();
    let fp = compute_campaign_fingerprints(tx, &id)?;
    stage_locked(tx, plan, &fp.steps_sha256, &fp.list_sha256, "remote")?;
    review_version(tx, &id)
}

fn stage_locked(
    tx: &rusqlite::Transaction<'_>,
    plan: Plan,
    steps_hash: &str,
    list_hash: &str,
    actor: &str,
) -> Result<(), AppError> {
    let id = &plan.campaign_id;
    let d = get_campaign_detail(tx, id)?.ok_or_else(|| invalid("Campaign missing"))?;
    let labels = validate(tx, &d, &plan, steps_hash, list_hash)?;
    let raw = serde_json::to_string(&plan).map_err(|_| invalid("Invalid plan"))?;
    tx.execute(
        "INSERT INTO campaign_experiments(campaign_id,plan) VALUES (?1,?2)",
        params![id, raw],
    )?;
    tx.execute("UPDATE campaigns SET status='paused', needs_reapproval=1,reapproval_kind='full',pause_reason='experiment_review',updated_at=datetime('now') WHERE id=?1",[id])?;
    log_event(
        tx,
        id,
        "experiment_staged",
        actor,
        &serde_json::json!({"variants":labels,"assigned":plan.assignments.len()}),
    )?;
    Ok(())
}

pub fn approve_staged(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    steps: &str,
    list: &str,
    version: &str,
) -> Result<CampaignApproval, AppError> {
    // Applying the plan just moved the campaign under this same lock. The caller checked the
    // terms the person saw before it did.
    let terms = current_terms(tx, id)?;
    let seen = Reviewed { steps_sha256: steps, list_sha256: list, terms_sha256: &terms, review_sha256: Some(version) };
    approve_locked(tx, id, seen, "remote")
}

fn validate<'a>(
    tx: &Connection,
    d: &CampaignDetail,
    plan: &'a Plan,
    steps_hash: &str,
    list_hash: &str,
) -> Result<BTreeSet<&'a String>, AppError> {
    let id = &plan.campaign_id;
    if d.steps_sha256 != steps_hash
        || d.list_sha256 != list_hash
        || d.steps.len() != 2
        || matches!(d.summary.status.as_str(), "completed" | "stopped")
        || load(tx, id)?.is_some()
    {
        return Err(invalid(
            "Select an unchanged two-step campaign without an existing experiment.",
        ));
    }
    if !single(&plan.sender_name, 80)
        || plan.sender_name.contains(['<', '>', '@'])
        || plan.assignments.is_empty()
    {
        return Err(invalid("Check the sender name and assignments."));
    }
    let pending: HashSet<_> = d
        .recipients
        .iter()
        .filter(|r| r.status == "pending")
        .map(|r| r.id)
        .collect();
    let mut labels = BTreeSet::new();
    if pending.len()!=plan.assignments.len() || tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM campaign_sends s JOIN campaign_recipients r ON r.id=s.recipient_id WHERE s.campaign_id=?1 AND (r.status='pending' OR s.status IN ('pending','sending','unknown')))",
        [id],|r|r.get::<_,bool>(0))?{
        return Err(invalid("Recipients changed or delivery is in progress. Refresh the plan."));
    }
    for (rid, a) in &plan.assignments {
        if !pending.contains(rid)
            || !single(&a.variant, 48)
            || a.variant == "Original"
            || a.timezone.parse::<Tz>().is_err()
            || a.district.as_ref().is_some_and(|v| !single(v, 200))
            || !single(&a.subject, 250)
            || [&a.subject, &a.opener, &a.followup].iter().any(|s| {
                s.trim().is_empty()
                    || s.len() > 16000
                    || s.contains(['\0', '<'])
                    || s.contains("{{")
                    || s.contains("}}")
            })
        {
            return Err(invalid("Invalid assignment, time zone or unresolved copy."));
        }
        labels.insert(&a.variant);
    }
    if !(2..=6).contains(&labels.len()) {
        return Err(invalid("Choose two to six variants."));
    }
    Ok(labels)
}

// One touch in a rolling day across every sender, including uncertain deliveries.
pub(super) fn recent(
    conn: &Connection,
    now: DateTime<Utc>,
) -> Result<HashMap<String, DateTime<Utc>>, AppError> {
    let mut stmt=conn.prepare("SELECT r.email,s.campaign_id,r.id,COALESCE(s.sent_at,s.claimed_at,s.created_at)
         FROM campaign_sends s JOIN campaign_recipients r ON s.recipient_id=r.id
         WHERE s.status IN ('sent','sending','unknown') AND julianday(COALESCE(s.sent_at,s.claimed_at,s.created_at))>julianday(?1)")?;
    let mut result = HashMap::new();
    let mut plans = HashMap::new();
    let mut rows = stmt.query([(now - Duration::days(1)).to_rfc3339()])?;
    while let Some(row) = rows.next()? {
        let (email, id, rid, stamp): (String, String, i64, String) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        let Some(t) = parse_utc(&stamp) else { continue };
        if !plans.contains_key(&id) {
            plans.insert(id.clone(), load(conn, &id)?);
        }
        let district = plans[&id]
            .as_ref()
            .and_then(|p| p.assignments.get(&rid))
            .and_then(|a| a.district.as_ref());
        for key in email
            .split_once('@')
            .map(|x| x.1)
            .into_iter()
            .chain(district.map(String::as_str))
        {
            let v = result.entry(key.to_lowercase()).or_insert(t);
            *v = (*v).max(t);
        }
    }
    Ok(result)
}

pub(super) fn allowed(
    arm: &Arm,
    email: &str,
    now: DateTime<Utc>,
    recent: &HashMap<String, DateTime<Utc>>,
    days: &[u32],
    start: i32,
    end: i32,
) -> bool {
    let Ok(zone) = arm.timezone.parse::<Tz>() else {
        return false;
    };
    if !is_within_sending_window(now.with_timezone(&zone).fixed_offset(), days, start, end) {
        return false;
    }
    let Some(group) = &arm.district else {
        return true;
    };
    let domain = email.split_once('@').map(|x| x.1).unwrap_or("");
    [group.as_str(), domain].iter().all(|k| {
        recent
            .get(&k.to_lowercase())
            .is_none_or(|t| *t + Duration::days(1) <= now)
    })
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Performance {
    pub variants: BTreeMap<String, BTreeMap<String, usize>>,
    pub replies: BTreeMap<i64, String>,
    pub outcomes: BTreeMap<i64, Vec<String>>,
    pub assignments: BTreeMap<i64, String>,
    pub health: Option<String>,
    pub forecast: Forecast,
}
fn classify(subject: &str, body: &str) -> &'static str {
    let lead = body
        .lines()
        .take_while(|l| {
            !l.starts_with('>')
                && !(l.starts_with("On ") && l.ends_with("wrote:"))
                && !l.contains("Original Message")
        })
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let s = subject.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| lead.contains(k));
    if [
        "automatic reply",
        "out of office",
        "auto-reply",
        "autoreply",
        "auto reply",
        "vacation reply",
    ]
    .iter()
    .any(|k| s.contains(k))
        || has(&[
            "i am out of the office",
            "i'm out of the office",
            "this is an automated",
            "automatic response",
        ])
    {
        return "automatic";
    }
    if has(&[
        "not interested",
        "no interest",
        "not a fit",
        "no thank",
        "don't need",
        "do not need",
        "please stop",
        "not looking",
        "not right now",
        "not at this time",
    ]) {
        return "declined";
    }
    if has(&[
        "please contact",
        "reach out to",
        "forwarded",
        "please email",
        "speak to",
        "talk to",
        "in charge of",
    ]) {
        return "referral";
    }
    if has(&[
        "i'm interested",
        "i am interested",
        "we're interested",
        "sounds good",
        "send it",
        "send me",
        "please send",
        "would love",
        "let's talk",
        "set me up",
        "yes please",
        "yes, please",
        "happy to try",
    ]) {
        return "interested";
    }
    "review"
}

pub fn record(
    conn: &Connection,
    id: &str,
    rid: i64,
    kind: &str,
    value: &str,
) -> Result<(), AppError> {
    let valid = match kind {
        "reply" => matches!(
            value,
            "automatic" | "interested" | "declined" | "referral" | "review" | ""
        ),
        "meeting" | "activated" | "customer" | "gift" | "signup" => matches!(value, "yes" | ""),
        _ => false,
    };
    if !valid || !conn.query_row("SELECT EXISTS(SELECT 1 FROM campaign_recipients r JOIN campaign_sends s ON r.id=s.recipient_id
        WHERE r.id=?1 AND r.campaign_id=?2 AND s.status='sent' AND (?3!='reply' OR r.status='replied'))",params![rid,id,kind],|r|r.get::<_,bool>(0))?{
        return Err(invalid("Invalid outcome or recipient."));
    }
    let value = if value.is_empty() && kind != "reply" {
        "no"
    } else {
        value
    };
    if value.is_empty() {
        conn.execute(
            "DELETE FROM campaign_outcomes WHERE recipient_id=?1 AND kind=?2",
            params![rid, kind],
        )?;
    } else {
        conn.execute(
            "INSERT OR REPLACE INTO campaign_outcomes VALUES(?1,?2,?3)",
            params![rid, kind, value],
        )?;
    }
    Ok(())
}

pub(super) fn performance(
    conn: &Connection,
    s: &CampaignSummary,
    rows: &[CampaignRecipient],
    steps: &[CampaignStep],
) -> Result<Performance, AppError> {
    let plan = load(conn, &s.id)?;
    let mut out = Performance::default();
    let mut read =
        conn.prepare_cached("SELECT kind,value FROM campaign_outcomes WHERE recipient_id=?1")?;
    for r in rows.iter().filter(|r| r.status != "excluded") {
        let label = plan
            .as_ref()
            .and_then(|p| p.assignments.get(&r.id))
            .map(|a| a.variant.as_str())
            .unwrap_or("Original");
        out.assignments.insert(r.id, label.into());
        let counts = out.variants.entry(label.into()).or_default();
        let mut inc = |k: &str| *counts.entry(k.into()).or_default() += 1;
        inc("assigned");
        if r.steps_sent == 0 {
            continue;
        }
        inc("contacted");
        if r.steps_sent >= 2 {
            inc("followed")
        }
        let mut flags = read
            .query_map([r.id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
        let manual = flags.remove("reply");
        flags.retain(|_, v| v != "no");
        for key in flags.keys() {
            inc(key)
        }
        out.outcomes.insert(r.id, flags.into_keys().collect());
        if r.status == "replied" {
            let (subject,body):(String,String)=conn.query_row("SELECT coalesce(m.subject,''),coalesce(nullif(b.plain_text,''),m.snippet,'') FROM messages m LEFT JOIN message_bodies b ON m.account_id=b.account_id AND m.folder_name=b.folder_name AND m.uid=b.uid WHERE m.account_id=?1 AND m.folder_name=?2 AND m.uid=?3",params![r.reply_account_id,r.reply_folder_name,r.reply_message_uid],|row|Ok((row.get(0)?,row.get(1)?))).optional()?.unwrap_or_default();
            let class = manual.unwrap_or_else(|| classify(&subject, &body).into());
            inc(&class);
            out.replies.insert(r.id, class);
        } else if matches!(r.status.as_str(), "unsubscribed" | "bounced") {
            inc(&r.status)
        }
    }
    out.health = conn
        .query_row(
            "SELECT checked_at || ' · ' || report FROM campaign_health WHERE account_id=?1",
            [&s.account_id],
            |r| r.get(0),
        )
        .optional()?;
    out.forecast = forecast(conn, s, rows, steps, plan.as_ref(), Utc::now())?;
    Ok(out)
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Forecast {
    pub remaining: usize,
    pub before_expiry: usize,
    pub finish: Option<String>,
    pub sharing: usize,
    pub expiry: String,
    pub scheduled: usize,
    pub grouped: usize,
    pub next: Option<String>,
}

// Estimate dates with the same claim order, local windows, delay and rolling
// district rule. Assume no replies and continued renewal of the selected list.
// Peer campaigns drop out when their current approval ends.
fn forecast(
    conn: &Connection,
    s: &CampaignSummary,
    rows: &[CampaignRecipient],
    steps: &[CampaignStep],
    plan: Option<&Plan>,
    now: DateTime<Utc>,
) -> Result<Forecast, AppError> {
    let expires = if matches!(s.status.as_str(), "approved" | "sending") {
        s.latest_approval
            .as_ref()
            .and_then(|a| parse_utc(&a.expires_at))
    } else {
        None
    }
    .unwrap_or_else(|| {
        approval_expiry(
            now,
            s.start_date.as_deref(),
            s.window_start_hour,
            s.approval_ttl_days,
        )
    });
    let mut f = Forecast {
        expiry: expires.to_rfc3339(),
        ..Default::default()
    };
    let mut peers=conn.prepare("SELECT c.daily_cap,c.start_date,a.expires_at,c.window_days,c.window_start_hour,c.window_end_hour,
        (SELECT COUNT(*) FROM campaign_sends cs WHERE cs.campaign_id=c.id AND cs.status IN ('sent','unknown','sending') AND cs.claimed_at>=?3),
        (SELECT coalesce(sum((SELECT count(*) FROM campaign_steps WHERE campaign_id=c.id)-(SELECT count(*) FROM campaign_sends cs WHERE cs.recipient_id=r.id)),0) FROM campaign_recipients r WHERE r.campaign_id=c.id AND r.status IN ('pending','active'))
        FROM campaigns c JOIN campaign_approvals a ON a.id=(SELECT MAX(id) FROM campaign_approvals WHERE campaign_id=c.id)
        WHERE c.id!=?1 AND c.account_id=?2 AND c.status IN ('approved','sending') AND c.needs_reapproval=0 ORDER BY c.created_at,c.rowid")?;
    let today = now.with_timezone(&Local);
    let mut others = peers
        .query_map(
            params![
                s.id,
                s.account_id,
                local_day_start_utc(today.fixed_offset()).to_rfc3339()
            ],
            |r| {
                Ok((
                    r.get::<_, i32>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i32>(4)?,
                    r.get::<_, i32>(5)?,
                    r.get::<_, i32>(6)?,
                    r.get::<_, i32>(7)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    f.sharing = others.len();
    let mut held=conn.prepare("SELECT recipient_id FROM campaign_sends WHERE campaign_id=?1 AND status IN ('failed','sending','unknown')")?;
    let mut skip = held
        .query_map([&s.id], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    // Emails that failed the check won't go. Unchecked ones usually will.
    let editing = edits::waiting_ids(conn, &s.id)?;
    if let Some(check) = email_check::summary(conn, &editing, &s.slots, steps, rows, plan, false)? {
        skip.extend(check.emails.iter().filter(|e| e.state == "held").map(|e| e.recipient_id));
    }
    skip.extend(editing);
    let mut queue = Vec::new();
    for r in rows
        .iter()
        .filter(|r| matches!(r.status.as_str(), "active" | "pending") && !skip.contains(&r.id))
    {
        let n = r.steps_sent as usize;
        if n >= steps.len() {
            continue;
        }
        let arm = plan.and_then(|p| p.assignments.get(&r.id));
        f.remaining += steps.len() - n;
        f.scheduled += arm.is_some() as usize;
        f.grouped += arm.is_some_and(|a| a.district.is_some()) as usize;
        queue.push((r, arm, n, r.last_sent_at.as_deref().and_then(parse_utc)));
    }
    if queue.is_empty() || matches!(s.status.as_str(), "stopped" | "completed") {
        return Ok(f);
    }
    let mut recent = if f.grouped > 0 {
        recent(conn, now)?
    } else {
        HashMap::new()
    };
    let days = parse_window_days(&s.window_days).map_err(|_| invalid("Invalid weekdays"))?;
    let mut remaining = f.remaining;
    let start = s
        .start_date
        .as_deref()
        .and_then(|v| parse_start_date(v).ok())
        .unwrap_or(today.date_naive())
        .max(today.date_naive());
    let mut budget = 2_000_000usize;
    for i in 0..366 {
        let date = start + Duration::days(i);
        let Some(open) = date
            .and_hms_opt(s.window_start_hour as u32, 0, 0)
            .and_then(|v| Local.from_local_datetime(&v).earliest())
        else {
            continue;
        };
        if !is_within_sending_window(
            open.fixed_offset(),
            &days,
            s.window_start_hour,
            s.window_end_hour,
        ) {
            continue;
        }
        let mut cursor = now.max(open.with_timezone(&Utc));
        let mut total = if date == today.date_naive() {
            s.counts.sends_today_account
        } else {
            0
        };
        let mut own = if date == today.date_naive() {
            s.counts.sends_today_campaign
        } else {
            0
        };
        if date != today.date_naive() {
            for p in &mut others {
                p.6 = 0;
            }
        }
        while total < s.daily_cap
            && cursor.with_timezone(&Local).date_naive() == date
            && is_within_sending_window(
                cursor.with_timezone(&Local).fixed_offset(),
                &days,
                s.window_start_hour,
                s.window_end_hour,
            )
        {
            if let Some(peer) = others
                .iter_mut()
                .filter(|p| {
                    p.7 > 0
                        && p.6 < own
                        && total < p.0
                        && p.1.as_ref().is_none_or(|v| *v <= date.to_string())
                        && parse_utc(&p.2).is_some_and(|v| cursor < v)
                        && is_within_sending_window(
                            cursor.with_timezone(&Local).fixed_offset(),
                            &parse_window_days(&p.3).unwrap_or_default(),
                            p.4,
                            p.5,
                        )
                })
                .min_by_key(|p| p.6)
            {
                peer.6 += 1;
                peer.7 -= 1;
            } else {
                let mut matched = false;
                for (r, arm, n, last) in &mut queue {
                    if budget == 0 {
                        return Ok(f);
                    }
                    budget -= 1;
                    let Some(step) = steps.get(*n) else { continue };
                    if last.is_some_and(|t| {
                        t + Duration::seconds(
                            step.delay_seconds_override
                                .unwrap_or(step.delay_days as i64 * 86400),
                        ) > cursor
                    }) {
                        continue;
                    }
                    if let Some(a) = arm {
                        if !allowed(
                            a,
                            &r.email,
                            cursor,
                            &recent,
                            &days,
                            s.window_start_hour,
                            s.window_end_hour,
                        ) {
                            continue;
                        }
                        if let Some(group) = &a.district {
                            recent.insert(group.to_lowercase(), cursor);
                            if let Some((_, d)) = r.email.split_once('@') {
                                recent.insert(d.to_lowercase(), cursor);
                            }
                        }
                    }
                    if f.next.is_none() {
                        f.next = Some(cursor.to_rfc3339())
                    }
                    if cursor < expires {
                        f.before_expiry += 1;
                    }
                    *last = Some(cursor);
                    *n += 1;
                    remaining -= 1;
                    own += 1;
                    if remaining == 0 {
                        f.finish = Some(date.to_string());
                        return Ok(f);
                    }
                    matched = true;
                    break;
                }
                if !matched {
                    cursor += Duration::minutes(30);
                    continue;
                }
            }
            total += 1;
            cursor += Duration::seconds((s.min_gap_seconds as i64 + s.max_gap_seconds as i64) / 2);
        }
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies_ignore_quotes_and_distinguish_automatic_messages() {
        assert_eq!(classify("Re: Plan", "Please send it"), "interested");
        assert_eq!(
            classify("Re: Plan", "Please reach out to the principal"),
            "referral"
        );
        assert_eq!(
            classify("Re: Plan", "Not interested, please send nothing."),
            "declined"
        );
        assert_eq!(
            classify("Automatic reply", "Please contact June"),
            "automatic"
        );
        assert_eq!(
            classify(
                "Re: Plan",
                "Hmm.\nOn Tue someone wrote:\nPlease send me a copy"
            ),
            "review"
        );
    }
    #[test]
    fn local_time_observes_dst_and_rolling_limits() {
        let a = Arm {
            variant: "A".into(),
            timezone: "America/Los_Angeles".into(),
            district: Some("shared".into()),
            subject: "s".into(),
            opener: "o".into(),
            followup: "f".into(),
        };
        let summer = parse_utc("2027-07-06T15:00:00Z").unwrap();
        let winter = parse_utc("2027-01-05T15:00:00Z").unwrap();
        let mut hits = HashMap::new();
        assert!(allowed(&a, "a@b.example", summer, &hits, &[2], 8, 18));
        assert!(!allowed(&a, "a@b.example", winter, &hits, &[2], 8, 18));
        hits.insert("shared".to_string(), summer - Duration::hours(23));
        assert!(!allowed(&a, "a@c.example", summer, &hits, &[2], 8, 18));
        assert!(allowed(
            &a,
            "a@c.example",
            summer + Duration::hours(1),
            &hits,
            &[2],
            8,
            18
        ));
    }
}
